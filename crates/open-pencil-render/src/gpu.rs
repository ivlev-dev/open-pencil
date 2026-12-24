//! GPU renderer on wgpu 30 with an instanced 2D pipeline.
//!
//! The renderer accepts an external `wgpu::Device`/`Queue` (for example the ones Slint exposes
//! through `slint::GraphicsAPI::WGPU30`) or creates a headless adapter with fallback. Offscreen
//! surfaces are `Rgba8Unorm` textures with `RENDER_ATTACHMENT | TEXTURE_BINDING | COPY_SRC`, which
//! `slint::Image::try_from(wgpu::Texture)` accepts directly.
//!
//! Current GPU coverage: SDF rounded rectangles and ellipses (per-corner radii, rotations, solid
//! and multi-stop linear/radial paints, fill and basic strokes), lines with cap modes, scissor
//! clipping, and glyph-atlas text. Polygon/star/vector path fills and strokes are skipped rather
//! than drawn as bounds; dash patterns, blur/shadow effects, blend modes other than source-over,
//! image textures, and P3/linear color management are deferred to the planned vector-path (Vello)
//! and effect passes.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::num::NonZeroU64;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};

use open_pencil_graph::Color;

use crate::builder::sanitize_color;
use crate::error::RenderError;
use crate::gpu_atlas::{AtlasRegion, GlyphAtlas, GlyphAtlasCache};
use crate::gpu_scene::{
    BatchSampler, BatchTexture, GpuFrameData, GpuGlobals, GpuInstance, compile_scene,
};
use crate::image::{RgbaImage, validate_dimensions};
use crate::scene::FrameScene;

const SHADER_SOURCE: &str = include_str!("gpu.wgsl");
const INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 9] = [
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 0,
        shader_location: 0,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 16,
        shader_location: 1,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 32,
        shader_location: 2,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 48,
        shader_location: 3,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 64,
        shader_location: 4,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 80,
        shader_location: 5,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 96,
        shader_location: 6,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 112,
        shader_location: 7,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 128,
        shader_location: 8,
    },
];

/// Offscreen GPU render target.
///
/// The texture is `Rgba8Unorm` with `RENDER_ATTACHMENT | TEXTURE_BINDING | COPY_SRC`; clone the
/// handle with [`GpuSurface::clone_texture`] and pass it to `slint::Image::try_from`.
#[derive(Debug)]
pub struct GpuSurface {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    width: u32,
    height: u32,
}

impl GpuSurface {
    /// Texture format used by the GPU renderer and accepted by Slint.
    pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

    /// Creates a new offscreen surface with the given pixel dimensions.
    pub fn new(device: &wgpu::Device, width: u32, height: u32) -> Result<Self, RenderError> {
        validate_dimensions(width, height)?;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("open-pencil-surface"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: Self::FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Ok(Self {
            texture,
            view,
            width,
            height,
        })
    }

    /// Recreates the surface texture at new pixel dimensions.
    pub fn resize(
        &mut self,
        device: &wgpu::Device,
        width: u32,
        height: u32,
    ) -> Result<(), RenderError> {
        if self.width == width && self.height == height {
            return Ok(());
        }
        let replacement = Self::new(device, width, height)?;
        *self = replacement;
        Ok(())
    }

    /// Surface width in pixels.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Surface height in pixels.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Pixel dimensions as `(width, height)`.
    #[must_use]
    pub const fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Borrows the underlying texture.
    #[must_use]
    pub fn texture(&self) -> &wgpu::Texture {
        &self.texture
    }

    /// Clones the texture handle for handing to `slint::Image::try_from`.
    #[must_use]
    pub fn clone_texture(&self) -> wgpu::Texture {
        self.texture.clone()
    }

    /// Borrows the default texture view.
    #[must_use]
    pub fn view(&self) -> &wgpu::TextureView {
        &self.view
    }
}

const MAX_CACHED_IMAGE_TEXTURES: usize = 64;

struct RetainedBuffer {
    buffer: wgpu::Buffer,
    size: u64,
}

/// wgpu 30 renderer for [`FrameScene`] display lists.
pub struct GpuRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    repeat_sampler: wgpu::Sampler,
    image_textures: HashMap<String, GpuImageTexture>,
    glyph_atlas: GlyphAtlasCache,
    atlas_texture: Option<AtlasTexture>,
    atlas_bind_group: Option<wgpu::BindGroup>,
    globals_buffer: Option<RetainedBuffer>,
    globals_binding_size: NonZeroU64,
    globals_stride: u32,
    globals_scratch: Vec<u8>,
    instance_buffer: Option<RetainedBuffer>,
    frame: GpuFrameData,
    readback_surface: Option<GpuSurface>,
    readback_staging: Option<RetainedBuffer>,
    instance: Option<wgpu::Instance>,
}

impl GpuRenderer {
    /// Returns whether a headless GPU adapter (hardware or fallback) is available.
    #[must_use]
    pub fn is_available() -> bool {
        let instance = create_instance();
        request_adapter_with_fallback(&instance).is_some()
    }

    /// Creates a renderer sharing an externally owned `wgpu::Device` and `wgpu::Queue`.
    ///
    /// Use this with Slint's `slint::GraphicsAPI::WGPU30 { device, queue, .. }` so canvas textures
    /// live on the same device as the UI.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Result<Self, RenderError> {
        let device = device.clone();
        let queue = queue.clone();
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("open-pencil-shape-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER_SOURCE.into()),
        });
        let globals_size = std::mem::size_of::<GpuGlobals>();
        let globals_size_u64 = u64::try_from(globals_size)
            .map_err(|_| RenderError::GpuResource("globals size overflow"))?;
        let Some(globals_binding_size) = NonZeroU64::new(globals_size_u64) else {
            return Err(RenderError::GpuResource("globals size must be non-zero"));
        };
        let alignment = u64::from(device.limits().min_uniform_buffer_offset_alignment).max(1);
        let stride_u64 = globals_size_u64
            .checked_add(alignment - 1)
            .map(|value| value / alignment * alignment)
            .ok_or(RenderError::GpuResource("globals stride overflow"))?;
        let globals_stride = u32::try_from(stride_u64)
            .map_err(|_| RenderError::GpuResource("globals stride exceeds u32"))?;
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("open-pencil-bind-group-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: Some(globals_binding_size),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("open-pencil-pipeline-layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let instance_stride = u64::try_from(std::mem::size_of::<GpuInstance>()).unwrap_or(0);
        let vertex_layout = wgpu::VertexBufferLayout {
            array_stride: instance_stride,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &INSTANCE_ATTRIBUTES,
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("open-pencil-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(vertex_layout)],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: GpuSurface::FORMAT,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("open-pencil-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let repeat_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("open-pencil-repeat-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            ..Default::default()
        });
        let error = block_on(scope.pop());
        if let Some(error) = error {
            return Err(RenderError::GpuRequest(error.to_string()));
        }
        Ok(Self {
            device,
            queue,
            pipeline,
            bind_group_layout,
            sampler,
            repeat_sampler,
            image_textures: HashMap::new(),
            glyph_atlas: GlyphAtlasCache::default(),
            atlas_texture: None,
            atlas_bind_group: None,
            globals_buffer: None,
            globals_binding_size,
            globals_stride,
            globals_scratch: Vec::new(),
            instance_buffer: None,
            frame: GpuFrameData::default(),
            readback_surface: None,
            readback_staging: None,
            instance: None,
        })
    }

    /// Creates a headless renderer by requesting a GPU adapter with software fallback.
    ///
    /// Returns [`RenderError::NoAdapter`] when no adapter is available; never panics.
    pub fn new_headless() -> Result<Self, RenderError> {
        let instance = create_instance();
        let adapter = request_adapter_with_fallback(&instance).ok_or(RenderError::NoAdapter)?;
        let descriptor = wgpu::DeviceDescriptor {
            label: Some("open-pencil-render"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::default(),
            trace: wgpu::Trace::Off,
        };
        let (device, queue) = block_on(adapter.request_device(&descriptor))
            .map_err(|error| RenderError::GpuRequest(error.to_string()))?;
        let mut renderer = Self::new(&device, &queue)?;
        renderer.instance = Some(instance);
        Ok(renderer)
    }

    /// Borrows the device used by the renderer.
    #[must_use]
    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// Borrows the queue used by the renderer.
    #[must_use]
    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    /// Renders `scene` into an offscreen [`GpuSurface`].
    pub fn render_to_surface(
        &mut self,
        scene: &FrameScene,
        surface: &GpuSurface,
    ) -> Result<(), RenderError> {
        self.render_to_view(scene, surface.view(), surface.width(), surface.height())
    }

    /// Renders `scene` into an externally owned `Rgba8Unorm` texture.
    pub fn render_to_texture(
        &mut self,
        scene: &FrameScene,
        texture: &wgpu::Texture,
    ) -> Result<(), RenderError> {
        if texture.format() != GpuSurface::FORMAT {
            return Err(RenderError::GpuResource(
                "target texture must have Rgba8Unorm format",
            ));
        }
        let size = texture.size();
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.render_to_view(scene, &view, size.width, size.height)
    }

    /// Renders `scene` into a texture view whose format is `Rgba8Unorm`.
    pub fn render_to_view(
        &mut self,
        scene: &FrameScene,
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Result<(), RenderError> {
        let (expected_width, expected_height) = scene.pixel_size()?;
        if width != expected_width || height != expected_height {
            return Err(RenderError::SizeMismatch {
                expected_width,
                expected_height,
                actual_width: width,
                actual_height: height,
            });
        }
        let max_texture_dimension = self.device.limits().max_texture_dimension_2d;
        self.glyph_atlas.prepare(scene);
        {
            let atlas = self.glyph_atlas.atlas();
            compile_scene(scene, max_texture_dimension, atlas, &mut self.frame)?;
        }
        if !self.frame.batches.is_empty() {
            if self.write_globals()? {
                self.rebuild_bind_groups();
            }
            self.ensure_atlas_texture()?;
            self.ensure_image_textures(scene, max_texture_dimension);
            if !self.frame.instances.is_empty() {
                self.write_instances()?;
            }
        }
        let clear = clear_color(scene.background);
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("open-pencil-frame"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("open-pencil-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            if let Some(instance_buffer) = self
                .instance_buffer
                .as_ref()
                .map(|instance_buffer| &instance_buffer.buffer)
            {
                pass.set_pipeline(&self.pipeline);
                pass.set_vertex_buffer(0, instance_buffer.slice(..));
                for (index, batch) in self.frame.batches.iter().enumerate() {
                    let bind_group = match &batch.texture {
                        BatchTexture::Atlas => self.atlas_bind_group.as_ref(),
                        BatchTexture::Image(key) => {
                            self.image_textures
                                .get(key)
                                .map(|texture| match batch.sampler {
                                    BatchSampler::Clamp => &texture.bind_group_clamp,
                                    BatchSampler::Repeat => &texture.bind_group_repeat,
                                })
                        }
                    };
                    let Some(bind_group) = bind_group else {
                        continue;
                    };
                    let Ok(index_u32) = u32::try_from(index) else {
                        continue;
                    };
                    let Some(offset) = index_u32.checked_mul(self.globals_stride) else {
                        continue;
                    };
                    pass.set_bind_group(0, bind_group, &[offset]);
                    pass.set_scissor_rect(
                        batch.scissor.x,
                        batch.scissor.y,
                        batch.scissor.width,
                        batch.scissor.height,
                    );
                    pass.draw(
                        0..6,
                        batch.first_instance
                            ..batch.first_instance.saturating_add(batch.instance_count),
                    );
                }
            }
        }
        self.queue.submit(Some(encoder.finish()));
        Ok(())
    }

    fn rebuild_bind_groups(&mut self) {
        self.atlas_bind_group = None;
        let Some(globals) = self.globals_buffer.as_ref().map(|buffer| &buffer.buffer) else {
            return;
        };
        let globals_size = self.globals_binding_size;
        for texture in self.image_textures.values_mut() {
            texture.bind_group_clamp = create_texture_bind_group(
                &self.device,
                &self.bind_group_layout,
                globals,
                globals_size,
                &self.sampler,
                &texture.view,
            );
            texture.bind_group_repeat = create_texture_bind_group(
                &self.device,
                &self.bind_group_layout,
                globals,
                globals_size,
                &self.repeat_sampler,
                &texture.view,
            );
        }
    }

    fn ensure_atlas_texture(&mut self) -> Result<(), RenderError> {
        let (needs_full, dirty, needs_recreate) = {
            let atlas = self.glyph_atlas.atlas();
            let needs_recreate = self.atlas_texture.as_ref().is_none_or(|target| {
                let extent = target.texture.size();
                extent.width != atlas.width || extent.height != atlas.height
            });
            (
                atlas.needs_full_upload(),
                atlas.dirty_region(),
                needs_recreate,
            )
        };
        if needs_recreate {
            let atlas = self.glyph_atlas.atlas();
            let texture = create_atlas_texture(&self.device, &self.queue, atlas);
            self.atlas_texture = Some(texture);
            self.atlas_bind_group = None;
            self.glyph_atlas.atlas_mut().mark_uploaded();
        } else if needs_full {
            let atlas = self.glyph_atlas.atlas();
            if let Some(target) = self.atlas_texture.as_ref() {
                write_atlas_full(&self.queue, &target.texture, atlas);
            }
            self.glyph_atlas.atlas_mut().mark_uploaded();
        } else if let Some(region) = dirty {
            let atlas = self.glyph_atlas.atlas();
            if let Some(target) = self.atlas_texture.as_ref() {
                write_atlas_region(&self.queue, &target.texture, atlas, region)?;
            }
            self.glyph_atlas.atlas_mut().mark_uploaded();
        }
        if self.atlas_bind_group.is_none() {
            let Some(target) = self.atlas_texture.as_ref() else {
                return Err(RenderError::GpuResource("missing glyph atlas texture"));
            };
            let Some(globals) = self.globals_buffer.as_ref().map(|buffer| &buffer.buffer) else {
                return Err(RenderError::GpuResource("missing globals buffer"));
            };
            let bind_group = create_texture_bind_group(
                &self.device,
                &self.bind_group_layout,
                globals,
                self.globals_binding_size,
                &self.sampler,
                &target.view,
            );
            self.atlas_bind_group = Some(bind_group);
        }
        Ok(())
    }

    fn ensure_image_textures(&mut self, scene: &FrameScene, max_texture_dimension: u32) {
        let Some(globals) = self.globals_buffer.as_ref().map(|buffer| &buffer.buffer) else {
            return;
        };
        for batch in &self.frame.batches {
            let BatchTexture::Image(key) = &batch.texture else {
                continue;
            };
            let Some(image) = scene.images.get(key) else {
                continue;
            };
            let mut replace = true;
            if let Some(existing) = self.image_textures.get_mut(key) {
                if Arc::ptr_eq(&existing.image, image) {
                    continue;
                }
                let extent = existing.texture.size();
                if extent.width == image.width() && extent.height == image.height() {
                    write_image_pixels(&self.queue, &existing.texture, image);
                    existing.image = Arc::clone(image);
                    replace = false;
                }
            }
            if replace
                && let Some(texture) = create_image_texture(
                    &self.device,
                    &self.queue,
                    &self.bind_group_layout,
                    globals,
                    self.globals_binding_size,
                    &self.sampler,
                    &self.repeat_sampler,
                    image,
                    max_texture_dimension,
                )
            {
                self.image_textures.insert(key.clone(), texture);
            }
        }
        if self.image_textures.len() > MAX_CACHED_IMAGE_TEXTURES {
            let used: HashSet<&str> = self
                .frame
                .batches
                .iter()
                .filter_map(|batch| match &batch.texture {
                    BatchTexture::Image(key) => Some(key.as_str()),
                    BatchTexture::Atlas => None,
                })
                .collect();
            self.image_textures
                .retain(|key, _| used.contains(key.as_str()));
        }
    }

    fn write_globals(&mut self) -> Result<bool, RenderError> {
        let stride = u64::from(self.globals_stride);
        let total = u64::try_from(self.frame.batches.len())
            .ok()
            .and_then(|count| count.checked_mul(stride))
            .ok_or(RenderError::GpuResource("globals buffer size overflow"))?;
        let needs_new = self
            .globals_buffer
            .as_ref()
            .is_none_or(|buffer| buffer.size < total);
        if needs_new {
            let capacity = buffer_capacity(total);
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("open-pencil-globals"),
                size: capacity,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.globals_buffer = Some(RetainedBuffer {
                buffer,
                size: capacity,
            });
        }
        let total_usize = usize::try_from(total)
            .map_err(|_| RenderError::GpuResource("globals buffer size exceeds usize"))?;
        if self.globals_scratch.len() < total_usize {
            self.globals_scratch.resize(total_usize, 0);
        }
        let stride_usize = usize::try_from(self.globals_stride)
            .map_err(|_| RenderError::GpuResource("globals stride exceeds usize"))?;
        for (index, batch) in self.frame.batches.iter().enumerate() {
            let offset = index
                .checked_mul(stride_usize)
                .ok_or(RenderError::GpuResource("globals offset overflow"))?;
            let bytes = bytemuck::bytes_of(&batch.globals);
            let end = offset
                .checked_add(bytes.len())
                .ok_or(RenderError::GpuResource("globals offset overflow"))?;
            let target = self
                .globals_scratch
                .get_mut(offset..end)
                .ok_or(RenderError::GpuResource("globals scratch out of bounds"))?;
            target.copy_from_slice(bytes);
        }
        let Some(buffer) = self.globals_buffer.as_ref() else {
            return Err(RenderError::GpuResource("missing globals buffer"));
        };
        self.queue
            .write_buffer(&buffer.buffer, 0, &self.globals_scratch[..total_usize]);
        Ok(needs_new)
    }

    fn write_instances(&mut self) -> Result<(), RenderError> {
        let bytes = bytemuck::cast_slice(self.frame.instances.as_slice());
        if bytes.is_empty() {
            return Ok(());
        }
        let required = u64::try_from(bytes.len())
            .map_err(|_| RenderError::GpuResource("instance buffer size overflow"))?;
        let needs_new = self
            .instance_buffer
            .as_ref()
            .is_none_or(|buffer| buffer.size < required);
        if needs_new {
            let capacity = buffer_capacity(required);
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("open-pencil-instances"),
                size: capacity,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.instance_buffer = Some(RetainedBuffer {
                buffer,
                size: capacity,
            });
        }
        let Some(buffer) = self.instance_buffer.as_ref() else {
            return Err(RenderError::GpuResource("missing instance buffer"));
        };
        self.queue.write_buffer(&buffer.buffer, 0, bytes);
        Ok(())
    }

    /// Renders `scene` and reads the result back as an RGBA8 image.
    ///
    /// This blocks until the GPU copy and buffer mapping complete; use it for export, tests, and
    /// headless rendering, not on the interactive UI path.
    pub fn render_to_rgba(&mut self, scene: &FrameScene) -> Result<RgbaImage, RenderError> {
        let (width, height) = scene.pixel_size()?;
        let mut surface = match self.readback_surface.take() {
            Some(surface) => surface,
            None => GpuSurface::new(&self.device, width, height)?,
        };
        if surface.size() != (width, height) {
            surface.resize(&self.device, width, height)?;
        }
        let render_result = self.render_to_surface(scene, &surface);
        let texture = render_result
            .as_ref()
            .ok()
            .map(|()| surface.clone_texture());
        self.readback_surface = Some(surface);
        render_result?;
        let texture = texture.ok_or(RenderError::GpuResource(
            "readback texture was not rendered",
        ))?;
        let row_bytes = usize::try_from(width)
            .ok()
            .and_then(|width| width.checked_mul(4))
            .ok_or(RenderError::GpuResource("row size overflow"))?;
        let alignment = usize::try_from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            .map_err(|_| RenderError::GpuResource("row alignment overflow"))?;
        let padded_row_bytes = row_bytes
            .div_ceil(alignment)
            .checked_mul(alignment)
            .ok_or(RenderError::GpuResource("padded row size overflow"))?;
        let height_usize =
            usize::try_from(height).map_err(|_| RenderError::GpuResource("height overflow"))?;
        let buffer_size = padded_row_bytes
            .checked_mul(height_usize)
            .and_then(|size| u64::try_from(size).ok())
            .ok_or(RenderError::GpuResource("staging buffer size overflow"))?;
        let (staging, staging_size) = match self.readback_staging.take() {
            Some(staging) if staging.size >= buffer_size => {
                let size = staging.size;
                (staging.buffer, size)
            }
            _ => {
                let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("open-pencil-readback"),
                    size: buffer_size,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                (buffer, buffer_size)
            }
        };
        let padded_u32 = u32::try_from(padded_row_bytes)
            .map_err(|_| RenderError::GpuResource("padded row exceeds u32"))?;
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("open-pencil-readback"),
            });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_u32),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));
        let (sender, receiver) = std::sync::mpsc::channel();
        staging.map_async(wgpu::MapMode::Read, .., move |result| {
            let _ = sender.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| RenderError::Readback(error.to_string()))?;
        receiver
            .recv()
            .map_err(|error| RenderError::Readback(error.to_string()))?
            .map_err(|error| RenderError::Readback(error.to_string()))?;
        let pixels = {
            let mapped = staging
                .slice(..)
                .get_mapped_range()
                .map_err(|error| RenderError::Readback(error.to_string()))?;
            let mut pixels = vec![0_u8; row_bytes.saturating_mul(height_usize)];
            if padded_row_bytes == row_bytes {
                let len = pixels.len();
                let source = mapped
                    .get(..len)
                    .ok_or(RenderError::GpuResource("readback out of bounds"))?;
                pixels.copy_from_slice(source);
            } else {
                for y in 0..height_usize {
                    let source_start = y
                        .checked_mul(padded_row_bytes)
                        .ok_or(RenderError::GpuResource("readback row offset overflow"))?;
                    let target_start = y
                        .checked_mul(row_bytes)
                        .ok_or(RenderError::GpuResource("readback pixel offset overflow"))?;
                    let source = mapped
                        .get(source_start..source_start.saturating_add(row_bytes))
                        .ok_or(RenderError::GpuResource("readback out of bounds"))?;
                    let target = pixels
                        .get_mut(target_start..target_start.saturating_add(row_bytes))
                        .ok_or(RenderError::GpuResource("readback out of bounds"))?;
                    target.copy_from_slice(source);
                }
            }
            pixels
        };
        staging.unmap();
        self.readback_staging = Some(RetainedBuffer {
            buffer: staging,
            size: staging_size,
        });
        RgbaImage::from_pixels(width, height, pixels)
    }
}

impl std::fmt::Debug for GpuRenderer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GpuRenderer")
            .field("adapter", &self.device.adapter_info())
            .finish_non_exhaustive()
    }
}

struct AtlasTexture {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

struct GpuImageTexture {
    image: Arc<RgbaImage>,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    bind_group_clamp: wgpu::BindGroup,
    bind_group_repeat: wgpu::BindGroup,
}

fn create_texture_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    globals: &wgpu::Buffer,
    globals_size: NonZeroU64,
    sampler: &wgpu::Sampler,
    view: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("open-pencil-bind-group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: globals,
                    offset: 0,
                    size: Some(globals_size),
                }),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(view),
            },
        ],
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "image texture creation takes the device, layout, globals buffer, and samplers"
)]
fn create_image_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    globals: &wgpu::Buffer,
    globals_size: NonZeroU64,
    sampler: &wgpu::Sampler,
    repeat_sampler: &wgpu::Sampler,
    image: &Arc<RgbaImage>,
    max_texture_dimension: u32,
) -> Option<GpuImageTexture> {
    let width = image.width();
    let height = image.height();
    if width == 0
        || height == 0
        || width > max_texture_dimension
        || height > max_texture_dimension
        || validate_dimensions(width, height).is_err()
    {
        return None;
    }
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("open-pencil-image"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    write_image_pixels(queue, &texture, image);
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let bind_group_clamp =
        create_texture_bind_group(device, layout, globals, globals_size, sampler, &view);
    let bind_group_repeat =
        create_texture_bind_group(device, layout, globals, globals_size, repeat_sampler, &view);
    Some(GpuImageTexture {
        image: Arc::clone(image),
        texture,
        view,
        bind_group_clamp,
        bind_group_repeat,
    })
}

fn write_image_pixels(queue: &wgpu::Queue, texture: &wgpu::Texture, image: &RgbaImage) {
    let width = image.width();
    let height = image.height();
    queue.write_texture(
        texture.as_image_copy(),
        image.pixels(),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width.saturating_mul(4)),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}

fn create_atlas_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    atlas: &GlyphAtlas,
) -> AtlasTexture {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("open-pencil-glyph-atlas"),
        size: wgpu::Extent3d {
            width: atlas.width,
            height: atlas.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    write_atlas_full(queue, &texture, atlas);
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    AtlasTexture { texture, view }
}

fn write_atlas_full(queue: &wgpu::Queue, texture: &wgpu::Texture, atlas: &GlyphAtlas) {
    queue.write_texture(
        texture.as_image_copy(),
        &atlas.pixels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(atlas.width.saturating_mul(4)),
            rows_per_image: Some(atlas.height),
        },
        wgpu::Extent3d {
            width: atlas.width,
            height: atlas.height,
            depth_or_array_layers: 1,
        },
    );
}

fn write_atlas_region(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    atlas: &GlyphAtlas,
    region: AtlasRegion,
) -> Result<(), RenderError> {
    let width = usize::try_from(atlas.width)
        .map_err(|_| RenderError::GpuResource("atlas width exceeds usize"))?;
    let x =
        usize::try_from(region.x).map_err(|_| RenderError::GpuResource("atlas x exceeds usize"))?;
    let y =
        usize::try_from(region.y).map_err(|_| RenderError::GpuResource("atlas y exceeds usize"))?;
    let start = y
        .checked_mul(width)
        .and_then(|row| row.checked_add(x))
        .and_then(|pixel| pixel.checked_mul(4))
        .ok_or(RenderError::GpuResource("atlas region offset overflow"))?;
    let data = atlas
        .pixels
        .get(start..)
        .ok_or(RenderError::GpuResource("atlas region out of bounds"))?;
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: region.x,
                y: region.y,
                z: 0,
            },
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(atlas.width.saturating_mul(4)),
            rows_per_image: Some(region.height),
        },
        wgpu::Extent3d {
            width: region.width,
            height: region.height,
            depth_or_array_layers: 1,
        },
    );
    Ok(())
}

fn buffer_capacity(required: u64) -> u64 {
    required.checked_next_power_of_two().unwrap_or(required)
}

fn clear_color(color: Color) -> wgpu::Color {
    let color = sanitize_color(color);
    wgpu::Color {
        r: f64::from(color.r),
        g: f64::from(color.g),
        b: f64::from(color.b),
        a: f64::from(color.a),
    }
}

fn create_instance() -> wgpu::Instance {
    wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle())
}

fn request_adapter_with_fallback(instance: &wgpu::Instance) -> Option<wgpu::Adapter> {
    let primary = wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: None,
        apply_limit_buckets: false,
    };
    if let Ok(adapter) = block_on(instance.request_adapter(&primary)) {
        return Some(adapter);
    }
    let fallback = wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        force_fallback_adapter: true,
        compatible_surface: None,
        apply_limit_buckets: false,
    };
    block_on(instance.request_adapter(&fallback)).ok()
}

struct ThreadWaker(Thread);

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut context = Context::from_waker(&waker);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => thread::park(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use open_pencil_graph::{BlendMode, Color, CornerRadii, Rect};

    use crate::geometry::{Affine2D, Viewport};
    use crate::scene::{DrawOp, FrameScene, PaintSpec, Shape, ShapeDraw};

    fn rectangle_op(clip: Option<Rect>) -> DrawOp {
        DrawOp::Shape(ShapeDraw {
            node: None,
            transform: Affine2D::IDENTITY,
            clip,
            clip_polygons: Vec::new(),
            opacity: 1.0,
            layer_opacity: 1.0,
            blend_mode: BlendMode::Normal,
            shape: Shape::RoundedRect {
                width: 20.0,
                height: 30.0,
                radii: CornerRadii::uniform(4.0),
            },
            paint: PaintSpec::Solid(Color::BLACK),
            stroke: None,
            effects: Vec::new(),
        })
    }

    fn shape_scene(clips: &[Option<Rect>]) -> FrameScene {
        let mut scene = FrameScene::new(Viewport::from_origin(100.0, 80.0, 1.0), Color::WHITE);
        scene.ops = clips.iter().map(|clip| rectangle_op(*clip)).collect();
        scene
    }

    #[test]
    fn buffer_capacity_rounds_up_without_overflow() {
        assert_eq!(buffer_capacity(1), 1);
        assert_eq!(buffer_capacity(144), 256);
        assert_eq!(buffer_capacity(1040), 2048);
        assert_eq!(buffer_capacity(u64::MAX), u64::MAX);
    }

    #[test]
    fn compile_scene_batches_consecutive_shapes_and_reuses_output_vectors() {
        let cache = GlyphAtlasCache::default();
        let mut output = GpuFrameData::default();
        let clip = Some(Rect::new(0.0, 0.0, 60.0, 80.0));
        let first = shape_scene(&[None, None, clip, None]);
        compile_scene(&first, 4096, cache.atlas(), &mut output).unwrap();
        assert_eq!(output.instances.len(), 4);
        assert_eq!(output.batches.len(), 3);
        assert_eq!(output.batches[0].first_instance, 0);
        assert_eq!(output.batches[0].instance_count, 2);
        assert_eq!(output.batches[1].first_instance, 2);
        assert_eq!(output.batches[1].instance_count, 1);
        assert_eq!(output.batches[2].first_instance, 3);
        assert_eq!(output.batches[2].instance_count, 1);
        assert!(output.batches[0].globals.viewport[0].abs() > 0.0);

        let instances_ptr = output.instances.as_ptr();
        let instances_capacity = output.instances.capacity();
        let batches_capacity = output.batches.capacity();
        let second = shape_scene(&[None]);
        compile_scene(&second, 4096, cache.atlas(), &mut output).unwrap();
        assert_eq!(output.instances.len(), 1);
        assert_eq!(output.batches.len(), 1);
        assert_eq!(output.instances.as_ptr(), instances_ptr);
        assert_eq!(output.instances.capacity(), instances_capacity);
        assert!(output.batches.capacity() >= batches_capacity);
    }
}
