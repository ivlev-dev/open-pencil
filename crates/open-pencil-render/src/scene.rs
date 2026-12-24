//! Retained render display list built from a document page.
//!
//! The display list is backend-neutral: the CPU rasterizer (`tiny-skia`) and the GPU renderer
//! (`wgpu`) both consume the same [`FrameScene`].

use std::collections::HashMap;
use std::sync::Arc;

use open_pencil_graph::{
    BlendMode, Color, CornerRadii, Effect, GradientStop, ImageAdjustments, ImageScaleMode,
    MaskType, MeshGradientPoint, NodeId, Point, Rect, ShaderPaint, StrokeAlign, StrokeCap,
    StrokeJoin,
};

use crate::color::ColorSpace;
use crate::geometry::{Affine2D, Viewport};
use crate::image::RgbaImage;

/// Placeholder color used when an image paint cannot be resolved or decoded.
pub(crate) const IMAGE_PLACEHOLDER_COLOR: Color = Color::new(0.82, 0.82, 0.82, 1.0);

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
    /// An image paint resolved through [`FrameScene::images`].
    Image {
        /// Content reference from the document.
        reference: String,
        /// How the image is fitted into the bounds.
        scale_mode: ImageScaleMode,
        /// Color adjustments applied to the decoded pixels.
        adjustments: ImageAdjustments,
    },
    /// A mesh gradient interpolated from positioned color points.
    MeshGradient {
        /// Sanitized color points.
        points: Vec<MeshGradientPoint>,
    },
    /// A shader paint with an approximate CPU fallback.
    Shader {
        /// Sanitized shader source and parameters.
        paint: ShaderPaint,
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
            Self::Image { .. } => IMAGE_PLACEHOLDER_COLOR,
            Self::MeshGradient { points } => points
                .first()
                .map_or(Color::TRANSPARENT, |point| point.color),
            Self::Shader { paint } => paint.fallback,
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
            Self::MeshGradient { points } => points.is_empty(),
            Self::Shader { .. } => false,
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

/// A normalized SVG path segment in node-local coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathSegment {
    /// Starts a new subpath at `(x, y)`.
    Move {
        /// X coordinate.
        x: f32,
        /// Y coordinate.
        y: f32,
    },
    /// Draws a line to `(x, y)`.
    Line {
        /// X coordinate.
        x: f32,
        /// Y coordinate.
        y: f32,
    },
    /// Draws a cubic Bézier curve to `(x, y)` with two control points.
    Cubic {
        /// First control point x.
        x1: f32,
        /// First control point y.
        y1: f32,
        /// Second control point x.
        x2: f32,
        /// Second control point y.
        y2: f32,
        /// End x.
        x: f32,
        /// End y.
        y: f32,
    },
    /// Closes the current subpath.
    Close,
}

/// Fill rule used when rasterizing a path shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillRule {
    /// Non-zero winding rule.
    Winding,
    /// Even-odd rule.
    EvenOdd,
}

/// A shape geometry in node-local coordinates `0..width` by `0..height`.
#[derive(Debug, Clone, PartialEq)]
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
    /// An arbitrary normalized path in node-local coordinates.
    Path {
        /// Normalized path segments.
        segments: Vec<PathSegment>,
        /// Fill rule used for filled draws.
        fill_rule: FillRule,
    },
}

/// A quadrilateral clip polygon in world coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipPolygon {
    /// Corners in clockwise order.
    pub points: [Point; 4],
}

/// A filled or stroked shape draw command.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeDraw {
    /// Source node, when known.
    pub node: Option<NodeId>,
    /// Node-local to world transform.
    pub transform: Affine2D,
    /// Intersected world-space axis-aligned clip rectangle, if any ancestor clips.
    pub clip: Option<Rect>,
    /// World-space clip polygons for rotated or skewed ancestor clips.
    pub clip_polygons: Vec<ClipPolygon>,
    /// Accumulated opacity and paint opacity, in `0.0..=1.0`.
    pub opacity: f32,
    /// Accumulated ancestor and layer opacity without paint opacity, used by effects.
    pub layer_opacity: f32,
    /// Blend mode applied when compositing the draw.
    pub blend_mode: BlendMode,
    /// Geometry in node-local coordinates.
    pub shape: Shape,
    /// Fill or stroke paint in node-local coordinates.
    pub paint: PaintSpec,
    /// Stroke parameters when this command strokes the shape.
    pub stroke: Option<StrokeStyle>,
    /// Sanitized visual effects applied to this draw.
    pub effects: Vec<Effect>,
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
    /// Clockwise glyph rotation in degrees for text placed along a path.
    pub rotation_degrees: f32,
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
    /// Explicit run color override.
    pub color: Option<Color>,
    /// Positioned glyphs in visual order.
    pub glyphs: Vec<GlyphPlacement>,
}

/// A placeholder or embedded content box placed in the text flow.
#[derive(Debug, Clone, PartialEq)]
pub struct TextInlineObject {
    /// Left edge in node-local coordinates.
    pub x: f32,
    /// Top edge in node-local coordinates.
    pub y: f32,
    /// Width in logical pixels.
    pub width: f32,
    /// Height in logical pixels.
    pub height: f32,
    /// Referenced document node.
    pub node: Option<NodeId>,
    /// Referenced image or asset key.
    pub asset_ref: Option<String>,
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
    /// World-space clip polygons for rotated or skewed ancestor clips.
    pub clip_polygons: Vec<ClipPolygon>,
    /// Accumulated opacity and paint opacity, in `0.0..=1.0`.
    pub opacity: f32,
    /// Blend mode applied when compositing the glyphs.
    pub blend_mode: BlendMode,
    /// Text fill paint in node-local coordinates.
    pub paint: PaintSpec,
    /// Glyph runs in painter order.
    pub runs: Vec<TextRun>,
    /// Inline object placeholders in node-local coordinates.
    pub inline_objects: Vec<TextInlineObject>,
}

/// An isolated group composited once with its own opacity and blend mode.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupDraw {
    /// Source container node, when known.
    pub node: Option<NodeId>,
    /// Group opacity in `0.0..=1.0`.
    pub opacity: f32,
    /// Blend mode used when compositing the group.
    pub blend_mode: BlendMode,
    /// Ancestor world-space clip rectangle.
    pub clip: Option<Rect>,
    /// Ancestor world-space clip polygons.
    pub clip_polygons: Vec<ClipPolygon>,
    /// Group contents in painter order.
    pub children: Vec<DrawOp>,
}

/// A mask run: masks are rendered into coverage applied to the masked siblings.
#[derive(Debug, Clone, PartialEq)]
pub struct MaskDraw {
    /// Source parent container, when known.
    pub node: Option<NodeId>,
    /// Mask combination mode.
    pub mask_type: MaskType,
    /// Ancestor world-space clip rectangle.
    pub clip: Option<Rect>,
    /// Ancestor world-space clip polygons.
    pub clip_polygons: Vec<ClipPolygon>,
    /// Mask layers rendered into coverage.
    pub masks: Vec<DrawOp>,
    /// Siblings masked by the mask layers.
    pub children: Vec<DrawOp>,
}

/// One drawable item in a [`FrameScene`].
#[derive(Debug, Clone, PartialEq)]
pub enum DrawOp {
    /// A filled or stroked shape.
    Shape(ShapeDraw),
    /// Positioned text glyphs.
    Text(TextDraw),
    /// An isolated opacity or blend-mode group.
    Group(GroupDraw),
    /// A mask run applied to following siblings.
    Mask(MaskDraw),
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
    /// Decoded image assets referenced by [`PaintSpec::Image`].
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

    /// Returns whether the GPU vertical slice can draw this scene without missing features.
    ///
    /// Scenes with arbitrary paths, masks, effects, non-normal blending, dashed strokes, rotated
    /// clips, inline text objects, or mesh/shader paints must use the CPU renderer.
    #[must_use]
    pub fn requires_cpu(&self) -> bool {
        self.ops.iter().any(draw_op_requires_cpu)
    }
}

fn draw_op_requires_cpu(op: &DrawOp) -> bool {
    match op {
        DrawOp::Shape(draw) => {
            !draw.effects.is_empty()
                || !draw.clip_polygons.is_empty()
                || !matches!(draw.blend_mode, BlendMode::Normal | BlendMode::PassThrough)
                || matches!(
                    draw.shape,
                    Shape::Polygon { .. } | Shape::Star { .. } | Shape::Path { .. }
                )
                || matches!(draw.shape, Shape::Line { .. } if matches!(&draw.paint, PaintSpec::Image { .. }))
                || draw
                    .stroke
                    .as_ref()
                    .is_some_and(|stroke| !stroke.dash.is_empty())
                || matches!(
                    &draw.paint,
                    PaintSpec::MeshGradient { .. } | PaintSpec::Shader { .. }
                )
        }
        DrawOp::Text(draw) => {
            !draw.clip_polygons.is_empty()
                || !matches!(draw.blend_mode, BlendMode::Normal | BlendMode::PassThrough)
                || !draw.inline_objects.is_empty()
                || matches!(
                    &draw.paint,
                    PaintSpec::Image { .. }
                        | PaintSpec::MeshGradient { .. }
                        | PaintSpec::Shader { .. }
                )
                || draw.runs.iter().any(|run| {
                    run.glyphs.iter().any(|glyph| {
                        glyph.rotation_degrees.abs() > f32::EPSILON
                            || run.synthetic_skew_degrees.is_some()
                    })
                })
        }
        DrawOp::Group(group) => {
            !group.clip_polygons.is_empty()
                || group.opacity < 1.0
                || !matches!(group.blend_mode, BlendMode::Normal | BlendMode::PassThrough)
                || group.children.iter().any(draw_op_requires_cpu)
        }
        DrawOp::Mask(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape_draw(shape: Shape) -> DrawOp {
        DrawOp::Shape(ShapeDraw {
            node: None,
            transform: Affine2D::IDENTITY,
            clip: None,
            clip_polygons: Vec::new(),
            opacity: 1.0,
            layer_opacity: 1.0,
            blend_mode: BlendMode::Normal,
            shape,
            paint: PaintSpec::Solid(Color::new(1.0, 0.0, 0.0, 1.0)),
            stroke: None,
            effects: Vec::new(),
        })
    }

    #[test]
    fn primitive_scene_stays_on_gpu_and_advanced_features_fall_back_to_cpu() {
        let viewport = Viewport::from_origin(100.0, 100.0, 1.0);
        let mut scene = FrameScene::new(viewport, Color::TRANSPARENT);
        scene.ops.push(shape_draw(Shape::RoundedRect {
            width: 20.0,
            height: 20.0,
            radii: CornerRadii::default(),
        }));
        assert!(!scene.requires_cpu());

        scene.ops.push(shape_draw(Shape::Polygon {
            width: 20.0,
            height: 20.0,
            sides: 5,
        }));
        assert!(scene.requires_cpu());

        let mut group_scene = FrameScene::new(viewport, Color::TRANSPARENT);
        group_scene.ops.push(DrawOp::Group(GroupDraw {
            node: None,
            opacity: 0.5,
            blend_mode: BlendMode::Normal,
            clip: None,
            clip_polygons: Vec::new(),
            children: Vec::new(),
        }));
        assert!(group_scene.requires_cpu());
    }
}
