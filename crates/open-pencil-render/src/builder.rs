//! Builds a backend-neutral [`FrameScene`] from a document page.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use open_pencil_graph::{
    BaselineShift as GraphBaselineShift, BlendMode, Blur, BoxShadow, Color, CornerRadii, DataValue,
    DitherEffect, Document, Effect, GlassEffect, GradientStop, ImageAdjustments, LetterCase,
    ListKind, MAX_MESH_GRADIENT_POINTS, MaskType, MeshGradientPoint, Node, NodeId, NodeKind,
    NoiseEffect, Paint, PaintKind, Point, ProgressiveBlur, Rect, ShaderPaint, ShaderParam,
    TextAlign as GraphTextAlign, TextAutoResize, TextDecoration, TextPayload, TextRun as GraphRun,
    TextWrap, VectorPathCommand, VerticalAlign,
};
use open_pencil_text::{
    BaselineShift, InlineObjectSpec, LetterCase as TextLetterCase, LineHeight,
    ListKind as TextListKind, ListSpec, PathPoint, RichTextOptions, StyleRun,
    TextAlign as TextStyleAlign, TextColor, TextDecoration as TextDecorationSpec, TextEngine,
    TextPathSegment, TextPathSpec, TextStyle, WordBreak,
};

use crate::error::RenderError;
use crate::geometry::{Affine2D, Viewport, intersect_rects, transformed_bounds};
use crate::glyph::font_key_from_resource;
use crate::image::{RgbaImage, decode_image_bytes, decode_image_path, decode_image_reference};
use crate::path::{MAX_PATH_SEGMENTS, parse_svg_path};
use crate::scene::{
    ClipPolygon, DrawOp, FillRule, FontKey, FrameScene, GlyphPlacement, GroupDraw, MaskDraw,
    PaintSpec, PathSegment, Shape, ShapeDraw, StrokeStyle, TextDraw, TextInlineObject, TextRun,
};
use open_pencil_graph::VectorNetwork;

/// Plugin data key storing node-local SVG path data.
const SVG_PATH_PLUGIN_KEY: &str = "svg.path";
/// Plugin data key storing the SVG fill rule (`"evenodd"` when not non-zero winding).
const SVG_FILL_RULE_PLUGIN_KEY: &str = "svg.fill_rule";

/// Maximum nesting depth the scene builder descends into before stopping.
pub const MAX_TRAVERSAL_DEPTH: u32 = 1024;

/// Default polygon side count until the graph carries a per-node point count.
pub const DEFAULT_POLYGON_SIDES: u32 = 3;
/// Default star point count until the graph carries a per-node point count.
pub const DEFAULT_STAR_POINTS: u32 = 5;
/// Default star inner radius ratio until the graph carries the value.
pub const DEFAULT_STAR_INNER_RATIO: f32 = 0.382;

/// Builds [`FrameScene`] display lists from document pages, reusing fonts and decoded images.
#[derive(Debug, Default)]
pub struct SceneBuilder {
    font_cache: HashMap<FontKey, Arc<[u8]>>,
    image_cache: HashMap<String, Option<Arc<RgbaImage>>>,
    ops_capacity: usize,
    fonts_capacity: usize,
    images_capacity: usize,
    visited_capacity: usize,
}

impl SceneBuilder {
    /// Creates an empty scene builder.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Pre-decodes image bytes under `reference` for later frames.
    pub fn register_image(
        &mut self,
        reference: impl Into<String>,
        bytes: &[u8],
    ) -> Result<(), RenderError> {
        let decoded = decode_image_bytes(bytes)?;
        self.image_cache
            .insert(reference.into(), Some(Arc::new(decoded)));
        Ok(())
    }

    /// Pre-decodes an image file under `reference` for later frames.
    pub fn register_image_file(
        &mut self,
        reference: impl Into<String>,
        path: impl AsRef<Path>,
    ) -> Result<(), RenderError> {
        let decoded = decode_image_path(path)?;
        self.image_cache
            .insert(reference.into(), Some(Arc::new(decoded)));
        Ok(())
    }

    /// Drops every pooled decoded image.
    pub fn clear_image_cache(&mut self) {
        self.image_cache.clear();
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
        document
            .get(page)
            .filter(|node| document.is_page(page) && node.kind.is_page())
            .ok_or(RenderError::PageNotFound(page))?;
        let ops_capacity = self.ops_capacity;
        let fonts_capacity = self.fonts_capacity;
        let images_capacity = self.images_capacity;
        let visited_capacity = self.visited_capacity;
        let document_assets = collect_document_image_assets(document, page);
        let Self {
            font_cache,
            image_cache,
            ..
        } = self;
        let mut walker = Walker {
            document,
            text_engine,
            font_cache,
            image_cache,
            document_assets: &document_assets,
            used_fonts: HashMap::with_capacity(fonts_capacity),
            used_images: HashMap::with_capacity(images_capacity),
            visited: HashSet::with_capacity(visited_capacity),
            ignore_root_visibility: false,
        };
        let mut ops = Vec::with_capacity(ops_capacity);
        walker.visit_children(page, Affine2D::IDENTITY, None, &[], 1.0, 0.0, 0, &mut ops);
        let Walker {
            used_fonts,
            used_images,
            visited,
            ..
        } = walker;
        self.ops_capacity = ops.capacity();
        self.fonts_capacity = used_fonts.capacity();
        self.images_capacity = used_images.capacity();
        self.visited_capacity = visited.capacity();
        let mut scene = FrameScene::new(viewport, sanitize_color(background));
        scene.ops = ops;
        scene.fonts = used_fonts;
        scene.images = used_images;
        Ok(scene)
    }

    /// Builds a frame for one node and its subtree at its absolute document position.
    pub fn build_node(
        &mut self,
        document: &Document,
        page: NodeId,
        node: NodeId,
        viewport: Viewport,
        background: Color,
        text_engine: &mut TextEngine,
    ) -> Result<FrameScene, RenderError> {
        viewport.pixel_size()?;
        document
            .get(page)
            .filter(|node| document.is_page(page) && node.kind.is_page())
            .ok_or(RenderError::PageNotFound(page))?;
        if document.get(node).is_none() || document.page_of(node) != Some(page) {
            return Err(RenderError::NodeNotFound(node));
        }
        let absolute = document
            .absolute_transform(node)
            .ok_or(RenderError::NodeNotFound(node))?;
        let ops_capacity = self.ops_capacity;
        let fonts_capacity = self.fonts_capacity;
        let images_capacity = self.images_capacity;
        let visited_capacity = self.visited_capacity;
        let document_assets = collect_document_image_assets(document, page);
        let Self {
            font_cache,
            image_cache,
            ..
        } = self;
        let mut walker = Walker {
            document,
            text_engine,
            font_cache,
            image_cache,
            document_assets: &document_assets,
            used_fonts: HashMap::with_capacity(fonts_capacity),
            used_images: HashMap::with_capacity(images_capacity),
            visited: HashSet::with_capacity(visited_capacity),
            ignore_root_visibility: true,
        };
        let mut ops = Vec::with_capacity(ops_capacity);
        walker.visit_node(
            node,
            Affine2D::IDENTITY,
            None,
            &[],
            1.0,
            0.0,
            0,
            Some(absolute),
            None,
            &mut ops,
        );
        let Walker {
            used_fonts,
            used_images,
            visited,
            ..
        } = walker;
        self.ops_capacity = ops.capacity();
        self.fonts_capacity = used_fonts.capacity();
        self.images_capacity = used_images.capacity();
        self.visited_capacity = visited.capacity();
        let mut scene = FrameScene::new(viewport, sanitize_color(background));
        scene.ops = ops;
        scene.fonts = used_fonts;
        scene.images = used_images;
        Ok(scene)
    }
}

struct Walker<'a> {
    document: &'a Document,
    text_engine: &'a mut TextEngine,
    font_cache: &'a mut HashMap<FontKey, Arc<[u8]>>,
    image_cache: &'a mut HashMap<String, Option<Arc<RgbaImage>>>,
    document_assets: &'a HashMap<String, String>,
    used_fonts: HashMap<FontKey, Arc<[u8]>>,
    used_images: HashMap<String, Arc<RgbaImage>>,
    visited: HashSet<NodeId>,
    ignore_root_visibility: bool,
}

impl Walker<'_> {
    #[expect(
        clippy::too_many_arguments,
        reason = "child traversal takes the inherited painter state explicitly"
    )]
    fn visit_children(
        &mut self,
        parent_id: NodeId,
        parent_world: Affine2D,
        clip: Option<Rect>,
        clip_polygons: &[ClipPolygon],
        parent_opacity: f32,
        parent_layer_blur: f32,
        depth: u32,
        out: &mut Vec<DrawOp>,
    ) {
        let Some(parent) = self.document.get(parent_id) else {
            return;
        };
        let children = parent.children.clone();
        let is_visible_mask = |id: NodeId| {
            self.document
                .get(id)
                .is_some_and(|node| node.visible && node.is_mask)
        };
        let mut index = 0_usize;
        while index < children.len() {
            if !is_visible_mask(children[index]) {
                self.visit_node(
                    children[index],
                    parent_world,
                    clip,
                    clip_polygons,
                    parent_opacity,
                    parent_layer_blur,
                    depth,
                    None,
                    None,
                    out,
                );
                index += 1;
                continue;
            }
            let start = index;
            while index < children.len() && is_visible_mask(children[index]) {
                index += 1;
            }
            let masked_start = index;
            while index < children.len() && !is_visible_mask(children[index]) {
                index += 1;
            }
            if masked_start == index {
                continue;
            }
            let mask_ids = &children[start..masked_start];
            let masked_ids = &children[masked_start..index];
            let mask_type = mask_run_type(self.document, mask_ids);
            let mut masks = Vec::new();
            for &mask_id in mask_ids {
                let mode = self
                    .document
                    .get(mask_id)
                    .map_or(MaskType::Alpha, |node| node.mask_type);
                self.visit_node(
                    mask_id,
                    parent_world,
                    clip,
                    clip_polygons,
                    parent_opacity,
                    parent_layer_blur,
                    depth,
                    None,
                    Some(mode),
                    &mut masks,
                );
            }
            let mut masked = Vec::new();
            for &child_id in masked_ids {
                self.visit_node(
                    child_id,
                    parent_world,
                    clip,
                    clip_polygons,
                    parent_opacity,
                    parent_layer_blur,
                    depth,
                    None,
                    None,
                    &mut masked,
                );
            }
            if !masks.is_empty() && !masked.is_empty() {
                out.push(DrawOp::Mask(MaskDraw {
                    node: Some(parent_id),
                    mask_type,
                    clip,
                    clip_polygons: clip_polygons.to_vec(),
                    masks,
                    children: masked,
                }));
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "node traversal takes the inherited painter state explicitly"
    )]
    fn visit_node(
        &mut self,
        id: NodeId,
        parent_world: Affine2D,
        parent_clip: Option<Rect>,
        parent_clip_polygons: &[ClipPolygon],
        parent_opacity: f32,
        parent_layer_blur: f32,
        depth: u32,
        transform_override: Option<open_pencil_graph::Transform>,
        mask_mode: Option<MaskType>,
        out: &mut Vec<DrawOp>,
    ) {
        if depth > MAX_TRAVERSAL_DEPTH || !self.visited.insert(id) {
            return;
        }
        let Some(node) = self.document.get(id) else {
            return;
        };
        if !(node.visible || (self.ignore_root_visibility && depth == 0)) {
            return;
        }
        let transform = &transform_override.as_ref().unwrap_or(&node.transform);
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
        let effective_blend = if mask_mode.is_some() {
            BlendMode::Normal
        } else {
            node.blend_mode
        };
        let mut clip_polygons = parent_clip_polygons.to_vec();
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
            if world.b.abs() > 1e-6 || world.c.abs() > 1e-6 {
                clip_polygons.push(ClipPolygon {
                    points: [
                        world.transform_point(Point::new(0.0, 0.0)),
                        world.transform_point(Point::new(transform.width, 0.0)),
                        world.transform_point(Point::new(transform.width, transform.height)),
                        world.transform_point(Point::new(0.0, transform.height)),
                    ],
                });
            }
            Some(clipped)
        } else {
            parent_clip
        };

        let has_children = !node.children.is_empty();
        let isolates = has_children
            && (opacity < 1.0
                || !matches!(effective_blend, BlendMode::Normal | BlendMode::PassThrough));
        let opacity_scale = if isolates {
            parent_opacity
        } else {
            (parent_opacity * opacity).clamp(0.0, 1.0)
        };
        if opacity_scale <= 0.0 {
            return;
        }
        let draw_blend = if isolates {
            BlendMode::Normal
        } else {
            effective_blend
        };
        let mask_coverage = mask_mode == Some(MaskType::Vector);

        let shape = shape_for_node(node);
        let mut fills: Vec<(PaintSpec, f32)> = Vec::new();
        for paint in &node.fills {
            if !paint.visible {
                continue;
            }
            if mask_coverage {
                fills.push((PaintSpec::Solid(Color::WHITE), 1.0));
                continue;
            }
            if let Some(spec) = paint_spec_from_paint(paint) {
                self.ensure_image_for_paint(&spec);
                let opacity = sanitize_opacity(paint.opacity);
                fills.push((spec, opacity));
            }
        }
        let effects = sanitize_effects(&node.effects);
        let mut surface_effects = Vec::new();
        let mut own_layer_blur = 0.0_f32;
        for effect in effects {
            match effect {
                Effect::LayerBlur(blur) => {
                    own_layer_blur = combine_blur_radius(own_layer_blur, blur.radius);
                }
                other => surface_effects.push(other),
            }
        }
        let layer_blur = combine_blur_radius(parent_layer_blur, own_layer_blur);
        let mut content = Vec::new();

        match node.kind {
            NodeKind::Text | NodeKind::Spec => {
                if let Some((paint, paint_opacity)) = fills.first() {
                    let text_opacity = if mask_coverage {
                        opacity_scale
                    } else {
                        (opacity_scale * paint_opacity).clamp(0.0, 1.0)
                    };
                    self.push_text(
                        node,
                        world,
                        clip,
                        &clip_polygons,
                        text_opacity,
                        draw_blend,
                        paint.clone(),
                        &mut content,
                    );
                }
            }
            _ => {
                let mut surface_effects = Some(surface_effects);
                if let Some(shape) = shape.clone() {
                    for (index, (paint, paint_opacity)) in fills.iter().enumerate() {
                        let paint_opacity = if mask_coverage {
                            opacity_scale
                        } else {
                            (opacity_scale * paint_opacity).clamp(0.0, 1.0)
                        };
                        let mut draw_effects = Vec::new();
                        if index == 0
                            && let Some(pending) = surface_effects.take()
                        {
                            draw_effects.extend(pending);
                        }
                        if layer_blur > 0.0 {
                            draw_effects.push(Effect::LayerBlur(Blur {
                                radius: layer_blur,
                                visible: true,
                            }));
                        }
                        self.push_shape(
                            &mut content,
                            node,
                            world,
                            clip,
                            &clip_polygons,
                            paint_opacity,
                            opacity_scale,
                            draw_blend,
                            shape.clone(),
                            paint.clone(),
                            None,
                            draw_effects,
                        );
                    }
                }
                if matches!(node.kind, NodeKind::Sticky | NodeKind::ShapeWithText) {
                    self.push_text(
                        node,
                        world,
                        clip,
                        &clip_polygons,
                        opacity_scale,
                        draw_blend,
                        PaintSpec::Solid(Color::BLACK),
                        &mut content,
                    );
                }
                if let Some(shape) = shape {
                    for stroke in &node.strokes {
                        if !stroke.visible || !stroke.paint.visible {
                            continue;
                        }
                        if !stroke.weight.is_finite() || stroke.weight <= 0.0 {
                            continue;
                        }
                        let Some(mut paint) = paint_spec_from_paint(&stroke.paint) else {
                            continue;
                        };
                        if mask_coverage {
                            paint = PaintSpec::Solid(Color::WHITE);
                        } else {
                            self.ensure_image_for_paint(&paint);
                        }
                        let stroke_style = StrokeStyle {
                            width: stroke.weight,
                            align: stroke.align,
                            cap: stroke.cap,
                            join: stroke.join,
                            dash: stroke.dash_pattern.clone(),
                        };
                        let stroke_opacity = if mask_coverage {
                            opacity_scale
                        } else {
                            (opacity_scale * sanitize_opacity(stroke.paint.opacity)).clamp(0.0, 1.0)
                        };
                        if stroke_opacity <= 0.0 {
                            continue;
                        }
                        let mut draw_effects = Vec::new();
                        if let Some(pending) = surface_effects.take() {
                            draw_effects.extend(pending);
                        }
                        if layer_blur > 0.0 {
                            draw_effects.push(Effect::LayerBlur(Blur {
                                radius: layer_blur,
                                visible: true,
                            }));
                        }
                        self.push_shape(
                            &mut content,
                            node,
                            world,
                            clip,
                            &clip_polygons,
                            stroke_opacity,
                            opacity_scale,
                            draw_blend,
                            shape.clone(),
                            paint,
                            Some(stroke_style),
                            draw_effects,
                        );
                    }
                }
            }
        }

        self.visit_children(
            id,
            world,
            clip,
            &clip_polygons,
            opacity_scale,
            layer_blur,
            depth.saturating_add(1),
            &mut content,
        );

        if isolates {
            if !content.is_empty() {
                out.push(DrawOp::Group(GroupDraw {
                    node: Some(node.id),
                    opacity,
                    blend_mode: effective_blend,
                    clip,
                    clip_polygons,
                    children: content,
                }));
            }
        } else {
            out.extend(content);
        }
    }

    fn ensure_image_for_paint(&mut self, paint: &PaintSpec) {
        let PaintSpec::Image { reference, .. } = paint else {
            return;
        };
        let decoded = if let Some(cached) = self.image_cache.get(reference) {
            cached.clone()
        } else {
            let decoded = self.load_image(reference).map(Arc::new);
            self.image_cache.insert(reference.clone(), decoded.clone());
            decoded
        };
        if let Some(image) = decoded {
            self.used_images.insert(reference.clone(), image);
        }
    }

    fn load_image(&self, reference: &str) -> Option<RgbaImage> {
        if let Some(bytes) = self.document.image(reference) {
            return decode_image_bytes(bytes).ok();
        }
        decode_image_reference(reference, self.document_assets).ok()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "shape emission takes explicit painter state from the traversal"
    )]
    fn push_shape(
        &mut self,
        out: &mut Vec<DrawOp>,
        node: &Node,
        transform: Affine2D,
        clip: Option<Rect>,
        clip_polygons: &[ClipPolygon],
        opacity: f32,
        layer_opacity: f32,
        blend_mode: BlendMode,
        shape: Shape,
        paint: PaintSpec,
        stroke: Option<StrokeStyle>,
        effects: Vec<Effect>,
    ) {
        if paint.is_empty() || opacity <= 0.0 {
            return;
        }
        out.push(DrawOp::Shape(ShapeDraw {
            node: Some(node.id),
            transform,
            clip,
            clip_polygons: clip_polygons.to_vec(),
            opacity,
            layer_opacity,
            blend_mode,
            shape,
            paint,
            stroke,
            effects,
        }));
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "text emission takes explicit painter state from the traversal"
    )]
    fn push_text(
        &mut self,
        node: &Node,
        transform: Affine2D,
        clip: Option<Rect>,
        clip_polygons: &[ClipPolygon],
        opacity: f32,
        blend_mode: BlendMode,
        paint: PaintSpec,
        out: &mut Vec<DrawOp>,
    ) {
        let Some(payload) = node.text.as_deref() else {
            return;
        };
        if payload.content.is_empty() && payload.inline_objects.is_empty() {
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
        let rich = rich_options_from_payload(payload, self.document);
        let layout =
            match self
                .text_engine
                .layout_rich(payload.content.as_ref(), &style, max_width, &rich)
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
        let mut runs = Vec::with_capacity(layout.line_count().max(1));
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
                    rotation_degrees: glyph.rotation_degrees,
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
                color: run
                    .color
                    .map(|color| sanitize_color(Color::new(color.r, color.g, color.b, color.a))),
                glyphs,
            });
        }
        let inline_objects = layout
            .inline_objects()
            .map(|object| {
                let source = payload.inline_objects.get(object.index);
                TextInlineObject {
                    x: object.x + x_offset,
                    y: object.y + y_offset,
                    width: object.width,
                    height: object.height,
                    node: source.and_then(|source| source.node_id),
                    asset_ref: source
                        .and_then(|source| source.asset_ref.as_ref())
                        .map(ToString::to_string),
                }
            })
            .collect::<Vec<_>>();
        if runs.is_empty() && inline_objects.is_empty() {
            return;
        }
        out.push(DrawOp::Text(TextDraw {
            node: Some(node.id),
            transform,
            clip,
            clip_polygons: clip_polygons.to_vec(),
            opacity,
            blend_mode,
            paint,
            runs,
            inline_objects,
        }));
    }
}

fn rich_options_from_payload(payload: &TextPayload, document: &Document) -> RichTextOptions {
    let runs = payload.runs.iter().map(style_run_from_graph_run).collect();
    let inline_objects = payload
        .inline_objects
        .iter()
        .map(|object| InlineObjectSpec {
            offset: object.offset,
            width: object.width,
            height: object.height,
            baseline: object.baseline,
        })
        .collect();
    let list = payload.list.map(|list| ListSpec {
        kind: match list.kind {
            ListKind::Bullet => TextListKind::Bullet,
            ListKind::Ordered => TextListKind::Ordered,
        },
        indent: list.indent,
        start: list.start,
    });
    let on_path = payload.on_path.as_ref().map(|on_path| {
        let segments = if on_path.path.is_empty() {
            on_path
                .node_id
                .and_then(|node_id| path_segments_from_node(document, node_id))
                .unwrap_or_default()
        } else {
            on_path
                .path
                .iter()
                .map(|segment| match *segment {
                    open_pencil_graph::TextPathSegment::Linear { from, to } => {
                        TextPathSegment::Linear {
                            from: PathPoint::new(from.x, from.y),
                            to: PathPoint::new(to.x, to.y),
                        }
                    }
                    open_pencil_graph::TextPathSegment::Cubic { from, c1, c2, to } => {
                        TextPathSegment::Cubic {
                            from: PathPoint::new(from.x, from.y),
                            c1: PathPoint::new(c1.x, c1.y),
                            c2: PathPoint::new(c2.x, c2.y),
                            to: PathPoint::new(to.x, to.y),
                        }
                    }
                })
                .collect()
        };
        TextPathSpec {
            segments,
            start_offset: on_path.start_offset,
        }
    });
    RichTextOptions {
        runs,
        inline_objects,
        list,
        on_path,
    }
}

fn style_run_from_graph_run(run: &GraphRun) -> StyleRun {
    let mut style = StyleRun::new(run.start..run.end);
    style.family = run.font_family.as_ref().map(ToString::to_string);
    style.size = run.font_size;
    style.weight = run.font_weight;
    style.italic = run.italic;
    style.letter_spacing = run.letter_spacing;
    style.line_height = run.line_height.map(LineHeight::Pixels);
    style.color = run
        .color
        .map(|color| TextColor::new(color.r, color.g, color.b, color.a));
    style.decoration = run.decoration.map(|decoration| match decoration {
        TextDecoration::None => TextDecorationSpec::None,
        TextDecoration::Underline => TextDecorationSpec::Underline,
        TextDecoration::Strikethrough => TextDecorationSpec::Strikethrough,
    });
    style.letter_case = match run.letter_case {
        LetterCase::None => TextLetterCase::None,
        LetterCase::Uppercase => TextLetterCase::Uppercase,
        LetterCase::Lowercase => TextLetterCase::Lowercase,
        LetterCase::Title => TextLetterCase::Title,
    };
    style.baseline_shift = match run.baseline_shift {
        GraphBaselineShift::None => BaselineShift::None,
        GraphBaselineShift::Superscript => BaselineShift::Superscript,
        GraphBaselineShift::Subscript => BaselineShift::Subscript,
    };
    style
}

fn path_segments_from_node(document: &Document, node_id: NodeId) -> Option<Vec<TextPathSegment>> {
    let node = document.get(node_id)?;
    let segments = if let Some(network) = &node.vector_network {
        let segments = render_segments_from_vector_network(network);
        if segments.is_empty() {
            return None;
        }
        segments
    } else {
        let Some(DataValue::String(data)) = node.plugin_data.get(SVG_PATH_PLUGIN_KEY) else {
            return None;
        };
        parse_svg_path(data, MAX_PATH_SEGMENTS).ok()?
    };
    let mut result = Vec::new();
    let mut current: Option<(f32, f32)> = None;
    let mut subpath_start: Option<(f32, f32)> = None;
    for segment in segments {
        match segment {
            crate::scene::PathSegment::Move { x, y } => {
                current = Some((x, y));
                subpath_start = Some((x, y));
            }
            crate::scene::PathSegment::Line { x, y } => {
                if let Some((from_x, from_y)) = current {
                    result.push(TextPathSegment::Linear {
                        from: PathPoint::new(from_x, from_y),
                        to: PathPoint::new(x, y),
                    });
                }
                current = Some((x, y));
            }
            crate::scene::PathSegment::Cubic {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => {
                if let Some((from_x, from_y)) = current {
                    result.push(TextPathSegment::Cubic {
                        from: PathPoint::new(from_x, from_y),
                        c1: PathPoint::new(x1, y1),
                        c2: PathPoint::new(x2, y2),
                        to: PathPoint::new(x, y),
                    });
                }
                current = Some((x, y));
            }
            crate::scene::PathSegment::Close => {
                if let (Some((from_x, from_y)), Some((to_x, to_y))) = (current, subpath_start) {
                    result.push(TextPathSegment::Linear {
                        from: PathPoint::new(from_x, from_y),
                        to: PathPoint::new(to_x, to_y),
                    });
                    current = Some((to_x, to_y));
                }
            }
        }
    }
    (!result.is_empty()).then_some(result)
}

fn render_segments_from_vector_network(network: &VectorNetwork) -> Vec<PathSegment> {
    if network.segments.len() > MAX_PATH_SEGMENTS || !network.is_valid() {
        return Vec::new();
    }
    network
        .to_path_commands()
        .into_iter()
        .map(|command| match command {
            VectorPathCommand::Move { x, y } => PathSegment::Move { x, y },
            VectorPathCommand::Line { x, y } => PathSegment::Line { x, y },
            VectorPathCommand::Cubic {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => PathSegment::Cubic {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            },
            VectorPathCommand::Close => PathSegment::Close,
        })
        .collect()
}

fn mask_run_type(document: &Document, mask_ids: &[NodeId]) -> MaskType {
    let mut result = MaskType::Vector;
    for &id in mask_ids {
        let Some(node) = document.get(id) else {
            continue;
        };
        match node.mask_type {
            MaskType::Luminance => return MaskType::Luminance,
            MaskType::Alpha => result = MaskType::Alpha,
            MaskType::Vector => {}
        }
    }
    result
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

fn vector_path_shape(node: &Node) -> Option<Shape> {
    let segments = if let Some(network) = &node.vector_network {
        let segments = render_segments_from_vector_network(network);
        if segments.is_empty() {
            return None;
        }
        segments
    } else {
        let Some(DataValue::String(data)) = node.plugin_data.get(SVG_PATH_PLUGIN_KEY) else {
            return None;
        };
        let segments = parse_svg_path(data, MAX_PATH_SEGMENTS).ok()?;
        if segments.is_empty() {
            return None;
        }
        segments
    };
    let fill_rule = match node.plugin_data.get(SVG_FILL_RULE_PLUGIN_KEY) {
        Some(DataValue::String(rule)) if rule.trim().eq_ignore_ascii_case("evenodd") => {
            FillRule::EvenOdd
        }
        _ => FillRule::Winding,
    };
    Some(Shape::Path {
        segments,
        fill_rule,
    })
}

fn shape_for_node(node: &Node) -> Option<Shape> {
    let width = node.transform.width;
    let height = node.transform.height;
    match node.kind {
        NodeKind::Vector => {
            if let Some(shape) = vector_path_shape(node) {
                return Some(shape);
            }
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
        | NodeKind::ShapeWithText => {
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
            adjustments: sanitize_image_adjustments(image.adjustments),
        },
        PaintKind::MeshGradient(mesh) => {
            if !mesh.is_valid() {
                return None;
            }
            let points = sanitize_mesh_points(&mesh.points);
            if points.is_empty() {
                return None;
            }
            PaintSpec::MeshGradient { points }
        }
        PaintKind::Shader(shader) => {
            if !shader.is_valid() {
                return None;
            }
            PaintSpec::Shader {
                paint: sanitize_shader_paint(shader),
            }
        }
    };
    if spec.is_empty() { None } else { Some(spec) }
}

fn sanitize_mesh_points(points: &[MeshGradientPoint]) -> Vec<MeshGradientPoint> {
    points
        .iter()
        .filter(|point| point.is_valid())
        .take(MAX_MESH_GRADIENT_POINTS)
        .map(|point| MeshGradientPoint {
            position: point.position,
            color: sanitize_color(point.color),
            radius: point.radius.max(0.0),
        })
        .collect()
}

fn sanitize_shader_paint(shader: &ShaderPaint) -> ShaderPaint {
    ShaderPaint {
        language: shader.language,
        source: shader.source.clone(),
        params: shader
            .params
            .iter()
            .filter(|param| param.is_valid())
            .map(|param| ShaderParam {
                name: param.name.clone(),
                value: param.value,
            })
            .collect(),
        fallback: sanitize_color(shader.fallback),
    }
}

fn sanitize_image_adjustments(adjustments: ImageAdjustments) -> ImageAdjustments {
    let clamp = |value: f32, limit: f32| {
        if value.is_finite() {
            value.clamp(-limit, limit)
        } else {
            0.0
        }
    };
    ImageAdjustments {
        brightness: clamp(adjustments.brightness, 1.0),
        contrast: clamp(adjustments.contrast, 1.0),
        saturation: clamp(adjustments.saturation, 1.0),
        hue: clamp(adjustments.hue, 180.0),
    }
}

fn collect_document_image_assets(document: &Document, page: NodeId) -> HashMap<String, String> {
    let mut assets = HashMap::new();
    let Some(node) = document.get(page) else {
        return assets;
    };
    let Some(source) = node.source.as_deref() else {
        return assets;
    };
    let Some(DataValue::Object(root)) = source.raw.as_deref() else {
        return assets;
    };
    let map = match root.get("document") {
        Some(DataValue::Object(map)) => map,
        _ => root,
    };
    let Some(DataValue::Array(items)) = map.get("images") else {
        return assets;
    };
    for item in items {
        let DataValue::Object(object) = item else {
            continue;
        };
        let (Some(DataValue::String(name)), Some(DataValue::String(data))) =
            (object.get("name"), object.get("data"))
        else {
            continue;
        };
        assets.insert(name.clone(), data.clone());
        if let Some(file_name) = name.rsplit('/').next()
            && let Some((stem, _)) = file_name.rsplit_once('.')
        {
            assets
                .entry(stem.to_owned())
                .or_insert_with(|| data.clone());
        }
    }
    assets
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

fn sanitize_effects(effects: &[Effect]) -> Vec<Effect> {
    effects
        .iter()
        .filter_map(|effect| match *effect {
            Effect::DropShadow(shadow) if shadow.visible && shadow.is_valid() => {
                sanitize_shadow(shadow).map(Effect::DropShadow)
            }
            Effect::InnerShadow(shadow) if shadow.visible && shadow.is_valid() => {
                sanitize_shadow(shadow).map(Effect::InnerShadow)
            }
            Effect::LayerBlur(blur) if blur.visible && blur.is_valid() && blur.radius > 0.0 => {
                Some(Effect::LayerBlur(Blur {
                    radius: blur.radius,
                    visible: true,
                }))
            }
            Effect::BackgroundBlur(blur)
                if blur.visible && blur.is_valid() && blur.radius > 0.0 =>
            {
                Some(Effect::BackgroundBlur(Blur {
                    radius: blur.radius,
                    visible: true,
                }))
            }
            Effect::ProgressiveBlur(blur)
                if blur.visible && blur.is_valid() && blur.radius > 0.0 =>
            {
                Some(Effect::ProgressiveBlur(ProgressiveBlur {
                    visible: true,
                    ..blur
                }))
            }
            Effect::Glass(glass) if glass.visible && glass.is_valid() => {
                Some(Effect::Glass(sanitize_glass(glass)))
            }
            Effect::Noise(noise) if noise.visible && noise.is_valid() => {
                Some(Effect::Noise(NoiseEffect {
                    visible: true,
                    ..noise
                }))
            }
            Effect::Dither(dither) if dither.visible && dither.is_valid() => {
                Some(Effect::Dither(DitherEffect {
                    visible: true,
                    ..dither
                }))
            }
            _ => None,
        })
        .collect()
}

fn sanitize_glass(glass: GlassEffect) -> GlassEffect {
    GlassEffect {
        blur: glass.blur,
        tint: sanitize_color(glass.tint),
        border: sanitize_color(glass.border),
        border_width: glass.border_width,
        highlight: glass.highlight,
        noise: glass.noise,
        seed: glass.seed,
        visible: true,
    }
}

fn sanitize_shadow(shadow: BoxShadow) -> Option<BoxShadow> {
    let color = sanitize_color(shadow.color);
    if color.a <= 0.0 {
        return None;
    }
    Some(BoxShadow {
        color,
        offset: shadow.offset,
        blur: shadow.blur.max(0.0),
        spread: shadow.spread,
        visible: true,
    })
}

fn combine_blur_radius(current: f32, radius: f32) -> f32 {
    let current = if current.is_finite() && current > 0.0 {
        current
    } else {
        0.0
    };
    let radius = if radius.is_finite() && radius > 0.0 {
        radius
    } else {
        0.0
    };
    (current * current + radius * radius).sqrt()
}
