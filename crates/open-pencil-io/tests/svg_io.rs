#![cfg(test)]

use open_pencil_graph::{
    Color, CornerRadii, DataValue, Document, DocumentKind, GradientStop, Node, NodeKind, Paint,
    PaintKind, Point, Rect, Stroke, StrokeAlign, StrokeCap, StrokeJoin, TextAlign, TextPayload,
    Transform,
};
use open_pencil_io::{
    DocumentFormat, IoError, IoLimits, IoRegistry, SvgExportOptions, SvgPageSelector, export_svg,
    export_svg_with_limits, read_document, read_document_with_format, write_document_as,
};

fn find_named<'a>(document: &'a Document, name: &str) -> &'a Node {
    document
        .nodes()
        .find(|node| node.name.as_str() == name)
        .unwrap_or_else(|| panic!("node {name} exists"))
}

fn render_svg(svg: &str) -> (u32, u32, Vec<u8>) {
    let options = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_str(svg, &options).expect("resvg parses SVG");
    let size = tree.size().to_int_size();
    let width = size.width();
    let height = size.height();
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height).expect("pixmap allocates");
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::default(),
        &mut pixmap.as_mut(),
    );
    (width, height, pixmap.data().to_vec())
}

fn pixel(data: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let width = usize::try_from(width).unwrap();
    let x = usize::try_from(x).unwrap();
    let y = usize::try_from(y).unwrap();
    let index = (y * width + x) * 4;
    [
        data[index],
        data[index + 1],
        data[index + 2],
        data[index + 3],
    ]
}

fn build_sample_document() -> Document {
    let mut document = Document::new(DocumentKind::Design);
    let page = document.default_page().unwrap();
    {
        let mut tx = document.transaction();

        let rect = tx
            .create_node(Some(page), NodeKind::Rectangle, "Card </rect><script>")
            .unwrap();
        tx.set_transform(rect, Transform::new(10.0, 20.0, 100.0, 50.0))
            .unwrap();
        tx.set_corner_radius(rect, CornerRadii::uniform(8.0))
            .unwrap();
        tx.set_fills(rect, vec![Paint::solid(Color::from_rgb8(255, 0, 0))])
            .unwrap();
        let mut stroke = Stroke::solid(Color::from_rgb8(0, 0, 255), 2.0);
        stroke.dash_pattern = vec![4.0, 2.0];
        stroke.cap = StrokeCap::Round;
        stroke.join = StrokeJoin::Round;
        tx.set_strokes(rect, vec![stroke]).unwrap();

        let ellipse = tx
            .create_node(Some(page), NodeKind::Ellipse, "Gradient Ellipse")
            .unwrap();
        tx.set_transform(ellipse, Transform::new(130.0, 20.0, 80.0, 80.0))
            .unwrap();
        tx.set_fills(
            ellipse,
            vec![Paint {
                kind: PaintKind::LinearGradient {
                    stops: vec![
                        GradientStop {
                            position: 0.0,
                            color: Color::from_rgb8(255, 0, 0),
                        },
                        GradientStop {
                            position: 1.0,
                            color: Color::new(0.0, 0.0, 1.0, 0.5),
                        },
                    ],
                    from: Point::new(0.0, 0.0),
                    to: Point::new(80.0, 80.0),
                },
                opacity: 0.9,
                visible: true,
            }],
        )
        .unwrap();

        let line = tx
            .create_node(Some(page), NodeKind::Line, "Underline")
            .unwrap();
        tx.set_transform(line, Transform::new(10.0, 105.0, 100.0, 0.0))
            .unwrap();
        tx.set_strokes(line, vec![Stroke::solid(Color::from_rgb8(0, 128, 0), 3.0)])
            .unwrap();

        let text = tx.create_node(Some(page), NodeKind::Text, "Label").unwrap();
        tx.set_transform(text, Transform::new(20.0, 140.0, 250.0, 40.0))
            .unwrap();
        tx.set_fills(text, vec![Paint::solid(Color::from_rgb8(17, 34, 51))])
            .unwrap();
        tx.set_text(
            text,
            TextPayload {
                content: std::sync::Arc::from("Hello <World> & \"friends\""),
                font_family: "Inter".into(),
                font_size: 20.0,
                font_weight: 700,
                italic: true,
                align: TextAlign::Center,
                ..TextPayload::default()
            },
        )
        .unwrap();

        let vector = tx
            .create_node(Some(page), NodeKind::Vector, "Triangle")
            .unwrap();
        tx.set_transform(vector, Transform::new(240.0, 140.0, 50.0, 40.0))
            .unwrap();
        tx.set_fills(vector, vec![Paint::solid(Color::from_rgb8(128, 0, 128))])
            .unwrap();
        tx.set_plugin_value(
            vector,
            "svg.path",
            DataValue::String(String::from("M 0 0 L 50 0 L 25 40 Z")),
        )
        .unwrap();

        let group = tx
            .create_node(Some(page), NodeKind::Group, "Group")
            .unwrap();
        tx.set_transform(
            group,
            Transform::new(200.0, 10.0, 80.0, 80.0).with_rotation(15.0),
        )
        .unwrap();
        tx.set_opacity(group, 0.5).unwrap();
        tx.set_clip_content(group, true).unwrap();
        let polygon = tx
            .create_node(Some(group), NodeKind::Polygon, "Polygon")
            .unwrap();
        tx.set_transform(polygon, Transform::new(5.0, 5.0, 30.0, 30.0))
            .unwrap();
        tx.set_fills(
            polygon,
            vec![Paint {
                kind: PaintKind::RadialGradient {
                    stops: vec![
                        GradientStop {
                            position: 0.0,
                            color: Color::from_rgb8(255, 255, 0),
                        },
                        GradientStop {
                            position: 1.0,
                            color: Color::from_rgb8(255, 128, 0),
                        },
                    ],
                    center: Point::new(15.0, 15.0),
                    radius: 15.0,
                },
                opacity: 1.0,
                visible: true,
            }],
        )
        .unwrap();
        let star = tx.create_node(Some(group), NodeKind::Star, "Star").unwrap();
        tx.set_transform(star, Transform::new(40.0, 40.0, 30.0, 30.0))
            .unwrap();
        tx.set_fills(star, vec![Paint::solid(Color::from_rgb8(255, 255, 0))])
            .unwrap();
        tx.set_strokes(star, vec![Stroke::solid(Color::from_rgb8(0, 0, 0), 1.0)])
            .unwrap();

        tx.commit().unwrap();
    }
    document
}

#[test]
fn export_renders_shapes_gradients_text_and_escapes() {
    let document = build_sample_document();
    document.validate().unwrap();
    let options = SvgExportOptions {
        bounds: Some(Rect::new(0.0, 0.0, 300.0, 200.0)),
        ..SvgExportOptions::default()
    };
    let svg = export_svg(&document, &options).unwrap();
    assert!(svg.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
    assert!(svg.contains("xmlns=\"http://www.w3.org/2000/svg\""));
    for needle in [
        "<rect",
        "<ellipse",
        "<line",
        "<polygon",
        "<path",
        "<text",
        "<defs>",
        "linearGradient",
        "radialGradient",
        "clip-path=\"url(#clip-",
        "fill=\"url(#grad-",
        "stroke-dasharray=\"4 2\"",
        "stroke-linecap=\"round\"",
        "stroke-linejoin=\"round\"",
        "opacity=\"0.5\"",
    ] {
        assert!(svg.contains(needle), "missing {needle} in output");
    }
    assert_eq!(
        svg.matches("<script").count(),
        0,
        "script markup must be escaped"
    );
    assert!(svg.contains("&lt;/rect&gt;&lt;script&gt;"));

    let parsed = roxmltree::Document::parse(&svg).expect("exported SVG is valid XML");
    let root = parsed.root_element();
    assert_eq!(root.tag_name().name(), "svg");
    assert_eq!(root.attribute("viewBox"), Some("0 0 300 200"));
    let text_node = root
        .descendants()
        .find(|node| node.has_tag_name("text"))
        .expect("text element is present");
    let content: String = text_node
        .descendants()
        .filter(roxmltree::Node::is_text)
        .filter_map(|node| node.text())
        .collect();
    assert_eq!(content, "Hello <World> & \"friends\"");
    assert!(
        root.descendants()
            .filter(|node| node.has_tag_name("linearGradient"))
            .all(|node| node.attribute("id").is_some())
    );

    let (width, height, data) = render_svg(&svg);
    assert_eq!((width, height), (300, 200));
    assert!(data.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 0));
    let red = pixel(&data, width, 60, 45);
    assert!(
        red[0] > 200 && red[1] < 80 && red[2] < 80 && red[3] > 200,
        "red rect pixel: {red:?}"
    );
    let group_pixel = pixel(&data, width, 215, 30);
    assert!(group_pixel[3] > 0, "group polygon is rendered");
}

#[test]
fn export_is_deterministic_and_supports_empty_pages_and_background() {
    let document = build_sample_document();
    let first = export_svg(&document, &SvgExportOptions::default()).unwrap();
    let second = export_svg(&document, &SvgExportOptions::default()).unwrap();
    assert_eq!(first, second);
    assert_eq!(
        write_document_as(&document, DocumentFormat::Svg).unwrap(),
        first.as_bytes()
    );

    let empty = Document::new(DocumentKind::Design);
    let svg = export_svg(&empty, &SvgExportOptions::default()).unwrap();
    let parsed = roxmltree::Document::parse(&svg).expect("empty SVG is valid XML");
    let root = parsed.root_element();
    assert_eq!(root.attribute("viewBox"), Some("0 0 640 480"));
    assert_eq!(root.attribute("width"), Some("640"));
    assert_eq!(root.attribute("height"), Some("480"));
    let (width, height, _) = render_svg(&svg);
    assert_eq!((width, height), (640, 480));

    let with_background = SvgExportOptions {
        background: Some(Color::from_rgb8(0, 200, 0)),
        ..SvgExportOptions::default()
    };
    let svg = export_svg(&empty, &with_background).unwrap();
    let (width, height, data) = render_svg(&svg);
    let corner = pixel(&data, width, 0, 0);
    assert!(
        corner[1] > 180 && corner[3] > 200,
        "background pixel: {corner:?}"
    );
    let _ = height;
}

#[test]
fn export_options_pages_padding_and_limits() {
    let mut document = build_sample_document();
    let (second_page, _) = document.create_page("Second").unwrap();
    {
        let mut tx = document.transaction();
        let rect = tx
            .create_node(Some(second_page), NodeKind::Rectangle, "Small")
            .unwrap();
        tx.set_transform(rect, Transform::new(5.0, 6.0, 20.0, 10.0))
            .unwrap();
        tx.set_fills(rect, vec![Paint::solid(Color::from_rgb8(10, 20, 30))])
            .unwrap();
        tx.commit().unwrap();
    }
    let page_id = document.pages()[1];
    for selector in [
        SvgPageSelector::Index(1),
        SvgPageSelector::Name(String::from("Second")),
        SvgPageSelector::Id(page_id),
    ] {
        let svg = export_svg(
            &document,
            &SvgExportOptions {
                page: Some(selector),
                padding: 2.0,
                ..SvgExportOptions::default()
            },
        )
        .unwrap();
        let parsed = roxmltree::Document::parse(&svg).unwrap();
        let view_box = parsed.root_element().attribute("viewBox").unwrap();
        assert_eq!(view_box, "3 4 24 14");
        assert!(svg.contains("Small"));
    }

    let invalid_page = SvgExportOptions {
        page: Some(SvgPageSelector::Index(9)),
        ..SvgExportOptions::default()
    };
    assert!(matches!(
        export_svg(&document, &invalid_page),
        Err(IoError::InvalidValue(_))
    ));
    let invalid_padding = SvgExportOptions {
        padding: -1.0,
        ..SvgExportOptions::default()
    };
    assert!(matches!(
        export_svg(&document, &invalid_padding),
        Err(IoError::InvalidValue(_))
    ));

    let limits = IoLimits {
        max_output_bytes: 32,
        ..IoLimits::default()
    };
    assert!(matches!(
        export_svg_with_limits(&document, &SvgExportOptions::default(), &limits),
        Err(IoError::OutputTooLarge { .. })
    ));
    let node_limits = IoLimits {
        max_nodes: 2,
        ..IoLimits::default()
    };
    assert!(matches!(
        export_svg_with_limits(&document, &SvgExportOptions::default(), &node_limits),
        Err(IoError::LimitExceeded { kind: "nodes", .. })
    ));
}

#[test]
fn import_shapes_gradients_text_transforms_and_use() {
    let svg = r##"
<svg xmlns="http://www.w3.org/2000/svg" width="200" height="160" viewBox="0 0 200 160">
  <defs>
    <linearGradient id="lg" x1="0%" y1="0%" x2="100%" y2="0%">
      <stop offset="0%" stop-color="red"/>
      <stop offset="100%" stop-color="#0000ff" stop-opacity="0.5"/>
    </linearGradient>
    <radialGradient id="rg" cx="50%" cy="50%" r="50%">
      <stop offset="0" stop-color="#ffffff"/>
      <stop offset="1" stop-color="#000000"/>
    </radialGradient>
    <g id="src"><rect x="0" y="0" width="5" height="5" fill="teal"/></g>
  </defs>
  <g transform="translate(10 20) scale(2)" opacity="0.5">
    <rect id="rounded" x="1" y="2" width="20" height="10" rx="3" fill="url(#lg)"
          stroke="rgb(0, 255, 0)" stroke-width="1" stroke-linecap="round"
          stroke-linejoin="bevel" stroke-dasharray="4 2"/>
    <circle id="c" cx="30" cy="15" r="5" fill="rgba(255, 0, 0, 0.25)"/>
  </g>
  <g visibility="hidden"><rect x="0" y="0" width="10" height="10" fill="blue"/></g>
  <rect id="invisible" x="0" y="0" width="10" height="10" fill="none" stroke="none"/>
  <ellipse id="ellipse" cx="40" cy="100" rx="10" ry="5" fill="url(#rg)"/>
  <line id="ln" x1="0" y1="100" x2="50" y2="100" color="purple" stroke="currentColor" stroke-width="2"/>
  <path id="p" d="M 10 10 L 20 10 H 30 V 20 C 30 30 20 30 10 20 S 0 10 0 0 Q 5 5 10 10 T 20 20 A 5 5 0 0 1 30 20 Z"
        fill="rgb(10, 20, 30)" fill-rule="evenodd"/>
  <polyline id="pl" points="70,120 80,125 90,120" fill="none" stroke="black"/>
  <polygon id="pg" points="70,130 80,130 80,140" fill="orange"/>
  <text id="t" x="20" y="140" font-family="'DejaVu Sans', sans-serif" font-size="14"
        font-weight="bold" fill="#123456" text-anchor="middle">Hello <tspan x="20" dy="16">World</tspan></text>
  <use href="#src" x="100" y="0"/>
</svg>
"##;
    let document = read_document(svg.as_bytes()).expect("SVG imports");
    document.validate().unwrap();
    assert_eq!(document.kind(), DocumentKind::Design);
    assert_eq!(document.pages().len(), 1);
    let frame = find_named(&document, "SVG");
    assert_eq!(frame.kind, NodeKind::Frame);
    assert_eq!(frame.transform.width, 200.0);
    assert_eq!(frame.transform.height, 160.0);
    assert!(frame.clip_content);
    assert_eq!(
        frame.source.as_deref().map(|source| source.format.as_str()),
        Some("svg")
    );

    let rounded = find_named(&document, "rounded");
    assert_eq!(rounded.kind, NodeKind::Rectangle);
    assert!(
        (rounded.transform.x - 12.0).abs() < 1.0e-3,
        "x={}",
        rounded.transform.x
    );
    assert!(
        (rounded.transform.y - 24.0).abs() < 1.0e-3,
        "y={}",
        rounded.transform.y
    );
    assert!((rounded.transform.width - 40.0).abs() < 1.0e-3);
    assert!((rounded.transform.height - 20.0).abs() < 1.0e-3);
    assert!((rounded.corner_radius.top_left - 6.0).abs() < 1.0e-3);
    assert_eq!(rounded.fills.len(), 1);
    match &rounded.fills[0].kind {
        PaintKind::LinearGradient { stops, .. } => {
            assert_eq!(stops.len(), 2);
            assert!(stops[0].color.r > 0.99 && stops[0].color.g < 0.01);
            assert!(stops[1].color.b > 0.99 && (stops[1].color.a - 0.5).abs() < 0.01);
        }
        other => panic!("expected linear gradient, got {other:?}"),
    }
    assert_eq!(rounded.strokes.len(), 1);
    let stroke = &rounded.strokes[0];
    assert!((stroke.weight - 2.0).abs() < 1.0e-3);
    assert_eq!(stroke.cap, StrokeCap::Round);
    assert_eq!(stroke.join, StrokeJoin::Bevel);
    assert_eq!(stroke.dash_pattern, vec![8.0, 4.0]);
    match &stroke.paint.kind {
        PaintKind::Solid(color) => assert!(color.g > 0.99 && color.r < 0.01),
        other => panic!("expected solid stroke, got {other:?}"),
    }
    let group = rounded
        .parent
        .and_then(|parent| document.get(parent))
        .expect("rounded has group parent");
    assert_eq!(group.kind, NodeKind::Group);
    assert!((group.opacity - 0.5).abs() < 1.0e-3);

    let circle = find_named(&document, "c");
    assert_eq!(circle.kind, NodeKind::Ellipse);
    assert!((circle.transform.x - 60.0).abs() < 1.0e-3);
    assert!((circle.transform.y - 40.0).abs() < 1.0e-3);
    assert!((circle.transform.width - 20.0).abs() < 1.0e-3);
    match &circle.fills[0].kind {
        PaintKind::Solid(color) => {
            assert!(color.r > 0.99 && (color.a - 0.25).abs() < 0.01);
        }
        other => panic!("expected solid fill, got {other:?}"),
    }

    let ellipse = find_named(&document, "ellipse");
    assert_eq!(ellipse.kind, NodeKind::Ellipse);
    assert!(matches!(
        &ellipse.fills[0].kind,
        PaintKind::RadialGradient { .. }
    ));

    let line = find_named(&document, "ln");
    assert_eq!(line.kind, NodeKind::Line);
    assert!((line.transform.width - 50.0).abs() < 1.0e-3);
    match &line.strokes[0].paint.kind {
        PaintKind::Solid(color) => {
            assert!(color.r > 0.45 && color.r < 0.55 && color.b > 0.45);
        }
        other => panic!("expected solid stroke, got {other:?}"),
    }

    let path = find_named(&document, "p");
    assert_eq!(path.kind, NodeKind::Vector);
    let path_data = match path.plugin_data.get("svg.path") {
        Some(DataValue::String(text)) => text.clone(),
        other => panic!("missing stored svg path: {other:?}"),
    };
    assert!(path_data.starts_with('M'));
    assert_eq!(
        path.plugin_data.get("svg.fill_rule"),
        Some(&DataValue::String(String::from("evenodd")))
    );
    assert!(path.transform.width > 0.0 && path.transform.height > 0.0);
    assert_eq!(find_named(&document, "pl").kind, NodeKind::Vector);
    assert_eq!(find_named(&document, "pg").kind, NodeKind::Vector);

    let text = find_named(&document, "t");
    assert_eq!(text.kind, NodeKind::Text);
    let payload = text.text.as_deref().expect("text payload");
    assert_eq!(payload.content.as_ref(), "Hello\nWorld");
    assert_eq!(payload.font_family.as_str(), "DejaVu Sans");
    assert!((payload.font_size - 14.0).abs() < 1.0e-3);
    assert_eq!(payload.font_weight, 700);
    assert_eq!(payload.align, TextAlign::Center);
    match &text.fills[0].kind {
        PaintKind::Solid(color) => {
            assert!((color.r - 18.0 / 255.0).abs() < 0.01);
            assert!((color.b - 86.0 / 255.0).abs() < 0.01);
        }
        other => panic!("expected solid text fill, got {other:?}"),
    }

    let used_rect = document
        .nodes()
        .find(|node| {
            node.kind == NodeKind::Rectangle
                && node.fills.iter().any(|fill| match &fill.kind {
                    PaintKind::Solid(color) => color.g > 0.45 && color.b > 0.45 && color.r < 0.05,
                    _ => false,
                })
        })
        .expect("use referenced rect exists");
    assert!((used_rect.transform.x - 100.0).abs() < 1.0e-3);
    assert!((used_rect.transform.width - 5.0).abs() < 1.0e-3);

    let hidden = document
        .nodes()
        .any(|node| node.name.as_str() == "invisible");
    assert!(!hidden, "fill=none/stroke=none element is skipped");
}

#[test]
fn import_viewbox_scaling_and_preserve_aspect_ratio() {
    let scaled = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="0 0 50 50"><rect id="r" x="10" y="10" width="10" height="10" fill="red"/></svg>"#;
    let document = read_document(scaled.as_bytes()).unwrap();
    let rect = find_named(&document, "r");
    assert!((rect.transform.x - 20.0).abs() < 1.0e-3);
    assert!((rect.transform.y - 20.0).abs() < 1.0e-3);
    assert!((rect.transform.width - 20.0).abs() < 1.0e-3);
    assert!((rect.transform.height - 20.0).abs() < 1.0e-3);

    let stretch = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50" viewBox="0 0 50 50" preserveAspectRatio="none"><rect id="r" x="10" y="10" width="10" height="10" fill="red"/></svg>"#;
    let document = read_document(stretch.as_bytes()).unwrap();
    let rect = find_named(&document, "r");
    assert!((rect.transform.x - 20.0).abs() < 1.0e-3);
    assert!((rect.transform.y - 10.0).abs() < 1.0e-3);
    assert!((rect.transform.width - 20.0).abs() < 1.0e-3);
    assert!((rect.transform.height - 10.0).abs() < 1.0e-3);

    let rotated = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><rect id="r" x="10" y="10" width="20" height="10" transform="rotate(45 20 15)" fill="blue"/></svg>"#;
    let document = read_document(rotated.as_bytes()).unwrap();
    let rect = find_named(&document, "r");
    assert!((rect.transform.rotation - 45.0).abs() < 1.0e-3);
    assert!((rect.transform.width - 20.0).abs() < 1.0e-3);
}

#[test]
fn import_rejects_untrusted_content_and_respects_limits() {
    let doctype = br#"<!DOCTYPE svg SYSTEM "http://example.com/x.dtd"><svg xmlns="http://www.w3.org/2000/svg"/>"#;
    assert!(matches!(
        read_document(doctype),
        Err(IoError::UnsafeSvg(_)) | Err(IoError::InvalidSvg(_))
    ));
    let entity = br#"<!DOCTYPE svg [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><svg xmlns="http://www.w3.org/2000/svg"><text>&xxe;</text></svg>"#;
    assert!(read_document(entity).is_err());

    for bad in [
        r#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#,
        r#"<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)"/>"#,
        r#"<svg xmlns="http://www.w3.org/2000/svg"><rect onmouseover="alert(1)" width="1" height="1"/></svg>"#,
        r#"<svg xmlns="http://www.w3.org/2000/svg"><image href="http://example.com/x.png"/></svg>"#,
        r#"<svg xmlns="http://www.w3.org/2000/svg"><use href="file:///etc/passwd"/></svg>"#,
        r#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="1" height="1" fill="url(http://example.com/x)"/></svg>"#,
        r#"<svg xmlns="http://www.w3.org/2000/svg"><image href="data:image/png;base64,AAAA"/></svg>"#,
    ] {
        assert!(
            matches!(read_document(bad.as_bytes()), Err(IoError::UnsafeSvg(_))),
            "expected UnsafeSvg for {bad}"
        );
    }

    assert!(matches!(
        read_document(b"<svg><rect></svg>"),
        Err(IoError::InvalidSvg(_))
    ));
    assert!(matches!(
        read_document_with_format(b"<html><body/></html>", DocumentFormat::Svg),
        Err(IoError::InvalidSvg(_))
    ));

    let garbage_path = br#"<svg xmlns="http://www.w3.org/2000/svg"><path d="M 10 10 L garbage"/><rect id="ok" x="1" y="2" width="3" height="4" fill="red"/></svg>"#;
    let document = read_document(garbage_path).expect("bad path is skipped");
    assert!(document.nodes().any(|node| node.name.as_str() == "ok"));

    let deep = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg">{}{}</svg>"#,
        "<g>".repeat(12),
        "</g>".repeat(12)
    );
    let limits = IoLimits {
        max_svg_depth: 4,
        ..IoLimits::default()
    };
    assert!(matches!(
        IoRegistry::with_limits(limits).read_document(deep.as_bytes()),
        Err(IoError::LimitExceeded {
            kind: "svg depth",
            ..
        })
    ));

    let many = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg">{}<rect width="1" height="1"/></svg>"#,
        "<rect width=\"1\" height=\"1\"/>".repeat(10)
    );
    let limits = IoLimits {
        max_svg_elements: 5,
        ..IoLimits::default()
    };
    assert!(matches!(
        IoRegistry::with_limits(limits).read_document(many.as_bytes()),
        Err(IoError::LimitExceeded {
            kind: "svg elements",
            ..
        })
    ));

    let limits = IoLimits {
        max_svg_attributes: 1,
        ..IoLimits::default()
    };
    assert!(matches!(
        IoRegistry::with_limits(limits)
            .read_document(br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#),
        Err(IoError::LimitExceeded {
            kind: "svg attributes",
            ..
        })
    ));

    let limits = IoLimits {
        max_string_bytes: 5,
        ..IoLimits::default()
    };
    assert!(matches!(
        IoRegistry::with_limits(limits).read_document(
            br#"<svg xmlns="http://www.w3.org/2000/svg"><text>Hello world</text></svg>"#
        ),
        Err(IoError::LimitExceeded { .. })
    ));
}

#[test]
fn roundtrip_export_import_and_fig_export() {
    let document = build_sample_document();
    let svg = export_svg(&document, &SvgExportOptions::default()).unwrap();
    let imported = read_document(svg.as_bytes()).expect("exported SVG imports");
    imported.validate().unwrap();
    assert_eq!(imported.kind(), DocumentKind::Design);
    assert_eq!(imported.pages().len(), 1);
    let count_kind = |kind: NodeKind| imported.nodes().filter(|node| node.kind == kind).count();
    assert!(count_kind(NodeKind::Rectangle) >= 1);
    assert!(count_kind(NodeKind::Ellipse) >= 1);
    assert!(count_kind(NodeKind::Text) >= 1);
    assert!(count_kind(NodeKind::Vector) >= 3);
    assert!(count_kind(NodeKind::Group) >= 1);
    assert!(imported.nodes().any(|node| node.kind == NodeKind::Line));

    let text = imported
        .nodes()
        .find(|node| node.kind == NodeKind::Text)
        .and_then(|node| node.text.as_deref())
        .expect("text payload round-trips");
    assert_eq!(text.content.as_ref(), "Hello <World> & \"friends\"");

    let again = export_svg(&imported, &SvgExportOptions::default()).unwrap();
    roxmltree::Document::parse(&again).expect("re-exported SVG is valid XML");
    let (width, height, data) = render_svg(&again);
    assert!(width > 0 && height > 0);
    assert!(data.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 0));

    let fig =
        write_document_as(&imported, DocumentFormat::Fig).expect("SVG document exports to fig");
    let fig_document = read_document(&fig).expect("exported fig reads back");
    fig_document.validate().unwrap();
    assert_eq!(fig_document.kind(), DocumentKind::Design);
    assert_eq!(fig_document.node_count(), imported.node_count());

    let registry = IoRegistry::new();
    let from_reader = registry
        .read_reader(std::io::Cursor::new(svg.as_bytes()), None)
        .expect("reader detects SVG");
    assert_eq!(from_reader.node_count(), imported.node_count());
    let explicit = read_document_with_format(svg.as_bytes(), DocumentFormat::Svg).unwrap();
    assert_eq!(explicit.node_count(), imported.node_count());
    assert_eq!(DocumentFormat::detect(svg.as_bytes()), DocumentFormat::Svg);
}

#[test]
fn roundtrip_preserves_stroke_alignment_metadata_without_crashing() {
    let document = build_sample_document();
    let svg = export_svg(&document, &SvgExportOptions::default()).unwrap();
    let imported = read_document(svg.as_bytes()).unwrap();
    for node in imported.nodes() {
        for stroke in &node.strokes {
            assert_eq!(stroke.align, StrokeAlign::Center);
        }
    }
}

const TINY_PNG_DATA_URL: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAEUlEQVR4nGP4z8DwH4QZYAwAR8oH+WdZbrcAAAAASUVORK5CYII=";

fn node_by_name<'a>(document: &'a Document, name: &str) -> Option<&'a Node> {
    document.nodes().find(|node| node.name.as_str() == name)
}

#[test]
fn import_css_styles_cascade_specificity_and_inheritance() {
    let svg = r##"
<svg xmlns="http://www.w3.org/2000/svg" width="200" height="120">
  <style>
    /* comment */
    rect { fill: blue; }
    .accent { fill: #00ff00; }
    #special { fill: red; }
    g > .child { stroke: black; stroke-width: 2; }
    .hidden { display: none; }
    .dim { opacity: 0.5; }
    .faded { visibility: hidden; }
    [data-role="tag"] { fill: purple; }
    .moved { transform: translate(10px, 20px) rotate(45deg); }
    #boom { fill: yellow !important; }
    @media screen { rect { fill: pink; } }
  </style>
  <g id="parent" fill="#123456" font-size="18">
    <rect id="special" class="accent child" x="0" y="0" width="10" height="10"/>
  </g>
  <rect id="classed" class="accent" x="10" y="0" width="10" height="10"/>
  <circle id="attr" cx="25" cy="5" r="5" fill="red"/>
  <rect id="pres" class="accent" fill="red" x="30" y="0" width="10" height="10"/>
  <rect id="inline" fill="red" style="fill: rgb(0, 0, 255)" x="40" y="0" width="10" height="10"/>
  <rect id="boom" fill="blue" style="fill: green" x="50" y="0" width="10" height="10"/>
  <rect id="data" data-role="tag" x="60" y="0" width="10" height="10"/>
  <rect id="moved" class="moved" x="0" y="0" width="10" height="10" fill="red"/>
  <rect id="hidden" class="hidden" x="70" y="0" width="10" height="10" fill="red"/>
  <rect id="dim" class="dim" x="80" y="0" width="10" height="10" fill="red"/>
  <g id="faded" class="faded"><rect id="faded-child" x="90" y="0" width="10" height="10" fill="red"/></g>
</svg>
"##;
    let document = read_document(svg.as_bytes()).unwrap();
    document.validate().unwrap();
    let special = find_named(&document, "special");
    match &special.fills[0].kind {
        PaintKind::Solid(color) => {
            assert!(color.r > 0.99 && color.g < 0.01 && color.b < 0.01);
        }
        other => panic!("expected solid, got {other:?}"),
    }
    assert_eq!(special.strokes.len(), 1);
    assert!((special.strokes[0].weight - 2.0).abs() < 1.0e-3);
    let classed = find_named(&document, "classed");
    match &classed.fills[0].kind {
        PaintKind::Solid(color) => {
            assert!(color.g > 0.99 && color.r < 0.01 && color.b < 0.01);
        }
        other => panic!("expected green, got {other:?}"),
    }
    let attr = find_named(&document, "attr");
    match &attr.fills[0].kind {
        PaintKind::Solid(color) => assert!(color.r > 0.99 && color.g < 0.01),
        other => panic!("expected red attr, got {other:?}"),
    }
    let pres = find_named(&document, "pres");
    match &pres.fills[0].kind {
        PaintKind::Solid(color) => assert!(color.g > 0.99 && color.r < 0.01),
        other => panic!("CSS class must beat presentation attr, got {other:?}"),
    }
    let inline = find_named(&document, "inline");
    match &inline.fills[0].kind {
        PaintKind::Solid(color) => assert!(color.b > 0.99 && color.r < 0.01),
        other => panic!("inline style must beat CSS, got {other:?}"),
    }
    let boom = find_named(&document, "boom");
    match &boom.fills[0].kind {
        PaintKind::Solid(color) => {
            assert!(color.r > 0.99 && color.g > 0.99 && color.b < 0.01);
        }
        other => panic!("!important must win, got {other:?}"),
    }
    let data = find_named(&document, "data");
    match &data.fills[0].kind {
        PaintKind::Solid(color) => assert!(color.r > 0.4 && color.b > 0.4 && color.g < 0.1),
        other => panic!("attribute selector failed, got {other:?}"),
    }
    assert!(node_by_name(&document, "hidden").is_none());
    let moved = find_named(&document, "moved");
    assert!((moved.transform.rotation - 45.0).abs() < 1.0e-2);
    let dim = find_named(&document, "dim");
    assert!((dim.opacity - 0.5).abs() < 1.0e-3);
    assert!(node_by_name(&document, "faded-child").is_none());

    let parent = find_named(&document, "parent");
    assert_eq!(parent.kind, NodeKind::Group);
}

#[test]
fn import_clip_path_and_mask_render_and_roundtrip() {
    let svg = r##"
<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
  <defs>
    <clipPath id="clip-user">
      <rect x="0" y="0" width="50" height="100"/>
    </clipPath>
    <clipPath id="clip-bbox" clipPathUnits="objectBoundingBox">
      <circle cx="0.5" cy="0.5" r="0.5"/>
    </clipPath>
    <mask id="mask-luma">
      <rect x="0" y="0" width="50" height="100" fill="white"/>
    </mask>
    <mask id="mask-alpha" mask-type="alpha">
      <rect x="0" y="0" width="100" height="50" fill="black"/>
    </mask>
  </defs>
  <rect id="clipped" x="0" y="0" width="100" height="100" fill="red" clip-path="url(#clip-user)"/>
  <rect id="bbox" x="10" y="10" width="40" height="40" fill="blue" clip-path="url(#clip-bbox)"/>
  <rect id="masked" x="0" y="0" width="100" height="100" fill="red" mask="url(#mask-luma)"/>
  <rect id="masked-alpha" x="0" y="0" width="100" height="100" fill="green" mask="url(#mask-alpha)"/>
</svg>
"##;
    let document = read_document(svg.as_bytes()).unwrap();
    document.validate().unwrap();
    let masks: Vec<&Node> = document.nodes().filter(|node| node.is_mask).collect();
    assert!(masks.len() >= 4);
    assert!(
        masks
            .iter()
            .any(|node| node.mask_type == open_pencil_graph::MaskType::Vector)
    );
    assert!(
        masks
            .iter()
            .any(|node| node.mask_type == open_pencil_graph::MaskType::Luminance)
    );
    assert!(
        masks
            .iter()
            .any(|node| node.mask_type == open_pencil_graph::MaskType::Alpha)
    );
    let clipped = find_named(&document, "clipped");
    let wrapper = clipped.parent.and_then(|id| document.get(id)).unwrap();
    assert_eq!(wrapper.kind, NodeKind::Group);
    assert!(wrapper.children.len() >= 2);

    let exported = export_svg(&document, &SvgExportOptions::default()).unwrap();
    assert!(exported.contains("<mask"));
    assert!(exported.contains("mask-type="));
    let imported = read_document(exported.as_bytes()).unwrap();
    imported.validate().unwrap();
    let (width, height, data) = render_svg(&exported);
    assert_eq!((width, height), (100, 100));
    let left = pixel(&data, width, 20, 50);
    let right = pixel(&data, width, 80, 50);
    assert!(left[3] > 0, "clipped content is visible: {left:?}");
    assert_eq!(
        right[3], 0,
        "clipped content outside path is hidden: {right:?}"
    );
}

#[test]
fn import_markers_create_arrow_and_dot_vectors() {
    let svg = r##"
<svg xmlns="http://www.w3.org/2000/svg" width="140" height="80">
  <defs>
    <marker id="arrow" markerWidth="10" markerHeight="10" refX="10" refY="5" orient="auto">
      <path d="M 0 0 L 10 5 L 0 10 Z" fill="black"/>
    </marker>
    <marker id="dot" markerWidth="6" markerHeight="6" refX="3" refY="3">
      <circle cx="3" cy="3" r="3" fill="red"/>
    </marker>
  </defs>
  <line id="shaft" x1="20" y1="40" x2="100" y2="40" stroke="black" stroke-width="2"
        marker-start="url(#dot)" marker-end="url(#arrow)"/>
  <polyline id="route" points="20,65 60,65 100,65" fill="none" stroke="blue" stroke-width="2"
            marker-mid="url(#dot)"/>
</svg>
"##;
    let document = read_document(svg.as_bytes()).unwrap();
    document.validate().unwrap();
    assert_eq!(find_named(&document, "shaft").kind, NodeKind::Line);
    let vectors = document
        .nodes()
        .filter(|node| node.kind == NodeKind::Vector)
        .count();
    assert!(vectors >= 4, "marker shapes become vectors: {vectors}");
    let exported = export_svg(&document, &SvgExportOptions::default()).unwrap();
    let (width, height, data) = render_svg(&exported);
    let mut has_red = false;
    for y in 0..height {
        for x in 0..width {
            let p = pixel(&data, width, x, y);
            if p[0] > 200 && p[1] < 80 && p[2] < 80 && p[3] > 200 {
                has_red = true;
            }
        }
    }
    assert!(has_red, "marker dot is drawn");
}

#[test]
fn import_raster_image_data_url_limits_and_export() {
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80">
  <image id="pic" href="{TINY_PNG_DATA_URL}" x="10" y="20" width="40" height="20" preserveAspectRatio="xMidYMid meet"/>
  <image id="stretch" href="{TINY_PNG_DATA_URL}" x="60" y="20" width="20" height="20" preserveAspectRatio="none"/>
  <image id="cover" href="{TINY_PNG_DATA_URL}" x="90" y="20" width="20" height="20" preserveAspectRatio="xMidYMid slice"/>
</svg>"##
    );
    let document = read_document(svg.as_bytes()).unwrap();
    document.validate().unwrap();
    let pic = find_named(&document, "pic");
    assert_eq!(pic.kind, NodeKind::Rectangle);
    assert!((pic.transform.x - 10.0).abs() < 1.0e-3);
    assert!((pic.transform.y - 20.0).abs() < 1.0e-3);
    assert!((pic.transform.width - 40.0).abs() < 1.0e-3);
    assert!((pic.transform.height - 20.0).abs() < 1.0e-3);
    match &pic.fills[0].kind {
        PaintKind::Image(image) => {
            assert_eq!(image.image_ref.as_str(), TINY_PNG_DATA_URL);
            assert_eq!(image.scale_mode, open_pencil_graph::ImageScaleMode::Fit);
        }
        other => panic!("expected image paint, got {other:?}"),
    }
    match &find_named(&document, "stretch").fills[0].kind {
        PaintKind::Image(image) => {
            assert_eq!(image.scale_mode, open_pencil_graph::ImageScaleMode::Crop);
        }
        other => panic!("expected image paint, got {other:?}"),
    }
    match &find_named(&document, "cover").fills[0].kind {
        PaintKind::Image(image) => {
            assert_eq!(image.scale_mode, open_pencil_graph::ImageScaleMode::Fill);
        }
        other => panic!("expected image paint, got {other:?}"),
    }
    let exported = export_svg(&document, &SvgExportOptions::default()).unwrap();
    assert!(exported.contains("<image"));
    assert!(exported.contains(TINY_PNG_DATA_URL));
    let (width, height, data) = render_svg(&exported);
    assert_eq!((width, height), (120, 80));
    let p = pixel(&data, width, 20, 25);
    assert!(
        p[0] > 200 && p[1] < 80 && p[2] < 80 && p[3] > 200,
        "image pixel: {p:?}"
    );
    let roundtrip = read_document(exported.as_bytes()).unwrap();
    roundtrip.validate().unwrap();
    assert!(roundtrip.nodes().any(|node| {
        node.fills
            .iter()
            .any(|fill| matches!(&fill.kind, PaintKind::Image(_)))
    }));

    let limits = IoLimits {
        max_assets: 0,
        ..IoLimits::default()
    };
    assert!(matches!(
        IoRegistry::with_limits(limits).read_document(svg.as_bytes()),
        Err(IoError::LimitExceeded { kind: "assets", .. })
    ));
    let limits = IoLimits {
        max_asset_bytes: 10,
        ..IoLimits::default()
    };
    assert!(matches!(
        IoRegistry::with_limits(limits).read_document(svg.as_bytes()),
        Err(IoError::LimitExceeded { .. })
    ));

    let default_size = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><image id="intrinsic" href="{TINY_PNG_DATA_URL}"/></svg>"##
    );
    let document = read_document(default_size.as_bytes()).unwrap();
    let intrinsic = find_named(&document, "intrinsic");
    assert!((intrinsic.transform.width - 2.0).abs() < 1.0e-3);
    assert!((intrinsic.transform.height - 2.0).abs() < 1.0e-3);

    let xlink = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><image id="x" xlink:href="{TINY_PNG_DATA_URL}" width="4" height="4"/></svg>"##
    );
    let document = read_document(xlink.as_bytes()).unwrap();
    assert!(matches!(
        find_named(&document, "x").fills[0].kind,
        PaintKind::Image(_)
    ));

    let export_limits = IoLimits {
        max_assets: 0,
        ..IoLimits::default()
    };
    let image_doc = read_document(xlink.as_bytes()).unwrap();
    assert!(matches!(
        export_svg_with_limits(&image_doc, &SvgExportOptions::default(), &export_limits),
        Err(IoError::LimitExceeded { kind: "assets", .. })
    ));
}

#[test]
fn import_filters_map_to_effects_and_export_roundtrip() {
    let svg = r##"
<svg xmlns="http://www.w3.org/2000/svg" width="160" height="80">
  <defs>
    <filter id="blur"><feGaussianBlur stdDeviation="3"/></filter>
    <filter id="shadow">
      <feDropShadow dx="4" dy="5" stdDeviation="2" flood-color="#ff0000" flood-opacity="0.5"/>
    </filter>
    <filter id="complex">
      <feGaussianBlur in="SourceAlpha" stdDeviation="2"/>
      <feOffset dx="3" dy="4"/>
      <feFlood flood-color="#00ff00" flood-opacity="0.25" result="c"/>
      <feComposite in="c" in2="offset" operator="in"/>
      <feMerge><feMergeNode/><feMergeNode in="SourceGraphic"/></feMerge>
    </filter>
  </defs>
  <rect id="blurred" x="10" y="10" width="30" height="30" fill="blue" filter="url(#blur)"/>
  <rect id="shadowed" x="50" y="10" width="30" height="30" fill="blue" filter="url(#shadow)"/>
  <rect id="complexed" x="90" y="10" width="30" height="30" fill="blue" filter="url(#complex)"/>
</svg>
"##;
    let document = read_document(svg.as_bytes()).unwrap();
    document.validate().unwrap();
    let find_effects = |name: &str| -> Vec<open_pencil_graph::Effect> {
        document
            .nodes()
            .filter(|node| node.name.as_str() == name)
            .flat_map(|node| node.effects.iter().copied())
            .collect()
    };
    let blurred = find_effects("blurred");
    assert!(blurred.iter().any(|effect| matches!(effect, open_pencil_graph::Effect::LayerBlur(blur) if (blur.radius - 6.0).abs() < 1.0e-3)));
    let shadowed = find_effects("shadowed");
    assert!(shadowed.iter().any(|effect| matches!(effect, open_pencil_graph::Effect::DropShadow(shadow) if (shadow.offset.x - 4.0).abs() < 1.0e-3 && (shadow.offset.y - 5.0).abs() < 1.0e-3 && (shadow.blur - 4.0).abs() < 1.0e-3)));
    let complexed = find_effects("complexed");
    assert!(complexed.iter().any(|effect| matches!(effect, open_pencil_graph::Effect::DropShadow(shadow) if (shadow.offset.x - 3.0).abs() < 1.0e-3 && (shadow.offset.y - 4.0).abs() < 1.0e-3)));

    let exported = export_svg(&document, &SvgExportOptions::default()).unwrap();
    assert!(exported.contains("<filter"));
    assert!(exported.contains("feGaussianBlur"));
    let roundtrip = read_document(exported.as_bytes()).unwrap();
    roundtrip.validate().unwrap();
    let re_blurred: Vec<_> = roundtrip
        .nodes()
        .filter(|node| node.name.as_str() == "blurred")
        .flat_map(|node| node.effects.iter().copied())
        .collect();
    assert!(
        re_blurred
            .iter()
            .any(|effect| matches!(effect, open_pencil_graph::Effect::LayerBlur(_)))
    );
}

#[test]
fn import_paths_arcs_smooth_scientific_and_subpaths() {
    let svg = r##"
<svg xmlns="http://www.w3.org/2000/svg" width="300" height="200">
  <path id="multi" d="M10 10 20 10 20 20 Z m 30 0 l 10 0 v 10 h -10 z"
        fill="red" stroke="black"/>
  <path id="smooth" d="M 0 0 C 10 0 20 10 30 10 S 50 20 60 10 Q 70 0 80 10 T 100 10"
        fill="none" stroke="blue"/>
  <path id="arc" d="M 20 100 A 30 20 -30 1 1 80 100 a 10 10 0 0 0 20 0"
        fill="none" stroke="green"/>
  <path id="sci" d="M 1e1 1.5e2 L 2.5e1 1.5e2" fill="none" stroke="#123456"/>
</svg>
"##;
    let document = read_document(svg.as_bytes()).unwrap();
    document.validate().unwrap();
    let multi = find_named(&document, "multi");
    assert_eq!(multi.kind, NodeKind::Vector);
    let text = match multi.plugin_data.get("svg.path") {
        Some(DataValue::String(value)) => value.to_string(),
        other => panic!("missing path: {other:?}"),
    };
    assert!(text.matches('M').count() >= 2, "two subpaths: {text}");
    let smooth = find_named(&document, "smooth");
    let smooth_path = match smooth.plugin_data.get("svg.path") {
        Some(DataValue::String(value)) => value.to_string(),
        other => panic!("missing path: {other:?}"),
    };
    assert!(smooth_path.contains('C'));
    let arc = find_named(&document, "arc");
    assert!(arc.transform.width > 20.0 && arc.transform.height > 10.0);
    let sci = find_named(&document, "sci");
    assert!((sci.transform.x - 10.0).abs() < 1.0e-3);
    assert!((sci.transform.width - 15.0).abs() < 1.0e-3);
    let exported = export_svg(&document, &SvgExportOptions::default()).unwrap();
    let roundtrip = read_document(exported.as_bytes()).unwrap();
    roundtrip.validate().unwrap();
    assert!(
        roundtrip
            .nodes()
            .filter(|node| node.kind == NodeKind::Vector && !node.is_mask)
            .count()
            >= 4
    );
}

#[test]
fn import_text_anchors_baselines_dx_dy_and_tspan_runs() {
    let svg = r##"
<svg xmlns="http://www.w3.org/2000/svg" width="200" height="160">
  <text id="end" x="100" y="40" font-family="'Inter', sans-serif" font-size="20" font-weight="bold"
        font-style="italic" text-anchor="end" fill="blue" dx="5" dy="3">End</text>
  <text id="middle" x="100" y="80" font-size="10" text-anchor="middle">Mid</text>
  <text id="top" x="100" y="110" font-size="20" dominant-baseline="middle">Mid</text>
  <text id="runs" x="10" y="140" font-size="12" fill="black">Hello <tspan fill="red" font-weight="bold">bold</tspan> world</text>
</svg>
"##;
    let document = read_document(svg.as_bytes()).unwrap();
    document.validate().unwrap();
    let end = find_named(&document, "end");
    let end_text = end.text.as_deref().unwrap();
    assert_eq!(end_text.content.as_ref(), "End");
    assert_eq!(end_text.font_family.as_str(), "Inter");
    assert!((end_text.font_size - 20.0).abs() < 1.0e-3);
    assert_eq!(end_text.font_weight, 700);
    assert!(end_text.italic);
    assert_eq!(end_text.align, TextAlign::Right);
    assert!((end.transform.x + end.transform.width - 105.0).abs() < 1.0e-3);
    assert!((end.transform.y + 20.0 - 43.0).abs() < 1.0e-3);
    match &end.fills[0].kind {
        PaintKind::Solid(color) => assert!(color.b > 0.99 && color.r < 0.01),
        other => panic!("expected blue fill: {other:?}"),
    }

    let middle = find_named(&document, "middle");
    let middle_text = middle.text.as_deref().unwrap();
    assert_eq!(middle_text.align, TextAlign::Center);
    assert!((middle.transform.x + middle.transform.width * 0.5 - 100.0).abs() < 1.0e-3);

    let top = find_named(&document, "top");
    let top_transform = &top.transform;
    assert!(top_transform.y > middle.transform.y);
    let baseline_top = top_transform.y;
    assert!((baseline_top - 100.0).abs() < 1.0e-3);

    let runs = find_named(&document, "runs");
    let runs_text = runs.text.as_deref().unwrap();
    assert_eq!(runs_text.content.as_ref(), "Hello bold world");
    assert_eq!(runs_text.runs.len(), 1);
    let run = &runs_text.runs[0];
    assert_eq!(runs_text.content.get(run.start..run.end), Some("bold"));
    assert_eq!(run.font_weight, Some(700));
    match run.color {
        Some(color) => assert!(color.r > 0.99 && color.g < 0.01),
        None => panic!("expected run color"),
    }

    let exported = export_svg(&document, &SvgExportOptions::default()).unwrap();
    assert!(exported.contains("font-weight=\"700\""));
    assert!(exported.contains("text-anchor=\"end\""));
    let roundtrip = read_document(exported.as_bytes()).unwrap();
    roundtrip.validate().unwrap();
    let re_payload = roundtrip
        .nodes()
        .filter_map(|node| node.text.as_deref())
        .find(|payload| payload.content.as_ref() == "Hello bold world")
        .expect("runs text roundtrips");
    assert_eq!(re_payload.content.as_ref(), "Hello bold world");
    assert!(!re_payload.runs.is_empty());
}

#[test]
fn import_patterns_approximate_solid_and_image_tiles() {
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
  <defs>
    <pattern id="dots" patternUnits="userSpaceOnUse" width="10" height="10">
      <rect x="0" y="0" width="5" height="5" fill="#00ff00"/>
    </pattern>
    <pattern id="tiles" patternUnits="userSpaceOnUse" width="8" height="8">
      <image href="{TINY_PNG_DATA_URL}" width="8" height="8"/>
    </pattern>
  </defs>
  <rect id="solid-pattern" x="0" y="0" width="30" height="30" fill="url(#dots)"/>
  <rect id="image-pattern" x="40" y="0" width="30" height="30" fill="url(#tiles)"/>
</svg>"##
    );
    let document = read_document(svg.as_bytes()).unwrap();
    document.validate().unwrap();
    match &find_named(&document, "solid-pattern").fills[0].kind {
        PaintKind::Solid(color) => assert!(color.g > 0.99 && color.r < 0.01),
        other => panic!("expected approximate solid pattern, got {other:?}"),
    }
    match &find_named(&document, "image-pattern").fills[0].kind {
        PaintKind::Image(image) => {
            assert_eq!(image.image_ref.as_str(), TINY_PNG_DATA_URL);
            assert_eq!(image.scale_mode, open_pencil_graph::ImageScaleMode::Tile);
        }
        other => panic!("expected image tile pattern, got {other:?}"),
    }
    let exported = export_svg(&document, &SvgExportOptions::default()).unwrap();
    assert!(exported.contains("<pattern"));
    render_svg(&exported);
}

#[test]
fn import_css_rejects_unsafe_sheets() {
    let import = r#"<svg xmlns="http://www.w3.org/2000/svg"><style>@import url(http://example.com/x.css);</style><rect width="1" height="1"/></svg>"#;
    assert!(matches!(
        read_document(import.as_bytes()),
        Err(IoError::UnsafeSvg(_))
    ));
    let external = r#"<svg xmlns="http://www.w3.org/2000/svg"><style>.a { fill: url(http://example.com/x); }</style><rect class="a" width="1" height="1"/></svg>"#;
    assert!(matches!(
        read_document(external.as_bytes()),
        Err(IoError::UnsafeSvg(_))
    ));
    let script = r#"<svg xmlns="http://www.w3.org/2000/svg"><style>.a { fill: javascript:alert(1); }</style><rect class="a" width="1" height="1"/></svg>"#;
    assert!(matches!(
        read_document(script.as_bytes()),
        Err(IoError::UnsafeSvg(_))
    ));
}
