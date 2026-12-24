//! Canvas rendering engine (shared GPU device with Slint, CPU fallback) and hit testing.

use open_pencil_graph::{Color, Document, NodeId, Point, Rect};
use open_pencil_render::{CpuRenderer, RenderError, RgbaImage, Viewport};
#[cfg(feature = "wgpu")]
use open_pencil_render::{GpuRenderer, GpuSurface};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

/// Default logical canvas size used before Slint reports the `CanvasView` bounds.
pub const DEFAULT_CANVAS_WIDTH: f32 = 800.0;
/// Default logical canvas size used before Slint reports the `CanvasView` bounds.
pub const DEFAULT_CANVAS_HEIGHT: f32 = 600.0;
/// Maximum render target dimension in pixels; larger requests are clamped.
pub const MAX_CANVAS_PIXELS: u32 = 4096;
/// Logical padding used when fitting page content into the canvas.
pub const FIT_PADDING: f32 = 32.0;

/// Which backend produced the last canvas frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasBackend {
    /// Shared Slint wgpu device/queue.
    Gpu,
    /// Tiny-skia CPU rasterizer.
    Cpu,
}

/// A rendered canvas frame ready to be assigned to `AppState.canvas-image`.
#[derive(Debug, Clone)]
pub struct CanvasFrame {
    /// Slint image referencing either the GPU texture or the CPU pixel buffer.
    pub image: Image,
    /// Pixel dimensions of the image.
    pub width: u32,
    /// Pixel dimensions of the image.
    pub height: u32,
    /// Backend that produced this frame.
    pub backend: CanvasBackend,
}

/// Raw rendered pixels or texture that can cross from the render thread to the UI thread.
pub enum RawCanvasData {
    /// Premultiplied RGBA8 pixels in row-major order.
    Cpu(Vec<u8>),
    /// Shared wgpu texture imported into Slint on the UI thread.
    #[cfg(feature = "wgpu")]
    Gpu(slint::wgpu_30::wgpu::Texture),
}

/// A backend-neutral rendered canvas frame.
pub struct RawCanvasFrame {
    /// Pixel dimensions of the image.
    pub width: u32,
    /// Pixel dimensions of the image.
    pub height: u32,
    /// Backend that produced this frame.
    pub backend: CanvasBackend,
    /// Raw pixel buffer or texture handle.
    pub data: RawCanvasData,
}

impl RawCanvasFrame {
    /// Converts the raw frame into a Slint image on the UI thread.
    pub fn into_slint_image(self) -> Result<Image, RenderError> {
        match self.data {
            RawCanvasData::Cpu(pixels) => {
                let expected = usize::try_from(self.width)
                    .ok()
                    .and_then(|width| {
                        usize::try_from(self.height)
                            .ok()
                            .and_then(|height| width.checked_mul(height))
                    })
                    .and_then(|count| count.checked_mul(4))
                    .unwrap_or(0);
                if expected == 0 || pixels.len() != expected {
                    return Err(RenderError::InvalidImage {
                        width: self.width,
                        height: self.height,
                        reason: "rendered pixel buffer has an unexpected length",
                    });
                }
                let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                    &pixels,
                    self.width,
                    self.height,
                );
                Ok(Image::from_rgba8(buffer))
            }
            #[cfg(feature = "wgpu")]
            RawCanvasData::Gpu(texture) => Image::try_from(texture).map_err(|_| {
                RenderError::GpuResource("could not import the rendered texture into Slint")
            }),
        }
    }
}

/// CPU/GPU canvas renderer. Created on the UI thread; the GPU path is installed from Slint's
/// rendering notifier once the shared device/queue are available.
pub struct CanvasEngine {
    cpu: CpuRenderer,
    logical_width: f32,
    logical_height: f32,
    pixel_scale: f32,
    #[cfg(feature = "wgpu")]
    gpu: Option<GpuState>,
}

#[cfg(feature = "wgpu")]
struct GpuState {
    renderer: GpuRenderer,
    targets: Vec<GpuTarget>,
    failed: bool,
}

#[cfg(feature = "wgpu")]
struct GpuTarget {
    surface: GpuSurface,
}

impl Default for CanvasEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl CanvasEngine {
    /// Creates a CPU-ready canvas engine.
    #[must_use]
    pub fn new() -> Self {
        Self {
            cpu: CpuRenderer::new(),
            logical_width: DEFAULT_CANVAS_WIDTH,
            logical_height: DEFAULT_CANVAS_HEIGHT,
            pixel_scale: 1.0,
            #[cfg(feature = "wgpu")]
            gpu: None,
        }
    }

    /// Updates the logical canvas size and device pixel scale from Slint.
    pub fn set_viewport_size(&mut self, width: f32, height: f32, pixel_scale: f32) {
        let mut changed = false;
        if width.is_finite() && width > 0.0 {
            let value = width.clamp(1.0, 16_384.0);
            changed |= value != self.logical_width;
            self.logical_width = value;
        }
        if height.is_finite() && height > 0.0 {
            let value = height.clamp(1.0, 16_384.0);
            changed |= value != self.logical_height;
            self.logical_height = value;
        }
        if pixel_scale.is_finite() && pixel_scale > 0.0 {
            let value = pixel_scale.clamp(0.25, 4.0);
            changed |= value != self.pixel_scale;
            self.pixel_scale = value;
        }
        if changed {
            #[cfg(feature = "wgpu")]
            if let Some(state) = self.gpu.as_mut() {
                state.failed = false;
            }
        }
    }

    /// Logical canvas size currently used for viewport calculations.
    #[must_use]
    pub const fn logical_size(&self) -> (f32, f32) {
        (self.logical_width, self.logical_height)
    }

    /// Installs the shared Slint wgpu device/queue as the GPU render path.
    #[cfg(feature = "wgpu")]
    pub fn install_gpu(
        &mut self,
        device: &slint::wgpu_30::wgpu::Device,
        queue: &slint::wgpu_30::wgpu::Queue,
    ) -> Result<(), String> {
        match GpuRenderer::new(device, queue) {
            Ok(renderer) => {
                self.gpu = Some(GpuState {
                    renderer,
                    targets: Vec::new(),
                    failed: false,
                });
                Ok(())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    /// Drops the GPU path (for example on rendering teardown).
    pub fn clear_gpu(&mut self) {
        #[cfg(feature = "wgpu")]
        {
            self.gpu = None;
        }
        #[cfg(not(feature = "wgpu"))]
        let _ = self;
    }

    /// Whether the shared GPU path is active and has not failed.
    #[must_use]
    pub fn gpu_active(&self) -> bool {
        #[cfg(feature = "wgpu")]
        {
            self.gpu.as_ref().is_some_and(|state| !state.failed)
        }
        #[cfg(not(feature = "wgpu"))]
        {
            false
        }
    }

    /// Builds and renders the current page for the editor viewport.
    pub fn render(
        &mut self,
        document: &Document,
        page: NodeId,
        editor_viewport: open_pencil_editor::Viewport,
        background: Color,
    ) -> Result<CanvasFrame, RenderError> {
        self.render_with_quality(document, page, editor_viewport, background, 1.0)
    }

    /// Builds and renders the current page at a quality scale for interactive frames.
    ///
    /// A scale below `1.0` renders fewer pixels for smooth pan, zoom, and drag feedback; the
    /// caller schedules a full-quality frame once interaction stops.
    pub fn render_with_quality(
        &mut self,
        document: &Document,
        page: NodeId,
        editor_viewport: open_pencil_editor::Viewport,
        background: Color,
        quality: f32,
    ) -> Result<CanvasFrame, RenderError> {
        let raw = self.render_raw(document, page, editor_viewport, background, quality)?;
        let width = raw.width;
        let height = raw.height;
        let backend = raw.backend;
        let image = raw.into_slint_image()?;
        Ok(CanvasFrame {
            image,
            width,
            height,
            backend,
        })
    }

    /// Renders a raw frame without converting it into a Slint image.
    pub fn render_raw(
        &mut self,
        document: &Document,
        page: NodeId,
        editor_viewport: open_pencil_editor::Viewport,
        background: Color,
        quality: f32,
    ) -> Result<RawCanvasFrame, RenderError> {
        let quality = if quality.is_finite() {
            quality.clamp(0.25, 1.0)
        } else {
            1.0
        };
        let viewport = editor_render_viewport(
            editor_viewport,
            self.logical_width,
            self.logical_height,
            self.pixel_scale * quality,
        );
        let scene = self.cpu.build_scene(document, page, viewport, background)?;

        #[cfg(feature = "wgpu")]
        if !scene.requires_cpu()
            && let Some(state) = self.gpu.as_mut()
            && !state.failed
        {
            match render_gpu(state, &scene) {
                Ok(frame) => return Ok(frame),
                Err(_error) => {
                    state.failed = true;
                    state.targets.clear();
                }
            }
        }

        let raster = self.cpu.render_scene(&scene)?;
        Ok(RawCanvasFrame {
            width: raster.width(),
            height: raster.height(),
            backend: CanvasBackend::Cpu,
            data: RawCanvasData::Cpu(raster.pixels().to_vec()),
        })
    }
}

#[cfg(feature = "wgpu")]
fn render_gpu(
    state: &mut GpuState,
    scene: &open_pencil_render::FrameScene,
) -> Result<RawCanvasFrame, RenderError> {
    let (width, height) = scene.pixel_size()?;
    let index = match state
        .targets
        .iter()
        .position(|target| target.surface.size() == (width, height))
    {
        Some(index) => index,
        None => {
            let surface = GpuSurface::new(state.renderer.device(), width, height)?;
            if state.targets.len() >= 3 {
                state.targets.remove(0);
            }
            state.targets.push(GpuTarget { surface });
            state.targets.len() - 1
        }
    };
    let target = &state.targets[index];
    state.renderer.render_to_surface(scene, &target.surface)?;
    Ok(RawCanvasFrame {
        width,
        height,
        backend: CanvasBackend::Gpu,
        data: RawCanvasData::Gpu(target.surface.clone_texture()),
    })
}

/// Renders a document page through the CPU rasterizer (used by headless tests and fallback).
pub fn render_cpu_image(
    document: &Document,
    page: NodeId,
    editor_viewport: open_pencil_editor::Viewport,
    logical_size: (f32, f32),
    pixel_scale: f32,
    background: Color,
) -> Result<RgbaImage, RenderError> {
    let viewport =
        editor_render_viewport(editor_viewport, logical_size.0, logical_size.1, pixel_scale);
    CpuRenderer::new().render_document(document, page, viewport, background)
}

/// Converts the editor's pan/zoom viewport into the renderer's world viewport.
///
/// Editor mapping is `screen = world * zoom + pan` in logical pixels. The renderer maps world
/// coordinates to physical pixels with `scale`; output pixel size is clamped to keep a hostile
/// window size from requesting an unbounded texture.
#[must_use]
pub fn editor_render_viewport(
    editor_viewport: open_pencil_editor::Viewport,
    logical_width: f32,
    logical_height: f32,
    pixel_scale: f32,
) -> Viewport {
    let zoom = editor_viewport
        .zoom
        .clamp(open_pencil_editor::MIN_ZOOM, open_pencil_editor::MAX_ZOOM);
    let scale = if pixel_scale.is_finite() && pixel_scale > 0.0 {
        pixel_scale.clamp(0.25, 4.0)
    } else {
        1.0
    };
    let width = if logical_width.is_finite() && logical_width > 0.0 {
        logical_width
    } else {
        DEFAULT_CANVAS_WIDTH
    };
    let height = if logical_height.is_finite() && logical_height > 0.0 {
        logical_height
    } else {
        DEFAULT_CANVAS_HEIGHT
    };
    let max_side = MAX_CANVAS_PIXELS as f32;
    let device_w = (width * scale).round().clamp(1.0, max_side);
    let device_h = (height * scale).round().clamp(1.0, max_side);
    let render_scale = scale * zoom;
    let world_width = device_w / render_scale;
    let world_height = device_h / render_scale;
    let pan_x = if editor_viewport.pan.x.is_finite() {
        editor_viewport.pan.x
    } else {
        0.0
    };
    let pan_y = if editor_viewport.pan.y.is_finite() {
        editor_viewport.pan.y
    } else {
        0.0
    };
    Viewport::new(
        -pan_x / zoom,
        -pan_y / zoom,
        world_width,
        world_height,
        render_scale,
    )
}

/// Converts an RGBA raster into a Slint image.
#[must_use]
pub fn image_from_raster(image: &RgbaImage) -> Image {
    let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        image.pixels(),
        image.width(),
        image.height(),
    );
    Image::from_rgba8(buffer)
}

/// Finds the topmost selectable node at a world-space point on `page`.
///
/// The search walks children in reverse paint order, skips hidden and locked subtrees, and returns
/// the deepest visible node whose absolute bounds contain the point.
#[must_use]
pub fn hit_test(document: &Document, page: NodeId, point: Point) -> Option<NodeId> {
    if !document.is_page(page) {
        return None;
    }
    let root = document.get(page)?;
    for child in root.children.iter().rev() {
        if let Some(hit) = hit_test_node(document, *child, point) {
            return Some(hit);
        }
    }
    None
}

fn hit_test_node(document: &Document, id: NodeId, point: Point) -> Option<NodeId> {
    let node = document.get(id)?;
    if !node.visible || node.locked {
        return None;
    }
    let transform = document.absolute_transform(id)?;
    if !transform.bounds().contains_point(point) {
        return None;
    }
    for child in node.children.iter().rev() {
        if let Some(hit) = hit_test_node(document, *child, point) {
            return Some(hit);
        }
    }
    Some(id)
}

/// Normalizes two corner points into a rectangle with non-negative width and height.
#[must_use]
pub fn normalize_rect(start: Point, end: Point) -> Rect {
    let min_x = start.x.min(end.x);
    let min_y = start.y.min(end.y);
    let max_x = start.x.max(end.x);
    let max_y = start.y.max(end.y);
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

/// Finds top-level nodes on `page` whose absolute bounds intersect `rect` in paint order.
///
/// Hidden and locked nodes are skipped, mirroring [`hit_test`].
#[must_use]
pub fn hit_test_rect(document: &Document, page: NodeId, rect: Rect) -> Vec<NodeId> {
    if !document.is_page(page) {
        return Vec::new();
    }
    let Some(root) = document.get(page) else {
        return Vec::new();
    };
    let mut hits = Vec::new();
    for child in &root.children {
        let Some(node) = document.get(*child) else {
            continue;
        };
        if !node.visible || node.locked {
            continue;
        }
        let Some(transform) = document.absolute_transform(*child) else {
            continue;
        };
        if rects_intersect(rect, transform.bounds()) {
            hits.push(*child);
        }
    }
    hits
}

fn rects_intersect(a: Rect, b: Rect) -> bool {
    a.x <= b.right() && b.x <= a.right() && a.y <= b.bottom() && b.y <= a.bottom()
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_pencil_editor::Viewport as EditorViewport;
    use open_pencil_graph::{NodeKind, Transform};

    #[test]
    fn editor_viewport_maps_pan_zoom_into_render_viewport() {
        let editor = EditorViewport::new(Point::new(100.0, 50.0), 2.0);
        let viewport = editor_render_viewport(editor, 800.0, 600.0, 1.0);
        assert!((viewport.x - -50.0).abs() < 0.01);
        assert!((viewport.y - -25.0).abs() < 0.01);
        assert!((viewport.width - 400.0).abs() < 0.01);
        assert!((viewport.height - 300.0).abs() < 0.01);
        assert!((viewport.scale - 2.0).abs() < 0.01);
        assert_eq!(viewport.pixel_size().unwrap(), (800, 600));
    }

    #[test]
    fn render_viewport_clamps_oversized_windows() {
        let viewport = editor_render_viewport(EditorViewport::default(), 20_000.0, 10.0, 4.0);
        let (width, height) = viewport.pixel_size().unwrap();
        assert_eq!(width, MAX_CANVAS_PIXELS);
        assert!(height <= MAX_CANVAS_PIXELS);
    }

    #[test]
    fn hit_test_respects_order_visibility_and_lock() {
        let mut document = Document::new(open_pencil_graph::DocumentKind::Design);
        let page = document.default_page().unwrap();
        let (bottom, _) = document
            .create_node(Some(page), NodeKind::Rectangle, "Bottom")
            .unwrap();
        let (top, _) = document
            .create_node(Some(page), NodeKind::Rectangle, "Top")
            .unwrap();
        document
            .set_transform(bottom, Transform::new(0.0, 0.0, 100.0, 100.0))
            .unwrap();
        document
            .set_transform(top, Transform::new(20.0, 20.0, 40.0, 40.0))
            .unwrap();

        assert_eq!(hit_test(&document, page, Point::new(30.0, 30.0)), Some(top));
        assert_eq!(
            hit_test(&document, page, Point::new(80.0, 80.0)),
            Some(bottom)
        );
        document.set_visible(top, false).unwrap();
        assert_eq!(
            hit_test(&document, page, Point::new(30.0, 30.0)),
            Some(bottom)
        );
        document.set_locked(bottom, true).unwrap();
        assert_eq!(hit_test(&document, page, Point::new(30.0, 30.0)), None);
    }

    #[test]
    fn marquee_hit_test_rect_finds_visible_intersecting_nodes() {
        let mut document = Document::new(open_pencil_graph::DocumentKind::Design);
        let page = document.default_page().unwrap();
        let (left, _) = document
            .create_node(Some(page), NodeKind::Rectangle, "Left")
            .unwrap();
        let (right, _) = document
            .create_node(Some(page), NodeKind::Rectangle, "Right")
            .unwrap();
        let (hidden, _) = document
            .create_node(Some(page), NodeKind::Rectangle, "Hidden")
            .unwrap();
        document
            .set_transform(left, Transform::new(0.0, 0.0, 40.0, 40.0))
            .unwrap();
        document
            .set_transform(right, Transform::new(80.0, 10.0, 40.0, 40.0))
            .unwrap();
        document
            .set_transform(hidden, Transform::new(10.0, 10.0, 20.0, 20.0))
            .unwrap();
        document.set_visible(hidden, false).unwrap();

        let rect = normalize_rect(Point::new(120.0, 60.0), Point::new(20.0, -10.0));
        assert_eq!(
            (rect.x, rect.y, rect.width, rect.height),
            (20.0, -10.0, 100.0, 70.0)
        );
        assert_eq!(hit_test_rect(&document, page, rect), vec![left, right]);
        let narrow = Rect::new(70.0, 0.0, 5.0, 5.0);
        assert!(hit_test_rect(&document, page, narrow).is_empty());
        document.set_locked(right, true).unwrap();
        let both = Rect::new(0.0, 0.0, 200.0, 100.0);
        assert_eq!(hit_test_rect(&document, page, both), vec![left]);
        assert!(hit_test_rect(&document, hidden, both).is_empty());
    }

    #[test]
    fn cpu_render_produces_non_empty_pixels() {
        let mut document = Document::new(open_pencil_graph::DocumentKind::Design);
        let page = document.default_page().unwrap();
        let (rect, _) = document
            .create_node(Some(page), NodeKind::Rectangle, "Box")
            .unwrap();
        document
            .set_transform(rect, Transform::new(10.0, 10.0, 120.0, 80.0))
            .unwrap();
        document
            .set_fills(
                rect,
                vec![open_pencil_graph::Paint::solid(
                    open_pencil_graph::Color::from_rgb8(220, 40, 40),
                )],
            )
            .unwrap();

        let image = render_cpu_image(
            &document,
            page,
            EditorViewport::default(),
            (320.0, 240.0),
            1.0,
            Color::from_rgb8(240, 240, 240),
        )
        .unwrap();
        assert_eq!(image.width(), 320);
        assert_eq!(image.height(), 240);
        let pixel = image.pixel(60, 40).unwrap();
        assert!(pixel[0] > 180 && pixel[1] < 100, "pixel was {pixel:?}");
        let background = image.pixel(300, 200).unwrap();
        assert!(background[0] > 200 && background[1] > 200);
    }
}
