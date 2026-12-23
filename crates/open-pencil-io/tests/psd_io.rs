#[cfg(test)]
mod tests {
    #![expect(
        clippy::cast_possible_truncation,
        reason = "PSD test fixtures use small bounded dimensions and color values"
    )]

    use ag_psd::psd::{
        AntiAlias, BlendMode, Color as PsdColor, ColorMode, Font, Justification, Layer,
        LayerAdditionalInfo, LayerTextData, Orientation, ParagraphStyle, PixelData, Psd, Rgb,
        TextGridding, TextShapeType, TextStyle, WriteOptions,
    };
    use ag_psd::write_psd;
    use open_pencil_graph::{
        Color, Document, DocumentKind, ImageScaleMode, NodeKind, Paint, PaintKind, TextAlign,
        TextPayload, Transform, VerticalAlign,
    };
    use open_pencil_io::{
        DocumentFormat, IoError, IoLimits, PsdExportOptions, PsdPageSelector, export_psd,
        read_document, read_document_with_format, write_document_as, write_document_with_limits,
    };

    fn rgba(width: u32, height: u32, color: [u8; 4]) -> PixelData {
        let mut data = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..(width * height) {
            data.extend_from_slice(&color);
        }
        PixelData {
            width,
            height,
            data,
        }
    }

    fn raster_layer(name: &str, x: f64, y: f64, pixels: PixelData) -> Layer {
        let width = f64::from(pixels.width);
        let height = f64::from(pixels.height);
        Layer {
            additional_info: LayerAdditionalInfo {
                name: Some(name.to_owned()),
                ..Default::default()
            },
            top: Some(y),
            left: Some(x),
            bottom: Some(y + height),
            right: Some(x + width),
            opacity: Some(1.0),
            blend_mode: Some(BlendMode::Normal),
            hidden: Some(false),
            clipping: Some(false),
            image_data: Some(pixels),
            ..Default::default()
        }
    }

    fn text_layer(name: &str, x: f64, y: f64, content: &str) -> Layer {
        let width = 120.0;
        let height = 40.0;
        let text = LayerTextData {
            text: content.to_owned(),
            transform: Some(vec![1.0, 0.0, 0.0, 1.0, x, y]),
            left: Some(x),
            top: Some(y),
            right: Some(x + width),
            bottom: Some(y + height),
            anti_alias: Some(AntiAlias::Smooth),
            gridding: Some(TextGridding::None),
            orientation: Some(Orientation::Horizontal),
            shape_type: Some(TextShapeType::Point),
            point_base: Some(vec![0.0, 0.0]),
            style: Some(TextStyle {
                font: Some(Font {
                    name: String::from("Inter-Bold"),
                    script: Some(0.0),
                    font_type: Some(0.0),
                    synthetic: Some(0.0),
                }),
                font_size: Some(24.0),
                tracking: Some(100.0),
                leading: Some(30.0),
                fill_color: Some(PsdColor::Rgb(Rgb {
                    r: 255.0,
                    g: 128.0,
                    b: 0.0,
                })),
                ..Default::default()
            }),
            paragraph_style: Some(ParagraphStyle {
                justification: Some(Justification::Center),
                ..Default::default()
            }),
            ..Default::default()
        };
        Layer {
            additional_info: LayerAdditionalInfo {
                name: Some(name.to_owned()),
                text: Some(text),
                ..Default::default()
            },
            top: Some(y),
            left: Some(x),
            bottom: Some(y + height),
            right: Some(x + width),
            opacity: Some(0.8),
            blend_mode: Some(BlendMode::Multiply),
            hidden: Some(false),
            clipping: Some(false),
            ..Default::default()
        }
    }

    fn sample_psd() -> Vec<u8> {
        let group = Layer {
            additional_info: LayerAdditionalInfo {
                name: Some(String::from("Group")),
                ..Default::default()
            },
            top: Some(0.0),
            left: Some(0.0),
            bottom: Some(80.0),
            right: Some(100.0),
            blend_mode: Some(BlendMode::PassThrough),
            opacity: Some(1.0),
            opened: Some(true),
            hidden: Some(false),
            children: Some(vec![
                raster_layer("Photo", 10.0, 12.0, rgba(4, 3, [200, 40, 20, 255])),
                text_layer("Title", 20.0, 30.0, "Hello\nPSD"),
            ]),
            ..Default::default()
        };
        let top = raster_layer("Accent", 60.0, 50.0, rgba(2, 2, [10, 120, 240, 128]));
        let psd = Psd {
            width: 100.0,
            height: 80.0,
            bits_per_channel: Some(8.0),
            color_mode: Some(ColorMode::Rgb),
            children: Some(vec![group, top]),
            image_data: Some(rgba(100, 80, [255, 255, 255, 255])),
            ..Default::default()
        };
        write_psd(
            &psd,
            &WriteOptions {
                no_background: Some(true),
                ..Default::default()
            },
        )
    }

    fn node_by_name<'a>(document: &'a Document, name: &str) -> &'a open_pencil_graph::Node {
        document
            .nodes()
            .find(|node| node.name.as_str() == name)
            .unwrap_or_else(|| panic!("node {name} is present"))
    }

    #[test]
    fn detects_psd_and_psb_extensions_and_magic() {
        assert_eq!(
            DocumentFormat::from_extension("psd"),
            Some(DocumentFormat::Psd)
        );
        assert_eq!(
            DocumentFormat::from_extension("PSB"),
            Some(DocumentFormat::Psd)
        );
        assert!(DocumentFormat::Psd.is_supported());
        let bytes = sample_psd();
        assert_eq!(DocumentFormat::detect(&bytes), DocumentFormat::Psd);
    }

    #[test]
    fn imports_layers_groups_text_and_raster_assets() {
        let bytes = sample_psd();
        let document = read_document(&bytes).expect("PSD imports");
        document.validate().expect("document is valid");
        assert_eq!(document.kind(), DocumentKind::Design);

        let canvas = node_by_name(&document, "Canvas");
        assert_eq!(canvas.kind, NodeKind::Frame);
        assert_eq!(canvas.transform.width, 100.0);
        assert_eq!(canvas.transform.height, 80.0);
        let page = document.default_page().expect("page");
        let roots = document.children(page).expect("page children");
        assert_eq!(roots.len(), 1);

        let group = node_by_name(&document, "Group");
        assert_eq!(group.kind, NodeKind::Group);
        let photo = node_by_name(&document, "Photo");
        assert_eq!(photo.kind, NodeKind::Rectangle);
        let absolute = document.absolute_transform(photo.id).expect("absolute");
        assert_eq!(absolute.x, 10.0);
        assert_eq!(absolute.y, 12.0);
        assert_eq!(group.transform.x, 10.0);
        assert_eq!(group.transform.y, 12.0);
        let [paint] = photo.fills.as_slice() else {
            panic!("raster layer has one fill");
        };
        let PaintKind::Image(image) = &paint.kind else {
            panic!("raster layer uses an image paint");
        };
        assert_eq!(image.scale_mode, ImageScaleMode::Fill);
        let png = document
            .image(image.image_ref.as_str())
            .expect("image asset exists");
        let (width, height, pixels) = png_contents(png).expect("asset decodes as PNG");
        assert_eq!((width, height), (4, 3));
        assert_eq!(&pixels[..4], &[200, 40, 20, 255]);

        let title = node_by_name(&document, "Title");
        assert_eq!(title.kind, NodeKind::Text);
        assert_eq!(title.opacity, 0.8);
        assert_eq!(title.blend_mode, open_pencil_graph::BlendMode::Multiply);
        let payload = title.text.as_deref().expect("text payload");
        assert_eq!(payload.content.as_ref(), "Hello\nPSD");
        assert_eq!(payload.font_family.as_str(), "Inter-Bold");
        assert_eq!(payload.font_size, 24.0);
        assert_eq!(payload.font_weight, 700);
        assert_eq!(payload.letter_spacing, 2.4);
        assert_eq!(payload.line_height, Some(30.0));
        assert_eq!(payload.align, TextAlign::Center);
        let PaintKind::Solid(color) = title.fills[0].kind else {
            panic!("text fill");
        };
        assert!((color.r - 1.0).abs() < 0.01);
        assert!((color.g - 128.0 / 255.0).abs() < 0.01);

        let accent = node_by_name(&document, "Accent");
        assert_eq!(accent.transform.x, 60.0);
        assert_eq!(accent.transform.y, 50.0);
    }

    fn png_contents(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
        let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        let mut reader = decoder.read_info().ok()?;
        let width = reader.info().width;
        let height = reader.info().height;
        let mut buffer = vec![0; reader.output_buffer_size()?];
        let frame = reader.next_frame(&mut buffer).ok()?;
        Some((width, height, buffer[..frame.buffer_size()].to_vec()))
    }

    #[test]
    fn roundtrips_document_to_psd_and_back() {
        let document = read_document(&sample_psd()).expect("import");
        let written = write_document_as(&document, DocumentFormat::Psd).expect("export PSD");
        assert_eq!(DocumentFormat::detect(&written), DocumentFormat::Psd);
        let reread = read_document_with_format(&written, DocumentFormat::Psd).expect("reread");
        let title = node_by_name(&reread, "Title");
        assert_eq!(title.kind, NodeKind::Text);
        assert_eq!(
            title.text.as_deref().expect("text").content.as_ref(),
            "Hello\nPSD"
        );
        let accent = node_by_name(&reread, "Accent");
        let PaintKind::Image(image) = &accent.fills[0].kind else {
            panic!("accent image");
        };
        let png = reread
            .image(image.image_ref.as_str())
            .expect("image copied");
        let (_, _, pixels) = png_contents(png).expect("png decodes");
        assert_eq!(&pixels[..4], &[10, 120, 240, 128]);

        let psd = ag_psd::read_psd(
            &written,
            &ag_psd::psd::ReadOptions {
                use_image_data: Some(true),
                ..Default::default()
            },
        )
        .expect("ag-psd reads exported bytes");
        let roots = psd.children.expect("layers");
        fn has_text(layers: &[Layer]) -> bool {
            layers.iter().any(|layer| {
                layer.additional_info.text.is_some()
                    || layer.children.as_deref().is_some_and(has_text)
            })
        }
        assert!(has_text(&roots));
    }

    #[test]
    fn exports_graph_document_with_text_and_shapes() {
        let mut document = Document::new_named(DocumentKind::Design, "Export test");
        let page = document.default_page().expect("page");
        let frame = document
            .create_node(Some(page), NodeKind::Frame, "Canvas")
            .expect("frame")
            .0;
        document
            .set_transform(frame, Transform::new(0.0, 0.0, 120.0, 90.0))
            .expect("frame transform");
        document.set_clip_content(frame, true).expect("clip");
        let rect = document
            .create_node(Some(frame), NodeKind::Rectangle, "Block")
            .expect("rect")
            .0;
        document
            .set_transform(rect, Transform::new(10.0, 10.0, 50.0, 30.0))
            .expect("rect transform");
        document
            .set_fills(rect, vec![Paint::solid(Color::from_rgb8(30, 80, 200))])
            .expect("rect fill");
        let text = document
            .create_node(Some(frame), NodeKind::Text, "Label")
            .expect("text")
            .0;
        document
            .set_transform(text, Transform::new(10.0, 50.0, 100.0, 30.0))
            .expect("text transform");
        document
            .set_fills(text, vec![Paint::solid(Color::BLACK)])
            .expect("text fill");
        document
            .set_text(
                text,
                TextPayload {
                    content: "Export me".into(),
                    font_family: "Inter-Bold".into(),
                    font_size: 18.0,
                    font_weight: 700,
                    align: TextAlign::Left,
                    vertical_align: VerticalAlign::Top,
                    ..TextPayload::default()
                },
            )
            .expect("text payload");

        let bytes = export_psd(
            &document,
            &PsdExportOptions {
                page: Some(PsdPageSelector::Name(String::from("Page 1"))),
                ..Default::default()
            },
        )
        .expect("psd export");
        let parsed = ag_psd::read_psd(
            &bytes,
            &ag_psd::psd::ReadOptions {
                use_image_data: Some(true),
                ..Default::default()
            },
        )
        .expect("exported PSD parses");
        assert_eq!(parsed.width, 120.0);
        assert_eq!(parsed.height, 90.0);
        let layers = parsed.children.expect("layers");
        let find_layer = |name: &str| -> &Layer {
            fn search<'a>(layers: &'a [Layer], name: &str) -> Option<&'a Layer> {
                for layer in layers {
                    if layer.additional_info.name.as_deref() == Some(name) {
                        return Some(layer);
                    }
                    if let Some(children) = &layer.children
                        && let Some(found) = search(children, name)
                    {
                        return Some(found);
                    }
                }
                None
            }
            search(&layers, name).unwrap_or_else(|| panic!("layer {name} is present"))
        };
        let block = find_layer("Block");
        let pixels = block.image_data.as_ref().expect("raster cache");
        assert_eq!((pixels.width, pixels.height), (50, 30));
        assert_eq!(pixels.data[0..4], [30, 80, 200, 255]);
        let label = find_layer("Label");
        let text_data = label.additional_info.text.as_ref().expect("editable text");
        assert_eq!(text_data.text, "Export me");
        assert_eq!(
            text_data
                .style
                .as_ref()
                .and_then(|style| style.font.as_ref())
                .map(|font| font.name.as_str()),
            Some("Inter-Bold")
        );
        assert!(label.image_data.is_some());
        assert!(
            parsed
                .image_data
                .as_ref()
                .is_some_and(|image| image.width == 120 && image.height == 90)
        );

        let psb = export_psd(
            &document,
            &PsdExportOptions {
                psb: true,
                scale: 0.5,
                ..Default::default()
            },
        )
        .expect("psb export");
        assert_eq!(&psb[4..6], &[0, 2]);
        let parsed = ag_psd::read_psd(
            &psb,
            &ag_psd::psd::ReadOptions {
                use_image_data: Some(true),
                ..Default::default()
            },
        )
        .expect("psb parses");
        assert_eq!(parsed.width, 60.0);
        assert_eq!(parsed.height, 45.0);
    }

    #[test]
    fn imports_flattened_psd_composite() {
        let psd = Psd {
            width: 8.0,
            height: 6.0,
            bits_per_channel: Some(8.0),
            color_mode: Some(ColorMode::Rgb),
            children: None,
            image_data: Some(rgba(8, 6, [40, 80, 160, 255])),
            ..Default::default()
        };
        let bytes = write_psd(&psd, &WriteOptions::default());
        let document = read_document(&bytes).expect("flattened PSD imports");
        let composite = node_by_name(&document, "Composite");
        let PaintKind::Image(image) = &composite.fills[0].kind else {
            panic!("composite image");
        };
        let png = document
            .image(image.image_ref.as_str())
            .expect("composite asset");
        let (width, height, pixels) = png_contents(png).expect("png");
        assert_eq!((width, height), (8, 6));
        assert_eq!(&pixels[..4], &[40, 80, 160, 255]);
    }

    #[test]
    fn imports_and_reexports_effects_blend_and_visibility() {
        let shape = Layer {
            additional_info: LayerAdditionalInfo {
                name: Some(String::from("Shape")),
                effects: Some(ag_psd::psd::LayerEffectsInfo {
                    drop_shadow: Some(vec![ag_psd::psd::LayerEffectShadow {
                        present: Some(true),
                        enabled: Some(true),
                        size: Some(ag_psd::psd::UnitsValue {
                            units: ag_psd::psd::Units::Pixels,
                            value: 6.0,
                        }),
                        distance: Some(ag_psd::psd::UnitsValue {
                            units: ag_psd::psd::Units::Pixels,
                            value: 4.0,
                        }),
                        angle: Some(90.0),
                        color: Some(PsdColor::Rgb(Rgb {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                        })),
                        opacity: Some(0.5),
                        ..Default::default()
                    }]),
                    ..Default::default()
                }),
                ..Default::default()
            },
            top: Some(10.0),
            left: Some(10.0),
            bottom: Some(40.0),
            right: Some(50.0),
            opacity: Some(1.0),
            blend_mode: Some(BlendMode::LinearDodge),
            hidden: Some(false),
            clipping: Some(true),
            image_data: Some(rgba(4, 4, [20, 200, 90, 255])),
            ..Default::default()
        };
        let hidden = Layer {
            additional_info: LayerAdditionalInfo {
                name: Some(String::from("Hidden")),
                ..Default::default()
            },
            top: Some(0.0),
            left: Some(0.0),
            bottom: Some(10.0),
            right: Some(10.0),
            opacity: Some(0.5),
            blend_mode: Some(BlendMode::Normal),
            hidden: Some(true),
            image_data: Some(rgba(2, 2, [1, 2, 3, 255])),
            ..Default::default()
        };
        let psd = Psd {
            width: 64.0,
            height: 48.0,
            bits_per_channel: Some(8.0),
            color_mode: Some(ColorMode::Rgb),
            children: Some(vec![shape, hidden]),
            image_data: Some(rgba(64, 48, [255, 255, 255, 255])),
            ..Default::default()
        };
        let bytes = write_psd(
            &psd,
            &WriteOptions {
                no_background: Some(true),
                ..Default::default()
            },
        );
        let document = read_document(&bytes).expect("imports");
        let shape = node_by_name(&document, "Shape");
        assert_eq!(shape.kind, NodeKind::Rectangle);
        assert_eq!(shape.blend_mode, open_pencil_graph::BlendMode::Screen);
        let PaintKind::Image(image) = &shape.fills[0].kind else {
            panic!("raster fill");
        };
        let png = document
            .image(image.image_ref.as_str())
            .expect("image asset");
        let (_, _, pixels) = png_contents(png).expect("png");
        assert_eq!(&pixels[..3], &[20, 200, 90]);
        assert_eq!(shape.effects.len(), 1);
        let open_pencil_graph::Effect::DropShadow(shadow) = shape.effects[0] else {
            panic!("drop shadow");
        };
        assert!((shadow.offset.x).abs() < 0.01);
        assert!((shadow.offset.y - 4.0).abs() < 0.01);
        let hidden = node_by_name(&document, "Hidden");
        assert!(!hidden.visible);

        let written = write_document_as(&document, DocumentFormat::Psd).expect("export");
        let parsed = ag_psd::read_psd(
            &written,
            &ag_psd::psd::ReadOptions {
                use_image_data: Some(true),
                ..Default::default()
            },
        )
        .expect("reexport parses");
        let layers = parsed.children.expect("layers");
        let shape = layers
            .iter()
            .find(|layer| layer.additional_info.name.as_deref() == Some("Shape"))
            .expect("shape layer");
        let effects = shape.additional_info.effects.as_ref().expect("effects");
        let shadow = effects
            .drop_shadow
            .as_ref()
            .and_then(|shadows| shadows.first())
            .expect("drop shadow exported");
        assert_eq!(shadow.angle, Some(90.0));
        assert_eq!(shape.blend_mode, Some(BlendMode::LinearDodge));
        assert_eq!(shape.clipping, Some(true));
        let hidden = layers
            .iter()
            .find(|layer| layer.additional_info.name.as_deref() == Some("Hidden"))
            .expect("hidden layer");
        assert_eq!(hidden.hidden, Some(true));
    }

    #[test]
    fn preserves_embedded_images_through_fig_roundtrip() {
        let document = read_document(&sample_psd()).expect("import");
        let fig = write_document_as(&document, DocumentFormat::Fig).expect("write fig");
        let reread = read_document(&fig).expect("read fig");
        assert_eq!(
            reread
                .images()
                .map(|(key, bytes)| (key.to_owned(), bytes.to_vec()))
                .collect::<Vec<_>>(),
            document
                .images()
                .map(|(key, bytes)| (key.to_owned(), bytes.to_vec()))
                .collect::<Vec<_>>()
        );
        let accent = node_by_name(&reread, "Accent");
        let PaintKind::Image(image) = &accent.fills[0].kind else {
            panic!("image paint survives");
        };
        assert!(reread.image(image.image_ref.as_str()).is_some());
    }

    #[test]
    fn imports_cmyk_and_grayscale_through_effectcraft_fallback() {
        for (mode, expected) in [
            (
                effectcraft_psd::ColorMode::Cmyk,
                [204.0 / 255.0, 51.0 / 255.0, 26.0 / 255.0],
            ),
            (effectcraft_psd::ColorMode::Grayscale, [0.8, 0.8, 0.8]),
        ] {
            let mut source = effectcraft_psd::write::WDoc::new(8, 8);
            source.mode = mode;
            source.layers = vec![effectcraft_psd::write::WLayer::solid(
                "Tint",
                effectcraft_psd::Rect::new(0, 0, 8, 8),
                [0.8, 0.2, 0.1, 1.0],
            )];
            let bytes = effectcraft_psd::write::write(&source);
            let document = read_document(&bytes).expect("effectcraft fallback imports");
            let tint = node_by_name(&document, "Tint");
            let PaintKind::Image(image) = &tint.fills[0].kind else {
                panic!("raster fill");
            };
            let png = document.image(image.image_ref.as_str()).expect("asset");
            let (_, _, pixels) = png_contents(png).expect("png");
            for (channel, expected) in pixels[..3].iter().zip(expected) {
                assert!((f32::from(*channel) / 255.0 - expected as f32).abs() < 0.03);
            }
        }
    }

    #[test]
    fn imports_many_raster_layers_deterministically() {
        let layers: Vec<Layer> = (0..80u8)
            .map(|index| {
                raster_layer(
                    &format!("Layer {index}"),
                    0.0,
                    0.0,
                    rgba(2, 2, [index, index.wrapping_mul(3), 255 - index, 255]),
                )
            })
            .collect();
        let psd = Psd {
            width: 8.0,
            height: 8.0,
            bits_per_channel: Some(8.0),
            color_mode: Some(ColorMode::Rgb),
            children: Some(layers),
            image_data: Some(rgba(8, 8, [255, 255, 255, 255])),
            ..Default::default()
        };
        let bytes = write_psd(
            &psd,
            &WriteOptions {
                no_background: Some(true),
                ..Default::default()
            },
        );
        let document = read_document(&bytes).expect("imports");
        let page = document.default_page().expect("page");
        let canvas = document.children(page).expect("page children")[0];
        let children = document.children(canvas).expect("canvas children");
        assert_eq!(children.len(), 80);
        for (index, child) in children.iter().enumerate() {
            let node = document.get(*child).expect("node");
            assert_eq!(node.name.as_str(), format!("Layer {index}"));
            let PaintKind::Image(image) = &node.fills[0].kind else {
                panic!("raster");
            };
            let png = document.image(image.image_ref.as_str()).expect("asset");
            let (_, _, pixels) = png_contents(png).expect("png");
            assert_eq!(
                &pixels[..4],
                &[
                    index as u8,
                    (index as u8).wrapping_mul(3),
                    255 - index as u8,
                    255
                ]
            );
        }
    }

    #[test]
    fn export_respects_scale_hidden_and_background_options() {
        let mut document = Document::new_named(DocumentKind::Design, "Options");
        let page = document.default_page().expect("page");
        let frame = document
            .create_node(Some(page), NodeKind::Frame, "Canvas")
            .expect("frame")
            .0;
        document
            .set_transform(frame, Transform::new(0.0, 0.0, 40.0, 20.0))
            .expect("transform");
        document.set_clip_content(frame, true).expect("clip");
        let visible = document
            .create_node(Some(frame), NodeKind::Rectangle, "Visible")
            .expect("visible")
            .0;
        document
            .set_transform(visible, Transform::new(10.0, 5.0, 10.0, 10.0))
            .expect("visible transform");
        document
            .set_fills(visible, vec![Paint::solid(Color::from_rgb8(255, 0, 0))])
            .expect("visible fill");
        let hidden = document
            .create_node(Some(frame), NodeKind::Rectangle, "Hidden")
            .expect("hidden")
            .0;
        document
            .set_transform(hidden, Transform::new(0.0, 0.0, 40.0, 20.0))
            .expect("hidden transform");
        document
            .set_fills(hidden, vec![Paint::solid(Color::from_rgb8(0, 0, 255))])
            .expect("hidden fill");
        document.set_visible(hidden, false).expect("hide");

        let bytes = export_psd(
            &document,
            &PsdExportOptions {
                scale: 0.5,
                include_hidden: false,
                background: Some(Color::from_rgb8(0, 255, 0)),
                ..Default::default()
            },
        )
        .expect("export");
        let parsed = ag_psd::read_psd(
            &bytes,
            &ag_psd::psd::ReadOptions {
                use_image_data: Some(true),
                ..Default::default()
            },
        )
        .expect("parses");
        assert_eq!(parsed.width, 20.0);
        assert_eq!(parsed.height, 10.0);
        let composite = parsed.image_data.expect("composite");
        assert_eq!(&composite.data[..4], &[0, 255, 0, 255]);
        fn find<'a>(layers: &'a [Layer], name: &str) -> Option<&'a Layer> {
            layers.iter().find_map(|layer| {
                if layer.additional_info.name.as_deref() == Some(name) {
                    Some(layer)
                } else {
                    layer
                        .children
                        .as_deref()
                        .and_then(|children| find(children, name))
                }
            })
        }
        let layers = parsed.children.expect("layers");
        let visible = find(&layers, "Visible").expect("visible layer");
        assert_eq!(
            visible
                .image_data
                .as_ref()
                .map(|pixels| (pixels.width, pixels.height)),
            Some((5, 5))
        );
        assert!(find(&layers, "Hidden").is_none());
        assert!(find(&layers, "Canvas").is_some_and(|layer| layer.children.is_some()));
    }

    #[test]
    fn enforces_psd_limits_and_reports_corrupt_inputs() {
        let bytes = sample_psd();
        let limits = IoLimits {
            max_psd_pixels: 100,
            ..IoLimits::default()
        };
        assert!(matches!(
            read_document_with_limits_for_test(&bytes, &limits),
            Err(IoError::LimitExceeded { .. })
        ));
        assert!(matches!(
            read_document(b"8BPStruncated"),
            Err(IoError::InvalidPsd(_) | IoError::UnknownFormat)
        ));
        let mut broken = bytes;
        broken.truncate(broken.len() / 2);
        assert!(read_document(&broken).is_err());
    }

    fn read_document_with_limits_for_test(
        bytes: &[u8],
        limits: &IoLimits,
    ) -> Result<Document, IoError> {
        let registry = open_pencil_io::IoRegistry::with_limits(limits.clone());
        registry.read_document(bytes)
    }

    #[test]
    fn rejects_limit_exceeded_output() {
        let document = Document::new(DocumentKind::Design);
        let limits = IoLimits {
            max_output_bytes: 16,
            ..IoLimits::default()
        };
        assert!(matches!(
            write_document_with_limits(&document, &limits),
            Err(IoError::OutputTooLarge { .. })
        ));
    }

    #[test]
    fn roundtrips_editable_vector_shape_with_local_coordinates() {
        let vector = Layer {
            additional_info: LayerAdditionalInfo {
                name: Some(String::from("Shape")),
                vector_mask: Some(ag_psd::psd::LayerVectorMask {
                    invert: Some(false),
                    disable: Some(false),
                    paths: vec![ag_psd::psd::BezierPath {
                        open: false,
                        operation: None,
                        fill_rule: ag_psd::psd::FillRule::NonZero,
                        knots: vec![
                            ag_psd::psd::BezierKnot {
                                linked: false,
                                points: vec![10.0, 10.0, 10.0, 10.0, 10.0, 10.0],
                            },
                            ag_psd::psd::BezierKnot {
                                linked: false,
                                points: vec![50.0, 10.0, 50.0, 10.0, 50.0, 10.0],
                            },
                            ag_psd::psd::BezierKnot {
                                linked: false,
                                points: vec![50.0, 40.0, 50.0, 40.0, 50.0, 40.0],
                            },
                        ],
                    }],
                    ..Default::default()
                }),
                vector_fill: Some(ag_psd::psd::VectorContent::Color(PsdColor::Rgb(Rgb {
                    r: 20.0,
                    g: 200.0,
                    b: 90.0,
                }))),
                vector_stroke: Some(ag_psd::psd::VectorStroke {
                    stroke_enabled: Some(true),
                    fill_enabled: Some(true),
                    content: Some(ag_psd::psd::VectorContent::Color(PsdColor::Rgb(Rgb {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                    }))),
                    ..Default::default()
                }),
                ..Default::default()
            },
            top: Some(10.0),
            left: Some(10.0),
            bottom: Some(40.0),
            right: Some(50.0),
            opacity: Some(1.0),
            blend_mode: Some(BlendMode::Normal),
            ..Default::default()
        };
        let psd = Psd {
            width: 64.0,
            height: 48.0,
            bits_per_channel: Some(8.0),
            color_mode: Some(ColorMode::Rgb),
            children: Some(vec![vector]),
            image_data: Some(rgba(64, 48, [255, 255, 255, 255])),
            ..Default::default()
        };
        let bytes = write_psd(
            &psd,
            &WriteOptions {
                no_background: Some(true),
                ..Default::default()
            },
        );
        let document = read_document(&bytes).expect("vector imports");
        let shape = node_by_name(&document, "Shape");
        assert_eq!(shape.kind, NodeKind::Vector);
        assert_eq!(
            (shape.transform.x, shape.transform.y, shape.transform.width),
            (10.0, 10.0, 40.0)
        );
        let path = shape
            .plugin_data
            .get("svg.path")
            .and_then(|value| match value {
                open_pencil_graph::DataValue::String(text) => Some(text.as_str()),
                _ => None,
            })
            .expect("vector path is preserved");
        assert!(path.starts_with("M 0 0"));
        assert!(!shape.strokes.is_empty());

        let written = write_document_as(&document, DocumentFormat::Psd).expect("vector export");
        assert!(written.windows(8).any(|window| window == b"8BIMvmsk"));
        let reread = read_document(&written).expect("vector reimport");
        let shape = node_by_name(&reread, "Shape");
        assert_eq!(shape.kind, NodeKind::Vector);
        assert_eq!(
            shape.transform.width, 40.0,
            "vector layer bounds and path survive export"
        );
        let path_again = shape
            .plugin_data
            .get("svg.path")
            .and_then(|value| match value {
                open_pencil_graph::DataValue::String(text) => Some(text.as_str()),
                _ => None,
            })
            .expect("vector path survives");
        assert!(path_again.starts_with("M 0 0"));
    }

    #[test]
    fn preserves_psd_specific_effect_metadata_in_roundtrip() {
        let mut layer = raster_layer("Glow", 5.0, 6.0, rgba(4, 4, [20, 40, 60, 255]));
        layer.additional_info.effects = Some(ag_psd::psd::LayerEffectsInfo {
            scale: Some(1.0),
            outer_glow: Some(ag_psd::psd::LayerEffectsOuterGlow {
                present: Some(true),
                enabled: Some(true),
                size: Some(ag_psd::psd::UnitsValue {
                    units: ag_psd::psd::Units::Pixels,
                    value: 7.0,
                }),
                color: Some(PsdColor::Rgb(Rgb {
                    r: 255.0,
                    g: 0.0,
                    b: 0.0,
                })),
                opacity: Some(0.75),
                ..Default::default()
            }),
            satin: Some(ag_psd::psd::LayerEffectSatin {
                present: Some(true),
                enabled: Some(true),
                size: Some(ag_psd::psd::UnitsValue {
                    units: ag_psd::psd::Units::Pixels,
                    value: 3.0,
                }),
                opacity: Some(0.5),
                ..Default::default()
            }),
            ..Default::default()
        });
        let psd = Psd {
            width: 32.0,
            height: 24.0,
            bits_per_channel: Some(8.0),
            color_mode: Some(ColorMode::Rgb),
            children: Some(vec![layer]),
            image_data: Some(rgba(32, 24, [255, 255, 255, 255])),
            ..Default::default()
        };
        let bytes = write_psd(
            &psd,
            &WriteOptions {
                no_background: Some(true),
                ..Default::default()
            },
        );
        let document = read_document(&bytes).expect("imports");
        let written = write_document_as(&document, DocumentFormat::Psd).expect("exports");
        let parsed = ag_psd::read_psd(
            &written,
            &ag_psd::psd::ReadOptions {
                use_image_data: Some(true),
                ..Default::default()
            },
        )
        .expect("parses");
        let layer = parsed
            .children
            .expect("layers")
            .into_iter()
            .find(|layer| layer.additional_info.name.as_deref() == Some("Glow"))
            .expect("glow layer");
        let effects = layer.additional_info.effects.expect("effects");
        let glow = effects.outer_glow.expect("outer glow");
        assert_eq!(glow.enabled, Some(true));
        assert_eq!(
            glow.size.as_ref().map(|value| value.value),
            Some(7.0),
            "outer glow size survives"
        );
        let satin = effects.satin.expect("satin");
        assert_eq!(satin.opacity, Some(0.5));
    }

    #[test]
    fn preserves_text_runs_warp_and_extra_style_fields() {
        let mut layer = text_layer("Rich", 10.0, 20.0, "Hello world");
        let text = layer.additional_info.text.as_mut().expect("text");
        if let Some(style) = text.style.as_mut() {
            style.underline = Some(true);
            style.kerning = Some(20.0);
            style.horizontal_scale = Some(1.1);
        }
        text.style_runs = Some(vec![
            ag_psd::psd::TextStyleRun {
                length: 5.0,
                style: TextStyle {
                    font: Some(Font {
                        name: String::from("Inter-Bold"),
                        script: Some(0.0),
                        font_type: Some(0.0),
                        synthetic: Some(0.0),
                    }),
                    font_size: Some(24.0),
                    fill_color: Some(PsdColor::Rgb(Rgb {
                        r: 255.0,
                        g: 0.0,
                        b: 0.0,
                    })),
                    underline: Some(true),
                    ..Default::default()
                },
            },
            ag_psd::psd::TextStyleRun {
                length: 6.0,
                style: TextStyle {
                    font: Some(Font {
                        name: String::from("Inter-Regular"),
                        script: Some(0.0),
                        font_type: Some(0.0),
                        synthetic: Some(0.0),
                    }),
                    font_size: Some(12.0),
                    ..Default::default()
                },
            },
        ]);
        text.paragraph_style_runs = Some(vec![ag_psd::psd::ParagraphStyleRun {
            length: 11.0,
            style: ParagraphStyle {
                justification: Some(Justification::Center),
                start_indent: Some(10.0),
                ..Default::default()
            },
        }]);
        text.warp = Some(ag_psd::psd::Warp {
            style: Some(ag_psd::psd::WarpStyle::Arc),
            value: Some(30.0),
            ..Default::default()
        });
        let psd = Psd {
            width: 64.0,
            height: 48.0,
            bits_per_channel: Some(8.0),
            color_mode: Some(ColorMode::Rgb),
            children: Some(vec![layer]),
            image_data: Some(rgba(64, 48, [255, 255, 255, 255])),
            ..Default::default()
        };
        let bytes = write_psd(
            &psd,
            &WriteOptions {
                no_background: Some(true),
                ..Default::default()
            },
        );
        let document = read_document(&bytes).expect("text imports");
        let written = write_document_as(&document, DocumentFormat::Psd).expect("text exports");
        let parsed = ag_psd::read_psd(
            &written,
            &ag_psd::psd::ReadOptions {
                use_image_data: Some(true),
                ..Default::default()
            },
        )
        .expect("parses");
        let layer = parsed
            .children
            .expect("layers")
            .into_iter()
            .find(|layer| layer.additional_info.name.as_deref() == Some("Rich"))
            .expect("rich text layer");
        let text = layer.additional_info.text.expect("text data");
        let base = text.style.clone().expect("base style");
        assert_eq!(base.underline, Some(true));
        assert_eq!(base.kerning, Some(20.0));
        let runs = text.style_runs.expect("style runs");
        assert_eq!(runs.len(), 2);
        assert_eq!(
            runs[0].style.font.as_ref().map(|font| font.name.as_str()),
            Some("Inter-Bold")
        );
        assert_eq!(runs[0].style.underline.or(base.underline), Some(true));
        let start_indent = text
            .paragraph_style_runs
            .as_ref()
            .and_then(|runs| runs.first())
            .and_then(|run| run.style.start_indent)
            .or(text
                .paragraph_style
                .as_ref()
                .and_then(|style| style.start_indent));
        assert_eq!(start_indent, Some(10.0));
        let warp = text.warp.expect("warp");
        assert_eq!(warp.style, Some(ag_psd::psd::WarpStyle::Arc));
    }

    #[test]
    fn roundtrips_adjustment_and_smart_object_layers() {
        let adjustment = Layer {
            additional_info: LayerAdditionalInfo {
                name: Some(String::from("Invert")),
                adjustment: Some(ag_psd::psd::AdjustmentLayer::Invert(
                    ag_psd::psd::InvertAdjustment,
                )),
                ..Default::default()
            },
            top: Some(0.0),
            left: Some(0.0),
            bottom: Some(16.0),
            right: Some(16.0),
            opacity: Some(1.0),
            blend_mode: Some(BlendMode::Normal),
            ..Default::default()
        };
        let mut smart = raster_layer("Smart", 4.0, 4.0, rgba(4, 4, [10, 20, 30, 255]));
        smart.additional_info.placed_layer = Some(ag_psd::psd::PlacedLayer {
            id: String::from("deadbeef-0000-0000-0000-000000000000"),
            layer_type: Some(ag_psd::psd::PlacedLayerType::Raster),
            transform: vec![4.0, 4.0, 8.0, 4.0, 8.0, 8.0, 4.0, 8.0],
            width: Some(4.0),
            height: Some(4.0),
            ..Default::default()
        });
        let psd = Psd {
            width: 32.0,
            height: 32.0,
            bits_per_channel: Some(8.0),
            color_mode: Some(ColorMode::Rgb),
            children: Some(vec![adjustment, smart]),
            image_data: Some(rgba(32, 32, [255, 255, 255, 255])),
            ..Default::default()
        };
        let bytes = write_psd(
            &psd,
            &WriteOptions {
                no_background: Some(true),
                ..Default::default()
            },
        );
        let document = read_document(&bytes).expect("imports");
        let written = write_document_as(&document, DocumentFormat::Psd).expect("exports");
        let parsed = ag_psd::read_psd(
            &written,
            &ag_psd::psd::ReadOptions {
                use_image_data: Some(true),
                ..Default::default()
            },
        )
        .expect("parses");
        let layers = parsed.children.expect("layers");
        let adjustment = layers
            .iter()
            .find(|layer| layer.additional_info.name.as_deref() == Some("Invert"))
            .expect("adjustment layer");
        assert!(matches!(
            adjustment.additional_info.adjustment,
            Some(ag_psd::psd::AdjustmentLayer::Invert(
                ag_psd::psd::InvertAdjustment
            ))
        ));
        let smart = layers
            .iter()
            .find(|layer| layer.additional_info.name.as_deref() == Some("Smart"))
            .expect("smart object layer");
        let placed = smart
            .additional_info
            .placed_layer
            .as_ref()
            .expect("placed layer");
        assert_eq!(placed.id, "deadbeef-0000-0000-0000-000000000000");
        assert_eq!(placed.width, Some(4.0));
        assert_eq!(placed.transform.len(), 8);
    }

    #[test]
    fn preserves_pixel_layer_masks_through_roundtrip() {
        let mut layer = raster_layer("Masked", 2.0, 2.0, rgba(4, 4, [200, 40, 20, 255]));
        let mut mask_data = Vec::with_capacity(4 * 4 * 4);
        for _ in 0..16 {
            mask_data.extend_from_slice(&[128, 128, 128, 255]);
        }
        layer.additional_info.mask = Some(ag_psd::psd::LayerMaskData {
            top: Some(2.0),
            left: Some(2.0),
            bottom: Some(6.0),
            right: Some(6.0),
            default_color: Some(0.0),
            disabled: Some(false),
            user_mask_density: Some(1.0),
            image_data: Some(PixelData {
                width: 4,
                height: 4,
                data: mask_data,
            }),
            ..Default::default()
        });
        let psd = Psd {
            width: 12.0,
            height: 12.0,
            bits_per_channel: Some(8.0),
            color_mode: Some(ColorMode::Rgb),
            children: Some(vec![layer]),
            image_data: Some(rgba(12, 12, [255, 255, 255, 255])),
            ..Default::default()
        };
        let bytes = write_psd(
            &psd,
            &WriteOptions {
                no_background: Some(true),
                ..Default::default()
            },
        );
        let document = read_document(&bytes).expect("masked PSD imports");
        let masked = node_by_name(&document, "Masked");
        let PaintKind::Image(image) = &masked.fills[0].kind else {
            panic!("baked raster fill");
        };
        let png = document
            .image(image.image_ref.as_str())
            .expect("baked asset");
        let (_, _, baked) = png_contents(png).expect("png");
        assert!((i32::from(baked[3]) - 128).abs() <= 2);

        let written = write_document_as(&document, DocumentFormat::Psd).expect("masked export");
        let parsed = ag_psd::read_psd(
            &written,
            &ag_psd::psd::ReadOptions {
                use_image_data: Some(true),
                ..Default::default()
            },
        )
        .expect("parses");
        let layer = parsed
            .children
            .expect("layers")
            .into_iter()
            .find(|layer| layer.additional_info.name.as_deref() == Some("Masked"))
            .expect("masked layer");
        let raw = layer.image_data.as_ref().expect("unmasked pixels");
        assert_eq!(raw.data[3], 255, "bitmap pixels stay unmasked");
        let mask = layer.additional_info.mask.expect("mask is re-emitted");
        assert_eq!(mask.left, Some(2.0));
        assert_eq!(mask.top, Some(2.0));
        let mask_pixels = mask.image_data.as_ref().expect("mask pixels");
        assert_eq!((mask_pixels.width, mask_pixels.height), (4, 4));
        assert!((i32::from(mask_pixels.data[0]) - 128).abs() <= 2);

        let reread = read_document(&written).expect("masked PSD reimports");
        let masked = node_by_name(&reread, "Masked");
        let PaintKind::Image(image) = &masked.fills[0].kind else {
            panic!("reimported raster fill");
        };
        let png = reread
            .image(image.image_ref.as_str())
            .expect("reimported asset");
        let (_, _, baked) = png_contents(png).expect("png");
        assert!((i32::from(baked[3]) - 128).abs() <= 2);
    }
}
