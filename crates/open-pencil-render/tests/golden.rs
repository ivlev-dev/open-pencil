#[cfg(test)]
mod tests {
    use open_pencil_graph::{
        Color, CornerRadii, Document, DocumentKind, GradientStop, NodeKind, Paint, PaintKind,
        Point, Stroke, TextPayload, Transform,
    };
    use open_pencil_render::{CpuRenderer, RgbaImage, Viewport};

    const INTER: &[u8] = include_bytes!("../../../packages/core/assets/Inter-SemiBold.ttf");
    const GOLDEN_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/scene.png");

    fn render_golden() -> RgbaImage {
        let mut doc = Document::new(DocumentKind::Design);
        let page = doc.default_page().unwrap();

        let rounded = {
            let (id, _) = doc
                .create_node(Some(page), NodeKind::Rectangle, "Rounded")
                .unwrap();
            doc.set_transform(id, Transform::new(6.0, 6.0, 28.0, 20.0))
                .unwrap();
            doc.set_corner_radius(id, CornerRadii::uniform(6.0))
                .unwrap();
            doc.set_fills(id, vec![Paint::solid(Color::from_rgb8(30, 110, 220))])
                .unwrap();
            id
        };
        let _ = rounded;

        let gradient = {
            let (id, _) = doc
                .create_node(Some(page), NodeKind::Rectangle, "Gradient")
                .unwrap();
            doc.set_transform(id, Transform::new(38.0, 6.0, 52.0, 20.0))
                .unwrap();
            doc.set_fills(
                id,
                vec![Paint {
                    kind: PaintKind::LinearGradient {
                        stops: vec![
                            GradientStop {
                                position: 0.0,
                                color: Color::from_rgb8(230, 60, 50),
                            },
                            GradientStop {
                                position: 0.5,
                                color: Color::from_rgb8(240, 200, 40),
                            },
                            GradientStop {
                                position: 1.0,
                                color: Color::from_rgb8(60, 90, 220),
                            },
                        ],
                        from: Point::new(0.0, 0.0),
                        to: Point::new(52.0, 0.0),
                    },
                    opacity: 1.0,
                    visible: true,
                }],
            )
            .unwrap();
            id
        };
        let _ = gradient;

        let ellipse = {
            let (id, _) = doc
                .create_node(Some(page), NodeKind::Ellipse, "Ellipse")
                .unwrap();
            doc.set_transform(id, Transform::new(6.0, 32.0, 24.0, 24.0))
                .unwrap();
            doc.set_fills(id, vec![Paint::solid(Color::from_rgb8(50, 170, 90))])
                .unwrap();
            doc.set_strokes(id, vec![Stroke::solid(Color::from_rgb8(20, 60, 30), 2.0)])
                .unwrap();
            id
        };
        let _ = ellipse;

        let star = {
            let (id, _) = doc.create_node(Some(page), NodeKind::Star, "Star").unwrap();
            doc.set_transform(id, Transform::new(76.0, 34.0, 16.0, 16.0))
                .unwrap();
            doc.set_fills(id, vec![Paint::solid(Color::from_rgb8(230, 170, 30))])
                .unwrap();
            id
        };
        let _ = star;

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
        let text = {
            let (id, _) = doc
                .create_node(Some(page), NodeKind::Text, "Label")
                .unwrap();
            doc.set_transform(id, Transform::new(38.0, 34.0, 36.0, 24.0))
                .unwrap();
            doc.set_text(
                id,
                TextPayload {
                    content: "Hi".into(),
                    font_family: family.into(),
                    font_size: 20.0,
                    font_weight: 400,
                    ..TextPayload::default()
                },
            )
            .unwrap();
            doc.set_fills(id, vec![Paint::solid(Color::BLACK)]).unwrap();
            id
        };
        let _ = text;

        renderer
            .render_document(
                &doc,
                page,
                Viewport::from_origin(96.0, 64.0, 1.0),
                Color::WHITE,
            )
            .unwrap()
    }

    fn decode_rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().unwrap();
        let mut buffer = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buffer).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgba);
        buffer.truncate(info.buffer_size());
        (info.width, info.height, buffer)
    }

    #[test]
    fn golden_cpu_scene_matches_committed_png() {
        let image = render_golden();
        let golden = std::fs::read(GOLDEN_PATH).expect("golden PNG is committed in tests/golden");
        let (width, height, expected) = decode_rgba(&golden);
        assert_eq!((image.width(), image.height()), (width, height));
        assert_eq!(image.pixels().len(), expected.len());
        let mut max_diff = 0_u8;
        let mut differing = 0_u64;
        let total = u64::try_from(expected.len() / 4).unwrap();
        for (index, (actual, expected)) in image.pixels().iter().zip(expected.iter()).enumerate() {
            let diff = actual.abs_diff(*expected);
            max_diff = max_diff.max(diff);
            if diff > 2 && index % 4 == 0 {
                differing = differing.saturating_add(1);
            }
        }
        assert!(
            max_diff <= 8,
            "golden maximum channel difference {max_diff} exceeds tolerance"
        );
        assert!(
            differing.saturating_mul(100) <= total,
            "{differing} pixels differ by more than 2 from the golden PNG"
        );
    }

    #[test]
    #[ignore = "run manually with --ignored to regenerate tests/golden/scene.png"]
    fn regenerate_golden_png() {
        let image = render_golden();
        std::fs::write(GOLDEN_PATH, image.to_png().unwrap()).unwrap();
    }
}
