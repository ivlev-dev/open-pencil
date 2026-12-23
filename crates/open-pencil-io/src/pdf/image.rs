//! Decoding of image references used by image paints.

use std::io::Cursor;
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use image::{ImageFormat, ImageReader, Limits};

use crate::{IoError, IoLimits};

const MAX_IMAGE_DIMENSION: u32 = 16_384;

pub(crate) struct DecodedImage {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Vec<u8>,
}

pub(crate) fn decode_image_reference(
    reference: &str,
    limits: &IoLimits,
) -> Result<Option<DecodedImage>, IoError> {
    let reference = reference.trim();
    if reference.is_empty() {
        return Ok(None);
    }
    let bytes = if reference.starts_with("data:") {
        let Some((header, payload)) = reference
            .strip_prefix("data:")
            .and_then(|rest| rest.split_once(','))
        else {
            return Err(IoError::InvalidPdf("malformed image data URL"));
        };
        if !header
            .split(';')
            .any(|part| part.trim().eq_ignore_ascii_case("base64"))
        {
            return Err(IoError::InvalidPdf("image data URL must be base64 encoded"));
        }
        decode_base64(payload, limits)?
    } else if let Some(payload) = reference.strip_prefix("base64:") {
        decode_base64(payload, limits)?
    } else if let Some(bytes) = read_file_reference(reference, limits)? {
        return Ok(Some(decode_image_bytes(&bytes, limits)?));
    } else if looks_like_base64(reference) && !looks_like_hex_hash(reference) {
        let Ok(bytes) = decode_base64(reference, limits) else {
            return Ok(None);
        };
        return match decode_image_bytes(&bytes, limits) {
            Ok(image) => Ok(Some(image)),
            Err(_) => Ok(None),
        };
    } else {
        return Ok(None);
    };
    decode_image_bytes(&bytes, limits).map(Some)
}

fn looks_like_hex_hash(text: &str) -> bool {
    let trimmed = text.trim();
    trimmed.len() >= 16
        && trimmed.len().is_multiple_of(2)
        && trimmed.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn asset_limit(limits: &IoLimits) -> u64 {
    u64::try_from(limits.max_asset_bytes).unwrap_or(u64::MAX)
}

fn read_file_reference(reference: &str, limits: &IoLimits) -> Result<Option<Vec<u8>>, IoError> {
    let path_text = reference.strip_prefix("file://").unwrap_or(reference);
    let path = Path::new(path_text);
    if !path.is_file() {
        return Ok(None);
    }
    let limit = asset_limit(limits);
    let metadata = std::fs::metadata(path)?;
    if metadata.len() > limit {
        return Err(IoError::LimitExceeded {
            kind: "asset bytes",
            limit,
            actual: metadata.len(),
        });
    }
    let bytes = std::fs::read(path)?;
    let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual > limit {
        return Err(IoError::LimitExceeded {
            kind: "asset bytes",
            limit,
            actual,
        });
    }
    Ok(Some(bytes))
}

fn decode_base64(payload: &str, limits: &IoLimits) -> Result<Vec<u8>, IoError> {
    let limit = asset_limit(limits);
    let cleaned: String = payload
        .chars()
        .filter(|character| !character.is_ascii_whitespace())
        .collect();
    let encoded_limit = u64::try_from(cleaned.len()).unwrap_or(u64::MAX);
    if encoded_limit > limit.saturating_mul(2).saturating_add(8) {
        return Err(IoError::LimitExceeded {
            kind: "asset bytes",
            limit,
            actual: encoded_limit,
        });
    }
    let bytes = STANDARD
        .decode(cleaned.as_bytes())
        .or_else(|_| STANDARD_NO_PAD.decode(cleaned.trim_end_matches('=').as_bytes()))
        .map_err(|_| IoError::InvalidPdf("invalid base64 image payload"))?;
    let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual > limit {
        return Err(IoError::LimitExceeded {
            kind: "asset bytes",
            limit,
            actual,
        });
    }
    Ok(bytes)
}

fn looks_like_base64(text: &str) -> bool {
    let trimmed = text.trim();
    trimmed.len() >= 16
        && trimmed.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(byte, b'+' | b'/' | b'=' | b'-' | b'_' | b'\n' | b'\r')
        })
}

fn decode_image_bytes(bytes: &[u8], limits: &IoLimits) -> Result<DecodedImage, IoError> {
    let limit = asset_limit(limits);
    let encoded_length = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if encoded_length > limit {
        return Err(IoError::LimitExceeded {
            kind: "asset bytes",
            limit,
            actual: encoded_length,
        });
    }
    let format =
        image::guess_format(bytes).map_err(|_| IoError::InvalidPdf("unrecognized image data"))?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return Err(IoError::InvalidPdf("unsupported image format"));
    }
    let probe = ImageReader::with_format(Cursor::new(bytes), format);
    let (width, height) = probe
        .into_dimensions()
        .map_err(|_| IoError::InvalidPdf("could not read image dimensions"))?;
    validate_dimensions(width, height, limits)?;
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut image_limits = Limits::default();
    image_limits.max_image_width = Some(MAX_IMAGE_DIMENSION);
    image_limits.max_image_height = Some(MAX_IMAGE_DIMENSION);
    image_limits.max_alloc = Some(limits.max_pixels.saturating_mul(8));
    reader.limits(image_limits);
    let dynamic = reader
        .decode()
        .map_err(|_| IoError::InvalidPdf("could not decode image"))?;
    let rgba = dynamic.to_rgba8();
    let width = rgba.width();
    let height = rgba.height();
    validate_dimensions(width, height, limits)?;
    let pixels = rgba.into_raw();
    let decoded_length = u64::try_from(pixels.len()).unwrap_or(u64::MAX);
    if decoded_length > limit {
        return Err(IoError::LimitExceeded {
            kind: "asset bytes",
            limit,
            actual: decoded_length,
        });
    }
    Ok(DecodedImage {
        width,
        height,
        pixels,
    })
}

fn validate_dimensions(width: u32, height: u32, limits: &IoLimits) -> Result<(), IoError> {
    if width == 0 || height == 0 {
        return Err(IoError::InvalidPdf("image dimensions must be non-zero"));
    }
    if width > MAX_IMAGE_DIMENSION || height > MAX_IMAGE_DIMENSION {
        return Err(IoError::InvalidPdf(
            "image dimensions exceed the supported maximum",
        ));
    }
    let pixels = u64::from(width).saturating_mul(u64::from(height));
    if pixels > limits.max_pixels {
        return Err(IoError::LimitExceeded {
            kind: "pixels",
            limit: limits.max_pixels,
            actual: pixels,
        });
    }
    Ok(())
}
