//! Source- and generation-bound receipt admission for opt-in image derivatives.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use flate2::{Decompress, FlushDecompress, Status};

const CONVERTER: &str = "imagemagick-wasm";
const CONVERTER_VERSION: &str = "0.0.46";
const ASSET_SHA256: &str = "9d4d47d8cce4317c8dd2c05a57d896d71d99af454ac5d2ab51b43058cee417ae";
const MAX_OUTPUT: usize = 64 * 1024 * 1024;
const ICC_BUFFER: usize = 8192;
const ICC_COLOR_START: u64 = 16;
const ICC_COLOR_END: u64 = 20;
const PNG_COLOR_TYPE_OFFSET: usize = 25;

fn icc_matches(input: &[u8], len: u64, hash: &str, png_color_type: u8) -> bool {
    let mut decoder = Decompress::new(true);
    let mut digest = Sha256::new();
    let mut buffer = [0; ICC_BUFFER];
    let mut color_space = [0; 4];
    loop {
        let read = decoder.total_in();
        let written = decoder.total_out();
        let Ok(status) =
            decoder.decompress(&input[read as usize..], &mut buffer, FlushDecompress::None)
        else {
            return false;
        };
        let total = decoder.total_out();
        if total > len {
            return false;
        }
        digest.update(&buffer[..(total - written) as usize]);
        let start = written.max(ICC_COLOR_START);
        let end = total.min(ICC_COLOR_END);
        if start < end {
            color_space[(start - ICC_COLOR_START) as usize..(end - ICC_COLOR_START) as usize]
                .copy_from_slice(&buffer[(start - written) as usize..(end - written) as usize]);
        }
        if status == Status::StreamEnd {
            let compatible = matches!(
                (&color_space, png_color_type),
                (b"GRAY", 0 | 4) | (b"RGB ", 2 | 3 | 6)
            );
            return decoder.total_in() == input.len() as u64
                && total == len
                && compatible
                && format!("{:x}", digest.finalize()) == hash;
        }
        if decoder.total_in() == read && total == written {
            return false;
        }
    }
}

#[derive(Clone, PartialEq, Eq, serde::Serialize)]
#[serde(untagged)]
pub(crate) enum ImageDerivative {
    Verified(ImageDerivativeReceipt),
    Refused(ImageDerivativeRefusalReason),
}

fn stale_derivative() -> EngineError {
    EngineError::new(
        "stale_image_derivative",
        "media",
        "Image derivative does not match the live preparation",
    )
}

pub(crate) fn validate_image_refusal(
    preparation: &ProjectionPreparation,
    refusal: &ImageDerivativeRefusal,
) -> Result<usize> {
    if refusal.preparation != preparation.id
        || refusal.generation != preparation.generation
        || refusal.model_hash != preparation.model_hash
        || refusal.profile_hash != preparation.profile_hash
    {
        return Err(stale_derivative());
    }
    let index = usize::try_from(refusal.index.get()).map_err(|_| stale_derivative())?;
    let request = preparation
        .image_requests
        .get(index)
        .ok_or_else(stale_derivative)?;
    if refusal.source_sha256 != request.source_sha256
        || request.recipe != ImageConversionRecipe::PsdToPngV1
    {
        return Err(stale_derivative());
    }
    Ok(index)
}

impl ImageDerivativeRefusalReason {
    fn diagnostic(self) -> (MediaPlaceholder, &'static str, &'static str) {
        match self {
            Self::Decode => (
                MediaPlaceholder::InvalidData,
                "psd_composite_unreadable",
                "The saved PSD composite could not be decoded",
            ),
            Self::Budget => (
                MediaPlaceholder::Budget,
                "psd_limit_exceeded",
                "The saved PSD composite exceeds an image conversion limit",
            ),
            Self::Timeout => (
                MediaPlaceholder::Budget,
                "psd_conversion_timeout",
                "The saved PSD composite did not decode within its deadline",
            ),
        }
    }
}

pub(super) fn refusal_diagnostics(
    prepared: &Prepared,
    diagnostics: &mut Vec<Diagnostic>,
    left: &mut u64,
) -> Result<()> {
    for (index, outcome) in prepared.image_derivatives.iter().enumerate() {
        let Some(ImageDerivative::Refused(reason)) = outcome else {
            continue;
        };
        let (_, code, message) = reason.diagnostic();
        let source = &prepared.public.image_requests[index].source;
        spend(left, 192 + source.part.len() + code.len() + message.len())?;
        diagnostics.push(Diagnostic {
            phase: "media".into(),
            severity: Severity::Warning,
            code: code.into(),
            message: message.into(),
            part: Some(source.part.clone()),
            locator: Some(source.locator),
        });
    }
    Ok(())
}

pub(crate) fn validate_derivative(
    preparation: &ProjectionPreparation,
    supply: &ImageDerivativeSupplement,
    mut left: u64,
) -> Result<(ImageDerivativeReceipt, u64)> {
    if supply.preparation != preparation.id
        || supply.generation != preparation.generation
        || supply.model_hash != preparation.model_hash
        || supply.profile_hash != preparation.profile_hash
    {
        return Err(stale_derivative());
    }
    let i = usize::try_from(supply.index.get()).map_err(|_| stale_derivative())?;
    let request = preparation
        .image_requests
        .get(i)
        .ok_or_else(stale_derivative)?;
    if supply.source_sha256 != request.source_sha256 || supply.recipe != request.recipe {
        return Err(stale_derivative());
    }
    let invalid = |why| at("invalid_image_derivative", why, &request.source);
    if supply.converter != CONVERTER
        || supply.converter_version != CONVERTER_VERSION
        || supply.asset_sha256 != ASSET_SHA256
    {
        return Err(invalid(
            "Image derivative converter pin does not match the recipe",
        ));
    }
    if supply.output_sha256.len() != 64
        || !supply
            .output_sha256
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(invalid(
            "Image derivative output hash is not canonical SHA-256",
        ));
    }
    let text = &supply.png_base64;
    if text.len() > base64::encoded_len(MAX_OUTPUT, true).expect("bounded base64") {
        return Err(EngineError::limit("Image derivative output byte limit"));
    }
    if text.is_empty() || !text.len().is_multiple_of(4) {
        return Err(invalid("Image derivative is not canonical base64"));
    }
    let byte_length = text.len() / 4 * 3 - (text.len() - text.trim_end_matches('=').len()).min(2);
    if byte_length > MAX_OUTPUT {
        return Err(EngineError::limit("Image derivative output byte limit"));
    }
    let wire = size(supply, left)?;
    left -= wire;
    spend(&mut left, byte_length)?;
    let bytes = STANDARD
        .decode(text)
        .map_err(|_| invalid("Image derivative is not canonical base64"))?;
    let png = crate::hub::derivative_png(&bytes)
        .ok_or_else(|| invalid("Image derivative must be a recipe-conforming still PNG"))?;
    let (width, height) = if request.orientation.get() >= 5 {
        (request.height, request.width)
    } else {
        (request.width, request.height)
    };
    if u64::from(png.width) != width.get() || u64::from(png.height) != height.get() {
        return Err(invalid(
            "Image derivative dimensions do not match the prepared source",
        ));
    }
    if let Some(composite) = &request.psd_composite
        && bytes[PNG_COLOR_TYPE_OFFSET] != if composite.alpha { 6 } else { 2 }
    {
        return Err(invalid(
            "PNG color type does not match the saved PSD composite",
        ));
    }
    match (png.icc_zlib, &request.icc_sha256, request.icc_byte_length) {
        (None, None, None) => (),
        (Some(input), Some(hash), Some(len)) => {
            spend(&mut left, ICC_BUFFER + 4)?;
            // The still-PNG validator has checked the first chunk is a complete IHDR.
            let color_type = bytes[PNG_COLOR_TYPE_OFFSET];
            if !icc_matches(input, len.get(), hash, color_type) {
                return Err(invalid(
                    "Image derivative ICC profile does not match the source or PNG color type",
                ));
            }
        }
        _ => {
            return Err(invalid(
                "Image derivative ICC profile does not match the source",
            ));
        }
    }
    let output_sha256 = digest(&bytes);
    if output_sha256 != supply.output_sha256 {
        return Err(invalid(
            "Image derivative bytes do not match the supplied hash",
        ));
    }
    Ok((
        ImageDerivativeReceipt {
            index: supply.index,
            recipe: supply.recipe,
            source_media_type: request.source_media_type.clone(),
            source_sha256: request.source_sha256.clone(),
            source_byte_length: request.source_byte_length,
            output_media_type: "image/png".into(),
            output_sha256,
            output_byte_length: safe(bytes.len()),
            width,
            height,
            converter: CONVERTER.into(),
            converter_version: CONVERTER_VERSION.into(),
            asset_sha256: ASSET_SHA256.into(),
        },
        left,
    ))
}

pub(crate) fn require_derivatives(prepared: &Prepared) -> Result<()> {
    if let Some(i) = prepared.image_derivatives.iter().position(Option::is_none) {
        let request = &prepared.public.image_requests[i];
        return Err(at(
            "missing_image_derivative",
            "A selected image still needs its PNG derivative or an eligible refusal",
            &request.source,
        ));
    }
    Ok(())
}

pub(super) fn overlay(
    prepared: &Prepared,
    package: &Package,
    resources: &mut [ProjectionResource],
    left: &mut u64,
) -> Result<()> {
    if prepared.image_bindings.is_empty() {
        return Ok(());
    }
    // Allocate at the virtual root and reserve the first component of original
    // paths. This also avoids file/directory and ASCII case collisions.
    let mut occupied = BTreeSet::new();
    let originals = package
        .parts
        .keys()
        .map(String::as_str)
        .chain(
            package
                .metadata
                .manifest
                .iter()
                .map(|entry| entry.relative_path.as_str()),
        )
        .chain(
            resources
                .iter()
                .filter_map(|resource| resource.path.as_deref()),
        );
    for path in originals {
        let root = path.split('/').next().unwrap_or("");
        spend(left, root.len() + 48)?;
        occupied.insert(root.to_ascii_lowercase());
    }
    let mut by_source = BTreeMap::new();
    let mut paths = Vec::new();
    for request in &prepared.public.image_requests {
        let hash = &request.source_sha256;
        let kind = match request.recipe {
            ImageConversionRecipe::TiffToPngV1 => "tiff",
            ImageConversionRecipe::PsdToPngV1 => "psd",
        };
        if matches!(
            prepared.image_derivatives[request.index.get() as usize],
            Some(ImageDerivative::Refused(_))
        ) {
            paths.push(String::new());
            continue;
        }
        let ordinal = by_source.entry((kind, hash)).or_insert(0usize);
        loop {
            spend(left, 160)?;
            let path = if *ordinal == 0 {
                format!("idmlflow-{kind}-{hash}.png")
            } else {
                format!("idmlflow-{kind}-{hash}-{ordinal}.png")
            };
            *ordinal += 1;
            if occupied.insert(path.clone()) {
                paths.push(path);
                break;
            }
        }
    }
    for &(placement, image) in &prepared.image_bindings {
        let path = &paths[image];
        let resource = &mut resources[placement];
        let receipt = match prepared.image_derivatives[image]
            .as_ref()
            .expect("validated image outcome")
        {
            ImageDerivative::Verified(receipt) => receipt,
            ImageDerivative::Refused(reason) => {
                resource.placeholder = Some(reason.diagnostic().0);
                continue;
            }
        };
        spend(
            left,
            path.len() + receipt.output_sha256.len() + receipt.output_media_type.len(),
        )?;
        *left -= size(receipt, *left)?;
        resource.path = Some(path.clone());
        resource.media_type = Some(receipt.output_media_type.clone());
        resource.sha256 = Some(receipt.output_sha256.clone());
        resource.derivation = Some(receipt.clone());
    }
    Ok(())
}
