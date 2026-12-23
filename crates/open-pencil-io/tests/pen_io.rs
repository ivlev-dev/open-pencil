#![cfg(test)]

use std::path::{Path, PathBuf};

use open_pencil_graph::{
    Color, CounterAxisAlign, Document, Effect, Node, NodeKind, PaintKind, PrimaryAxisAlign,
    SizingMode, StrokeAlign, StrokeCap, StrokeJoin, TextAlign, TextAutoResize, VariableType,
    VariableValue, VerticalAlign,
};
use open_pencil_io::{
    DocumentFormat, IoError, IoLimits, IoRegistry, SVG_PATH_PLUGIN_KEY, pen_json_to_document,
    pen_json_to_document_with_limits, read_document, read_document_with_format, read_pen_bytes,
};

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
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

fn solid_color(paint: &open_pencil_graph::Paint) -> Color {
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

#[test]
fn reads_pencil_simple_fixture() {
    let bytes = fixture("pencil_simple.pen");
    assert_eq!(DocumentFormat::detect(&bytes), DocumentFormat::Pen);
    let explicit = read_document_with_format(&bytes, DocumentFormat::Pen).expect("explicit read");
    let automatic = read_document(&bytes).expect("automatic read");
    let direct = read_pen_bytes(&bytes).expect("direct read");
    explicit.validate().expect("explicit document validates");
    assert_eq!(explicit.node_count(), automatic.node_count());
    assert_eq!(explicit.snapshot(), automatic.snapshot());
    assert_eq!(explicit.snapshot(), direct.snapshot());

    assert_eq!(explicit.node_count(), 60);
    assert_eq!(explicit.pages().len(), 1);
    let page = explicit.default_page().expect("page");
    let page_node = explicit.get(page).expect("page node");
    assert_eq!(page_node.kind, NodeKind::Canvas);
    assert_eq!(page_node.name, "Step 2 Frame");
    let root_id = page_node
        .children
        .first()
        .copied()
        .expect("root frame exists");
    assert_eq!(explicit.children(page).expect("page children"), &[root_id]);

    let root = explicit.get(root_id).expect("root node");
    assert_eq!(root.kind, NodeKind::Frame);
    assert_eq!(root.name, "Step 2 Frame");
    assert_eq!(root.parent, Some(page));
    assert!((root.transform.x - (-342.482)).abs() < 0.01);
    assert!((root.transform.y - 300.0).abs() < 0.01);
    assert!((root.transform.width - 1440.0).abs() < 0.01);
    assert!((root.transform.height - 100.0).abs() < 0.01);
    assert!(root.clip_content);
    assert_eq!(root.layout.mode, open_pencil_graph::LayoutMode::Vertical);
    assert_eq!(root.layout.horizontal_sizing, SizingMode::Fixed);
    assert_eq!(root.layout.vertical_sizing, SizingMode::Hug);
    assert_eq!(root.variable_modes.len(), 1);
    assert_eq!(
        root.source
            .as_deref()
            .and_then(|s| s.external_id.as_deref()),
        Some("tMcTy")
    );

    let table = node_by_name(&explicit, "table");
    assert_eq!(table.parent, Some(root_id));
    assert_eq!(
        solid_color(&table.fills[0]),
        Color::from_rgb8(0x11, 0x11, 0x11)
    );
    assert!((table.corner_radius.top_left - 0.0).abs() < 1.0e-6);
    assert_eq!(table.strokes.len(), 1);
    assert_eq!(table.strokes[0].weight, 1.0);
    assert_eq!(table.strokes[0].align, StrokeAlign::Inside);
    assert_color(
        solid_color(&table.strokes[0].paint),
        Color::from_rgb8(0x2E, 0x2E, 0x2E),
    );

    let header = node_by_name(&explicit, "headerRow");
    assert_eq!(header.parent, Some(table.id));
    let status_header = node_by_name(&explicit, "statusHeader");
    assert_eq!(status_header.parent, Some(header.id));
    assert_eq!(
        status_header.layout.mode,
        open_pencil_graph::LayoutMode::Horizontal
    );
    assert_eq!(status_header.layout.gap, 8.0);
    assert_eq!(status_header.layout.padding.top, 12.0);
    assert_eq!(status_header.layout.counter_align, CounterAxisAlign::Center);

    let label = node_by_name(&explicit, "Label");
    assert_eq!(label.kind, NodeKind::Text);
    let text = label.text.as_deref().expect("text payload");
    assert_eq!(text.content.as_ref(), "Status");
    assert_eq!(text.font_family, "JetBrains Mono");
    assert_eq!(text.font_size, 14.0);
    assert_eq!(text.font_weight, 400);
    assert!((text.line_height.unwrap_or_default() - 20.0).abs() < 0.01);
    assert_eq!(text.auto_resize, TextAutoResize::Height);
    assert_eq!(text.align, TextAlign::Left);
    assert_eq!(
        solid_color(&label.fills[0]),
        Color::from_rgb8(0xB8, 0xB9, 0xB6)
    );

    let count_kind = |kind: NodeKind| explicit.nodes().filter(|node| node.kind == kind).count();
    assert_eq!(count_kind(NodeKind::Frame), 35);
    assert_eq!(count_kind(NodeKind::Text), 20);
    assert_eq!(count_kind(NodeKind::Vector), 4);
    assert_eq!(count_kind(NodeKind::Canvas), 1);

    let vector = explicit
        .nodes()
        .find(|node| node.kind == NodeKind::Vector)
        .expect("vector exists");
    assert!(matches!(
        vector.plugin_data.get(SVG_PATH_PLUGIN_KEY),
        Some(open_pencil_graph::DataValue::String(geometry)) if !geometry.is_empty()
    ));

    assert_eq!(explicit.variables().len(), 14);
    let collections: Vec<_> = explicit.variable_collections().values().collect();
    assert_eq!(collections.len(), 1);
    assert_eq!(collections[0].modes.len(), 2);
    assert_eq!(collections[0].modes[0].name, "Light");
    assert_eq!(collections[0].modes[1].name, "Dark");
}

#[test]
fn reads_pencil_button_fixture() {
    let document = read_pen_bytes(&fixture("pencil_button.pen")).expect("button reads");
    document.validate().expect("button validates");
    assert_eq!(document.node_count(), 5);
    let page = document
        .get(document.default_page().expect("page"))
        .expect("page node");
    assert_eq!(page.name, "Button/Large/Default");

    let root = node_by_name(&document, "Button/Large/Default");
    assert_eq!(root.kind, NodeKind::Component);
    assert_eq!(root.children.len(), 2);
    assert_eq!(root.layout.mode, open_pencil_graph::LayoutMode::Horizontal);
    assert_eq!(root.layout.horizontal_sizing, SizingMode::Hug);
    assert_eq!(root.layout.vertical_sizing, SizingMode::Fixed);
    assert_eq!(root.layout.gap, 6.0);
    assert_eq!(root.layout.padding.top, 12.0);
    assert_eq!(root.layout.padding.right, 24.0);
    assert_eq!(root.layout.padding.bottom, 12.0);
    assert_eq!(root.layout.padding.left, 24.0);
    assert_eq!(root.layout.primary_align, PrimaryAxisAlign::Center);
    assert_eq!(root.layout.counter_align, CounterAxisAlign::Center);
    assert_eq!(
        solid_color(&root.fills[0]),
        Color::from_rgb8(0xFF, 0x84, 0x00)
    );
    assert!((root.corner_radius.top_left - 999.0).abs() < 0.01);
    assert!((root.transform.height - 48.0).abs() < 0.01);

    let plus = node_by_name(&document, "plus");
    assert_eq!(plus.parent, Some(root.id));
    assert_eq!(plus.kind, NodeKind::Frame);
    assert_eq!(plus.layout.mode, open_pencil_graph::LayoutMode::None);
    assert!(plus.strokes.is_empty());
    assert_eq!(plus.children.len(), 1);

    let vector = node_by_name(&document, "Vector");
    assert_eq!(vector.kind, NodeKind::Vector);
    assert_eq!(vector.parent, Some(plus.id));
    assert!((vector.transform.x - 6.0).abs() < 0.01);
    assert!((vector.transform.y - 6.0).abs() < 0.01);
    assert_eq!(vector.strokes.len(), 1);
    let stroke = &vector.strokes[0];
    assert!((stroke.weight - 1.5).abs() < 0.01);
    assert_eq!(stroke.align, StrokeAlign::Center);
    assert_eq!(stroke.cap, StrokeCap::Round);
    assert_eq!(stroke.join, StrokeJoin::Round);
    assert_eq!(
        solid_color(&stroke.paint),
        Color::from_rgb8(0x11, 0x11, 0x11)
    );
    assert!(matches!(
        vector.plugin_data.get(SVG_PATH_PLUGIN_KEY),
        Some(open_pencil_graph::DataValue::String(geometry)) if geometry.starts_with("M7.07104")
    ));

    let text_node = node_by_name(&document, "Button");
    assert_eq!(text_node.kind, NodeKind::Text);
    let text = text_node.text.as_deref().expect("text payload");
    assert_eq!(text.content.as_ref(), "Button");
    assert_eq!(text.font_family, "JetBrains Mono");
    assert_eq!(text.font_size, 14.0);
    assert_eq!(text.font_weight, 500);
    assert_eq!(text.align, TextAlign::Center);
    assert_eq!(text.vertical_align, VerticalAlign::Center);
    assert_eq!(text.auto_resize, TextAutoResize::WidthAndHeight);
    assert!((text.line_height.unwrap_or_default() - (1.555_555_6 * 14.0)).abs() < 0.01);
    assert_eq!(
        solid_color(&text_node.fills[0]),
        Color::from_rgb8(0x11, 0x11, 0x11)
    );
    assert_eq!(document.variables().len(), 4);
}

#[test]
fn reads_pen_layout_defaults_fixture() {
    let document = read_pen_bytes(&fixture("pen-layout-defaults.pen")).expect("layout reads");
    document.validate().expect("layout validates");
    assert_eq!(document.node_count(), 5);
    let page = document
        .get(document.default_page().expect("page"))
        .expect("page node");
    assert_eq!(page.name, "Screen");

    let screen = node_by_name(&document, "Screen");
    assert_eq!(screen.layout.mode, open_pencil_graph::LayoutMode::Vertical);
    assert_eq!(screen.layout.vertical_sizing, SizingMode::Hug);
    assert!((screen.transform.width - 1440.0).abs() < 0.01);

    let section = node_by_name(&document, "Omitted horizontal layout");
    assert_eq!(section.parent, Some(screen.id));
    assert_eq!(
        section.layout.mode,
        open_pencil_graph::LayoutMode::Horizontal
    );
    assert_eq!(section.layout.horizontal_sizing, SizingMode::Fill);
    assert!((section.layout.gap - 56.0).abs() < 0.01);
    assert_eq!(section.layout.padding.top, 72.0);
    assert_eq!(section.layout.padding.right, 80.0);
    assert_eq!(section.layout.padding.bottom, 72.0);
    assert_eq!(section.layout.padding.left, 80.0);
    assert_eq!(section.layout.counter_align, CounterAxisAlign::Center);
    assert_eq!(section.children.len(), 2);

    let fixed = node_by_name(&document, "Fixed child");
    assert_eq!(fixed.parent, Some(section.id));
    assert_eq!(fixed.layout.horizontal_sizing, SizingMode::Fixed);
    assert!((fixed.transform.width - 620.0).abs() < 0.01);
    assert!((fixed.transform.height - 420.0).abs() < 0.01);
    assert_eq!(
        solid_color(&fixed.fills[0]),
        Color::from_rgb8(0x33, 0x55, 0xAA)
    );

    let fill = node_by_name(&document, "Fill child");
    assert_eq!(fill.parent, Some(section.id));
    assert_eq!(fill.layout.horizontal_sizing, SizingMode::Fill);
    assert_eq!(fill.layout.vertical_sizing, SizingMode::Fixed);
    assert!((fill.transform.height - 420.0).abs() < 0.01);
    assert_eq!(
        solid_color(&fill.fills[0]),
        Color::from_rgb8(0xAA, 0x33, 0x55)
    );
}

#[test]
fn reads_pen_variables_fixture() {
    let document = read_pen_bytes(&fixture("pen-variables.pen")).expect("variables read");
    document.validate().expect("variables validate");
    assert_eq!(document.node_count(), 7);
    let page = document
        .get(document.default_page().expect("page"))
        .expect("page node");
    assert_eq!(page.name, "Literal values");

    let expected = Color::from_rgb8(0x40, 0x94, 0xD0);
    for name in ["Literal values", "$name references", "$--name references"] {
        let frame = node_by_name(&document, name);
        assert_eq!(frame.kind, NodeKind::Frame);
        assert_eq!(solid_color(&frame.fills[0]), expected);
        assert_eq!(frame.children.len(), 1);
        let text_node = document.get(frame.children[0]).expect("text child exists");
        assert_eq!(text_node.kind, NodeKind::Text);
        let text = text_node.text.as_deref().expect("text payload");
        assert_eq!(text.content.as_ref(), "مرحبا بالعالم");
        assert_eq!(text.font_family, "Noto Naskh Arabic");
        assert_eq!(text.font_size, 22.0);
        assert_eq!(solid_color(&text_node.fills[0]), Color::WHITE);
    }

    assert_eq!(document.variables().len(), 4);
    let color_variable = document
        .variables()
        .values()
        .find(|variable| variable.name == "merk-blauw")
        .expect("color variable exists");
    assert_eq!(color_variable.variable_type, VariableType::Color);
    let value = color_variable
        .values_by_mode
        .values()
        .next()
        .expect("variable value exists");
    match value {
        VariableValue::Color(color) => assert_eq!(*color, expected),
        other => panic!("expected color, got {other:?}"),
    }
}

#[test]
fn pen_reads_multi_page_documents() {
    let json = r##"{
      "version": "2.26",
      "children": [
        {
          "type": "page",
          "id": "p1",
          "name": "First",
          "children": [
            {"type": "rectangle", "id": "r1", "name": "Rect", "width": 30, "height": 20}
          ]
        },
        {
          "type": "page",
          "id": "p2",
          "name": "Second",
          "children": [
            {"type": "ellipse", "id": "e1", "name": "Ellipse", "width": 10, "height": 10}
          ]
        }
      ]
    }"##;
    let document = pen_json_to_document(json).expect("multi-page reads");
    document.validate().expect("multi-page validates");
    assert_eq!(document.pages().len(), 2);
    assert_eq!(document.node_count(), 4);
    let first = document.get(document.pages()[0]).expect("first page node");
    let second = document.get(document.pages()[1]).expect("second page node");
    assert_eq!(first.name, "First");
    assert_eq!(second.name, "Second");
    assert_eq!(first.children.len(), 1);
    assert_eq!(second.children.len(), 1);
    let rectangle = document.get(first.children[0]).expect("rect node");
    assert_eq!(rectangle.kind, NodeKind::Rectangle);
    assert_eq!(rectangle.parent, Some(first.id));
    let ellipse = document.get(second.children[0]).expect("ellipse node");
    assert_eq!(ellipse.kind, NodeKind::Ellipse);
    assert_eq!(ellipse.parent, Some(second.id));
}

#[test]
fn rejects_invalid_pen_documents() {
    assert!(matches!(read_pen_bytes(b""), Err(IoError::EmptyInput)));
    assert!(matches!(
        read_pen_bytes(b"not json"),
        Err(IoError::InvalidPen("malformed JSON"))
    ));
    assert!(matches!(
        pen_json_to_document("{"),
        Err(IoError::InvalidPen("malformed JSON"))
    ));
    assert!(matches!(
        pen_json_to_document("{}"),
        Err(IoError::InvalidPen("document is missing children"))
    ));
    assert!(matches!(
        pen_json_to_document(r#"{"children":[]}"#),
        Err(IoError::InvalidPen("document has no layers"))
    ));
    assert!(matches!(
        pen_json_to_document(r#"{"children":{}}"#),
        Err(IoError::InvalidPen("children must be an array"))
    ));
    assert!(matches!(
        pen_json_to_document(r#"{"children":[42]}"#),
        Err(IoError::InvalidPen("node must be a JSON object"))
    ));
    assert!(matches!(
        pen_json_to_document(r#"{"children":[{"type":"frame","name":"no id"}]}"#),
        Err(IoError::InvalidPen("node is missing a string id"))
    ));
    assert!(matches!(
        pen_json_to_document(r#"{"children":[{"id":"n1","name":"no type"}]}"#),
        Err(IoError::InvalidPen("node is missing a string type"))
    ));
    assert!(matches!(
        pen_json_to_document(r#"{"children":[{"type":"frame","id":"n1","children":{}}]}"#),
        Err(IoError::InvalidPen("node children must be an array"))
    ));
    assert!(matches!(
        pen_json_to_document(r#"{"version":2,"children":[{"type":"frame","id":"n1"}]}"#),
        Err(IoError::InvalidPen("version must be a string"))
    ));
    assert!(matches!(
        pen_json_to_document(
            r##"{"variables":{"x":{"value":"#fff"}},"children":[{"type":"frame","id":"n1"}]}"##
        ),
        Err(IoError::InvalidPen("variable is missing a string type"))
    ));
    assert!(matches!(
        read_document_with_format(b"{}", DocumentFormat::Pen),
        Err(IoError::InvalidPen(_))
    ));
}

#[test]
fn pen_ignores_unknown_properties_and_supports_styles() {
    let json = r##"{
      "version": "2.17",
      "themes": {"Mode": ["Light", "Dark"]},
      "variables": {
        "--accent": {
          "type": "color",
          "value": [
            {"value": "#112233"},
            {"value": "#445566", "theme": {"Mode": "Dark"}}
          ]
        },
        "--space": {"type": "number", "value": 12},
        "--font": {"type": "string", "value": "Inter"}
      },
      "unknownTopLevel": {"ignored": true},
      "children": [
        {
          "type": "frame",
          "id": "frame-1",
          "name": "Styled",
          "x": 10,
          "y": 20,
          "width": 200,
          "height": 120,
          "layout": "vertical",
          "gap": "$--space",
          "padding": [4, 8, 12, 16],
          "justifyContent": "space_between",
          "alignItems": "center",
          "cornerRadius": [1, 2, 3, 4],
          "fill": [
            {"type": "color", "color": "$--accent"},
            {
              "type": "gradient",
              "gradientType": "linear",
              "colors": [
                {"color": "#000000", "position": 0},
                {"color": "#FFFFFF", "position": 1}
              ]
            }
          ],
          "stroke": {"align": "outside", "thickness": 2, "fill": "#FF0000"},
          "effect": [
            {"type": "shadow", "blur": 4, "offset": {"x": 1, "y": 2}, "color": "#00000040"},
            {"type": "blur", "radius": 3},
            {"type": "unsupported"}
          ],
          "children": [
            {
              "type": "text",
              "id": "text-1",
              "name": "Hello",
              "content": "Hello",
              "fontFamily": "$--font",
              "fontSize": 18,
              "fontWeight": "bold",
              "fontStyle": "italic",
              "textAlign": "right",
              "textAlignVertical": "bottom",
              "textGrowth": "fixed-width",
              "fill": {"type": "shader", "shader": "unknown"},
              "mystery": {"deep": [1, 2, 3]}
            },
            {
              "type": "unknown_shape",
              "id": "unknown-1",
              "name": "Fallback",
              "children": [
                {"type": "path", "id": "path-1", "geometry": "M0 0L10 10", "fillRule": "evenodd"}
              ]
            },
            {
              "type": "image_shape",
              "id": "image-1",
              "name": "Image",
              "fill": {"type": "image", "url": "images/photo.png", "mode": "contain"}
            }
          ]
        }
      ]
    }"##;
    let document = pen_json_to_document(json).expect("styled document reads");
    document.validate().expect("styled document validates");
    assert_eq!(document.node_count(), 6);
    let frame = node_by_name(&document, "Styled");
    assert_eq!(frame.layout.mode, open_pencil_graph::LayoutMode::Vertical);
    assert_eq!(frame.layout.gap, 12.0);
    assert_eq!(frame.layout.padding.top, 4.0);
    assert_eq!(frame.layout.padding.right, 8.0);
    assert_eq!(frame.layout.padding.bottom, 12.0);
    assert_eq!(frame.layout.padding.left, 16.0);
    assert_eq!(frame.corner_radius.top_left, 1.0);
    assert_eq!(frame.corner_radius.top_right, 2.0);
    assert_eq!(frame.corner_radius.bottom_right, 3.0);
    assert_eq!(frame.corner_radius.bottom_left, 4.0);
    assert_eq!(frame.fills.len(), 2);
    assert_eq!(
        solid_color(&frame.fills[0]),
        Color::from_rgb8(0x11, 0x22, 0x33)
    );
    assert!(matches!(
        frame.fills[1].kind,
        PaintKind::LinearGradient { .. }
    ));
    assert_eq!(frame.strokes.len(), 1);
    assert_eq!(frame.strokes[0].align, StrokeAlign::Outside);
    assert_eq!(frame.strokes[0].weight, 2.0);
    assert_eq!(frame.effects.len(), 2);
    assert!(matches!(frame.effects[0], Effect::DropShadow(_)));
    assert!(matches!(frame.effects[1], Effect::LayerBlur(_)));
    let text_node = node_by_name(&document, "Hello");
    let text = text_node.text.as_deref().expect("text payload");
    assert_eq!(text.font_weight, 700);
    assert!(text.italic);
    assert_eq!(text.align, TextAlign::Right);
    assert_eq!(text.vertical_align, VerticalAlign::Bottom);
    assert_eq!(text.auto_resize, TextAutoResize::Height);
    assert!(text_node.fills.is_empty());

    let fallback = node_by_name(&document, "Fallback");
    assert_eq!(fallback.kind, NodeKind::Frame);
    let path = node_by_name(&document, "path");
    assert_eq!(path.kind, NodeKind::Vector);
    assert!(matches!(
        path.plugin_data.get(open_pencil_io::SVG_FILL_RULE_PLUGIN_KEY),
        Some(open_pencil_graph::DataValue::String(rule)) if rule == "evenodd"
    ));

    let image = node_by_name(&document, "Image");
    assert!(matches!(
        image.fills[0].kind,
        PaintKind::Image(ref paint)
            if paint.image_ref == "images/photo.png"
                && paint.scale_mode == open_pencil_graph::ImageScaleMode::Fit
    ));
}

#[test]
fn pen_enforces_limits_and_format_registry() {
    let bytes = fixture("pencil_simple.pen");
    let node_limits = IoLimits {
        max_nodes: 3,
        ..IoLimits::default()
    };
    assert!(matches!(
        pen_json_to_document_with_limits(
            std::str::from_utf8(&bytes).expect("fixture is utf8"),
            &node_limits
        ),
        Err(IoError::LimitExceeded { kind: "nodes", .. })
    ));
    let depth_limits = IoLimits {
        max_depth: 1,
        ..IoLimits::default()
    };
    assert!(matches!(
        pen_json_to_document_with_limits(
            std::str::from_utf8(&bytes).expect("fixture is utf8"),
            &depth_limits
        ),
        Err(IoError::LimitExceeded { kind: "depth", .. })
    ));
    let string_limits = IoLimits {
        max_string_bytes: 2,
        ..IoLimits::default()
    };
    assert!(matches!(
        pen_json_to_document_with_limits(
            r#"{"children":[{"type":"frame","id":"n1","name":"Long name"}]}"#,
            &string_limits
        ),
        Err(IoError::LimitExceeded {
            kind: "string bytes",
            ..
        })
    ));

    let registry = IoRegistry::new();
    let by_path = registry
        .read_path_bytes(Path::new("design.pen"), &bytes)
        .expect("path detection reads .pen");
    assert_eq!(by_path.node_count(), 60);
    let by_reader = registry
        .read_reader(std::io::Cursor::new(&bytes), None)
        .expect("reader detection reads .pen");
    assert_eq!(by_reader.node_count(), 60);
}
