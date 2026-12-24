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
//! The CPU backend covers solid/linear/radial/image fills, corner radii, rotation, opacity,
//! axis-aligned and rotated polygon clipping, strokes (cap/join/width/dash),
//! polygon/star/line/ellipse/vector-path geometry with winding and even-odd fill rules,
//! solid/gradient text with glyph outlines from `skrifa`, all graph blend modes through
//! `tiny-skia`, sibling mask runs (alpha, vector outline, and luminance), isolated opacity/blend
//! groups rendered to offscreen pixmaps, drop/inner shadows, layer blur, and background blur on
//! shaped draws. Image paints decode PNG/JPEG/WebP from data URLs, base64, file paths, or
//! document assets, support `Fill`/`Fit`/`Crop`/`Tile` scale modes and color adjustments, and
//! fall back to a neutral placeholder when an image is missing or malformed. The GPU backend
//! renders rounded rectangles, ellipses, lines, solid/linear/radial/image paints, basic strokes,
//! scissor clips, and glyph-atlas text; polygon/star/vector paths are deferred to a future
//! Vello/path pass and are skipped on the GPU, which also ignores effects, blend modes, masks,
//! rotated clip polygons, image adjustments, and group isolation. Both backends use the sRGB fast
//! path ([`ColorSpace::Srgb`]). Layer blur on a group is still applied per draw rather than across
//! the isolated layer, rounded clip corners are approximated by the clip polygon, vector masks
//! ignore paint opacity only on the mask root, and P3/linear color management and `SkSL` shaders
//! remain extension points.
#![deny(unsafe_code)]

mod builder;
mod color;
mod cpu;
mod custom_paint;
mod effects;
mod error;
mod geometry;
mod glyph;
mod gpu;
mod gpu_atlas;
mod gpu_scene;
mod image;
mod path;
mod scene;
mod shader;
#[cfg_attr(
    target_arch = "x86_64",
    expect(
        unsafe_code,
        clippy::undocumented_unsafe_blocks,
        reason = "SIMD kernels use runtime-detected x86_64 target features behind bounds-checked slices"
    )
)]
mod simd;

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
pub use image::{
    DecodedImage, MAX_IMAGE_BYTES, MAX_IMAGE_DIMENSION, MAX_IMAGE_PIXELS, RgbaImage,
    decode_image_bytes, decode_image_data_url, decode_image_path, decode_image_ref,
};
pub use scene::{
    ClipPolygon, DrawOp, FillRule, FontKey, FrameScene, GlyphPlacement, GroupDraw, MaskDraw,
    PaintSpec, PathSegment, Shape, ShapeDraw, StrokeStyle, TextDraw, TextRun,
};
