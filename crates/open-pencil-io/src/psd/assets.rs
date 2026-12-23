//! Embedded raster asset helpers for PSD import and export.

use std::io::Cursor;

use crate::{IoError, IoLimits};

/// Computes the content identifier used by image paints and the document image store.
#[must_use]
pub(crate) fn image_ref(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

/// Encodes straight RGBA8 pixels as PNG without an intermediate copy.
pub(crate) fn encode_png(
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Result<(String, Vec<u8>), IoError> {
    let expected = usize::try_from(u64::from(width) * u64::from(height))
        .ok()
        .and_then(|count| count.checked_mul(4))
        .ok_or(IoError::InvalidValue(
            "raster layer dimensions exceed the image limit",
        ))?;
    if width == 0 || height == 0 || pixels.len() != expected {
        return Err(IoError::InvalidValue(
            "raster layer has an invalid pixel buffer",
        ));
    }
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|_| IoError::InvalidValue("could not encode a raster layer"))?;
        writer
            .write_image_data(pixels)
            .map_err(|_| IoError::InvalidValue("could not encode a raster layer"))?;
    }
    let key = image_ref(&png_bytes);
    Ok((key, png_bytes))
}

/// Decodes a stored PNG into straight RGBA8 pixels, bounded by explicit limits.
pub(crate) fn decode_png(bytes: &[u8], limits: &IoLimits) -> Result<(u32, u32, Vec<u8>), IoError> {
    let decoder = png::Decoder::new(Cursor::new(bytes));
    let mut reader = decoder
        .read_info()
        .map_err(|_| IoError::InvalidValue("stored image is not a valid PNG"))?;
    let width = reader.info().width;
    let height = reader.info().height;
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0 || pixels > limits.max_psd_pixels {
        return Err(IoError::LimitExceeded {
            kind: "psd pixels",
            limit: limits.max_psd_pixels,
            actual: pixels,
        });
    }
    let buffer_size = reader
        .output_buffer_size()
        .ok_or(IoError::InvalidValue("stored image is too large"))?;
    let mut buffer = vec![0u8; buffer_size];
    let (color_type, frame_size) = {
        let frame = reader
            .next_frame(&mut buffer)
            .map_err(|_| IoError::InvalidValue("stored image is corrupted"))?;
        (frame.color_type, frame.buffer_size())
    };
    if frame_size > buffer.len() {
        return Err(IoError::InvalidValue("stored image is truncated"));
    }
    buffer.truncate(frame_size);
    let rgba = match color_type {
        png::ColorType::Rgba => buffer,
        png::ColorType::Rgb => rgb_to_rgba(&buffer, pixels)?,
        png::ColorType::Grayscale => grayscale_to_rgba(&buffer, pixels, false)?,
        png::ColorType::GrayscaleAlpha => grayscale_to_rgba(&buffer, pixels, true)?,
        png::ColorType::Indexed => {
            return Err(IoError::InvalidValue(
                "indexed PNG assets are not supported",
            ));
        }
    };
    if rgba.len() != usize::try_from(pixels.saturating_mul(4)).unwrap_or(usize::MAX) {
        return Err(IoError::InvalidValue(
            "stored image has an invalid pixel count",
        ));
    }
    Ok((width, height, rgba))
}

fn rgb_to_rgba(raw: &[u8], pixels: u64) -> Result<Vec<u8>, IoError> {
    let expected = usize::try_from(pixels.saturating_mul(3)).unwrap_or(usize::MAX);
    if raw.len() != expected {
        return Err(IoError::InvalidValue("stored image is truncated"));
    }
    let mut output = Vec::with_capacity(usize::try_from(pixels).unwrap_or(0).saturating_mul(4));
    for chunk in raw.as_chunks::<3>().0 {
        output.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
    }
    Ok(output)
}

fn grayscale_to_rgba(raw: &[u8], pixels: u64, alpha: bool) -> Result<Vec<u8>, IoError> {
    let channels = if alpha { 2 } else { 1 };
    let expected = usize::try_from(pixels.saturating_mul(channels)).unwrap_or(usize::MAX);
    if raw.len() != expected {
        return Err(IoError::InvalidValue("stored image is truncated"));
    }
    let mut output = Vec::with_capacity(usize::try_from(pixels).unwrap_or(0).saturating_mul(4));
    if alpha {
        for chunk in raw.as_chunks::<2>().0 {
            output.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
        }
    } else {
        for &value in raw {
            output.extend_from_slice(&[value, value, value, 255]);
        }
    }
    Ok(output)
}
