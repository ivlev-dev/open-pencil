//! PNG thumbnail validation and CPU rendering for design previews.

use open_pencil_graph::{Color, Document, NodeId, Rect};
use open_pencil_render::{Viewport, render_cpu};

use crate::error::StoreError;

/// Maximum accepted thumbnail byte length.
pub const MAX_THUMBNAIL_BYTES: usize = 16 * 1024 * 1024;
/// Maximum accepted thumbnail width or height in pixels.
pub const MAX_THUMBNAIL_DIMENSION: u32 = 4096;
/// Default maximum dimension used for generated thumbnails.
pub const DEFAULT_THUMBNAIL_SIZE: u32 = 256;
/// Default total thumbnail cache budget.
pub const DEFAULT_MAX_THUMBNAIL_CACHE_BYTES: u64 = 64 * 1024 * 1024;

const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
const IHDR_LEN: u32 = 13;
const MAX_THUMBNAIL_PIXELS: u64 = 16_777_216;
const EMPTY_PAGE_WIDTH: f32 = 640.0;
const EMPTY_PAGE_HEIGHT: f32 = 480.0;

/// Parsed dimensions of a validated PNG.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PngDimensions {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
}

/// Validates a PNG thumbnail's signature, header, and size limits.
pub fn validate_thumbnail_png(png_bytes: &[u8]) -> Result<PngDimensions, StoreError> {
    if png_bytes.len() > MAX_THUMBNAIL_BYTES {
        return Err(StoreError::LimitExceeded {
            kind: "thumbnail bytes",
            limit: u64::try_from(MAX_THUMBNAIL_BYTES).unwrap_or(u64::MAX),
            actual: u64::try_from(png_bytes.len()).unwrap_or(u64::MAX),
        });
    }
    if png_bytes.len() < 8 + 4 + 4 + 13 {
        return Err(StoreError::invalid("thumbnail", "not a PNG image"));
    }
    let signature = png_bytes.get(..8).unwrap_or_default();
    if signature != PNG_SIGNATURE {
        return Err(StoreError::invalid("thumbnail", "invalid PNG signature"));
    }
    let chunk_len = png_bytes.get(8..12).and_then(|bytes| bytes.try_into().ok());
    let chunk_len = u32::from_be_bytes(
        chunk_len.ok_or(StoreError::invalid("thumbnail", "missing PNG header"))?,
    );
    if chunk_len != IHDR_LEN {
        return Err(StoreError::invalid("thumbnail", "invalid PNG IHDR chunk"));
    }
    let chunk_type = png_bytes.get(12..16).unwrap_or_default();
    if chunk_type != b"IHDR" {
        return Err(StoreError::invalid("thumbnail", "missing PNG IHDR chunk"));
    }
    let width_bytes = png_bytes
        .get(16..20)
        .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
        .ok_or(StoreError::invalid("thumbnail", "missing PNG width"))?;
    let height_bytes = png_bytes
        .get(20..24)
        .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
        .ok_or(StoreError::invalid("thumbnail", "missing PNG height"))?;
    let width = u32::from_be_bytes(width_bytes);
    let height = u32::from_be_bytes(height_bytes);
    if width == 0 || height == 0 {
        return Err(StoreError::invalid(
            "thumbnail",
            "PNG dimensions must be positive",
        ));
    }
    if width > MAX_THUMBNAIL_DIMENSION || height > MAX_THUMBNAIL_DIMENSION {
        return Err(StoreError::LimitExceeded {
            kind: "thumbnail dimension",
            limit: u64::from(MAX_THUMBNAIL_DIMENSION),
            actual: u64::from(width.max(height)),
        });
    }
    let pixels = u64::from(width).saturating_mul(u64::from(height));
    if pixels > MAX_THUMBNAIL_PIXELS {
        return Err(StoreError::LimitExceeded {
            kind: "thumbnail pixels",
            limit: MAX_THUMBNAIL_PIXELS,
            actual: pixels,
        });
    }
    Ok(PngDimensions { width, height })
}

fn node_bounds(document: &Document, node: NodeId) -> Option<Rect> {
    let transform = document.absolute_transform(node)?;
    let bounds = transform.bounds();
    if bounds.x.is_finite()
        && bounds.y.is_finite()
        && bounds.width.is_finite()
        && bounds.height.is_finite()
    {
        Some(bounds)
    } else {
        None
    }
}

fn page_content_bounds(document: &Document, page: NodeId) -> Option<Rect> {
    let children = document.children(page)?;
    let mut union: Option<Rect> = None;
    for child in children {
        let Some(node) = document.get(*child) else {
            continue;
        };
        if !node.visible {
            continue;
        }
        let Some(bounds) = node_bounds(document, *child) else {
            continue;
        };
        if bounds.width < 0.0 || bounds.height < 0.0 {
            continue;
        }
        union = Some(match union {
            Some(existing) => existing.union(bounds),
            None => bounds,
        });
    }
    union
}

fn resolve_bounds(document: &Document) -> Result<Rect, StoreError> {
    let page = document
        .default_page()
        .ok_or(StoreError::invalid("document", "document has no pages"))?;
    let bounds = page_content_bounds(document, page).unwrap_or(Rect::new(
        0.0,
        0.0,
        EMPTY_PAGE_WIDTH,
        EMPTY_PAGE_HEIGHT,
    ));
    if !bounds.x.is_finite()
        || !bounds.y.is_finite()
        || !bounds.width.is_finite()
        || !bounds.height.is_finite()
    {
        return Err(StoreError::invalid(
            "document",
            "render bounds must be finite",
        ));
    }
    Ok(Rect::new(
        bounds.x,
        bounds.y,
        bounds.width.max(1.0),
        bounds.height.max(1.0),
    ))
}

/// Renders the first page of a document to a PNG thumbnail bounded by `max_size`.
pub fn generate_design_thumbnail(
    document: &Document,
    max_size: u32,
) -> Result<Vec<u8>, StoreError> {
    if max_size == 0 {
        return Err(StoreError::invalid(
            "thumbnail size",
            "must be at least one pixel",
        ));
    }
    if max_size > MAX_THUMBNAIL_DIMENSION {
        return Err(StoreError::LimitExceeded {
            kind: "thumbnail size",
            limit: u64::from(MAX_THUMBNAIL_DIMENSION),
            actual: u64::from(max_size),
        });
    }
    let page = document
        .default_page()
        .ok_or(StoreError::invalid("document", "document has no pages"))?;
    let bounds = resolve_bounds(document)?;
    let max = max_size as f32;
    let mut scale = (max / bounds.width)
        .min(max / bounds.height)
        .max(f32::MIN_POSITIVE);
    let viewport = Viewport::new(bounds.x, bounds.y, bounds.width, bounds.height, scale);
    let (pixel_width, pixel_height) = viewport.pixel_size()?;
    if pixel_width > max_size || pixel_height > max_size {
        let correction = max / (pixel_width.max(pixel_height) as f32);
        scale *= correction;
    }
    let viewport = Viewport::new(bounds.x, bounds.y, bounds.width, bounds.height, scale);
    let image = render_cpu(document, page, viewport, Color::WHITE)?;
    let png = image.to_png()?;
    validate_thumbnail_png(&png)?;
    Ok(png)
}
