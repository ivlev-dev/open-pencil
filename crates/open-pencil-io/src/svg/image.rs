//! Validation and sizing of raster image references embedded in SVG.

use std::io::Cursor;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use image::{ImageFormat, ImageReader};

use crate::{IoError, IoLimits};

const MAX_IMAGE_DIMENSION: u32 = 16_384;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ImageInfo {
    pub(crate) width: u32,
    pub(crate) height: u32,
}

pub(crate) fn validate_data_url(value: &str, limits: &IoLimits) -> Result<ImageInfo, IoError> {
    let trimmed = value.trim();
    let Some(rest) = trimmed.strip_prefix("data:") else {
        return Err(IoError::UnsafeSvg(
            "only data URL images are allowed in SVG",
        ));
    };
    let Some((header, payload)) = rest.split_once(',') else {
        return Err(IoError::UnsafeSvg("malformed image data URL"));
    };
    let mut parts = header.split(';');
    let media_type = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    if !matches!(
        media_type.as_str(),
        "image/png" | "image/jpeg" | "image/jpg" | "image/webp"
    ) {
        return Err(IoError::UnsafeSvg("unsupported image data URL type"));
    }
    if !parts.any(|part| part.trim().eq_ignore_ascii_case("base64")) {
        return Err(IoError::UnsafeSvg("image data URL must be base64 encoded"));
    }
    let limit = u64::try_from(limits.max_asset_bytes).unwrap_or(u64::MAX);
    let cleaned: String = payload
        .chars()
        .filter(|character| !character.is_ascii_whitespace())
        .collect();
    let encoded_length = u64::try_from(cleaned.len()).unwrap_or(u64::MAX);
    if encoded_length > limit.saturating_mul(2).saturating_add(8) {
        return Err(IoError::LimitExceeded {
            kind: "asset bytes",
            limit,
            actual: encoded_length,
        });
    }
    let bytes = STANDARD
        .decode(cleaned.as_bytes())
        .or_else(|_| STANDARD_NO_PAD.decode(cleaned.trim_end_matches('=').as_bytes()))
        .map_err(|_| IoError::UnsafeSvg("invalid base64 image payload"))?;
    let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual > limit {
        return Err(IoError::LimitExceeded {
            kind: "asset bytes",
            limit,
            actual,
        });
    }
    let format =
        image::guess_format(&bytes).map_err(|_| IoError::UnsafeSvg("unrecognized image data"))?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return Err(IoError::UnsafeSvg("unsupported image format"));
    }
    let (width, height) = ImageReader::with_format(Cursor::new(&bytes), format)
        .into_dimensions()
        .map_err(|_| IoError::UnsafeSvg("could not read image dimensions"))?;
    if width == 0 || height == 0 || width > MAX_IMAGE_DIMENSION || height > MAX_IMAGE_DIMENSION {
        return Err(IoError::UnsafeSvg("unsupported image dimensions"));
    }
    let pixels = u64::from(width).saturating_mul(u64::from(height));
    if pixels > limits.max_pixels {
        return Err(IoError::LimitExceeded {
            kind: "image pixels",
            limit: limits.max_pixels,
            actual: pixels,
        });
    }
    Ok(ImageInfo { width, height })
}

pub(crate) fn export_image_href(
    reference: &str,
    limits: &IoLimits,
) -> Result<Option<String>, IoError> {
    let trimmed = reference.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let limit = u64::try_from(limits.max_asset_bytes).unwrap_or(u64::MAX);
    let actual = u64::try_from(trimmed.len()).unwrap_or(u64::MAX);
    if actual > limit {
        return Err(IoError::LimitExceeded {
            kind: "asset bytes",
            limit,
            actual,
        });
    }
    if trimmed.starts_with("data:image/") {
        if trimmed.contains(['"', '\'', '<', '>']) {
            return Ok(None);
        }
        return Ok(Some(trimmed.to_owned()));
    }
    if let Some(payload) = trimmed.strip_prefix("base64:")
        && payload.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=' | b'-' | b'_')
        })
    {
        return Ok(Some(format!("data:image/png;base64,{payload}")));
    }
    Ok(None)
}
