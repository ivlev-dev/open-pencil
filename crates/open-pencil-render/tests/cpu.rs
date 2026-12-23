#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Instant;

    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use open_pencil_graph::{
        BlendMode, Blur, BoxShadow, Color, CornerRadii, DataValue, DitherEffect, DitherPattern,
        Document, DocumentKind, Effect, GlassEffect, GradientStop, ImageAdjustments, ImagePaint,
        ImageScaleMode, MaskType, MeshGradientPaint, MeshGradientPoint, NodeId, NodeKind,
        NoiseEffect, Paint, PaintKind, Point, ProgressiveBlur, ShaderLanguage, ShaderPaint,
        ShaderParam, SourceMetadata, Stroke, TextAlign, TextPayload, Transform, VectorNetwork,
    };
    use open_pencil_render::{
        CpuRenderer, MAX_IMAGE_BYTES, RenderError, RgbaImage, SceneBuilder, Viewport,
        decode_image_bytes, decode_image_data_url, decode_image_ref, render_cpu,
        render_cpu_with_engine, render_node_cpu, render_scene_cpu,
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
        reason = "test helper mirrors the rectangle position, size, reference, and mode explicitly"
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

    fn png_bytes(width: u32, height: u32, pixels: &[u8]) -> Vec<u8> {
        RgbaImage::from_pixels(width, height, pixels.to_vec())
            .unwrap()
            .to_png()
            .unwrap()
    }

    fn png_data_url(width: u32, height: u32, pixels: &[u8]) -> String {
        let png = png_bytes(width, height, pixels);
        format!("data:image/png;base64,{}", STANDARD.encode(png))
    }

    fn temp_png_path() -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "open-pencil-render-{}-{nanos}.png",
            std::process::id()
        ))
    }

    #[test]
    fn renders_drop_shadow_with_offset_spread_and_color() {
        let (mut doc, page) = document();
        let rect = add_rect(&mut doc, page, 40.0, 30.0, 40.0, 40.0, RED);
        doc.set_effects(
            rect,
            vec![Effect::DropShadow(BoxShadow {
                color: Color::new(0.0, 0.0, 0.0, 0.5),
                offset: Point::new(12.0, 0.0),
                blur: 0.0,
                spread: 4.0,
                visible: true,
            })],
        )
        .unwrap();
        let image =
            render_cpu(&doc, page, Viewport::from_origin(120.0, 100.0, 1.0), WHITE).unwrap();
        assert_pixel(&image, 60, 50, [255, 0, 0, 255]);
        assert_pixel_near(&image, 85, 50, [128, 128, 128, 255], 3);
        assert_pixel_near(&image, 94, 50, [128, 128, 128, 255], 3);
        assert_pixel(&image, 98, 50, [255, 255, 255, 255]);
        assert_pixel(&image, 30, 50, [255, 255, 255, 255]);
    }

    #[test]
    fn renders_inner_shadow_clipped_to_shape() {
        let (mut doc, page) = document();
        let rect = add_rect(&mut doc, page, 20.0, 20.0, 60.0, 60.0, WHITE);
        doc.set_effects(
            rect,
            vec![Effect::InnerShadow(BoxShadow {
                color: BLACK,
                offset: Point::new(0.0, 12.0),
                blur: 0.0,
                spread: 0.0,
                visible: true,
            })],
        )
        .unwrap();
        let image =
            render_cpu(&doc, page, Viewport::from_origin(100.0, 100.0, 1.0), WHITE).unwrap();
        assert_pixel(&image, 50, 26, [0, 0, 0, 255]);
        assert_pixel(&image, 50, 55, [255, 255, 255, 255]);
        assert_pixel(&image, 15, 26, [255, 255, 255, 255]);
        assert_pixel(&image, 50, 14, [255, 255, 255, 255]);
    }

    #[test]
    fn layer_blur_softens_shape_edges() {
        let (mut doc, page) = document();
        let rect = add_rect(&mut doc, page, 40.0, 40.0, 40.0, 40.0, RED);
        doc.set_effects(
            rect,
            vec![Effect::LayerBlur(Blur {
                radius: 8.0,
                visible: true,
            })],
        )
        .unwrap();
        let image =
            render_cpu(&doc, page, Viewport::from_origin(120.0, 120.0, 1.0), WHITE).unwrap();
        assert_pixel(&image, 60, 60, [255, 0, 0, 255]);
        let edge = image.pixel(40, 60).unwrap();
        assert!(
            edge[1] > 30 && edge[1] < 230,
            "blurred edge should be blended: {edge:?}"
        );
        let outside = image.pixel(35, 60).unwrap();
        assert!(
            outside[1] < 250,
            "blurred edge should spread outside the shape: {outside:?}"
        );
        assert_pixel(&image, 15, 60, [255, 255, 255, 255]);
    }

    #[test]
    fn background_blur_softens_content_behind_shape() {
        let (mut doc, page) = document();
        add_rect(&mut doc, page, 0.0, 0.0, 30.0, 60.0, RED);
        add_rect(&mut doc, page, 30.0, 0.0, 30.0, 60.0, BLUE);
        let glass = add_rect(
            &mut doc,
            page,
            5.0,
            10.0,
            50.0,
            40.0,
            Color::new(1.0, 1.0, 1.0, 0.01),
        );
        doc.set_effects(
            glass,
            vec![Effect::BackgroundBlur(Blur {
                radius: 8.0,
                visible: true,
            })],
        )
        .unwrap();
        let image = render_cpu(&doc, page, Viewport::from_origin(60.0, 60.0, 1.0), WHITE).unwrap();
        let behind = image.pixel(31, 30).unwrap();
        assert!(
            behind[0] > 20 && behind[2] > 20,
            "background blur should mix backdrop colors: {behind:?}"
        );
        let outside = image.pixel(31, 5).unwrap();
        assert!(
            outside[0] < 10 && outside[2] > 240,
            "backdrop outside the shape should stay sharp: {outside:?}"
        );
    }

    #[test]
    fn effects_are_clipped_to_ancestor_bounds() {
        let (mut doc, page) = document();
        let frame = add_node(
            &mut doc,
            page,
            NodeKind::Frame,
            "Clip",
            Transform::new(20.0, 20.0, 40.0, 40.0),
        );
        doc.set_clip_content(frame, true).unwrap();
        let rect = add_rect(&mut doc, frame, 10.0, 10.0, 20.0, 20.0, RED);
        doc.set_effects(
            rect,
            vec![Effect::DropShadow(BoxShadow {
                color: BLACK,
                offset: Point::new(20.0, 0.0),
                blur: 0.0,
                spread: 0.0,
                visible: true,
            })],
        )
        .unwrap();
        let image =
            render_cpu(&doc, page, Viewport::from_origin(100.0, 100.0, 1.0), WHITE).unwrap();
        assert_pixel(&image, 40, 40, [255, 0, 0, 255]);
        assert_pixel(&image, 55, 40, [0, 0, 0, 255]);
        assert_pixel(&image, 65, 40, [255, 255, 255, 255]);
    }

    #[test]
    fn effects_respect_node_opacity() {
        let (mut doc, page) = document();
        let rect = add_rect(&mut doc, page, 30.0, 30.0, 30.0, 30.0, RED);
        doc.set_opacity(rect, 0.5).unwrap();
        doc.set_effects(
            rect,
            vec![Effect::DropShadow(BoxShadow {
                color: BLACK,
                offset: Point::new(15.0, 0.0),
                blur: 0.0,
                spread: 0.0,
                visible: true,
            })],
        )
        .unwrap();
        let image =
            render_cpu(&doc, page, Viewport::from_origin(100.0, 100.0, 1.0), WHITE).unwrap();
        assert_pixel_near(&image, 35, 45, [255, 128, 128, 255], 3);
        assert_pixel_near(&image, 68, 45, [128, 128, 128, 255], 3);
        assert_pixel(&image, 25, 45, [255, 255, 255, 255]);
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
    fn renders_vector_svg_path_fill_rule_stroke_and_fallback() {
        let (mut doc, page) = document();
        let triangle = add_node(
            &mut doc,
            page,
            NodeKind::Vector,
            "Triangle",
            Transform::new(10.0, 10.0, 40.0, 40.0),
        );
        doc.set_fills(triangle, vec![Paint::solid(RED)]).unwrap();
        doc.set_plugin_value(
            triangle,
            "svg.path",
            DataValue::String(String::from("M 0 0 L 40 0 L 0 40 Z")),
        )
        .unwrap();
        let image = render_cpu(&doc, page, Viewport::from_origin(60.0, 60.0, 1.0), WHITE).unwrap();
        assert_pixel(&image, 15, 15, [255, 0, 0, 255]);
        assert_pixel(&image, 35, 15, [255, 0, 0, 255]);
        assert_pixel(&image, 15, 35, [255, 0, 0, 255]);
        assert_pixel(&image, 45, 45, [255, 255, 255, 255]);
        assert_pixel(&image, 45, 25, [255, 255, 255, 255]);

        let (mut evenodd_doc, evenodd_page) = document();
        let ring = add_node(
            &mut evenodd_doc,
            evenodd_page,
            NodeKind::Vector,
            "Ring",
            Transform::new(10.0, 10.0, 40.0, 40.0),
        );
        evenodd_doc
            .set_fills(ring, vec![Paint::solid(RED)])
            .unwrap();
        evenodd_doc
            .set_plugin_value(
                ring,
                "svg.path",
                DataValue::String(String::from(
                    "M 0 0 H 40 V 40 H 0 Z M 10 10 H 30 V 30 H 10 Z",
                )),
            )
            .unwrap();
        evenodd_doc
            .set_plugin_value(
                ring,
                "svg.fill_rule",
                DataValue::String(String::from("evenodd")),
            )
            .unwrap();
        let ring_image = render_cpu(
            &evenodd_doc,
            evenodd_page,
            Viewport::from_origin(60.0, 60.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel(&ring_image, 15, 15, [255, 0, 0, 255]);
        assert_pixel(&ring_image, 30, 30, [255, 255, 255, 255]);

        let (mut stroke_doc, stroke_page) = document();
        let line = add_node(
            &mut stroke_doc,
            stroke_page,
            NodeKind::Vector,
            "Line",
            Transform::new(10.0, 10.0, 40.0, 40.0),
        );
        stroke_doc
            .set_strokes(line, vec![Stroke::solid(BLUE, 4.0)])
            .unwrap();
        stroke_doc
            .set_plugin_value(
                line,
                "svg.path",
                DataValue::String(String::from("M 0 20 L 40 20")),
            )
            .unwrap();
        let stroke_image = render_cpu(
            &stroke_doc,
            stroke_page,
            Viewport::from_origin(60.0, 60.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel(&stroke_image, 30, 30, [0, 0, 255, 255]);
        assert_pixel(&stroke_image, 30, 50, [255, 255, 255, 255]);

        let (mut fallback_doc, fallback_page) = document();
        let vector = add_node(
            &mut fallback_doc,
            fallback_page,
            NodeKind::Vector,
            "Fallback",
            Transform::new(10.0, 10.0, 40.0, 40.0),
        );
        fallback_doc
            .set_fills(vector, vec![Paint::solid(GREEN)])
            .unwrap();
        let fallback_image = render_cpu(
            &fallback_doc,
            fallback_page,
            Viewport::from_origin(60.0, 60.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel(&fallback_image, 15, 15, [0, 255, 0, 255]);
        assert_pixel(&fallback_image, 45, 45, [0, 255, 0, 255]);
    }

    #[test]
    fn renders_vector_network_cubic_evenodd_and_stroke() {
        let (mut doc, page) = document();
        let cubic = add_node(
            &mut doc,
            page,
            NodeKind::Vector,
            "Cubic",
            Transform::new(10.0, 10.0, 40.0, 40.0),
        );
        doc.set_fills(cubic, vec![Paint::solid(RED)]).unwrap();
        let network =
            VectorNetwork::from_svg_path("M 0 20 C 0 5 15 0 20 0 L 40 20 L 20 40 Z").unwrap();
        doc.set_vector_network(cubic, Some(network)).unwrap();
        let image = render_cpu(&doc, page, Viewport::from_origin(60.0, 60.0, 1.0), WHITE).unwrap();
        assert_pixel_near(&image, 30, 30, [255, 0, 0, 255], 2);
        assert_pixel(&image, 45, 45, [255, 255, 255, 255]);

        let (mut evenodd_doc, evenodd_page) = document();
        let ring = add_node(
            &mut evenodd_doc,
            evenodd_page,
            NodeKind::Vector,
            "Ring",
            Transform::new(10.0, 10.0, 40.0, 40.0),
        );
        evenodd_doc
            .set_fills(ring, vec![Paint::solid(RED)])
            .unwrap();
        let ring_network =
            VectorNetwork::from_svg_path("M 0 0 H 40 V 40 H 0 Z M 10 10 H 30 V 30 H 10 Z").unwrap();
        evenodd_doc
            .set_vector_network(ring, Some(ring_network))
            .unwrap();
        evenodd_doc
            .set_plugin_value(
                ring,
                "svg.fill_rule",
                DataValue::String(String::from("evenodd")),
            )
            .unwrap();
        let ring_image = render_cpu(
            &evenodd_doc,
            evenodd_page,
            Viewport::from_origin(60.0, 60.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel_near(&ring_image, 15, 15, [255, 0, 0, 255], 2);
        assert_pixel(&ring_image, 30, 30, [255, 255, 255, 255]);

        let (mut stroke_doc, stroke_page) = document();
        let curve = add_node(
            &mut stroke_doc,
            stroke_page,
            NodeKind::Vector,
            "Curve",
            Transform::new(10.0, 10.0, 40.0, 40.0),
        );
        stroke_doc
            .set_strokes(curve, vec![Stroke::solid(BLUE, 4.0)])
            .unwrap();
        let curve_network = VectorNetwork::from_svg_path("M 0 20 C 0 0 40 0 40 20").unwrap();
        stroke_doc
            .set_vector_network(curve, Some(curve_network))
            .unwrap();
        let stroke_image = render_cpu(
            &stroke_doc,
            stroke_page,
            Viewport::from_origin(60.0, 60.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel_near(&stroke_image, 30, 15, [0, 0, 255, 255], 16);
        assert_pixel(&stroke_image, 30, 50, [255, 255, 255, 255]);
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
    fn document_missing_and_broken_images_render_placeholder() {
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
        );
        let image = render_cpu(&doc, page, Viewport::from_origin(80.0, 50.0, 1.0), WHITE).unwrap();
        assert_pixel_near(&image, 20, 20, [209, 209, 209, 255], 2);
        assert_pixel_near(&image, 50, 20, [209, 209, 209, 255], 2);
        let mut renderer = CpuRenderer::new_without_system_fonts();
        let scene = renderer
            .build_scene(&doc, page, Viewport::from_origin(80.0, 50.0, 1.0), WHITE)
            .unwrap();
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
    #[test]
    fn renders_all_blend_mode_variants() {
        let modes = [
            BlendMode::Normal,
            BlendMode::Multiply,
            BlendMode::Screen,
            BlendMode::Overlay,
            BlendMode::Darken,
            BlendMode::Lighten,
            BlendMode::ColorDodge,
            BlendMode::ColorBurn,
            BlendMode::HardLight,
            BlendMode::SoftLight,
            BlendMode::Difference,
            BlendMode::Exclusion,
            BlendMode::Hue,
            BlendMode::Saturation,
            BlendMode::Color,
            BlendMode::Luminosity,
            BlendMode::PassThrough,
        ];
        for mode in modes {
            let (mut doc, page) = document();
            add_rect(&mut doc, page, 0.0, 0.0, 40.0, 40.0, RED);
            let top = add_rect(&mut doc, page, 0.0, 0.0, 40.0, 40.0, BLUE);
            doc.set_blend_mode(top, mode).unwrap();
            let image =
                render_cpu(&doc, page, Viewport::from_origin(40.0, 40.0, 1.0), WHITE).unwrap();
            let pixel = image.pixel(20, 20).unwrap();
            assert_eq!(pixel[3], 255, "mode {mode:?} produced transparent pixel");
            assert_ne!(pixel, [255, 255, 255, 255], "mode {mode:?} drew nothing");
        }
    }

    #[test]
    fn applies_blend_modes_to_fills_strokes_shadows_and_opacity() {
        let (mut doc, page) = document();
        add_rect(&mut doc, page, 0.0, 0.0, 100.0, 100.0, RED);
        let top = add_rect(&mut doc, page, 0.0, 0.0, 100.0, 100.0, BLUE);
        doc.set_blend_mode(top, BlendMode::Multiply).unwrap();
        let image =
            render_cpu(&doc, page, Viewport::from_origin(100.0, 100.0, 1.0), WHITE).unwrap();
        assert_pixel(&image, 50, 50, [0, 0, 0, 255]);

        let (mut screen_doc, screen_page) = document();
        add_rect(&mut screen_doc, screen_page, 0.0, 0.0, 100.0, 100.0, RED);
        let screen = add_rect(&mut screen_doc, screen_page, 0.0, 0.0, 100.0, 100.0, BLUE);
        screen_doc
            .set_blend_mode(screen, BlendMode::Screen)
            .unwrap();
        let screen_image = render_cpu(
            &screen_doc,
            screen_page,
            Viewport::from_origin(100.0, 100.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel(&screen_image, 50, 50, [255, 0, 255, 255]);

        let (mut opacity_doc, opacity_page) = document();
        add_rect(&mut opacity_doc, opacity_page, 0.0, 0.0, 100.0, 100.0, BLUE);
        let faded = add_rect(&mut opacity_doc, opacity_page, 20.0, 20.0, 60.0, 60.0, RED);
        opacity_doc
            .set_blend_mode(faded, BlendMode::Multiply)
            .unwrap();
        opacity_doc.set_opacity(faded, 0.5).unwrap();
        let opacity_image = render_cpu(
            &opacity_doc,
            opacity_page,
            Viewport::from_origin(100.0, 100.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel_near(&opacity_image, 50, 50, [0, 0, 128, 255], 3);

        let (mut stroke_doc, stroke_page) = document();
        add_rect(&mut stroke_doc, stroke_page, 10.0, 10.0, 80.0, 80.0, RED);
        let outline = add_node(
            &mut stroke_doc,
            stroke_page,
            NodeKind::Rectangle,
            "Outline",
            Transform::new(30.0, 30.0, 40.0, 40.0),
        );
        stroke_doc
            .set_strokes(outline, vec![Stroke::solid(BLUE, 8.0)])
            .unwrap();
        stroke_doc
            .set_blend_mode(outline, BlendMode::Multiply)
            .unwrap();
        let stroke_image = render_cpu(
            &stroke_doc,
            stroke_page,
            Viewport::from_origin(100.0, 100.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel(&stroke_image, 30, 50, [0, 0, 0, 255]);
        assert_pixel(&stroke_image, 50, 50, [255, 0, 0, 255]);

        let (mut shadow_doc, shadow_page) = document();
        add_rect(&mut shadow_doc, shadow_page, 0.0, 0.0, 100.0, 60.0, BLUE);
        let caster = add_rect(&mut shadow_doc, shadow_page, 10.0, 10.0, 30.0, 30.0, RED);
        shadow_doc
            .set_blend_mode(caster, BlendMode::Multiply)
            .unwrap();
        shadow_doc
            .set_effects(
                caster,
                vec![Effect::DropShadow(BoxShadow {
                    color: Color::new(1.0, 1.0, 0.0, 1.0),
                    offset: Point::new(40.0, 0.0),
                    blur: 0.0,
                    spread: 0.0,
                    visible: true,
                })],
            )
            .unwrap();
        let shadow_image = render_cpu(
            &shadow_doc,
            shadow_page,
            Viewport::from_origin(100.0, 60.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel(&shadow_image, 60, 25, [0, 0, 0, 255]);
    }

    #[test]
    fn applies_blend_mode_to_text_glyphs() {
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
        doc.set_text(
            text,
            TextPayload {
                content: "Hello".into(),
                font_family: family.into(),
                font_size: 32.0,
                font_weight: 400,
                align: TextAlign::Left,
                ..TextPayload::default()
            },
        )
        .unwrap();
        doc.set_fills(text, vec![Paint::solid(BLACK)]).unwrap();
        let viewport = Viewport::from_origin(240.0, 80.0, 1.0);
        let normal = renderer
            .render_document(&doc, page, viewport, WHITE)
            .unwrap();
        let normal_dark = normal
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[0] < 128 && pixel[1] < 128 && pixel[2] < 128)
            .count();
        assert!(normal_dark > 100);
        doc.set_blend_mode(text, BlendMode::Screen).unwrap();
        let screened = renderer
            .render_document(&doc, page, viewport, WHITE)
            .unwrap();
        let screened_dark = screened
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[0] < 128 && pixel[1] < 128 && pixel[2] < 128)
            .count();
        assert_eq!(screened_dark, 0);
    }

    #[test]
    fn renders_masks_as_sibling_clip_with_mask_types() {
        let (mut doc, page) = document();
        add_rect(&mut doc, page, 80.0, 10.0, 20.0, 20.0, GREEN);
        let mask = add_node(
            &mut doc,
            page,
            NodeKind::Ellipse,
            "Mask",
            Transform::new(20.0, 20.0, 40.0, 40.0),
        );
        doc.set_fills(mask, vec![Paint::solid(RED)]).unwrap();
        doc.set_is_mask(mask, true).unwrap();
        add_rect(&mut doc, page, 0.0, 0.0, 100.0, 100.0, BLUE);
        let image =
            render_cpu(&doc, page, Viewport::from_origin(100.0, 100.0, 1.0), WHITE).unwrap();
        assert_pixel(&image, 40, 40, [0, 0, 255, 255]);
        assert_pixel(&image, 21, 21, [255, 255, 255, 255]);
        assert_pixel(&image, 5, 5, [255, 255, 255, 255]);
        assert_pixel(&image, 90, 20, [0, 255, 0, 255]);

        let (mut alpha_doc, alpha_page) = document();
        let alpha_mask = add_rect(
            &mut alpha_doc,
            alpha_page,
            20.0,
            20.0,
            60.0,
            60.0,
            Color::new(1.0, 1.0, 1.0, 0.5),
        );
        alpha_doc.set_is_mask(alpha_mask, true).unwrap();
        alpha_doc
            .set_mask_type(alpha_mask, MaskType::Alpha)
            .unwrap();
        add_rect(&mut alpha_doc, alpha_page, 0.0, 0.0, 100.0, 100.0, BLUE);
        let alpha_image = render_cpu(
            &alpha_doc,
            alpha_page,
            Viewport::from_origin(100.0, 100.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel_near(&alpha_image, 50, 50, [128, 128, 255, 255], 3);

        let (mut vector_doc, vector_page) = document();
        let vector_mask = add_rect(
            &mut vector_doc,
            vector_page,
            20.0,
            20.0,
            60.0,
            60.0,
            Color::new(1.0, 0.0, 0.0, 0.1),
        );
        vector_doc.set_is_mask(vector_mask, true).unwrap();
        vector_doc
            .set_mask_type(vector_mask, MaskType::Vector)
            .unwrap();
        add_rect(&mut vector_doc, vector_page, 0.0, 0.0, 100.0, 100.0, BLUE);
        let vector_image = render_cpu(
            &vector_doc,
            vector_page,
            Viewport::from_origin(100.0, 100.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel(&vector_image, 50, 50, [0, 0, 255, 255]);

        let (mut luma_doc, luma_page) = document();
        let luma_mask = add_rect(
            &mut luma_doc,
            luma_page,
            20.0,
            20.0,
            60.0,
            60.0,
            Color::new(0.5, 0.5, 0.5, 1.0),
        );
        luma_doc.set_is_mask(luma_mask, true).unwrap();
        luma_doc
            .set_mask_type(luma_mask, MaskType::Luminance)
            .unwrap();
        add_rect(&mut luma_doc, luma_page, 0.0, 0.0, 100.0, 100.0, BLUE);
        let luma_image = render_cpu(
            &luma_doc,
            luma_page,
            Viewport::from_origin(100.0, 100.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel_near(&luma_image, 50, 50, [128, 128, 255, 255], 4);
    }

    #[test]
    fn clips_children_to_rotated_frame_polygon() {
        let (mut doc, page) = document();
        let frame = add_node(
            &mut doc,
            page,
            NodeKind::Frame,
            "RotatedClip",
            Transform::new(30.0, 30.0, 40.0, 40.0).with_rotation(45.0),
        );
        doc.set_clip_content(frame, true).unwrap();
        add_rect(&mut doc, frame, -20.0, -20.0, 80.0, 80.0, RED);
        let image =
            render_cpu(&doc, page, Viewport::from_origin(100.0, 100.0, 1.0), WHITE).unwrap();
        assert_pixel(&image, 50, 50, [255, 0, 0, 255]);
        assert_pixel(&image, 50, 25, [255, 0, 0, 255]);
        assert_pixel(&image, 30, 30, [255, 255, 255, 255]);
        assert_pixel(&image, 72, 28, [255, 255, 255, 255]);
    }

    #[test]
    fn isolates_opacity_groups_before_compositing() {
        let (mut doc, page) = document();
        add_rect(&mut doc, page, 0.0, 0.0, 100.0, 100.0, BLUE);
        let group = add_node(
            &mut doc,
            page,
            NodeKind::Frame,
            "Group",
            Transform::new(0.0, 0.0, 100.0, 100.0),
        );
        doc.set_opacity(group, 0.5).unwrap();
        let child = add_rect(&mut doc, group, 0.0, 0.0, 100.0, 100.0, RED);
        doc.set_blend_mode(child, BlendMode::Multiply).unwrap();
        let image =
            render_cpu(&doc, page, Viewport::from_origin(100.0, 100.0, 1.0), WHITE).unwrap();
        assert_pixel_near(&image, 50, 50, [128, 0, 128, 255], 3);
    }

    #[test]
    fn decodes_png_bytes_data_url_base64_and_path() {
        let pixels = vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ];
        let png = png_bytes(2, 2, &pixels);
        let decoded = decode_image_bytes(&png).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (2, 2));
        assert_eq!(decoded.pixels(), pixels.as_slice());

        let url = format!("data:image/png;base64,{}", STANDARD.encode(&png));
        let from_url = decode_image_data_url(&url).unwrap();
        assert_eq!(from_url.pixels(), pixels.as_slice());
        assert_eq!(decode_image_ref(&url).unwrap().pixels(), pixels.as_slice());
        let from_prefix = decode_image_ref(&format!("base64:{}", STANDARD.encode(&png))).unwrap();
        assert_eq!(from_prefix.pixels(), pixels.as_slice());
        let from_raw = decode_image_ref(&STANDARD.encode(&png)).unwrap();
        assert_eq!(from_raw.pixels(), pixels.as_slice());

        let path = temp_png_path();
        std::fs::write(&path, &png).unwrap();
        let from_path = decode_image_ref(path.to_str().unwrap()).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(from_path.pixels(), pixels.as_slice());

        assert!(decode_image_bytes(b"not an image").is_err());
        assert!(decode_image_ref("").is_err());
    }

    #[test]
    fn renders_image_fill_fit_crop_and_tile_modes() {
        let checker = png_data_url(
            2,
            2,
            &[
                255, 0, 0, 255, 0, 0, 255, 255, 255, 0, 0, 255, 0, 0, 255, 255,
            ],
        );
        let two_tone = png_data_url(2, 1, &[255, 0, 0, 255, 0, 0, 255, 255]);

        let (mut fill_doc, fill_page) = document();
        add_image_rect(
            &mut fill_doc,
            fill_page,
            0.0,
            0.0,
            40.0,
            40.0,
            &checker,
            ImageScaleMode::Fill,
        );
        let fill = render_cpu(
            &fill_doc,
            fill_page,
            Viewport::from_origin(40.0, 40.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel_near(&fill, 10, 10, [255, 0, 0, 255], 16);
        assert_pixel_near(&fill, 30, 10, [0, 0, 255, 255], 16);
        assert_pixel_near(&fill, 10, 30, [255, 0, 0, 255], 16);
        assert_pixel_near(&fill, 30, 30, [0, 0, 255, 255], 16);

        let (mut fit_doc, fit_page) = document();
        add_image_rect(
            &mut fit_doc,
            fit_page,
            0.0,
            0.0,
            40.0,
            30.0,
            &checker,
            ImageScaleMode::Fit,
        );
        let fit = render_cpu(
            &fit_doc,
            fit_page,
            Viewport::from_origin(40.0, 30.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel_near(&fit, 12, 15, [255, 0, 0, 255], 16);
        assert_pixel_near(&fit, 28, 15, [0, 0, 255, 255], 16);
        assert_pixel(&fit, 2, 15, [255, 255, 255, 255]);
        assert_pixel(&fit, 38, 15, [255, 255, 255, 255]);

        let (mut crop_doc, crop_page) = document();
        add_image_rect(
            &mut crop_doc,
            crop_page,
            0.0,
            0.0,
            20.0,
            40.0,
            &checker,
            ImageScaleMode::Crop,
        );
        let crop = render_cpu(
            &crop_doc,
            crop_page,
            Viewport::from_origin(20.0, 40.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel_near(&crop, 5, 10, [255, 0, 0, 255], 20);
        assert_pixel_near(&crop, 15, 30, [0, 0, 255, 255], 20);

        let (mut tile_doc, tile_page) = document();
        add_image_rect(
            &mut tile_doc,
            tile_page,
            0.0,
            0.0,
            4.0,
            2.0,
            &two_tone,
            ImageScaleMode::Tile,
        );
        let tile = render_cpu(
            &tile_doc,
            tile_page,
            Viewport::from_origin(4.0, 2.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel(&tile, 0, 1, [255, 0, 0, 255]);
        assert_pixel(&tile, 1, 1, [0, 0, 255, 255]);
        assert_pixel(&tile, 2, 1, [255, 0, 0, 255]);
        assert_pixel(&tile, 3, 1, [0, 0, 255, 255]);
    }

    #[test]
    fn image_paint_respects_opacity_blend_and_clip() {
        let red = png_data_url(1, 1, &[255, 0, 0, 255]);

        let (mut opacity_doc, opacity_page) = document();
        let node = add_image_rect(
            &mut opacity_doc,
            opacity_page,
            10.0,
            10.0,
            20.0,
            20.0,
            &red,
            ImageScaleMode::Fill,
        );
        opacity_doc
            .set_fills(
                node,
                vec![Paint {
                    kind: PaintKind::Image(ImagePaint {
                        image_ref: red.as_str().into(),
                        scale_mode: ImageScaleMode::Fill,
                        adjustments: ImageAdjustments::IDENTITY,
                    }),
                    opacity: 0.5,
                    visible: true,
                }],
            )
            .unwrap();
        let opacity = render_cpu(
            &opacity_doc,
            opacity_page,
            Viewport::from_origin(40.0, 40.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel_near(&opacity, 20, 20, [255, 128, 128, 255], 3);

        let (mut blend_doc, blend_page) = document();
        let blended = add_image_rect(
            &mut blend_doc,
            blend_page,
            5.0,
            5.0,
            20.0,
            20.0,
            &red,
            ImageScaleMode::Fill,
        );
        blend_doc
            .set_blend_mode(blended, BlendMode::Multiply)
            .unwrap();
        let blend = render_cpu(
            &blend_doc,
            blend_page,
            Viewport::from_origin(30.0, 30.0, 1.0),
            Color::from_rgb8(0, 255, 0),
        )
        .unwrap();
        assert_pixel_near(&blend, 15, 15, [0, 0, 0, 255], 3);
        assert_pixel_near(&blend, 2, 2, [0, 255, 0, 255], 3);

        let (mut clip_doc, clip_page) = document();
        let frame = add_node(
            &mut clip_doc,
            clip_page,
            NodeKind::Frame,
            "Clip",
            Transform::new(10.0, 10.0, 20.0, 20.0),
        );
        clip_doc.set_clip_content(frame, true).unwrap();
        add_image_rect(
            &mut clip_doc,
            frame,
            0.0,
            0.0,
            40.0,
            40.0,
            &red,
            ImageScaleMode::Fill,
        );
        let clipped = render_cpu(
            &clip_doc,
            clip_page,
            Viewport::from_origin(60.0, 60.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel(&clipped, 15, 15, [255, 0, 0, 255]);
        assert_pixel(&clipped, 35, 15, [255, 255, 255, 255]);
        assert_pixel(&clipped, 5, 15, [255, 255, 255, 255]);
    }

    #[test]
    fn image_adjustments_apply_brightness_saturation_and_hue() {
        let white = png_data_url(1, 1, &[255, 255, 255, 255]);
        let (mut dark_doc, dark_page) = document();
        let dark = add_image_rect(
            &mut dark_doc,
            dark_page,
            0.0,
            0.0,
            10.0,
            10.0,
            &white,
            ImageScaleMode::Fill,
        );
        dark_doc
            .set_fills(
                dark,
                vec![Paint {
                    kind: PaintKind::Image(ImagePaint {
                        image_ref: white.as_str().into(),
                        scale_mode: ImageScaleMode::Fill,
                        adjustments: ImageAdjustments {
                            brightness: -1.0,
                            ..ImageAdjustments::IDENTITY
                        },
                    }),
                    opacity: 1.0,
                    visible: true,
                }],
            )
            .unwrap();
        let dark_image = render_cpu(
            &dark_doc,
            dark_page,
            Viewport::from_origin(10.0, 10.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel_near(&dark_image, 5, 5, [0, 0, 0, 255], 2);

        let red = png_data_url(1, 1, &[255, 0, 0, 255]);
        let (mut gray_doc, gray_page) = document();
        let gray = add_image_rect(
            &mut gray_doc,
            gray_page,
            0.0,
            0.0,
            10.0,
            10.0,
            &red,
            ImageScaleMode::Fill,
        );
        gray_doc
            .set_fills(
                gray,
                vec![Paint {
                    kind: PaintKind::Image(ImagePaint {
                        image_ref: red.as_str().into(),
                        scale_mode: ImageScaleMode::Fill,
                        adjustments: ImageAdjustments {
                            saturation: -1.0,
                            ..ImageAdjustments::IDENTITY
                        },
                    }),
                    opacity: 1.0,
                    visible: true,
                }],
            )
            .unwrap();
        let gray_image = render_cpu(
            &gray_doc,
            gray_page,
            Viewport::from_origin(10.0, 10.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel_near(&gray_image, 5, 5, [54, 54, 54, 255], 3);

        let hue = png_data_url(1, 1, &[255, 0, 0, 255]);
        let (mut hue_doc, hue_page) = document();
        let hue_node = add_image_rect(
            &mut hue_doc,
            hue_page,
            0.0,
            0.0,
            10.0,
            10.0,
            &hue,
            ImageScaleMode::Fill,
        );
        hue_doc
            .set_fills(
                hue_node,
                vec![Paint {
                    kind: PaintKind::Image(ImagePaint {
                        image_ref: hue.as_str().into(),
                        scale_mode: ImageScaleMode::Fill,
                        adjustments: ImageAdjustments {
                            hue: 120.0,
                            ..ImageAdjustments::IDENTITY
                        },
                    }),
                    opacity: 1.0,
                    visible: true,
                }],
            )
            .unwrap();
        let hue_image = render_cpu(
            &hue_doc,
            hue_page,
            Viewport::from_origin(10.0, 10.0, 1.0),
            WHITE,
        )
        .unwrap();
        let pixel = hue_image.pixel(5, 5).unwrap();
        assert!(
            pixel[1] > pixel[0] && pixel[1] > pixel[2],
            "hue rotation should turn red toward green: {pixel:?}"
        );
    }

    #[test]
    fn missing_and_broken_images_render_placeholder() {
        let (mut missing_doc, missing_page) = document();
        add_image_rect(
            &mut missing_doc,
            missing_page,
            0.0,
            0.0,
            10.0,
            10.0,
            "missing-image-ref",
            ImageScaleMode::Fill,
        );
        let missing = render_cpu(
            &missing_doc,
            missing_page,
            Viewport::from_origin(10.0, 10.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel_near(&missing, 5, 5, [209, 209, 209, 255], 2);

        let broken = "data:image/png;base64,AAAA";
        let (mut broken_doc, broken_page) = document();
        add_image_rect(
            &mut broken_doc,
            broken_page,
            0.0,
            0.0,
            10.0,
            10.0,
            broken,
            ImageScaleMode::Fill,
        );
        let broken_image = render_cpu(
            &broken_doc,
            broken_page,
            Viewport::from_origin(10.0, 10.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel_near(&broken_image, 5, 5, [209, 209, 209, 255], 2);
    }

    #[test]
    fn image_decoding_enforces_dimension_and_size_limits() {
        let mut oversized = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut oversized, 16_385, 1);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&vec![0_u8; 16_385 * 4]).unwrap();
        }
        assert!(decode_image_bytes(&oversized).is_err());

        let path = temp_png_path();
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(u64::try_from(MAX_IMAGE_BYTES).unwrap() + 1)
            .unwrap();
        let reference = path.to_str().unwrap().to_owned();
        let result = decode_image_ref(&reference);
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(result, Err(RenderError::Image(_))));

        assert!(decode_image_bytes(&[0_u8; 64]).is_err());
    }

    #[test]
    fn scene_builder_pools_decoded_images_and_document_assets() {
        let pixels = vec![255, 0, 0, 255];
        let png = png_bytes(1, 1, &pixels);
        let (mut doc, page) = document();
        let image = add_image_rect(
            &mut doc,
            page,
            0.0,
            0.0,
            10.0,
            10.0,
            "asset://red",
            ImageScaleMode::Fill,
        );
        let _ = image;

        let mut builder = SceneBuilder::new();
        builder.register_image("asset://red", &png).unwrap();
        let mut engine = open_pencil_text::TextEngine::new_without_system_fonts();
        let first = builder
            .build(
                &doc,
                page,
                Viewport::from_origin(10.0, 10.0, 1.0),
                WHITE,
                &mut engine,
            )
            .unwrap();
        let second = builder
            .build(
                &doc,
                page,
                Viewport::from_origin(10.0, 10.0, 1.0),
                WHITE,
                &mut engine,
            )
            .unwrap();
        assert_eq!(first.images.len(), 1);
        assert!(std::sync::Arc::ptr_eq(
            first.images.get("asset://red").unwrap(),
            second.images.get("asset://red").unwrap()
        ));
        let rendered = render_scene_cpu(&first).unwrap();
        assert_pixel(&rendered, 5, 5, [255, 0, 0, 255]);

        let (mut asset_doc, asset_page) = document();
        let encoded = STANDARD.encode(&png);
        asset_doc
            .set_source(
                asset_page,
                Some(SourceMetadata {
                    format: "fig".into(),
                    external_id: None,
                    raw: Some(Box::new(DataValue::Object(
                        [(
                            "document".into(),
                            DataValue::Object(
                                [(
                                    "images".into(),
                                    DataValue::Array(vec![DataValue::Object(
                                        [
                                            ("name".into(), DataValue::String("abcd1234".into())),
                                            ("data".into(), DataValue::String(encoded)),
                                        ]
                                        .into_iter()
                                        .collect(),
                                    )]),
                                )]
                                .into_iter()
                                .collect(),
                            ),
                        )]
                        .into_iter()
                        .collect(),
                    ))),
                }),
            )
            .unwrap();
        add_image_rect(
            &mut asset_doc,
            asset_page,
            0.0,
            0.0,
            10.0,
            10.0,
            "abcd1234",
            ImageScaleMode::Fill,
        );
        let asset_image = render_cpu(
            &asset_doc,
            asset_page,
            Viewport::from_origin(10.0, 10.0, 1.0),
            WHITE,
        )
        .unwrap();
        assert_pixel(&asset_image, 5, 5, [255, 0, 0, 255]);
    }

    #[test]
    fn renders_progressive_blur_ramp() {
        let (mut doc, page) = document();
        add_rect(&mut doc, page, 0.0, 0.0, 15.0, 40.0, RED);
        add_rect(&mut doc, page, 15.0, 0.0, 37.0, 40.0, BLUE);
        add_rect(&mut doc, page, 52.0, 0.0, 8.0, 40.0, GREEN);
        let overlay = add_rect(
            &mut doc,
            page,
            0.0,
            0.0,
            60.0,
            40.0,
            Color::new(0.0, 0.0, 0.0, 0.01),
        );
        doc.set_effects(
            overlay,
            vec![Effect::ProgressiveBlur(ProgressiveBlur {
                radius: 12.0,
                start: 0.5,
                end: 1.0,
                angle: 0.0,
                visible: true,
            })],
        )
        .unwrap();
        let image = render_cpu(&doc, page, Viewport::from_origin(60.0, 40.0, 1.0), WHITE).unwrap();
        assert_pixel_near(&image, 13, 20, [255, 0, 0, 255], 8);
        assert_pixel_near(&image, 17, 20, [0, 0, 255, 255], 8);
        let blurred = image.pixel(51, 20).unwrap();
        assert!(
            blurred[1] > 20 && blurred[2] > 100,
            "progressive blur should mix near the blurred edge: {blurred:?}"
        );
    }

    #[test]
    fn renders_glass_blur_tint_border_and_deterministic_noise() {
        let (mut doc, page) = document();
        add_rect(&mut doc, page, 0.0, 0.0, 30.0, 60.0, RED);
        add_rect(&mut doc, page, 30.0, 0.0, 30.0, 60.0, BLUE);
        let glass = add_rect(
            &mut doc,
            page,
            10.0,
            10.0,
            40.0,
            40.0,
            Color::new(1.0, 1.0, 1.0, 0.01),
        );
        doc.set_effects(
            glass,
            vec![Effect::Glass(GlassEffect {
                blur: 8.0,
                tint: Color::new(1.0, 1.0, 1.0, 0.25),
                border: Color::new(0.0, 0.0, 0.0, 1.0),
                border_width: 2.0,
                highlight: 0.2,
                noise: 0.05,
                seed: 42,
                visible: true,
            })],
        )
        .unwrap();
        let viewport = Viewport::from_origin(60.0, 60.0, 1.0);
        let first = render_cpu(&doc, page, viewport, WHITE).unwrap();
        let second = render_cpu(&doc, page, viewport, WHITE).unwrap();
        assert_eq!(first, second);
        let center = first.pixel(30, 30).unwrap();
        assert!(
            center[0] > 100 && center[2] > 50 && center[1] > 30,
            "glass should blur backdrop and tint it: {center:?}"
        );
        let border = first.pixel(10, 30).unwrap();
        assert!(
            border[0] < 100 && border[1] < 100 && border[2] < 100,
            "glass border should darken the edge: {border:?}"
        );
        assert_pixel_near(&first, 31, 5, [0, 0, 255, 255], 3);
    }

    #[test]
    fn noise_and_dither_effects_are_deterministic_and_change_pixels() {
        let (mut doc, page) = document();
        let rect = add_rect(&mut doc, page, 0.0, 0.0, 40.0, 40.0, RED);
        let viewport = Viewport::from_origin(40.0, 40.0, 1.0);
        let baseline = render_cpu(&doc, page, viewport, WHITE).unwrap();
        doc.set_effects(
            rect,
            vec![Effect::Noise(NoiseEffect {
                seed: 7,
                density: 0.5,
                opacity: 0.8,
                scale: 2.0,
                visible: true,
            })],
        )
        .unwrap();
        let first = render_cpu(&doc, page, viewport, WHITE).unwrap();
        let second = render_cpu(&doc, page, viewport, WHITE).unwrap();
        assert_eq!(first, second);
        let changed = first
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .zip(baseline.pixels().as_chunks::<4>().0.iter())
            .filter(|(after, before)| after != before)
            .count();
        assert!(changed > 50, "noise changed only {changed} pixels");
        let dark = first
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[0] < 100)
            .count();
        assert!(dark > 10, "noise should produce visible dark grain");

        doc.set_effects(
            rect,
            vec![Effect::Dither(DitherEffect {
                seed: 3,
                density: 0.5,
                opacity: 0.7,
                scale: 2.0,
                pattern: DitherPattern::Checker,
                visible: true,
            })],
        )
        .unwrap();
        let dither_first = render_cpu(&doc, page, viewport, WHITE).unwrap();
        let dither_second = render_cpu(&doc, page, viewport, WHITE).unwrap();
        assert_eq!(dither_first, dither_second);
        let dither_changed = dither_first
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .zip(baseline.pixels().as_chunks::<4>().0.iter())
            .filter(|(after, before)| after != before)
            .count();
        assert!(
            dither_changed > 50,
            "dither changed only {dither_changed} pixels"
        );

        doc.set_effects(
            rect,
            vec![Effect::Dither(DitherEffect {
                seed: 3,
                density: 0.0,
                opacity: 1.0,
                scale: 2.0,
                pattern: DitherPattern::Bayer4x4,
                visible: true,
            })],
        )
        .unwrap();
        let disabled_density = render_cpu(&doc, page, viewport, WHITE).unwrap();
        assert_eq!(disabled_density, baseline);
    }

    #[test]
    fn renders_mesh_gradient_interpolating_points() {
        let (mut doc, page) = document();
        let node = add_node(
            &mut doc,
            page,
            NodeKind::Rectangle,
            "Mesh",
            Transform::new(0.0, 0.0, 100.0, 20.0),
        );
        doc.set_fills(
            node,
            vec![Paint {
                kind: PaintKind::MeshGradient(MeshGradientPaint {
                    points: vec![
                        MeshGradientPoint {
                            position: Point::new(0.0, 0.5),
                            color: RED,
                            radius: 0.6,
                        },
                        MeshGradientPoint {
                            position: Point::new(1.0, 0.5),
                            color: BLUE,
                            radius: 0.6,
                        },
                    ],
                }),
                opacity: 1.0,
                visible: true,
            }],
        )
        .unwrap();
        let image = render_cpu(&doc, page, Viewport::from_origin(100.0, 20.0, 1.0), BLACK).unwrap();
        let left = image.pixel(2, 10).unwrap();
        let middle = image.pixel(50, 10).unwrap();
        let right = image.pixel(97, 10).unwrap();
        assert!(left[0] > 180 && left[2] < 80, "left {left:?}");
        assert!(right[2] > 180 && right[0] < 80, "right {right:?}");
        assert!(
            middle[0] > 90 && middle[2] > 90,
            "middle should interpolate both colors: {middle:?}"
        );
    }

    #[test]
    fn renders_shader_expression_params_presets_and_fallback() {
        let (mut doc, page) = document();
        let node = add_node(
            &mut doc,
            page,
            NodeKind::Rectangle,
            "Shader",
            Transform::new(0.0, 0.0, 100.0, 20.0),
        );
        doc.set_fills(
            node,
            vec![Paint {
                kind: PaintKind::Shader(ShaderPaint {
                    language: ShaderLanguage::Sksl,
                    source:
                        "vec4(mix(vec2(1.0, 0.0), vec2(0.0, 1.0), smoothstep(0.0, 1.0, u.x)), 0.0, 1.0)"
                            .into(),
                    params: Vec::new(),
                    fallback: GREEN,
                }),
                opacity: 1.0,
                visible: true,
            }],
        )
        .unwrap();
        let viewport = Viewport::from_origin(100.0, 20.0, 1.0);
        let image = render_cpu(&doc, page, viewport, BLACK).unwrap();
        let left = image.pixel(2, 10).unwrap();
        let middle = image.pixel(50, 10).unwrap();
        let right = image.pixel(98, 10).unwrap();
        assert!(left[0] > 200 && left[1] < 60, "left {left:?}");
        assert!(middle[0] > 90 && middle[1] > 90, "middle {middle:?}");
        assert!(right[1] > 200 && right[0] < 60, "right {right:?}");

        doc.set_fills(
            node,
            vec![Paint {
                kind: PaintKind::Shader(ShaderPaint {
                    language: ShaderLanguage::Wgsl,
                    source: "fn main() -> vec4<f32> { return vec4(clamp(u.x * amount, 0.0, 1.0), 0.0, 0.0, 1.0); }"
                        .into(),
                    params: vec![ShaderParam {
                        name: "amount".into(),
                        value: 1.0,
                    }],
                    fallback: GREEN,
                }),
                opacity: 1.0,
                visible: true,
            }],
        )
        .unwrap();
        let with_params = render_cpu(&doc, page, viewport, BLACK).unwrap();
        let left = with_params.pixel(2, 10).unwrap();
        let right = with_params.pixel(98, 10).unwrap();
        assert!(left[0] < 40 && left[1] < 20, "left {left:?}");
        assert!(right[0] > 200 && right[1] < 20, "right {right:?}");

        doc.set_fills(
            node,
            vec![Paint {
                kind: PaintKind::Shader(ShaderPaint {
                    source: "not a valid expression $$$".into(),
                    params: Vec::new(),
                    fallback: GREEN,
                    ..ShaderPaint::default()
                }),
                opacity: 1.0,
                visible: true,
            }],
        )
        .unwrap();
        let fallback = render_cpu(&doc, page, viewport, BLACK).unwrap();
        assert_pixel_near(&fallback, 50, 10, [0, 255, 0, 255], 3);

        doc.set_fills(
            node,
            vec![Paint {
                kind: PaintKind::Shader(ShaderPaint {
                    source: "preset:checker".into(),
                    params: Vec::new(),
                    fallback: GREEN,
                    ..ShaderPaint::default()
                }),
                opacity: 1.0,
                visible: true,
            }],
        )
        .unwrap();
        let checker = render_cpu(&doc, page, viewport, BLACK).unwrap();
        let light = checker
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[0] > 200 && pixel[1] > 200 && pixel[2] > 200)
            .count();
        let dark = checker
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[0] < 30 && pixel[1] < 30 && pixel[2] < 30)
            .count();
        assert!(
            light > 100 && dark > 100,
            "checker light={light} dark={dark}"
        );
    }

    #[test]
    fn rejects_invalid_effect_and_paint_parameters_without_panicking() {
        let (mut doc, page) = document();
        let rect = add_rect(&mut doc, page, 0.0, 0.0, 20.0, 20.0, RED);
        assert!(
            doc.set_effects(
                rect,
                vec![Effect::ProgressiveBlur(ProgressiveBlur {
                    radius: 4.0,
                    start: 0.8,
                    end: 0.2,
                    angle: 0.0,
                    visible: true,
                })],
            )
            .is_err()
        );
        assert!(
            doc.set_effects(
                rect,
                vec![Effect::Noise(NoiseEffect {
                    seed: 0,
                    density: 0.5,
                    opacity: 0.5,
                    scale: 0.0,
                    visible: true,
                })],
            )
            .is_err()
        );
        assert!(
            doc.set_effects(
                rect,
                vec![Effect::Dither(DitherEffect {
                    seed: 0,
                    density: 2.0,
                    opacity: 0.5,
                    scale: 1.0,
                    pattern: DitherPattern::Bayer4x4,
                    visible: true,
                })],
            )
            .is_err()
        );
        assert!(
            doc.set_effects(
                rect,
                vec![Effect::Glass(GlassEffect {
                    noise: 1.5,
                    ..GlassEffect::default()
                })],
            )
            .is_err()
        );
        let node = add_node(
            &mut doc,
            page,
            NodeKind::Rectangle,
            "Invalid",
            Transform::new(0.0, 0.0, 20.0, 20.0),
        );
        assert!(
            doc.set_fills(
                node,
                vec![Paint {
                    kind: PaintKind::MeshGradient(MeshGradientPaint {
                        points: vec![MeshGradientPoint {
                            position: Point::new(f32::NAN, 0.0),
                            color: WHITE,
                            radius: 0.5,
                        }],
                    }),
                    opacity: 1.0,
                    visible: true,
                }],
            )
            .is_err()
        );
        assert!(
            doc.set_fills(
                node,
                vec![Paint {
                    kind: PaintKind::Shader(ShaderPaint::default()),
                    opacity: 1.0,
                    visible: true,
                }],
            )
            .is_err()
        );
        doc.set_effects(
            rect,
            vec![
                Effect::ProgressiveBlur(ProgressiveBlur {
                    radius: 4.0,
                    start: 0.5,
                    end: 0.5,
                    angle: 0.0,
                    visible: true,
                }),
                Effect::Glass(GlassEffect::default()),
                Effect::Noise(NoiseEffect {
                    seed: 1,
                    density: 1.0,
                    opacity: 1.0,
                    scale: 10.0,
                    visible: true,
                }),
                Effect::Dither(DitherEffect {
                    seed: 2,
                    density: 1.0,
                    opacity: 1.0,
                    scale: 5.0,
                    pattern: DitherPattern::Bayer2x2,
                    visible: true,
                }),
            ],
        )
        .unwrap();
        let image = render_cpu(&doc, page, Viewport::from_origin(20.0, 20.0, 1.0), WHITE).unwrap();
        assert_eq!((image.width(), image.height()), (20, 20));
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the object center is finite and non-negative in the test viewport"
    )]
    #[test]
    fn renders_rich_text_runs_colors_inline_objects_lists_and_path() {
        use open_pencil_graph::{
            InlineObject, ListKind, ListStyle, TextDecoration, TextOnPath, TextPathSegment, TextRun,
        };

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
        let viewport = Viewport::from_origin(240.0, 120.0, 1.0);

        let (mut run_doc, run_page) = document();
        let run_text = add_node(
            &mut run_doc,
            run_page,
            NodeKind::Text,
            "Runs",
            Transform::new(10.0, 10.0, 220.0, 50.0),
        );
        run_doc
            .set_text(
                run_text,
                TextPayload {
                    content: "Hello".into(),
                    font_family: family.clone().into(),
                    font_size: 28.0,
                    font_weight: 400,
                    runs: vec![TextRun {
                        start: 0,
                        end: 5,
                        color: Some(RED),
                        font_size: Some(28.0),
                        font_weight: Some(700),
                        decoration: Some(TextDecoration::Underline),
                        ..TextRun::default()
                    }],
                    ..TextPayload::default()
                },
            )
            .unwrap();
        run_doc
            .set_fills(run_text, vec![Paint::solid(BLACK)])
            .unwrap();
        let run_scene = renderer
            .build_scene(&run_doc, run_page, viewport, WHITE)
            .unwrap();
        let text_draw = run_scene
            .ops
            .iter()
            .find_map(|op| match op {
                open_pencil_render::DrawOp::Text(draw) => Some(draw),
                _ => None,
            })
            .expect("text draw");
        assert!(text_draw.runs.iter().any(|run| run.color == Some(RED)));
        assert!(
            text_draw
                .runs
                .iter()
                .any(|run| run.underline && !run.glyphs.is_empty())
        );
        let run_image = renderer.render_scene(&run_scene).unwrap();
        let red_pixels = run_image
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[0] > 160 && pixel[1] < 120 && pixel[2] < 120)
            .count();
        assert!(red_pixels > 50, "only {red_pixels} red pixels");

        let (mut object_doc, object_page) = document();
        let object_text = add_node(
            &mut object_doc,
            object_page,
            NodeKind::Text,
            "Objects",
            Transform::new(10.0, 10.0, 220.0, 50.0),
        );
        object_doc
            .set_text(
                object_text,
                TextPayload {
                    content: "Hi".into(),
                    font_family: family.clone().into(),
                    font_size: 20.0,
                    font_weight: 400,
                    inline_objects: vec![InlineObject {
                        offset: 2,
                        width: 40.0,
                        height: 20.0,
                        baseline: Some(16.0),
                        node_id: None,
                        asset_ref: None,
                    }],
                    ..TextPayload::default()
                },
            )
            .unwrap();
        object_doc
            .set_fills(object_text, vec![Paint::solid(BLUE)])
            .unwrap();
        let object_scene = renderer
            .build_scene(&object_doc, object_page, viewport, WHITE)
            .unwrap();
        let object_draw = object_scene
            .ops
            .iter()
            .find_map(|op| match op {
                open_pencil_render::DrawOp::Text(draw) => Some(draw),
                _ => None,
            })
            .expect("text draw");
        assert_eq!(object_draw.inline_objects.len(), 1);
        let object = &object_draw.inline_objects[0];
        let object_image = renderer.render_scene(&object_scene).unwrap();
        let center_x = (10.0_f32 + object.x + object.width * 0.5).round() as u32;
        let center_y = (10.0_f32 + object.y + object.height * 0.5).round() as u32;
        let center = object_image.pixel(center_x, center_y).unwrap();
        assert!(
            center != [255, 255, 255, 255],
            "inline object placeholder should be visible, got {center:?}"
        );

        let (mut list_doc, list_page) = document();
        let list_text = add_node(
            &mut list_doc,
            list_page,
            NodeKind::Text,
            "List",
            Transform::new(10.0, 10.0, 220.0, 60.0),
        );
        let mut list_payload = TextPayload {
            content: "one\ntwo".into(),
            font_family: family.clone().into(),
            font_size: 20.0,
            font_weight: 400,
            ..TextPayload::default()
        };
        list_doc.set_text(list_text, list_payload.clone()).unwrap();
        list_doc
            .set_fills(list_text, vec![Paint::solid(BLACK)])
            .unwrap();
        let plain_image = renderer
            .render_document(&list_doc, list_page, viewport, WHITE)
            .unwrap();
        let plain_dark = plain_image
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[0] < 128)
            .count();
        list_payload.list = Some(ListStyle {
            kind: ListKind::Ordered,
            indent: 20.0,
            start: 1,
        });
        list_doc.set_text(list_text, list_payload).unwrap();
        let list_image = renderer
            .render_document(&list_doc, list_page, viewport, WHITE)
            .unwrap();
        let list_dark = list_image
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[0] < 128)
            .count();
        assert!(list_dark > plain_dark);

        let (mut path_doc, path_page) = document();
        let path_text = add_node(
            &mut path_doc,
            path_page,
            NodeKind::Text,
            "Path",
            Transform::new(10.0, 10.0, 220.0, 100.0),
        );
        path_doc
            .set_text(
                path_text,
                TextPayload {
                    content: "ABCDE".into(),
                    font_family: family.into(),
                    font_size: 20.0,
                    font_weight: 400,
                    on_path: Some(TextOnPath {
                        node_id: None,
                        path: vec![TextPathSegment::Cubic {
                            from: Point::new(0.0, 80.0),
                            c1: Point::new(50.0, 0.0),
                            c2: Point::new(150.0, 160.0),
                            to: Point::new(200.0, 80.0),
                        }],
                        start_offset: 0.0,
                    }),
                    ..TextPayload::default()
                },
            )
            .unwrap();
        path_doc
            .set_fills(path_text, vec![Paint::solid(BLACK)])
            .unwrap();
        let path_scene = renderer
            .build_scene(&path_doc, path_page, viewport, WHITE)
            .unwrap();
        let path_draw = path_scene
            .ops
            .iter()
            .find_map(|op| match op {
                open_pencil_render::DrawOp::Text(draw) => Some(draw),
                _ => None,
            })
            .expect("text draw");
        let rotations: Vec<f32> = path_draw
            .runs
            .iter()
            .flat_map(|run| run.glyphs.iter())
            .map(|glyph| glyph.rotation_degrees)
            .collect();
        assert!(rotations.iter().any(|angle| angle.abs() > 5.0));
        let path_image = renderer.render_scene(&path_scene).unwrap();
        let path_dark = path_image
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[0] < 128)
            .count();
        assert!(path_dark > 50, "only {path_dark} path glyph pixels");
    }
}
