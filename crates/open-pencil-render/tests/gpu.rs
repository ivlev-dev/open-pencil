#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Instant;

    use open_pencil_graph::{
        Color, CornerRadii, DataValue, Document, DocumentKind, GradientStop, ImageAdjustments,
        ImagePaint, ImageScaleMode, NodeId, NodeKind, Paint, PaintKind, Point, TextPayload,
        Transform,
    };
    use open_pencil_render::{
        CpuRenderer, GpuRenderer, GpuSurface, RenderError, RgbaImage, Viewport,
    };

    const INTER: &[u8] = include_bytes!("../../../packages/core/assets/Inter-SemiBold.ttf");
    const WHITE: Color = Color::WHITE;
    const RED: Color = Color::new(1.0, 0.0, 0.0, 1.0);
    const BLUE: Color = Color::new(0.0, 0.0, 1.0, 1.0);
    const GREEN: Color = Color::new(0.0, 1.0, 0.0, 1.0);
    const BLACK: Color = Color::BLACK;

    fn headless_renderer(test_name: &str) -> Option<GpuRenderer> {
        if !GpuRenderer::is_available() {
            eprintln!("skipping GPU test {test_name}: no GPU adapter available");
            return None;
        }
        match GpuRenderer::new_headless() {
            Ok(renderer) => Some(renderer),
            Err(RenderError::NoAdapter) => {
                eprintln!("skipping GPU test {test_name}: no GPU adapter available");
                None
            }
            Err(error) => {
                eprintln!("skipping GPU test {test_name}: GPU initialization failed: {error}");
                None
            }
        }
    }

    fn document() -> (Document, NodeId) {
        let doc = Document::new(DocumentKind::Design);
        let page = doc.default_page().unwrap();
        (doc, page)
    }

    fn add_node(
        doc: &mut Document,
        parent: NodeId,
        kind: NodeKind,
        name: &str,
        transform: Transform,
    ) -> NodeId {
        let (id, _) = doc.create_node(Some(parent), kind, name).unwrap();
        doc.set_transform(id, transform).unwrap();
        id
    }

    fn add_rect(
        doc: &mut Document,
        parent: NodeId,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        color: Color,
    ) -> NodeId {
        let id = add_node(
            doc,
            parent,
            NodeKind::Rectangle,
            "Rect",
            Transform::new(x, y, width, height),
        );
        doc.set_fills(id, vec![Paint::solid(color)]).unwrap();
        id
    }

    fn pixel_near(image: &RgbaImage, x: u32, y: u32, expected: [u8; 4], tolerance: u8) {
        let pixel = image.pixel(x, y).expect("pixel in bounds");
        for channel in 0..4 {
            let diff = pixel[channel].abs_diff(expected[channel]);
            assert!(
                diff <= tolerance,
                "pixel at ({x}, {y}) was {pixel:?}, expected {expected:?} within {tolerance}"
            );
        }
    }

    #[test]
    fn gpu_renders_rounded_rects_gradients_ellipses_and_opacity() {
        let Some(mut renderer) =
            headless_renderer("gpu_renders_rounded_rects_gradients_ellipses_and_opacity")
        else {
            return;
        };
        let (mut doc, page) = document();
        let rect = add_rect(&mut doc, page, 10.0, 10.0, 40.0, 30.0, RED);
        doc.set_corner_radius(rect, CornerRadii::uniform(8.0))
            .unwrap();
        let gradient = add_node(
            &mut doc,
            page,
            NodeKind::Rectangle,
            "Gradient",
            Transform::new(50.0, 10.0, 40.0, 30.0),
        );
        doc.set_fills(
            gradient,
            vec![Paint {
                kind: PaintKind::LinearGradient {
                    stops: vec![
                        GradientStop {
                            position: 0.0,
                            color: RED,
                        },
                        GradientStop {
                            position: 0.5,
                            color: GREEN,
                        },
                        GradientStop {
                            position: 1.0,
                            color: BLUE,
                        },
                    ],
                    from: Point::new(0.0, 0.0),
                    to: Point::new(40.0, 0.0),
                },
                opacity: 1.0,
                visible: true,
            }],
        )
        .unwrap();
        let ellipse = add_node(
            &mut doc,
            page,
            NodeKind::Ellipse,
            "Ellipse",
            Transform::new(10.0, 45.0, 30.0, 30.0),
        );
        doc.set_fills(ellipse, vec![Paint::solid(BLUE)]).unwrap();
        let faded = add_rect(&mut doc, page, 60.0, 45.0, 30.0, 30.0, RED);
        doc.set_opacity(faded, 0.5).unwrap();
        let viewport = Viewport::from_origin(100.0, 80.0, 1.0);
        let image = renderer
            .render_to_rgba(&build_scene(&mut doc, page, viewport))
            .unwrap();
        assert_eq!((image.width(), image.height()), (100, 80));
        pixel_near(&image, 30, 25, [255, 0, 0, 255], 4);
        pixel_near(&image, 30, 11, [255, 0, 0, 255], 8);
        pixel_near(&image, 11, 11, [255, 255, 255, 255], 4);
        let left = image.pixel(52, 25).unwrap();
        let middle = image.pixel(70, 25).unwrap();
        let right = image.pixel(88, 25).unwrap();
        assert!(left[0] > 210 && left[2] < 60, "left {left:?}");
        assert!(
            middle[1] > 210 && middle[0] < 60 && middle[2] < 60,
            "middle {middle:?}"
        );
        assert!(right[2] > 210 && right[0] < 60, "right {right:?}");
        pixel_near(&image, 25, 60, [0, 0, 255, 255], 4);
        pixel_near(&image, 12, 47, [255, 255, 255, 255], 4);
        pixel_near(&image, 75, 60, [255, 128, 128, 255], 6);
        pixel_near(&image, 96, 75, [255, 255, 255, 255], 4);
    }

    #[test]
    fn gpu_surface_exposes_slint_compatible_texture() {
        let Some(mut renderer) = headless_renderer("gpu_surface_exposes_slint_compatible_texture")
        else {
            return;
        };
        let (mut doc, page) = document();
        add_rect(&mut doc, page, 4.0, 4.0, 32.0, 24.0, GREEN);
        let viewport = Viewport::from_origin(64.0, 48.0, 1.0);
        let mut surface = GpuSurface::new(renderer.device(), 64, 48).unwrap();
        assert_eq!(surface.size(), (64, 48));
        assert_eq!(surface.texture().format(), GpuSurface::FORMAT);
        let usage = surface.texture().usage();
        assert!(usage.contains(wgpu::TextureUsages::RENDER_ATTACHMENT));
        assert!(usage.contains(wgpu::TextureUsages::TEXTURE_BINDING));
        assert!(usage.contains(wgpu::TextureUsages::COPY_SRC));
        let scene = build_scene(&mut doc, page, viewport);
        renderer.render_to_surface(&scene, &surface).unwrap();

        let texture = renderer.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("external-target"),
            size: wgpu::Extent3d {
                width: 64,
                height: 48,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        renderer.render_to_texture(&scene, &texture).unwrap();
        let wrong_format = renderer.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("wrong-format"),
            size: wgpu::Extent3d {
                width: 64,
                height: 48,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Bgra8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        assert!(matches!(
            renderer.render_to_texture(&scene, &wrong_format),
            Err(RenderError::GpuResource(_))
        ));

        surface.resize(renderer.device(), 32, 24).unwrap();
        assert_eq!(surface.size(), (32, 24));
        let cloned = surface.clone_texture();
        assert_eq!(cloned.size().width, 32);
    }

    #[test]
    fn gpu_clips_children_and_renders_glyph_atlas_text() {
        let Some(mut renderer) =
            headless_renderer("gpu_clips_children_and_renders_glyph_atlas_text")
        else {
            return;
        };
        let (mut doc, page) = document();
        let frame = add_node(
            &mut doc,
            page,
            NodeKind::Frame,
            "Clip",
            Transform::new(20.0, 20.0, 40.0, 40.0),
        );
        doc.set_clip_content(frame, true).unwrap();
        doc.set_fills(frame, vec![Paint::solid(GREEN)]).unwrap();
        add_rect(&mut doc, frame, -10.0, -10.0, 100.0, 100.0, RED);

        let mut cpu = CpuRenderer::new_without_system_fonts();
        let families = cpu
            .text_engine_mut()
            .register_font_bytes(INTER, None)
            .unwrap();
        let family = families
            .iter()
            .find(|family| !family.name.is_empty())
            .map(|family| family.name.clone())
            .unwrap();
        let text = add_node(
            &mut doc,
            page,
            NodeKind::Text,
            "Label",
            Transform::new(70.0, 20.0, 120.0, 40.0),
        );
        doc.set_text(
            text,
            TextPayload {
                content: "Hi".into(),
                font_family: family.clone().into(),
                font_size: 28.0,
                font_weight: 400,
                ..TextPayload::default()
            },
        )
        .unwrap();
        doc.set_fills(text, vec![Paint::solid(BLACK)]).unwrap();

        let viewport = Viewport::from_origin(120.0, 80.0, 1.0);
        let scene = build_scene_with_font(&mut doc, page, viewport, &family);
        let image = renderer.render_to_rgba(&scene).unwrap();
        pixel_near(&image, 30, 30, [255, 0, 0, 255], 4);
        pixel_near(&image, 15, 15, [255, 255, 255, 255], 4);
        pixel_near(&image, 70, 70, [255, 255, 255, 255], 4);
        let dark_pixels = image
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .filter(|(index, pixel)| {
                let x = index % 120;
                x >= 70 && pixel[0] < 128 && pixel[1] < 128 && pixel[2] < 128
            })
            .count();
        assert!(
            dark_pixels > 20,
            "only {dark_pixels} dark glyph pixels on GPU"
        );
    }

    #[test]
    fn gpu_accepts_shared_device_and_smoke_renders_one_thousand_rects() {
        let Some(mut headless) =
            headless_renderer("gpu_accepts_shared_device_and_smoke_renders_one_thousand_rects")
        else {
            return;
        };
        let (mut doc, page) = document();
        add_rect(&mut doc, page, 4.0, 4.0, 20.0, 20.0, RED);
        let viewport = Viewport::from_origin(32.0, 32.0, 1.0);
        let scene = build_scene(&mut doc, page, viewport);
        let mut shared = GpuRenderer::new(headless.device(), headless.queue()).unwrap();
        let shared_image = shared.render_to_rgba(&scene).unwrap();
        pixel_near(&shared_image, 10, 10, [255, 0, 0, 255], 4);

        let (mut smoke_doc, smoke_page) = document();
        for index in 0..1000_u32 {
            let x = f32::from(u16::try_from(index % 40).unwrap()) * 20.0;
            let y = f32::from(u16::try_from(index / 40).unwrap()) * 24.0;
            let color = Color::new(
                f32::from(u16::try_from(index % 7).unwrap()) / 7.0,
                f32::from(u16::try_from(index % 11).unwrap()) / 11.0,
                f32::from(u16::try_from(index % 13).unwrap()) / 13.0,
                1.0,
            );
            add_rect(&mut smoke_doc, smoke_page, x, y, 16.0, 16.0, color);
        }
        let smoke_scene = build_scene(
            &mut smoke_doc,
            smoke_page,
            Viewport::from_origin(800.0, 600.0, 1.0),
        );
        let started = Instant::now();
        let smoke_image = headless.render_to_rgba(&smoke_scene).unwrap();
        eprintln!("GPU 1000 rectangles rendered in {:?}", started.elapsed());
        assert_eq!((smoke_image.width(), smoke_image.height()), (800, 600));
        assert!(
            smoke_image
                .pixels()
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| *pixel != [255, 255, 255, 255])
        );
    }

    fn checker_png() -> Vec<u8> {
        let pixels = vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
        ];
        RgbaImage::from_pixels(2, 2, pixels)
            .unwrap()
            .to_png()
            .unwrap()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "image test helper takes explicit rectangle geometry"
    )]
    fn add_image_rect(
        doc: &mut Document,
        parent: NodeId,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        reference: &str,
        scale_mode: ImageScaleMode,
    ) -> NodeId {
        let id = add_node(
            doc,
            parent,
            NodeKind::Rectangle,
            "Image",
            Transform::new(x, y, width, height),
        );
        doc.set_fills(
            id,
            vec![Paint {
                kind: PaintKind::Image(ImagePaint {
                    image_ref: reference.into(),
                    scale_mode,
                    adjustments: ImageAdjustments::IDENTITY,
                }),
                opacity: 1.0,
                visible: true,
            }],
        )
        .unwrap();
        id
    }

    fn build_scene(
        doc: &mut Document,
        page: NodeId,
        viewport: Viewport,
    ) -> open_pencil_render::FrameScene {
        let mut renderer = CpuRenderer::new_without_system_fonts();
        renderer.build_scene(doc, page, viewport, WHITE).unwrap()
    }

    fn build_scene_with_font(
        doc: &mut Document,
        page: NodeId,
        viewport: Viewport,
        _family: &str,
    ) -> open_pencil_render::FrameScene {
        let mut renderer = CpuRenderer::new_without_system_fonts();
        renderer
            .text_engine_mut()
            .register_font_bytes(INTER, None)
            .unwrap();
        renderer.build_scene(doc, page, viewport, WHITE).unwrap()
    }
    #[test]
    fn gpu_renders_strokes_lines_and_multiple_gradient_batches() {
        let Some(mut renderer) =
            headless_renderer("gpu_renders_strokes_lines_and_multiple_gradient_batches")
        else {
            return;
        };
        let (mut doc, page) = document();
        let outlined = add_node(
            &mut doc,
            page,
            NodeKind::Rectangle,
            "Outlined",
            Transform::new(10.0, 10.0, 30.0, 30.0),
        );
        doc.set_strokes(outlined, vec![open_pencil_graph::Stroke::solid(BLACK, 4.0)])
            .unwrap();
        let line = add_node(
            &mut doc,
            page,
            NodeKind::Line,
            "Line",
            Transform::new(10.0, 48.0, 60.0, 0.0),
        );
        doc.set_strokes(line, vec![open_pencil_graph::Stroke::solid(BLUE, 4.0)])
            .unwrap();
        // Twenty gradients with two stops each exceed the 32-stop batch table, forcing a second
        // GPU batch and exercising per-batch uniform buffers inside one render pass.
        for index in 0..20_u32 {
            let x = f32::from(u16::try_from(index % 10).unwrap()) * 8.0;
            let y = f32::from(u16::try_from(index / 10).unwrap()) * 8.0 + 56.0;
            let rect = add_node(
                &mut doc,
                page,
                NodeKind::Rectangle,
                "Gradient",
                Transform::new(x, y, 6.0, 6.0),
            );
            doc.set_fills(
                rect,
                vec![Paint {
                    kind: PaintKind::LinearGradient {
                        stops: vec![
                            GradientStop {
                                position: 0.0,
                                color: Color::new(1.0, 0.0, 0.0, 1.0),
                            },
                            GradientStop {
                                position: 1.0,
                                color: Color::new(0.0, 0.0, 1.0, 1.0),
                            },
                        ],
                        from: Point::new(0.0, 0.0),
                        to: Point::new(6.0, 0.0),
                    },
                    opacity: 1.0,
                    visible: true,
                }],
            )
            .unwrap();
        }
        let viewport = Viewport::from_origin(90.0, 80.0, 1.0);
        let scene = build_scene(&mut doc, page, viewport);
        let image = renderer.render_to_rgba(&scene).unwrap();
        pixel_near(&image, 10, 25, [0, 0, 0, 255], 8);
        pixel_near(&image, 25, 25, [255, 255, 255, 255], 4);
        pixel_near(&image, 40, 48, [0, 0, 255, 255], 8);
        pixel_near(&image, 40, 62, [255, 255, 255, 255], 4);
        // First gradient is red on its left edge; the last gradient in the second batch is blue on
        // its right edge.
        let first = image.pixel(1, 58).unwrap();
        let last = image.pixel(77, 67).unwrap();
        assert!(first[0] > 180 && first[2] < 90, "first {first:?}");
        assert!(last[2] > 180 && last[0] < 90, "last {last:?}");
    }
    #[test]
    fn gpu_skips_vector_svg_paths_instead_of_drawing_bounds() {
        let Some(mut renderer) =
            headless_renderer("gpu_skips_vector_svg_paths_instead_of_drawing_bounds")
        else {
            return;
        };
        let (mut doc, page) = document();
        let vector = add_node(
            &mut doc,
            page,
            NodeKind::Vector,
            "Triangle",
            Transform::new(10.0, 10.0, 40.0, 40.0),
        );
        doc.set_fills(vector, vec![Paint::solid(RED)]).unwrap();
        doc.set_plugin_value(
            vector,
            "svg.path",
            DataValue::String(String::from("M 0 0 L 40 0 L 0 40 Z")),
        )
        .unwrap();
        let scene = build_scene(&mut doc, page, Viewport::from_origin(60.0, 60.0, 1.0));
        let image = renderer.render_to_rgba(&scene).unwrap();
        pixel_near(&image, 15, 15, [255, 255, 255, 255], 4);
        pixel_near(&image, 45, 45, [255, 255, 255, 255], 4);
        assert!(
            image
                .pixels()
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| pixel[0] > 245 && pixel[1] > 245 && pixel[2] > 245),
            "GPU rendered a vector path bounds fallback"
        );
    }

    #[test]
    fn gpu_applies_rotation_and_scale() {
        let Some(mut renderer) = headless_renderer("gpu_applies_rotation_and_scale") else {
            return;
        };
        let (mut doc, page) = document();
        let rotated = add_node(
            &mut doc,
            page,
            NodeKind::Rectangle,
            "Rotated",
            Transform::new(30.0, 30.0, 40.0, 20.0).with_rotation(90.0),
        );
        doc.set_fills(rotated, vec![Paint::solid(RED)]).unwrap();
        let viewport = Viewport::from_origin(100.0, 100.0, 1.0);
        let image = renderer
            .render_to_rgba(&build_scene(&mut doc, page, viewport))
            .unwrap();
        pixel_near(&image, 50, 25, [255, 0, 0, 255], 6);
        pixel_near(&image, 50, 55, [255, 0, 0, 255], 6);
        pixel_near(&image, 30, 40, [255, 255, 255, 255], 4);
        pixel_near(&image, 35, 25, [255, 255, 255, 255], 4);

        let scaled_viewport = Viewport::from_origin(100.0, 100.0, 2.0);
        let scaled = renderer
            .render_to_rgba(&build_scene(&mut doc, page, scaled_viewport))
            .unwrap();
        assert_eq!((scaled.width(), scaled.height()), (200, 200));
        pixel_near(&scaled, 100, 50, [255, 0, 0, 255], 6);
        pixel_near(&scaled, 60, 80, [255, 255, 255, 255], 4);
    }

    #[test]
    fn gpu_reuses_atlas_textures_and_buffers_across_frames() {
        let Some(mut renderer) =
            headless_renderer("gpu_reuses_atlas_textures_and_buffers_across_frames")
        else {
            return;
        };
        let mut cpu = CpuRenderer::new_without_system_fonts();
        let families = cpu
            .text_engine_mut()
            .register_font_bytes(INTER, None)
            .unwrap();
        let family = families
            .iter()
            .find(|family| !family.name.is_empty())
            .map(|family| family.name.clone())
            .unwrap();
        let (mut doc, page) = document();
        doc.insert_image("checker", Arc::<[u8]>::from(checker_png()));
        add_image_rect(
            &mut doc,
            page,
            0.0,
            0.0,
            40.0,
            40.0,
            "checker",
            ImageScaleMode::Fill,
        );
        let text = add_node(
            &mut doc,
            page,
            NodeKind::Text,
            "Label",
            Transform::new(4.0, 48.0, 120.0, 30.0),
        );
        doc.set_text(
            text,
            TextPayload {
                content: "Hi".into(),
                font_family: family.clone().into(),
                font_size: 24.0,
                font_weight: 400,
                ..TextPayload::default()
            },
        )
        .unwrap();
        doc.set_fills(text, vec![Paint::solid(BLACK)]).unwrap();
        let viewport = Viewport::from_origin(128.0, 88.0, 1.0);
        let scene = build_scene_with_font(&mut doc, page, viewport, &family);
        let first = renderer.render_to_rgba(&scene).unwrap();
        let second = renderer.render_to_rgba(&scene).unwrap();
        assert_eq!(first, second);

        doc.set_text_content(text, "Hello world").unwrap();
        let changed_scene = build_scene_with_font(&mut doc, page, viewport, &family);
        let changed = renderer.render_to_rgba(&changed_scene).unwrap();
        assert_ne!(first, changed);
        let changed_again = renderer.render_to_rgba(&changed_scene).unwrap();
        assert_eq!(changed, changed_again);
        let changed_back = renderer.render_to_rgba(&scene).unwrap();
        assert_eq!(first, changed_back);
    }

    #[test]
    fn gpu_renders_image_paint_modes() {
        let Some(mut renderer) = headless_renderer("gpu_renders_image_paint_modes") else {
            return;
        };
        let (mut doc, page) = document();
        doc.insert_image("checker", Arc::<[u8]>::from(checker_png()));
        add_image_rect(
            &mut doc,
            page,
            0.0,
            0.0,
            42.0,
            42.0,
            "checker",
            ImageScaleMode::Fill,
        );
        add_image_rect(
            &mut doc,
            page,
            50.0,
            0.0,
            82.0,
            42.0,
            "checker",
            ImageScaleMode::Fit,
        );
        add_image_rect(
            &mut doc,
            page,
            0.0,
            50.0,
            82.0,
            18.0,
            "checker",
            ImageScaleMode::Crop,
        );
        add_image_rect(
            &mut doc,
            page,
            10.0,
            90.0,
            8.0,
            8.0,
            "checker",
            ImageScaleMode::Tile,
        );
        let faded = add_image_rect(
            &mut doc,
            page,
            90.0,
            50.0,
            22.0,
            22.0,
            "checker",
            ImageScaleMode::Fill,
        );
        doc.set_opacity(faded, 0.5).unwrap();
        add_image_rect(
            &mut doc,
            page,
            30.0,
            90.0,
            10.0,
            10.0,
            "missing",
            ImageScaleMode::Fill,
        );
        let viewport = Viewport::from_origin(140.0, 110.0, 1.0);
        let scene = build_scene(&mut doc, page, viewport);
        let image = renderer.render_to_rgba(&scene).unwrap();

        pixel_near(&image, 10, 10, [255, 0, 0, 255], 8);
        pixel_near(&image, 31, 10, [0, 255, 0, 255], 8);
        pixel_near(&image, 10, 31, [0, 0, 255, 255], 8);
        pixel_near(&image, 31, 31, [255, 255, 0, 255], 8);

        pixel_near(&image, 60, 20, [255, 255, 255, 255], 4);
        pixel_near(&image, 120, 20, [255, 255, 255, 255], 4);
        pixel_near(&image, 80, 10, [255, 0, 0, 255], 8);
        pixel_near(&image, 101, 10, [0, 255, 0, 255], 8);
        pixel_near(&image, 80, 31, [0, 0, 255, 255], 8);
        pixel_near(&image, 101, 31, [255, 255, 0, 255], 8);

        pixel_near(&image, 20, 54, [255, 0, 0, 255], 8);
        pixel_near(&image, 61, 54, [0, 255, 0, 255], 8);
        pixel_near(&image, 20, 63, [0, 0, 255, 255], 8);
        pixel_near(&image, 61, 63, [255, 255, 0, 255], 8);

        pixel_near(&image, 10, 90, [255, 0, 0, 255], 8);
        pixel_near(&image, 11, 90, [0, 255, 0, 255], 8);
        pixel_near(&image, 12, 90, [255, 0, 0, 255], 8);
        pixel_near(&image, 10, 91, [0, 0, 255, 255], 8);
        pixel_near(&image, 11, 91, [255, 255, 0, 255], 8);

        pixel_near(&image, 95, 55, [255, 128, 128, 255], 8);
        pixel_near(&image, 35, 95, [255, 255, 255, 255], 4);
    }
}
