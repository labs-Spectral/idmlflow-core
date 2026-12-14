//! Bounded inspection of Photoshop's saved composite, independent of the layer decoder.
use crate::{MediaPlaceholder, PsdCompositeMode};

pub(super) const MAX_INPUT: usize = 64 * 1024 * 1024;
const MAX_PIXELS: u64 = 25_000_000;
const MAX_DIMENSION: u32 = 30_000;
const MAX_LAYERS: u16 = 64;
const MAX_RESOURCES: usize = 4096;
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

fn unsupported_depth(message: &'static str) -> Refusal {
    Refusal(
        MediaPlaceholder::NonEmbeddable,
        "psd_unsupported_depth",
        message,
    )
}

fn unsupported_mode(message: &'static str) -> Refusal {
    Refusal(
        MediaPlaceholder::NonEmbeddable,
        "psd_unsupported_mode",
        message,
    )
}

const INVALID_ICC: Refusal = Refusal(
    MediaPlaceholder::InvalidData,
    "psd_invalid_icc_profile",
    "PSD ICC profile is malformed or incompatible with the composite color mode",
);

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

impl PsdCompositeMode {
    fn base_channels(self) -> u16 {
        match self {
            Self::Bitmap | Self::Grayscale => 1,
            Self::Rgb => 3,
            Self::Cmyk => 4,
        }
    }

    fn depth(self) -> u16 {
        match self {
            Self::Bitmap => 1,
            Self::Grayscale | Self::Rgb | Self::Cmyk => 8,
        }
    }

    fn icc_space(self) -> [u8; 4] {
        match self {
            Self::Bitmap | Self::Grayscale => *b"GRAY",
            Self::Rgb => *b"RGB ",
            Self::Cmyk => *b"CMYK",
        }
    }
}

fn color_mode(id: u16) -> Checked<PsdCompositeMode> {
    match id {
        0 => Ok(PsdCompositeMode::Bitmap),
        1 => Ok(PsdCompositeMode::Grayscale),
        2 => Err(unsupported_mode("Indexed PSD composites are not qualified")),
        3 => Ok(PsdCompositeMode::Rgb),
        4 => Ok(PsdCompositeMode::Cmyk),
        7 => Err(unsupported_mode(
            "Multichannel PSD composites are not qualified",
        )),
        8 => Err(unsupported_mode(
            "PSD duotone ink rendering is not qualified",
        )),
        9 => Err(unsupported_mode("Lab PSD composites are not qualified")),
        _ => Err(unsupported_mode(
            "PSD composite color mode is not qualified",
        )),
    }
}

#[derive(Default)]
struct ImageResources<'a> {
    icc: Option<&'a [u8]>,
    has_named_alpha: bool,
    photoshop_writer: bool,
}

fn is_photoshop_writer(mut data: &[u8]) -> bool {
    const WRITER: &[u8] = b"Adobe Photoshop";
    let Ok(length) = long(&mut data) else {
        return false;
    };
    let length = length as usize;
    if length != WRITER.len() && length != WRITER.len() + 1 {
        return false;
    }
    let Ok(name) = take(&mut data, length * 2) else {
        return false;
    };
    let (writer, terminator) = name.split_at(WRITER.len() * 2);
    (terminator.is_empty() || terminator == [0, 0])
        && writer
            .chunks_exact(2)
            .zip(WRITER)
            .all(|(unit, &byte)| unit == [0, byte])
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
                metadata.photoshop_writer = is_photoshop_writer(data);
            }
            ICC_PROFILE => {
                if data.len() > super::tiff::MAX_ICC {
                    return Err(budget("PSD ICC profile exceeds the image profile limit"));
                }
                if metadata.icc.replace(data).is_some() {
                    return Err(INVALID_ICC);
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
                return Err(unsupported_depth(
                    "PSD 16-bit or 32-bit layer data is outside the qualified depth",
                ));
            }
            _ => (),
        }
    }
    Err(budget("PSD exceeds the layer information record limit"))
}

fn check_rle_row(mut packed: &[u8], row_bytes: usize) -> Checked<()> {
    let mut remaining = row_bytes;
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

fn inspect_composite(
    mut data: &[u8],
    width: u32,
    height: u32,
    channels: u16,
    mode: PsdCompositeMode,
) -> Checked<()> {
    if data.len() <= 2 {
        return Err(MISSING_COMPOSITE);
    }
    let compression = word(&mut data)?;
    let rows = height as usize * usize::from(channels);
    let row_bytes = if mode == PsdCompositeMode::Bitmap {
        (width as usize).div_ceil(8)
    } else {
        width as usize
    };
    match compression {
        0 if data.len() == rows * row_bytes => (),
        1 => {
            let mut scanline_sizes = take(&mut data, rows * 2)?;
            while !scanline_sizes.is_empty() {
                let size = usize::from(word(&mut scanline_sizes)?);
                check_rle_row(take(&mut data, size)?, row_bytes)?;
            }
            if !data.is_empty() {
                return Err(INVALID);
            }
        }
        3 if mode == PsdCompositeMode::Bitmap => {
            return Err(unsupported("PSD Bitmap ZIP prediction is not qualified"));
        }
        2 | 3 => {
            // The worker inflates this zlib stream with a fixed-size composite bound and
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
    pub mode: PsdCompositeMode,
    pub composite_offset: usize,
    pub layer_section_offset: usize,
    pub layer_count: usize,
    pub alpha: bool,
    pub white_matte: bool,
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
    if width == 0 || height == 0 {
        return Err(INVALID);
    }
    if width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err(budget(
            "PSD width or height exceeds the image dimension limit",
        ));
    }
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(budget("PSD dimensions exceed the image pixel limit"));
    }
    let mode = color_mode(color)?;
    if depth != mode.depth() {
        return Err(unsupported_depth(if mode == PsdCompositeMode::Bitmap {
            "PSD Bitmap composite requires 1-bit samples"
        } else {
            "PSD Grayscale, RGB, and CMYK composites require 8-bit samples"
        }));
    }
    let base_channels = mode.base_channels();
    if !(base_channels..=56).contains(&channels) {
        return Err(INVALID);
    }
    if mode == PsdCompositeMode::Bitmap && channels != 1 {
        return Err(unsupported(
            "PSD Bitmap composite requires a single channel",
        ));
    }
    if !block(&mut remaining)?.is_empty() {
        return Err(INVALID);
    }
    let resources = inspect_resources(block(&mut remaining)?)?;
    let layer_section_offset = bytes.len() - remaining.len();
    let (layers, transparency_marker) = inspect_layers(block(&mut remaining)?)?;
    let marked_alpha = layers < 0 || transparency_marker;
    if marked_alpha && channels <= base_channels {
        return Err(INVALID);
    }
    let alpha = marked_alpha
        || (channels == base_channels + 1 && layers == 0 && !resources.has_named_alpha);
    inspect_composite(remaining, width, height, channels, mode)?;
    if mode == PsdCompositeMode::Cmyk && alpha {
        return Err(unsupported_mode(
            "CMYK PSD merged transparency requires separate qualification",
        ));
    }
    match resources.icc {
        Some(icc) if !super::tiff::valid_icc(icc, mode.icc_space()) => return Err(INVALID_ICC),
        None if mode == PsdCompositeMode::Cmyk => {
            return Err(Refusal(
                MediaPlaceholder::NonEmbeddable,
                "psd_icc_profile_required",
                "CMYK PSD requires an embedded CMYK ICC profile for conversion to sRGB",
            ));
        }
        _ => (),
    }
    Ok(Info {
        width,
        height,
        icc: resources.icc,
        mode,
        composite_offset: bytes.len() - remaining.len(),
        layer_section_offset,
        layer_count: usize::from(layers.unsigned_abs()),
        alpha,
        white_matte: mode == PsdCompositeMode::Grayscale && alpha && resources.photoshop_writer,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn append_block(target: &mut Vec<u8>, bytes: &[u8]) {
        target.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        target.extend_from_slice(bytes);
    }

    fn resource(id: u16, data: &[u8]) -> Vec<u8> {
        let mut bytes = b"8BIM".to_vec();
        bytes.extend_from_slice(&id.to_be_bytes());
        bytes.extend_from_slice(&[0; 2]); // Empty Pascal name and padding.
        append_block(&mut bytes, data);
        bytes.resize(bytes.len() + data.len() % 2, 0);
        bytes
    }

    fn version_info(has_composite: bool) -> Vec<u8> {
        let mut data = 1u32.to_be_bytes().to_vec();
        data.push(u8::from(has_composite));
        data.extend_from_slice(&[0; 12]); // The two empty strings and file version.
        resource(VERSION_INFO, &data)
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
    fn grayscale_uses_a_gray_profile_and_distinguishes_merged_alpha() {
        let profile = include_bytes!("../../../../../../tests/fixtures/images/gray.icc");
        let profile_resource = resource(ICC_PROFILE, profile);
        let mut opaque = fixture(1, &profile_resource, &[], &[0, 0, 18, 213]);
        opaque[25] = 1;
        let info = inspect(&opaque).unwrap();
        assert_eq!(info.mode, PsdCompositeMode::Grayscale);
        assert_eq!(info.icc, Some(profile.as_slice()));
        assert!(!info.alpha);

        let mut merged_alpha = fixture(3, &profile_resource, &layers(-1), &[0; 8]);
        merged_alpha[25] = 1;
        let info = inspect(&merged_alpha).unwrap();
        assert!(info.alpha);
        assert!(!info.white_matte);

        let mut version = vec![0, 0, 0, 1, 1];
        version.extend(15u32.to_be_bytes());
        for unit in "Adobe Photoshop".encode_utf16() {
            version.extend(unit.to_be_bytes());
        }
        version.extend([0; 8]); // Empty reader and file version.
        let mut adobe_resources = resource(VERSION_INFO, &version);
        adobe_resources.extend(&profile_resource);
        let mut adobe = fixture(3, &adobe_resources, &layers(-1), &[0; 8]);
        adobe[25] = 1;
        let info = inspect(&adobe).unwrap();
        assert!(info.alpha);
        assert!(info.white_matte);

        let mut named_channel = resource(1006, b"\x04Mask");
        named_channel.extend(profile_resource);
        let mut flat_named = fixture(2, &named_channel, &[], &[0; 6]);
        flat_named[25] = 1;
        assert!(!inspect(&flat_named).unwrap().alpha);

        let mut invalid_profile = profile.to_vec();
        invalid_profile[136..140].copy_from_slice(&u32::MAX.to_be_bytes());
        let mut malformed = fixture(1, &resource(ICC_PROFILE, &invalid_profile), &[], &[0; 4]);
        malformed[25] = 1;
        assert_eq!(inspect(&malformed).unwrap_err(), INVALID_ICC);
    }

    #[test]
    fn bitmap_checks_partial_bytes_at_the_end_of_each_composite_row() {
        let packed = [0, 0, 0xa0, 0x18, 0x50, 0xe0];
        let mut raw = fixture(1, &[], &[], &packed);
        raw[14..18].copy_from_slice(&2u32.to_be_bytes());
        raw[18..22].copy_from_slice(&13u32.to_be_bytes());
        raw[23] = 1;
        raw[25] = 0;
        let info = inspect(&raw).unwrap();
        assert_eq!((info.width, info.height), (13, 2));
        assert_eq!(info.mode, PsdCompositeMode::Bitmap);
        assert!(!info.alpha);
        assert_eq!(inspect(&raw[..raw.len() - 1]).unwrap_err(), INVALID);

        let composite_offset = info.composite_offset;
        raw.truncate(composite_offset);
        // Two rows, each encoded as its own two-byte PackBits literal.
        raw.extend([0, 1, 0, 3, 0, 3, 1, 0xa0, 0x18, 1, 0x50, 0xe0]);
        assert!(inspect(&raw).is_ok());
        raw[composite_offset + 6] = 2;
        assert_eq!(inspect(&raw).unwrap_err(), INVALID);
    }

    #[test]
    fn cmyk_requires_an_embedded_matching_profile() {
        let mut unprofiled = fixture(4, &[], &[], &[0; 10]);
        unprofiled[25] = 4;
        assert_eq!(
            inspect(&unprofiled).unwrap_err().1,
            "psd_icc_profile_required"
        );

        let mut merged_alpha = fixture(5, &[], &layers(-1), &[0; 12]);
        merged_alpha[25] = 4;
        assert_eq!(
            inspect(&merged_alpha).unwrap_err().1,
            "psd_unsupported_mode"
        );

        let profile = include_bytes!("../../../../../../tests/fixtures/images/gray.icc");
        let mut wrong_space = fixture(4, &resource(ICC_PROFILE, profile), &[], &[0; 10]);
        wrong_space[25] = 4;
        assert_eq!(inspect(&wrong_space).unwrap_err(), INVALID_ICC);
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
        assert_eq!(inspect(&bytes).unwrap_err().1, "psd_unsupported_depth");
        bytes[23] = 8;
        for mode in [2, 7, 8, 9] {
            bytes[25] = mode;
            assert_eq!(inspect(&bytes).unwrap_err().1, "psd_unsupported_mode");
        }
        bytes[25] = 3;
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
