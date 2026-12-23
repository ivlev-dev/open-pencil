#![cfg(test)]

use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use miniz_oxide::deflate::{compress_to_vec, compress_to_vec_zlib};
use open_pencil_graph::{
    Color, DataValue, Document, Node, NodeKind, Paint, PaintKind, Stroke, TextAlign, TextPayload,
    TextWrap, Transform,
};
use open_pencil_io::{
    DocumentFormat, IoError, IoLimits, IoRegistry, from_drawio_bytes, read_document,
    read_document_with_format, read_drawio_bytes, read_drawio_bytes_with_limits, write_document_as,
    write_drawio_bytes, write_drawio_bytes_with_limits,
};

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../packages/core/tests/io/formats/drawio")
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

fn solid_color(paint: &Paint) -> Color {
    match paint.kind {
        PaintKind::Solid(color) => color,
        ref other => panic!("expected a solid paint, got {other:?}"),
    }
}

fn assert_color(actual: Color, expected: Color) {
    assert!((actual.r - expected.r).abs() < 1.0e-4);
    assert!((actual.g - expected.g).abs() < 1.0e-4);
    assert!((actual.b - expected.b).abs() < 1.0e-4);
    assert!((actual.a - expected.a).abs() < 1.0e-4);
}

fn type_has_bytes(value: &str) -> Vec<u8> {
    value.as_bytes().to_vec()
}

fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            )
        {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn compressed_diagram(model: &str) -> String {
    let encoded = percent_encode(model);
    let deflated = compress_to_vec(encoded.as_bytes(), 9);
    STANDARD.encode(deflated)
}

fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + data.len());
    out.extend_from_slice(&u32::try_from(data.len()).expect("chunk fits").to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&[0, 0, 0, 0]);
    out
}

fn png_with_chunks(chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::from(b"\x89PNG\r\n\x1a\n".as_slice());
    out.extend_from_slice(&png_chunk(
        b"IHDR",
        &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0],
    ));
    for (kind, data) in chunks {
        out.extend_from_slice(&png_chunk(kind, data));
    }
    out.extend_from_slice(&png_chunk(b"IEND", &[]));
    out
}

fn png_text(keyword: &str, text: &str) -> Vec<u8> {
    let mut data = type_has_bytes(keyword);
    data.push(0);
    data.extend_from_slice(&type_has_bytes(text));
    png_with_chunks(&[(b"tEXt", data)])
}

fn escaped_xml_attr(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn page_xml(name: &str, model: &str) -> String {
    format!("<diagram id=\"{name}\" name=\"{name}\">{model}</diagram>")
}

const LAYERED_MODEL: &str = r#"<mxGraphModel grid="1" gridSize="10"><root>
<mxCell id="0"/><mxCell id="1" parent="0"/>
<mxCell id="notes" value="Notes" style="locked=1;" parent="0" visible="0"/>
<mxCell id="grp" value="Group" style="group;" vertex="1" parent="1">
  <mxGeometry x="100" y="100" width="200" height="150" as="geometry"/>
</mxCell>
<mxCell id="child" value="Child" style="rounded=1;whiteSpace=wrap;html=1;fillColor=#dae8fc;strokeColor=#6c8ebf;" vertex="1" parent="grp">
  <mxGeometry x="10" y="20" width="50" height="30" as="geometry"/>
</mxCell>
<UserObject label="&lt;b&gt;Bold&lt;/b&gt;" tooltip="Tip" link="https://example.com" id="wrapped">
  <mxCell style="ellipse;whiteSpace=wrap;html=1;" vertex="1" parent="notes">
    <mxGeometry x="20" y="30" width="80" height="40" as="geometry"/>
  </mxCell>
</UserObject>
<mxCell id="edge" value="go" style="edgeStyle=orthogonalEdgeStyle;dashed=1;html=1;" edge="1" parent="1" source="child" target="wrapped">
  <mxGeometry relative="1" as="geometry"><Array as="points"><mxPoint x="180" y="130"/></Array></mxGeometry>
</mxCell>
<mxCell id="elabel" value="next" style="edgeLabel;html=1;" vertex="1" parent="edge">
  <mxGeometry x="-0.4" y="3" relative="1" as="geometry"><mxPoint x="5" y="-7" as="offset"/></mxGeometry>
</mxCell>
</root></mxGraphModel>"#;

#[test]
fn reads_order_flow_fixture() {
    let bytes = fixture("order-flow.drawio");
    assert_eq!(DocumentFormat::detect(&bytes), DocumentFormat::Drawio);
    let explicit =
        read_document_with_format(&bytes, DocumentFormat::Drawio).expect("explicit read");
    let automatic = read_document(&bytes).expect("automatic read");
    let direct = read_drawio_bytes(&bytes).expect("direct read");
    let alias = from_drawio_bytes(&bytes).expect("alias read");
    explicit.validate().expect("document validates");
    assert_eq!(explicit.pages().len(), 1);
    let page = explicit.default_page().expect("page");
    assert_eq!(explicit.get(page).expect("page node").name, "Order flow");
    assert_eq!(explicit.snapshot(), automatic.snapshot());
    assert_eq!(explicit.snapshot(), direct.snapshot());
    assert_eq!(explicit.snapshot(), alias.snapshot());

    let start = node_by_name(&explicit, "Order placed");
    assert_eq!(start.kind, NodeKind::Ellipse);
    assert!((start.transform.x - 40.0).abs() < 1.0e-3);
    assert!((start.transform.y - 40.0).abs() < 1.0e-3);
    assert!((start.transform.width - 140.0).abs() < 1.0e-3);
    assert!((start.transform.height - 70.0).abs() < 1.0e-3);
    assert_color(
        solid_color(&start.fills[0]),
        Color::from_rgb8(0xd5, 0xe8, 0xd4),
    );
    assert_color(
        solid_color(&start.strokes[0].paint),
        Color::from_rgb8(0x82, 0xb3, 0x66),
    );

    let ship = node_by_name(&explicit, "Ship order");
    assert_eq!(ship.kind, NodeKind::Rectangle);
    assert!((ship.transform.x - 460.0).abs() < 1.0e-3);
    assert!((ship.transform.y - 45.0).abs() < 1.0e-3);
    assert_color(
        solid_color(&ship.fills[0]),
        Color::from_rgb8(0xda, 0xe8, 0xfc),
    );
    assert_color(
        solid_color(&ship.strokes[0].paint),
        Color::from_rgb8(0x6c, 0x8e, 0xbf),
    );

    let decision = node_by_name(&explicit, "In stock?");
    assert_eq!(decision.kind, NodeKind::ShapeWithText);
    assert_eq!(
        decision.text.as_deref().expect("text").content.as_ref(),
        "In stock?"
    );
    assert_color(
        solid_color(&decision.fills[0]),
        Color::from_rgb8(0xff, 0xf2, 0xcc),
    );

    let note = node_by_name(&explicit, "Checked nightly");
    assert_eq!(note.kind, NodeKind::Text);
    let note_text = note.text.as_deref().expect("text");
    assert_eq!(note_text.content.as_ref(), "Checked nightly");
    assert!(note_text.italic);
    assert_eq!(note_text.align, TextAlign::Left);
    assert_color(
        solid_color(&note.fills[0]),
        Color::from_rgb8(0x66, 0x66, 0x66),
    );

    let labels: Vec<&str> = explicit
        .nodes()
        .filter(|node| node.kind == NodeKind::Text)
        .filter_map(|node| node.text.as_deref())
        .map(|text| text.content.as_ref())
        .collect();
    assert!(labels.contains(&"Order placed"));
    assert!(labels.contains(&"Ship order"));

    let connectors: Vec<&Node> = explicit
        .nodes()
        .filter(|node| node.kind == NodeKind::Connector)
        .collect();
    assert_eq!(connectors.len(), 5);
    let yes = connectors
        .iter()
        .find(|node| node.name.as_str() == "yes")
        .expect("edge with label");
    let edge_data = match yes.plugin_data.get("drawio.edge") {
        Some(DataValue::Object(map)) => map,
        optional => panic!("expected edge metadata, got {optional:?}"),
    };
    assert!(
        matches!(edge_data.get("source"), Some(DataValue::String(value)) if value.as_str() == "check")
    );
    assert!(
        matches!(edge_data.get("target"), Some(DataValue::String(value)) if value.as_str() == "ship")
    );
    assert!(
        matches!(edge_data.get("value"), Some(DataValue::String(value)) if value.as_str() == "yes")
    );

    let dashed = connectors
        .iter()
        .find(|node| {
            matches!(
                node.plugin_data.get("drawio.edge"),
                Some(DataValue::Object(map))
                    if matches!(map.get("source"), Some(DataValue::String(value)) if value.as_str() == "check")
                        && matches!(map.get("target"), Some(DataValue::String(value)) if value.as_str() == "db")
            )
        })
        .expect("dashed edge");
    assert!(!dashed.strokes[0].dash_pattern.is_empty());
    let red = connectors
        .iter()
        .find(|node| {
            node.strokes
                .first()
                .is_some_and(|stroke| solid_color(&stroke.paint).r > 0.6)
        })
        .expect("colored edge");
    assert_color(
        solid_color(&red.strokes[0].paint),
        Color::from_rgb8(0xb8, 0x54, 0x50),
    );

    let rotated = read_drawio_bytes(
        br#"<mxGraphModel><root><mxCell id="0"/><mxCell id="1" parent="0"/><mxCell id="r" value="Rot" style="rounded=1;rotation=30;fillColor=#123456;" vertex="1" parent="1"><mxGeometry x="10" y="20" width="100" height="50" as="geometry"/></mxCell></root></mxGraphModel>"#,
    )
    .expect("rotated shape reads");
    let shape = node_by_name(&rotated, "Rot");
    assert!((shape.transform.rotation - 30.0).abs() < 1.0e-3);
    assert!(shape.corner_radius.top_left > 0.0);
    assert_color(
        solid_color(&shape.fills[0]),
        Color::from_rgb8(0x12, 0x34, 0x56),
    );
}

#[test]
fn reads_layers_groups_wrappers_and_compressed_pages() {
    let packed_model = r#"<mxGraphModel><root><mxCell id="0"/><mxCell id="1" parent="0"/><mxCell id="packed" value="Packed shape" style="rounded=1;" vertex="1" parent="1"><mxGeometry x="5" y="6" width="70" height="40" as="geometry"/></mxCell></root></mxGraphModel>"#;
    let packed = compressed_diagram(packed_model);
    let xml = format!(
        "<mxfile host=\"drawio\">{}{}<diagram id=\"packed-page\" name=\"Packed\">{packed}</diagram></mxfile>",
        page_xml("Main", LAYERED_MODEL),
        ""
    );
    let document = read_drawio_bytes(xml.as_bytes()).expect("layered document reads");
    document.validate().expect("valid");
    assert_eq!(document.pages().len(), 2);
    let page = document.default_page().expect("page");
    assert_eq!(document.get(page).expect("node").name, "Main");
    let pages = document.pages();
    let second = document.get(pages[1]).expect("second page");
    assert_eq!(second.name, "Packed");
    let packed_shape = node_by_name(&document, "Packed shape");
    assert_eq!(packed_shape.kind, NodeKind::Rectangle);

    let layer_one = node_by_name(&document, "Layer 1");
    assert_eq!(layer_one.kind, NodeKind::Group);
    let notes = node_by_name(&document, "Notes");
    assert_eq!(notes.kind, NodeKind::Group);
    assert!(!notes.visible);
    assert!(notes.locked);

    let group = node_by_name(&document, "Group");
    assert_eq!(group.kind, NodeKind::Group);
    assert_eq!(group.parent, Some(layer_one.id));
    assert!((group.transform.x - 100.0).abs() < 1.0e-3);
    let child = node_by_name(&document, "Child");
    assert_eq!(child.kind, NodeKind::Rectangle);
    assert_eq!(child.parent, Some(group.id));
    assert!((child.transform.x - 10.0).abs() < 1.0e-3);
    assert!((child.transform.y - 20.0).abs() < 1.0e-3);
    assert_eq!(
        child
            .parent
            .and_then(|id| document.get(id))
            .map(|node| node.name.as_str()),
        Some("Group")
    );

    let wrapped = node_by_name(&document, "Bold");
    assert_eq!(wrapped.kind, NodeKind::Ellipse);
    assert_eq!(wrapped.parent, Some(notes.id));
    let attributes = match wrapped.plugin_data.get("drawio.attributes") {
        Some(DataValue::Object(map)) => map,
        optional => panic!("expected attributes, got {optional:?}"),
    };
    assert!(
        matches!(attributes.get("tooltip"), Some(DataValue::String(value)) if value.as_str() == "Tip")
    );
    let bold_labels: Vec<&Node> = document
        .nodes()
        .filter(|node| node.kind == NodeKind::Text)
        .filter(|node| {
            node.text
                .as_deref()
                .is_some_and(|text| text.content.as_ref() == "Bold")
        })
        .collect();
    assert!(!bold_labels.is_empty());

    let edge = node_by_name(&document, "go");
    assert_eq!(edge.kind, NodeKind::Connector);
    assert!(!edge.strokes[0].dash_pattern.is_empty());
    assert!(matches!(
        edge.plugin_data.get("drawio.edge"),
        Some(DataValue::Object(map))
            if matches!(map.get("source"), Some(DataValue::String(value)) if value.as_str() == "child")
                && matches!(map.get("target"), Some(DataValue::String(value)) if value.as_str() == "wrapped")
    ));
    let edge_label = node_by_name(&document, "next");
    assert_eq!(edge_label.kind, NodeKind::Text);
    assert!(matches!(
        edge_label.plugin_data.get("drawio.edge_label_of"),
        Some(DataValue::String(value)) if value.as_str() == "edge"
    ));
}

#[test]
fn reads_embedded_png_and_svg_exports() {
    let xml = format!(
        "<mxfile>{}</mxfile>",
        page_xml(
            "Embedded",
            "<mxGraphModel><root><mxCell id=\"0\"/><mxCell id=\"1\" parent=\"0\"/><mxCell id=\"a\" value=\"A\" style=\"rounded=1;\" vertex=\"1\" parent=\"1\"><mxGeometry x=\"1\" y=\"2\" width=\"30\" height=\"40\" as=\"geometry\"/></mxCell></root></mxGraphModel>"
        )
    );
    let encoded = percent_encode(&xml);

    let png = png_text("mxfile", &encoded);
    assert_eq!(DocumentFormat::detect(&png), DocumentFormat::Drawio);
    assert_eq!(
        DocumentFormat::from_path(Path::new("diagrams/flow.drawio.png")),
        Some(DocumentFormat::Drawio)
    );
    let embedded = read_drawio_bytes(&png).expect("PNG text diagram reads");
    assert_eq!(embedded.pages().len(), 1);
    assert_eq!(
        embedded
            .get(embedded.default_page().expect("page"))
            .expect("node")
            .name,
        "Embedded"
    );
    assert_eq!(node_by_name(&embedded, "A").kind, NodeKind::Rectangle);

    let other = png_text("Software", "paint.net");
    assert_eq!(DocumentFormat::detect(&other), DocumentFormat::Unknown);
    assert!(matches!(
        read_drawio_bytes(&other),
        Err(IoError::InvalidDrawio("PNG holds no draw.io diagram"))
    ));

    let mut ztxt_data = type_has_bytes("mxfile");
    ztxt_data.extend_from_slice(&[0, 0]);
    ztxt_data.extend_from_slice(&compress_to_vec_zlib(encoded.as_bytes(), 9));
    let ztxt = png_with_chunks(&[(b"zTXt", ztxt_data)]);
    assert_eq!(
        read_drawio_bytes(&ztxt)
            .expect("zTXt diagram reads")
            .pages()
            .len(),
        1
    );

    let mut itxt_plain = type_has_bytes("mxfile");
    itxt_plain.extend_from_slice(&[0, 0, 0, 0, 0]);
    itxt_plain.extend_from_slice(encoded.as_bytes());
    let itxt = png_with_chunks(&[(b"iTXt", itxt_plain)]);
    assert_eq!(
        read_drawio_bytes(&itxt)
            .expect("plain iTXt diagram reads")
            .pages()
            .len(),
        1
    );
    let mut itxt_packed = type_has_bytes("mxfile");
    itxt_packed.extend_from_slice(&[0, 1, 0, 0, 0]);
    itxt_packed.extend_from_slice(&compress_to_vec_zlib(encoded.as_bytes(), 9));
    let packed = png_with_chunks(&[(b"iTXt", itxt_packed)]);
    assert_eq!(
        read_drawio_bytes(&packed)
            .expect("compressed iTXt diagram reads")
            .pages()
            .len(),
        1
    );

    let cut = png_with_chunks(&[(b"tEXt", {
        let mut data = type_has_bytes("mxfile");
        data.push(0);
        data.extend_from_slice(encoded.as_bytes());
        data
    })]);
    let truncated = &cut[..cut.len().saturating_sub(20)];
    assert!(matches!(
        read_drawio_bytes(truncated),
        Err(IoError::InvalidDrawio(_))
    ));

    let content = escaped_xml_attr(&xml);
    let svg = format!(
        "<?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\" content=\"{content}\"><rect/></svg>"
    );
    assert_eq!(
        DocumentFormat::detect(svg.as_bytes()),
        DocumentFormat::Drawio
    );
    assert_eq!(
        DocumentFormat::from_path(Path::new("flow.drawio.svg")),
        Some(DocumentFormat::Drawio)
    );
    let vector = read_drawio_bytes(svg.as_bytes()).expect("SVG diagram reads");
    assert_eq!(
        vector
            .get(vector.default_page().expect("page"))
            .expect("node")
            .name,
        "Embedded"
    );
    let plain_svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\"><rect/></svg>";
    assert_eq!(DocumentFormat::detect(plain_svg), DocumentFormat::Svg);
    assert!(matches!(
        read_drawio_bytes(plain_svg),
        Err(IoError::InvalidDrawio("SVG holds no draw.io diagram"))
    ));
}

#[test]
fn writes_valid_mxfile_and_round_trips() {
    let bytes = fixture("order-flow.drawio");
    let document = read_drawio_bytes(&bytes).expect("fixture reads");
    let written = write_drawio_bytes(&document).expect("document writes");
    let text = String::from_utf8(written.clone()).expect("UTF-8");
    assert!(text.starts_with("<mxfile host=\"OpenPencil\">"));
    assert!(text.contains("<diagram id=\"flow\" name=\"Order flow\">"));
    assert!(text.contains("<mxCell id=\"0\"/>"));
    assert!(text.contains("<mxCell id=\"1\" parent=\"0\"/>"));
    assert!(text.contains("fillColor=#d5e8d4"));
    assert!(text.contains("source=\"start\""));
    assert!(text.contains("target=\"check\""));
    assert!(text.contains("shape=cylinder3"));
    assert!(text.contains("edgeStyle=orthogonalEdgeStyle"));

    let reread = read_drawio_bytes(&written).expect("written document reads");
    reread.validate().expect("reread validates");
    assert_eq!(reread.pages().len(), 1);
    assert_eq!(
        reread
            .get(reread.default_page().expect("page"))
            .expect("page node")
            .name,
        "Order flow"
    );
    let count = |document: &Document, kind: NodeKind| {
        document.nodes().filter(|node| node.kind == kind).count()
    };
    assert_eq!(
        count(&reread, NodeKind::Ellipse),
        count(&document, NodeKind::Ellipse)
    );
    assert_eq!(
        count(&reread, NodeKind::Rectangle),
        count(&document, NodeKind::Rectangle)
    );
    assert_eq!(
        count(&reread, NodeKind::ShapeWithText),
        count(&document, NodeKind::ShapeWithText)
    );
    assert_eq!(
        count(&reread, NodeKind::Text),
        count(&document, NodeKind::Text)
    );
    assert_eq!(
        count(&reread, NodeKind::Connector),
        count(&document, NodeKind::Connector)
    );

    let start = node_by_name(&reread, "Order placed");
    assert_eq!(start.kind, NodeKind::Ellipse);
    assert!((start.transform.x - 40.0).abs() < 1.0e-3);
    assert!((start.transform.width - 140.0).abs() < 1.0e-3);
    assert_color(
        solid_color(&start.fills[0]),
        Color::from_rgb8(0xd5, 0xe8, 0xd4),
    );
    let ship = node_by_name(&reread, "Ship order");
    assert_eq!(ship.kind, NodeKind::Rectangle);
    assert_color(
        solid_color(&ship.fills[0]),
        Color::from_rgb8(0xda, 0xe8, 0xfc),
    );
    let connectors = reread
        .nodes()
        .filter(|node| node.kind == NodeKind::Connector)
        .count();
    assert_eq!(connectors, 5);
    let yes = reread
        .nodes()
        .find(|node| node.kind == NodeKind::Connector && node.name.as_str() == "yes")
        .expect("yes edge");
    assert!(matches!(
        yes.plugin_data.get("drawio.edge"),
        Some(DataValue::Object(map))
            if matches!(map.get("source"), Some(DataValue::String(value)) if value.as_str() == "check")
                && matches!(map.get("target"), Some(DataValue::String(value)) if value.as_str() == "ship")
    ));
    let red = reread
        .nodes()
        .filter(|node| node.kind == NodeKind::Connector)
        .find(|node| {
            node.strokes
                .first()
                .is_some_and(|stroke| solid_color(&stroke.paint).r > 0.6)
        })
        .expect("red edge");
    assert_color(
        solid_color(&red.strokes[0].paint),
        Color::from_rgb8(0xb8, 0x54, 0x50),
    );

    let via_format = write_document_as(&document, DocumentFormat::Drawio).expect("format write");
    assert_eq!(via_format, written);
    let registry = IoRegistry::new();
    let via_registry = registry
        .write_document_as(&document, DocumentFormat::Drawio)
        .expect("registry write");
    assert_eq!(via_registry, written);
    let via_path = registry
        .read_path_bytes(Path::new("flow.drawio"), &written)
        .expect("path read");
    assert_eq!(via_path.pages().len(), 1);
    let via_reader = registry
        .read_reader(std::io::Cursor::new(&written), None)
        .expect("reader detect");
    assert_eq!(via_reader.pages().len(), 1);
    assert!(DocumentFormat::Drawio.is_supported());
    assert_eq!(
        DocumentFormat::from_extension(".dio"),
        Some(DocumentFormat::Drawio)
    );
    assert_eq!(
        DocumentFormat::from_extension("drawio"),
        Some(DocumentFormat::Drawio)
    );
    assert_eq!(
        DocumentFormat::from_path(Path::new("a/b/flow.dio")),
        Some(DocumentFormat::Drawio)
    );

    let layered = read_drawio_bytes(
        format!("<mxfile>{}</mxfile>", page_xml("Main", LAYERED_MODEL)).as_bytes(),
    )
    .expect("layered reads");
    let layered_written = write_drawio_bytes(&layered).expect("layered writes");
    let layered_reread = read_drawio_bytes(&layered_written).expect("layered rereads");
    assert_eq!(layered_reread.pages().len(), 1);
    let notes = node_by_name(&layered_reread, "Notes");
    assert_eq!(notes.kind, NodeKind::Group);
    assert!(!notes.visible);
    assert!(notes.locked);
    let group = node_by_name(&layered_reread, "Group");
    let child = node_by_name(&layered_reread, "Child");
    assert_eq!(child.parent, Some(group.id));
    let edge = node_by_name(&layered_reread, "go");
    assert_eq!(edge.kind, NodeKind::Connector);
    let edge_label = node_by_name(&layered_reread, "next");
    assert_eq!(edge_label.kind, NodeKind::Text);
    assert!(matches!(
        edge_label.plugin_data.get("drawio.edge_label_of"),
        Some(DataValue::String(value)) if value.as_str() == "edge"
    ));

    let mut fresh = Document::new_named(open_pencil_graph::DocumentKind::Design, "Fresh");
    let (page_id, _) = fresh.create_page("Canvas").expect("page creates");
    assert_eq!(fresh.pages()[1], page_id);
    let mut tx = fresh.transaction();
    let rect = tx
        .create_node(Some(page_id), NodeKind::Rectangle, "Box")
        .expect("rect");
    tx.set_transform(rect, Transform::new(10.0, 20.0, 100.0, 50.0))
        .expect("transform");
    tx.set_fills(rect, vec![Paint::solid(Color::from_rgb8(0xff, 0x00, 0x00))])
        .expect("fills");
    tx.set_strokes(
        rect,
        vec![Stroke::solid(Color::from_rgb8(0x00, 0x00, 0xff), 2.0)],
    )
    .expect("strokes");
    let ellipse = tx
        .create_node(Some(page_id), NodeKind::Ellipse, "Blob")
        .expect("ellipse");
    tx.set_transform(ellipse, Transform::new(150.0, 20.0, 80.0, 60.0))
        .expect("transform");
    let text = tx
        .create_node(Some(page_id), NodeKind::Text, "Greeting")
        .expect("text");
    tx.set_transform(text, Transform::new(10.0, 100.0, 200.0, 40.0))
        .expect("transform");
    tx.set_fills(text, vec![Paint::solid(Color::from_rgb8(0x11, 0x22, 0x33))])
        .expect("fills");
    tx.set_text(
        text,
        TextPayload {
            content: "Hello\nWorld".into(),
            font_family: "Mono".into(),
            font_size: 20.0,
            font_weight: 700,
            italic: true,
            wrap: TextWrap::Word,
            ..TextPayload::default()
        },
    )
    .expect("text payload");
    let connector = tx
        .create_node(Some(page_id), NodeKind::Connector, "Flow")
        .expect("connector");
    tx.set_transform(connector, Transform::new(0.0, 0.0, 0.0, 0.0))
        .expect("transform");
    tx.set_strokes(
        connector,
        vec![Stroke::solid(Color::from_rgb8(0x22, 0x22, 0x22), 3.0)],
    )
    .expect("strokes");
    tx.commit().expect("commit");
    let fresh_bytes = write_drawio_bytes(&fresh).expect("fresh writes");
    let fresh_text = String::from_utf8(fresh_bytes.clone()).expect("UTF-8");
    assert!(fresh_text.contains("<diagram id=\"page-2\" name=\"Canvas\">"));
    assert!(fresh_text.contains("fillColor=#ff0000"));
    assert!(fresh_text.contains("strokeColor=#0000ff"));
    assert!(fresh_text.contains("fontSize=20"));
    assert!(fresh_text.contains("fontFamily=Mono"));
    assert!(fresh_text.contains("fontStyle=3"));
    let fresh_reread = read_drawio_bytes(&fresh_bytes).expect("fresh rereads");
    fresh_reread.validate().expect("fresh reread validates");
    assert_eq!(fresh_reread.pages().len(), 2);
    let box_shape = node_by_name(&fresh_reread, "Box");
    assert_eq!(box_shape.kind, NodeKind::Rectangle);
    assert!((box_shape.transform.x - 10.0).abs() < 1.0e-3);
    assert!((box_shape.transform.width - 100.0).abs() < 1.0e-3);
    assert_color(
        solid_color(&box_shape.fills[0]),
        Color::from_rgb8(0xff, 0x00, 0x00),
    );
    assert_eq!(node_by_name(&fresh_reread, "Blob").kind, NodeKind::Ellipse);
    let greeting = node_by_name(&fresh_reread, "Hello");
    assert_eq!(greeting.kind, NodeKind::Text);
    let payload = greeting.text.as_deref().expect("text");
    assert_eq!(payload.content.as_ref(), "Hello\nWorld");
    assert_eq!(payload.font_family, "Mono");
    assert_eq!(payload.font_size, 20.0);
    assert_eq!(payload.font_weight, 700);
    assert!(payload.italic);
    assert_eq!(
        fresh_reread
            .nodes()
            .filter(|node| node.kind == NodeKind::Connector)
            .count(),
        1
    );
    let limits = IoLimits {
        max_output_bytes: 16,
        ..IoLimits::default()
    };
    assert!(matches!(
        write_drawio_bytes_with_limits(&document, &limits),
        Err(IoError::OutputTooLarge { .. })
    ));
}

#[test]
fn reports_invalid_inputs_and_limits() {
    let bytes = fixture("order-flow.drawio");
    assert!(matches!(read_drawio_bytes(&[]), Err(IoError::EmptyInput)));
    assert!(matches!(
        read_drawio_bytes(b"not xml"),
        Err(IoError::InvalidDrawio(_))
    ));
    assert!(matches!(
        read_drawio_bytes(b"<svg/>"),
        Err(IoError::InvalidDrawio(_))
    ));
    assert!(matches!(
        read_drawio_bytes(b"<mxfile/>"),
        Err(IoError::InvalidDrawio(_))
    ));
    assert!(matches!(
        read_drawio_bytes(b"<!DOCTYPE foo [<!ENTITY x \"y\">]><mxfile/>"),
        Err(IoError::InvalidDrawio(_))
    ));
    assert!(matches!(
        read_document_with_format(b"plain", DocumentFormat::Drawio),
        Err(IoError::InvalidDrawio(_))
    ));
    assert!(matches!(
        read_drawio_bytes(
            b"<mxfile><diagram id=\"p\" name=\"P\"><mxGraphModel><root><mxCell id=\"0\"/><mxCell id=\"1\" parent=\"0\"/><mxCell id=\"dup\" vertex=\"1\" parent=\"1\"/><mxCell id=\"dup\" vertex=\"1\" parent=\"1\"/></root></mxGraphModel></diagram></mxfile>"
        ),
        Err(IoError::InvalidDrawio("duplicate cell id"))
    ));
    assert!(matches!(
        read_drawio_bytes(
            b"<mxfile><diagram id=\"p\" name=\"P\"><mxGraphModel><root><mxCell id=\"0\"/><mxCell id=\"1\" parent=\"0\"/><mxCell id=\"a\" vertex=\"1\" parent=\"b\"/><mxCell id=\"b\" vertex=\"1\" parent=\"a\"/></root></mxGraphModel></diagram></mxfile>"
        ),
        Err(IoError::InvalidDrawio("cyclic cell hierarchy"))
    ));
    assert!(matches!(
        read_drawio_bytes(
            b"<mxfile><diagram id=\"p\" name=\"P\">!!!not-base64!!!</diagram></mxfile>"
        ),
        Err(IoError::InvalidDrawio("malformed compressed diagram"))
    ));

    let pages = IoLimits {
        max_pages: 0,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_drawio_bytes_with_limits(&bytes, &pages),
        Err(IoError::LimitExceeded { kind: "pages", .. })
    ));
    let nodes = IoLimits {
        max_nodes: 2,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_drawio_bytes_with_limits(&bytes, &nodes),
        Err(IoError::LimitExceeded { kind: "nodes", .. })
    ));
    let strings = IoLimits {
        max_string_bytes: 4,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_drawio_bytes_with_limits(&bytes, &strings),
        Err(IoError::LimitExceeded {
            kind: "string bytes",
            ..
        })
    ));
    let styles = IoLimits {
        max_style_entries: 1,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_drawio_bytes_with_limits(&bytes, &styles),
        Err(IoError::LimitExceeded {
            kind: "style entries",
            ..
        })
    ));
    let layered = format!("<mxfile>{}</mxfile>", page_xml("Main", LAYERED_MODEL));
    let depth = IoLimits {
        max_depth: 1,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_drawio_bytes_with_limits(layered.as_bytes(), &depth),
        Err(IoError::LimitExceeded { kind: "depth", .. })
    ));
    let compressed = format!(
        "<mxfile><diagram id=\"p\" name=\"Packed\">{}</diagram></mxfile>",
        compressed_diagram(
            "<mxGraphModel><root><mxCell id=\"0\"/><mxCell id=\"1\" parent=\"0\"/></root></mxGraphModel>"
        )
    );
    let inflate = IoLimits {
        max_message_bytes: 16,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_drawio_bytes_with_limits(compressed.as_bytes(), &inflate),
        Err(IoError::LimitExceeded {
            kind: "inflated bytes",
            ..
        })
    ));
    let input = IoLimits {
        max_input_bytes: 8,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_drawio_bytes_with_limits(&bytes, &input),
        Err(IoError::InputTooLarge { .. })
    ));

    let sanitized = read_drawio_bytes(
        b"<mxGraphModel><root><mxCell id=\"0\"/><mxCell id=\"1\" parent=\"0\"/><mxCell id=\"weird\" value=\"Weird\" style=\"rounded=1;rotation=NaN;fillColor=#zzz;strokeWidth=-2;\" vertex=\"1\" parent=\"1\"><mxGeometry x=\"nan\" y=\"inf\" width=\"-5\" height=\"abc\" as=\"geometry\"/></mxCell></root></mxGraphModel>",
    )
    .expect("invalid numbers are sanitized");
    sanitized.validate().expect("sanitized validates");
    let weird = node_by_name(&sanitized, "Weird");
    assert!(weird.transform.x.is_finite());
    assert!(weird.transform.y.is_finite());
    assert!(weird.transform.width >= 0.0);
    assert!(weird.transform.height >= 0.0);
    assert!(weird.transform.rotation.is_finite());
}
