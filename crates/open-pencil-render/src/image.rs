//! CPU pixel buffers and PNG encoding.

use std::path::Path;

use crate::error::RenderError;

/// Maximum allowed image dimension in either axis.
pub const MAX_IMAGE_DIMENSION: u32 = 16_384;
/// Maximum allowed pixel count for a single rendered image.
pub const MAX_IMAGE_PIXELS: u64 = 33_554_432;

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
