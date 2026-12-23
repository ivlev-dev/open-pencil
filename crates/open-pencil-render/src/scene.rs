//! Retained render display list built from a document page.
//!
//! The display list is backend-neutral: the CPU rasterizer (`tiny-skia`) and the GPU renderer
//! (`wgpu`) both consume the same [`FrameScene`].

use std::collections::HashMap;
use std::sync::Arc;

use open_pencil_graph::{
    Color, CornerRadii, GradientStop, ImageScaleMode, NodeId, Point, Rect, StrokeAlign, StrokeCap,
    StrokeJoin,
};

use crate::color::ColorSpace;
use crate::geometry::{Affine2D, Viewport};
use crate::image::RgbaImage;

/// Key identifying a font face stored in a [`FrameScene`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FontKey {
    /// Stable identifier of the shared font blob reported by the text crate.
    pub blob_id: u64,
    /// Face index within a font collection.
    pub index: u32,
}

/// A resolved paint for a shape or text draw operation.
#[derive(Debug, Clone, PartialEq)]
pub enum PaintSpec {
    /// A solid sRGB color.
    Solid(Color),
    /// A linear gradient in node-local coordinates.
    LinearGradient {
        /// Gradient stops sorted by position.
        stops: Vec<GradientStop>,
        /// Start point in node-local coordinates.
        from: Point,
        /// End point in node-local coordinates.
        to: Point,
    },
    /// A radial gradient in node-local coordinates.
    RadialGradient {
        /// Gradient stops sorted by position.
        stops: Vec<GradientStop>,
        /// Center in node-local coordinates.
        center: Point,
        /// Radius in logical pixels.
        radius: f32,
    },
    /// An image paint referencing a decoded asset in [`FrameScene::images`].
    Image {
        /// Content reference from the document.
        reference: String,
        /// How the image is fitted into the bounds.
        scale_mode: ImageScaleMode,
    },
}

impl PaintSpec {
    /// Returns a representative color for backends that cannot evaluate the paint directly.
    #[must_use]
    pub fn representative_color(&self) -> Color {
        match self {
            Self::Solid(color) => *color,
            Self::LinearGradient { stops, .. } | Self::RadialGradient { stops, .. } => {
                stops.first().map_or(Color::TRANSPARENT, |stop| stop.color)
            }
            Self::Image { .. } => Color::new(0.82, 0.82, 0.82, 1.0),
        }
    }

    /// Returns whether this paint has no visible contribution.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Solid(color) => color.a <= 0.0,
            Self::LinearGradient { stops, .. } | Self::RadialGradient { stops, .. } => {
                stops.is_empty()
            }
            Self::Image { .. } => false,
        }
    }
}

/// Stroke parameters for a stroked shape draw.
#[derive(Debug, Clone, PartialEq)]
pub struct StrokeStyle {
    /// Stroke width in logical pixels.
    pub width: f32,
    /// Alignment relative to the shape outline.
    pub align: StrokeAlign,
    /// Line cap.
    pub cap: StrokeCap,
    /// Line join.
    pub join: StrokeJoin,
    /// Dash pattern in logical pixels.
    pub dash: Vec<f32>,
}

/// A shape geometry in node-local coordinates `0..width` by `0..height`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    /// A rounded rectangle with per-corner radii.
    RoundedRect {
        /// Width in logical pixels.
        width: f32,
        /// Height in logical pixels.
        height: f32,
        /// Corner radii clamped by the renderer when building paths.
        radii: CornerRadii,
    },
    /// An ellipse inscribed in the node bounds.
    Ellipse {
        /// Width in logical pixels.
        width: f32,
        /// Height in logical pixels.
        height: f32,
    },
    /// A regular polygon inscribed in the node bounds.
    Polygon {
        /// Width in logical pixels.
        width: f32,
        /// Height in logical pixels.
        height: f32,
        /// Number of sides.
        sides: u32,
    },
    /// A star inscribed in the node bounds.
    Star {
        /// Width in logical pixels.
        width: f32,
        /// Height in logical pixels.
        height: f32,
        /// Number of outer points.
        points: u32,
        /// Inner radius ratio in `0.0..=1.0`.
        inner_ratio: f32,
    },
    /// A line segment from `(x0, y0)` to `(x1, y1)` in node-local coordinates.
    Line {
        /// Start x.
        x0: f32,
        /// Start y.
        y0: f32,
        /// End x.
        x1: f32,
        /// End y.
        y1: f32,
    },
}

/// A filled or stroked shape draw command.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeDraw {
    /// Source node, when known.
    pub node: Option<NodeId>,
    /// Node-local to world transform.
    pub transform: Affine2D,
    /// Intersected world-space clip rectangle, if any ancestor clips.
    pub clip: Option<Rect>,
    /// Accumulated opacity and paint opacity, in `0.0..=1.0`.
    pub opacity: f32,
    /// Geometry in node-local coordinates.
    pub shape: Shape,
    /// Fill or stroke paint in node-local coordinates.
    pub paint: PaintSpec,
    /// Stroke parameters when this command strokes the shape.
    pub stroke: Option<StrokeStyle>,
}

/// A positioned glyph in text-local layout coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlyphPlacement {
    /// Glyph identifier in the font.
    pub glyph_id: u32,
    /// Glyph origin x in node-local coordinates.
    pub x: f32,
    /// Glyph origin y (baseline) in node-local coordinates.
    pub y: f32,
    /// Horizontal advance.
    pub advance: f32,
}

/// A run of positioned glyphs sharing one font and size.
#[derive(Debug, Clone, PartialEq)]
pub struct TextRun {
    /// Font face key into [`FrameScene::fonts`].
    pub font: FontKey,
    /// Font size in logical pixels.
    pub font_size: f32,
    /// Normalized variation coordinates as raw `F2Dot14` bits.
    pub normalized_coords: Vec<i16>,
    /// Whether synthetic bold should be applied.
    pub synthetic_bold: bool,
    /// Synthetic italic skew in degrees, when requested.
    pub synthetic_skew_degrees: Option<f32>,
    /// Run left edge in node-local layout coordinates.
    pub x: f32,
    /// Run baseline in node-local layout coordinates.
    pub y: f32,
    /// Run advance width.
    pub advance: f32,
    /// Whether to draw an underline.
    pub underline: bool,
    /// Whether to draw a strikethrough.
    pub strikethrough: bool,
    /// Positioned glyphs in visual order.
    pub glyphs: Vec<GlyphPlacement>,
}

/// A text draw command.
#[derive(Debug, Clone, PartialEq)]
pub struct TextDraw {
    /// Source node.
    pub node: Option<NodeId>,
    /// Node-local to world transform.
    pub transform: Affine2D,
    /// Intersected world-space clip rectangle.
    pub clip: Option<Rect>,
    /// Accumulated opacity and paint opacity, in `0.0..=1.0`.
    pub opacity: f32,
    /// Text fill paint in node-local coordinates.
    pub paint: PaintSpec,
    /// Glyph runs in painter order.
    pub runs: Vec<TextRun>,
}

/// One drawable item in a [`FrameScene`].
#[derive(Debug, Clone, PartialEq)]
pub enum DrawOp {
    /// A filled or stroked shape.
    Shape(ShapeDraw),
    /// Positioned text glyphs.
    Text(TextDraw),
}

/// A complete, backend-neutral render frame built from a document page.
#[derive(Debug, Clone)]
pub struct FrameScene {
    /// Viewport and scale used to build the transforms.
    pub viewport: Viewport,
    /// Opaque or translucent background color.
    pub background: Color,
    /// Working color space of this frame.
    pub color_space: ColorSpace,
    /// Draw operations in painter order.
    pub ops: Vec<DrawOp>,
    /// Font blobs referenced by [`TextDraw`] runs.
    pub fonts: HashMap<FontKey, Arc<[u8]>>,
    /// Decoded image assets referenced by image paints, keyed by content reference.
    pub images: HashMap<String, Arc<RgbaImage>>,
}

impl FrameScene {
    /// Creates an empty scene with the given viewport and background.
    #[must_use]
    pub fn new(viewport: Viewport, background: Color) -> Self {
        Self {
            viewport,
            background,
            color_space: ColorSpace::Srgb,
            ops: Vec::new(),
            fonts: HashMap::new(),
            images: HashMap::new(),
        }
    }

    /// Validates the viewport and returns the output pixel dimensions.
    pub fn pixel_size(&self) -> Result<(u32, u32), crate::error::RenderError> {
        self.viewport.pixel_size()
    }

    /// Returns whether the scene has no draw operations.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Returns the number of draw operations.
    #[must_use]
    pub fn len(&self) -> usize {
        self.ops.len()
    }
}
