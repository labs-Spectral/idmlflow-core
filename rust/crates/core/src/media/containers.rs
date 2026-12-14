//! Structural admission for byte-preserving copies. These readers walk bounded input
//! slices; they never allocate a pixel buffer or decode entropy-coded pixel values.
#[path = "jpeg.rs"]
mod jpeg;

fn take<'a>(input: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (field, tail) = input.split_at_checked(n)?;
    *input = tail;
    Some(field)
}
fn byte(input: &mut &[u8]) -> Option<u8> {
    Some(take(input, 1)?[0])
}
fn le16(data: &[u8]) -> u16 {
    u16::from_le_bytes(*data.first_chunk().unwrap())
}
fn le24(data: &[u8]) -> u32 {
    u32::from_le_bytes([data[0], data[1], data[2], 0])
}
fn le32(data: &[u8]) -> u32 {
    u32::from_le_bytes(*data.first_chunk().unwrap())
}
fn be32(data: &[u8]) -> u32 {
    u32::from_be_bytes(*data.first_chunk().unwrap())
}

#[derive(Clone, Copy)]
enum Variant {
    Still,
    Animated,
}

// IDAT and each animation frame carry independent zlib streams. The header may
// span several chunks; retain only its two bytes and the aggregate stream length.
#[derive(Default)]
struct PngImageData {
    header: [u8; 2],
    len: usize,
}
impl PngImageData {
    fn append(&mut self, bytes: &[u8]) {
        if self.len < 2 {
            let count = bytes.len().min(2 - self.len);
            self.header[self.len..self.len + count].copy_from_slice(&bytes[..count]);
        }
        self.len += bytes.len();
    }
    fn valid(&self) -> bool {
        let [cmf, flg] = self.header;
        self.len >= 8
            && cmf & 15 == 8
            && cmf >> 4 <= 7
            && flg & 32 == 0
            && u16::from_be_bytes(self.header).is_multiple_of(31)
    }
}

pub(crate) struct PngMetadata<'a> {
    pub width: u32,
    pub height: u32,
    pub icc_zlib: Option<&'a [u8]>,
    pub has_color_key: bool,
}

fn png(mut chunks: &[u8], derivative: bool) -> Option<(Variant, PngMetadata<'_>)> {
    let mut header = None;
    let mut palette = false;
    let mut idat_started = false;
    let mut idat = PngImageData::default();
    let mut data_ended = false;
    let mut frame_count = None;
    let mut frames = 0u32;
    let mut sequence = 0u32;
    let mut frame_uses_idat = false;
    let mut frame_data = PngImageData::default();
    let mut png_ancillary = 0u8;
    let mut icc_zlib = None;
    let mut palette_entries = 0;
    while !chunks.is_empty() {
        let size = be32(take(&mut chunks, 4)?) as usize;
        if size > 0x7fff_ffff {
            return None;
        }
        let chunk = take(&mut chunks, size.checked_add(4)?)?;
        let (kind, data) = chunk.split_at(4);
        if take(&mut chunks, 4)? != rawzip::crc32(chunk).to_be_bytes()
            || !kind.iter().all(u8::is_ascii_alphabetic)
            || !kind[2].is_ascii_uppercase()
        {
            return None;
        }
        if header.is_none() {
            if kind != b"IHDR" || data.len() != 13 {
                return None;
            }
            let depth = data[8];
            let color = data[9];
            let legal_depth = match color {
                0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
                2 | 4 | 6 => matches!(depth, 8 | 16),
                3 => matches!(depth, 1 | 2 | 4 | 8),
                _ => false,
            };
            if !legal_depth
                || !(1..=0x7fff_ffff).contains(&be32(data))
                || !(1..=0x7fff_ffff).contains(&be32(&data[4..]))
                || data[10] != 0
                || data[11] != 0
                || data[12] > 1
            {
                return None;
            }
            header = Some((depth, color, be32(data), be32(&data[4..])));
            continue;
        }
        let (depth, color, width, height) = header?;
        if derivative {
            let flag = match kind {
                b"IHDR" | b"PLTE" | b"IDAT" | b"IEND" => 0,
                b"iCCP" if !palette && !idat_started && png_ancillary & 2 == 0 => {
                    let end = data.iter().take(80).position(|&b| b == 0)?;
                    let name = &data[..end];
                    if name.is_empty()
                        || name[0] == b' '
                        || name[end - 1] == b' '
                        || name.windows(2).any(|b| b == b"  ")
                        || name.iter().any(|b| !matches!(b, 32..=126 | 161..=255))
                        || data.get(end + 1) != Some(&0)
                    {
                        return None;
                    }
                    icc_zlib = Some(data.get(end + 2..)?);
                    1
                }
                b"sRGB"
                    if !palette
                        && !idat_started
                        && png_ancillary & 1 == 0
                        && size == 1
                        && data[0] <= 3 =>
                {
                    2
                }
                b"gAMA" if !palette && !idat_started && size == 4 && be32(data) > 0 => 4,
                b"cHRM" if !palette && !idat_started && size == 32 => 8,
                b"pHYs" if !idat_started && size == 9 && data[8] <= 1 => 16,
                b"tRNS"
                    if !idat_started
                        && match color {
                            0 => size == 2,
                            2 => size == 6,
                            3 => palette && (1..=palette_entries).contains(&size),
                            _ => false,
                        } =>
                {
                    32
                }
                _ => return None,
            };
            if depth > 8 || png_ancillary & flag != 0 {
                return None;
            }
            png_ancillary |= flag;
        }
        match kind {
            b"PLTE" if !palette && !idat_started && !matches!(color, 0 | 4) => {
                if data.is_empty()
                    || !size.is_multiple_of(3)
                    || size > 768
                    || (color == 3 && size / 3 > 1 << depth)
                {
                    return None;
                }
                palette = true;
                palette_entries = size / 3;
            }
            b"IDAT" if !data_ended && (color != 3 || palette) => {
                // The default frame's fcTL and acTL may arrive in either order.
                // Both must be present when its first IDAT arrives.
                if frame_uses_idat && frame_count.is_none() {
                    return None;
                }
                idat_started = true;
                idat.append(data);
                if frame_uses_idat {
                    frame_data.append(data);
                }
            }
            b"IEND" => {
                if !chunks.is_empty() || !data.is_empty() || !idat.valid() {
                    return None;
                }
                let variant = match frame_count {
                    None => Some(Variant::Still),
                    Some(n) if frames == n && frame_data.valid() => Some(Variant::Animated),
                    _ => None,
                }?;
                return Some((
                    variant,
                    PngMetadata {
                        width,
                        height,
                        icc_zlib,
                        has_color_key: png_ancillary & 32 != 0,
                    },
                ));
            }
            b"acTL" if !idat_started && frame_count.is_none() && size == 8 && be32(data) > 0 => {
                frame_count = Some(be32(data));
            }
            b"fcTL"
                if (!idat_started || frame_count.is_some())
                    && size == 26
                    && be32(data) == sequence =>
            {
                let (w, h, x, y) = (
                    be32(&data[4..]),
                    be32(&data[8..]),
                    be32(&data[12..]),
                    be32(&data[16..]),
                );
                if (frames > 0 && !frame_data.valid())
                    || w == 0
                    || h == 0
                    || x.checked_add(w)? > width
                    || y.checked_add(h)? > height
                    || data[24] > 2
                    || data[25] > 1
                    || (!idat_started && (w != width || h != height))
                {
                    return None;
                }
                frames = frames.checked_add(1)?;
                sequence = sequence.checked_add(1)?;
                frame_uses_idat = !idat_started;
                frame_data = PngImageData::default();
                data_ended |= idat_started;
            }
            b"fdAT"
                if idat_started
                    && frames > 0
                    && !frame_uses_idat
                    && size >= 4
                    && be32(data) == sequence =>
            {
                sequence = sequence.checked_add(1)?;
                frame_data.append(&data[4..]);
            }
            b"acTL" | b"fcTL" | b"fdAT" => return None,
            kind if kind[0].is_ascii_lowercase() => {
                data_ended |= idat_started;
            }
            _ => return None,
        }
    }
    None
}

/// Apply the still-image reader with the deterministic derivative chunk policy.
pub(crate) fn derivative_png(data: &[u8]) -> Option<PngMetadata<'_>> {
    let chunks = data.strip_prefix(b"\x89PNG\r\n\x1a\n")?;
    let (Variant::Still, meta) = png(chunks, true)? else {
        return None;
    };
    Some(meta)
}

fn color_table(input: &mut &[u8], packed: u8) -> Option<usize> {
    let count = if packed & 0x80 != 0 {
        2usize << (packed & 7)
    } else {
        0
    };
    take(input, count * 3)?;
    Some(count)
}
fn subblocks(input: &mut &[u8]) -> Option<usize> {
    let mut total = 0;
    loop {
        let size = byte(input)? as usize;
        if size == 0 {
            return Some(total);
        }
        take(input, size)?;
        total += size;
    }
}
fn gif(mut input: &[u8]) -> Option<()> {
    let screen = take(&mut input, 7)?;
    let width = u32::from(le16(screen));
    let height = u32::from(le16(&screen[2..]));
    let global = color_table(&mut input, screen[4])?;
    if width == 0 || height == 0 || (global != 0 && usize::from(screen[5]) >= global) {
        return None;
    }
    let mut images = false;
    loop {
        match byte(&mut input)? {
            0x2c => {
                let desc = take(&mut input, 9)?;
                let w = u32::from(le16(&desc[4..]));
                let h = u32::from(le16(&desc[6..]));
                if w == 0
                    || h == 0
                    || u32::from(le16(desc)) + w > width
                    || u32::from(le16(&desc[2..])) + h > height
                    || desc[8] & 0x18 != 0
                {
                    return None;
                }
                if color_table(&mut input, desc[8])? == 0 && global == 0 {
                    return None;
                }
                if !(2..=8).contains(&byte(&mut input)?) || subblocks(&mut input)? == 0 {
                    return None;
                }
                images = true;
            }
            0x21 => match byte(&mut input)? {
                0xf9 => {
                    let control = take(&mut input, 6)?;
                    if control[0] != 4
                        || control[1] & 0xe0 != 0
                        || ((control[1] >> 2) & 7) > 3
                        || control[5] != 0
                    {
                        return None;
                    }
                }
                label @ (0xff | 0x01) => {
                    let expected = if label == 0xff { 11 } else { 12 };
                    if byte(&mut input)? != expected {
                        return None;
                    }
                    take(&mut input, usize::from(expected))?;
                    subblocks(&mut input)?;
                }
                0xfe => {
                    subblocks(&mut input)?;
                }
                _ => return None,
            },
            0x3b => return (images && input.is_empty()).then_some(()),
            _ => return None,
        }
    }
}
fn webp_frame(kind: &[u8], data: &[u8]) -> Option<(u32, u32)> {
    match kind {
        b"VP8 " if data.len() > 10 && data[3..6] == [0x9d, 0x01, 0x2a] => {
            let tag = le24(data);
            let first_partition = (tag >> 5) as usize;
            let w = u32::from(le16(&data[6..]) & 0x3fff);
            let h = u32::from(le16(&data[8..]) & 0x3fff);
            (tag & 1 == 0
                && tag & 0x10 != 0
                && ((tag >> 1) & 7) <= 3
                && first_partition > 0
                && first_partition < data.len() - 10
                && w > 0
                && h > 0)
                .then_some((w, h))
        }
        b"VP8L" if data.len() > 5 && data[0] == 0x2f => {
            let bits = le32(&data[1..]);
            (bits >> 29 == 0).then_some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        _ => None,
    }
}
fn riff_chunk<'a>(input: &mut &'a [u8]) -> Option<(&'a [u8], &'a [u8])> {
    let kind = take(input, 4)?;
    let size = le32(take(input, 4)?) as usize;
    let data = take(input, size)?;
    if size % 2 == 1 && byte(input)? != 0 {
        return None;
    }
    Some((kind, data))
}
fn unknown_webp_chunk(kind: &[u8]) -> bool {
    !matches!(
        kind,
        b"VP8X" | b"VP8 " | b"VP8L" | b"ALPH" | b"ANIM" | b"ANMF" | b"ICCP" | b"EXIF" | b"XMP "
    )
}
#[derive(Default)]
struct WebpImage {
    dims: Option<(u32, u32)>,
    alpha: bool,
}
impl WebpImage {
    fn alpha_chunk(&mut self, data: &[u8], dims: (u32, u32)) -> Option<()> {
        let (&header, samples) = data.split_first()?;
        if self.dims.is_some()
            || self.alpha
            || samples.is_empty()
            || header & 0xc0 != 0
            || header & 3 > 1
            || (header >> 4) & 3 > 1
        {
            return None;
        }
        if header & 3 == 0 && samples.len() != dims.0.checked_mul(dims.1)? as usize {
            return None;
        }
        self.alpha = true;
        Some(())
    }
    fn bitstream(&mut self, kind: &[u8], data: &[u8]) -> Option<()> {
        if self.dims.is_some() {
            return None;
        }
        self.dims = Some(webp_frame(kind, data)?);
        if kind == b"VP8L" {
            if self.alpha {
                return None;
            }
            self.alpha = le32(&data[1..]) & (1 << 28) != 0;
        }
        Some(())
    }
}
// ANMF carries its own bounded RIFF subchunks. Check the frame envelope without
// constructing an animation canvas or decoding any frame's pixel codes.
fn animation_frame(mut payload: &[u8], canvas: (u32, u32)) -> Option<bool> {
    let h = take(&mut payload, 16)?;
    let dims = (1 + le24(&h[6..]), 1 + le24(&h[9..]));
    if 2 * le24(h) + dims.0 > canvas.0 || 2 * le24(&h[3..]) + dims.1 > canvas.1 || h[15] & 0xfc != 0
    {
        return None;
    }
    let mut image = WebpImage::default();
    while !payload.is_empty() {
        let (kind, data) = riff_chunk(&mut payload)?;
        match kind {
            b"ALPH" => image.alpha_chunk(data, dims)?,
            b"VP8 " | b"VP8L" => image.bitstream(kind, data)?,
            other if unknown_webp_chunk(other) => (),
            _ => return None,
        }
    }
    (image.dims == Some(dims)).then_some(image.alpha)
}
fn webp(mut input: &[u8]) -> Option<Variant> {
    if le32(take(&mut input, 4)?) as usize != input.len() || take(&mut input, 4)? != b"WEBP" {
        return None;
    }
    let mut canvas = None;
    let mut flags = 0;
    let mut seen = 0;
    let mut image = WebpImage::default();
    let mut animated_frame = false;
    let mut first = true;
    while !input.is_empty() {
        let (kind, data) = riff_chunk(&mut input)?;
        match kind {
            b"VP8X" if first && data.len() == 10 && data[0] & 0xc1 == 0 && data[1..4] == [0; 3] => {
                flags = data[0];
                let dims = (1 + le24(&data[4..]), 1 + le24(&data[7..]));
                dims.0.checked_mul(dims.1)?;
                canvas = Some(dims);
            }
            b"ANIM" if flags & 2 != 0 && seen & 2 == 0 && data.len() == 6 => seen |= 2,
            b"ANMF" if seen & 2 != 0 => {
                if animation_frame(data, canvas?)? {
                    seen |= 16;
                }
                animated_frame = true;
            }
            b"VP8 " | b"VP8L" if flags & 2 == 0 && (first || canvas.is_some()) => {
                image.bitstream(kind, data)?;
                if image.alpha {
                    seen |= 16;
                }
            }
            b"ALPH" if flags & 2 == 0 => image.alpha_chunk(data, canvas?)?,
            b"ICCP"
                if canvas.is_some()
                    && image.dims.is_none()
                    && !image.alpha
                    && seen & (32 | 2) == 0
                    && !data.is_empty() =>
            {
                seen |= 32
            }
            b"EXIF" if canvas.is_some() && !data.is_empty() => seen |= 8,
            b"XMP " if canvas.is_some() && !data.is_empty() => seen |= 4,
            other if canvas.is_some() && unknown_webp_chunk(other) => (),
            _ => return None,
        }
        first = false;
    }
    if canvas.is_some() && flags != seen {
        return None;
    }
    if animated_frame {
        return Some(Variant::Animated);
    }
    let dims = image.dims?;
    (canvas.is_none_or(|c| c == dims)).then_some(Variant::Still)
}

#[derive(Clone, Copy)]
pub(super) enum Container {
    Admitted(&'static str),
    Deferred(&'static str),
    Malformed,
}
impl Container {
    pub(super) fn media_type(self) -> &'static str {
        match self {
            Self::Admitted(m) | Self::Deferred(m) => m,
            Self::Malformed => "application/octet-stream",
        }
    }
    pub(super) fn admit(
        self,
        expected: Option<&str>,
    ) -> Result<&'static str, crate::MediaPlaceholder> {
        use crate::MediaPlaceholder::{InvalidData, NonEmbeddable};
        if expected.is_some_and(|e| e != self.media_type()) {
            return Err(InvalidData);
        }
        match self {
            Self::Admitted(m) => Ok(m),
            Self::Deferred(_) => Err(NonEmbeddable),
            Self::Malformed => Err(InvalidData),
        }
    }
}
pub(super) fn classify(data: &[u8]) -> Container {
    let (mime, variant) = if let Some(chunks) = data.strip_prefix(b"\x89PNG\r\n\x1a\n") {
        ("image/png", png(chunks, false).map(|(variant, _)| variant))
    } else if let Some(parts) = data.strip_prefix(&[0xff, 0xd8]) {
        ("image/jpeg", jpeg::check(parts).map(|_| Variant::Still))
    } else if let Some(blocks) = data
        .strip_prefix(b"GIF89a")
        .or_else(|| data.strip_prefix(b"GIF87a"))
    {
        ("image/gif", gif(blocks).map(|_| Variant::Still))
    } else if let Some(body) = data.strip_prefix(b"RIFF") {
        ("image/webp", webp(body))
    } else {
        return Container::Malformed;
    };
    match variant {
        Some(Variant::Still) => Container::Admitted(mime),
        Some(Variant::Animated) => Container::Deferred(mime),
        None => Container::Malformed,
    }
}
