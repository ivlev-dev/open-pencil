//! Compiles a [`FrameScene`] into GPU instance data, gradient tables, and draw batches.

use bytemuck::{Pod, Zeroable};
use open_pencil_graph::{Color, GradientStop, ImageScaleMode, Point, StrokeAlign, StrokeCap};

use crate::builder::sanitize_color;
use crate::error::RenderError;
use crate::geometry::DeviceClip;
use crate::gpu_atlas::GlyphAtlas;
use crate::scene::{DrawOp, FrameScene, PaintSpec, Shape, ShapeDraw, TextDraw};

/// Maximum number of gradient stops stored per GPU draw batch.
pub(crate) const MAX_GPU_GRADIENT_STOPS: usize = 32;

const SHAPE_ROUNDED_RECT: f32 = 0.0;
const SHAPE_ELLIPSE: f32 = 1.0;
const SHAPE_TEXTURE: f32 = 2.0;
const SHAPE_LINE: f32 = 3.0;

const PAINT_SOLID: f32 = 0.0;
const PAINT_LINEAR: f32 = 1.0;
const PAINT_RADIAL: f32 = 2.0;
const PAINT_IMAGE: f32 = 3.0;

const IMAGE_FILL: f32 = 0.0;
const IMAGE_FIT: f32 = 1.0;
const IMAGE_TILE: f32 = 2.0;
const IMAGE_CROP: f32 = 3.0;

/// Uniform block shared by all instances in one draw batch.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub(crate) struct GpuGlobals {
    pub viewport: [f32; 4],
    pub stop_colors: [[f32; 4]; MAX_GPU_GRADIENT_STOPS],
    pub stop_positions: [[f32; 4]; MAX_GPU_GRADIENT_STOPS],
}

/// Per-instance data for the instanced quad pipeline.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub(crate) struct GpuInstance {
    /// Center x, center y, shape half-width, shape half-height in device pixels.
    pub center_half: [f32; 4],
    /// Quad half-width, quad half-height, rotation cosine, rotation sine.
    pub quad_rot: [f32; 4],
    /// Per-corner radii: top-left, top-right, bottom-right, bottom-left.
    pub radii: [f32; 4],
    /// Primary / solid color (straight sRGB).
    pub color0: [f32; 4],
    /// Secondary color reserved for two-stop fast paths.
    pub color1: [f32; 4],
    /// Linear: start.xy, delta.xy; radial: center.xy, radius, 0; line: a.xy, b.xy.
    pub grad: [f32; 4],
    /// Shape kind, paint kind, opacity, gradient start index.
    pub params: [f32; 4],
    /// Gradient stop count, stroke half-width, stroke offset, line cap mode.
    pub extra: [f32; 4],
    /// Texture uv origin and extent.
    pub uv: [f32; 4],
}

impl GpuInstance {
    fn is_finite(&self) -> bool {
        let check = |values: &[f32; 4]| values.iter().all(|value| value.is_finite());
        check(&self.center_half)
            && check(&self.quad_rot)
            && check(&self.radii)
            && check(&self.color0)
            && check(&self.grad)
            && check(&self.params)
            && check(&self.extra)
            && check(&self.uv)
    }
}

/// Texture bound to a GPU batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BatchTexture {
    Atlas,
    Image(String),
}

/// Borrowed texture selector used while deciding whether a batch can merge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BatchTextureRef<'a> {
    Atlas,
    Image(&'a str),
}

impl BatchTexture {
    fn matches(&self, reference: BatchTextureRef<'_>) -> bool {
        match (self, reference) {
            (Self::Atlas, BatchTextureRef::Atlas) => true,
            (Self::Image(key), BatchTextureRef::Image(reference)) => key == reference,
            (Self::Atlas, BatchTextureRef::Image(_)) | (Self::Image(_), BatchTextureRef::Atlas) => {
                false
            }
        }
    }
}

/// Sampler wrap mode bound to a GPU batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchSampler {
    Clamp,
    Repeat,
}

/// A consecutive range of instances with one scissor rectangle, texture, sampler, and gradient table.
#[derive(Debug, Clone)]
pub(crate) struct GpuBatch {
    pub scissor: DeviceClip,
    pub texture: BatchTexture,
    pub sampler: BatchSampler,
    pub first_instance: u32,
    pub instance_count: u32,
    pub globals: GpuGlobals,
}

/// Everything the GPU backend needs to render one scene.
#[derive(Debug, Default)]
pub(crate) struct GpuFrameData {
    pub instances: Vec<GpuInstance>,
    pub batches: Vec<GpuBatch>,
}

struct ActiveBatch {
    scissor: DeviceClip,
    texture: BatchTexture,
    sampler: BatchSampler,
    first_instance: u32,
    stop_count: usize,
    globals: GpuGlobals,
}

struct PaintParams<'a> {
    kind: f32,
    color: [f32; 4],
    grad: [f32; 4],
    grad_start: f32,
    grad_count: f32,
    uv: [f32; 4],
    image_mode: f32,
    texture: BatchTextureRef<'a>,
    sampler: BatchSampler,
}

struct StrokeGpu {
    half_width: f32,
    offset: f32,
}

struct Compiler<'a> {
    scene: &'a FrameScene,
    width: u32,
    height: u32,
    atlas: &'a GlyphAtlas,
    max_texture_dimension: u32,
    instances: Vec<GpuInstance>,
    batches: Vec<GpuBatch>,
    active: Option<ActiveBatch>,
}

/// Compiles a scene into GPU instances and draw batches.
pub(crate) fn compile_scene(
    scene: &FrameScene,
    max_texture_dimension: u32,
    atlas: &GlyphAtlas,
    output: &mut GpuFrameData,
) -> Result<(), RenderError> {
    let (width, height) = scene.viewport.pixel_size()?;
    let mut instances = std::mem::take(&mut output.instances);
    let mut batches = std::mem::take(&mut output.batches);
    instances.clear();
    batches.clear();
    instances.reserve(scene.ops.len());
    batches.reserve(scene.ops.len().min(32));
    let mut compiler = Compiler {
        scene,
        width,
        height,
        atlas,
        max_texture_dimension,
        instances,
        batches,
        active: None,
    };
    compiler.compile();
    compiler.finish();
    output.instances = compiler.instances;
    output.batches = compiler.batches;
    Ok(())
}

impl Compiler<'_> {
    fn compile(&mut self) {
        self.compile_ops(&self.scene.ops, 1.0);
    }

    fn compile_ops(&mut self, ops: &[DrawOp], inherited_opacity: f32) {
        for op in ops {
            match op {
                DrawOp::Shape(draw) => self.compile_shape(draw, inherited_opacity),
                DrawOp::Text(draw) => self.compile_text(draw, inherited_opacity),
                DrawOp::Group(group) => {
                    let opacity = if group.opacity.is_finite() {
                        group.opacity.clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    self.compile_ops(
                        &group.children,
                        (inherited_opacity * opacity).clamp(0.0, 1.0),
                    );
                }
                DrawOp::Mask(mask) => self.compile_ops(&mask.children, inherited_opacity),
            }
        }
    }

    fn compile_shape(&mut self, draw: &ShapeDraw, inherited_opacity: f32) {
        let Some(scissor) =
            DeviceClip::from_world(draw.clip, self.scene.viewport, self.width, self.height)
        else {
            return;
        };
        let opacity = if draw.opacity.is_finite() {
            (draw.opacity.clamp(0.0, 1.0) * inherited_opacity).clamp(0.0, 1.0)
        } else {
            return;
        };
        if opacity <= 0.0 {
            return;
        }
        let device = self.scene.viewport.device_matrix().concat(draw.transform);
        if !device.is_finite() {
            return;
        }
        let scale = self.scene.viewport.scale;
        let (cos, sin) = device.rotation_cos_sin();
        let stroke_gpu = draw.stroke.as_ref().and_then(|stroke| {
            if !stroke.width.is_finite() || stroke.width <= 0.0 {
                return None;
            }
            let half_width = stroke.width * scale * 0.5;
            let offset = match stroke.align {
                StrokeAlign::Center => 0.0,
                StrokeAlign::Inside => half_width,
                StrokeAlign::Outside => -half_width,
            };
            Some(StrokeGpu { half_width, offset })
        });
        if draw.stroke.is_some() && stroke_gpu.is_none() {
            return;
        }
        match &draw.shape {
            Shape::RoundedRect {
                width,
                height,
                radii,
            } => {
                if *width <= 0.0 || *height <= 0.0 {
                    return;
                }
                let center_local = Point::new(width * 0.5, height * 0.5);
                let center = device.transform_point(center_local);
                let shape_half = [width * 0.5 * scale, height * 0.5 * scale];
                let scaled_radii = [
                    radii.top_left * scale,
                    radii.top_right * scale,
                    radii.bottom_right * scale,
                    radii.bottom_left * scale,
                ];
                self.emit_primitive(PrimitiveParams {
                    scissor,
                    center,
                    shape_half,
                    cos,
                    sin,
                    radii: scaled_radii,
                    shape_kind: SHAPE_ROUNDED_RECT,
                    center_local,
                    paint: &draw.paint,
                    opacity,
                    stroke: stroke_gpu.as_ref(),
                });
            }
            Shape::Ellipse { width, height } => {
                if *width <= 0.0 || *height <= 0.0 {
                    return;
                }
                let center_local = Point::new(width * 0.5, height * 0.5);
                let center = device.transform_point(center_local);
                let shape_half = [width * 0.5 * scale, height * 0.5 * scale];
                self.emit_primitive(PrimitiveParams {
                    scissor,
                    center,
                    shape_half,
                    cos,
                    sin,
                    radii: [0.0; 4],
                    shape_kind: SHAPE_ELLIPSE,
                    center_local,
                    paint: &draw.paint,
                    opacity,
                    stroke: stroke_gpu.as_ref(),
                });
            }
            Shape::Line { x0, y0, x1, y1 } => {
                if matches!(draw.paint, PaintSpec::Image { .. }) {
                    return;
                }
                let Some(stroke) = draw.stroke.as_ref() else {
                    return;
                };
                let Some(stroke_gpu) = stroke_gpu.as_ref() else {
                    return;
                };
                let start = device.transform_point(Point::new(*x0, *y0));
                let end = device.transform_point(Point::new(*x1, *y1));
                if !start.is_finite() || !end.is_finite() {
                    return;
                }
                let center = Point::new((start.x + end.x) * 0.5, (start.y + end.y) * 0.5);
                let half = stroke_gpu.half_width.max(0.5) + 2.0;
                let quad_half = [
                    (end.x - start.x).abs() * 0.5 + half,
                    (end.y - start.y).abs() * 0.5 + half,
                ];
                let color = paint_solid_fallback(&draw.paint);
                let cap_mode = match stroke.cap {
                    StrokeCap::Butt => 0.0,
                    StrokeCap::Round => 1.0,
                    StrokeCap::Square => 2.0,
                };
                let instance = GpuInstance {
                    center_half: [center.x, center.y, quad_half[0], quad_half[1]],
                    quad_rot: [quad_half[0], quad_half[1], 1.0, 0.0],
                    radii: [0.0; 4],
                    color0: color,
                    color1: [0.0; 4],
                    grad: [
                        start.x - center.x,
                        start.y - center.y,
                        end.x - center.x,
                        end.y - center.y,
                    ],
                    params: [SHAPE_LINE, PAINT_SOLID, opacity, 0.0],
                    extra: [0.0, stroke_gpu.half_width, 0.0, cap_mode],
                    uv: [0.0; 4],
                };
                self.push_instance(
                    scissor,
                    instance,
                    BatchTextureRef::Atlas,
                    BatchSampler::Clamp,
                );
            }
            Shape::Polygon { .. } | Shape::Star { .. } | Shape::Path { .. } => {
                // Arbitrary path fills and strokes use the future vector-path/Vello pass; the GPU
                // vertical slice renders primitives and text only. Skipping avoids painting an
                // incorrect bounds rectangle.
            }
        }
    }

    /// Compiles text glyph instances.
    ///
    /// Per-run solid colors are applied when present. Text-on-path glyph rotation and inline
    /// object placeholders are rendered by the CPU backend only; the GPU backend keeps the draw's
    /// single paint and baseline orientation as a documented fallback.
    fn compile_text(&mut self, draw: &TextDraw, inherited_opacity: f32) {
        if matches!(draw.paint, PaintSpec::Image { .. }) {
            return;
        }
        let Some(scissor) =
            DeviceClip::from_world(draw.clip, self.scene.viewport, self.width, self.height)
        else {
            return;
        };
        let opacity = if draw.opacity.is_finite() {
            (draw.opacity.clamp(0.0, 1.0) * inherited_opacity).clamp(0.0, 1.0)
        } else {
            return;
        };
        if opacity <= 0.0 {
            return;
        }
        let device = self.scene.viewport.device_matrix().concat(draw.transform);
        if !device.is_finite() {
            return;
        }
        let scale = self.scene.viewport.scale;
        let (cos, sin) = device.rotation_cos_sin();
        let padding_logical = 1.0 / scale;
        for run in &draw.runs {
            let color = run.color.map_or_else(
                || paint_solid_fallback(&draw.paint),
                |color| color_array(color, 1.0),
            );
            for glyph in &run.glyphs {
                let Some(tile) = self.atlas.tile(
                    run.font,
                    glyph.glyph_id,
                    run.font_size,
                    &run.normalized_coords,
                    run.synthetic_bold,
                ) else {
                    continue;
                };
                let bounds = tile.bounds;
                let width_logical = (tile.width_px + 2) as f32 / scale;
                let height_logical = (tile.height_px + 2) as f32 / scale;
                let center_local = Point::new(
                    glyph.x + bounds.x() - padding_logical + width_logical * 0.5,
                    glyph.y + bounds.y() - padding_logical + height_logical * 0.5,
                );
                let center = device.transform_point(center_local);
                let half = [
                    (tile.width_px + 2) as f32 * 0.5,
                    (tile.height_px + 2) as f32 * 0.5,
                ];
                let instance = GpuInstance {
                    center_half: [center.x, center.y, half[0], half[1]],
                    quad_rot: [half[0], half[1], cos, sin],
                    radii: [0.0; 4],
                    color0: color,
                    color1: [0.0; 4],
                    grad: [0.0; 4],
                    params: [SHAPE_TEXTURE, PAINT_SOLID, opacity, 0.0],
                    extra: [0.0; 4],
                    uv: tile.uv,
                };
                self.push_instance(
                    scissor,
                    instance,
                    BatchTextureRef::Atlas,
                    BatchSampler::Clamp,
                );
            }
        }
    }

    fn emit_primitive(&mut self, params: PrimitiveParams<'_>) {
        let scale = self.scene.viewport.scale;
        if !scale.is_finite() || scale <= 0.0 {
            return;
        }
        let stroke_half = params.stroke.map_or(0.0, |stroke| stroke.half_width);
        let stroke_offset = params.stroke.map_or(0.0, |stroke| stroke.offset);
        let size_local = [
            params.shape_half[0] * 2.0 / scale,
            params.shape_half[1] * 2.0 / scale,
        ];
        let Some(paint) = self.paint_params(
            params.scissor,
            params.paint,
            params.center_local,
            size_local,
            scale,
        ) else {
            return;
        };
        let quad_half = if stroke_half > 0.0 {
            [
                params.shape_half[0] + stroke_half + 1.5,
                params.shape_half[1] + stroke_half + 1.5,
            ]
        } else {
            [params.shape_half[0] + 1.0, params.shape_half[1] + 1.0]
        };
        let instance = GpuInstance {
            center_half: [
                params.center.x,
                params.center.y,
                params.shape_half[0],
                params.shape_half[1],
            ],
            quad_rot: [quad_half[0], quad_half[1], params.cos, params.sin],
            radii: params.radii,
            color0: paint.color,
            color1: [0.0; 4],
            grad: paint.grad,
            params: [
                params.shape_kind,
                paint.kind,
                params.opacity,
                paint.grad_start,
            ],
            extra: [
                paint.grad_count,
                stroke_half,
                stroke_offset,
                paint.image_mode,
            ],
            uv: paint.uv,
        };
        self.push_instance(params.scissor, instance, paint.texture, paint.sampler);
    }

    fn paint_params<'a>(
        &mut self,
        scissor: DeviceClip,
        paint: &'a PaintSpec,
        center_local: Point,
        size_local: [f32; 2],
        scale: f32,
    ) -> Option<PaintParams<'a>> {
        let solid = |color: Color| PaintParams {
            kind: PAINT_SOLID,
            color: color_array(color, 1.0),
            grad: [0.0; 4],
            grad_start: 0.0,
            grad_count: 0.0,
            uv: [0.0; 4],
            image_mode: 0.0,
            texture: BatchTextureRef::Atlas,
            sampler: BatchSampler::Clamp,
        };
        match paint {
            PaintSpec::Solid(color) => Some(solid(*color)),
            PaintSpec::LinearGradient { stops, from, to } => {
                if stops.is_empty() {
                    return Some(transparent_paint());
                }
                if stops.len() == 1 {
                    return Some(solid(stops[0].color));
                }
                let (grad_start, grad_count) = self.allocate_stops(scissor, stops);
                let start = Point::new(
                    (from.x - center_local.x) * scale,
                    (from.y - center_local.y) * scale,
                );
                let end = Point::new(
                    (to.x - center_local.x) * scale,
                    (to.y - center_local.y) * scale,
                );
                Some(PaintParams {
                    kind: PAINT_LINEAR,
                    color: color_array(stops[0].color, 1.0),
                    grad: [start.x, start.y, end.x - start.x, end.y - start.y],
                    grad_start,
                    grad_count,
                    uv: [0.0; 4],
                    image_mode: 0.0,
                    texture: BatchTextureRef::Atlas,
                    sampler: BatchSampler::Clamp,
                })
            }
            PaintSpec::RadialGradient {
                stops,
                center,
                radius,
            } => {
                if stops.is_empty() || !radius.is_finite() || *radius < 0.0 {
                    return Some(transparent_paint());
                }
                if stops.len() == 1 {
                    return Some(solid(stops[0].color));
                }
                let (grad_start, grad_count) = self.allocate_stops(scissor, stops);
                let center_rel = [
                    (center.x - center_local.x) * scale,
                    (center.y - center_local.y) * scale,
                    radius * scale,
                    0.0,
                ];
                Some(PaintParams {
                    kind: PAINT_RADIAL,
                    color: color_array(stops[0].color, 1.0),
                    grad: center_rel,
                    grad_start,
                    grad_count,
                    uv: [0.0; 4],
                    image_mode: 0.0,
                    texture: BatchTextureRef::Atlas,
                    sampler: BatchSampler::Clamp,
                })
            }
            PaintSpec::Image {
                reference,
                scale_mode,
                ..
            } => {
                let image = self.scene.images.get(reference)?;
                if image.width() == 0
                    || image.height() == 0
                    || image.width() > self.max_texture_dimension
                    || image.height() > self.max_texture_dimension
                {
                    return None;
                }
                if !size_local[0].is_finite()
                    || !size_local[1].is_finite()
                    || size_local[0] <= 0.0
                    || size_local[1] <= 0.0
                {
                    return None;
                }
                let image_width = u32_to_f32(image.width());
                let image_height = u32_to_f32(image.height());
                let box_width = size_local[0];
                let box_height = size_local[1];
                let (uv, image_mode, sampler) = match scale_mode {
                    ImageScaleMode::Fill => {
                        let cover = (box_width / image_width).max(box_height / image_height);
                        let draw_width = image_width * cover;
                        let draw_height = image_height * cover;
                        let offset_x = (box_width - draw_width) * 0.5;
                        let offset_y = (box_height - draw_height) * 0.5;
                        (
                            [
                                -offset_x / draw_width,
                                -offset_y / draw_height,
                                box_width / draw_width,
                                box_height / draw_height,
                            ],
                            IMAGE_FILL,
                            BatchSampler::Clamp,
                        )
                    }
                    ImageScaleMode::Fit => {
                        let cover = (box_width / image_width).min(box_height / image_height);
                        let draw_width = image_width * cover;
                        let draw_height = image_height * cover;
                        let offset_x = (box_width - draw_width) * 0.5;
                        let offset_y = (box_height - draw_height) * 0.5;
                        (
                            [
                                -offset_x / draw_width,
                                -offset_y / draw_height,
                                box_width / draw_width,
                                box_height / draw_height,
                            ],
                            IMAGE_FIT,
                            BatchSampler::Clamp,
                        )
                    }
                    ImageScaleMode::Crop => ([0.0, 0.0, 1.0, 1.0], IMAGE_CROP, BatchSampler::Clamp),
                    ImageScaleMode::Tile => (
                        [0.0, 0.0, box_width / image_width, box_height / image_height],
                        IMAGE_TILE,
                        BatchSampler::Repeat,
                    ),
                };
                if !uv.iter().all(|value| value.is_finite()) {
                    return None;
                }
                Some(PaintParams {
                    kind: PAINT_IMAGE,
                    color: [0.0; 4],
                    grad: [0.0; 4],
                    grad_start: 0.0,
                    grad_count: 0.0,
                    uv,
                    image_mode,
                    texture: BatchTextureRef::Image(reference.as_str()),
                    sampler,
                })
            }
            PaintSpec::MeshGradient { points } => {
                let color = points
                    .first()
                    .map_or(Color::TRANSPARENT, |point| point.color);
                Some(solid(color))
            }
            PaintSpec::Shader { paint } => Some(solid(paint.fallback)),
        }
    }

    fn allocate_stops(&mut self, scissor: DeviceClip, stops: &[GradientStop]) -> (f32, f32) {
        let reduced_owned;
        let reduced: &[GradientStop] = if stops.len() > MAX_GPU_GRADIENT_STOPS {
            reduced_owned = reduce_stops(stops, MAX_GPU_GRADIENT_STOPS);
            &reduced_owned
        } else {
            stops
        };
        if reduced.is_empty() {
            return (0.0, 0.0);
        }
        self.ensure_batch(scissor, BatchTextureRef::Atlas, BatchSampler::Clamp);
        let fits = self
            .active
            .as_ref()
            .is_some_and(|batch| batch.stop_count + reduced.len() <= MAX_GPU_GRADIENT_STOPS);
        if !fits {
            self.finalize_active();
            self.start_batch(scissor, BatchTextureRef::Atlas, BatchSampler::Clamp);
        }
        let Some(active) = self.active.as_mut() else {
            return (0.0, 0.0);
        };
        let start = active.stop_count;
        for (offset, stop) in reduced.iter().enumerate() {
            let index = start + offset;
            active.globals.stop_colors[index] = color_array(stop.color, 1.0);
            active.globals.stop_positions[index] = [stop.position, 0.0, 0.0, 0.0];
        }
        active.stop_count += reduced.len();
        (usize_to_f32(start), usize_to_f32(reduced.len()))
    }

    fn ensure_batch(
        &mut self,
        scissor: DeviceClip,
        texture: BatchTextureRef<'_>,
        sampler: BatchSampler,
    ) {
        let matches = self.active.as_ref().is_some_and(|batch| {
            batch.scissor == scissor && batch.texture.matches(texture) && batch.sampler == sampler
        });
        if matches {
            return;
        }
        self.finalize_active();
        self.start_batch(scissor, texture, sampler);
    }

    fn start_batch(
        &mut self,
        scissor: DeviceClip,
        texture: BatchTextureRef<'_>,
        sampler: BatchSampler,
    ) {
        let Ok(first_instance) = u32::try_from(self.instances.len()) else {
            return;
        };
        let texture = match texture {
            BatchTextureRef::Atlas => BatchTexture::Atlas,
            BatchTextureRef::Image(reference) => BatchTexture::Image(reference.to_owned()),
        };
        self.active = Some(ActiveBatch {
            scissor,
            texture,
            sampler,
            first_instance,
            stop_count: 0,
            globals: GpuGlobals {
                viewport: [u32_to_f32(self.width), u32_to_f32(self.height), 0.0, 0.0],
                stop_colors: [[0.0; 4]; MAX_GPU_GRADIENT_STOPS],
                stop_positions: [[0.0; 4]; MAX_GPU_GRADIENT_STOPS],
            },
        });
    }

    fn finalize_active(&mut self) {
        let Some(active) = self.active.take() else {
            return;
        };
        let Ok(end) = u32::try_from(self.instances.len()) else {
            return;
        };
        if end <= active.first_instance {
            return;
        }
        self.batches.push(GpuBatch {
            scissor: active.scissor,
            texture: active.texture,
            sampler: active.sampler,
            first_instance: active.first_instance,
            instance_count: end - active.first_instance,
            globals: active.globals,
        });
    }

    fn push_instance(
        &mut self,
        scissor: DeviceClip,
        instance: GpuInstance,
        texture: BatchTextureRef<'_>,
        sampler: BatchSampler,
    ) {
        if !instance.is_finite() {
            return;
        }
        self.ensure_batch(scissor, texture, sampler);
        self.instances.push(instance);
    }

    fn finish(&mut self) {
        self.finalize_active();
    }
}

#[derive(Clone, Copy)]
struct PrimitiveParams<'a> {
    scissor: DeviceClip,
    center: Point,
    shape_half: [f32; 2],
    cos: f32,
    sin: f32,
    radii: [f32; 4],
    shape_kind: f32,
    center_local: Point,
    paint: &'a PaintSpec,
    opacity: f32,
    stroke: Option<&'a StrokeGpu>,
}

fn transparent_paint<'a>() -> PaintParams<'a> {
    PaintParams {
        kind: PAINT_SOLID,
        color: [0.0; 4],
        grad: [0.0; 4],
        grad_start: 0.0,
        grad_count: 0.0,
        uv: [0.0; 4],
        image_mode: 0.0,
        texture: BatchTextureRef::Atlas,
        sampler: BatchSampler::Clamp,
    }
}

fn color_array(color: Color, opacity: f32) -> [f32; 4] {
    let color = sanitize_color(color);
    let alpha = (color.a * opacity.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    [color.r, color.g, color.b, alpha]
}

fn paint_solid_fallback(paint: &PaintSpec) -> [f32; 4] {
    color_array(paint.representative_color(), 1.0)
}

fn reduce_stops(stops: &[GradientStop], max: usize) -> Vec<GradientStop> {
    let mut result = Vec::with_capacity(max);
    if max == 0 || stops.is_empty() {
        return result;
    }
    if max == 1 {
        result.push(stops[0]);
        return result;
    }
    let last_index = max - 1;
    for index in 0..max {
        let t = usize_to_f32(index) / usize_to_f32(last_index);
        result.push(GradientStop {
            position: t,
            color: evaluate_stops(stops, t),
        });
    }
    result
}

fn evaluate_stops(stops: &[GradientStop], t: f32) -> Color {
    let Some(first) = stops.first() else {
        return Color::TRANSPARENT;
    };
    if t <= first.position {
        return first.color;
    }
    let mut previous = *first;
    for stop in &stops[1..] {
        if t <= stop.position {
            let span = (stop.position - previous.position).max(f32::EPSILON);
            let factor = ((t - previous.position) / span).clamp(0.0, 1.0);
            return Color::new(
                previous.color.r + (stop.color.r - previous.color.r) * factor,
                previous.color.g + (stop.color.g - previous.color.g) * factor,
                previous.color.b + (stop.color.b - previous.color.b) * factor,
                previous.color.a + (stop.color.a - previous.color.a) * factor,
            );
        }
        previous = *stop;
    }
    stops.last().map_or(first.color, |stop| stop.color)
}

fn u32_to_f32(value: u32) -> f32 {
    f32::from(u16::try_from(value).unwrap_or(u16::MAX))
}

fn usize_to_f32(value: usize) -> f32 {
    f32::from(u16::try_from(value).unwrap_or(u16::MAX))
}
