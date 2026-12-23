#[cfg(test)]
mod tests {
    use std::time::Instant;

    use std::sync::Arc;

    use open_pencil_graph::{
        Color, CornerRadii, Document, DocumentKind, GradientStop, ImagePaint, ImageScaleMode,
        NodeId, NodeKind, Paint, PaintKind, Point, Stroke, TextAlign, TextPayload, Transform,
    };
    use open_pencil_render::{
        CpuRenderer, RenderError, RgbaImage, Viewport, render_cpu, render_cpu_with_engine,
        render_node_cpu, render_scene_cpu,
    };

    const INTER: &[u8] = include_bytes!("../../../packages/core/assets/Inter-SemiBold.ttf");
    const WHITE: Color = Color::WHITE;
    const BLACK: Color = Color::BLACK;
    const RED: Color = Color::new(1.0, 0.0, 0.0, 1.0);
    const GREEN: Color = Color::new(0.0, 1.0, 0.0, 1.0);
    const BLUE: Color = Color::new(0.0, 0.0, 1.0, 1.0);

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

    fn assert_pixel_near(image: &RgbaImage, x: u32, y: u32, expected: [u8; 4], tolerance: u8) {
        let pixel = image.pixel(x, y).expect("pixel in bounds");
        for channel in 0..4 {
            let diff = pixel[channel].abs_diff(expected[channel]);
            assert!(
                diff <= tolerance,
                "pixel at ({x}, {y}) was {pixel:?}, expected {expected:?} within {tolerance}"
            );
        }
    }

    fn assert_pixel(image: &RgbaImage, x: u32, y: u32, expected: [u8; 4]) {
        assert_pixel_near(image, x, y, expected, 0);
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
        opacity: f32,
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
                }),
                opacity,
                visible: true,
            }],
        )
        .unwrap();
        id
    }

    #[test]
    fn renders_solid_rectangle_and_empty_page() {
        let (mut doc, page) = document();
        add_rect(&mut doc, page, 10.0, 10.0, 30.0, 20.0, RED);
        let viewport = Viewport::from_origin(100.0, 80.0, 1.0);
        let image = render_cpu(&doc, page, viewport, WHITE).unwrap();
        assert_eq!((image.width(), image.height()), (100, 80));
        assert_pixel(&image, 15, 15, [255, 0, 0, 255]);
        assert_pixel(&image, 39, 29, [255, 0, 0, 255]);
        assert_pixel(&image, 45, 15, [255, 255, 255, 255]);
        assert_pixel(&image, 5, 5, [255, 255, 255, 255]);

        let (empty_doc, empty_page) = document();
        let empty = render_cpu(&empty_doc, empty_page, viewport, WHITE).unwrap();
        assert_eq!(empty.width(), 100);
        assert_eq!(empty.height(), 80);
        assert!(
            empty
                .pixels()
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [255, 255, 255, 255])
        );
    }

    #[test]
    fn rejects_invalid_page_ids() {
        let (mut doc, page) = document();
        let rect = add_rect(&mut doc, page, 0.0, 0.0, 10.0, 10.0, RED);
        let viewport = Viewport::from_origin(10.0, 10.0, 1.0);
        let missing = render_cpu(&doc, NodeId::new(9_999, 0), viewport, WHITE);
        assert!(matches!(missing, Err(RenderError::PageNotFound(_))));
        let non_page = render_cpu(&doc, rect, viewport, WHITE);
        assert!(matches!(non_page, Err(RenderError::PageNotFound(_))));
    }

    #[test]
    fn renders_rounded_rect_corners() {
        let (mut doc, page) = document();
        let rect = add_rect(&mut doc, page, 10.0, 10.0, 60.0, 60.0, BLUE);
        doc.set_corner_radius(rect, CornerRadii::uniform(20.0))
            .unwrap();
        let image = render_cpu(&doc, page, Viewport::from_origin(80.0, 80.0, 1.0), WHITE).unwrap();
        assert_pixel(&image, 40, 40, [0, 0, 255, 255]);
        assert_pixel(&image, 40, 10, [0, 0, 255, 255]);
        assert_pixel(&image, 11, 11, [255, 255, 255, 255]);
        assert_pixel(&image, 69, 69, [255, 255, 255, 255]);
        assert_pixel(&image, 12, 39, [0, 0, 255, 255]);
    }

    #[test]
    fn renders_ellipse() {
        let (mut doc, page) = document();
        let ellipse = add_node(
            &mut doc,
            page,
            NodeKind::Ellipse,
            "Ellipse",
            Transform::new(10.0, 10.0, 60.0, 60.0),
        );
        doc.set_fills(ellipse, vec![Paint::solid(GREEN)]).unwrap();
        let image = render_cpu(&doc, page, Viewport::from_origin(80.0, 80.0, 1.0), WHITE).unwrap();
        assert_pixel(&image, 40, 40, [0, 255, 0, 255]);
        assert_pixel(&image, 12, 12, [255, 255, 255, 255]);
        assert_pixel(&image, 40, 12, [0, 255, 0, 255]);
        assert_pixel(&image, 75, 75, [255, 255, 255, 255]);
    }

    #[test]
    fn renders_linear_and_radial_gradients() {
        let (mut doc, page) = document();
        let gradient = add_node(
            &mut doc,
            page,
            NodeKind::Rectangle,
            "Gradient",
            Transform::new(0.0, 0.0, 100.0, 20.0),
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
                            color: Color::new(0.0, 1.0, 0.0, 1.0),
                        },
                        GradientStop {
                            position: 1.0,
                            color: BLUE,
                        },
                    ],
                    from: Point::new(0.0, 0.0),
                    to: Point::new(100.0, 0.0),
                },
                opacity: 1.0,
                visible: true,
            }],
        )
        .unwrap();
        let image = render_cpu(&doc, page, Viewport::from_origin(100.0, 20.0, 1.0), BLACK).unwrap();
        let left = image.pixel(1, 10).unwrap();
        let middle = image.pixel(50, 10).unwrap();
        let right = image.pixel(98, 10).unwrap();
        assert!(left[0] > 240 && left[2] < 20, "left {left:?}");
        assert!(
            middle[1] > 240 && middle[0] < 20 && middle[2] < 20,
            "middle {middle:?}"
        );
        assert!(right[2] > 240 && right[0] < 20, "right {right:?}");

        let (mut radial_doc, radial_page) = document();
        let radial = add_node(
            &mut radial_doc,
            radial_page,
            NodeKind::Rectangle,
            "Radial",
            Transform::new(0.0, 0.0, 100.0, 100.0),
        );
        radial_doc
            .set_fills(
                radial,
                vec![Paint {
                    kind: PaintKind::RadialGradient {
                        stops: vec![
                            GradientStop {
                                position: 0.0,
                                color: Color::WHITE,
                            },
                            GradientStop {
                                position: 1.0,
                                color: BLACK,
                            },
                        ],
                        center: Point::new(50.0, 50.0),
                        radius: 50.0,
                    },
                    opacity: 1.0,
                    visible: true,
                }],
            )
            .unwrap();
        let radial_image = render_cpu(
            &radial_doc,
            radial_page,
            Viewport::from_origin(100.0, 100.0, 1.0),
            Color::new(0.5, 0.0, 0.0, 1.0),
        )
        .unwrap();
        let center = radial_image.pixel(50, 50).unwrap();
        let corner = radial_image.pixel(1, 1).unwrap();
        assert!(center[0] > 240 && center[1] > 240, "center {center:?}");
        assert!(corner[0] < 30 && corner[1] < 30, "corner {corner:?}");
    }

    #[test]
    fn applies_rotation_opacity_visibility_and_scale() {
        let (mut doc, page) = document();
        let rotated = add_node(
            &mut doc,
            page,
            NodeKind::Rectangle,
            "Rotated",
            Transform::new(30.0, 30.0, 40.0, 20.0).with_rotation(90.0),
        );
        doc.set_fills(rotated, vec![Paint::solid(RED)]).unwrap();
        let image =
            render_cpu(&doc, page, Viewport::from_origin(100.0, 100.0, 1.0), WHITE).unwrap();
        assert_pixel(&image, 50, 25, [255, 0, 0, 255]);
        assert_pixel(&image, 50, 55, [255, 0, 0, 255]);
        assert_pixel(&image, 30, 40, [255, 255, 255, 255]);
        assert_pixel(&image, 35, 25, [255, 255, 255, 255]);

        let (mut opacity_doc, opacity_page) = document();
        let faded = add_rect(&mut opacity_doc, opacity_page, 10.0, 10.0, 40.0, 40.0, RED);
        opacity_doc.set_opacity(faded, 0.5).unwrap();
        let hidden = add_rect(&mut opacity_doc, opacity_page, 60.0, 10.0, 20.0, 20.0, BLUE);
        opacity_doc.set_visible(hidden, false).unwrap();
        let faded_image = render_cpu(
            &opacity_doc,
            opacity_page,
            Viewport::from_origin(100.0, 100.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel_near(&faded_image, 20, 20, [255, 128, 128, 255], 3);
        assert_pixel(&faded_image, 70, 20, [255, 255, 255, 255]);

        let scaled =
            render_cpu(&doc, page, Viewport::from_origin(100.0, 100.0, 2.0), WHITE).unwrap();
        assert_eq!((scaled.width(), scaled.height()), (200, 200));
        assert_pixel(&scaled, 100, 50, [255, 0, 0, 255]);
        assert_pixel(&scaled, 60, 80, [255, 255, 255, 255]);
    }

    #[test]
    fn clips_children_to_frame_bounds() {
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
        let image =
            render_cpu(&doc, page, Viewport::from_origin(120.0, 120.0, 1.0), WHITE).unwrap();
        assert_pixel(&image, 30, 30, [255, 0, 0, 255]);
        assert_pixel(&image, 55, 55, [255, 0, 0, 255]);
        assert_pixel(&image, 15, 15, [255, 255, 255, 255]);
        assert_pixel(&image, 70, 70, [255, 255, 255, 255]);
    }

    #[test]
    fn renders_strokes_lines_and_polygons() {
        let (mut doc, page) = document();
        let rect = add_node(
            &mut doc,
            page,
            NodeKind::Rectangle,
            "Outlined",
            Transform::new(10.0, 10.0, 40.0, 40.0),
        );
        doc.set_strokes(rect, vec![Stroke::solid(BLACK, 4.0)])
            .unwrap();
        let line = add_node(
            &mut doc,
            page,
            NodeKind::Line,
            "Line",
            Transform::new(10.0, 70.0, 80.0, 0.0),
        );
        doc.set_strokes(line, vec![Stroke::solid(BLUE, 4.0)])
            .unwrap();
        let star = add_node(
            &mut doc,
            page,
            NodeKind::Star,
            "Star",
            Transform::new(10.0, 100.0, 40.0, 40.0),
        );
        doc.set_fills(star, vec![Paint::solid(GREEN)]).unwrap();
        let image =
            render_cpu(&doc, page, Viewport::from_origin(120.0, 150.0, 1.0), WHITE).unwrap();
        assert_pixel(&image, 30, 30, [255, 255, 255, 255]);
        assert_pixel(&image, 10, 30, [0, 0, 0, 255]);
        assert_pixel(&image, 50, 30, [0, 0, 0, 255]);
        assert_pixel(&image, 50, 70, [0, 0, 255, 255]);
        assert_pixel(&image, 70, 40, [255, 255, 255, 255]);
        assert_pixel(&image, 30, 120, [0, 255, 0, 255]);
    }

    #[test]
    fn renders_text_glyphs_from_font_blobs() {
        let mut renderer = CpuRenderer::new_without_system_fonts();
        let families = renderer
            .text_engine_mut()
            .register_font_bytes(INTER, None)
            .unwrap();
        let family = families
            .iter()
            .find(|family| !family.name.is_empty())
            .map(|family| family.name.clone())
            .unwrap();
        let (mut doc, page) = document();
        let text = add_node(
            &mut doc,
            page,
            NodeKind::Text,
            "Title",
            Transform::new(10.0, 10.0, 220.0, 50.0),
        );
        let payload = TextPayload {
            content: "Hello".into(),
            font_family: family.into(),
            font_size: 32.0,
            font_weight: 400,
            align: TextAlign::Left,
            ..TextPayload::default()
        };
        doc.set_text(text, payload).unwrap();
        doc.set_fills(text, vec![Paint::solid(BLACK)]).unwrap();
        let viewport = Viewport::from_origin(240.0, 80.0, 1.0);
        let scene = renderer.build_scene(&doc, page, viewport, WHITE).unwrap();
        let text_ops = scene
            .ops
            .iter()
            .filter(|op| matches!(op, open_pencil_render::DrawOp::Text(_)))
            .count();
        assert_eq!(text_ops, 1);
        assert!(!scene.fonts.is_empty());
        let image = renderer.render_scene(&scene).unwrap();
        let dark_pixels = image
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[0] < 128 && pixel[1] < 128 && pixel[2] < 128)
            .count();
        assert!(dark_pixels > 100, "only {dark_pixels} dark glyph pixels");
        assert_pixel(&image, 235, 75, [255, 255, 255, 255]);
        assert_pixel(&image, 2, 2, [255, 255, 255, 255]);

        let mut empty_doc = doc.clone();
        empty_doc.set_text_content(text, "").unwrap();
        let empty_image = renderer
            .render_document(&empty_doc, page, viewport, WHITE)
            .unwrap();
        let empty_dark = empty_image
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[0] < 128 && pixel[1] < 128 && pixel[2] < 128)
            .count();
        assert_eq!(empty_dark, 0);
    }

    #[test]
    fn render_is_deterministic_and_accepts_external_text_engine() {
        let (mut doc, page) = document();
        add_rect(&mut doc, page, 5.0, 5.0, 30.0, 30.0, RED);
        let gradient = add_node(
            &mut doc,
            page,
            NodeKind::Ellipse,
            "Ellipse",
            Transform::new(40.0, 10.0, 40.0, 40.0),
        );
        doc.set_fills(
            gradient,
            vec![Paint {
                kind: PaintKind::LinearGradient {
                    stops: vec![
                        GradientStop {
                            position: 0.0,
                            color: GREEN,
                        },
                        GradientStop {
                            position: 1.0,
                            color: BLUE,
                        },
                    ],
                    from: Point::new(0.0, 0.0),
                    to: Point::new(40.0, 40.0),
                },
                opacity: 1.0,
                visible: true,
            }],
        )
        .unwrap();
        let viewport = Viewport::from_origin(100.0, 80.0, 1.0);
        let first = render_cpu(&doc, page, viewport, WHITE).unwrap();
        let second = render_cpu(&doc, page, viewport, WHITE).unwrap();
        assert_eq!(first, second);

        let mut engine = open_pencil_text::TextEngine::new_without_system_fonts();
        let third = render_cpu_with_engine(&doc, page, viewport, WHITE, &mut engine).unwrap();
        assert_eq!(first, third);

        let png = first.to_png().unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().unwrap();
        let mut buffer = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buffer).unwrap();
        assert_eq!((info.width, info.height), (100, 80));
        assert_eq!(&buffer[..first.pixels().len()], first.pixels());
    }

    #[test]
    fn rejects_invalid_viewports() {
        let (doc, page) = document();
        let zero = render_cpu(&doc, page, Viewport::from_origin(0.0, 10.0, 1.0), WHITE);
        assert!(matches!(zero, Err(RenderError::InvalidViewport(_))));
        let nan = render_cpu(
            &doc,
            page,
            Viewport::from_origin(10.0, 10.0, f32::NAN),
            WHITE,
        );
        assert!(matches!(nan, Err(RenderError::InvalidViewport(_))));
        let huge = render_cpu(
            &doc,
            page,
            Viewport::from_origin(100_000.0, 100_000.0, 1.0),
            WHITE,
        );
        assert!(matches!(huge, Err(RenderError::InvalidViewport(_))));
    }

    #[test]
    fn renders_image_fill_fit_tile_and_opacity() {
        let (mut doc, page) = document();
        doc.insert_image("checker", Arc::<[u8]>::from(checker_png()));

        add_image_rect(
            &mut doc,
            page,
            10.0,
            10.0,
            42.0,
            42.0,
            "checker",
            ImageScaleMode::Fill,
            1.0,
        );
        let fill = render_cpu(&doc, page, Viewport::from_origin(60.0, 60.0, 1.0), WHITE).unwrap();
        assert_pixel_near(&fill, 20, 20, [255, 0, 0, 255], 4);
        assert_pixel_near(&fill, 41, 20, [0, 255, 0, 255], 4);
        assert_pixel_near(&fill, 20, 41, [0, 0, 255, 255], 4);
        assert_pixel_near(&fill, 41, 41, [255, 255, 0, 255], 4);
        assert_pixel(&fill, 5, 5, [255, 255, 255, 255]);
        assert_pixel(&fill, 55, 55, [255, 255, 255, 255]);

        let (mut fit_doc, fit_page) = document();
        fit_doc.insert_image("checker", Arc::<[u8]>::from(checker_png()));
        add_image_rect(
            &mut fit_doc,
            fit_page,
            10.0,
            10.0,
            82.0,
            42.0,
            "checker",
            ImageScaleMode::Fit,
            1.0,
        );
        let fit = render_cpu(
            &fit_doc,
            fit_page,
            Viewport::from_origin(100.0, 60.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel(&fit, 20, 20, [255, 255, 255, 255]);
        assert_pixel(&fit, 80, 20, [255, 255, 255, 255]);
        assert_pixel_near(&fit, 40, 20, [255, 0, 0, 255], 4);
        assert_pixel_near(&fit, 61, 20, [0, 255, 0, 255], 4);
        assert_pixel_near(&fit, 40, 41, [0, 0, 255, 255], 4);
        assert_pixel_near(&fit, 61, 41, [255, 255, 0, 255], 4);

        let (mut tile_doc, tile_page) = document();
        tile_doc.insert_image("checker", Arc::<[u8]>::from(checker_png()));
        add_image_rect(
            &mut tile_doc,
            tile_page,
            10.0,
            10.0,
            8.0,
            8.0,
            "checker",
            ImageScaleMode::Tile,
            1.0,
        );
        let tile = render_cpu(
            &tile_doc,
            tile_page,
            Viewport::from_origin(30.0, 30.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel(&tile, 10, 10, [255, 0, 0, 255]);
        assert_pixel(&tile, 11, 10, [0, 255, 0, 255]);
        assert_pixel(&tile, 12, 10, [255, 0, 0, 255]);
        assert_pixel(&tile, 10, 11, [0, 0, 255, 255]);
        assert_pixel(&tile, 11, 11, [255, 255, 0, 255]);

        let (mut crop_doc, crop_page) = document();
        crop_doc.insert_image("checker", Arc::<[u8]>::from(checker_png()));
        add_image_rect(
            &mut crop_doc,
            crop_page,
            10.0,
            10.0,
            82.0,
            18.0,
            "checker",
            ImageScaleMode::Crop,
            1.0,
        );
        let crop = render_cpu(
            &crop_doc,
            crop_page,
            Viewport::from_origin(100.0, 40.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel_near(&crop, 30, 14, [255, 0, 0, 255], 4);
        assert_pixel_near(&crop, 71, 14, [0, 255, 0, 255], 4);
        assert_pixel_near(&crop, 30, 23, [0, 0, 255, 255], 4);
        assert_pixel_near(&crop, 71, 23, [255, 255, 0, 255], 4);

        let (mut opacity_doc, opacity_page) = document();
        opacity_doc.insert_image("checker", Arc::<[u8]>::from(checker_png()));
        let faded = add_image_rect(
            &mut opacity_doc,
            opacity_page,
            10.0,
            10.0,
            42.0,
            42.0,
            "checker",
            ImageScaleMode::Fill,
            1.0,
        );
        opacity_doc.set_opacity(faded, 0.5).unwrap();
        let faded_image = render_cpu(
            &opacity_doc,
            opacity_page,
            Viewport::from_origin(60.0, 60.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel_near(&faded_image, 20, 20, [255, 128, 128, 255], 4);
    }

    #[test]
    fn skips_missing_and_broken_images() {
        let (mut doc, page) = document();
        add_image_rect(
            &mut doc,
            page,
            10.0,
            10.0,
            20.0,
            20.0,
            "missing",
            ImageScaleMode::Fill,
            1.0,
        );
        doc.insert_image("broken", Arc::<[u8]>::from(b"not a png".as_slice()));
        add_image_rect(
            &mut doc,
            page,
            40.0,
            10.0,
            20.0,
            20.0,
            "broken",
            ImageScaleMode::Fill,
            1.0,
        );
        let image = render_cpu(&doc, page, Viewport::from_origin(80.0, 50.0, 1.0), WHITE).unwrap();
        assert!(
            image
                .pixels()
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| *pixel == [255, 255, 255, 255])
        );
        let mut renderer = CpuRenderer::new_without_system_fonts();
        let scene = renderer
            .build_scene(&doc, page, Viewport::from_origin(80.0, 50.0, 1.0), WHITE)
            .unwrap();
        assert!(scene.ops.is_empty());
        assert!(scene.images.is_empty());
    }

    #[test]
    fn renders_single_image_node_in_isolation() {
        let (mut doc, page) = document();
        doc.insert_image("checker", Arc::<[u8]>::from(checker_png()));
        add_rect(&mut doc, page, 0.0, 0.0, 20.0, 20.0, RED);
        let image_node = add_image_rect(
            &mut doc,
            page,
            20.0,
            0.0,
            22.0,
            22.0,
            "checker",
            ImageScaleMode::Fill,
            1.0,
        );
        let image = render_node_cpu(
            &doc,
            page,
            image_node,
            Viewport::from_origin(42.0, 22.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel(&image, 5, 5, [255, 255, 255, 255]);
        assert_pixel_near(&image, 25, 5, [255, 0, 0, 255], 4);
        assert_pixel_near(&image, 36, 5, [0, 255, 0, 255], 4);
        assert_pixel_near(&image, 25, 16, [0, 0, 255, 255], 4);
        assert_pixel_near(&image, 36, 16, [255, 255, 0, 255], 4);
    }

    #[test]
    fn reusable_renderer_caches_across_frames_without_changing_pixels() {
        let mut renderer = CpuRenderer::new_without_system_fonts();
        let families = renderer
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
        let frame = add_node(
            &mut doc,
            page,
            NodeKind::Frame,
            "Clip",
            Transform::new(4.0, 4.0, 120.0, 90.0),
        );
        doc.set_clip_content(frame, true).unwrap();
        add_image_rect(
            &mut doc,
            frame,
            0.0,
            0.0,
            80.0,
            80.0,
            "checker",
            ImageScaleMode::Fill,
            1.0,
        );
        add_rect(&mut doc, frame, 10.0, 10.0, 30.0, 20.0, RED);
        let text = add_node(
            &mut doc,
            page,
            NodeKind::Text,
            "Label",
            Transform::new(12.0, 12.0, 180.0, 30.0),
        );
        doc.set_text(
            text,
            TextPayload {
                content: "Cached Glyphs".into(),
                font_family: family.into(),
                font_size: 18.0,
                font_weight: 400,
                ..TextPayload::default()
            },
        )
        .unwrap();
        doc.set_fills(text, vec![Paint::solid(BLACK)]).unwrap();
        let viewport = Viewport::from_origin(160.0, 110.0, 1.0);
        let scene = renderer.build_scene(&doc, page, viewport, WHITE).unwrap();
        let first = renderer.render_scene(&scene).unwrap();
        let second = renderer.render_scene(&scene).unwrap();
        assert_eq!(first, second);
        let fresh = render_scene_cpu(&scene).unwrap();
        assert_eq!(first, fresh);

        let other_scene = renderer
            .build_scene(
                &doc,
                page,
                Viewport::from_origin(160.0, 110.0, 2.0),
                Color::new(0.2, 0.4, 0.6, 1.0),
            )
            .unwrap();
        let cached_other = renderer.render_scene(&other_scene).unwrap();
        let fresh_other = render_scene_cpu(&other_scene).unwrap();
        assert_eq!(cached_other, fresh_other);
        let cached_back = renderer.render_scene(&scene).unwrap();
        assert_eq!(first, cached_back);
    }

    #[test]
    fn smoke_renders_one_thousand_rectangles() {
        let (mut doc, page) = document();
        for index in 0..1000u32 {
            let x = f32::from(u16::try_from(index % 40).unwrap()) * 20.0;
            let y = f32::from(u16::try_from(index / 40).unwrap()) * 24.0;
            let color = Color::new(
                (index % 7) as f32 / 7.0,
                (index % 11) as f32 / 11.0,
                (index % 13) as f32 / 13.0,
                1.0,
            );
            add_rect(&mut doc, page, x, y, 16.0, 16.0, color);
        }
        let started = Instant::now();
        let image =
            render_cpu(&doc, page, Viewport::from_origin(800.0, 600.0, 1.0), WHITE).unwrap();
        let elapsed = started.elapsed();
        eprintln!("CPU 1000 rectangles rendered in {elapsed:?}");
        assert_eq!((image.width(), image.height()), (800, 600));
        assert!(
            image
                .pixels()
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| *pixel != [255, 255, 255, 255])
        );
    }
}
