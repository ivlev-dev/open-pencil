//! Builds a backend-neutral [`FrameScene`] from a document page.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use open_pencil_graph::{
    Color, CornerRadii, Document, GradientStop, Node, NodeId, NodeKind, Paint, PaintKind, Rect,
    TextAlign as GraphTextAlign, TextAutoResize, TextWrap, VerticalAlign,
};
use open_pencil_text::{LineHeight, TextAlign as TextStyleAlign, TextEngine, TextStyle, WordBreak};

use crate::error::RenderError;
use crate::geometry::{Affine2D, Viewport, intersect_rects, transformed_bounds};
use crate::glyph::font_key_from_resource;
use crate::scene::{
    DrawOp, FontKey, FrameScene, GlyphPlacement, PaintSpec, Shape, ShapeDraw, StrokeStyle,
    TextDraw, TextRun,
};

/// Maximum nesting depth the scene builder descends into before stopping.
pub const MAX_TRAVERSAL_DEPTH: u32 = 1024;

/// Default polygon side count until the graph carries a per-node point count.
pub const DEFAULT_POLYGON_SIDES: u32 = 3;
/// Default star point count until the graph carries a per-node point count.
pub const DEFAULT_STAR_POINTS: u32 = 5;
/// Default star inner radius ratio until the graph carries the value.
pub const DEFAULT_STAR_INNER_RATIO: f32 = 0.382;

/// Builds [`FrameScene`] display lists from document pages, reusing font blobs across frames.
#[derive(Debug, Default)]
pub struct SceneBuilder {
    font_cache: HashMap<FontKey, Arc<[u8]>>,
}

impl SceneBuilder {
    /// Creates an empty scene builder.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Builds a frame for `page` using `viewport` and `background`.
    pub fn build(
        &mut self,
        document: &Document,
        page: NodeId,
        viewport: Viewport,
        background: Color,
        text_engine: &mut TextEngine,
    ) -> Result<FrameScene, RenderError> {
        viewport.pixel_size()?;
        let page_node = document
            .get(page)
            .filter(|node| document.is_page(page) && node.kind.is_page())
            .ok_or(RenderError::PageNotFound(page))?;
        let mut scene = FrameScene::new(viewport, sanitize_color(background));
        let root_ids = page_node.children.clone();
        let mut walker = Walker {
            document,
            text_engine,
            font_cache: &mut self.font_cache,
            used_fonts: HashMap::new(),
            visited: HashSet::new(),
            ops: Vec::new(),
        };
        for child in root_ids {
            walker.visit_node(child, Affine2D::IDENTITY, None, 1.0, 0);
        }
        scene.ops = walker.ops;
        scene.fonts = walker.used_fonts;
        Ok(scene)
    }
}

struct Walker<'a> {
    document: &'a Document,
    text_engine: &'a mut TextEngine,
    font_cache: &'a mut HashMap<FontKey, Arc<[u8]>>,
    used_fonts: HashMap<FontKey, Arc<[u8]>>,
    visited: HashSet<NodeId>,
    ops: Vec<DrawOp>,
}

impl Walker<'_> {
    fn visit_node(
        &mut self,
        id: NodeId,
        parent_world: Affine2D,
        parent_clip: Option<Rect>,
        parent_opacity: f32,
        depth: u32,
    ) {
        if depth > MAX_TRAVERSAL_DEPTH || !self.visited.insert(id) {
            return;
        }
        let Some(node) = self.document.get(id) else {
            return;
        };
        if !node.visible {
            return;
        }
        let transform = &node.transform;
        if !transform.is_valid() {
            return;
        }
        let opacity = if node.opacity.is_finite() {
            node.opacity.clamp(0.0, 1.0)
        } else {
            return;
        };
        if opacity <= 0.0 {
            return;
        }
        let local = local_matrix(
            transform.x,
            transform.y,
            transform.width,
            transform.height,
            transform.rotation,
        );
        let world = parent_world.concat(local);
        if !world.is_finite() {
            return;
        }
        let opacity = (parent_opacity * opacity).clamp(0.0, 1.0);
        if opacity <= 0.0 {
            return;
        }
        let clip = if node.clip_content {
            let bounds = transformed_bounds(world, transform.width, transform.height);
            let clipped = match parent_clip {
                Some(parent) => match intersect_rects(parent, bounds) {
                    Some(rect) => rect,
                    None => return,
                },
                None => bounds,
            };
            if clipped.width <= 0.0 || clipped.height <= 0.0 {
                return;
            }
            Some(clipped)
        } else {
            parent_clip
        };

        let shape = shape_for_node(node);
        let fills: Vec<(PaintSpec, f32)> = node
            .fills
            .iter()
            .filter_map(|paint| {
                paint_spec_from_paint(paint).map(|spec| (spec, sanitize_opacity(paint.opacity)))
            })
            .collect();

        match node.kind {
            NodeKind::Text | NodeKind::Spec => {
                if let Some((paint, paint_opacity)) = fills.first() {
                    self.push_text(
                        node,
                        world,
                        clip,
                        (opacity * paint_opacity).clamp(0.0, 1.0),
                        paint.clone(),
                    );
                }
            }
            _ => {
                if let Some(shape) = shape.clone() {
                    for (paint, paint_opacity) in &fills {
                        let paint_opacity = (opacity * paint_opacity).clamp(0.0, 1.0);
                        self.push_shape(
                            node,
                            world,
                            clip,
                            paint_opacity,
                            shape.clone(),
                            paint.clone(),
                            None,
                        );
                    }
                }
                if matches!(node.kind, NodeKind::Sticky | NodeKind::ShapeWithText) {
                    self.push_text(node, world, clip, opacity, PaintSpec::Solid(Color::BLACK));
                }
            }
        }

        for child in &node.children {
            self.visit_node(*child, world, clip, opacity, depth.saturating_add(1));
        }

        if let Some(shape) = shape {
            for stroke in &node.strokes {
                if !stroke.visible || !stroke.paint.visible {
                    continue;
                }
                if !stroke.weight.is_finite() || stroke.weight <= 0.0 {
                    continue;
                }
                let Some(paint) = paint_spec_from_paint(&stroke.paint) else {
                    continue;
                };
                let stroke_style = StrokeStyle {
                    width: stroke.weight,
                    align: stroke.align,
                    cap: stroke.cap,
                    join: stroke.join,
                    dash: stroke.dash_pattern.clone(),
                };
                let stroke_opacity =
                    (opacity * sanitize_opacity(stroke.paint.opacity)).clamp(0.0, 1.0);
                if stroke_opacity <= 0.0 {
                    continue;
                }
                self.push_shape(
                    node,
                    world,
                    clip,
                    stroke_opacity,
                    shape.clone(),
                    paint,
                    Some(stroke_style),
                );
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "shape emission takes explicit painter state from the traversal"
    )]
    fn push_shape(
        &mut self,
        node: &Node,
        transform: Affine2D,
        clip: Option<Rect>,
        opacity: f32,
        shape: Shape,
        paint: PaintSpec,
        stroke: Option<StrokeStyle>,
    ) {
        if paint.is_empty() || opacity <= 0.0 {
            return;
        }
        self.ops.push(DrawOp::Shape(ShapeDraw {
            node: Some(node.id),
            transform,
            clip,
            opacity,
            shape,
            paint,
            stroke,
        }));
    }

    fn push_text(
        &mut self,
        node: &Node,
        transform: Affine2D,
        clip: Option<Rect>,
        opacity: f32,
        paint: PaintSpec,
    ) {
        let Some(payload) = node.text.as_deref() else {
            return;
        };
        if payload.content.is_empty() {
            return;
        }
        if !payload.font_size.is_finite() || payload.font_size <= 0.0 {
            return;
        }
        let width = node.transform.width.max(0.0);
        let height = node.transform.height.max(0.0);
        let (max_width, unbounded) = match (payload.wrap, payload.auto_resize) {
            (TextWrap::NoWrap, _) | (_, TextAutoResize::WidthAndHeight) => (None, true),
            _ => (Some(width), false),
        };
        let align = map_text_align(payload.align);
        let mut style = TextStyle::default()
            .with_family(if payload.font_family.trim().is_empty() {
                String::from("Inter")
            } else {
                payload.font_family.to_string()
            })
            .with_size(payload.font_size)
            .with_weight(payload.font_weight.clamp(1, 1000))
            .with_italic(payload.italic)
            .with_letter_spacing(payload.letter_spacing)
            .with_align(align)
            .with_max_width(max_width);
        style.line_height = match payload.line_height {
            Some(px) if px.is_finite() && px > 0.0 => LineHeight::Pixels(px),
            _ => LineHeight::Normal,
        };
        style.word_break = match payload.wrap {
            TextWrap::Character => WordBreak::BreakAll,
            TextWrap::Word | TextWrap::NoWrap => WordBreak::Normal,
        };
        let layout = match self
            .text_engine
            .layout(payload.content.as_ref(), &style, max_width)
        {
            Ok(layout) => layout,
            Err(_) => return,
        };
        let x_offset = if unbounded {
            match payload.align {
                GraphTextAlign::Center => (width - layout.width) * 0.5,
                GraphTextAlign::Right => width - layout.width,
                GraphTextAlign::Left | GraphTextAlign::Justified => 0.0,
            }
        } else {
            0.0
        };
        let y_offset = match payload.vertical_align {
            VerticalAlign::Top => 0.0,
            VerticalAlign::Center => (height - layout.height) * 0.5,
            VerticalAlign::Bottom => height - layout.height,
        };
        let mut runs = Vec::new();
        for run in layout.glyph_runs() {
            if run.glyphs.is_empty() && !run.underline && !run.strikethrough {
                continue;
            }
            let font = font_key_from_resource(&run.font);
            let bytes = if let Some(bytes) = self.font_cache.get(&font) {
                Arc::clone(bytes)
            } else {
                let bytes: Arc<[u8]> = Arc::from(run.font.bytes());
                self.font_cache.insert(font, Arc::clone(&bytes));
                bytes
            };
            self.used_fonts.entry(font).or_insert(bytes);
            let glyphs = run
                .glyphs
                .iter()
                .map(|glyph| GlyphPlacement {
                    glyph_id: glyph.glyph_id,
                    x: glyph.x + x_offset,
                    y: glyph.y + y_offset,
                    advance: glyph.advance,
                })
                .collect();
            runs.push(TextRun {
                font,
                font_size: run.font_size,
                normalized_coords: run.normalized_coords.clone(),
                synthetic_bold: run.synthetic_bold,
                synthetic_skew_degrees: run.synthetic_skew_degrees,
                x: run.x + x_offset,
                y: run.y + y_offset,
                advance: run.advance,
                underline: run.underline,
                strikethrough: run.strikethrough,
                glyphs,
            });
        }
        if runs.is_empty() {
            return;
        }
        self.ops.push(DrawOp::Text(TextDraw {
            node: Some(node.id),
            transform,
            clip,
            opacity,
            paint,
            runs,
        }));
    }
}

fn map_text_align(align: GraphTextAlign) -> TextStyleAlign {
    match align {
        GraphTextAlign::Left => TextStyleAlign::Left,
        GraphTextAlign::Center => TextStyleAlign::Center,
        GraphTextAlign::Right => TextStyleAlign::Right,
        GraphTextAlign::Justified => TextStyleAlign::Justify,
    }
}

fn local_matrix(x: f32, y: f32, width: f32, height: f32, rotation_degrees: f32) -> Affine2D {
    let half_w = width * 0.5;
    let half_h = height * 0.5;
    let rotate = Affine2D::rotate_radians(rotation_degrees.to_radians());
    Affine2D::translate(x + half_w, y + half_h)
        .concat(rotate)
        .concat(Affine2D::translate(-half_w, -half_h))
}

fn shape_for_node(node: &Node) -> Option<Shape> {
    let width = node.transform.width;
    let height = node.transform.height;
    match node.kind {
        NodeKind::Rectangle
        | NodeKind::Frame
        | NodeKind::Component
        | NodeKind::ComponentSet
        | NodeKind::Instance
        | NodeKind::Section
        | NodeKind::Slide
        | NodeKind::SlideRow
        | NodeKind::SlideGrid
        | NodeKind::Sticky
        | NodeKind::ShapeWithText
        | NodeKind::Vector => {
            if width <= 0.0 || height <= 0.0 {
                return None;
            }
            let radii = clamp_radii(node.corner_radius, width, height);
            Some(Shape::RoundedRect {
                width,
                height,
                radii,
            })
        }
        NodeKind::Ellipse => {
            if width <= 0.0 || height <= 0.0 {
                return None;
            }
            Some(Shape::Ellipse { width, height })
        }
        NodeKind::Polygon => {
            if width <= 0.0 || height <= 0.0 {
                return None;
            }
            Some(Shape::Polygon {
                width,
                height,
                sides: DEFAULT_POLYGON_SIDES,
            })
        }
        NodeKind::Star => {
            if width <= 0.0 || height <= 0.0 {
                return None;
            }
            Some(Shape::Star {
                width,
                height,
                points: DEFAULT_STAR_POINTS,
                inner_ratio: DEFAULT_STAR_INNER_RATIO,
            })
        }
        NodeKind::Line => {
            if width == 0.0 && height == 0.0 {
                return None;
            }
            Some(Shape::Line {
                x0: 0.0,
                y0: 0.0,
                x1: width,
                y1: height,
            })
        }
        NodeKind::Group
        | NodeKind::Text
        | NodeKind::Spec
        | NodeKind::Canvas
        | NodeKind::BooleanOperation
        | NodeKind::Connector => None,
    }
}

fn clamp_radii(radii: CornerRadii, width: f32, height: f32) -> CornerRadii {
    let limit = (width.min(height) * 0.5).max(0.0);
    let clamp = |value: f32| {
        if value.is_finite() {
            value.clamp(0.0, limit)
        } else {
            0.0
        }
    };
    CornerRadii {
        top_left: clamp(radii.top_left),
        top_right: clamp(radii.top_right),
        bottom_right: clamp(radii.bottom_right),
        bottom_left: clamp(radii.bottom_left),
    }
}

/// Converts a graph paint into a sanitized scene paint, or `None` when it draws nothing.
#[must_use]
pub fn paint_spec_from_paint(paint: &Paint) -> Option<PaintSpec> {
    if !paint.visible || !paint.opacity.is_finite() || paint.opacity <= 0.0 {
        return None;
    }
    let opacity = sanitize_opacity(paint.opacity);
    if opacity <= 0.0 {
        return None;
    }
    let spec = match &paint.kind {
        PaintKind::Solid(color) => PaintSpec::Solid(sanitize_color(*color)),
        PaintKind::LinearGradient { stops, from, to } => {
            if !from.is_finite() || !to.is_finite() {
                return None;
            }
            let stops = sanitized_stops(stops);
            if stops.is_empty() {
                return None;
            }
            PaintSpec::LinearGradient {
                stops,
                from: *from,
                to: *to,
            }
        }
        PaintKind::RadialGradient {
            stops,
            center,
            radius,
        } => {
            if !center.is_finite() || !radius.is_finite() || *radius < 0.0 {
                return None;
            }
            let stops = sanitized_stops(stops);
            if stops.is_empty() {
                return None;
            }
            PaintSpec::RadialGradient {
                stops,
                center: *center,
                radius: *radius,
            }
        }
        PaintKind::Image(image) => PaintSpec::Image {
            reference: image.image_ref.to_string(),
            scale_mode: image.scale_mode,
        },
    };
    if spec.is_empty() { None } else { Some(spec) }
}

fn sanitized_stops(stops: &[GradientStop]) -> Vec<GradientStop> {
    let mut sanitized: Vec<GradientStop> = stops
        .iter()
        .filter_map(|stop| {
            if stop.position.is_finite() && stop.color.is_finite() {
                Some(GradientStop {
                    position: stop.position.clamp(0.0, 1.0),
                    color: sanitize_color(stop.color),
                })
            } else {
                None
            }
        })
        .collect();
    sanitized.sort_by(|a, b| a.position.total_cmp(&b.position));
    sanitized
}

pub(crate) fn sanitize_color(color: Color) -> Color {
    let channel = |value: f32| {
        if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    Color::new(
        channel(color.r),
        channel(color.g),
        channel(color.b),
        channel(color.a),
    )
}

fn sanitize_opacity(opacity: f32) -> f32 {
    if opacity.is_finite() {
        opacity.clamp(0.0, 1.0)
    } else {
        0.0
    }
}
