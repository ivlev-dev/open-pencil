#![cfg(test)]
#![recursion_limit = "256"]

use std::io::Write;
use std::path::{Path, PathBuf};

use open_pencil_graph::{
    Color, CounterAxisAlign, DataValue, Document, ImageScaleMode, LayoutMode, Node, NodeKind,
    PaintKind, PrimaryAxisAlign, SizingMode, StrokeAlign, StrokeCap, StrokeJoin, TextAlign,
    TextAutoResize, VariableType, VariableValue,
};
use open_pencil_io::{
    DocumentFormat, IoError, IoLimits, IoRegistry, from_sketch_bytes, read_document,
    read_document_with_format, read_sketch_bytes, read_sketch_bytes_with_limits,
};
use serde_json::{Value, json};

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../packages/sketch/tests/fixtures")
        .join(name)
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(fixture_path(name)).expect("fixture is readable")
}

fn node_by_name<'a>(document: &'a Document, name: &str) -> &'a Node {
    document
        .nodes()
        .find(|node| !node.is_page() && node.name.as_str() == name)
        .unwrap_or_else(|| panic!("node {name} is present"))
}

fn paint_color(paint: &open_pencil_graph::Paint) -> Color {
    match paint.kind {
        PaintKind::Solid(color) => color,
        ref other => panic!("expected a solid paint, got {other:?}"),
    }
}

fn assert_color(actual: Color, expected: Color) {
    assert!(
        (actual.r - expected.r).abs() < 1.0e-4,
        "{actual:?} != {expected:?}"
    );
    assert!(
        (actual.g - expected.g).abs() < 1.0e-4,
        "{actual:?} != {expected:?}"
    );
    assert!(
        (actual.b - expected.b).abs() < 1.0e-4,
        "{actual:?} != {expected:?}"
    );
    assert!(
        (actual.a - expected.a).abs() < 1.0e-4,
        "{actual:?} != {expected:?}"
    );
}

fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut output = Vec::new();
    {
        let mut writer = rawzip::ZipArchiveWriter::new(&mut output);
        for (name, data) in entries {
            let (mut file, config) = writer
                .new_file(*name)
                .compression_method(rawzip::CompressionMethod::STORE)
                .start()
                .expect("zip entry starts");
            let mut entry = config.wrap(&mut file);
            entry.write_all(data).expect("zip entry writes");
            let (_, descriptor) = entry.finish().expect("zip entry finishes");
            file.finish(descriptor).expect("zip file finishes");
        }
        writer.finish().expect("zip archive finishes");
    }
    output
}

fn sketch_archive(document: &Value, pages: &[Value], extra: &[(&str, &[u8])]) -> Vec<u8> {
    let meta = json!({
        "version": 146,
        "appVersion": "101",
        "app": "com.bohemiancoding.sketch3"
    });
    let meta = serde_json::to_vec(&meta).expect("meta serializes");
    let document = serde_json::to_vec(document).expect("document serializes");
    let pages: Vec<(String, Vec<u8>)> = pages
        .iter()
        .enumerate()
        .map(|(index, page)| {
            (
                format!("pages/page-{}", index + 1),
                serde_json::to_vec(page).expect("page serializes"),
            )
        })
        .collect();
    let mut entries: Vec<(&str, &[u8])> = Vec::new();
    entries.push(("meta.json", &meta));
    entries.push(("document.json", &document));
    for (name, bytes) in &pages {
        entries.push((name.as_str(), bytes.as_slice()));
    }
    entries.extend_from_slice(extra);
    zip(&entries)
}

fn base_document(page_refs: &[Value]) -> Value {
    json!({
        "_class": "document",
        "do_objectID": "doc-1",
        "colorSpace": 1,
        "pages": page_refs,
        "fontReferences": [],
        "foreignSymbols": [],
        "layerStyles": {"objects": []},
        "layerTextStyles": {"objects": []},
        "foreignLayerStyles": [],
        "foreignTextStyles": [],
        "sharedSwatches": {"objects": []},
        "foreignSwatches": []
    })
}

#[test]
fn reads_stacks_fixture() {
    let bytes = fixture("stacks.sketch");
    assert_eq!(DocumentFormat::detect(&bytes), DocumentFormat::Sketch);
    let document = read_document(&bytes).expect("automatic read");
    document.validate().expect("document validates");
    let explicit =
        read_document_with_format(&bytes, DocumentFormat::Sketch).expect("explicit read");
    let direct = read_sketch_bytes(&bytes).expect("direct read");
    let alias = from_sketch_bytes(&bytes).expect("alias read");
    assert_eq!(document.snapshot(), explicit.snapshot());
    assert_eq!(document.snapshot(), direct.snapshot());
    assert_eq!(document.snapshot(), alias.snapshot());

    assert_eq!(document.node_count(), 48);
    assert_eq!(document.pages().len(), 1);
    let page = document
        .get(document.default_page().expect("page"))
        .expect("page node");
    assert_eq!(page.kind, NodeKind::Canvas);
    assert_eq!(page.name, "Page 1");
    assert_eq!(page.children.len(), 12);

    let frames = document
        .nodes()
        .filter(|node| node.kind == NodeKind::Frame)
        .count();
    let rectangles = document
        .nodes()
        .filter(|node| node.kind == NodeKind::Rectangle)
        .count();
    assert_eq!(frames, 13);
    assert_eq!(rectangles, 34);

    let row = node_by_name(&document, "row-basic");
    assert_eq!(row.kind, NodeKind::Frame);
    assert_eq!(row.parent, Some(page.id));
    assert_eq!(row.layout.mode, LayoutMode::Horizontal);
    assert_eq!(row.layout.gap, 10.0);
    assert_eq!(row.layout.padding.top, 20.0);
    assert_eq!(row.layout.padding.right, 20.0);
    assert_eq!(row.layout.padding.bottom, 20.0);
    assert_eq!(row.layout.padding.left, 20.0);
    assert_eq!(row.layout.primary_align, PrimaryAxisAlign::Min);
    assert_eq!(row.layout.counter_align, CounterAxisAlign::Center);
    assert_eq!(row.layout.horizontal_sizing, SizingMode::Hug);
    assert_eq!(row.layout.vertical_sizing, SizingMode::Fixed);
    assert!(!row.layout.wrap);
    let names: Vec<&str> = document
        .children(row.id)
        .expect("row children")
        .iter()
        .filter_map(|id| document.get(*id))
        .map(|node| node.name.as_str())
        .collect();
    assert_eq!(names, ["c", "b", "a"]);
    assert_eq!(document.get(row.children[0]).expect("c").transform.x, 20.0);

    let between = node_by_name(&document, "row-between");
    assert_eq!(between.layout.primary_align, PrimaryAxisAlign::SpaceBetween);
    let column = node_by_name(&document, "column-stretch-end");
    assert_eq!(column.layout.mode, LayoutMode::Vertical);
    assert_eq!(column.layout.counter_align, CounterAxisAlign::Stretch);

    let hidden = node_by_name(&document, "hidden");
    assert!(!hidden.visible);
    let nested = node_by_name(&document, "nested");
    let inner = node_by_name(&document, "inner");
    assert_eq!(inner.parent, Some(nested.id));
    assert_eq!(inner.kind, NodeKind::Frame);
    assert_eq!(inner.layout.mode, LayoutMode::Horizontal);
    assert_eq!(inner.children.len(), 2);
}

#[test]
fn reads_saved_fixture() {
    let bytes = fixture("saved.sketch");
    assert_eq!(DocumentFormat::detect(&bytes), DocumentFormat::Sketch);
    let document = read_document(&bytes).expect("read saved");
    document.validate().expect("saved validates");
    assert_eq!(document.node_count(), 11);
    assert_eq!(document.pages().len(), 1);
    let page = document
        .get(document.default_page().expect("page"))
        .expect("page node");
    assert_eq!(page.name, "Page 1");
    let page_children: Vec<&str> = page
        .children
        .iter()
        .filter_map(|id| document.get(*id))
        .map(|node| node.name.as_str())
        .collect();
    assert_eq!(page_children, ["Button", "Screen"]);

    let button = node_by_name(&document, "Button");
    assert_eq!(button.kind, NodeKind::Component);
    assert!(button.clip_content);
    assert_eq!(button.children.len(), 2);
    assert_eq!(button.transform.width, 120.0);
    assert_eq!(button.transform.height, 40.0);

    let background = node_by_name(&document, "Background");
    assert_eq!(background.kind, NodeKind::Rectangle);
    assert_eq!(background.corner_radius.top_left, 8.0);
    assert_color(
        paint_color(&background.fills[0]),
        Color::new(0.0, 0.4, 1.0, 1.0),
    );
    assert_eq!(
        background
            .bound_variables
            .get("fills.0.color")
            .map(|id| document
                .variables()
                .get(id)
                .expect("variable")
                .name
                .as_str()),
        Some("Brand")
    );

    let label = node_by_name(&document, "Label");
    assert_eq!(label.kind, NodeKind::Text);
    let label_text = label.text.as_deref().expect("label text");
    assert_eq!(label_text.content.as_ref(), "Button");
    assert_eq!(label_text.font_family, "Helvetica");
    assert_eq!(label_text.font_size, 14.0);
    assert_eq!(label_text.font_weight, 400);
    assert_eq!(label_text.auto_resize, TextAutoResize::WidthAndHeight);
    assert_color(paint_color(&label.fills[0]), Color::WHITE);

    let screen = node_by_name(&document, "Screen");
    assert_eq!(screen.kind, NodeKind::Frame);
    assert!(screen.clip_content);
    assert_eq!(screen.transform.x, 200.0);
    assert_eq!(screen.transform.width, 300.0);
    let screen_children: Vec<&str> = screen
        .children
        .iter()
        .filter_map(|id| document.get(*id))
        .map(|node| node.name.as_str())
        .collect();
    assert_eq!(screen_children, ["Card", "Glow", "Title", "Buy"]);

    let card = node_by_name(&document, "Card");
    assert_eq!(card.kind, NodeKind::Rectangle);
    assert_color(
        paint_color(&card.fills[0]),
        Color::new(0.95, 0.95, 0.97, 1.0),
    );
    assert_eq!(
        card.plugin_data.get("sketch.sharedStyleID"),
        Some(&DataValue::String(String::from("card")))
    );

    let glow = node_by_name(&document, "Glow");
    let PaintKind::LinearGradient { stops, from, to } = &glow.fills[0].kind else {
        panic!("Glow has a linear gradient");
    };
    assert_eq!(stops.len(), 2);
    assert_eq!(stops[0].position, 0.0);
    assert_color(stops[0].color, Color::new(1.0, 0.0, 0.0, 1.0));
    assert_color(stops[1].color, Color::new(0.0, 0.0, 1.0, 1.0));
    assert_eq!(from.x, 0.0);
    assert_eq!(from.y, 20.0);
    assert_eq!(to.x, 260.0);
    assert_eq!(to.y, 20.0);

    let title = node_by_name(&document, "Title");
    let title_text = title.text.as_deref().expect("title text");
    assert_eq!(title_text.content.as_ref(), "Hello Sketch");
    assert_eq!(title_text.font_family, "Helvetica-Bold");
    assert_eq!(title_text.font_size, 20.0);
    assert_eq!(title_text.font_weight, 400);
    assert_color(paint_color(&title.fills[0]), Color::new(0.1, 0.1, 0.1, 1.0));

    let buy = node_by_name(&document, "Buy");
    assert_eq!(buy.kind, NodeKind::Instance);
    assert_eq!(buy.component_id, Some(button.id));
    assert!(!buy.clip_content);
    assert!(buy.fills.is_empty());
    assert_eq!(buy.children.len(), 2);
    let bought_children: Vec<&Node> = buy
        .children
        .iter()
        .filter_map(|id| document.get(*id))
        .collect();
    let bought_label = bought_children
        .iter()
        .copied()
        .find(|node| node.name == "Label")
        .expect("cloned label");
    let bought_background = bought_children
        .iter()
        .copied()
        .find(|node| node.name == "Background")
        .expect("cloned background");
    assert_eq!(
        bought_label
            .text
            .as_deref()
            .expect("cloned text")
            .content
            .as_ref(),
        "Buy"
    );
    assert_color(
        paint_color(&bought_background.fills[0]),
        Color::new(0.0, 0.6, 0.3, 1.0),
    );
    assert!(
        !bought_background
            .bound_variables
            .contains_key("fills.0.color")
    );

    assert_eq!(document.variables().len(), 1);
    let collections: Vec<_> = document.variable_collections().values().collect();
    assert_eq!(collections.len(), 1);
    assert_eq!(collections[0].name, "Color Variables");
    let brand = document
        .variables()
        .values()
        .find(|variable| variable.name == "Brand")
        .expect("brand variable");
    assert_eq!(brand.variable_type, VariableType::Color);
    let value = brand.values_by_mode.values().next().expect("brand value");
    match value {
        VariableValue::Color(color) => {
            assert_color(*color, Color::new(0.0, 0.4, 1.0, 1.0));
        }
        other => panic!("expected a color variable, got {other:?}"),
    }

    let registry = IoRegistry::new();
    let by_path = registry
        .read_path_bytes(Path::new("design.sketch"), &bytes)
        .expect("path read");
    assert_eq!(by_path.node_count(), document.node_count());
    let by_reader = registry
        .read_reader(std::io::Cursor::new(&bytes), None)
        .expect("reader read");
    assert_eq!(by_reader.node_count(), document.node_count());
}

#[test]
fn reads_shapes_text_bitmap_and_styles_from_a_synthetic_archive() {
    let document = json!({
        "_class": "document",
        "do_objectID": "doc-1",
        "colorSpace": 2,
        "pages": [{"_ref": "pages/page-1"}],
        "fontReferences": [{
            "fontFamilyName": "Inter",
            "postscriptNames": ["Inter-SemiBold"]
        }],
        "layerStyles": {"objects": []},
        "layerTextStyles": {"objects": []},
        "sharedSwatches": {"objects": [{
            "_class": "swatch",
            "do_objectID": "brand",
            "name": "Brand",
            "value": {"_class": "color", "red": 0, "green": 0.5, "blue": 1, "alpha": 1}
        }]},
        "foreignSwatches": []
    });
    let page = json!({
        "_class": "page",
        "do_objectID": "page-1",
        "name": "Page 1",
        "frame": {"x": 0, "y": 0, "width": 300, "height": 200},
        "layers": [{
            "_class": "artboard",
            "do_objectID": "board-1",
            "name": "Board",
            "frame": {"x": 0, "y": 0, "width": 300, "height": 200},
            "hasBackgroundColor": true,
            "backgroundColor": {"red": 1, "green": 1, "blue": 1, "alpha": 1},
            "layers": [
                {
                    "_class": "rectangle",
                    "do_objectID": "rect-1",
                    "name": "Box",
                    "frame": {"x": 10, "y": 20, "width": 100, "height": 50},
                    "fixedRadius": 6,
                    "style": {
                        "fills": [{
                            "isEnabled": true,
                            "fillType": 0,
                            "color": {"red": 0, "green": 0.5, "blue": 1, "alpha": 1, "swatchID": "brand"},
                            "contextSettings": {"blendMode": 0, "opacity": 1}
                        }],
                        "borders": [{
                            "isEnabled": true,
                            "fillType": 0,
                            "color": {"red": 0, "green": 0, "blue": 0, "alpha": 1},
                            "thickness": 2,
                            "position": 1,
                            "contextSettings": {"blendMode": 0, "opacity": 1}
                        }],
                        "borderOptions": {"dashPattern": [4, 2], "lineCapStyle": 1, "lineJoinStyle": 2},
                        "shadows": [{
                            "isEnabled": true,
                            "color": {"red": 0, "green": 0, "blue": 0, "alpha": 0.5},
                            "offsetX": 1,
                            "offsetY": 2,
                            "blurRadius": 4,
                            "spread": 3
                        }],
                        "blurs": [{"isEnabled": true, "radius": 3, "type": 3}],
                        "contextSettings": {"blendMode": 2, "opacity": 0.5}
                    }
                },
                {
                    "_class": "oval",
                    "do_objectID": "oval-1",
                    "name": "Dot",
                    "frame": {"x": 150, "y": 20, "width": 30, "height": 30},
                    "style": {
                        "fills": [{
                            "isEnabled": true,
                            "fillType": 1,
                            "gradient": {
                                "gradientType": 1,
                                "from": "{0.5, 0.5}",
                                "to": "{1, 0.5}",
                                "stops": [
                                    {"position": 0, "color": {"red": 1, "green": 0, "blue": 0, "alpha": 1}},
                                    {"position": 1, "color": {"red": 0, "green": 0, "blue": 1, "alpha": 1}}
                                ]
                            },
                            "contextSettings": {"blendMode": 0, "opacity": 0.75}
                        }]
                    }
                },
                {
                    "_class": "text",
                    "do_objectID": "text-1",
                    "name": "Hello",
                    "frame": {"x": 10, "y": 100, "width": 120, "height": 24},
                    "horizontalSizing": 1,
                    "verticalSizing": 1,
                    "style": {"fills": []},
                    "attributedString": {
                        "string": "Hi",
                        "attributes": [{
                            "attributes": {
                                "MSAttributedStringFontAttribute": {
                                    "attributes": {"name": "Inter-SemiBold", "size": 18}
                                },
                                "MSAttributedStringColorAttribute": {"red": 0, "green": 0, "blue": 0, "alpha": 1},
                                "kerning": 0.5,
                                "paragraphStyle": {"alignment": 2, "maximumLineHeight": 24}
                            }
                        }]
                    }
                },
                {
                    "_class": "bitmap",
                    "do_objectID": "bitmap-1",
                    "name": "Photo",
                    "frame": {"x": 10, "y": 140, "width": 50, "height": 40},
                    "image": {"_class": "MSJSONFileReference", "_ref": "images/a.png"},
                    "topLeftCornerRadius": 4
                },
                {
                    "_class": "futureLayer",
                    "do_objectID": "future-1",
                    "name": "Ignored",
                    "frame": {"x": 0, "y": 0, "width": 10, "height": 10}
                }
            ]
        }]
    });
    let bytes = sketch_archive(
        &document,
        &[page],
        &[("images/a.png", &[0x89, 0x50, 0x4e, 0x47])],
    );
    let document = read_sketch_bytes(&bytes).expect("synthetic archive reads");
    document.validate().expect("synthetic document validates");
    assert_eq!(document.node_count(), 6);
    let page = document
        .get(document.default_page().expect("page"))
        .expect("page");
    assert_eq!(
        page.plugin_data.get("sketch.colorSpace"),
        Some(&DataValue::String(String::from("display-p3")))
    );

    let board = node_by_name(&document, "Board");
    assert_eq!(board.kind, NodeKind::Frame);
    assert_eq!(board.children.len(), 4);
    assert_eq!(board.fills.len(), 1);
    assert_color(paint_color(&board.fills[0]), Color::WHITE);

    let box_node = node_by_name(&document, "Box");
    assert_eq!(box_node.kind, NodeKind::Rectangle);
    assert_eq!(box_node.transform.x, 10.0);
    assert_eq!(box_node.transform.width, 100.0);
    assert_eq!(box_node.corner_radius.top_left, 6.0);
    assert_eq!(box_node.opacity, 0.5);
    assert_eq!(box_node.blend_mode, open_pencil_graph::BlendMode::Multiply);
    assert_color(
        paint_color(&box_node.fills[0]),
        Color::new(0.0, 0.5, 1.0, 1.0),
    );
    assert_eq!(box_node.bound_variables.len(), 1);
    assert_eq!(box_node.strokes.len(), 1);
    assert_eq!(box_node.strokes[0].weight, 2.0);
    assert_eq!(box_node.strokes[0].align, StrokeAlign::Inside);
    assert_eq!(box_node.strokes[0].cap, StrokeCap::Round);
    assert_eq!(box_node.strokes[0].join, StrokeJoin::Bevel);
    assert_eq!(box_node.strokes[0].dash_pattern, vec![4.0, 2.0]);
    assert_eq!(box_node.effects.len(), 2);
    match box_node.effects[0] {
        open_pencil_graph::Effect::DropShadow(shadow) => {
            assert_eq!(shadow.offset.x, 1.0);
            assert_eq!(shadow.offset.y, 2.0);
            assert_eq!(shadow.blur, 4.0);
            assert_eq!(shadow.spread, 3.0);
        }
        other => panic!("expected drop shadow, got {other:?}"),
    }
    match box_node.effects[1] {
        open_pencil_graph::Effect::BackgroundBlur(blur) => {
            assert_eq!(blur.radius, 6.0);
        }
        other => panic!("expected background blur, got {other:?}"),
    }

    let dot = node_by_name(&document, "Dot");
    assert_eq!(dot.kind, NodeKind::Ellipse);
    let PaintKind::RadialGradient { center, radius, .. } = &dot.fills[0].kind else {
        panic!("Dot has a radial gradient");
    };
    assert_eq!(center.x, 15.0);
    assert_eq!(center.y, 15.0);
    assert_eq!(*radius, 15.0);
    assert_eq!(dot.fills[0].opacity, 0.75);

    let hello = node_by_name(&document, "Hello");
    let text = hello.text.as_deref().expect("text payload");
    assert_eq!(text.content.as_ref(), "Hi");
    assert_eq!(text.font_family, "Inter");
    assert_eq!(text.font_weight, 600);
    assert!(!text.italic);
    assert_eq!(text.font_size, 18.0);
    assert_eq!(text.letter_spacing, 0.5);
    assert_eq!(text.line_height, Some(24.0));
    assert_eq!(text.align, TextAlign::Center);
    assert_eq!(text.auto_resize, TextAutoResize::WidthAndHeight);

    let photo = node_by_name(&document, "Photo");
    assert_eq!(photo.kind, NodeKind::Rectangle);
    assert_eq!(photo.corner_radius.top_left, 4.0);
    assert!(matches!(
        photo.fills[0].kind,
        PaintKind::Image(ref paint)
            if paint.image_ref == "images/a.png" && paint.scale_mode == ImageScaleMode::Crop
    ));
    assert_eq!(document.variables().len(), 1);
    let brand = document
        .variables()
        .values()
        .find(|variable| variable.name == "Brand")
        .expect("brand variable");
    assert_eq!(brand.variable_type, VariableType::Color);
}

#[test]
fn rejects_bad_sketch_archives() {
    assert!(matches!(read_sketch_bytes(&[]), Err(IoError::EmptyInput)));
    assert!(matches!(
        read_sketch_bytes(b"not a zip archive"),
        Err(IoError::InvalidSketch(_))
    ));
    assert!(matches!(
        read_document(b"PK\x03\x04 broken"),
        Err(IoError::UnknownFormat | IoError::InvalidSketch(_))
    ));
    let empty = zip(&[]);
    assert!(matches!(
        read_sketch_bytes(&empty),
        Err(IoError::InvalidSketch("archive is missing meta.json"))
    ));
    let meta = serde_json::to_vec(&json!({"version": 146})).expect("meta");
    let meta_only = zip(&[("meta.json", &meta)]);
    assert!(matches!(
        read_sketch_bytes(&meta_only),
        Err(IoError::InvalidSketch("archive is missing document.json"))
    ));
    let old_meta = serde_json::to_vec(&json!({"version": 97})).expect("meta");
    let old = zip(&[("meta.json", &old_meta)]);
    assert!(matches!(
        read_sketch_bytes(&old),
        Err(IoError::InvalidSketch(_))
    ));
    let bad_meta = zip(&[("meta.json", b"not json")]);
    assert!(matches!(
        read_sketch_bytes(&bad_meta),
        Err(IoError::InvalidSketch("malformed meta.json"))
    ));
    let bad_document = zip(&[("meta.json", &meta), ("document.json", b"{")]);
    assert!(matches!(
        read_sketch_bytes(&bad_document),
        Err(IoError::InvalidSketch("malformed document.json"))
    ));
    let document =
        serde_json::to_vec(&base_document(&[json!({"_ref": "pages/page-1"})])).expect("document");
    let bad_page = zip(&[
        ("meta.json", &meta),
        ("document.json", &document),
        ("pages/page-1.json", b"{"),
    ]);
    assert!(matches!(
        read_sketch_bytes(&bad_page),
        Err(IoError::InvalidSketch("malformed page JSON"))
    ));
    let wrong_page = serde_json::to_vec(&json!({
        "_class": "rectangle",
        "do_objectID": "x",
        "frame": {"x": 0, "y": 0, "width": 1, "height": 1}
    }))
    .expect("page");
    let wrong_page = zip(&[
        ("meta.json", &meta),
        ("document.json", &document),
        ("pages/page-1.json", &wrong_page),
    ]);
    assert!(matches!(
        read_sketch_bytes(&wrong_page),
        Err(IoError::InvalidSketch("page file does not hold a page"))
    ));
    let missing_page = zip(&[("meta.json", &meta), ("document.json", &document)]);
    assert!(matches!(
        read_sketch_bytes(&missing_page),
        Err(IoError::InvalidSketch(
            "archive is missing a referenced page"
        ))
    ));
    let unsafe_document =
        serde_json::to_vec(&base_document(&[json!({"_ref": "../escape"})])).expect("document");
    let unsafe_archive = zip(&[("meta.json", &meta), ("document.json", &unsafe_document)]);
    assert!(matches!(
        read_sketch_bytes(&unsafe_archive),
        Err(IoError::InvalidSketch(_))
    ));
    let missing_fields = serde_json::to_vec(&json!({
        "_class": "page",
        "do_objectID": "page-1",
        "frame": {"x": 0, "y": 0, "width": 10, "height": 10},
        "layers": [{"_class": "rectangle", "name": "No ID"}]
    }))
    .expect("page");
    let document =
        serde_json::to_vec(&base_document(&[json!({"_ref": "pages/page-1"})])).expect("document");
    let missing_fields = zip(&[
        ("meta.json", &meta),
        ("document.json", &document),
        ("pages/page-1.json", &missing_fields),
    ]);
    assert!(matches!(
        read_sketch_bytes(&missing_fields),
        Err(IoError::InvalidSketch("malformed page JSON"))
    ));
}

#[test]
fn enforces_sketch_limits() {
    let bytes = fixture("saved.sketch");
    let pages = IoLimits {
        max_pages: 0,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_sketch_bytes_with_limits(&bytes, &pages),
        Err(IoError::LimitExceeded { kind: "pages", .. })
    ));
    let nodes = IoLimits {
        max_nodes: 2,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_sketch_bytes_with_limits(&bytes, &nodes),
        Err(IoError::LimitExceeded { kind: "nodes", .. })
    ));
    let depth = IoLimits {
        max_depth: 1,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_sketch_bytes_with_limits(&bytes, &depth),
        Err(IoError::LimitExceeded { kind: "depth", .. })
    ));
    let strings = IoLimits {
        max_string_bytes: 2,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_sketch_bytes_with_limits(&bytes, &strings),
        Err(IoError::LimitExceeded {
            kind: "string bytes",
            ..
        })
    ));
    let styles = IoLimits {
        max_style_entries: 0,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_sketch_bytes_with_limits(&bytes, &styles),
        Err(IoError::LimitExceeded {
            kind: "style entries",
            ..
        })
    ));
    let meta = IoLimits {
        max_meta_bytes: 1,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_sketch_bytes_with_limits(&bytes, &meta),
        Err(IoError::LimitExceeded {
            kind: "meta bytes",
            ..
        })
    ));
    let message = IoLimits {
        max_message_bytes: 16,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_sketch_bytes_with_limits(&bytes, &message),
        Err(IoError::LimitExceeded {
            kind: "message bytes",
            ..
        })
    ));
    let thumbnail = IoLimits {
        max_thumbnail_bytes: 16,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_sketch_bytes_with_limits(&bytes, &thumbnail),
        Err(IoError::LimitExceeded {
            kind: "thumbnail bytes",
            ..
        })
    ));
    let total = IoLimits {
        max_total_assets_bytes: 64,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_sketch_bytes_with_limits(&bytes, &total),
        Err(IoError::LimitExceeded {
            kind: "archive bytes",
            ..
        })
    ));
    let input = IoLimits {
        max_input_bytes: 8,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_sketch_bytes_with_limits(&bytes, &input),
        Err(IoError::InputTooLarge { .. })
    ));
    let registry = IoRegistry::with_limits(input);
    assert!(matches!(
        registry.read_reader(std::io::Cursor::new(&bytes), None),
        Err(IoError::InputTooLarge { .. })
    ));
}
