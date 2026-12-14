//! Bounded inspection of Photoshop's saved composite, independent of the layer decoder.
use crate::MediaPlaceholder;

pub(super) const MAX_INPUT: usize = 64 * 1024 * 1024;
const MAX_PIXELS: u64 = 25_000_000;
const MAX_DIMENSION: u32 = 30_000;
const MAX_LAYERS: u16 = 64;
const MAX_RESOURCES: usize = 4096;
const RGB: u16 = 3;
const ICC_PROFILE: u16 = 1039;
const VERSION_INFO: u16 = 1057;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Refusal(pub MediaPlaceholder, pub &'static str, pub &'static str);

const INVALID: Refusal = Refusal(
    MediaPlaceholder::InvalidData,
    "psd_invalid_data",
    "Malformed PSD metadata or composite image data",
);
const MISSING_COMPOSITE: Refusal = Refusal(
    MediaPlaceholder::NonEmbeddable,
    "psd_composite_missing",
    "PSD has no saved composite image",
);

fn unsupported(message: &'static str) -> Refusal {
    Refusal(
        MediaPlaceholder::NonEmbeddable,
        "psd_unsupported_profile",
        message,
    )
}

fn budget(message: &'static str) -> Refusal {
    Refusal(MediaPlaceholder::Budget, "psd_limit_exceeded", message)
}

type Checked<T> = Result<T, Refusal>;

fn take<'a>(bytes: &mut &'a [u8], count: usize) -> Checked<&'a [u8]> {
    let (field, remaining) = bytes.split_at_checked(count).ok_or(INVALID)?;
    *bytes = remaining;
    Ok(field)
}

fn word(bytes: &mut &[u8]) -> Checked<u16> {
    Ok(u16::from_be_bytes(
        *take(bytes, 2)?.first_chunk().expect("two PSD bytes"),
    ))
}

fn long(bytes: &mut &[u8]) -> Checked<u32> {
    Ok(u32::from_be_bytes(
        *take(bytes, 4)?.first_chunk().expect("four PSD bytes"),
    ))
}

fn block<'a>(bytes: &mut &'a [u8]) -> Checked<&'a [u8]> {
    let length = long(bytes)? as usize;
    take(bytes, length)
}

#[derive(Default)]
struct ImageResources<'a> {
    icc: Option<&'a [u8]>,
    has_named_alpha: bool,
}

fn inspect_resources(mut bytes: &[u8]) -> Checked<ImageResources<'_>> {
    let mut metadata = ImageResources::default();
    let mut has_real_merged_data = None;
    for _ in 0..MAX_RESOURCES {
        if bytes.is_empty() {
            return Ok(metadata);
        }
        if take(&mut bytes, 4)? != b"8BIM" {
            return Err(INVALID);
        }
        let id = word(&mut bytes)?;
        let name_length = usize::from(take(&mut bytes, 1)?[0]) + 1;
        take(&mut bytes, name_length.next_multiple_of(2) - 1)?;
        let mut data = block(&mut bytes)?;
        take(&mut bytes, data.len() % 2)?;
        match id {
            VERSION_INFO => {
                let version = long(&mut data)?;
                let merged = take(&mut data, 1)?[0];
                if version != 1 || merged > 1 || has_real_merged_data.replace(merged).is_some() {
                    return Err(INVALID);
                }
                if merged == 0 {
                    return Err(MISSING_COMPOSITE);
                }
            }
            ICC_PROFILE => {
                if data.len() > super::tiff::MAX_ICC {
                    return Err(budget("PSD ICC profile exceeds the image profile limit"));
                }
                if metadata.icc.replace(data).is_some() {
                    return Err(INVALID);
                }
                if data.len() < 132 || data.get(16..20) != Some(b"RGB ") {
                    return Err(unsupported("PSD ICC profile is not an RGB profile"));
                }
                let length = data.len();
                if long(&mut data)? as usize != length || data.get(32..36) != Some(b"acsp") {
                    return Err(INVALID);
                }
            }
            // Pascal and Unicode names identify saved alpha channels other than the merged alpha.
            1006 | 1045 => metadata.has_named_alpha |= !data.is_empty(),
            _ => (),
        }
    }
    if bytes.is_empty() {
        return Ok(metadata);
    }
    Err(budget("PSD exceeds the image resource record limit"))
}

fn layer_count(mut data: &[u8]) -> Checked<i16> {
    if data.is_empty() {
        return Ok(0);
    }
    let count = word(&mut data)? as i16;
    if count.unsigned_abs() > MAX_LAYERS {
        return Err(budget("PSD exceeds the layer count limit"));
    }
    // Each layer has bounds, a channel count, blend fields and a length for its extra data.
    if data.len() < usize::from(count.unsigned_abs()) * 34 {
        return Err(INVALID);
    }
    Ok(count)
}

fn inspect_layers(mut bytes: &[u8]) -> Checked<(i16, bool)> {
    if bytes.is_empty() {
        return Ok((0, false));
    }
    let mut count = layer_count(block(&mut bytes)?)?;
    if !bytes.is_empty() && !matches!(bytes.get(..4), Some(b"8BIM" | b"8B64")) {
        block(&mut bytes)?; // Global layer mask.
    }
    let mut transparent = false;
    let mut tagged_layers = false;
    for _ in 0..MAX_RESOURCES {
        if bytes.len() < 4 && bytes.iter().all(|&value| value == 0) {
            return Ok((count, transparent));
        }
        if !matches!(take(&mut bytes, 4)?, b"8BIM" | b"8B64") {
            return Err(INVALID);
        }
        let key = take(&mut bytes, 4)?;
        let data = block(&mut bytes)?;
        let padding = data.len().next_multiple_of(4) - data.len();
        let next_after_padding = bytes.get(padding..);
        // Document-level tags also occur with even-byte padding already in the recorded length.
        if padding > 0
            && next_after_padding.is_some_and(|next| {
                next.is_empty() || matches!(next.get(..4), Some(b"8BIM" | b"8B64"))
            })
            && bytes[..padding].iter().all(|&value| value == 0)
        {
            take(&mut bytes, padding)?;
        }
        match key {
            b"Layr" if count == 0 && !tagged_layers => {
                count = layer_count(data)?;
                tagged_layers = true;
            }
            b"Mtrn" if data.is_empty() => transparent = true,
            b"Layr" | b"Mtrn" => return Err(INVALID),
            b"Lr16" | b"Lr32" => {
                return Err(unsupported(
                    "PSD layer depth is outside the RGB 8-bit profile",
                ));
            }
            _ => (),
        }
    }
    Err(budget("PSD exceeds the layer information record limit"))
}

fn check_rle_row(mut packed: &[u8], width: usize) -> Checked<()> {
    let mut remaining = width;
    while let Some((&marker, data)) = packed.split_first() {
        packed = data;
        let len = match marker {
            0..=127 => {
                let len = usize::from(marker) + 1;
                take(&mut packed, len)?;
                len
            }
            128 => continue, // PackBits no-op.
            _ => {
                take(&mut packed, 1)?;
                257 - usize::from(marker)
            }
        };
        remaining = remaining.checked_sub(len).ok_or(INVALID)?;
    }
    if remaining != 0 {
        return Err(INVALID);
    }
    Ok(())
}

fn inspect_composite(mut data: &[u8], width: u32, height: u32, channels: u16) -> Checked<()> {
    if data.len() <= 2 {
        return Err(MISSING_COMPOSITE);
    }
    let compression = word(&mut data)?;
    let rows = height as usize * usize::from(channels);
    let width = width as usize;
    match compression {
        0 if data.len() == rows * width => (),
        1 => {
            let mut scanline_sizes = take(&mut data, rows * 2)?;
            while !scanline_sizes.is_empty() {
                let size = usize::from(word(&mut scanline_sizes)?);
                check_rle_row(take(&mut data, size)?, width)?;
            }
            if !data.is_empty() {
                return Err(INVALID);
            }
        }
        2 | 3 => {
            // The worker inflates this zlib stream into a fixed-size RGB(A) buffer and
            // rejects wrong lengths and checksums before passing a raw composite to the codec.
            let header = u16::from_be_bytes(*data.first_chunk().ok_or(INVALID)?);
            if data.len() < 8
                || data[0] & 0x0f != 8
                || data[0] >> 4 > 7
                || data[1] & 0x20 != 0
                || !header.is_multiple_of(31)
            {
                return Err(INVALID);
            }
        }
        0 => return Err(INVALID),
        _ => return Err(unsupported("PSD composite compression is unsupported")),
    }
    Ok(())
}

#[derive(Debug)]
pub(super) struct Info<'a> {
    pub width: u32,
    pub height: u32,
    pub icc: Option<&'a [u8]>,
    pub composite_offset: usize,
    pub layer_section_offset: usize,
    pub layer_count: usize,
    pub alpha: bool,
}

pub(super) fn inspect(bytes: &[u8]) -> Checked<Info<'_>> {
    if bytes.len() > MAX_INPUT {
        return Err(budget("PSD source exceeds the image byte limit"));
    }
    let mut remaining = bytes;
    if take(&mut remaining, 4)? != b"8BPS" {
        return Err(INVALID);
    }
    match word(&mut remaining)? {
        1 => (),
        2 => return Err(unsupported("PSB is outside the PSD conversion profile")),
        _ => return Err(INVALID),
    }
    if take(&mut remaining, 6)? != [0; 6] {
        return Err(INVALID);
    }
    let channels = word(&mut remaining)?;
    let height = long(&mut remaining)?;
    let width = long(&mut remaining)?;
    let depth = word(&mut remaining)?;
    let color = word(&mut remaining)?;
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err(INVALID);
    }
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(budget("PSD dimensions exceed the image pixel limit"));
    }
    if depth != 8 || color != RGB || !(3..=56).contains(&channels) {
        return Err(unsupported(
            "PSD requires RGB 8-bit samples and a valid channel count",
        ));
    }
    if !block(&mut remaining)?.is_empty() {
        return Err(INVALID);
    }
    let resources = inspect_resources(block(&mut remaining)?)?;
    let layer_section_offset = bytes.len() - remaining.len();
    let (layers, transparency_marker) = inspect_layers(block(&mut remaining)?)?;
    if (layers < 0 || transparency_marker) && channels < 4 {
        return Err(INVALID);
    }
    let alpha = layers < 0
        || transparency_marker
        || (channels == 4 && layers == 0 && !resources.has_named_alpha);
    inspect_composite(remaining, width, height, channels)?;
    Ok(Info {
        width,
        height,
        icc: resources.icc,
        composite_offset: bytes.len() - remaining.len(),
        layer_section_offset,
        layer_count: usize::from(layers.unsigned_abs()),
        alpha,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn append_block(target: &mut Vec<u8>, bytes: &[u8]) {
        target.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        target.extend_from_slice(bytes);
    }

    fn version_info(has_composite: bool) -> Vec<u8> {
        let mut bytes = b"8BIM\x04\x21\0\0".to_vec();
        let mut data = 1u32.to_be_bytes().to_vec();
        data.push(u8::from(has_composite));
        data.extend_from_slice(&[0; 12]); // The two empty strings and file version.
        append_block(&mut bytes, &data);
        bytes.push(0);
        bytes
    }

    fn layers(count: i16) -> Vec<u8> {
        let mut result = Vec::new();
        let mut info = count.to_be_bytes().to_vec();
        // Slots suffice here because the codec never sees layer records.
        info.resize(2 + usize::from(count.unsigned_abs()) * 34, 0);
        append_block(&mut result, &info);
        append_block(&mut result, &[]);
        result
    }

    fn fixture(channels: u16, resources: &[u8], layers: &[u8], composite: &[u8]) -> Vec<u8> {
        let mut bytes = b"8BPS\0\x01\0\0\0\0\0\0".to_vec();
        bytes.extend_from_slice(&channels.to_be_bytes());
        bytes.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 2, 0, 8, 0, 3]);
        append_block(&mut bytes, &[]);
        append_block(&mut bytes, resources);
        append_block(&mut bytes, layers);
        bytes.extend_from_slice(composite);
        bytes
    }

    #[test]
    fn raw_composite_metadata_distinguishes_transparency_from_saved_channels() {
        let composite = [0; 10];
        let layer_data = layers(-1);
        let bytes = fixture(4, &version_info(true), &layer_data, &composite);
        let info = inspect(&bytes).unwrap();
        assert_eq!((info.width, info.height), (2, 1));
        assert_eq!(info.layer_count, 1);
        let with_mask = fixture(5, &[], &layers(-1), &[0; 12]);
        assert!(inspect(&with_mask).unwrap().alpha);

        assert!(info.alpha);
        assert_eq!(&bytes[info.composite_offset..], &composite);
        assert_eq!(
            &bytes[info.layer_section_offset + 4..info.composite_offset],
            layer_data,
        );

        // An alpha channel saved as a selection mask does not make an RGB image transparent.
        let bytes = fixture(4, &[], &layers(1), &composite);
        assert!(!inspect(&bytes).unwrap().alpha);
        let flat = fixture(4, &[], &[], &composite);
        assert!(inspect(&flat).unwrap().alpha);
    }

    #[test]
    fn absence_wins_over_plausible_pixels_and_removes_the_layer_fallback() {
        let has_merge_disabled = fixture(3, &version_info(false), &layers(1), &[0; 8]);
        let last_section_absent = fixture(3, &version_info(true), &layers(1), &[]);
        assert_eq!(inspect(&has_merge_disabled).unwrap_err(), MISSING_COMPOSITE);
        assert_eq!(
            inspect(&last_section_absent).unwrap_err(),
            MISSING_COMPOSITE
        );
    }

    #[test]
    fn rle_composite_check_requires_complete_scanlines_and_bounds() {
        let mut data = [0, 1, 0, 2, 0, 3, 0, 2, 255, 11, 1, 12, 13, 255, 14];
        assert!(inspect(&fixture(3, &[], &[], &data)).is_ok());
        data[8] = 254; // This run would expand past the declared width.
        assert_eq!(inspect(&fixture(3, &[], &[], &data)).unwrap_err(), INVALID);
        data[8] = 255;
        assert_eq!(
            inspect(&fixture(3, &[], &[], &data[..14])).unwrap_err(),
            INVALID
        );
    }

    #[test]
    fn unsupported_profiles_and_budget_refusals_are_distinct() {
        let mut bytes = fixture(3, &[], &[], &[0; 8]);
        bytes[5] = 2;
        assert_eq!(inspect(&bytes).unwrap_err().1, "psd_unsupported_profile");
        bytes[5] = 1;
        bytes[23] = 16;
        assert_eq!(inspect(&bytes).unwrap_err().1, "psd_unsupported_profile");
        bytes[23] = 8;
        bytes[14..18].copy_from_slice(&10_000u32.to_be_bytes());
        bytes[18..22].copy_from_slice(&10_000u32.to_be_bytes());
        assert_eq!(inspect(&bytes).unwrap_err().0, MediaPlaceholder::Budget);

        let too_many_layers = fixture(3, &[], &layers(MAX_LAYERS as i16 + 1), &[0; 8]);
        assert_eq!(
            inspect(&too_many_layers).unwrap_err().1,
            "psd_limit_exceeded"
        );
    }
}
