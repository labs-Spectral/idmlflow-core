//! Bounded inspection of one classic TIFF image directory before codec acquisition.
use crate::MediaPlaceholder;

pub(super) const MAX_INPUT: usize = 64 * 1024 * 1024;
pub(super) const MAX_ICC: usize = 4 * 1024 * 1024;
const MAX_PIXELS: u64 = 25_000_000;
const MAX_FIELDS: usize = 4096;
const TAGS: [u16; 27] = [
    254, 255, 256, 257, 258, 259, 262, 273, 274, 277, 278, 279, 284, 320, 322, 323, 324, 325, 332,
    333, 334, 336, 338, 339, 32997, 32998, 34675,
];

#[derive(Clone, Copy)]
pub(super) struct Refusal(pub MediaPlaceholder, pub &'static str, pub &'static str);
const MALFORMED: Refusal = Refusal(
    MediaPlaceholder::InvalidData,
    "image_conversion_refused",
    "Malformed TIFF metadata",
);
fn unsupported(why: &'static str) -> Refusal {
    Refusal(
        MediaPlaceholder::NonEmbeddable,
        "image_conversion_refused",
        why,
    )
}
fn budget(why: &'static str) -> Refusal {
    Refusal(MediaPlaceholder::Budget, "tiff_budget_exceeded", why)
}
const UNSUPPORTED_DEPTH: Refusal = Refusal(
    MediaPlaceholder::NonEmbeddable,
    "tiff_unsupported_depth",
    "Unsupported TIFF sample precision",
);
const INVALID_ICC: Refusal = Refusal(
    MediaPlaceholder::InvalidData,
    "tiff_invalid_icc_profile",
    "TIFF ICC profile is malformed or incompatible with its samples",
);
type Checked<T> = std::result::Result<T, Refusal>;

#[derive(Clone, Copy)]
enum Endian {
    Little,
    Big,
}
impl Endian {
    fn u16(self, bytes: &[u8]) -> u16 {
        let bytes = *bytes.first_chunk().expect("bounded TIFF short");
        match self {
            Self::Little => u16::from_le_bytes(bytes),
            Self::Big => u16::from_be_bytes(bytes),
        }
    }
    fn u32(self, bytes: &[u8]) -> u32 {
        let bytes = *bytes.first_chunk().expect("bounded TIFF long");
        match self {
            Self::Little => u32::from_le_bytes(bytes),
            Self::Big => u32::from_be_bytes(bytes),
        }
    }
}

#[derive(Clone, Copy)]
struct Field<'a> {
    kind: u16,
    count: usize,
    data: &'a [u8],
    order: Endian,
}
impl Field<'_> {
    fn numbers(self) -> Checked<impl ExactSizeIterator<Item = u32>> {
        let size = match self.kind {
            3 => 2,
            4 => 4,
            _ => return Err(MALFORMED),
        };
        Ok(self.data.chunks_exact(size).map(move |bytes| {
            if size == 2 {
                u32::from(self.order.u16(bytes))
            } else {
                self.order.u32(bytes)
            }
        }))
    }
    fn scalar(self) -> Checked<u32> {
        if self.count != 1 {
            return Err(MALFORMED);
        }
        self.numbers()?.next().ok_or(MALFORMED)
    }
}

fn at(bytes: &[u8], offset: usize, length: usize) -> Checked<&[u8]> {
    bytes
        .get(offset..offset.checked_add(length).ok_or(MALFORMED)?)
        .ok_or(MALFORMED)
}
fn directory(bytes: &[u8], order: Endian, offset: usize) -> Checked<(&[u8], u32)> {
    if offset < 8 || offset % 2 != 0 {
        return Err(MALFORMED);
    }
    let count = usize::from(order.u16(at(bytes, offset, 2)?));
    if count > MAX_FIELDS {
        return Err(MALFORMED);
    }
    let len = 12 * count;
    let table = at(bytes, offset, 2 + len + 4)?;
    Ok((&table[2..2 + len], order.u32(&table[2 + len..])))
}
fn field<'a>(bytes: &'a [u8], order: Endian, row: &'a [u8]) -> Checked<Field<'a>> {
    let kind = order.u16(&row[2..]);
    let count = order.u32(&row[4..]) as usize;
    let size = match kind {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 | 13 => 4,
        5 | 10 | 12 => 8,
        _ => return Err(MALFORMED),
    };
    let len = count.checked_mul(size).ok_or(MALFORMED)?;
    if len > 4 {
        let offset = order.u32(&row[8..]) as usize;
        if offset < 8 {
            return Err(MALFORMED);
        }
        return Ok(Field {
            kind,
            count,
            data: at(bytes, offset, len)?,
            order,
        });
    }
    // The inline value is borrowed from the directory row.
    Ok(Field {
        kind,
        count,
        data: &row[8..8 + len],
        order,
    })
}

pub(super) struct Metadata<'a> {
    pub width: u32,
    pub height: u32,
    pub orientation: u32,
    pub icc: Option<&'a [u8]>,
    pub cmyk: bool,
}

/// Check display profile structure before passing ICC data to a codec.
pub(super) fn valid_icc(profile: &[u8], space: [u8; 4]) -> bool {
    let number = |data: &[u8]| u32::from_be_bytes(*data.first_chunk().unwrap()) as usize;
    if profile.len() < 132
        || number(profile) != profile.len()
        || !matches!(&profile[12..16], b"scnr" | b"mntr" | b"prtr" | b"spac")
        || profile[16..20] != space
        || !matches!(&profile[20..24], b"XYZ " | b"Lab ")
        || &profile[36..40] != b"acsp"
    {
        return false;
    }
    let tags = number(&profile[128..]);
    if tags == 0 || tags > (profile.len() - 132) / 12 {
        return false;
    }
    let table_end = 132 + tags * 12;
    let mut gray_curve = false;
    for row in profile[132..table_end].chunks_exact(12) {
        let offset = number(&row[4..]);
        let size = number(&row[8..]);
        if !offset.is_multiple_of(4)
            || offset < table_end
            || size < 8
            || offset > profile.len()
            || size > profile.len() - offset
        {
            return false;
        }
        let name = &row[..4];
        if matches!(name, b"kTRC" | b"rTRC" | b"gTRC" | b"bTRC") {
            let curve = &profile[offset..offset + size];
            if size < 12
                || !match &curve[..4] {
                    b"curv" => number(&curve[8..]) <= (size - 12) / 2,
                    b"para" if curve[8] == 0 => [1, 3, 4, 5, 7]
                        .get(curve[9] as usize)
                        .is_some_and(|parameters| *parameters <= (size - 12) / 4),
                    _ => false,
                }
            {
                return false;
            }
            gray_curve |= name == b"kTRC";
        }
    }
    space != *b"GRAY" || gray_curve
}

pub(super) fn is_tiff(bytes: &[u8]) -> bool {
    matches!(
        bytes.get(..4),
        Some(b"II\x2a\0" | b"MM\0\x2a" | b"II\x2b\0" | b"MM\0\x2b")
    )
}

pub(super) fn inspect(bytes: &[u8]) -> Checked<Metadata<'_>> {
    if bytes.len() > MAX_INPUT {
        return Err(budget("TIFF source exceeds the image byte limit"));
    }
    let order = match bytes.get(..4) {
        Some(b"II\x2a\0") => Endian::Little,
        Some(b"MM\0\x2a") => Endian::Big,
        Some(b"II\x2b\0" | b"MM\0\x2b") => return Err(unsupported("BigTIFF is unsupported")),
        _ => return Err(MALFORMED),
    };
    let (rows, next) = directory(bytes, order, order.u32(at(bytes, 4, 4)?) as usize)?;
    if next != 0 {
        return Err(unsupported("TIFF contains more than one image directory"));
    }
    let mut fields = [None; TAGS.len()];
    for row in rows.chunks_exact(12) {
        let tag = order.u16(row);
        if tag == 34675 && u64::from(order.u32(&row[4..])) > MAX_ICC as u64 {
            return Err(budget("TIFF ICC profile exceeds the image profile limit"));
        }
        let entry = field(bytes, order, row)?;
        if let Ok(i) = TAGS.binary_search(&tag) {
            if fields[i].replace(entry).is_some() {
                return Err(MALFORMED);
            }
        } else if tag == 330 && entry.count != 0 {
            return Err(unsupported("TIFF contains subsidiary image directories"));
        } else if tag == 34665 {
            // EXIF is descriptive metadata. The top-level next-IFD pointer determines pages.
            if entry.count != 1 || !matches!(entry.kind, 4 | 13) {
                return Err(MALFORMED);
            }
            directory(bytes, order, order.u32(entry.data) as usize)?;
        }
    }
    let get = |tag| fields[TAGS.binary_search(&tag).expect("known TIFF tag")];
    let scalar = |tag, default| get(tag).map_or(Ok(default), Field::scalar);
    let width = scalar(256, 0)?;
    let height = scalar(257, 0)?;
    let orientation = scalar(274, 1)?;
    if scalar(32997, 1)? != 1 || scalar(32998, 1)? != 1 {
        return Err(unsupported("TIFF image and tile depth must be one"));
    }
    if width == 0 || height == 0 || !(1..=8).contains(&orientation) {
        return Err(MALFORMED);
    }
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(budget("TIFF dimensions exceed the image pixel limit"));
    }
    if scalar(254, 0)? & 5 != 0 || !matches!(scalar(255, 1)?, 1 | 3) {
        return Err(unsupported(
            "Reduced images and transparency masks are unsupported TIFF sources",
        ));
    }
    let color = scalar(262, u32::MAX)?;
    let cmyk = color == 5;
    let channels = match color {
        0 | 1 | 3 => 1,
        2 => 3,
        5 => {
            // InkSet defaults to process CMYK. Ink names identify a separate ink system.
            if scalar(332, 1)? != 1 || get(333).is_some() || scalar(334, 4)? != 4 {
                return Err(Refusal(
                    MediaPlaceholder::NonEmbeddable,
                    "tiff_named_inks_unsupported",
                    "TIFF ink separations other than the four process CMYK inks are unsupported",
                ));
            }
            if let Some(range) = get(336) {
                let standard = match range.kind {
                    1 => range.data == [0, 255],
                    3 => range.numbers()?.eq([0, 255]),
                    _ => return Err(MALFORMED),
                };
                if !standard {
                    return Err(unsupported("TIFF CMYK must use the standard ink dot range"));
                }
            }
            4
        }
        _ => {
            return Err(Refusal(
                MediaPlaceholder::NonEmbeddable,
                "tiff_unsupported_mode",
                "Unsupported TIFF photometric interpretation",
            ));
        }
    };
    let samples = scalar(277, 1)?;
    match (samples.checked_sub(channels), get(338)) {
        (Some(0), None) => (),
        (Some(1), Some(alpha)) if !cmyk && matches!(alpha.scalar()?, 1 | 2) => (),
        _ if cmyk => {
            return Err(unsupported(
                "TIFF CMYK requires four ink channels without alpha",
            ));
        }
        _ => return Err(unsupported("Unsupported TIFF sample or alpha layout")),
    }
    let depth = if let Some(bits) = get(258) {
        let mut values = bits.numbers()?;
        if values.len() != samples as usize {
            return Err(MALFORMED);
        }
        let depth = values.next().ok_or(MALFORMED)?;
        if !(1..=8).contains(&depth) || values.any(|n| n != depth) {
            return Err(UNSUPPORTED_DEPTH);
        }
        depth
    } else {
        1
    };
    if cmyk && depth != 8 {
        return Err(Refusal(
            MediaPlaceholder::NonEmbeddable,
            "tiff_unsupported_depth",
            "TIFF CMYK requires 8-bit samples",
        ));
    }
    if let Some(format) = get(339) {
        let mut values = format.numbers()?;
        if values.len() != samples as usize {
            return Err(MALFORMED);
        }
        if values.any(|n| n != 1) {
            return Err(unsupported(
                "Only unsigned integer TIFF samples are supported",
            ));
        }
    }
    if color == 3 {
        let map = get(320).ok_or(MALFORMED)?;
        if map.kind != 3 || map.count != 3 << depth {
            return Err(MALFORMED);
        }
        if map.numbers()?.any(|value| !value.is_multiple_of(257)) {
            return Err(unsupported("Unsupported TIFF palette channel precision"));
        }
    }
    let icc = get(34675)
        .map(|icc| {
            let space = match color {
                0 | 1 => *b"GRAY",
                2 => *b"RGB ",
                5 => *b"CMYK",
                _ => return Err(unsupported("ICC profiles on palette TIFFs are unsupported")),
            };
            if !matches!(icc.kind, 1 | 7) || !valid_icc(icc.data, space) {
                return Err(INVALID_ICC);
            }
            Ok(icc.data)
        })
        .transpose()?;
    if cmyk && icc.is_none() {
        return Err(Refusal(
            MediaPlaceholder::NonEmbeddable,
            "tiff_missing_icc_profile",
            "TIFF CMYK requires an embedded CMYK ICC profile",
        ));
    }
    let planes = match scalar(284, 1)? {
        1 => 1,
        2 => u64::from(samples),
        _ => return Err(unsupported("Unsupported TIFF planar arrangement")),
    };
    let (offsets, counts, segments) = match (get(273), get(279), get(324), get(325)) {
        (Some(offsets), Some(counts), None, None) => {
            let rows = scalar(278, u32::MAX)?;
            if rows == 0 {
                return Err(MALFORMED);
            }
            (offsets, counts, u64::from(height.div_ceil(rows)))
        }
        (None, None, Some(offsets), Some(counts)) => {
            let w = scalar(322, 0)?;
            let h = scalar(323, 0)?;
            if w == 0 || h == 0 {
                return Err(MALFORMED);
            }
            if u64::from(w) * u64::from(h) > MAX_PIXELS {
                return Err(budget("TIFF tile dimensions exceed the image pixel limit"));
            }
            (
                offsets,
                counts,
                u64::from(width.div_ceil(w)) * u64::from(height.div_ceil(h)),
            )
        }
        _ => return Err(MALFORMED),
    };
    let offsets = offsets.numbers()?;
    let counts = counts.numbers()?;
    if offsets.len() as u64 != segments * planes || offsets.len() != counts.len() {
        return Err(MALFORMED);
    }
    for (offset, len) in offsets.zip(counts) {
        if offset < 8 || len == 0 {
            return Err(MALFORMED);
        }
        at(bytes, offset as usize, len as usize)?;
    }
    Ok(Metadata {
        width,
        height,
        orientation,
        icc,
        cmyk,
    })
}
