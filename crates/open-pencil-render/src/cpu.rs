//! Deterministic CPU rasterizer backed by `tiny-skia`.
//!
//! This backend is used for headless rendering, CI, golden tests, and export. It consumes the same
//! [`FrameScene`] display list as the GPU renderer.

use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

use open_pencil_graph::{Color, CornerRadii, Document, NodeId, Point, Rect, StrokeCap, StrokeJoin};
use open_pencil_text::TextEngine;
use tiny_skia as sk;

use crate::builder::{SceneBuilder, sanitize_color};
use crate::error::RenderError;
use crate::geometry::{Affine2D, DeviceClip, Viewport, transformed_bounds};
use crate::glyph::{GlyphPathCache, synthetic_bold_width};
use crate::image::RgbaImage;
use crate::scene::{
    DrawOp, FrameScene, PaintSpec, Shape, ShapeDraw, StrokeStyle, TextDraw, TextRun,
};

const CUBIC_KAPPA: f32 = 0.552_284_8;
const MAX_POLYGON_SIDES: u32 = 1024;
const MAX_STAR_POINTS: u32 = 256;

/// Reusable CPU renderer owning its text engine and scene builder.
pub struct CpuRenderer {
    text_engine: TextEngine,
    scene_builder: SceneBuilder,
}

impl Default for CpuRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl CpuRenderer {
    /// Creates a CPU renderer with system fonts available to the text engine.
    #[must_use]
    pub fn new() -> Self {
        Self {
            text_engine: TextEngine::new(),
            scene_builder: SceneBuilder::new(),
        }
    }

    /// Creates a CPU renderer without system font discovery, for deterministic tests and bundled
    /// fonts registered explicitly.
    #[must_use]
    pub fn new_without_system_fonts() -> Self {
        Self {
            text_engine: TextEngine::new_without_system_fonts(),
            scene_builder: SceneBuilder::new(),
        }
    }

    /// Creates a CPU renderer around a caller-owned text engine.
    #[must_use]
    pub fn with_text_engine(text_engine: TextEngine) -> Self {
        Self {
            text_engine,
            scene_builder: SceneBuilder::new(),
        }
    }

    /// Access to the text engine for font registration.
    #[must_use]
    pub fn text_engine(&self) -> &TextEngine {
        &self.text_engine
    }

    /// Mutable access to the text engine for font registration.
    #[must_use]
    pub fn text_engine_mut(&mut self) -> &mut TextEngine {
        &mut self.text_engine
    }

    /// Builds a display list for a page.
    pub fn build_scene(
        &mut self,
        document: &Document,
        page: NodeId,
        viewport: Viewport,
        background: Color,
    ) -> Result<FrameScene, RenderError> {
        self.scene_builder
            .build(document, page, viewport, background, &mut self.text_engine)
    }

    /// Renders a prepared scene to an RGBA8 image.
    pub fn render_scene(&mut self, scene: &FrameScene) -> Result<RgbaImage, RenderError> {
        render_scene_cpu(scene)
    }

    /// Builds and renders a page in one call.
    pub fn render_document(
        &mut self,
        document: &Document,
        page: NodeId,
        viewport: Viewport,
        background: Color,
    ) -> Result<RgbaImage, RenderError> {
        let scene = self.build_scene(document, page, viewport, background)?;
        self.render_scene(&scene)
    }
}

/// Renders a document page on the CPU using system fonts.
pub fn render_cpu(
    document: &Document,
    page: NodeId,
    viewport: Viewport,
    background: Color,
) -> Result<RgbaImage, RenderError> {
    let mut builder = SceneBuilder::new();
    let mut text_engine = TextEngine::new();
    let scene = builder.build(document, page, viewport, background, &mut text_engine)?;
    render_scene_cpu(&scene)
}

/// Renders a document page on the CPU using a caller-owned text engine.
pub fn render_cpu_with_engine(
    document: &Document,
    page: NodeId,
    viewport: Viewport,
    background: Color,
    text_engine: &mut TextEngine,
) -> Result<RgbaImage, RenderError> {
    let mut builder = SceneBuilder::new();
    let scene = builder.build(document, page, viewport, background, text_engine)?;
    render_scene_cpu(&scene)
}

/// Renders a prepared scene on the CPU.
pub fn render_scene_cpu(scene: &FrameScene) -> Result<RgbaImage, RenderError> {
    let (width, height) = scene.viewport.pixel_size()?;
    let mut pixmap = sk::Pixmap::new(width, height).ok_or(RenderError::InvalidImage {
        width,
        height,
        reason: "could not allocate pixmap",
    })?;
    pixmap.fill(skia_color(scene.background, 1.0));
    let mut masks = HashMap::new();
    let mut glyphs = GlyphPathCache::new();
    for op in &scene.ops {
        match op {
            DrawOp::Shape(draw) => draw_shape(&mut pixmap, scene, draw, &mut masks),
            DrawOp::Text(draw) => draw_text(&mut pixmap, scene, draw, &mut masks, &mut glyphs),
        }
    }
    let pixels = pixmap.take_demultiplied();
    RgbaImage::from_pixels(width, height, pixels)
}

fn draw_shape(
    pixmap: &mut sk::Pixmap,
    scene: &FrameScene,
    draw: &ShapeDraw,
    masks: &mut HashMap<DeviceClip, sk::Mask>,
) {
    let (canvas_width, canvas_height) = scene.viewport.pixel_size().unwrap_or((0, 0));
    if canvas_width == 0 || canvas_height == 0 {
        return;
    }
    if !shape_may_be_visible(draw, scene.viewport) {
        return;
    }
    let Some(mask) = clip_mask(
        masks,
        draw.clip,
        scene.viewport,
        canvas_width,
        canvas_height,
    ) else {
        return;
    };
    let Some(path) = build_shape_path(&draw.shape) else {
        return;
    };
    let Some(paint) = skia_paint(&draw.paint, draw.opacity, Point::ZERO) else {
        return;
    };
    let device = scene.viewport.device_matrix().concat(draw.transform);
    let transform = to_skia(device);
    if let Some(stroke) = &draw.stroke {
        let Some(sk_stroke) = skia_stroke(stroke) else {
            return;
        };
        pixmap.stroke_path(&path, &paint, &sk_stroke, transform, mask);
    } else {
        pixmap.fill_path(&path, &paint, sk::FillRule::Winding, transform, mask);
    }
}

fn draw_text(
    pixmap: &mut sk::Pixmap,
    scene: &FrameScene,
    draw: &TextDraw,
    masks: &mut HashMap<DeviceClip, sk::Mask>,
    glyphs: &mut GlyphPathCache,
) {
    let (canvas_width, canvas_height) = scene.viewport.pixel_size().unwrap_or((0, 0));
    if canvas_width == 0 || canvas_height == 0 {
        return;
    }
    let Some(mask) = clip_mask(
        masks,
        draw.clip,
        scene.viewport,
        canvas_width,
        canvas_height,
    ) else {
        return;
    };
    let device = scene.viewport.device_matrix().concat(draw.transform);
    let base = to_skia(device);
    let opacity = draw.opacity.clamp(0.0, 1.0);
    if opacity <= 0.0 {
        return;
    }
    for run in &draw.runs {
        draw_text_run(pixmap, scene, draw, run, base, opacity, mask, glyphs);
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "text run painting takes the already-resolved painter state"
)]
fn draw_text_run(
    pixmap: &mut sk::Pixmap,
    scene: &FrameScene,
    draw: &TextDraw,
    run: &TextRun,
    base: sk::Transform,
    opacity: f32,
    mask: Option<&sk::Mask>,
    glyphs: &mut GlyphPathCache,
) {
    let skew = run
        .synthetic_skew_degrees
        .filter(|degrees| degrees.is_finite())
        .map(|degrees| degrees.to_radians().tan())
        .filter(|value| value.is_finite());
    for glyph in &run.glyphs {
        let Some(path) = glyphs.get(
            &scene.fonts,
            run.font,
            glyph.glyph_id,
            run.font_size,
            &run.normalized_coords,
        ) else {
            continue;
        };
        if path.bounds().width() <= 0.0 && path.bounds().height() <= 0.0 {
            continue;
        }
        let mut transform = base.pre_concat(sk::Transform::from_translate(glyph.x, glyph.y));
        if let Some(k) = skew {
            transform = transform.pre_concat(sk::Transform::from_row(1.0, 0.0, -k, 1.0, 0.0, 0.0));
        }
        let Some(paint) = skia_paint(&draw.paint, opacity, Point::new(glyph.x, glyph.y)) else {
            continue;
        };
        pixmap.fill_path(&path, &paint, sk::FillRule::Winding, transform, mask);
        if run.synthetic_bold {
            let stroke = sk::Stroke {
                width: synthetic_bold_width(run.font_size),
                line_cap: sk::LineCap::Round,
                line_join: sk::LineJoin::Round,
                ..sk::Stroke::default()
            };
            pixmap.stroke_path(&path, &paint, &stroke, transform, mask);
        }
    }
    draw_text_decorations(pixmap, draw, run, base, opacity, mask);
}

fn draw_text_decorations(
    pixmap: &mut sk::Pixmap,
    draw: &TextDraw,
    run: &TextRun,
    base: sk::Transform,
    opacity: f32,
    mask: Option<&sk::Mask>,
) {
    if (!run.underline && !run.strikethrough) || run.advance <= 0.0 {
        return;
    }
    let Some(paint) = skia_paint(&draw.paint, opacity, Point::ZERO) else {
        return;
    };
    let thickness = (run.font_size * 0.07).max(1.0);
    let mut rectangles = Vec::with_capacity(2);
    if run.underline {
        let y = run.y + run.font_size * 0.12;
        rectangles.push(Rect::new(run.x, y, run.advance, thickness));
    }
    if run.strikethrough {
        let y = run.y - run.font_size * 0.3;
        rectangles.push(Rect::new(run.x, y, run.advance, thickness));
    }
    for rect in rectangles {
        let Some(sk_rect) = sk::Rect::from_xywh(rect.x, rect.y, rect.width, rect.height) else {
            continue;
        };
        let path = sk::PathBuilder::from_rect(sk_rect);
        pixmap.fill_path(&path, &paint, sk::FillRule::Winding, base, mask);
    }
}

fn shape_may_be_visible(draw: &ShapeDraw, viewport: Viewport) -> bool {
    let (width, height) = match &draw.shape {
        Shape::RoundedRect { width, height, .. }
        | Shape::Ellipse { width, height }
        | Shape::Polygon { width, height, .. }
        | Shape::Star { width, height, .. } => (*width, *height),
        Shape::Line { .. } => {
            return true;
        }
    };
    let mut bounds = transformed_bounds(draw.transform, width, height);
    let expansion = draw
        .stroke
        .as_ref()
        .map_or(0.0, |stroke| stroke.width * 2.0 + 1.0);
    bounds = Rect::new(
        bounds.x - expansion,
        bounds.y - expansion,
        bounds.width + expansion * 2.0,
        bounds.height + expansion * 2.0,
    );
    let viewport_rect = Rect::new(viewport.x, viewport.y, viewport.width, viewport.height);
    let Some(visible) = crate::geometry::intersect_rects(bounds, viewport_rect) else {
        return false;
    };
    if let Some(clip) = draw.clip {
        crate::geometry::intersect_rects(visible, clip).is_some()
    } else {
        true
    }
}

fn clip_mask(
    masks: &mut HashMap<DeviceClip, sk::Mask>,
    clip: Option<Rect>,
    viewport: Viewport,
    width: u32,
    height: u32,
) -> Option<Option<&sk::Mask>> {
    let device_clip = DeviceClip::from_world(clip, viewport, width, height)?;
    let full = device_clip.x == 0
        && device_clip.y == 0
        && device_clip.width == width
        && device_clip.height == height;
    if full {
        return Some(None);
    }
    if let std::collections::hash_map::Entry::Vacant(entry) = masks.entry(device_clip) {
        let mask = build_clip_mask(device_clip, width, height)?;
        entry.insert(mask);
    }
    masks.get(&device_clip).map(Some)
}

fn build_clip_mask(clip: DeviceClip, width: u32, height: u32) -> Option<sk::Mask> {
    let w = usize::try_from(width).ok()?;
    let h = usize::try_from(height).ok()?;
    let mut data = vec![0_u8; w.checked_mul(h)?];
    let x0 = usize::try_from(clip.x).ok()?;
    let y0 = usize::try_from(clip.y).ok()?;
    let x1 = usize::try_from(clip.x.checked_add(clip.width)?)
        .ok()?
        .min(w);
    let y1 = usize::try_from(clip.y.checked_add(clip.height)?)
        .ok()?
        .min(h);
    for y in y0..y1 {
        let row = y.checked_mul(w)?;
        let start = row.checked_add(x0)?;
        let end = row.checked_add(x1)?;
        data.get_mut(start..end)?.fill(255);
    }
    sk::Mask::from_vec(data, sk::IntSize::from_wh(width, height)?)
}

fn build_shape_path(shape: &Shape) -> Option<sk::Path> {
    match shape {
        Shape::RoundedRect {
            width,
            height,
            radii,
        } => rounded_rect_path(*width, *height, *radii),
        Shape::Ellipse { width, height } => {
            if *width <= 0.0 || *height <= 0.0 || !width.is_finite() || !height.is_finite() {
                return None;
            }
            let rect = sk::Rect::from_xywh(0.0, 0.0, *width, *height)?;
            sk::PathBuilder::from_oval(rect)
        }
        Shape::Polygon {
            width,
            height,
            sides,
        } => polygon_path(*width, *height, *sides),
        Shape::Star {
            width,
            height,
            points,
            inner_ratio,
        } => star_path(*width, *height, *points, *inner_ratio),
        Shape::Line { x0, y0, x1, y1 } => line_path(*x0, *y0, *x1, *y1),
    }
}

fn rounded_rect_path(width: f32, height: f32, radii: CornerRadii) -> Option<sk::Path> {
    if width <= 0.0 || height <= 0.0 || !width.is_finite() || !height.is_finite() {
        return None;
    }
    let limit = (width.min(height) * 0.5).max(0.0);
    let clamp = |value: f32| {
        if value.is_finite() {
            value.clamp(0.0, limit)
        } else {
            0.0
        }
    };
    let tl = clamp(radii.top_left);
    let tr = clamp(radii.top_right);
    let br = clamp(radii.bottom_right);
    let bl = clamp(radii.bottom_left);
    if tl <= 0.0 && tr <= 0.0 && br <= 0.0 && bl <= 0.0 {
        let rect = sk::Rect::from_xywh(0.0, 0.0, width, height)?;
        return Some(sk::PathBuilder::from_rect(rect));
    }
    let mut builder = sk::PathBuilder::new();
    builder.move_to(tl, 0.0);
    builder.line_to(width - tr, 0.0);
    if tr > 0.0 {
        builder.cubic_to(
            width - tr + CUBIC_KAPPA * tr,
            0.0,
            width,
            tr - CUBIC_KAPPA * tr,
            width,
            tr,
        );
    }
    builder.line_to(width, height - br);
    if br > 0.0 {
        builder.cubic_to(
            width,
            height - br + CUBIC_KAPPA * br,
            width - br + CUBIC_KAPPA * br,
            height,
            width - br,
            height,
        );
    }
    builder.line_to(bl, height);
    if bl > 0.0 {
        builder.cubic_to(
            bl - CUBIC_KAPPA * bl,
            height,
            0.0,
            height - bl + CUBIC_KAPPA * bl,
            0.0,
            height - bl,
        );
    }
    builder.line_to(0.0, tl);
    if tl > 0.0 {
        builder.cubic_to(
            0.0,
            tl - CUBIC_KAPPA * tl,
            tl - CUBIC_KAPPA * tl,
            0.0,
            tl,
            0.0,
        );
    }
    builder.close();
    builder.finish()
}

fn polygon_path(width: f32, height: f32, sides: u32) -> Option<sk::Path> {
    if width <= 0.0 || height <= 0.0 || !width.is_finite() || !height.is_finite() {
        return None;
    }
    let sides = sides.clamp(3, MAX_POLYGON_SIDES);
    let cx = width * 0.5;
    let cy = height * 0.5;
    let mut builder = sk::PathBuilder::new();
    for index in 0..sides {
        let angle = -FRAC_PI_2 + TAU * index as f32 / sides as f32;
        let x = cx + cx * angle.cos();
        let y = cy + cy * angle.sin();
        if index == 0 {
            builder.move_to(x, y);
        } else {
            builder.line_to(x, y);
        }
    }
    builder.close();
    builder.finish()
}

fn star_path(width: f32, height: f32, points: u32, inner_ratio: f32) -> Option<sk::Path> {
    if width <= 0.0 || height <= 0.0 || !width.is_finite() || !height.is_finite() {
        return None;
    }
    let points = points.clamp(1, MAX_STAR_POINTS);
    let ratio = if inner_ratio.is_finite() {
        inner_ratio.clamp(0.0, 1.0)
    } else {
        0.382
    };
    let cx = width * 0.5;
    let cy = height * 0.5;
    let total = points * 2;
    let mut builder = sk::PathBuilder::new();
    for index in 0..total {
        let angle = -FRAC_PI_2 + PI * index as f32 / points as f32;
        let scale = if index % 2 == 0 { 1.0 } else { ratio };
        let x = cx + cx * scale * angle.cos();
        let y = cy + cy * scale * angle.sin();
        if index == 0 {
            builder.move_to(x, y);
        } else {
            builder.line_to(x, y);
        }
    }
    builder.close();
    builder.finish()
}

fn line_path(x0: f32, y0: f32, x1: f32, y1: f32) -> Option<sk::Path> {
    if !x0.is_finite() || !y0.is_finite() || !x1.is_finite() || !y1.is_finite() {
        return None;
    }
    if (x1 - x0).abs() <= f32::EPSILON && (y1 - y0).abs() <= f32::EPSILON {
        return None;
    }
    let mut builder = sk::PathBuilder::new();
    builder.move_to(x0, y0);
    builder.line_to(x1, y1);
    builder.finish()
}

fn skia_stroke(stroke: &StrokeStyle) -> Option<sk::Stroke> {
    if !stroke.width.is_finite() || stroke.width < 0.0 {
        return None;
    }
    let line_cap = match stroke.cap {
        StrokeCap::Butt => sk::LineCap::Butt,
        StrokeCap::Round => sk::LineCap::Round,
        StrokeCap::Square => sk::LineCap::Square,
    };
    let line_join = match stroke.join {
        StrokeJoin::Miter => sk::LineJoin::Miter,
        StrokeJoin::Round => sk::LineJoin::Round,
        StrokeJoin::Bevel => sk::LineJoin::Bevel,
    };
    let dash = if stroke.dash.len() >= 2
        && stroke
            .dash
            .iter()
            .all(|value| value.is_finite() && *value >= 0.0)
    {
        let mut pattern = stroke.dash.clone();
        if !pattern.len().is_multiple_of(2) {
            pattern.extend_from_slice(&stroke.dash);
        }
        sk::StrokeDash::new(pattern, 0.0)
    } else {
        None
    };
    Some(sk::Stroke {
        width: stroke.width,
        line_cap,
        line_join,
        dash,
        ..sk::Stroke::default()
    })
}

fn skia_color(color: Color, opacity: f32) -> sk::Color {
    let color = sanitize_color(color);
    let alpha = if opacity.is_finite() {
        (color.a * opacity.clamp(0.0, 1.0)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    sk::Color::from_rgba(color.r, color.g, color.b, alpha).unwrap_or(sk::Color::TRANSPARENT)
}

fn skia_paint(spec: &PaintSpec, opacity: f32, shift: Point) -> Option<sk::Paint<'static>> {
    if !opacity.is_finite() || opacity <= 0.0 {
        return None;
    }
    let opacity = opacity.clamp(0.0, 1.0);
    let mut paint = sk::Paint {
        anti_alias: true,
        ..sk::Paint::default()
    };
    let shader = match spec {
        PaintSpec::Solid(color) => sk::Shader::SolidColor(skia_color(*color, opacity)),
        PaintSpec::LinearGradient { stops, from, to } => {
            let stops = skia_stops(stops, opacity);
            if stops.is_empty() {
                return None;
            }
            let start = sk::Point::from_xy(from.x - shift.x, from.y - shift.y);
            let end = sk::Point::from_xy(to.x - shift.x, to.y - shift.y);
            sk::LinearGradient::new(
                start,
                end,
                stops,
                sk::SpreadMode::Pad,
                sk::Transform::identity(),
            )?
        }
        PaintSpec::RadialGradient {
            stops,
            center,
            radius,
        } => {
            let stops = skia_stops(stops, opacity);
            if stops.is_empty() || !radius.is_finite() || *radius < 0.0 {
                return None;
            }
            let center = sk::Point::from_xy(center.x - shift.x, center.y - shift.y);
            sk::RadialGradient::new(
                center,
                0.0,
                center,
                *radius,
                stops,
                sk::SpreadMode::Pad,
                sk::Transform::identity(),
            )?
        }
        PaintSpec::Image { .. } => {
            sk::Shader::SolidColor(skia_color(Color::new(0.82, 0.82, 0.82, 1.0), opacity))
        }
    };
    paint.shader = shader;
    Some(paint)
}

fn skia_stops(stops: &[open_pencil_graph::GradientStop], opacity: f32) -> Vec<sk::GradientStop> {
    stops
        .iter()
        .map(|stop| sk::GradientStop::new(stop.position, skia_color(stop.color, opacity)))
        .collect()
}

fn to_skia(transform: Affine2D) -> sk::Transform {
    sk::Transform::from_row(
        transform.a,
        transform.b,
        transform.c,
        transform.d,
        transform.tx,
        transform.ty,
    )
}
