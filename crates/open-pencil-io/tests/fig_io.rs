#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use open_pencil_fig::archive::FigArchive;
    use open_pencil_fig::container::Kind;
    use open_pencil_fig::kiwi::Encoder;
    use open_pencil_fig::kiwi::Schema;
    use open_pencil_fig::kiwi::Value;
    use open_pencil_fig::kiwi::value::{decode_message, encode_message};
    use open_pencil_fig::model::{GUID, NodeChange, NodePhase, NodeType, ParentIndex};
    use open_pencil_graph::{
        Color, CornerRadii, DataValue, Document, DocumentKind, Effect, GradientStop,
        ImageScaleMode, Node, NodeKind, Paint, PaintKind, Point, Stroke, StrokeCap, StrokeJoin,
        TextAlign, TextPayload, Transform,
    };
    use open_pencil_io::{
        DocumentFormat, IoError, IoLimits, IoRegistry, document_to_fig_archive,
        document_to_fig_archive_with_limits, fig_archive_to_document, from_fig_bytes,
        from_fig_bytes_with_limits, read_document, write_document, write_document_as,
    };

    fn fixture_path(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name)
    }

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(fixture_path(name)).expect("fixture is readable")
    }

    fn board_fixture() -> Vec<u8> {
        std::fs::read(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../packages/docs/public/__board-probe.jam"),
        )
        .expect("board fixture is readable")
    }

    fn node_by_name<'a>(document: &'a Document, name: &str) -> &'a Node {
        document
            .nodes()
            .find(|node| node.name.as_str() == name)
            .unwrap_or_else(|| panic!("node {name} is present"))
    }

    fn normalized_snapshot(document: &Document) -> open_pencil_graph::DocumentSnapshot {
        let mut snapshot = document.snapshot();
        snapshot.revision = 0;
        for slot in &mut snapshot.slots {
            if let Some(node) = &mut slot.node
                && let Some(source) = &mut node.source
            {
                source.raw = None;
            }
        }
        snapshot
    }

    fn source_record_bytes(node: &Node) -> Option<Vec<u8>> {
        let raw = node.source.as_deref()?.raw.as_deref()?;
        let DataValue::Object(map) = raw else {
            return None;
        };
        let Some(DataValue::String(text)) = map.get("record") else {
            return None;
        };
        Some(STANDARD.decode(text).expect("record base64"))
    }

    fn source_schema(document: &Document) -> (Schema, usize) {
        let page = document.default_page().expect("document has a page");
        let node = document.get(page).expect("page node");
        let raw = node
            .source
            .as_deref()
            .and_then(|source| source.raw.as_deref())
            .expect("page raw metadata");
        let DataValue::Object(map) = raw else {
            panic!("page raw is an object");
        };
        let document_value = map.get("document").expect("document metadata");
        let DataValue::Object(document_map) = document_value else {
            panic!("document metadata is an object");
        };
        let Some(DataValue::String(schema_text)) = document_map.get("schema") else {
            panic!("schema text");
        };
        let schema_bytes = STANDARD.decode(schema_text).expect("schema base64");
        let schema = Schema::parse(&schema_bytes).expect("schema parses");
        let definition = schema
            .definition("NodeChange")
            .expect("NodeChange definition");
        (schema, definition)
    }

    fn assert_equivalent_documents(first: &Document, second: &Document) {
        first.validate().expect("first document validates");
        second.validate().expect("second document validates");
        assert_eq!(
            normalized_snapshot(first),
            normalized_snapshot(second),
            "graph structure and fields are equivalent"
        );
        assert_eq!(first.pages().len(), second.pages().len());
        assert_eq!(first.node_count(), second.node_count());

        let (schema, definition) = source_schema(first);
        for (before, after) in first.nodes().zip(second.nodes()) {
            assert_eq!(before.id, after.id);
            assert_eq!(
                before
                    .source
                    .as_deref()
                    .and_then(|source| source.external_id.clone()),
                after
                    .source
                    .as_deref()
                    .and_then(|source| source.external_id.clone())
            );
            let before_bytes = source_record_bytes(before).expect("first record preserved");
            let after_bytes = source_record_bytes(after).expect("second record preserved");
            let before_change: NodeChange =
                open_pencil_fig::kiwi::from_message(&schema, &before_bytes, 0, definition)
                    .expect("first record decodes");
            let after_change: NodeChange =
                open_pencil_fig::kiwi::from_message(&schema, &after_bytes, 0, definition)
                    .expect("second record decodes");
            assert_eq!(
                before_change, after_change,
                "record fields of {} survive round-trip",
                before.name
            );
        }
    }

    fn assert_archive_roundtrip(name: &str) {
        let bytes = fixture(name);
        let original_archive = FigArchive::read(&bytes).expect("fixture archive reads");
        let document = from_fig_bytes(&bytes).expect("fixture converts");
        document.validate().expect("document validates");
        let archive = document_to_fig_archive(&document).expect("archive builds");
        let written = archive.write().expect("archive writes");
        let written_archive = FigArchive::read(&written).expect("written archive reads");
        assert_eq!(written_archive.kind, original_archive.kind);
        assert_eq!(written_archive.version, original_archive.version);
        assert_eq!(written_archive.schema, original_archive.schema);
        assert_eq!(
            written_archive.schema_deflated,
            original_archive.schema_deflated
        );
        assert_eq!(
            written_archive.thumbnail_png,
            original_archive.thumbnail_png
        );
        assert_eq!(written_archive.meta_json, original_archive.meta_json);
        assert_eq!(written_archive.images, original_archive.images);
        assert_eq!(written_archive.videos, original_archive.videos);

        let existing_reader = open_pencil_fig::Document::open(&written).expect("fig reader reads");
        let original_reader =
            open_pencil_fig::Document::open(&bytes).expect("fig reader reads source");
        assert_eq!(
            existing_reader.page_manifest().expect("written manifest"),
            original_reader.page_manifest().expect("source manifest")
        );
        assert_eq!(
            existing_reader.index.records.len(),
            original_reader.index.records.len()
        );
        assert!(existing_reader.expand_page(0).is_some());

        let reread = from_fig_bytes(&written).expect("written bytes convert");
        assert_equivalent_documents(&document, &reread);
        assert_eq!(reread.kind(), document.kind());
        assert_eq!(reread.name(), document.name());

        // The public helpers used by app/CLI stay in agreement.
        let from_archive = fig_archive_to_document(&original_archive).expect("archive converts");
        assert_eq!(
            normalized_snapshot(&from_archive),
            normalized_snapshot(&document)
        );
    }

    #[test]
    fn reads_circle_text_fixture_with_expected_properties() {
        let document = from_fig_bytes(&fixture("circle-text.fig")).expect("read");
        document.validate().expect("valid");
        assert_eq!(document.kind(), DocumentKind::Design);
        assert_eq!(document.name(), "ArnoWithCircleText");
        assert_eq!(document.pages().len(), 2);
        let page_names: Vec<&str> = document
            .pages()
            .iter()
            .map(|page| document.get(*page).expect("page").name.as_str())
            .collect();
        assert_eq!(page_names, ["Page 1", "Internal Only Canvas"]);
        let page = document.default_page().expect("default page");
        assert_eq!(document.children(page).expect("children").len(), 1);

        let frame = node_by_name(&document, "DomeSticker");
        assert_eq!(frame.kind, NodeKind::Frame);
        assert_eq!(frame.parent, Some(page));
        let group = node_by_name(&document, "Group 2");
        assert_eq!(group.kind, NodeKind::Group);
        let ellipse = node_by_name(&document, "back");
        assert_eq!(ellipse.kind, NodeKind::Ellipse);
        assert!(!ellipse.fills.is_empty());

        let text = node_by_name(&document, "ArnoCoenen.art");
        assert_eq!(text.kind, NodeKind::Text);
        let payload = text.text.as_deref().expect("text payload");
        assert_eq!(payload.content.as_ref(), "ArnoCoenen.art");
        assert_eq!(payload.font_family.as_str(), "Galada");
        assert_eq!(payload.font_size, 80.0);
        assert_eq!(payload.align, TextAlign::Center);
        assert_eq!(payload.font_weight, 400);
        assert!(!text.fills.is_empty());
    }

    #[test]
    fn reads_shapes_images_and_text_fixture() {
        let document = from_fig_bytes(&fixture("gold-preview.fig")).expect("read");
        document.validate().expect("valid");
        assert_eq!(document.pages().len(), 2);
        assert!(document.node_count() > 3000);
        assert_eq!(document.name(), "Untitled");

        let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
        let mut image_fills = 0usize;
        let mut gradient_fills = 0usize;
        let mut effects = 0usize;
        let mut linked_instances = 0usize;
        for node in document.nodes() {
            let label = match node.kind {
                NodeKind::Canvas => "canvas",
                NodeKind::Frame => "frame",
                NodeKind::Group => "group",
                NodeKind::Component => "component",
                NodeKind::ComponentSet => "component_set",
                NodeKind::Instance => "instance",
                NodeKind::Text => "text",
                NodeKind::Vector => "vector",
                NodeKind::Rectangle => "rectangle",
                NodeKind::Ellipse => "ellipse",
                NodeKind::Polygon => "polygon",
                _ => "other",
            };
            *counts.entry(label).or_default() += 1;
            for paint in &node.fills {
                match &paint.kind {
                    PaintKind::Image(_) => image_fills += 1,
                    PaintKind::LinearGradient { .. } | PaintKind::RadialGradient { .. } => {
                        gradient_fills += 1;
                    }
                    PaintKind::Solid(_) | PaintKind::MeshGradient(_) | PaintKind::Shader(_) => {}
                }
            }
            effects += node.effects.len();
            if node.kind == NodeKind::Instance && node.component_id.is_some() {
                linked_instances += 1;
            }
        }
        assert_eq!(counts.get("component"), Some(&1293));
        assert_eq!(counts.get("instance"), Some(&1504));
        assert_eq!(counts.get("text"), Some(&87));
        assert_eq!(image_fills, 3);
        assert_eq!(gradient_fills, 3);
        assert!(effects >= 80);
        assert!(linked_instances >= 1000);
        assert!(
            document
                .nodes()
                .filter(|node| node.kind == NodeKind::Text)
                .filter_map(|node| node.text.as_deref())
                .any(|text| text.content.as_ref() == "Rag 123")
        );
        for instance in document
            .nodes()
            .filter(|node| node.kind == NodeKind::Instance)
            .take(20)
        {
            if let Some(component) = instance.component_id {
                assert_eq!(
                    document.get(component).expect("component exists").kind,
                    NodeKind::Component
                );
            }
        }
    }

    #[test]
    fn reads_slots_and_components_fixture() {
        let document = from_fig_bytes(&fixture("slots.fig")).expect("read");
        document.validate().expect("valid");
        assert_eq!(document.pages().len(), 3);
        let names: Vec<&str> = document
            .pages()
            .iter()
            .map(|page| document.get(*page).expect("page").name.as_str())
            .collect();
        assert_eq!(names, ["Page 1", "Internal Only Canvas", "Slots fixture"]);
        assert!(
            document
                .nodes()
                .any(|node| node.kind == NodeKind::ComponentSet)
        );
        let components = document
            .nodes()
            .filter(|node| node.kind == NodeKind::Component)
            .count();
        assert_eq!(components, 8);
        let instances: Vec<&Node> = document
            .nodes()
            .filter(|node| node.kind == NodeKind::Instance)
            .collect();
        assert_eq!(instances.len(), 22);
        assert!(instances.iter().any(|node| node.component_id.is_some()));
        assert!(
            document
                .nodes()
                .filter_map(|node| node.text.as_deref())
                .any(|text| text.content.contains("Card title"))
        );
    }

    #[test]
    fn reads_variable_override_fixture_and_board() {
        let document = from_fig_bytes(&fixture("variable-override-precedence.fig")).expect("read");
        document.validate().expect("valid");
        assert_eq!(document.pages().len(), 3);
        assert!(
            document
                .nodes()
                .any(|node| node.name.as_str() == "Set" && node.kind == NodeKind::ComponentSet)
        );
        let instances = document
            .nodes()
            .filter(|node| node.kind == NodeKind::Instance)
            .count();
        assert_eq!(instances, 6);

        let board = from_fig_bytes(&board_fixture()).expect("board read");
        board.validate().expect("board valid");
        assert_eq!(board.kind(), DocumentKind::Board);
        assert_eq!(board.name(), "Untitled");
        assert_eq!(board.pages().len(), 1);
        let page = board.default_page().expect("board page");
        assert_eq!(board.get(page).expect("page").name.as_str(), "Board");
        let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
        for node in board.nodes() {
            *counts
                .entry(match node.kind {
                    NodeKind::Canvas => "canvas",
                    NodeKind::Section => "section",
                    NodeKind::Sticky => "sticky",
                    NodeKind::ShapeWithText => "shape_with_text",
                    NodeKind::Connector => "connector",
                    NodeKind::Text => "text",
                    _ => "other",
                })
                .or_default() += 1;
        }
        assert_eq!(counts.get("canvas"), Some(&1));
        assert_eq!(counts.get("section"), Some(&1));
        assert_eq!(counts.get("sticky"), Some(&4));
        assert_eq!(counts.get("shape_with_text"), Some(&6));
        assert_eq!(counts.get("connector"), Some(&8));
        assert_eq!(counts.get("text"), Some(&2));
    }

    #[test]
    fn round_trips_every_fixture_semantically() {
        for name in [
            "circle-text.fig",
            "gold-preview.fig",
            "slots.fig",
            "variable-override-precedence.fig",
        ] {
            assert_archive_roundtrip(name);
        }

        let board_bytes = board_fixture();
        let original_archive = FigArchive::read(&board_bytes).expect("board archive");
        let document = from_fig_bytes(&board_bytes).expect("board convert");
        assert_eq!(document.kind(), DocumentKind::Board);
        let written = write_document(&document).expect("board write");
        let archive = FigArchive::read(&written).expect("board archive read");
        assert_eq!(archive.kind, Kind::Board);
        assert_eq!(archive.meta_json, original_archive.meta_json);
        let reread = from_fig_bytes(&written).expect("board reread");
        assert_equivalent_documents(&document, &reread);
        assert_eq!(reread.kind(), DocumentKind::Board);
    }

    #[test]
    fn writes_new_documents_without_source_metadata() {
        let mut document = Document::new_named(DocumentKind::Design, "Fresh");
        let page = document.default_page().expect("page");
        let (frame, _) = document
            .create_node(Some(page), NodeKind::Frame, "Card")
            .expect("frame");
        document
            .set_transform(frame, Transform::new(12.0, 24.0, 320.0, 180.0))
            .expect("transform");
        document
            .set_corner_radius(frame, CornerRadii::uniform(8.0))
            .expect("radius");
        document
            .set_fills(frame, vec![Paint::solid(Color::from_rgb8(255, 128, 0))])
            .expect("fills");
        document
            .set_strokes(
                frame,
                vec![Stroke {
                    paint: Paint::solid(Color::from_rgb8(10, 20, 30)),
                    weight: 2.0,
                    align: open_pencil_graph::StrokeAlign::Inside,
                    cap: StrokeCap::Round,
                    join: StrokeJoin::Round,
                    dash_pattern: vec![4.0, 2.0],
                    visible: true,
                }],
            )
            .expect("strokes");
        document
            .set_effects(
                frame,
                vec![Effect::DropShadow(open_pencil_graph::BoxShadow {
                    color: Color::new(0.0, 0.0, 0.0, 0.25),
                    offset: open_pencil_graph::Point::new(0.0, 4.0),
                    blur: 12.0,
                    spread: 0.0,
                    visible: true,
                })],
            )
            .expect("effects");
        let (text, _) = document
            .create_node(Some(frame), NodeKind::Text, "Title")
            .expect("text");
        document
            .set_transform(text, Transform::new(16.0, 16.0, 200.0, 32.0))
            .expect("text transform");
        document
            .set_text(
                text,
                TextPayload {
                    content: Arc::from("Hello OpenPencil"),
                    font_family: "Inter".into(),
                    font_size: 24.0,
                    font_weight: 700,
                    italic: true,
                    letter_spacing: 0.5,
                    line_height: Some(30.0),
                    align: TextAlign::Center,
                    ..TextPayload::default()
                },
            )
            .expect("text payload");
        let (component, _) = document
            .create_node(Some(page), NodeKind::Component, "Button")
            .expect("component");
        let (instance, _) = document
            .create_node(Some(page), NodeKind::Instance, "Button Instance")
            .expect("instance");
        document
            .set_component_id(instance, Some(component))
            .expect("component ref");

        let bytes = write_document(&document).expect("new document writes");
        let archive = FigArchive::read(&bytes).expect("archive reads");
        assert_eq!(archive.kind, Kind::Design);
        assert!(
            archive
                .meta_json
                .as_deref()
                .is_some_and(|meta| meta.contains("\"Fresh\""))
        );
        let reread = from_fig_bytes(&bytes).expect("new document reads");
        reread.validate().expect("new document valid");
        assert_eq!(reread.kind(), DocumentKind::Design);
        assert_eq!(reread.name(), "Fresh");
        assert_eq!(reread.pages().len(), 1);
        assert_eq!(reread.node_count(), 5);

        let frame = node_by_name(&reread, "Card");
        assert_eq!(frame.kind, NodeKind::Frame);
        assert_eq!(frame.transform, Transform::new(12.0, 24.0, 320.0, 180.0));
        assert_eq!(frame.corner_radius, CornerRadii::uniform(8.0));
        assert_eq!(frame.fills.len(), 1);
        assert_eq!(frame.strokes.len(), 1);
        assert_eq!(frame.strokes[0].weight, 2.0);
        assert_eq!(frame.effects.len(), 1);

        let text = node_by_name(&reread, "Title");
        let payload = text.text.as_deref().expect("text payload");
        assert_eq!(payload.content.as_ref(), "Hello OpenPencil");
        assert_eq!(payload.font_size, 24.0);
        assert_eq!(payload.font_weight, 700);
        assert!(payload.italic);
        assert_eq!(payload.align, TextAlign::Center);
        assert_eq!(payload.line_height, Some(30.0));

        let instance = node_by_name(&reread, "Button Instance");
        let component_id = instance.component_id.expect("component link");
        assert_eq!(
            reread.get(component_id).expect("component").name.as_str(),
            "Button"
        );

        let edited = open_pencil_io::to_fig_bytes(&reread).expect("second write");
        let third = from_fig_bytes(&edited).expect("third read");
        assert_equivalent_documents(&reread, &third);
    }

    #[test]
    fn round_trips_radial_gradient_geometry() {
        let mut document = Document::new_named(DocumentKind::Design, "Radial");
        let page = document.default_page().expect("page");
        let cases = [
            ("Square", 120.0_f32, 120.0_f32, 60.0_f32, 60.0_f32, 45.0_f32),
            ("Wide", 320.0, 180.0, 80.0, 45.0, 70.0),
            ("Tall", 90.0, 260.0, 40.0, 195.0, 35.0),
            ("Zero Radius", 200.0, 150.0, 30.0, 130.0, 0.0),
        ];
        let radial_paint = |cx: f32, cy: f32, radius: f32| Paint {
            kind: PaintKind::RadialGradient {
                stops: vec![
                    GradientStop {
                        position: 0.0,
                        color: Color::from_rgb8(255, 0, 0),
                    },
                    GradientStop {
                        position: 1.0,
                        color: Color::from_rgb8(0, 0, 255),
                    },
                ],
                center: Point::new(cx, cy),
                radius,
            },
            opacity: 1.0,
            visible: true,
        };
        for (name, width, height, cx, cy, radius) in cases {
            let (node, _) = document
                .create_node(Some(page), NodeKind::Rectangle, name)
                .expect("node");
            document
                .set_transform(node, Transform::new(0.0, 0.0, width, height))
                .expect("transform");
            document
                .set_fills(node, vec![radial_paint(cx, cy, radius)])
                .expect("fills");
        }
        let (stroke_node, _) = document
            .create_node(Some(page), NodeKind::Rectangle, "Stroked")
            .expect("stroke node");
        document
            .set_transform(stroke_node, Transform::new(0.0, 0.0, 240.0, 100.0))
            .expect("stroke transform");
        document
            .set_strokes(
                stroke_node,
                vec![Stroke {
                    paint: radial_paint(60.0, 75.0, 25.0),
                    weight: 4.0,
                    align: open_pencil_graph::StrokeAlign::Inside,
                    cap: StrokeCap::Round,
                    join: StrokeJoin::Round,
                    dash_pattern: Vec::new(),
                    visible: true,
                }],
            )
            .expect("strokes");

        let bytes = write_document(&document).expect("write");
        let reread = from_fig_bytes(&bytes).expect("read");
        reread.validate().expect("valid");
        for (name, _, _, cx, cy, radius) in cases {
            let node = node_by_name(&reread, name);
            let PaintKind::RadialGradient {
                center,
                radius: actual,
                ..
            } = &node.fills[0].kind
            else {
                panic!("expected radial gradient fill on {name}");
            };
            assert!((center.x - cx).abs() < 0.01, "{name} center.x");
            assert!((center.y - cy).abs() < 0.01, "{name} center.y");
            assert!((actual - radius).abs() < 0.01, "{name} radius");
        }
        let stroked = node_by_name(&reread, "Stroked");
        let PaintKind::RadialGradient {
            center,
            radius: actual,
            ..
        } = &stroked.strokes[0].paint.kind
        else {
            panic!("expected radial gradient stroke");
        };
        assert!((center.x - 60.0).abs() < 0.01);
        assert!((center.y - 75.0).abs() < 0.01);
        assert!((actual - 25.0).abs() < 0.01);
    }

    #[test]
    fn edits_existing_document_and_preserves_untouched_fields() {
        let mut document = from_fig_bytes(&fixture("circle-text.fig")).expect("read");
        let page = document.default_page().expect("page");
        let frame_id = node_by_name(&document, "DomeSticker").id;
        let text_id = node_by_name(&document, "ArnoCoenen.art").id;
        document.rename(frame_id, "Renamed Frame").expect("rename");
        document.set_opacity(frame_id, 0.5).expect("opacity");
        document.move_to(frame_id, 42.0, 84.0).expect("move frame");
        document
            .resize(frame_id, 250.0, 150.0)
            .expect("resize frame");
        document
            .set_fills(
                frame_id,
                vec![Paint {
                    kind: PaintKind::Image(open_pencil_graph::ImagePaint {
                        image_ref: "deadbeef".into(),
                        scale_mode: ImageScaleMode::Fit,
                        adjustments: Default::default(),
                    }),
                    opacity: 0.75,
                    visible: true,
                }],
            )
            .expect("fills");
        document
            .set_text_content(text_id, "Edited text")
            .expect("text");
        let ellipse_id = node_by_name(&document, "back").id;
        let original_ellipse = document.get(ellipse_id).expect("ellipse").clone();

        let bytes = write_document(&document).expect("write");
        let reread = from_fig_bytes(&bytes).expect("read");
        reread.validate().expect("valid");
        let frame = reread
            .get(reread.pages()[0])
            .and_then(|_| {
                reread
                    .nodes()
                    .find(|node| node.name.as_str() == "Renamed Frame")
            })
            .expect("renamed frame");
        assert_eq!(frame.opacity, 0.5);
        assert_eq!(frame.transform, Transform::new(42.0, 84.0, 250.0, 150.0));
        assert_eq!(frame.fills.len(), 1);
        assert!(matches!(
            &frame.fills[0].kind,
            PaintKind::Image(image) if image.image_ref.as_str() == "deadbeef"
                && image.scale_mode == ImageScaleMode::Fit
        ));
        let text = node_by_name(&reread, "ArnoCoenen.art");
        assert_eq!(
            text.text.as_deref().expect("text").content.as_ref(),
            "Edited text"
        );
        let ellipse = reread
            .nodes()
            .find(|node| node.id == ellipse_id)
            .expect("ellipse keeps id");
        assert_eq!(ellipse.name, original_ellipse.name);
        assert_eq!(ellipse.kind, original_ellipse.kind);
        assert_eq!(ellipse.transform, original_ellipse.transform);
        assert_eq!(ellipse.fills, original_ellipse.fills);
        assert_eq!(
            ellipse
                .source
                .as_deref()
                .and_then(|s| s.external_id.clone()),
            original_ellipse
                .source
                .as_deref()
                .and_then(|s| s.external_id.clone())
        );
        // Unrelated records stay byte-decoded equal to the first read.
        let (schema, definition) = source_schema(&reread);
        for node in reread.nodes() {
            if node.id == frame_id || node.id == text_id {
                continue;
            }
            let before = source_record_bytes(document.get(node.id).expect("original node"))
                .expect("original raw");
            let after = source_record_bytes(node).expect("round-trip raw");
            let before_change: NodeChange =
                open_pencil_fig::kiwi::from_message(&schema, &before, 0, definition)
                    .expect("decode");
            let after_change: NodeChange =
                open_pencil_fig::kiwi::from_message(&schema, &after, 0, definition)
                    .expect("decode");
            assert_eq!(before_change, after_change);
        }
        let _ = page;
    }

    #[test]
    fn exports_deck_and_jam_with_matching_kind() {
        let document = from_fig_bytes(&fixture("circle-text.fig")).expect("read");
        let registry = IoRegistry::new();
        for (format, expected) in [
            (DocumentFormat::Fig, Kind::Design),
            (DocumentFormat::Jam, Kind::Board),
            (DocumentFormat::Deck, Kind::Slides),
        ] {
            let bytes = registry
                .write_document_as(&document, format)
                .expect("explicit format write");
            let archive = FigArchive::read(&bytes).expect("archive reads");
            assert_eq!(archive.kind, expected);
            let reread = registry.read_document(&bytes).expect("read back");
            assert_eq!(
                reread.kind(),
                format.document_kind().expect("supported kind")
            );
            assert_eq!(reread.node_count(), document.node_count());
        }
        let deck = document_to_fig_archive_with_limits(
            &document,
            Some(DocumentFormat::Deck),
            &IoLimits::default(),
        )
        .expect("deck archive");
        assert_eq!(deck.kind, Kind::Slides);
        let bytes = write_document_as(&document, DocumentFormat::Jam).expect("jam bytes");
        assert_eq!(
            FigArchive::read(&bytes).expect("jam archive").kind,
            Kind::Board
        );
        assert!(matches!(
            write_document_as(&document, DocumentFormat::Sketch),
            Err(IoError::UnsupportedFormat(DocumentFormat::Sketch))
        ));
    }

    #[test]
    fn detects_formats_and_reports_unsupported_ones() {
        assert_eq!(
            DocumentFormat::from_extension("FIG"),
            Some(DocumentFormat::Fig)
        );
        assert_eq!(
            DocumentFormat::from_extension(".jam"),
            Some(DocumentFormat::Jam)
        );
        assert_eq!(
            DocumentFormat::from_extension("deck"),
            Some(DocumentFormat::Deck)
        );
        assert_eq!(
            DocumentFormat::from_extension("sketch"),
            Some(DocumentFormat::Sketch)
        );
        assert_eq!(
            DocumentFormat::from_path(Path::new("a/b/design.fig")),
            Some(DocumentFormat::Fig)
        );
        assert!(DocumentFormat::Fig.is_supported());
        assert!(DocumentFormat::Pen.is_supported());
        assert!(DocumentFormat::Sketch.is_supported());
        assert_eq!(
            DocumentFormat::detect(&fixture("circle-text.fig")),
            DocumentFormat::Fig
        );
        assert_eq!(
            DocumentFormat::detect(&board_fixture()),
            DocumentFormat::Jam
        );
        let bare = FigArchive::read(&fixture("circle-text.fig"))
            .expect("archive")
            .canvas();
        let bare_bytes = open_pencil_fig::write_canvas(
            Kind::Slides,
            101,
            &open_pencil_fig::container::deflate_raw(&bare.schema),
            &bare.message,
            open_pencil_fig::Compression::Deflate,
        )
        .expect("bare canvas");
        assert_eq!(DocumentFormat::detect(&bare_bytes), DocumentFormat::Deck);

        let registry = IoRegistry::new();
        let fig_bytes = fixture("circle-text.fig");
        assert!(matches!(
            registry.read_document_with_format(&fig_bytes, DocumentFormat::Pen),
            Err(IoError::InvalidPen(_))
        ));
        assert!(matches!(
            registry.read_document_with_format(&fig_bytes, DocumentFormat::Sketch),
            Err(IoError::InvalidSketch(_))
        ));
        assert!(matches!(
            registry.read_path_bytes(Path::new("drawing.sketch"), &fig_bytes),
            Err(IoError::InvalidSketch(_))
        ));
        assert!(matches!(
            registry.read_path_bytes(Path::new("board.jam"), &board_fixture()),
            Ok(document) if document.kind() == DocumentKind::Board
        ));
    }

    #[test]
    fn rejects_bad_inputs_without_panicking() {
        assert!(matches!(read_document(&[]), Err(IoError::EmptyInput)));
        assert!(read_document(b"not a fig file").is_err());
        assert!(read_document(b"PK\x03\x04 broken zip").is_err());
        let bytes = fixture("circle-text.fig");
        for cut in [1usize, 8, 20, 64, bytes.len() / 2, bytes.len() - 1] {
            if cut < bytes.len() {
                assert!(
                    read_document(&bytes[..cut]).is_err(),
                    "truncated at {cut} bytes must fail"
                );
            }
        }
        let mut bomb = vec![b'x'; 1024];
        let limits = IoLimits {
            max_input_bytes: 64,
            ..IoLimits::default()
        };
        assert!(matches!(
            from_fig_bytes_with_limits(&bomb, &limits),
            Err(IoError::InputTooLarge { .. })
        ));
        let registry = IoRegistry::with_limits(limits);
        assert!(matches!(
            registry.read_reader(std::io::Cursor::new(&mut bomb), None),
            Err(IoError::InputTooLarge { .. })
        ));

        let node_limits = IoLimits {
            max_nodes: 3,
            ..IoLimits::default()
        };
        assert!(matches!(
            from_fig_bytes_with_limits(&bytes, &node_limits),
            Err(IoError::LimitExceeded { kind: "nodes", .. })
        ));
        let depth_limits = IoLimits {
            max_depth: 1,
            ..IoLimits::default()
        };
        assert!(matches!(
            from_fig_bytes_with_limits(&bytes, &depth_limits),
            Err(IoError::TooDeep { limit: 1 })
        ));
        let string_limits = IoLimits {
            max_string_bytes: 2,
            ..IoLimits::default()
        };
        assert!(matches!(
            from_fig_bytes_with_limits(&bytes, &string_limits),
            Err(IoError::LimitExceeded { .. })
        ));
        // A clean registry still reads through a reader.
        let registry = IoRegistry::new();
        let read = registry
            .read_reader(std::io::Cursor::new(fixture("circle-text.fig")), None)
            .expect("reader read");
        assert_eq!(read.node_count(), 7);
    }

    fn build_message_bytes(schema: &Schema, records: &[Vec<u8>]) -> Vec<u8> {
        let message_definition = schema.definition("Message").expect("Message definition");
        let field_index = schema
            .field(Some(message_definition), "nodeChanges")
            .expect("nodeChanges field");
        let field_id = schema.definitions[message_definition]
            .fields
            .get(field_index)
            .expect("field")
            .id;
        let mut encoder = Encoder::new();
        encoder.write_varuint(field_id);
        encoder.write_varuint(u32::try_from(records.len()).expect("record count"));
        for record in records {
            encoder.write_raw(record);
        }
        encoder.write_varuint(0);
        encoder.into_bytes()
    }

    fn record_from(change: &NodeChange, schema: &Schema) -> Vec<u8> {
        let definition = schema
            .definition("NodeChange")
            .expect("NodeChange definition");
        open_pencil_fig::kiwi::to_message(schema, definition, change).expect("record encode")
    }

    fn make_change(
        guid: (u32, u32),
        node_type: NodeType,
        name: &str,
        parent: Option<(u32, u32)>,
    ) -> NodeChange {
        let mut change = NodeChange::default();
        change.set_guid(Some(GUID {
            session_id: guid.0,
            local_id: guid.1,
        }));
        change.set_phase(Some(NodePhase::Created));
        change.set_type(Some(node_type));
        change.set_name(Some(name.to_owned()));
        if let Some(parent) = parent {
            change.set_parent_index(Some(ParentIndex {
                guid: GUID {
                    session_id: parent.0,
                    local_id: parent.1,
                },
                position: String::from("!"),
            }));
        }
        change
    }

    #[test]
    fn rejects_duplicate_guids_and_parent_cycles() {
        // Duplicate GUID in a real archive message.
        let bytes = fixture("circle-text.fig");
        let mut archive = FigArchive::read(&bytes).expect("archive");
        let schema = Schema::parse(&archive.schema).expect("schema");
        let message_definition = schema.definition("Message").expect("Message");
        let field_index = schema
            .field(Some(message_definition), "nodeChanges")
            .expect("nodeChanges");
        let field_id = schema.definitions[message_definition]
            .fields
            .get(field_index)
            .expect("field")
            .id;
        let mut value =
            decode_message(&schema, message_definition, &archive.message).expect("decode");
        if let Value::Message(fields) = &mut value {
            for field in fields {
                if field.id == field_id
                    && let Value::Array(items) = &mut field.value
                {
                    let duplicate = items.first().expect("a record").clone();
                    items.push(duplicate);
                }
            }
        } else {
            panic!("message value");
        }
        archive.message = encode_message(&schema, message_definition, &value).expect("encode");
        let duplicate_bytes = archive.write().expect("write");
        assert!(matches!(
            from_fig_bytes(&duplicate_bytes),
            Err(IoError::DuplicateGuid)
        ));

        // Parent cycle built from scratch on the fixture's schema.
        let schema_bytes = archive.schema.clone();
        let schema = Schema::parse(&schema_bytes).expect("schema");
        let records = [
            make_change((0, 0), NodeType::Document, "Document", None),
            make_change((0, 1), NodeType::Frame, "A", Some((0, 2))),
            make_change((0, 2), NodeType::Frame, "B", Some((0, 1))),
        ]
        .iter()
        .map(|change| record_from(change, &schema))
        .collect::<Vec<_>>();
        let message = build_message_bytes(&schema, &records);
        let cyclic = FigArchive::from_schema(Kind::Design, 101, &schema_bytes, &message)
            .write()
            .expect("cycle archive writes");
        assert!(matches!(
            from_fig_bytes(&cyclic),
            Err(IoError::HierarchyCycle)
        ));

        // A self-parent is also a cycle.
        let records = [
            make_change((0, 0), NodeType::Document, "Document", None),
            make_change((0, 1), NodeType::Frame, "Self", Some((0, 1))),
        ]
        .iter()
        .map(|change| record_from(change, &schema))
        .collect::<Vec<_>>();
        let message = build_message_bytes(&schema, &records);
        let cyclic = FigArchive::from_schema(Kind::Design, 101, &schema_bytes, &message)
            .write()
            .expect("self-cycle archive writes");
        assert!(from_fig_bytes(&cyclic).is_err());
    }

    #[test]
    fn reading_medium_fixture_is_not_quadratic() {
        let bytes = fixture("gold-preview.fig");
        let start = Instant::now();
        let document = from_fig_bytes(&bytes).expect("read");
        let elapsed = start.elapsed();
        assert!(document.node_count() > 3000);
        assert!(
            elapsed < Duration::from_secs(30),
            "reading a 3k-node fixture took {elapsed:?}"
        );
        // Warm second read should stay in the same order of magnitude.
        let start = Instant::now();
        let second = from_fig_bytes(&bytes).expect("read again");
        let second_elapsed = start.elapsed();
        assert_eq!(document.node_count(), second.node_count());
        assert!(second_elapsed < Duration::from_secs(30));
    }
}
