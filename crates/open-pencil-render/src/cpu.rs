//! Deterministic CPU rasterizer backed by `tiny-skia`.
//!
//! This backend is used for headless rendering, CI, golden tests, and export. It consumes the same
//! [`FrameScene`] display list as the GPU renderer.

use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::sync::Arc;

use open_pencil_graph::{
    BlendMode, BoxShadow, Color, CornerRadii, Document, Effect, GlassEffect, ImageAdjustments,
    ImageScaleMode, MaskType, NodeId, Point, ProgressiveBlur, Rect, StrokeCap, StrokeJoin,
};
use open_pencil_text::TextEngine;
use tiny_skia as sk;

use crate::builder::{SceneBuilder, sanitize_color};
use crate::custom_paint;
use crate::effects;
use crate::error::RenderError;
use crate::geometry::{Affine2D, DeviceClip, Viewport, transformed_bounds};
use crate::glyph::{GlyphPathCache, synthetic_bold_width};
use crate::image::RgbaImage;
use crate::scene::{
    ClipPolygon, DrawOp, FillRule, FrameScene, GroupDraw, IMAGE_PLACEHOLDER_COLOR, MaskDraw,
    PaintSpec, PathSegment, Shape, ShapeDraw, StrokeStyle, TextDraw, TextRun,
};

const CUBIC_KAPPA: f32 = 0.552_284_8;
const MAX_POLYGON_SIDES: u32 = 1024;
const MAX_STAR_POINTS: u32 = 256;
const MAX_TEXTURE_PIXELS: u64 = 16_777_216;
const MAX_CACHED_MASKS: usize = 64;

struct CachedImage {
    source: Arc<RgbaImage>,
    pixmap: sk::Pixmap,
}

#[derive(Default)]
struct CpuRenderCaches {
    glyphs: GlyphPathCache,
    images: ImageRenderCache,
    masks: HashMap<DeviceClip, sk::Mask>,
    mask_canvas: (u32, u32),
}

/// Reusable CPU renderer owning its text engine, scene builder, and frame caches.
pub struct CpuRenderer {
    text_engine: TextEngine,
    scene_builder: SceneBuilder,
    caches: CpuRenderCaches,
    pixmap: Option<sk::Pixmap>,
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
            caches: CpuRenderCaches::default(),
            pixmap: None,
        }
    }

    /// Creates a CPU renderer without system font discovery, for deterministic tests and bundled
    /// fonts registered explicitly.
    #[must_use]
    pub fn new_without_system_fonts() -> Self {
        Self {
            text_engine: TextEngine::new_without_system_fonts(),
            scene_builder: SceneBuilder::new(),
            caches: CpuRenderCaches::default(),
            pixmap: None,
        }
    }

    /// Creates a CPU renderer around a caller-owned text engine.
    #[must_use]
    pub fn with_text_engine(text_engine: TextEngine) -> Self {
        Self {
            text_engine,
            scene_builder: SceneBuilder::new(),
            caches: CpuRenderCaches::default(),
            pixmap: None,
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
        render_scene_with_caches(scene, &mut self.caches, &mut self.pixmap)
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

/// Renders one node and its subtree on the CPU at its absolute document position.
pub fn render_node_cpu(
    document: &Document,
    page: NodeId,
    node: NodeId,
    viewport: Viewport,
    background: Color,
) -> Result<RgbaImage, RenderError> {
    let mut builder = SceneBuilder::new();
    let mut text_engine = TextEngine::new();
    let scene = builder.build_node(document, page, node, viewport, background, &mut text_engine)?;
    render_scene_cpu(&scene)
}

/// Renders one node on the CPU using a caller-owned text engine.
pub fn render_node_cpu_with_engine(
    document: &Document,
    page: NodeId,
    node: NodeId,
    viewport: Viewport,
    background: Color,
    text_engine: &mut TextEngine,
) -> Result<RgbaImage, RenderError> {
    let mut builder = SceneBuilder::new();
    let scene = builder.build_node(document, page, node, viewport, background, text_engine)?;
    render_scene_cpu(&scene)
}

/// Renders a prepared scene on the CPU.
pub fn render_scene_cpu(scene: &FrameScene) -> Result<RgbaImage, RenderError> {
    render_scene_with_caches(scene, &mut CpuRenderCaches::default(), &mut None)
}

fn render_scene_with_caches(
    scene: &FrameScene,
    caches: &mut CpuRenderCaches,
    pixmap_slot: &mut Option<sk::Pixmap>,
) -> Result<RgbaImage, RenderError> {
    let (width, height) = scene.viewport.pixel_size()?;
    let mut pixmap = match pixmap_slot.take() {
        Some(pixmap) if pixmap.width() == width && pixmap.height() == height => pixmap,
        _ => sk::Pixmap::new(width, height).ok_or(RenderError::InvalidImage {
            width,
            height,
            reason: "could not allocate pixmap",
        })?,
    };
    pixmap.fill(skia_color(scene.background, 1.0));
    if caches.mask_canvas != (width, height) {
        caches.masks.clear();
        caches.mask_canvas = (width, height);
    }
    let CpuRenderCaches {
        glyphs,
        images,
        masks,
        ..
    } = caches;
    images.sync(&scene.images);
    render_ops(
        &mut pixmap,
        scene,
        &scene.ops,
        width,
        height,
        masks,
        glyphs,
        images,
    );
    let pixels = demultiply_pixmap(&pixmap);
    *pixmap_slot = Some(pixmap);
    RgbaImage::from_pixels(width, height, pixels)
}

fn demultiply_pixmap(pixmap: &sk::Pixmap) -> Vec<u8> {
    let mut pixels = vec![0_u8; pixmap.data().len()];
    for (target, pixel) in pixels
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(pixmap.pixels())
    {
        let color = pixel.demultiply();
        target[0] = color.red();
        target[1] = color.green();
        target[2] = color.blue();
        target[3] = color.alpha();
    }
    pixels
}

#[expect(
    clippy::too_many_arguments,
    reason = "render passes carry shared drawing caches alongside target state"
)]
fn render_ops(
    target: &mut sk::Pixmap,
    scene: &FrameScene,
    ops: &[DrawOp],
    width: u32,
    height: u32,
    masks: &mut HashMap<DeviceClip, sk::Mask>,
    glyphs: &mut GlyphPathCache,
    images: &mut ImageRenderCache,
) {
    for op in ops {
        match op {
            DrawOp::Shape(draw) => draw_shape(target, scene, draw, width, height, masks, images),
            DrawOp::Text(draw) => draw_text(target, scene, draw, width, height, masks, glyphs),
            DrawOp::Group(draw) => {
                draw_group(target, scene, draw, width, height, masks, glyphs, images);
            }
            DrawOp::Mask(draw) => {
                draw_mask(target, scene, draw, width, height, masks, glyphs, images);
            }
        }
    }
}

enum ResolvedClip<'a> {
    Full,
    Borrowed(&'a sk::Mask),
    Owned(sk::Mask),
}

impl ResolvedClip<'_> {
    fn mask(&self) -> Option<&sk::Mask> {
        match self {
            Self::Full => None,
            Self::Borrowed(mask) => Some(mask),
            Self::Owned(mask) => Some(mask),
        }
    }
}

fn resolve_clip<'a>(
    masks: &'a mut HashMap<DeviceClip, sk::Mask>,
    clip: Option<Rect>,
    polygons: &[ClipPolygon],
    viewport: Viewport,
    width: u32,
    height: u32,
) -> Option<ResolvedClip<'a>> {
    if polygons.is_empty() {
        return clip_mask(masks, clip, viewport, width, height).map(|mask| match mask {
            Some(mask) => ResolvedClip::Borrowed(mask),
            None => ResolvedClip::Full,
        });
    }
    build_polygon_clip_mask(clip, polygons, viewport, width, height).map(ResolvedClip::Owned)
}

fn build_polygon_clip_mask(
    clip: Option<Rect>,
    polygons: &[ClipPolygon],
    viewport: Viewport,
    width: u32,
    height: u32,
) -> Option<sk::Mask> {
    let device = to_skia(viewport.device_matrix());
    let mut combined: Option<Vec<u8>> = None;
    if let Some(rect) = clip {
        let path = sk::Rect::from_xywh(rect.x, rect.y, rect.width, rect.height)
            .map(sk::PathBuilder::from_rect)?;
        let mut mask = sk::Mask::new(width, height)?;
        mask.fill_path(&path, sk::FillRule::Winding, true, device);
        combined = Some(mask.data().to_vec());
    }
    for polygon in polygons {
        let path = clip_polygon_path(&polygon.points)?;
        let mut mask = sk::Mask::new(width, height)?;
        mask.fill_path(&path, sk::FillRule::Winding, true, device);
        match &mut combined {
            Some(data) => {
                for (value, &coverage) in data.iter_mut().zip(mask.data()) {
                    *value =
                        u8::try_from(u32::from(*value) * u32::from(coverage) / 255).unwrap_or(0);
                }
            }
            None => combined = Some(mask.data().to_vec()),
        }
    }
    let data = combined?;
    let size = sk::IntSize::from_wh(width, height)?;
    sk::Mask::from_vec(data, size)
}

fn clip_polygon_path(points: &[Point; 4]) -> Option<sk::Path> {
    if points.iter().any(|point| !point.is_finite()) {
        return None;
    }
    let mut builder = sk::PathBuilder::new();
    builder.move_to(points[0].x, points[0].y);
    for point in &points[1..] {
        builder.line_to(point.x, point.y);
    }
    builder.close();
    builder.finish()
}

#[expect(
    clippy::too_many_arguments,
    reason = "group rendering carries shared drawing caches alongside target state"
)]
fn draw_group(
    target: &mut sk::Pixmap,
    scene: &FrameScene,
    draw: &GroupDraw,
    width: u32,
    height: u32,
    masks: &mut HashMap<DeviceClip, sk::Mask>,
    glyphs: &mut GlyphPathCache,
    images: &mut ImageRenderCache,
) {
    if width == 0 || height == 0 || !draw.opacity.is_finite() || draw.opacity <= 0.0 {
        return;
    }
    let Some(mut layer) = sk::Pixmap::new(width, height) else {
        return;
    };
    render_ops(
        &mut layer,
        scene,
        &draw.children,
        width,
        height,
        masks,
        glyphs,
        images,
    );
    let Some(clip) = resolve_clip(
        masks,
        draw.clip,
        &draw.clip_polygons,
        scene.viewport,
        width,
        height,
    ) else {
        return;
    };
    let paint = sk::PixmapPaint {
        opacity: draw.opacity.clamp(0.0, 1.0),
        blend_mode: map_blend_mode(draw.blend_mode),
        ..sk::PixmapPaint::default()
    };
    target.draw_pixmap(
        0,
        0,
        layer.as_ref(),
        &paint,
        sk::Transform::identity(),
        clip.mask(),
    );
}

#[expect(
    clippy::too_many_arguments,
    reason = "mask rendering carries shared drawing caches alongside target state"
)]
fn draw_mask(
    target: &mut sk::Pixmap,
    scene: &FrameScene,
    draw: &MaskDraw,
    width: u32,
    height: u32,
    masks: &mut HashMap<DeviceClip, sk::Mask>,
    glyphs: &mut GlyphPathCache,
    images: &mut ImageRenderCache,
) {
    if width == 0 || height == 0 {
        return;
    }
    let Some(mut content) = sk::Pixmap::new(width, height) else {
        return;
    };
    render_ops(
        &mut content,
        scene,
        &draw.children,
        width,
        height,
        masks,
        glyphs,
        images,
    );
    let Some(mut mask_layer) = sk::Pixmap::new(width, height) else {
        return;
    };
    render_ops(
        &mut mask_layer,
        scene,
        &draw.masks,
        width,
        height,
        masks,
        glyphs,
        images,
    );
    let Some(mask) = mask_from_pixmap(&mask_layer, draw.mask_type) else {
        return;
    };
    content.apply_mask(&mask);
    let Some(clip) = resolve_clip(
        masks,
        draw.clip,
        &draw.clip_polygons,
        scene.viewport,
        width,
        height,
    ) else {
        return;
    };
    target.draw_pixmap(
        0,
        0,
        content.as_ref(),
        &sk::PixmapPaint::default(),
        sk::Transform::identity(),
        clip.mask(),
    );
}

fn mask_from_pixmap(pixmap: &sk::Pixmap, mask_type: MaskType) -> Option<sk::Mask> {
    let width = pixmap.width();
    let height = pixmap.height();
    let pixels = pixmap.data();
    let mut data = Vec::with_capacity(pixels.len() / 4);
    match mask_type {
        MaskType::Alpha | MaskType::Vector => {
            data.extend(pixels.as_chunks::<4>().0.iter().map(|pixel| pixel[3]));
        }
        MaskType::Luminance => {
            data.extend(pixels.as_chunks::<4>().0.iter().map(|pixel| {
                let luma = (u32::from(pixel[0]) * 2126
                    + u32::from(pixel[1]) * 7152
                    + u32::from(pixel[2]) * 722)
                    / 10_000;
                let alpha = u32::from(pixel[3]);
                u8::try_from(luma * alpha / 255).unwrap_or(255)
            }));
        }
    }
    sk::Mask::from_vec(data, sk::IntSize::from_wh(width, height)?)
}

fn map_blend_mode(mode: BlendMode) -> sk::BlendMode {
    match mode {
        BlendMode::Normal | BlendMode::PassThrough => sk::BlendMode::SourceOver,
        BlendMode::Multiply => sk::BlendMode::Multiply,
        BlendMode::Screen => sk::BlendMode::Screen,
        BlendMode::Overlay => sk::BlendMode::Overlay,
        BlendMode::Darken => sk::BlendMode::Darken,
        BlendMode::Lighten => sk::BlendMode::Lighten,
        BlendMode::ColorDodge => sk::BlendMode::ColorDodge,
        BlendMode::ColorBurn => sk::BlendMode::ColorBurn,
        BlendMode::HardLight => sk::BlendMode::HardLight,
        BlendMode::SoftLight => sk::BlendMode::SoftLight,
        BlendMode::Difference => sk::BlendMode::Difference,
        BlendMode::Exclusion => sk::BlendMode::Exclusion,
        BlendMode::Hue => sk::BlendMode::Hue,
        BlendMode::Saturation => sk::BlendMode::Saturation,
        BlendMode::Color => sk::BlendMode::Color,
        BlendMode::Luminosity => sk::BlendMode::Luminosity,
    }
}

fn draw_shape(
    pixmap: &mut sk::Pixmap,
    scene: &FrameScene,
    draw: &ShapeDraw,
    canvas_width: u32,
    canvas_height: u32,
    masks: &mut HashMap<DeviceClip, sk::Mask>,
    images: &mut ImageRenderCache,
) {
    if canvas_width == 0 || canvas_height == 0 {
        return;
    }
    if !shape_may_be_visible(draw, scene.viewport) {
        return;
    }
    if !draw.opacity.is_finite() || draw.opacity <= 0.0 {
        return;
    }
    let Some(clip) = resolve_clip(
        masks,
        draw.clip,
        &draw.clip_polygons,
        scene.viewport,
        canvas_width,
        canvas_height,
    ) else {
        return;
    };
    let mask = clip.mask();
    let Some(path) = build_shape_path(&draw.shape) else {
        return;
    };
    let device = scene.viewport.device_matrix().concat(draw.transform);
    if !device.is_finite() {
        return;
    }
    let transform = to_skia(device);
    let scale = device_scale(device);
    let layer_opacity = if draw.layer_opacity.is_finite() {
        draw.layer_opacity.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if draw.effects.is_empty() {
        draw_shape_content(
            pixmap,
            scene,
            draw,
            &path,
            transform,
            mask,
            draw.blend_mode,
            images,
        );
        return;
    }
    for effect in &draw.effects {
        match effect {
            Effect::BackgroundBlur(blur) if blur.visible && blur.is_valid() => {
                apply_background_blur(pixmap, draw, &path, transform, scale, blur.radius, mask);
            }
            Effect::ProgressiveBlur(blur) if blur.visible && blur.is_valid() => {
                apply_progressive_blur(pixmap, draw, &path, device, scale, *blur, mask);
            }
            Effect::Glass(glass) if glass.visible && glass.is_valid() => {
                apply_glass_backdrop(pixmap, draw, &path, device, *glass, layer_opacity, mask);
            }
            _ => {}
        }
    }
    for effect in &draw.effects {
        if let Effect::DropShadow(shadow) = effect
            && shadow.visible
            && shadow.is_valid()
        {
            draw_drop_shadow(
                pixmap,
                draw,
                &path,
                device,
                scale,
                *shadow,
                layer_opacity,
                draw.blend_mode,
                mask,
            );
        }
    }
    let has_inner_shadow = draw.effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::InnerShadow(shadow)
                if shadow.visible && shadow.is_valid() && shadow.color.a > 0.0
        )
    });
    let layer_blur = combined_layer_blur(&draw.effects);
    if has_inner_shadow || layer_blur > 0.0 {
        let Some(mut layer) = sk::Pixmap::new(canvas_width, canvas_height) else {
            return;
        };
        draw_shape_content(
            &mut layer,
            scene,
            draw,
            &path,
            transform,
            None,
            BlendMode::Normal,
            images,
        );
        for effect in &draw.effects {
            if let Effect::InnerShadow(shadow) = effect
                && shadow.visible
                && shadow.is_valid()
            {
                apply_inner_shadow(
                    &mut layer,
                    draw,
                    &path,
                    transform,
                    device,
                    scale,
                    *shadow,
                    layer_opacity,
                );
            }
        }
        if layer_blur > 0.0 {
            effects::blur_pixmap(
                &mut layer,
                effects::sigma_from_radius(layer_blur) * scale,
                false,
            );
        }
        let paint = sk::PixmapPaint {
            blend_mode: map_blend_mode(draw.blend_mode),
            ..sk::PixmapPaint::default()
        };
        pixmap.draw_pixmap(
            0,
            0,
            layer.as_ref(),
            &paint,
            sk::Transform::identity(),
            mask,
        );
    } else {
        draw_shape_content(
            pixmap,
            scene,
            draw,
            &path,
            transform,
            mask,
            draw.blend_mode,
            images,
        );
    }
    for effect in &draw.effects {
        if let Effect::Glass(glass) = effect
            && glass.visible
            && glass.is_valid()
        {
            apply_glass_overlay(pixmap, draw, &path, device, *glass, layer_opacity, mask);
        }
    }
    apply_texture_effects(pixmap, draw, &path, device, layer_opacity, mask);
}

#[expect(
    clippy::too_many_arguments,
    reason = "shape content painting takes the resolved shape and painter state"
)]
fn draw_shape_content(
    target: &mut sk::Pixmap,
    scene: &FrameScene,
    draw: &ShapeDraw,
    path: &sk::Path,
    transform: sk::Transform,
    mask: Option<&sk::Mask>,
    blend_mode: BlendMode,
    images: &mut ImageRenderCache,
) {
    if draw_shape_image(target, draw, path, transform, mask, blend_mode, images) {
        return;
    }
    let sk_stroke = match &draw.stroke {
        Some(stroke) => match skia_stroke(stroke) {
            Some(sk_stroke) => Some(sk_stroke),
            None => return,
        },
        None => None,
    };
    let fill_rule = shape_fill_rule(draw);
    let device = scene.viewport.device_matrix().concat(draw.transform);
    if custom_paint::draw_custom_paint(
        target,
        &draw.paint,
        path,
        device,
        sk_stroke.as_ref(),
        fill_rule,
        draw.opacity,
        map_blend_mode(blend_mode),
        mask,
    ) {
        return;
    }
    let Some(paint) = skia_paint(&draw.paint, draw.opacity, Point::ZERO, blend_mode) else {
        return;
    };
    if let Some(sk_stroke) = sk_stroke.as_ref() {
        target.stroke_path(path, &paint, sk_stroke, transform, mask);
    } else {
        target.fill_path(path, &paint, fill_rule, transform, mask);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct AdjustedImageKey {
    reference: String,
    adjustments: [u32; 4],
}

#[derive(Default)]
struct ImageRenderCache {
    base: HashMap<String, CachedImage>,
    adjusted: HashMap<AdjustedImageKey, sk::Pixmap>,
}

impl ImageRenderCache {
    fn sync(&mut self, scene_images: &HashMap<String, Arc<RgbaImage>>) {
        let before = self.base.len();
        self.base.retain(|key, _| scene_images.contains_key(key));
        let mut changed = self.base.len() != before;
        for (key, image) in scene_images {
            if self
                .base
                .get(key)
                .is_some_and(|cached| Arc::ptr_eq(&cached.source, image))
            {
                continue;
            }
            changed = true;
            if let Some(pixmap) = premultiply_image(image) {
                self.base.insert(
                    key.clone(),
                    CachedImage {
                        source: Arc::clone(image),
                        pixmap,
                    },
                );
            } else {
                self.base.remove(key);
            }
        }
        if changed {
            self.adjusted.clear();
        }
    }

    fn base_pixmap(&self, reference: &str) -> Option<&sk::Pixmap> {
        self.base.get(reference).map(|cached| &cached.pixmap)
    }

    fn adjusted_pixmap(
        &mut self,
        reference: &str,
        adjustments: ImageAdjustments,
    ) -> Option<&sk::Pixmap> {
        let key = AdjustedImageKey {
            reference: reference.to_owned(),
            adjustments: [
                adjustments.brightness.to_bits(),
                adjustments.contrast.to_bits(),
                adjustments.saturation.to_bits(),
                adjustments.hue.to_bits(),
            ],
        };
        if !self.adjusted.contains_key(&key) {
            let pixmap = {
                let base = self.base_pixmap(reference)?;
                apply_image_adjustments(base, adjustments)?
            };
            self.adjusted.insert(key.clone(), pixmap);
        }
        self.adjusted.get(&key)
    }
}

struct ImagePlacement {
    transform: sk::Transform,
    spread: sk::SpreadMode,
    quality: sk::FilterQuality,
    clip: Option<sk::Rect>,
}

fn image_placement(
    mode: ImageScaleMode,
    bounds: sk::Rect,
    image_width: f32,
    image_height: f32,
) -> Option<ImagePlacement> {
    if !image_width.is_finite()
        || !image_height.is_finite()
        || image_width <= 0.0
        || image_height <= 0.0
    {
        return None;
    }
    let width = bounds.width();
    let height = bounds.height();
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let (transform, spread, clip) = match mode {
        ImageScaleMode::Fill => {
            let scale = (width / image_width).max(height / image_height);
            if !scale.is_finite() || scale <= 0.0 {
                return None;
            }
            let placed_width = image_width * scale;
            let placed_height = image_height * scale;
            let offset_x = bounds.x() + (width - placed_width) * 0.5;
            let offset_y = bounds.y() + (height - placed_height) * 0.5;
            if !offset_x.is_finite() || !offset_y.is_finite() {
                return None;
            }
            (
                sk::Transform::from_row(scale, 0.0, 0.0, scale, offset_x, offset_y),
                sk::SpreadMode::Pad,
                None,
            )
        }
        ImageScaleMode::Fit => {
            let scale = (width / image_width).min(height / image_height);
            if !scale.is_finite() || scale <= 0.0 {
                return None;
            }
            let placed_width = image_width * scale;
            let placed_height = image_height * scale;
            let offset_x = bounds.x() + (width - placed_width) * 0.5;
            let offset_y = bounds.y() + (height - placed_height) * 0.5;
            if !placed_width.is_finite()
                || !placed_height.is_finite()
                || !offset_x.is_finite()
                || !offset_y.is_finite()
                || placed_width <= 0.0
                || placed_height <= 0.0
            {
                return None;
            }
            let clip = sk::Rect::from_xywh(offset_x, offset_y, placed_width, placed_height)?;
            (
                sk::Transform::from_row(scale, 0.0, 0.0, scale, offset_x, offset_y),
                sk::SpreadMode::Pad,
                Some(clip),
            )
        }
        ImageScaleMode::Crop => {
            let scale_x = width / image_width;
            let scale_y = height / image_height;
            if !scale_x.is_finite() || !scale_y.is_finite() || scale_x <= 0.0 || scale_y <= 0.0 {
                return None;
            }
            (
                sk::Transform::from_row(scale_x, 0.0, 0.0, scale_y, bounds.x(), bounds.y()),
                sk::SpreadMode::Pad,
                None,
            )
        }
        ImageScaleMode::Tile => (
            sk::Transform::from_translate(bounds.x(), bounds.y()),
            sk::SpreadMode::Repeat,
            None,
        ),
    };
    Some(ImagePlacement {
        transform,
        spread,
        quality: sk::FilterQuality::Bilinear,
        clip,
    })
}

fn draw_shape_image(
    target: &mut sk::Pixmap,
    draw: &ShapeDraw,
    path: &sk::Path,
    transform: sk::Transform,
    mask: Option<&sk::Mask>,
    blend_mode: BlendMode,
    images: &mut ImageRenderCache,
) -> bool {
    let PaintSpec::Image {
        reference,
        scale_mode,
        adjustments,
    } = &draw.paint
    else {
        return false;
    };
    let Some((image_width, image_height)) = images
        .base_pixmap(reference)
        .map(|pixmap| (pixmap.width() as f32, pixmap.height() as f32))
    else {
        return false;
    };
    let bounds = path.bounds();
    let Some(placement) = image_placement(*scale_mode, bounds, image_width, image_height) else {
        return false;
    };
    let opacity = if draw.opacity.is_finite() {
        draw.opacity.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if opacity <= 0.0 {
        return true;
    }
    let pixmap = if adjustments.is_identity() {
        let Some(pixmap) = images.base_pixmap(reference) else {
            return false;
        };
        pixmap
    } else {
        let Some(pixmap) = images.adjusted_pixmap(reference, *adjustments) else {
            return false;
        };
        pixmap
    };
    let mut rect_mask = placement.clip.and_then(|rect| {
        let clip_path = sk::PathBuilder::from_rect(rect);
        let mut rect_mask = sk::Mask::new(target.width(), target.height())?;
        rect_mask.fill_path(&clip_path, sk::FillRule::Winding, true, transform);
        Some(rect_mask)
    });
    if let (Some(rect_mask), Some(clip_mask)) = (rect_mask.as_mut(), mask) {
        for (value, &clip) in rect_mask.data_mut().iter_mut().zip(clip_mask.data()) {
            *value = u8::try_from(u32::from(*value) * u32::from(clip) / 255).unwrap_or(0);
        }
    }
    let effective_mask = if rect_mask.is_some() {
        rect_mask.as_ref()
    } else {
        mask
    };
    let mut paint = sk::Paint {
        anti_alias: true,
        blend_mode: map_blend_mode(blend_mode),
        force_hq_pipeline: !matches!(blend_mode, BlendMode::Normal | BlendMode::PassThrough),
        ..sk::Paint::default()
    };
    paint.shader = sk::Pattern::new(
        pixmap.as_ref(),
        placement.spread,
        placement.quality,
        opacity,
        placement.transform,
    );
    if let Some(stroke) = &draw.stroke {
        let Some(sk_stroke) = skia_stroke(stroke) else {
            return true;
        };
        target.stroke_path(path, &paint, &sk_stroke, transform, effective_mask);
    } else {
        target.fill_path(
            path,
            &paint,
            shape_fill_rule(draw),
            transform,
            effective_mask,
        );
    }
    true
}

fn apply_image_adjustments(base: &sk::Pixmap, adjustments: ImageAdjustments) -> Option<sk::Pixmap> {
    let finite = |value: f32, limit: f32| {
        if value.is_finite() {
            value.clamp(-limit, limit)
        } else {
            0.0
        }
    };
    let brightness = finite(adjustments.brightness, 1.0);
    let contrast = finite(adjustments.contrast, 1.0);
    let saturation = finite(adjustments.saturation, 1.0);
    let hue = finite(adjustments.hue, 180.0);
    let angle = hue.to_radians();
    let (sin, cos) = angle.sin_cos();
    let m00 = 0.213 + 0.787 * cos - 0.213 * sin;
    let m01 = 0.715 - 0.715 * cos - 0.715 * sin;
    let m02 = 0.072 - 0.072 * cos + 0.928 * sin;
    let m10 = 0.213 - 0.213 * cos + 0.143 * sin;
    let m11 = 0.715 + 0.285 * cos + 0.140 * sin;
    let m12 = 0.072 - 0.072 * cos - 0.283 * sin;
    let m20 = 0.213 - 0.213 * cos - 0.787 * sin;
    let m21 = 0.715 - 0.715 * cos + 0.715 * sin;
    let m22 = 0.072 + 0.928 * cos + 0.072 * sin;
    let mut output = sk::Pixmap::new(base.width(), base.height())?;
    for (target, source) in output.pixels_mut().iter_mut().zip(base.pixels().iter()) {
        let straight = source.demultiply();
        let alpha = straight.alpha();
        let mut red = f32::from(straight.red()) / 255.0 + brightness;
        let mut green = f32::from(straight.green()) / 255.0 + brightness;
        let mut blue = f32::from(straight.blue()) / 255.0 + brightness;
        let contrast_factor = 1.0 + contrast;
        red = (red - 0.5) * contrast_factor + 0.5;
        green = (green - 0.5) * contrast_factor + 0.5;
        blue = (blue - 0.5) * contrast_factor + 0.5;
        let luma = 0.2126 * red + 0.7152 * green + 0.0722 * blue;
        let saturation_factor = 1.0 + saturation;
        red = luma + (red - luma) * saturation_factor;
        green = luma + (green - luma) * saturation_factor;
        blue = luma + (blue - luma) * saturation_factor;
        let rotated_red = red * m00 + green * m01 + blue * m02;
        let rotated_green = red * m10 + green * m11 + blue * m12;
        let rotated_blue = red * m20 + green * m21 + blue * m22;
        *target = sk::ColorU8::from_rgba(
            unit_channel(rotated_red),
            unit_channel(rotated_green),
            unit_channel(rotated_blue),
            alpha,
        )
        .premultiply();
    }
    Some(output)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the channel is clamped to 0..=1 and scaled to 255 before the cast"
)]
fn unit_channel(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn shape_fill_rule(draw: &ShapeDraw) -> sk::FillRule {
    match &draw.shape {
        Shape::Path { fill_rule, .. } => skia_fill_rule(*fill_rule),
        _ => sk::FillRule::Winding,
    }
}

fn device_scale(device: Affine2D) -> f32 {
    let scale = (device.a.hypot(device.b) + device.c.hypot(device.d)) * 0.5;
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

fn combined_layer_blur(effects: &[Effect]) -> f32 {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::LayerBlur(blur) if blur.visible && blur.is_valid() => {
                Some(blur.radius.max(0.0))
            }
            _ => None,
        })
        .fold(0.0, |acc, radius| (acc * acc + radius * radius).sqrt())
}

fn solid_paint(color: Color, opacity: f32) -> sk::Paint<'static> {
    let mut paint = sk::Paint {
        anti_alias: true,
        ..sk::Paint::default()
    };
    paint.shader = sk::Shader::SolidColor(skia_color(color, opacity));
    paint
}

fn shape_mask(
    draw: &ShapeDraw,
    path: &sk::Path,
    transform: sk::Transform,
    width: u32,
    height: u32,
) -> Option<sk::Mask> {
    let mut mask = sk::Mask::new(width, height)?;
    mask.fill_path(path, shape_fill_rule(draw), true, transform);
    Some(mask)
}

fn apply_background_blur(
    pixmap: &mut sk::Pixmap,
    draw: &ShapeDraw,
    path: &sk::Path,
    transform: sk::Transform,
    scale: f32,
    radius: f32,
    clip: Option<&sk::Mask>,
) {
    let sigma = effects::sigma_from_radius(radius) * scale;
    if !sigma.is_finite() || sigma <= 0.0 {
        return;
    }
    let (width, height) = (pixmap.width(), pixmap.height());
    let Some(shape_mask) = shape_mask(draw, path, transform, width, height) else {
        return;
    };
    let mut blurred = pixmap.clone();
    effects::blur_pixmap(&mut blurred, sigma, true);
    blurred.apply_mask(&shape_mask);
    let paint = sk::PixmapPaint {
        blend_mode: map_blend_mode(draw.blend_mode),
        ..sk::PixmapPaint::default()
    };
    pixmap.draw_pixmap(
        0,
        0,
        blurred.as_ref(),
        &paint,
        sk::Transform::identity(),
        clip,
    );
}

#[expect(
    clippy::too_many_arguments,
    reason = "drop shadow rendering takes the resolved shape and painter state"
)]
fn draw_drop_shadow(
    pixmap: &mut sk::Pixmap,
    draw: &ShapeDraw,
    path: &sk::Path,
    device: Affine2D,
    scale: f32,
    shadow: BoxShadow,
    layer_opacity: f32,
    blend_mode: BlendMode,
    clip: Option<&sk::Mask>,
) {
    let alpha = shadow.color.a * layer_opacity;
    if !alpha.is_finite() || alpha <= 0.0 {
        return;
    }
    let (width, height) = (pixmap.width(), pixmap.height());
    let Some(mut shadow_pixmap) = sk::Pixmap::new(width, height) else {
        return;
    };
    let Some(shadow_path) = build_shadow_path(draw, path, shadow.spread) else {
        return;
    };
    let shifted = device.concat(Affine2D::translate(shadow.offset.x, shadow.offset.y));
    let paint = solid_paint(shadow.color, layer_opacity);
    shadow_pixmap.fill_path(
        &shadow_path,
        &paint,
        shape_fill_rule(draw),
        to_skia(shifted),
        None,
    );
    let sigma = effects::sigma_from_radius(shadow.blur) * scale;
    if sigma > 0.0 {
        effects::blur_pixmap(&mut shadow_pixmap, sigma, false);
    }
    let paint = sk::PixmapPaint {
        blend_mode: map_blend_mode(blend_mode),
        ..sk::PixmapPaint::default()
    };
    pixmap.draw_pixmap(
        0,
        0,
        shadow_pixmap.as_ref(),
        &paint,
        sk::Transform::identity(),
        clip,
    );
}

#[expect(
    clippy::too_many_arguments,
    reason = "inner shadow application takes the resolved shape and painter state"
)]
fn apply_inner_shadow(
    layer: &mut sk::Pixmap,
    draw: &ShapeDraw,
    path: &sk::Path,
    transform: sk::Transform,
    device: Affine2D,
    scale: f32,
    shadow: BoxShadow,
    layer_opacity: f32,
) {
    let alpha = shadow.color.a * layer_opacity;
    if !alpha.is_finite() || alpha <= 0.0 {
        return;
    }
    let (width, height) = (layer.width(), layer.height());
    let Some(original_mask) = shape_mask(draw, path, transform, width, height) else {
        return;
    };
    let Some(hole_path) = build_shadow_path(draw, path, -shadow.spread) else {
        return;
    };
    let Some(mut hole_mask) = sk::Mask::new(width, height) else {
        return;
    };
    let shifted = device.concat(Affine2D::translate(shadow.offset.x, shadow.offset.y));
    hole_mask.fill_path(&hole_path, shape_fill_rule(draw), true, to_skia(shifted));
    let mut inner_data = Vec::with_capacity(original_mask.data().len());
    for (&original, &hole) in original_mask.data().iter().zip(hole_mask.data()) {
        let value = u32::from(original) * (255 - u32::from(hole)) / 255;
        inner_data.push(u8::try_from(value).unwrap_or(255));
    }
    let Some(size) = sk::IntSize::from_wh(width, height) else {
        return;
    };
    let Some(inner_mask) = sk::Mask::from_vec(inner_data, size) else {
        return;
    };
    let Some(mut shadow_pixmap) = sk::Pixmap::new(width, height) else {
        return;
    };
    shadow_pixmap.fill(skia_color(shadow.color, layer_opacity));
    shadow_pixmap.apply_mask(&inner_mask);
    let sigma = effects::sigma_from_radius(shadow.blur) * scale;
    if sigma > 0.0 {
        effects::blur_pixmap(&mut shadow_pixmap, sigma, false);
    }
    shadow_pixmap.apply_mask(&original_mask);
    layer.draw_pixmap(
        0,
        0,
        shadow_pixmap.as_ref(),
        &sk::PixmapPaint::default(),
        sk::Transform::identity(),
        None,
    );
}

fn apply_progressive_blur(
    target: &mut sk::Pixmap,
    draw: &ShapeDraw,
    path: &sk::Path,
    device: Affine2D,
    scale: f32,
    effect: ProgressiveBlur,
    clip: Option<&sk::Mask>,
) {
    let max_sigma = effects::sigma_from_radius(effect.radius) * scale;
    if !max_sigma.is_finite() || max_sigma <= 0.0 {
        return;
    }
    let (width, height) = (target.width(), target.height());
    if width == 0 || height == 0 {
        return;
    }
    let bounds = path.bounds();
    if !bounds.left().is_finite()
        || !bounds.top().is_finite()
        || !bounds.width().is_finite()
        || !bounds.height().is_finite()
        || bounds.width() <= 0.0
        || bounds.height() <= 0.0
    {
        return;
    }
    let Some(inverse) = device.invert() else {
        return;
    };
    let transform = to_skia(device);
    let Some(shape_mask) = shape_mask(draw, path, transform, width, height) else {
        return;
    };
    let Some((x0, y0, x1, y1)) = custom_paint::shape_pixel_bounds(path, device, width, height)
    else {
        return;
    };
    let sharp = target.clone();
    let mut half = target.clone();
    effects::blur_pixmap(&mut half, max_sigma * 0.5, true);
    let mut full = target.clone();
    effects::blur_pixmap(&mut full, max_sigma, true);
    let Some(mut result) = sk::Pixmap::new(width, height) else {
        return;
    };
    let angle = effect.angle.to_radians();
    let (sin, cos) = angle.sin_cos();
    let width_usize = usize::try_from(width).unwrap_or(0);
    let mask_data = shape_mask.data();
    let sharp_data = sharp.data();
    let half_data = half.data();
    let full_data = full.data();
    let result_data = result.data_mut();
    for y in y0..y1 {
        for x in x0..x1 {
            let Some(mask_index) = pixel_mask_index(x, y, width_usize) else {
                continue;
            };
            let Some(&coverage) = mask_data.get(mask_index) else {
                continue;
            };
            if coverage == 0 {
                continue;
            }
            let Some(offset) = pixel_offset(x, y, width_usize) else {
                continue;
            };
            let local = inverse.transform_point(Point::new(x as f32 + 0.5, y as f32 + 0.5));
            let u = (local.x - bounds.left()) / bounds.width();
            let v = (local.y - bounds.top()) / bounds.height();
            let weight = effects::ramp_weight(u * cos + v * sin, effect.start, effect.end);
            let coverage_scale = f32::from(coverage) / 255.0;
            for channel in 0..4 {
                let Some(&sharp) = sharp_data.get(offset + channel) else {
                    continue;
                };
                let Some(&half) = half_data.get(offset + channel) else {
                    continue;
                };
                let Some(&full) = full_data.get(offset + channel) else {
                    continue;
                };
                let (sharp, half, full) = (f32::from(sharp), f32::from(half), f32::from(full));
                let mixed = if weight <= 0.5 {
                    sharp + (half - sharp) * (weight * 2.0)
                } else {
                    half + (full - half) * ((weight - 0.5) * 2.0)
                };
                if let Some(slot) = result_data.get_mut(offset + channel) {
                    *slot = unit_channel(mixed / 255.0 * coverage_scale);
                }
            }
        }
    }
    let paint = sk::PixmapPaint {
        blend_mode: map_blend_mode(draw.blend_mode),
        ..sk::PixmapPaint::default()
    };
    target.draw_pixmap(
        0,
        0,
        result.as_ref(),
        &paint,
        sk::Transform::identity(),
        clip,
    );
}

fn apply_glass_backdrop(
    target: &mut sk::Pixmap,
    draw: &ShapeDraw,
    path: &sk::Path,
    device: Affine2D,
    glass: GlassEffect,
    layer_opacity: f32,
    clip: Option<&sk::Mask>,
) {
    let (width, height) = (target.width(), target.height());
    if width == 0 || height == 0 {
        return;
    }
    let transform = to_skia(device);
    let scale = device_scale(device);
    let Some(shape_mask) = shape_mask(draw, path, transform, width, height) else {
        return;
    };
    let sigma = effects::sigma_from_radius(glass.blur) * scale;
    let blend_mode = map_blend_mode(draw.blend_mode);
    if sigma.is_finite() && sigma > 0.0 {
        let mut blurred = target.clone();
        effects::blur_pixmap(&mut blurred, sigma, true);
        blurred.apply_mask(&shape_mask);
        let paint = sk::PixmapPaint {
            blend_mode,
            ..sk::PixmapPaint::default()
        };
        target.draw_pixmap(
            0,
            0,
            blurred.as_ref(),
            &paint,
            sk::Transform::identity(),
            clip,
        );
    }
    if glass.tint.is_finite()
        && glass.tint.a > 0.0
        && layer_opacity.is_finite()
        && layer_opacity > 0.0
    {
        let Some(mut overlay) = sk::Pixmap::new(width, height) else {
            return;
        };
        overlay.fill(skia_color(glass.tint, layer_opacity));
        overlay.apply_mask(&shape_mask);
        let paint = sk::PixmapPaint {
            blend_mode,
            ..sk::PixmapPaint::default()
        };
        target.draw_pixmap(
            0,
            0,
            overlay.as_ref(),
            &paint,
            sk::Transform::identity(),
            clip,
        );
    }
}

fn apply_glass_overlay(
    target: &mut sk::Pixmap,
    draw: &ShapeDraw,
    path: &sk::Path,
    device: Affine2D,
    glass: GlassEffect,
    layer_opacity: f32,
    clip: Option<&sk::Mask>,
) {
    if !layer_opacity.is_finite() || layer_opacity <= 0.0 {
        return;
    }
    let (width, height) = (target.width(), target.height());
    if width == 0 || height == 0 {
        return;
    }
    let transform = to_skia(device);
    let scale = device_scale(device);
    if glass.border_width > 0.0 {
        if glass.border.is_finite() && glass.border.a > 0.0 {
            let mut paint = sk::Paint {
                anti_alias: true,
                blend_mode: map_blend_mode(draw.blend_mode),
                ..sk::Paint::default()
            };
            paint.shader = sk::Shader::SolidColor(skia_color(glass.border, layer_opacity));
            let stroke = sk::Stroke {
                width: glass.border_width,
                line_cap: sk::LineCap::Round,
                line_join: sk::LineJoin::Round,
                ..sk::Stroke::default()
            };
            target.stroke_path(path, &paint, &stroke, transform, clip);
        }
        if glass.highlight > 0.0 {
            let highlight = Color::new(1.0, 1.0, 1.0, glass.highlight * 0.6);
            let mut paint = sk::Paint {
                anti_alias: true,
                ..sk::Paint::default()
            };
            paint.shader = sk::Shader::SolidColor(skia_color(highlight, layer_opacity));
            let stroke = sk::Stroke {
                width: (glass.border_width * 0.5).max(0.5),
                line_cap: sk::LineCap::Round,
                line_join: sk::LineJoin::Round,
                ..sk::Stroke::default()
            };
            target.stroke_path(path, &paint, &stroke, transform, clip);
        }
    }
    if glass.noise > 0.0 && glass.noise.is_finite() {
        let Some(shape_mask) = shape_mask(draw, path, transform, width, height) else {
            return;
        };
        let Some((x0, y0, x1, y1)) = custom_paint::shape_pixel_bounds(path, device, width, height)
        else {
            return;
        };
        if u64::from(x1 - x0) * u64::from(y1 - y0) > MAX_TEXTURE_PIXELS {
            return;
        }
        let width_usize = usize::try_from(width).unwrap_or(0);
        let mask_data = shape_mask.data();
        let clip_data = clip.map(sk::Mask::data);
        let cell_size = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let data = target.data_mut();
        for y in y0..y1 {
            for x in x0..x1 {
                let Some(mask_index) = pixel_mask_index(x, y, width_usize) else {
                    continue;
                };
                let Some(&coverage) = mask_data.get(mask_index) else {
                    continue;
                };
                if coverage == 0 {
                    continue;
                }
                let clip_coverage = clip_data
                    .and_then(|mask| mask.get(mask_index).copied())
                    .unwrap_or(255);
                if clip_coverage == 0 {
                    continue;
                }
                let Some(offset) = pixel_offset(x, y, width_usize) else {
                    continue;
                };
                let cell_x = effects::cell_index(x, cell_size);
                let cell_y = effects::cell_index(y, cell_size);
                let white =
                    effects::hash_unit(cell_x, cell_y, glass.seed.wrapping_add(0x9e37_79b9)) >= 0.5;
                let color = if white { Color::WHITE } else { Color::BLACK };
                let alpha =
                    glass.noise * layer_opacity * f32::from(coverage) * f32::from(clip_coverage)
                        / (255.0 * 255.0);
                blend_effect_pixel(data, offset, color, alpha);
            }
        }
    }
}

fn apply_texture_effects(
    target: &mut sk::Pixmap,
    draw: &ShapeDraw,
    path: &sk::Path,
    device: Affine2D,
    layer_opacity: f32,
    clip: Option<&sk::Mask>,
) {
    let has_texture = draw.effects.iter().any(|effect| match effect {
        Effect::Noise(noise) => {
            noise.visible && noise.is_valid() && noise.opacity > 0.0 && noise.density > 0.0
        }
        Effect::Dither(dither) => {
            dither.visible && dither.is_valid() && dither.opacity > 0.0 && dither.density > 0.0
        }
        _ => false,
    });
    if !has_texture || !layer_opacity.is_finite() || layer_opacity <= 0.0 {
        return;
    }
    let (width, height) = (target.width(), target.height());
    if width == 0 || height == 0 {
        return;
    }
    let transform = to_skia(device);
    let scale = device_scale(device);
    let Some(shape_mask) = shape_mask(draw, path, transform, width, height) else {
        return;
    };
    let Some((x0, y0, x1, y1)) = custom_paint::shape_pixel_bounds(path, device, width, height)
    else {
        return;
    };
    if u64::from(x1 - x0) * u64::from(y1 - y0) > MAX_TEXTURE_PIXELS {
        return;
    }
    let width_usize = usize::try_from(width).unwrap_or(0);
    let mask_data = shape_mask.data();
    let clip_data = clip.map(sk::Mask::data);
    let data = target.data_mut();
    for effect in &draw.effects {
        match effect {
            Effect::Noise(noise) if noise.visible && noise.is_valid() => {
                let cell_size = noise.scale * scale;
                for y in y0..y1 {
                    for x in x0..x1 {
                        let Some(mask_index) = pixel_mask_index(x, y, width_usize) else {
                            continue;
                        };
                        let Some(&coverage) = mask_data.get(mask_index) else {
                            continue;
                        };
                        if coverage == 0 {
                            continue;
                        }
                        let clip_coverage = clip_data
                            .and_then(|mask| mask.get(mask_index).copied())
                            .unwrap_or(255);
                        if clip_coverage == 0 {
                            continue;
                        }
                        let cell_x = effects::cell_index(x, cell_size);
                        let cell_y = effects::cell_index(y, cell_size);
                        if effects::hash_unit(cell_x, cell_y, noise.seed) >= noise.density {
                            continue;
                        }
                        let Some(offset) = pixel_offset(x, y, width_usize) else {
                            continue;
                        };
                        let white = effects::hash_unit(
                            cell_x,
                            cell_y,
                            noise.seed.wrapping_add(0x9e37_79b9),
                        ) >= 0.5;
                        let color = if white { Color::WHITE } else { Color::BLACK };
                        let alpha = noise.opacity
                            * layer_opacity
                            * f32::from(coverage)
                            * f32::from(clip_coverage)
                            / (255.0 * 255.0);
                        blend_effect_pixel(data, offset, color, alpha);
                    }
                }
            }
            Effect::Dither(dither) if dither.visible && dither.is_valid() => {
                let cell_size = dither.scale * scale;
                for y in y0..y1 {
                    for x in x0..x1 {
                        let Some(mask_index) = pixel_mask_index(x, y, width_usize) else {
                            continue;
                        };
                        let Some(&coverage) = mask_data.get(mask_index) else {
                            continue;
                        };
                        if coverage == 0 {
                            continue;
                        }
                        let clip_coverage = clip_data
                            .and_then(|mask| mask.get(mask_index).copied())
                            .unwrap_or(255);
                        if clip_coverage == 0 {
                            continue;
                        }
                        let cell_x = effects::cell_index(x, cell_size);
                        let cell_y = effects::cell_index(y, cell_size);
                        let threshold =
                            effects::dither_threshold(dither.pattern, cell_x, cell_y, dither.seed);
                        if threshold >= dither.density {
                            continue;
                        }
                        let Some(offset) = pixel_offset(x, y, width_usize) else {
                            continue;
                        };
                        let alpha = dither.opacity
                            * layer_opacity
                            * f32::from(coverage)
                            * f32::from(clip_coverage)
                            / (255.0 * 255.0);
                        blend_effect_pixel(data, offset, Color::BLACK, alpha);
                    }
                }
            }
            _ => {}
        }
    }
}

fn pixel_mask_index(x: u32, y: u32, width: usize) -> Option<usize> {
    let x = usize::try_from(x).ok()?;
    let y = usize::try_from(y).ok()?;
    y.checked_mul(width)?.checked_add(x)
}

fn pixel_offset(x: u32, y: u32, width: usize) -> Option<usize> {
    pixel_mask_index(x, y, width)?.checked_mul(4)
}

fn blend_effect_pixel(data: &mut [u8], offset: usize, color: Color, alpha: f32) {
    if !alpha.is_finite() || alpha <= 0.0 {
        return;
    }
    let Some(pixel) = data.get_mut(offset..offset + 4) else {
        return;
    };
    let dst = [pixel[0], pixel[1], pixel[2], pixel[3]];
    let alpha = alpha.clamp(0.0, 1.0);
    let inverse = 1.0 - alpha;
    let channel = |value: f32| {
        if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    pixel[0] = unit_channel(channel(color.r) * alpha + f32::from(dst[0]) / 255.0 * inverse);
    pixel[1] = unit_channel(channel(color.g) * alpha + f32::from(dst[1]) / 255.0 * inverse);
    pixel[2] = unit_channel(channel(color.b) * alpha + f32::from(dst[2]) / 255.0 * inverse);
    pixel[3] = unit_channel(alpha + f32::from(dst[3]) / 255.0 * inverse);
}

fn build_shadow_path(draw: &ShapeDraw, base_path: &sk::Path, spread: f32) -> Option<sk::Path> {
    if !spread.is_finite() || spread == 0.0 {
        return Some(base_path.clone());
    }
    match &draw.shape {
        Shape::RoundedRect {
            width,
            height,
            radii,
        } => {
            let new_width = *width + spread * 2.0;
            let new_height = *height + spread * 2.0;
            if !new_width.is_finite()
                || !new_height.is_finite()
                || new_width <= 0.0
                || new_height <= 0.0
            {
                return None;
            }
            let adjust = |radius: f32| (radius + spread).max(0.0);
            let adjusted = CornerRadii {
                top_left: adjust(radii.top_left),
                top_right: adjust(radii.top_right),
                bottom_right: adjust(radii.bottom_right),
                bottom_left: adjust(radii.bottom_left),
            };
            let path = rounded_rect_path(new_width, new_height, adjusted)?;
            path.transform(sk::Transform::from_translate(-spread, -spread))
        }
        Shape::Ellipse { width, height } => {
            let new_width = *width + spread * 2.0;
            let new_height = *height + spread * 2.0;
            if !new_width.is_finite()
                || !new_height.is_finite()
                || new_width <= 0.0
                || new_height <= 0.0
            {
                return None;
            }
            let rect = sk::Rect::from_xywh(0.0, 0.0, new_width, new_height)?;
            let path = sk::PathBuilder::from_oval(rect)?;
            path.transform(sk::Transform::from_translate(-spread, -spread))
        }
        _ => {
            if spread > 0.0 {
                let stroke = sk::Stroke {
                    width: spread * 2.0,
                    line_cap: sk::LineCap::Round,
                    line_join: sk::LineJoin::Round,
                    ..sk::Stroke::default()
                };
                if let Some(outline) = sk::PathStroker::new().stroke(base_path, &stroke, 1.0) {
                    let mut builder = sk::PathBuilder::new();
                    builder.push_path(base_path);
                    builder.push_path(&outline);
                    if let Some(path) = builder.finish() {
                        return Some(path);
                    }
                }
            }
            Some(base_path.clone())
        }
    }
}

fn skia_fill_rule(rule: FillRule) -> sk::FillRule {
    match rule {
        FillRule::Winding => sk::FillRule::Winding,
        FillRule::EvenOdd => sk::FillRule::EvenOdd,
    }
}

fn premultiply_image(image: &RgbaImage) -> Option<sk::Pixmap> {
    let size = sk::IntSize::from_wh(image.width(), image.height())?;
    let mut pixels = vec![0_u8; image.pixels().len()];
    for (target, chunk) in pixels
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(image.pixels().as_chunks::<4>().0)
    {
        let color = sk::ColorU8::from_rgba(chunk[0], chunk[1], chunk[2], chunk[3]).premultiply();
        target[0] = color.red();
        target[1] = color.green();
        target[2] = color.blue();
        target[3] = color.alpha();
    }
    sk::Pixmap::from_vec(pixels, size)
}

fn draw_text(
    pixmap: &mut sk::Pixmap,
    scene: &FrameScene,
    draw: &TextDraw,
    canvas_width: u32,
    canvas_height: u32,
    masks: &mut HashMap<DeviceClip, sk::Mask>,
    glyphs: &mut GlyphPathCache,
) {
    if canvas_width == 0 || canvas_height == 0 {
        return;
    }
    let Some(clip) = resolve_clip(
        masks,
        draw.clip,
        &draw.clip_polygons,
        scene.viewport,
        canvas_width,
        canvas_height,
    ) else {
        return;
    };
    let mask = clip.mask();
    let device = scene.viewport.device_matrix().concat(draw.transform);
    let base = to_skia(device);
    let opacity = draw.opacity.clamp(0.0, 1.0);
    if opacity <= 0.0 {
        return;
    }
    draw_text_inline_objects(pixmap, draw, base, opacity, mask);
    for run in &draw.runs {
        draw_text_run(pixmap, scene, draw, run, base, opacity, mask, glyphs);
    }
}

fn draw_text_inline_objects(
    pixmap: &mut sk::Pixmap,
    draw: &TextDraw,
    base: sk::Transform,
    opacity: f32,
    mask: Option<&sk::Mask>,
) {
    for object in &draw.inline_objects {
        if !object.x.is_finite()
            || !object.y.is_finite()
            || !object.width.is_finite()
            || !object.height.is_finite()
            || object.width <= 0.0
            || object.height <= 0.0
        {
            continue;
        }
        let Some(rect) = sk::Rect::from_xywh(object.x, object.y, object.width, object.height)
        else {
            continue;
        };
        let path = sk::PathBuilder::from_rect(rect);
        if let Some(fill) = skia_paint(
            &draw.paint,
            (opacity * 0.2).clamp(0.0, 1.0),
            Point::ZERO,
            draw.blend_mode,
        ) {
            pixmap.fill_path(&path, &fill, sk::FillRule::Winding, base, mask);
        }
        if let Some(stroke_paint) = skia_paint(&draw.paint, opacity, Point::ZERO, draw.blend_mode) {
            let stroke = sk::Stroke {
                width: 1.0,
                ..sk::Stroke::default()
            };
            pixmap.stroke_path(&path, &stroke_paint, &stroke, base, mask);
        }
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
    let run_paint = run.color.map(PaintSpec::Solid);
    let paint_spec = run_paint.as_ref().unwrap_or(&draw.paint);
    let bold_stroke = run.synthetic_bold.then(|| sk::Stroke {
        width: synthetic_bold_width(run.font_size),
        line_cap: sk::LineCap::Round,
        line_join: sk::LineJoin::Round,
        ..sk::Stroke::default()
    });
    let solid_paint = if matches!(paint_spec, PaintSpec::Solid(_)) {
        skia_paint(paint_spec, opacity, Point::ZERO, draw.blend_mode)
    } else {
        None
    };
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
        let bounds = path.bounds();
        if bounds.width() <= 0.0 && bounds.height() <= 0.0 {
            continue;
        }
        let mut transform =
            if glyph.rotation_degrees.is_finite() && glyph.rotation_degrees.abs() > 1e-4 {
                let radians = glyph.rotation_degrees.to_radians();
                let (sin, cos) = radians.sin_cos();
                base.pre_concat(sk::Transform::from_row(
                    cos, -sin, sin, cos, glyph.x, glyph.y,
                ))
            } else {
                base.pre_concat(sk::Transform::from_translate(glyph.x, glyph.y))
            };
        if let Some(k) = skew {
            transform = transform.pre_concat(sk::Transform::from_row(1.0, 0.0, -k, 1.0, 0.0, 0.0));
        }
        let mut draw_glyph = |paint: &sk::Paint<'_>| {
            pixmap.fill_path(&path, paint, sk::FillRule::Winding, transform, mask);
            if let Some(stroke) = &bold_stroke {
                pixmap.stroke_path(&path, paint, stroke, transform, mask);
            }
        };
        if let Some(paint) = &solid_paint {
            draw_glyph(paint);
        } else {
            let Some(paint) = skia_paint(
                paint_spec,
                opacity,
                Point::new(glyph.x, glyph.y),
                draw.blend_mode,
            ) else {
                continue;
            };
            draw_glyph(&paint);
        }
    }
    draw_text_decorations(pixmap, draw, run, paint_spec, base, opacity, mask);
}

fn draw_text_decorations(
    pixmap: &mut sk::Pixmap,
    draw: &TextDraw,
    run: &TextRun,
    paint_spec: &PaintSpec,
    base: sk::Transform,
    opacity: f32,
    mask: Option<&sk::Mask>,
) {
    if (!run.underline && !run.strikethrough) || run.advance <= 0.0 {
        return;
    }
    let Some(paint) = skia_paint(paint_spec, opacity, Point::ZERO, draw.blend_mode) else {
        return;
    };
    let thickness = (run.font_size * 0.07).max(1.0);
    let mut draw_rect = |rect: Rect| {
        let Some(sk_rect) = sk::Rect::from_xywh(rect.x, rect.y, rect.width, rect.height) else {
            return;
        };
        let path = sk::PathBuilder::from_rect(sk_rect);
        pixmap.fill_path(&path, &paint, sk::FillRule::Winding, base, mask);
    };
    if run.underline {
        let y = run.y + run.font_size * 0.12;
        draw_rect(Rect::new(run.x, y, run.advance, thickness));
    }
    if run.strikethrough {
        let y = run.y - run.font_size * 0.3;
        draw_rect(Rect::new(run.x, y, run.advance, thickness));
    }
}

fn shape_may_be_visible(draw: &ShapeDraw, viewport: Viewport) -> bool {
    let (width, height) = match &draw.shape {
        Shape::RoundedRect { width, height, .. }
        | Shape::Ellipse { width, height }
        | Shape::Polygon { width, height, .. }
        | Shape::Star { width, height, .. } => (*width, *height),
        Shape::Line { .. } | Shape::Path { .. } => {
            return true;
        }
    };
    let mut bounds = transformed_bounds(draw.transform, width, height);
    let mut expansion = draw
        .stroke
        .as_ref()
        .map_or(0.0, |stroke| stroke.width * 2.0 + 1.0);
    let scale = device_scale(draw.transform);
    for effect in &draw.effects {
        match effect {
            Effect::DropShadow(shadow) => {
                expansion += (shadow.blur
                    + shadow.spread.abs()
                    + shadow.offset.x.abs()
                    + shadow.offset.y.abs())
                    * scale;
            }
            Effect::InnerShadow(_) | Effect::Noise(_) | Effect::Dither(_) => {}
            Effect::LayerBlur(blur) => expansion += blur.radius.max(0.0) * 2.0 * scale,
            Effect::BackgroundBlur(blur) => expansion += blur.radius.max(0.0) * scale,
            Effect::ProgressiveBlur(blur) => expansion += blur.radius.max(0.0) * scale,
            Effect::Glass(glass) => {
                expansion += (glass.blur.max(0.0) + glass.border_width.max(0.0)) * scale;
            }
        }
    }
    if !expansion.is_finite() {
        return true;
    }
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
    if masks.len() >= MAX_CACHED_MASKS && !masks.contains_key(&device_clip) {
        masks.clear();
    }
    match masks.entry(device_clip) {
        std::collections::hash_map::Entry::Occupied(entry) => Some(Some(entry.into_mut())),
        std::collections::hash_map::Entry::Vacant(entry) => {
            let mask = build_clip_mask(device_clip, width, height)?;
            Some(Some(entry.insert(mask)))
        }
    }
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
        Shape::Path { segments, .. } => path_from_segments(segments),
    }
}

fn path_from_segments(segments: &[PathSegment]) -> Option<sk::Path> {
    if segments.is_empty() || !segments_are_finite(segments) {
        return None;
    }
    let mut builder = sk::PathBuilder::new();
    for segment in segments {
        match *segment {
            PathSegment::Move { x, y } => builder.move_to(x, y),
            PathSegment::Line { x, y } => builder.line_to(x, y),
            PathSegment::Cubic {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => builder.cubic_to(x1, y1, x2, y2, x, y),
            PathSegment::Close => builder.close(),
        };
    }
    builder.finish()
}

fn segments_are_finite(segments: &[PathSegment]) -> bool {
    segments.iter().all(|segment| match *segment {
        PathSegment::Move { x, y } | PathSegment::Line { x, y } => x.is_finite() && y.is_finite(),
        PathSegment::Cubic {
            x1,
            y1,
            x2,
            y2,
            x,
            y,
        } => [x1, y1, x2, y2, x, y].iter().all(|value| value.is_finite()),
        PathSegment::Close => true,
    })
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

fn skia_paint(
    spec: &PaintSpec,
    opacity: f32,
    shift: Point,
    blend_mode: BlendMode,
) -> Option<sk::Paint<'static>> {
    if !opacity.is_finite() || opacity <= 0.0 {
        return None;
    }
    let opacity = opacity.clamp(0.0, 1.0);
    let mut paint = sk::Paint {
        anti_alias: true,
        blend_mode: map_blend_mode(blend_mode),
        force_hq_pipeline: !matches!(blend_mode, BlendMode::Normal | BlendMode::PassThrough),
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
            sk::Shader::SolidColor(skia_color(IMAGE_PLACEHOLDER_COLOR, opacity))
        }
        PaintSpec::MeshGradient { points } => {
            let color = points
                .first()
                .map_or(IMAGE_PLACEHOLDER_COLOR, |point| point.color);
            sk::Shader::SolidColor(skia_color(color, opacity))
        }
        PaintSpec::Shader { paint } => sk::Shader::SolidColor(skia_color(paint.fallback, opacity)),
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
