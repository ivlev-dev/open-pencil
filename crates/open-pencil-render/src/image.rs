//! CPU pixel buffers, image decoding, and PNG encoding.

use std::collections::HashMap;
use std::fmt;
use std::io::Cursor;
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use image::{ImageFormat, ImageReader, Limits};
use tiny_skia as sk;

use crate::error::RenderError;

/// Maximum allowed image dimension in either axis.
pub const MAX_IMAGE_DIMENSION: u32 = 16_384;
/// Maximum allowed pixel count for a single rendered image.
pub const MAX_IMAGE_PIXELS: u64 = 33_554_432;
/// Maximum allowed encoded image size in bytes.
pub const MAX_IMAGE_BYTES: usize = 64 * 1024 * 1024;

/// A straight-alpha RGBA8 image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaImage {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl RgbaImage {
    /// Creates a transparent image with the given dimensions.
    pub fn new(width: u32, height: u32) -> Result<Self, RenderError> {
        validate_dimensions(width, height)?;
        let len = pixel_buffer_len(width, height)?;
        Ok(Self {
            width,
            height,
            pixels: vec![0; len],
        })
    }

    /// Creates an image from tightly packed RGBA8 bytes.
    pub fn from_pixels(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self, RenderError> {
        validate_dimensions(width, height)?;
        let expected = pixel_buffer_len(width, height)?;
        if pixels.len() != expected {
            return Err(RenderError::InvalidImage {
                width,
                height,
                reason: "pixel buffer length does not match dimensions",
            });
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    /// Image width in pixels.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Image height in pixels.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Tightly packed straight-alpha RGBA8 pixels, row-major from top-left.
    #[must_use]
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Mutable access to the tightly packed pixels.
    #[must_use]
    pub fn pixels_mut(&mut self) -> &mut [u8] {
        &mut self.pixels
    }

    /// Returns the RGBA value at `(x, y)`, or `None` when out of bounds.
    #[must_use]
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let width = usize::try_from(self.width).ok()?;
        let index = (usize::try_from(y).ok()? * width + usize::try_from(x).ok()?).checked_mul(4)?;
        let slice = self.pixels.get(index..index + 4)?;
        Some([slice[0], slice[1], slice[2], slice[3]])
    }

    /// Consumes the image and returns its pixel buffer.
    #[must_use]
    pub fn into_pixels(self) -> Vec<u8> {
        self.pixels
    }

    /// Encodes the image as an RGBA8 PNG.
    pub fn to_png(&self) -> Result<Vec<u8>, RenderError> {
        let mut output = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut output, self.width, self.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder
                .write_header()
                .map_err(|error| RenderError::Png(error.to_string()))?;
            writer
                .write_image_data(&self.pixels)
                .map_err(|error| RenderError::Png(error.to_string()))?;
        }
        Ok(output)
    }

    /// Writes the image to disk as a PNG.
    pub fn save_png(&self, path: impl AsRef<Path>) -> Result<(), RenderError> {
        let bytes = self.to_png()?;
        std::fs::write(path, bytes).map_err(|error| RenderError::Png(error.to_string()))
    }
}

/// A decoded image stored in premultiplied RGBA8 form for the rasterizers.
#[derive(Clone)]
pub struct DecodedImage {
    width: u32,
    height: u32,
    #[expect(dead_code, reason = "retained for rasterizer image decoding")]
    pixmap: sk::Pixmap,
}

impl fmt::Debug for DecodedImage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DecodedImage")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

impl DecodedImage {
    /// Converts a straight-alpha image into a premultiplied render image.
    pub fn from_rgba(image: &RgbaImage) -> Result<Self, RenderError> {
        let width = image.width();
        let height = image.height();
        let mut pixmap = sk::Pixmap::new(width, height).ok_or_else(|| {
            RenderError::Image(format!(
                "could not allocate a {width}x{height} image pixmap"
            ))
        })?;
        for (target, pixel) in pixmap
            .pixels_mut()
            .iter_mut()
            .zip(image.pixels().as_chunks::<4>().0)
        {
            *target = sk::ColorU8::from_rgba(pixel[0], pixel[1], pixel[2], pixel[3]).premultiply();
        }
        Ok(Self {
            width,
            height,
            pixmap,
        })
    }

    /// Decodes PNG, JPEG, or WebP bytes into a render image.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, RenderError> {
        let image = decode_image_bytes(bytes)?;
        Self::from_rgba(&image)
    }

    /// Image width in pixels.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Image height in pixels.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    #[expect(dead_code, reason = "retained for rasterizer image decoding")]
    pub(crate) const fn pixmap(&self) -> &sk::Pixmap {
        &self.pixmap
    }
}

/// Decodes PNG, JPEG, or WebP bytes into a straight-alpha RGBA8 image.
pub fn decode_image_bytes(bytes: &[u8]) -> Result<RgbaImage, RenderError> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(RenderError::Image(format!(
            "encoded image of {} bytes exceeds the {} byte limit",
            bytes.len(),
            MAX_IMAGE_BYTES
        )));
    }
    let format = image::guess_format(bytes)
        .map_err(|error| RenderError::Image(format!("unrecognized image format: {error}")))?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return Err(RenderError::Image(format!(
            "unsupported image format {format:?}"
        )));
    }
    let probe = ImageReader::with_format(Cursor::new(bytes), format);
    let (width, height) = probe
        .into_dimensions()
        .map_err(|error| RenderError::Image(format!("could not read image dimensions: {error}")))?;
    validate_dimensions(width, height)?;
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(decode_limits());
    let dynamic = reader
        .decode()
        .map_err(|error| RenderError::Image(format!("could not decode image: {error}")))?;
    let rgba = dynamic.to_rgba8();
    let width = rgba.width();
    let height = rgba.height();
    validate_dimensions(width, height)?;
    RgbaImage::from_pixels(width, height, rgba.into_raw())
}

/// Decodes a base64 image data URL (`data:image/...;base64,...`).
pub fn decode_image_data_url(data_url: &str) -> Result<RgbaImage, RenderError> {
    decode_image_bytes(&decode_data_url_bytes(data_url)?)
}

/// Reads and decodes an image from a filesystem path.
pub fn decode_image_path(path: impl AsRef<Path>) -> Result<RgbaImage, RenderError> {
    let bytes = read_image_file(path.as_ref())?;
    decode_image_bytes(&bytes)
}

/// Resolves and decodes an image reference given as a data URL, `base64:`
/// payload, filesystem path, or raw base64 string.
pub fn decode_image_ref(reference: &str) -> Result<RgbaImage, RenderError> {
    decode_image_reference(reference, &HashMap::new())
}

pub(crate) fn decode_image_reference(
    reference: &str,
    assets: &HashMap<String, String>,
) -> Result<RgbaImage, RenderError> {
    let bytes = resolve_image_bytes(reference, assets)?;
    decode_image_bytes(&bytes)
}

fn decode_limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DIMENSION);
    limits.max_image_height = Some(MAX_IMAGE_DIMENSION);
    limits.max_alloc = Some(MAX_IMAGE_PIXELS.saturating_mul(8));
    limits
}

fn resolve_image_bytes(
    reference: &str,
    assets: &HashMap<String, String>,
) -> Result<Vec<u8>, RenderError> {
    let reference = reference.trim();
    if reference.is_empty() {
        return Err(RenderError::Image(String::from("image reference is empty")));
    }
    if reference.starts_with("data:") {
        return decode_data_url_bytes(reference);
    }
    if let Some(payload) = reference.strip_prefix("base64:") {
        return decode_base64_payload(payload);
    }
    let path_text = reference.strip_prefix("file://").unwrap_or(reference);
    let path = Path::new(path_text);
    if path.is_file() {
        return read_image_file(path);
    }
    if let Some(payload) = assets.get(reference) {
        return decode_base64_payload(payload);
    }
    if looks_like_base64(reference)
        && let Ok(bytes) = decode_base64_payload(reference)
    {
        return Ok(bytes);
    }
    Err(RenderError::Image(format!(
        "image reference `{reference}` could not be resolved"
    )))
}

fn decode_data_url_bytes(data_url: &str) -> Result<Vec<u8>, RenderError> {
    let Some(rest) = data_url.strip_prefix("data:") else {
        return Err(RenderError::Image(String::from(
            "not a data URL image reference",
        )));
    };
    let Some((header, payload)) = rest.split_once(',') else {
        return Err(RenderError::Image(String::from(
            "data URL is missing its comma separator",
        )));
    };
    if !header
        .split(';')
        .any(|part| part.trim().eq_ignore_ascii_case("base64"))
    {
        return Err(RenderError::Image(String::from(
            "image data URL must be base64 encoded",
        )));
    }
    decode_base64_payload(payload)
}

fn decode_base64_payload(payload: &str) -> Result<Vec<u8>, RenderError> {
    if payload.len() > MAX_IMAGE_BYTES.saturating_mul(2) {
        return Err(RenderError::Image(String::from(
            "base64 image payload exceeds the byte limit",
        )));
    }
    let cleaned: String = payload
        .chars()
        .filter(|character| !character.is_ascii_whitespace())
        .collect();
    let bytes = STANDARD
        .decode(cleaned.as_bytes())
        .or_else(|_| STANDARD_NO_PAD.decode(cleaned.trim_end_matches('=').as_bytes()))
        .map_err(|error| RenderError::Image(format!("invalid base64 image: {error}")))?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(RenderError::Image(format!(
            "decoded image of {} bytes exceeds the {} byte limit",
            bytes.len(),
            MAX_IMAGE_BYTES
        )));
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

fn read_image_file(path: &Path) -> Result<Vec<u8>, RenderError> {
    let metadata = std::fs::metadata(path).map_err(|error| {
        RenderError::Image(format!(
            "could not stat image `{}`: {error}",
            path.display()
        ))
    })?;
    if !metadata.is_file() {
        return Err(RenderError::Image(format!(
            "image path `{}` is not a file",
            path.display()
        )));
    }
    if metadata.len() > u64::try_from(MAX_IMAGE_BYTES).unwrap_or(u64::MAX) {
        return Err(RenderError::Image(format!(
            "image file `{}` exceeds the {} byte limit",
            path.display(),
            MAX_IMAGE_BYTES
        )));
    }
    let bytes = std::fs::read(path).map_err(|error| {
        RenderError::Image(format!(
            "could not read image `{}`: {error}",
            path.display()
        ))
    })?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(RenderError::Image(format!(
            "image file `{}` exceeds the {} byte limit",
            path.display(),
            MAX_IMAGE_BYTES
        )));
    }
    Ok(bytes)
}

#[cfg(test)]
pub(crate) fn decode_png(bytes: &[u8]) -> Result<RgbaImage, RenderError> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder
        .read_info()
        .map_err(|error| RenderError::Png(error.to_string()))?;
    let header = reader.info();
    validate_dimensions(header.width, header.height)?;
    if header.color_type == png::ColorType::Indexed {
        return Err(RenderError::Png(String::from(
            "indexed PNG images are not supported",
        )));
    }
    let buffer_size = reader
        .output_buffer_size()
        .ok_or_else(|| RenderError::Png(String::from("PNG output buffer size overflow")))?;
    let mut buffer = vec![0_u8; buffer_size];
    let frame = reader
        .next_frame(&mut buffer)
        .map_err(|error| RenderError::Png(error.to_string()))?;
    validate_dimensions(frame.width, frame.height)?;
    if frame.bit_depth != png::BitDepth::Eight {
        return Err(RenderError::Png(String::from(
            "PNG bit depth must be eight bits",
        )));
    }
    let width = frame.width;
    let height = frame.height;
    let pixel_count = usize::try_from(u64::from(width) * u64::from(height))
        .map_err(|_| RenderError::Png(String::from("PNG pixel count overflows address space")))?;
    let data = buffer
        .get(..frame.buffer_size())
        .ok_or_else(|| RenderError::Png(String::from("PNG frame buffer too small")))?;
    let pixel_buffer_len = pixel_count
        .checked_mul(4)
        .ok_or_else(|| RenderError::Png(String::from("PNG pixel buffer overflow")))?;
    let pixels = match frame.color_type {
        png::ColorType::Rgba => {
            let expected = pixel_buffer_len;
            if data.len() != expected {
                return Err(RenderError::Png(String::from(
                    "unexpected PNG RGBA data length",
                )));
            }
            let mut pixels = buffer;
            pixels.truncate(expected);
            pixels
        }
        png::ColorType::Rgb => {
            let expected = pixel_count
                .checked_mul(3)
                .ok_or_else(|| RenderError::Png(String::from("PNG pixel buffer overflow")))?;
            if data.len() != expected {
                return Err(RenderError::Png(String::from(
                    "unexpected PNG RGB data length",
                )));
            }
            let mut pixels = vec![0_u8; pixel_buffer_len];
            for (target, chunk) in pixels
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(data.as_chunks::<3>().0)
            {
                target[0] = chunk[0];
                target[1] = chunk[1];
                target[2] = chunk[2];
                target[3] = u8::MAX;
            }
            pixels
        }
        png::ColorType::Grayscale => {
            if data.len() != pixel_count {
                return Err(RenderError::Png(String::from(
                    "unexpected PNG grayscale data length",
                )));
            }
            let mut pixels = vec![0_u8; pixel_buffer_len];
            for (target, value) in pixels
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(data.iter().copied())
            {
                target[0] = value;
                target[1] = value;
                target[2] = value;
                target[3] = u8::MAX;
            }
            pixels
        }
        png::ColorType::GrayscaleAlpha => {
            let expected = pixel_count
                .checked_mul(2)
                .ok_or_else(|| RenderError::Png(String::from("PNG pixel buffer overflow")))?;
            if data.len() != expected {
                return Err(RenderError::Png(String::from(
                    "unexpected PNG grayscale-alpha data length",
                )));
            }
            let mut pixels = vec![0_u8; pixel_buffer_len];
            for (target, chunk) in pixels
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(data.as_chunks::<2>().0)
            {
                target[0] = chunk[0];
                target[1] = chunk[0];
                target[2] = chunk[0];
                target[3] = chunk[1];
            }
            pixels
        }
        png::ColorType::Indexed => {
            return Err(RenderError::Png(String::from(
                "indexed PNG images are not supported",
            )));
        }
    };
    RgbaImage::from_pixels(width, height, pixels)
}

pub(crate) fn validate_dimensions(width: u32, height: u32) -> Result<(), RenderError> {
    if width == 0 || height == 0 {
        return Err(RenderError::InvalidImage {
            width,
            height,
            reason: "dimensions must be non-zero",
        });
    }
    if width > MAX_IMAGE_DIMENSION || height > MAX_IMAGE_DIMENSION {
        return Err(RenderError::InvalidImage {
            width,
            height,
            reason: "dimensions exceed maximum image dimension",
        });
    }
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_IMAGE_PIXELS {
        return Err(RenderError::InvalidImage {
            width,
            height,
            reason: "pixel count exceeds maximum image pixels",
        });
    }
    Ok(())
}

fn pixel_buffer_len(width: u32, height: u32) -> Result<usize, RenderError> {
    let pixels = usize::try_from(u64::from(width) * u64::from(height)).map_err(|_| {
        RenderError::InvalidImage {
            width,
            height,
            reason: "pixel count overflows address space",
        }
    })?;
    pixels.checked_mul(4).ok_or(RenderError::InvalidImage {
        width,
        height,
        reason: "pixel buffer size overflows",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(color: png::ColorType, width: u32, height: u32, data: &[u8]) -> Vec<u8> {
        let mut output = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut output, width, height);
            encoder.set_color(color);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(data).unwrap();
        }
        output
    }

    #[test]
    fn decodes_rgba_rgb_gray_and_gray_alpha_pngs() {
        let rgba = encode(png::ColorType::Rgba, 1, 1, &[10, 20, 30, 40]);
        let image = decode_png(&rgba).unwrap();
        assert_eq!(image.pixel(0, 0), Some([10, 20, 30, 40]));

        let rgb = encode(png::ColorType::Rgb, 1, 1, &[10, 20, 30]);
        let image = decode_png(&rgb).unwrap();
        assert_eq!(image.pixel(0, 0), Some([10, 20, 30, 255]));

        let gray = encode(png::ColorType::Grayscale, 1, 1, &[128]);
        let image = decode_png(&gray).unwrap();
        assert_eq!(image.pixel(0, 0), Some([128, 128, 128, 255]));

        let gray_alpha = encode(png::ColorType::GrayscaleAlpha, 1, 1, &[100, 50]);
        let image = decode_png(&gray_alpha).unwrap();
        assert_eq!(image.pixel(0, 0), Some([100, 100, 100, 50]));
    }

    #[test]
    fn rejects_broken_and_indexed_pngs() {
        assert!(decode_png(b"not a png").is_err());

        let mut output = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut output, 1, 1);
            encoder.set_color(png::ColorType::Indexed);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_palette(&[255, 0, 0][..]);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[0]).unwrap();
        }
        assert!(decode_png(&output).is_err());
    }

    #[test]
    fn validates_dimension_limits() {
        assert!(validate_dimensions(0, 1).is_err());
        assert!(validate_dimensions(MAX_IMAGE_DIMENSION + 1, 1).is_err());
        assert!(validate_dimensions(MAX_IMAGE_DIMENSION, MAX_IMAGE_DIMENSION).is_err());
    }
}
