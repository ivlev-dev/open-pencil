#![cfg(test)]

use std::path::Path;

use open_pencil_graph::{
    Color, Document, DocumentKind, NodeKind, Paint, PaintKind, VariableType, VariableValue,
};
use open_pencil_io::{
    DocumentFormat, IoError, IoLimits, IoRegistry, MarkdownBlock, design_markdown_to_document,
    export_design_markdown, export_spec_bundle, export_spec_bundle_json,
    export_spec_bundle_with_preview, parse_design_markdown, read_design_markdown_bytes,
    read_document_with_format, read_spec_bundle, read_spec_bundle_archive, spec_bundle_to_document,
    write_document_as,
};

const HERITAGE: &str = r##"---
version: alpha
name: Heritage
description: Architectural minimalism
colors:
  primary: "#1A1C1E"
  tertiary: "#B8422E"
  on-tertiary: "{colors.primary}"
  light:
    surface: "#F7F5F2"
typography:
  h1:
    fontFamily: Public Sans
    fontSize: 3rem
    fontWeight: 700
    lineHeight: 1.1
    letterSpacing: -0.02em
  body-md:
    fontFamily: Inter
    fontSize: 16px
    fontWeight: 400
    lineHeight: 1.2
    letterSpacing: 0px
spacing:
  sm: 8px
  lg: 1.5rem
  columns: 12
motion:
  fast:
    duration: 150ms
    timingFunction: ease-out
components:
  button-primary:
    backgroundColor: "{colors.tertiary}"
---

# Heritage

## Overview

Architectural minimalism meets journalistic gravitas.

| Token | Role |
| --- | --- |
| primary | Ink |

- Fast motion
- Soft corners

```yaml
rounded:
  sm: 4px
  md: 8
```

Soft corners.

```rust
let answer = 42;
```
"##;

fn collect_variables(document: &Document) -> Vec<(String, VariableType, VariableValue)> {
    let mut values: Vec<(String, VariableType, VariableValue)> = document
        .variables()
        .values()
        .filter_map(|variable| {
            let mode = document
                .get_variable_collection(&variable.collection_id)
                .map(|collection| collection.default_mode.clone())?;
            let value = variable.values_by_mode.get(&mode).cloned()?;
            Some((variable.name.to_string(), variable.variable_type, value))
        })
        .collect();
    values.sort_by(|left, right| left.0.cmp(&right.0));
    values
}

fn variable_color(document: &Document, name: &str) -> Color {
    let variable = document
        .variables()
        .values()
        .find(|variable| variable.name == name)
        .unwrap_or_else(|| panic!("variable {name} exists"));
    let mode = document
        .get_variable_collection(&variable.collection_id)
        .map(|collection| collection.default_mode.clone())
        .expect("collection exists");
    match document
        .resolve_variable(variable.id.clone(), Some(&mode))
        .expect("value resolves")
    {
        VariableValue::Color(color) => color,
        other => panic!("expected color, got {other:?}"),
    }
}

fn variable_float(document: &Document, name: &str) -> f32 {
    let variable = document
        .variables()
        .values()
        .find(|variable| variable.name == name)
        .unwrap_or_else(|| panic!("variable {name} exists"));
    let mode = document
        .get_variable_collection(&variable.collection_id)
        .map(|collection| collection.default_mode.clone())
        .expect("collection exists");
    match document
        .resolve_variable(variable.id.clone(), Some(&mode))
        .expect("value resolves")
    {
        VariableValue::Float(value) => value,
        other => panic!("expected float, got {other:?}"),
    }
}

fn variable_string(document: &Document, name: &str) -> String {
    let variable = document
        .variables()
        .values()
        .find(|variable| variable.name == name)
        .unwrap_or_else(|| panic!("variable {name} exists"));
    let mode = document
        .get_variable_collection(&variable.collection_id)
        .map(|collection| collection.default_mode.clone())
        .expect("collection exists");
    match document
        .resolve_variable(variable.id.clone(), Some(&mode))
        .expect("value resolves")
    {
        VariableValue::String(value) => value.to_string(),
        other => panic!("expected string, got {other:?}"),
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

#[test]
fn parses_design_markdown_front_matter_tokens_and_blocks() {
    let parsed = parse_design_markdown(HERITAGE).expect("valid DESIGN.md");
    assert_eq!(parsed.version.as_deref(), Some("alpha"));
    assert_eq!(parsed.name.as_deref(), Some("Heritage"));
    assert_eq!(
        parsed.description.as_deref(),
        Some("Architectural minimalism")
    );
    assert_eq!(parsed.tokens.colors.len(), 4);
    assert_eq!(parsed.tokens.typography.len(), 2);
    assert_eq!(parsed.tokens.spacing.len(), 3);
    assert_eq!(parsed.tokens.motion.len(), 1);
    assert_eq!(parsed.tokens.rounded.len(), 2);
    assert_eq!(parsed.tokens.components.len(), 1);
    assert!(parsed.blocks.iter().any(|block| matches!(
        block,
        MarkdownBlock::Table { headers, rows }
            if headers == &vec![String::from("Token"), String::from("Role")]
                && rows.len() == 1
                && rows[0][0] == "primary"
    )));
    assert!(parsed.blocks.iter().any(|block| matches!(
        block,
        MarkdownBlock::List { ordered: false, items } if items.len() == 2
    )));
    assert!(parsed.blocks.iter().any(|block| matches!(
        block,
        MarkdownBlock::CodeBlock { language: Some(language), text } if language == "rust" && text.contains("answer")
    )));
    assert!(!parsed.blocks.iter().any(|block| matches!(
        block,
        MarkdownBlock::CodeBlock { language: Some(language), .. } if language == "yaml"
    )));
}

#[test]
fn design_markdown_builds_variables_styles_and_nodes() {
    let document = design_markdown_to_document(HERITAGE).expect("document builds");
    assert_eq!(document.kind(), DocumentKind::Design);
    assert_eq!(document.name(), "Heritage");
    assert_eq!(document.pages().len(), 2);
    let collections: Vec<String> = document
        .variable_collections()
        .values()
        .map(|collection| collection.name.to_string())
        .collect();
    assert_eq!(collections, vec![String::from("Heritage")]);
    assert!((variable_color(&document, "colors/primary").r - 26.0 / 255.0).abs() < 1e-4);
    assert!((variable_color(&document, "colors/on-tertiary").r - 26.0 / 255.0).abs() < 1e-4);
    assert!((variable_float(&document, "spacing/sm") - 8.0).abs() < 1e-4);
    assert!((variable_float(&document, "spacing/lg") - 24.0).abs() < 1e-4);
    assert!((variable_float(&document, "spacing/columns") - 12.0).abs() < 1e-4);
    assert!((variable_float(&document, "rounded/sm") - 4.0).abs() < 1e-4);
    assert!((variable_float(&document, "rounded/md") - 8.0).abs() < 1e-4);
    assert!((variable_float(&document, "motion/fast/duration") - 150.0).abs() < 1e-4);
    assert_eq!(
        variable_string(&document, "motion/fast/timingFunction"),
        "ease-out"
    );
    let on_tertiary = document
        .variables()
        .values()
        .find(|variable| variable.name == "colors/on-tertiary")
        .expect("alias exists");
    let mode = document
        .get_variable_collection(&on_tertiary.collection_id)
        .map(|collection| collection.default_mode.clone())
        .expect("collection exists");
    assert!(matches!(
        on_tertiary.values_by_mode.get(&mode),
        Some(VariableValue::Alias(_))
    ));
    let heading = document
        .nodes()
        .find(|node| node.name == "typography/h1")
        .expect("heading style exists");
    let text = heading.text.as_deref().expect("text payload");
    assert_eq!(text.font_family.as_str(), "Public Sans");
    assert!((text.font_size - 48.0).abs() < 1e-3);
    assert_eq!(text.font_weight, 700);
    assert!((text.line_height.unwrap_or_default() - 52.8).abs() < 1e-3);
    assert!((text.letter_spacing + 0.96).abs() < 1e-3);
    let contents = text_contents(&document);
    assert!(
        contents
            .iter()
            .any(|content| content.contains("Architectural minimalism meets"))
    );
    assert!(
        contents
            .iter()
            .any(|content| content.contains("primary | Ink"))
    );
    assert!(
        contents
            .iter()
            .any(|content| content.contains("Token | Role"))
    );
}

#[test]
fn design_markdown_roundtrip_exports_and_reads_back() {
    let first = design_markdown_to_document(HERITAGE).expect("first document");
    let markdown = export_design_markdown(&first);
    assert_eq!(markdown, export_design_markdown(&first));
    assert!(markdown.starts_with("---\nversion: alpha\nname: Heritage\n"));
    assert!(markdown.contains("## Colors"));
    assert!(markdown.contains("## Typography"));
    assert!(markdown.contains("## Spacing"));
    assert!(markdown.contains("## Radii"));
    assert!(markdown.contains("## Motion"));
    assert!(markdown.contains("## Components"));
    assert!(markdown.contains("button-primary"));
    assert!(markdown.contains("primary"));
    assert!(markdown.contains("## Overview"));
    let second = design_markdown_to_document(&markdown).expect("second document");
    let first_variables = collect_variables(&first);
    let second_variables = collect_variables(&second);
    assert_eq!(first_variables.len(), second_variables.len());
    for ((name_a, type_a, value_a), (name_b, type_b, value_b)) in
        first_variables.iter().zip(second_variables.iter())
    {
        assert_eq!(name_a, name_b);
        assert_eq!(type_a, type_b);
        match (value_a, value_b) {
            (VariableValue::Color(a), VariableValue::Color(b)) => {
                assert!((a.r - b.r).abs() < 1e-4);
                assert!((a.g - b.g).abs() < 1e-4);
                assert!((a.b - b.b).abs() < 1e-4);
                assert!((a.a - b.a).abs() < 1e-4);
            }
            (VariableValue::Float(a), VariableValue::Float(b)) => {
                assert!((a - b).abs() < 1e-3, "{name_a}: {a} != {b}");
            }
            (VariableValue::String(a), VariableValue::String(b)) => assert_eq!(a, b),
            (a, b) => assert_eq!(a, b),
        }
    }
    let second_text = second
        .nodes()
        .find(|node| node.name == "typography/h1")
        .and_then(|node| node.text.as_deref().cloned())
        .expect("typography preserved");
    let first_text = first
        .nodes()
        .find(|node| node.name == "typography/h1")
        .and_then(|node| node.text.as_deref().cloned())
        .expect("typography exists");
    assert_eq!(second_text.font_family, first_text.font_family);
    assert!((second_text.font_size - first_text.font_size).abs() < 1e-3);
    assert_eq!(second_text.font_weight, first_text.font_weight);
    assert!(
        (second_text.line_height.unwrap_or_default() - first_text.line_height.unwrap_or_default())
            .abs()
            < 1e-2
    );
    assert!((second_text.letter_spacing - first_text.letter_spacing).abs() < 1e-2);
    let body = second_text_of(&second, "Architectural minimalism");
    assert!(body.contains("Architectural minimalism meets"));
    assert_eq!(export_design_markdown(&second), markdown);
}

fn second_text_of(document: &Document, needle: &str) -> String {
    document
        .nodes()
        .filter(|node| node.kind == NodeKind::Text)
        .filter_map(|node| node.text.as_deref())
        .map(|text| text.content.to_string())
        .find(|content| content.contains(needle))
        .unwrap_or_default()
}

#[test]
fn arbitrary_markdown_is_tolerated() {
    let markdown = "## Notes\n\nPlain text with :emoji: and **bold**.\n\n1. one\n2. two\n\n> quoted\n\n---\n\n```\nraw code\n```\n";
    let parsed = parse_design_markdown(markdown).expect("arbitrary markdown parses");
    assert!(parsed.tokens.colors.is_empty());
    assert!(parsed.name.is_none());
    assert!(
        parsed
            .blocks
            .iter()
            .any(|block| matches!(block, MarkdownBlock::Rule))
    );
    let document = design_markdown_to_document(markdown).expect("arbitrary markdown builds");
    assert!(document.variable_collections().is_empty());
    assert_eq!(document.pages().len(), 1);
    let exported = export_design_markdown(&document);
    assert!(exported.contains("Plain text with :emoji: and **bold**."));
    assert!(exported.contains("## Notes"));
    let reparsed = design_markdown_to_document(&exported).expect("exported markdown builds");
    assert!(reparsed.variable_collections().is_empty());
}

#[test]
fn markdown_errors_and_limits() {
    assert!(matches!(
        read_design_markdown_bytes(b""),
        Err(IoError::EmptyInput)
    ));
    assert!(matches!(
        read_design_markdown_bytes(&[0xff, 0xfe, 0xfd]),
        Err(IoError::InvalidMarkdown(_))
    ));
    assert!(matches!(
        parse_design_markdown("---\ncolors: [\n---\n"),
        Err(IoError::InvalidMarkdown(_))
    ));
    assert!(matches!(
        parse_design_markdown("---\n- a\n- b\n---\n"),
        Err(IoError::InvalidMarkdown(_))
    ));
    let limits = IoLimits {
        max_input_bytes: 8,
        ..IoLimits::default()
    };
    assert!(matches!(
        open_pencil_io::read_design_markdown_bytes_with_limits(&[b'a'; 16], &limits),
        Err(IoError::InputTooLarge { .. })
    ));
    let small = IoLimits {
        max_input_bytes: 64,
        ..IoLimits::default()
    };
    assert!(matches!(
        open_pencil_io::read_design_markdown_bytes_with_limits(HERITAGE.as_bytes(), &small),
        Err(IoError::InputTooLarge { .. })
    ));
    let node_limits = IoLimits {
        max_nodes: 2,
        ..IoLimits::default()
    };
    assert!(matches!(
        open_pencil_io::design_markdown_to_document_with_limits(HERITAGE, &node_limits),
        Err(IoError::LimitExceeded { .. })
    ));
    let string_limits = IoLimits {
        max_string_bytes: 4,
        ..IoLimits::default()
    };
    assert!(matches!(
        open_pencil_io::design_markdown_to_document_with_limits(HERITAGE, &string_limits),
        Err(IoError::LimitExceeded { .. })
    ));
    let output_limits = IoLimits {
        max_output_bytes: 16,
        ..IoLimits::default()
    };
    let document = design_markdown_to_document("Hello world").expect("document");
    assert!(matches!(
        open_pencil_io::export_design_markdown_with_limits(&document, &output_limits),
        Err(IoError::OutputTooLarge { .. })
    ));
}

#[test]
fn markdown_format_plumbing_reads_and_writes_design_markdown() {
    assert_eq!(
        DocumentFormat::from_path(Path::new("docs/DESIGN.md")),
        Some(DocumentFormat::Markdown)
    );
    assert!(DocumentFormat::Markdown.is_supported());
    let document =
        read_document_with_format(HERITAGE.as_bytes(), DocumentFormat::Markdown).expect("reads");
    assert_eq!(document.name(), "Heritage");
    let bytes = write_document_as(&document, DocumentFormat::Markdown).expect("writes");
    let text = String::from_utf8(bytes).expect("utf8");
    assert!(text.contains("colors:"));
    assert!(text.contains("## Components"));
    let registry = IoRegistry::new();
    let from_path = registry
        .read_path_bytes(Path::new("DESIGN.md"), HERITAGE.as_bytes())
        .expect("path read");
    assert_eq!(from_path.name(), "Heritage");
}

#[test]
fn export_document_tokens_components_and_typography() {
    let mut document = Document::new_named(DocumentKind::Design, "Brand Kit");
    let page = document.default_page().expect("page");
    let collection = document
        .create_variable_collection("Brand")
        .expect("collection")
        .0;
    let mode = document
        .get_variable_collection(&collection)
        .map(|collection| collection.default_mode.clone())
        .expect("default mode");
    let accent = document
        .create_variable(&collection, "colors/accent", VariableType::Color)
        .expect("color")
        .0;
    document
        .set_variable_value(
            &accent,
            &mode,
            VariableValue::Color(Color::from_rgba8(255, 0, 0, 128)),
        )
        .expect("set color");
    let radius = document
        .create_variable(&collection, "rounded/card", VariableType::Float)
        .expect("radius")
        .0;
    document
        .set_variable_value(&radius, &mode, VariableValue::Float(12.0))
        .expect("set radius");
    let gap = document
        .create_variable(&collection, "spacing/gap", VariableType::Float)
        .expect("gap")
        .0;
    document
        .set_variable_value(&gap, &mode, VariableValue::Float(16.0))
        .expect("set gap");
    let text = document
        .create_node(Some(page), NodeKind::Text, "typography/body")
        .expect("text")
        .0;
    let payload = open_pencil_graph::TextPayload {
        content: std::sync::Arc::from("Body sample"),
        font_family: smol_str::SmolStr::new("Inter"),
        font_size: 16.0,
        font_weight: 500,
        line_height: Some(24.0),
        letter_spacing: 0.5,
        ..open_pencil_graph::TextPayload::default()
    };
    document.set_text(text, payload).expect("set text");
    let component = document
        .create_node(Some(page), NodeKind::Component, "Button")
        .expect("component")
        .0;
    document
        .set_fills(
            component,
            vec![Paint {
                kind: PaintKind::Solid(Color::from_rgb8(10, 20, 30)),
                opacity: 1.0,
                visible: true,
            }],
        )
        .expect("fills");
    let markdown = export_design_markdown(&document);
    assert!(markdown.contains("name: Brand Kit"));
    assert!(markdown.contains("colors:"));
    assert!(markdown.contains("\"#FF000080\""));
    assert!(markdown.contains("rounded:"));
    assert!(markdown.contains("card: 12px"));
    assert!(markdown.contains("spacing:"));
    assert!(markdown.contains("gap: 16px"));
    assert!(markdown.contains("typography:"));
    assert!(markdown.contains("body:"));
    assert!(markdown.contains("**Button**"));
    let read_back = design_markdown_to_document(&markdown).expect("read back");
    assert_eq!(read_back.name(), "Brand Kit");
    assert_eq!(
        read_back
            .variable_collections()
            .values()
            .next()
            .map(|collection| collection.name.as_str()),
        Some("Brand Kit")
    );
    let color = variable_color(&read_back, "colors/accent");
    assert!((color.r - 1.0).abs() < 1e-4);
    assert!((color.a - 128.0 / 255.0).abs() < 1e-4);
    assert!((variable_float(&read_back, "rounded/card") - 12.0).abs() < 1e-4);
    assert!((variable_float(&read_back, "spacing/gap") - 16.0).abs() < 1e-4);
    let style = read_back
        .nodes()
        .find(|node| node.name == "typography/body")
        .and_then(|node| node.text.as_deref().cloned())
        .expect("typography roundtrip");
    assert_eq!(style.font_family.as_str(), "Inter");
    assert!((style.font_size - 16.0).abs() < 1e-4);
    assert_eq!(style.font_weight, 500);
    assert!((style.line_height.unwrap_or_default() - 24.0).abs() < 1e-3);
    assert!((style.letter_spacing - 0.5).abs() < 1e-3);
    let exported_again = export_design_markdown(&read_back);
    assert!(exported_again.contains("**Button**"));
    assert!(exported_again.contains("components:"));
}

#[test]
fn spec_bundle_zip_roundtrip_and_json_compatibility() {
    let document = design_markdown_to_document(HERITAGE).expect("document");
    let bytes = export_spec_bundle(&document).expect("zip export");
    assert_eq!(
        bytes,
        export_spec_bundle(&document).expect("deterministic zip")
    );
    let bundle = read_spec_bundle(&bytes).expect("zip read");
    assert_eq!(bundle.format, "openpencil.spec/1");
    assert_eq!(bundle.markdown, export_design_markdown(&document));
    assert_eq!(
        bundle
            .tokens
            .get("colors/primary")
            .map(|value| value.text.as_str()),
        Some("#1A1C1E")
    );
    assert_eq!(
        bundle
            .tokens
            .get("colors/primary")
            .and_then(|value| value.color.as_deref()),
        Some("#1A1C1E")
    );
    let table = bundle.tables.get("Heritage").expect("collection table");
    assert_eq!(table.name, "Heritage");
    assert_eq!(table.rows.len(), document.variables().len());
    let archive = read_spec_bundle_archive(&bytes, &IoLimits::default()).expect("archive");
    assert_eq!(archive.name.as_deref(), Some("Heritage"));
    assert!(archive.preview_png.is_none());

    let restored = spec_bundle_to_document(&bundle).expect("document from bundle");
    assert_eq!(restored.name(), "Heritage");
    assert_eq!(
        collect_variables(&restored).len(),
        collect_variables(&document).len()
    );
    assert!((variable_float(&restored, "spacing/lg") - 24.0).abs() < 1e-4);

    let preview = [0x89_u8, 0x50, 0x4e, 0x47, 1, 2, 3];
    let with_preview =
        export_spec_bundle_with_preview(&document, Some(&preview), &IoLimits::default())
            .expect("zip with preview");
    let archive = read_spec_bundle_archive(&with_preview, &IoLimits::default()).expect("archive");
    assert_eq!(archive.preview_png.as_deref(), Some(preview.as_slice()));

    let json = export_spec_bundle_json(&document).expect("json export");
    let from_json = read_spec_bundle(json.as_bytes()).expect("json read");
    assert_eq!(from_json.markdown, bundle.markdown);
    assert_eq!(from_json.tokens, bundle.tokens);
    assert_eq!(from_json.tables, bundle.tables);
    let plain_json = r##"{"format":"openpencil.spec/1","markdown":"# Spec\n\nHello.","tokens":{"brand":{"text":"#FF0000","color":"#FF0000"}},"tables":{},"instances":{}}"##;
    let parsed = read_spec_bundle(plain_json.as_bytes()).expect("plain spec bundle");
    assert_eq!(parsed.tokens.len(), 1);
    let doc = spec_bundle_to_document(&parsed).expect("plain bundle document");
    assert_eq!(variable_color(&doc, "brand").r, 1.0);
}

#[test]
fn spec_bundle_errors() {
    assert!(matches!(read_spec_bundle(b""), Err(IoError::EmptyInput)));
    assert!(matches!(
        read_spec_bundle(b"not json"),
        Err(IoError::InvalidSpecBundle(_))
    ));
    assert!(matches!(
        read_spec_bundle(
            br##"{"format":"other","markdown":"# x","tokens":{},"tables":{},"instances":{}}"##
        ),
        Err(IoError::InvalidSpecBundle(_))
    ));
    assert!(matches!(
        read_spec_bundle(b"PK\x03\x04broken"),
        Err(IoError::InvalidSpecBundle(_))
    ));
    let document = design_markdown_to_document("# Empty\n").expect("document");
    let limits = IoLimits {
        max_input_bytes: 4,
        ..IoLimits::default()
    };
    assert!(read_spec_bundle(&export_spec_bundle(&document).expect("zip")).is_ok());
    assert!(matches!(
        open_pencil_io::read_spec_bundle_with_limits(
            &export_spec_bundle(&document).expect("zip"),
            &limits
        ),
        Err(IoError::InputTooLarge { .. })
    ));
    let output_limits = IoLimits {
        max_output_bytes: 16,
        ..IoLimits::default()
    };
    assert!(matches!(
        open_pencil_io::export_spec_bundle_with_limits(&document, &output_limits),
        Err(IoError::OutputTooLarge { .. })
    ));
    let bad = open_pencil_io::SpecBundle {
        format: String::from("other"),
        markdown: String::from("# x"),
        tokens: Default::default(),
        tables: Default::default(),
        instances: Default::default(),
    };
    assert!(matches!(
        spec_bundle_to_document(&bad),
        Err(IoError::InvalidSpecBundle(_))
    ));
}
