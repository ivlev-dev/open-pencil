#![cfg(test)]

use std::path::Path;

use open_pencil_graph::{Color, DataValue, Document, Node, NodeKind, Paint, PaintKind, Rect};
use open_pencil_io::{
    DocumentFormat, IoError, IoLimits, IoRegistry, from_mermaid_text, mermaid_to_document,
    read_document, read_document_with_format, read_mermaid_bytes, read_mermaid_bytes_with_limits,
};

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

fn plugin_str<'a>(node: &'a Node, key: &str) -> Option<&'a str> {
    match node.plugin_data.get(key) {
        Some(DataValue::String(value)) => Some(value.as_str()),
        _ => None,
    }
}

fn edge_field<'a>(node: &'a Node, key: &str) -> Option<&'a DataValue> {
    match node.plugin_data.get("mermaid.edge") {
        Some(DataValue::Object(map)) => map.get(key),
        _ => None,
    }
}

fn edge_str<'a>(node: &'a Node, key: &str) -> Option<&'a str> {
    match edge_field(node, key) {
        Some(DataValue::String(value)) => Some(value.as_str()),
        _ => None,
    }
}

fn text_contents(document: &Document) -> Vec<String> {
    document
        .nodes()
        .filter(|node| node.kind == NodeKind::Text)
        .filter_map(|node| node.text.as_deref())
        .map(|text| text.content.to_string())
        .collect()
}

fn connectors(document: &Document) -> Vec<&Node> {
    document
        .nodes()
        .filter(|node| node.kind == NodeKind::Connector)
        .collect()
}

fn absolute_box(document: &Document, id: open_pencil_graph::NodeId) -> Rect {
    let transform = document.absolute_transform(id).expect("transform exists");
    Rect::new(transform.x, transform.y, transform.width, transform.height)
}

fn contained(outer: Rect, inner: Rect) -> bool {
    inner.x >= outer.x - 0.5
        && inner.y >= outer.y - 0.5
        && inner.x + inner.width <= outer.x + outer.width + 0.5
        && inner.y + inner.height <= outer.y + outer.height + 0.5
}

const CHECKOUT: &str = r#"---
title: Checkout
---
%%{init: {"flowchart": {"curve": "basis"}}}%%
flowchart TD
  %% a comment
  A[Start] --> B{Cart empty?}
  B -- Yes --> C(Suggest items)
  B -->|No| D[(Orders)]
  C -.-> A
  C ==> D
  D ~~~ A
"#;

#[test]
fn reads_simple_flowchart_and_formats() {
    let bytes = CHECKOUT.as_bytes();
    assert_eq!(DocumentFormat::detect(bytes), DocumentFormat::Mermaid);
    assert_eq!(
        DocumentFormat::from_path(Path::new("flow.mmd")),
        Some(DocumentFormat::Mermaid)
    );
    assert_eq!(
        DocumentFormat::from_path(Path::new("nested/flow.mermaid")),
        Some(DocumentFormat::Mermaid)
    );
    assert_eq!(
        DocumentFormat::from_extension(".MMD"),
        Some(DocumentFormat::Mermaid)
    );
    assert!(DocumentFormat::Mermaid.is_supported());

    let explicit =
        read_document_with_format(bytes, DocumentFormat::Mermaid).expect("explicit format read");
    let automatic = read_document(bytes).expect("detected read");
    let direct = read_mermaid_bytes(bytes).expect("direct read");
    let text = from_mermaid_text(CHECKOUT).expect("text read");
    let converted = mermaid_to_document(CHECKOUT).expect("to document");
    explicit.validate().expect("valid document");
    assert_eq!(explicit.snapshot(), automatic.snapshot());
    assert_eq!(explicit.snapshot(), direct.snapshot());
    assert_eq!(explicit.snapshot(), text.snapshot());
    assert_eq!(explicit.snapshot(), converted.snapshot());

    let registry = IoRegistry::new();
    let via_path = registry
        .read_path_bytes(Path::new("diagram.mmd"), bytes)
        .expect("path read");
    assert_eq!(via_path.snapshot(), explicit.snapshot());
    let via_reader = registry
        .read_reader(std::io::Cursor::new(bytes), None)
        .expect("reader read");
    assert_eq!(via_reader.snapshot(), explicit.snapshot());

    assert_eq!(explicit.pages().len(), 1);
    let page = explicit.default_page().expect("page");
    let page_node = explicit.get(page).expect("page node");
    assert_eq!(page_node.name, "Checkout");
    assert_eq!(explicit.name(), "Checkout");

    let start = node_by_name(&explicit, "Start");
    assert_eq!(start.kind, NodeKind::Rectangle);
    assert_eq!(plugin_str(start, "mermaid.role"), Some("node"));
    assert_eq!(plugin_str(start, "mermaid.shape"), Some("rect"));

    let decision = node_by_name(&explicit, "Cart empty?");
    assert_eq!(decision.kind, NodeKind::ShapeWithText);
    assert_eq!(plugin_str(decision, "mermaid.shape"), Some("diam"));
    assert_eq!(
        decision.text.as_deref().expect("label").content.as_ref(),
        "Cart empty?"
    );

    let rounded = node_by_name(&explicit, "Suggest items");
    assert_eq!(rounded.kind, NodeKind::Rectangle);
    assert!(rounded.corner_radius.top_left > 0.0);
    let orders = node_by_name(&explicit, "Orders");
    assert_eq!(plugin_str(orders, "mermaid.shape"), Some("cyl"));

    let contents = text_contents(&explicit);
    assert!(contents.contains(&"Start".to_owned()));
    assert!(contents.contains(&"Suggest items".to_owned()));
    assert!(contents.contains(&"Orders".to_owned()));
    assert!(contents.contains(&"Yes".to_owned()));
    assert!(contents.contains(&"No".to_owned()));

    let edges = connectors(&explicit);
    assert_eq!(edges.len(), 5);
    let start_to_decision = edges
        .iter()
        .find(|edge| edge_str(edge, "from") == Some("A") && edge_str(edge, "to") == Some("B"))
        .expect("A -> B");
    assert_eq!(edge_str(start_to_decision, "stroke"), Some("normal"));
    assert_eq!(edge_str(start_to_decision, "end_arrow"), Some("arrow"));
    let dotted = edges
        .iter()
        .find(|edge| edge_str(edge, "from") == Some("C") && edge_str(edge, "to") == Some("A"))
        .expect("C -> A");
    assert_eq!(edge_str(dotted, "stroke"), Some("dotted"));
    assert!(!dotted.strokes[0].dash_pattern.is_empty());
    let thick = edges
        .iter()
        .find(|edge| edge_str(edge, "from") == Some("C") && edge_str(edge, "to") == Some("D"))
        .expect("C -> D");
    assert_eq!(edge_str(thick, "stroke"), Some("thick"));
    assert!(thick.strokes[0].weight > start_to_decision.strokes[0].weight);
    assert!(
        edges
            .iter()
            .all(|edge| !(edge_str(edge, "from") == Some("D") && edge_str(edge, "to") == Some("A")))
    );
    let labeled = edges
        .iter()
        .find(|edge| edge_str(edge, "from") == Some("B") && edge_str(edge, "to") == Some("C"))
        .expect("B -> C");
    assert_eq!(edge_str(labeled, "label"), Some("Yes"));

    let start_box = absolute_box(&explicit, start.id);
    let decision_box = absolute_box(&explicit, decision.id);
    assert!(start_box.y + start_box.height < decision_box.y);

    let across = from_mermaid_text("flowchart LR\n  A --> B").expect("LR flowchart");
    let a = node_by_name(&across, "A");
    let b = node_by_name(&across, "B");
    let a_box = absolute_box(&across, a.id);
    let b_box = absolute_box(&across, b.id);
    assert!(a_box.x + a_box.width < b_box.x);
}

#[test]
fn applies_styles_and_nests_subgraphs() {
    let source = r#"---
title: Checkout
---
flowchart TD
  A[Start]:::hot --> B{Ready?}
  subgraph F [Fulfilment]
    B --> C[Ship]
    subgraph W [Warehouse]
      D[Pack] --> E[Store]
    end
  end
  classDef hot fill:#ffd6a5,stroke:#e85d04,color:#7a2e00
  classDef default fill:#eeeeee
  style C stroke:#2a9d8f,stroke-width:2px
  style F fill:#eee
  linkStyle default stroke:#999
  linkStyle 0 stroke:#ff0000
"#;
    let document = from_mermaid_text(source).expect("styled flowchart");
    document.validate().expect("valid");
    let fulfilment = node_by_name(&document, "Fulfilment");
    let warehouse = node_by_name(&document, "Warehouse");
    assert_eq!(fulfilment.kind, NodeKind::Frame);
    assert_eq!(warehouse.kind, NodeKind::Frame);
    assert_eq!(warehouse.parent, Some(fulfilment.id));
    assert_color(
        solid_color(&fulfilment.fills[0]),
        Color::from_rgb8(0xee, 0xee, 0xee),
    );

    let a = node_by_name(&document, "Start");
    let b = node_by_name(&document, "Ready?");
    let c = node_by_name(&document, "Ship");
    let d = node_by_name(&document, "Pack");
    let e = node_by_name(&document, "Store");
    assert_eq!(a.parent, document.default_page());
    assert_eq!(b.parent, Some(fulfilment.id));
    assert_eq!(c.parent, Some(fulfilment.id));
    assert_eq!(d.parent, Some(warehouse.id));
    assert_eq!(e.parent, Some(warehouse.id));
    assert_color(solid_color(&a.fills[0]), Color::from_rgb8(0xff, 0xd6, 0xa5));
    assert_color(
        solid_color(&a.strokes[0].paint),
        Color::from_rgb8(0xe8, 0x5d, 0x04),
    );
    assert_color(solid_color(&b.fills[0]), Color::from_rgb8(0xee, 0xee, 0xee));
    assert_color(
        solid_color(&c.strokes[0].paint),
        Color::from_rgb8(0x2a, 0x9d, 0x8f),
    );
    assert!((c.strokes[0].weight - 2.0).abs() < 1.0e-4);

    let start_label = document
        .nodes()
        .find(|node| {
            node.kind == NodeKind::Text
                && node
                    .text
                    .as_deref()
                    .is_some_and(|text| text.content.as_ref() == "Start")
        })
        .expect("Start label");
    assert_color(
        solid_color(&start_label.fills[0]),
        Color::from_rgb8(0x7a, 0x2e, 0x00),
    );

    let edges = connectors(&document);
    assert_eq!(edges.len(), 3);
    let first = edges
        .iter()
        .find(|edge| edge_str(edge, "from") == Some("A"))
        .expect("first edge");
    assert_color(
        solid_color(&first.strokes[0].paint),
        Color::from_rgb8(0xff, 0x00, 0x00),
    );
    let second = edges
        .iter()
        .find(|edge| edge_str(edge, "from") == Some("B") && edge_str(edge, "to") == Some("C"))
        .expect("second edge");
    assert_color(
        solid_color(&second.strokes[0].paint),
        Color::from_rgb8(0x99, 0x99, 0x99),
    );

    let fulfilment_box = absolute_box(&document, fulfilment.id);
    let warehouse_box = absolute_box(&document, warehouse.id);
    let b_box = absolute_box(&document, b.id);
    let c_box = absolute_box(&document, c.id);
    let d_box = absolute_box(&document, d.id);
    let e_box = absolute_box(&document, e.id);
    assert!(contained(fulfilment_box, warehouse_box));
    assert!(contained(fulfilment_box, b_box));
    assert!(contained(fulfilment_box, c_box));
    assert!(contained(warehouse_box, d_box));
    assert!(contained(warehouse_box, e_box));
}

#[test]
fn reads_shapes_aliases_fans_and_labels() {
    let source = r#"flowchart LR
  A[[Sub]] --> B[(DB)] --> C((Circle))
  D{{Hex}} --> E>Odd]
  F[/Lean/] --> G[\Inv/]
  H@{ shape: diamond, label: "Choose" }
  I["<b>Bold</b> #quot;text#quot; #9829;"] --> J[Line<br>break]
  K["`**Markdown** text`"]
  X & Y --> Z & W
  L e1@--> M & N
  click A "https://example.com"
  accTitle: Steps
"#;
    let document = from_mermaid_text(source).expect("shapes flowchart");
    document.validate().expect("valid");
    assert_eq!(node_by_name(&document, "Sub").kind, NodeKind::Rectangle);
    assert_eq!(
        plugin_str(node_by_name(&document, "Sub"), "mermaid.shape"),
        Some("fr-rect")
    );
    assert_eq!(
        plugin_str(node_by_name(&document, "DB"), "mermaid.shape"),
        Some("cyl")
    );
    assert_eq!(node_by_name(&document, "Circle").kind, NodeKind::Ellipse);
    assert_eq!(
        plugin_str(node_by_name(&document, "Hex"), "mermaid.shape"),
        Some("hex")
    );
    assert_eq!(node_by_name(&document, "Hex").kind, NodeKind::ShapeWithText);
    assert_eq!(
        plugin_str(node_by_name(&document, "Odd"), "mermaid.shape"),
        Some("odd")
    );
    assert_eq!(
        plugin_str(node_by_name(&document, "Lean"), "mermaid.shape"),
        Some("lean-r")
    );
    assert_eq!(
        plugin_str(node_by_name(&document, "Inv"), "mermaid.shape"),
        Some("trap-t")
    );
    let choose = node_by_name(&document, "Choose");
    assert_eq!(choose.kind, NodeKind::ShapeWithText);
    assert_eq!(plugin_str(choose, "mermaid.shape"), Some("diam"));
    let contents = text_contents(&document);
    assert!(contents.contains(&"Bold \"text\" ♥".to_owned()));
    assert!(contents.contains(&"Line\nbreak".to_owned()));
    assert!(contents.contains(&"**Markdown** text".to_owned()));

    let edges = connectors(&document);
    assert_eq!(
        edges
            .iter()
            .filter(|edge| edge_str(edge, "from") == Some("X"))
            .count(),
        2
    );
    assert_eq!(
        edges
            .iter()
            .filter(|edge| edge_str(edge, "from") == Some("Y"))
            .count(),
        2
    );
    let named = edges
        .iter()
        .find(|edge| plugin_str(edge, "mermaid.edge_id") == Some("e1"))
        .expect("named edge");
    assert_eq!(edge_str(named, "from"), Some("L"));
    assert_eq!(edge_str(named, "to"), Some("M"));
    assert_eq!(
        edges
            .iter()
            .filter(|edge| edge_str(edge, "from") == Some("L"))
            .count(),
        2
    );

    let reversed = from_mermaid_text("graph RL\n  A --> B").expect("RL");
    let a = node_by_name(&reversed, "A");
    let b = node_by_name(&reversed, "B");
    let a_box = absolute_box(&reversed, a.id);
    let b_box = absolute_box(&reversed, b.id);
    assert!(a_box.x > b_box.x);
}

#[test]
fn reads_sequence_diagrams() {
    let source = r#"sequenceDiagram
autonumber
participant A as Alice
actor B as Bob
A->>B: Hello
B-->>A: Hi
A->>A: Self note
Note over A,B: ignored note
loop Every minute
  A->>B: Ping
end
"#;
    let document = from_mermaid_text(source).expect("sequence");
    document.validate().expect("valid");
    assert_eq!(document.pages().len(), 1);
    let alice = node_by_name(&document, "Alice");
    let bob = node_by_name(&document, "Bob");
    assert_eq!(alice.kind, NodeKind::Rectangle);
    assert_eq!(bob.kind, NodeKind::Rectangle);
    let alice_x = alice.transform.x;
    let bob_x = bob.transform.x;
    assert!(alice_x < bob_x);
    let lifelines: Vec<&Node> = document
        .nodes()
        .filter(|node| node.kind == NodeKind::Line)
        .collect();
    assert_eq!(lifelines.len(), 2);
    let edges = connectors(&document);
    assert_eq!(edges.len(), 4);
    let hello = edges
        .iter()
        .find(|edge| edge_str(edge, "label") == Some("Hello"))
        .expect("Hello message");
    assert_eq!(edge_str(hello, "from"), Some("A"));
    assert_eq!(edge_str(hello, "to"), Some("B"));
    assert_eq!(edge_str(hello, "stroke"), Some("solid"));
    assert!(hello.strokes[0].dash_pattern.is_empty());
    let hi = edges
        .iter()
        .find(|edge| edge_str(edge, "label") == Some("Hi"))
        .expect("Hi message");
    assert_eq!(edge_str(hi, "stroke"), Some("dashed"));
    assert!(!hi.strokes[0].dash_pattern.is_empty());
    let self_note = edges
        .iter()
        .find(|edge| edge_str(edge, "label") == Some("Self note"))
        .expect("self message");
    assert_eq!(edge_str(self_note, "from"), Some("A"));
    assert_eq!(edge_str(self_note, "to"), Some("A"));
    assert!(self_note.transform.width > 0.0);
    assert!(hello.transform.y < hi.transform.y);
    let contents = text_contents(&document);
    assert!(contents.contains(&"Hello".to_owned()));
    assert!(contents.contains(&"Hi".to_owned()));
    assert!(contents.contains(&"Self note".to_owned()));
    assert!(contents.contains(&"Ping".to_owned()));
}

#[test]
fn reports_invalid_inputs_and_limits() {
    assert!(matches!(read_mermaid_bytes(&[]), Err(IoError::EmptyInput)));
    assert!(matches!(from_mermaid_text(""), Err(IoError::EmptyInput)));
    assert!(matches!(
        from_mermaid_text("   \n\t "),
        Err(IoError::InvalidMermaid(_))
    ));
    assert!(matches!(
        read_mermaid_bytes(&[0xff, 0xfe]),
        Err(IoError::InvalidMermaid(_))
    ));
    assert!(matches!(
        from_mermaid_text("pie title Pets"),
        Err(IoError::InvalidMermaid(_))
    ));
    assert!(matches!(
        from_mermaid_text("flowchart LR\nA -->"),
        Err(IoError::InvalidMermaid(_))
    ));
    assert!(matches!(
        from_mermaid_text("flowchart LR\nA@{ shape: blob }"),
        Err(IoError::InvalidMermaid(_))
    ));
    assert!(matches!(
        from_mermaid_text("flowchart LR\nsubgraph S\nA\n"),
        Err(IoError::InvalidMermaid(_))
    ));
    assert!(matches!(
        from_mermaid_text("flowchart LR\nend"),
        Err(IoError::InvalidMermaid(_))
    ));
    assert!(matches!(
        from_mermaid_text("flowchart LR\nA-->B\nlinkStyle 3 stroke:#f00"),
        Err(IoError::InvalidMermaid(_))
    ));
    assert!(matches!(
        from_mermaid_text("sequenceDiagram\nA->> : hi"),
        Err(IoError::InvalidMermaid(_))
    ));
    assert!(matches!(
        read_document_with_format(b"plain text", DocumentFormat::Mermaid),
        Err(IoError::InvalidMermaid(_))
    ));
    assert_eq!(
        DocumentFormat::detect(b"graphical user interfaces"),
        DocumentFormat::Unknown
    );
    assert_eq!(
        DocumentFormat::detect(b"sequenceDiagram\nA->>B: hi"),
        DocumentFormat::Mermaid
    );
    assert_eq!(
        DocumentFormat::detect(b"---\ntitle: T\n---\n%% note\ngraph TD\nA"),
        DocumentFormat::Mermaid
    );

    let source = b"flowchart LR\n  A[Start] --> B[Finish]\n  classDef hot fill:#f00,stroke:#000\n  class A hot";
    let pages = IoLimits {
        max_pages: 0,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_mermaid_bytes_with_limits(source, &pages),
        Err(IoError::LimitExceeded { kind: "pages", .. })
    ));
    let nodes = IoLimits {
        max_nodes: 2,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_mermaid_bytes_with_limits(source, &nodes),
        Err(IoError::LimitExceeded { kind: "nodes", .. })
    ));
    let strings = IoLimits {
        max_string_bytes: 4,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_mermaid_bytes_with_limits(source, &strings),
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
        read_mermaid_bytes_with_limits(source, &styles),
        Err(IoError::LimitExceeded {
            kind: "style entries",
            ..
        })
    ));
    let depth = IoLimits {
        max_depth: 1,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_mermaid_bytes_with_limits(b"flowchart LR\nsubgraph S\nA-->B\nend", &depth),
        Err(IoError::LimitExceeded { kind: "depth", .. })
    ));
    let input = IoLimits {
        max_input_bytes: 8,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_mermaid_bytes_with_limits(source, &input),
        Err(IoError::InputTooLarge { .. })
    ));
}
