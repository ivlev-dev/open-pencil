//! Renderer for the OpenPencil design editor.
//!
//! The crate builds a backend-neutral display list ([`FrameScene`]) from a document page and
//! executes it through one of two backends:
//!
//! - [`CpuRenderer`] / [`render_cpu`]: a deterministic `tiny-skia` rasterizer for headless builds,
//!   CI, golden tests, and export.
//! - [`GpuRenderer`]: a `wgpu` 30 instanced 2D pipeline (SDF rounded rectangles and ellipses,
//!   solid/linear/radial paints, scissor clipping, glyph-atlas text) that accepts a shared
//!   device/queue from Slint or creates a headless adapter as a fallback.
//!
//! # Public API
//!
//! - CPU: [`render_cpu`], [`render_cpu_with_engine`], [`CpuRenderer`], and [`RgbaImage`] with
//!   PNG encoding ([`RgbaImage::to_png`], [`RgbaImage::save_png`]).
//! - Display list: [`SceneBuilder`], [`FrameScene`], [`Viewport`], [`DrawOp`], [`Shape`], and
//!   [`PaintSpec`].
//! - GPU: [`GpuRenderer::new`] (shared Slint device/queue), [`GpuRenderer::new_headless`],
//!   [`GpuRenderer::is_available`], [`GpuRenderer::render_to_surface`],
//!   [`GpuRenderer::render_to_texture`], [`GpuRenderer::render_to_rgba`], and [`GpuSurface`].
//!
//! # Slint integration
//!
//! Create the renderer with `GpuRenderer::new(&device, &queue)` from
//! `slint::GraphicsAPI::WGPU30`, render into a [`GpuSurface`], and pass
//! `surface.clone_texture()` to `slint::Image::try_from`. Surfaces are `Rgba8Unorm` textures with
//! `RENDER_ATTACHMENT | TEXTURE_BINDING | COPY_SRC`; resize the surface and re-import the texture
//! on size or DPI changes. Rendering submits to the shared queue, so Slint samples the updated
//! texture in the same frame order.
//!
//! # Current scope and known limits
//!
//! The CPU backend covers solid/linear/radial fills, corner radii, rotation, opacity, clipping,
//! strokes (cap/join/width/dash), polygon/star/line/ellipse/vector-bounds geometry, image paints
//! with fill/fit/crop/tile placement, and solid/gradient text with glyph outlines from `skrifa`.
//! The GPU backend renders rounded rectangles, ellipses, lines, solid/linear/radial/image paints,
//! basic strokes, scissor clips, and glyph-atlas text; polygon/star/vector paths are deferred to a
//! future Vello/path pass and are skipped on the GPU. Both backends currently use the sRGB fast
//! path ([`ColorSpace::Srgb`]) and source-over blending only. Group/frame opacity multiplies into
//! children instead of isolating an offscreen layer, rotated clips are approximated by their
//! axis-aligned bounds, and effects (blur/shadow/glass), non-normal blend modes, masks, P3/linear
//! color management, and `SkSL` shaders remain extension points.
#![forbid(unsafe_code)]

mod builder;
mod color;
mod cpu;
mod error;
mod geometry;
mod glyph;
mod gpu;
mod gpu_atlas;
mod gpu_scene;
mod image;
mod scene;

pub use builder::{
    DEFAULT_POLYGON_SIDES, DEFAULT_STAR_INNER_RATIO, DEFAULT_STAR_POINTS, MAX_TRAVERSAL_DEPTH,
    SceneBuilder, paint_spec_from_paint,
};
pub use color::ColorSpace;
pub use cpu::{
    CpuRenderer, render_cpu, render_cpu_with_engine, render_node_cpu, render_node_cpu_with_engine,
    render_scene_cpu,
};
pub use error::RenderError;
pub use geometry::{Affine2D, DeviceClip, Viewport, intersect_rects, transformed_bounds};
pub use glyph::{
    GlyphPathCache, GlyphPathKey, font_key_from_resource, glyph_pixel_size, outline_glyph_path,
    rasterize_glyph, synthetic_bold_width,
};
pub use gpu::{GpuRenderer, GpuSurface};
pub use image::{MAX_IMAGE_DIMENSION, MAX_IMAGE_PIXELS, RgbaImage};
pub use scene::{
    DrawOp, FontKey, FrameScene, GlyphPlacement, PaintSpec, Shape, ShapeDraw, StrokeStyle,
    TextDraw, TextRun,
};
