//! Shared page and node PNG rendering used by tools and the headless CLI.

use open_pencil_graph::{Color, Document, NodeId, Rect};
use open_pencil_render::RgbaImage;
use open_pencil_render::{Viewport, render_cpu};

use crate::ToolError;

/// Minimum accepted render scale.
pub const MIN_RENDER_SCALE: f32 = 0.01;
/// Maximum accepted render scale.
pub const MAX_RENDER_SCALE: f32 = 16.0;
/// Default size used when a page has no visible content bounds.
pub const EMPTY_PAGE_WIDTH: f32 = 640.0;
/// Default size used when a page has no visible content bounds.
pub const EMPTY_PAGE_HEIGHT: f32 = 480.0;

/// Options controlling one CPU render.
#[derive(Debug, Clone, Copy)]
pub struct RenderOptions {
    /// Page to render.
    pub page: NodeId,
    /// Optional node whose bounds define the rendered viewport.
    pub node: Option<NodeId>,
    /// Device pixel scale.
    pub scale: f32,
    /// Background color.
    pub background: Color,
    /// Maximum allowed pixel count.
    pub max_pixels: u64,
}

/// A rendered PNG image and its world-space bounds.
pub struct RenderedImage {
    /// Rasterized image.
    pub image: RgbaImage,
    /// Encoded PNG bytes.
    pub png: Vec<u8>,
    /// World-space rectangle rendered.
    pub bounds: Rect,
}

/// Returns the axis-aligned bounds of a single node in document coordinates.
#[must_use]
pub fn node_bounds(document: &Document, node: NodeId) -> Option<Rect> {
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

/// Returns the union of visible top-level node bounds on a page.
#[must_use]
pub fn page_content_bounds(document: &Document, page: NodeId) -> Option<Rect> {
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

/// Validates and resolves render options into a viewport.
pub fn resolve_render_bounds(
    document: &Document,
    page: NodeId,
    node: Option<NodeId>,
) -> Result<Rect, ToolError> {
    if !document.is_page(page) || !document.get(page).is_some_and(|node| node.kind.is_page()) {
        return Err(ToolError::PageNotFound(page.to_string()));
    }
    let bounds = match node {
        Some(node_id) => {
            if document.get(node_id).is_none() {
                return Err(ToolError::NodeNotFound(node_id.to_string()));
            }
            if document.is_page(node_id) {
                page_content_bounds(document, node_id).unwrap_or_else(empty_page_bounds)
            } else {
                if document.page_of(node_id) != Some(page) {
                    return Err(ToolError::InvalidInput(format!(
                        "node {node_id} is not on page {page}"
                    )));
                }
                let transform = document
                    .absolute_transform(node_id)
                    .ok_or_else(|| ToolError::NodeNotFound(node_id.to_string()))?;
                let bounds = transform.bounds();
                if bounds.width <= 0.0 || bounds.height <= 0.0 {
                    return Err(ToolError::InvalidInput(format!(
                        "node {node_id} has zero size and cannot be rendered"
                    )));
                }
                bounds
            }
        }
        None => page_content_bounds(document, page).unwrap_or_else(empty_page_bounds),
    };
    if !bounds.x.is_finite()
        || !bounds.y.is_finite()
        || !bounds.width.is_finite()
        || !bounds.height.is_finite()
    {
        return Err(ToolError::InvalidInput(
            "render bounds must be finite".to_owned(),
        ));
    }
    Ok(Rect::new(
        bounds.x,
        bounds.y,
        bounds.width.max(1.0),
        bounds.height.max(1.0),
    ))
}

fn empty_page_bounds() -> Rect {
    Rect::new(0.0, 0.0, EMPTY_PAGE_WIDTH, EMPTY_PAGE_HEIGHT)
}

/// Renders a page or node to an RGBA image and PNG bytes on the CPU.
pub fn render_document_png(
    document: &Document,
    options: &RenderOptions,
) -> Result<RenderedImage, ToolError> {
    if !options.scale.is_finite()
        || options.scale < MIN_RENDER_SCALE
        || options.scale > MAX_RENDER_SCALE
    {
        return Err(ToolError::InvalidInput(format!(
            "scale must be between {MIN_RENDER_SCALE} and {MAX_RENDER_SCALE}"
        )));
    }
    let bounds = resolve_render_bounds(document, options.page, options.node)?;
    let pixel_width = f64::from(bounds.width) * f64::from(options.scale);
    let pixel_height = f64::from(bounds.height) * f64::from(options.scale);
    if !pixel_width.is_finite()
        || !pixel_height.is_finite()
        || pixel_width < 1.0
        || pixel_height < 1.0
    {
        return Err(ToolError::InvalidInput(
            "rendered dimensions must be at least one pixel".to_owned(),
        ));
    }
    let pixel_count = pixel_width.ceil() * pixel_height.ceil();
    if pixel_count > options.max_pixels as f64 {
        return Err(ToolError::LimitExceeded(format!(
            "render requires {pixel_count:.0} pixels, over the {}-pixel limit",
            options.max_pixels
        )));
    }
    let viewport = Viewport::new(
        bounds.x,
        bounds.y,
        bounds.width,
        bounds.height,
        options.scale,
    );
    let image = render_cpu(document, options.page, viewport, options.background)?;
    let png = image.to_png()?;
    Ok(RenderedImage { image, png, bounds })
}
