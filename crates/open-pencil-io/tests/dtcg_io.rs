#![cfg(test)]

use std::path::Path;

use open_pencil_graph::{Color, Document, DocumentKind, VariableType, VariableValue};
use open_pencil_io::{
    DocumentFormat, IoError, IoLimits, export_dtcg_tokens, export_dtcg_tokens_with_limits,
    import_dtcg_tokens, import_dtcg_tokens_with_limits, read_document, read_document_with_format,
    read_dtcg_tokens_bytes, read_dtcg_tokens_bytes_with_limits, write_document_as,
};
use serde_json::Value;

fn sample_document() -> Document {
    let mut document = Document::new_named(DocumentKind::Design, "Brand");
    let collection = document
        .create_variable_collection("Brand")
        .expect("collection")
        .0;
    let mode = document
        .get_variable_collection(&collection)
        .map(|collection| collection.default_mode.clone())
        .expect("mode");
    let primary = document
        .create_variable(&collection, "colors/primary", VariableType::Color)
        .expect("primary")
        .0;
    document
        .set_variable_value(
            &primary,
            &mode,
            VariableValue::Color(Color::from_rgb8(0x11, 0x22, 0x33)),
        )
        .expect("primary value");
    document
        .set_variable_description(&primary, "Primary brand color")
        .expect("description");
    let alias = document
        .create_variable(&collection, "colors/alias", VariableType::Color)
        .expect("alias")
        .0;
    document
        .set_variable_alias(&alias, &mode, &primary)
        .expect("alias value");
    let gap = document
        .create_variable(&collection, "spacing/gap", VariableType::Float)
        .expect("gap")
        .0;
    document
        .set_variable_value(&gap, &mode, VariableValue::Float(16.0))
        .expect("gap value");
    let family = document
        .create_variable(&collection, "typography/family", VariableType::String)
        .expect("family")
        .0;
    document
        .set_variable_value(
            &family,
            &mode,
            VariableValue::String(smol_str::SmolStr::new("Inter")),
        )
        .expect("family value");
    let flag = document
        .create_variable(&collection, "feature/dark", VariableType::Boolean)
        .expect("flag")
        .0;
    document
        .set_variable_value(&flag, &mode, VariableValue::Boolean(true))
        .expect("flag value");
    document
}

fn variable<'a>(document: &'a Document, name: &str) -> &'a open_pencil_graph::Variable {
    document
        .variables()
        .values()
        .find(|variable| variable.name.as_str() == name)
        .unwrap_or_else(|| panic!("variable {name} exists"))
}

fn resolved(document: &Document, name: &str) -> VariableValue {
    let variable = variable(document, name);
    let mode = document
        .get_variable_collection(&variable.collection_id)
        .map(|collection| collection.default_mode.clone())
        .expect("collection");
    document
        .resolve_variable(variable.id.clone(), Some(&mode))
        .expect("resolves")
}

fn resolved_color(document: &Document, name: &str) -> Color {
    match resolved(document, name) {
        VariableValue::Color(color) => color,
        other => panic!("expected color for {name}, got {other:?}"),
    }
}

fn resolved_float(document: &Document, name: &str) -> f32 {
    match resolved(document, name) {
        VariableValue::Float(value) => value,
        other => panic!("expected float for {name}, got {other:?}"),
    }
}

fn resolved_string(document: &Document, name: &str) -> String {
    match resolved(document, name) {
        VariableValue::String(value) => value.to_string(),
        other => panic!("expected string for {name}, got {other:?}"),
    }
}

fn resolved_boolean(document: &Document, name: &str) -> bool {
    match resolved(document, name) {
        VariableValue::Boolean(value) => value,
        other => panic!("expected boolean for {name}, got {other:?}"),
    }
}

fn assert_color(actual: Color, expected: Color) {
    assert!((actual.r - expected.r).abs() < 1.0e-3);
    assert!((actual.g - expected.g).abs() < 1.0e-3);
    assert!((actual.b - expected.b).abs() < 1.0e-3);
    assert!((actual.a - expected.a).abs() < 1.0e-3);
}

#[test]
fn exports_and_imports_dtcg_with_aliases_and_descriptions() {
    let document = sample_document();
    let json = export_dtcg_tokens(&document).expect("export");
    let root: Value = serde_json::from_str(&json).expect("json");
    assert_eq!(
        root["$extensions"]["openpencil"]["collections"]["Brand"]["name"],
        "Brand"
    );
    let primary = &root["Brand"]["colors"]["primary"];
    assert_eq!(primary["$type"], "color");
    assert_eq!(primary["$value"], "#112233");
    assert_eq!(primary["$description"], "Primary brand color");
    assert_eq!(
        root["Brand"]["colors"]["alias"]["$value"],
        "{Brand.colors.primary}"
    );
    assert_eq!(root["Brand"]["spacing"]["gap"]["$type"], "number");
    assert_eq!(root["Brand"]["spacing"]["gap"]["$value"], 16.0);
    assert_eq!(root["Brand"]["typography"]["family"]["$type"], "string");
    assert_eq!(root["Brand"]["typography"]["family"]["$value"], "Inter");
    assert_eq!(root["Brand"]["feature"]["dark"]["$type"], "boolean");
    assert_eq!(root["Brand"]["feature"]["dark"]["$value"], true);

    let imported = import_dtcg_tokens(json.as_str()).expect("import");
    imported.validate().expect("valid");
    assert_eq!(imported.name(), "Tokens");
    assert_eq!(
        imported
            .variable_collections()
            .values()
            .map(|collection| collection.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Brand"]
    );
    assert_eq!(
        variable(&imported, "colors/primary").description,
        "Primary brand color"
    );
    assert_color(
        resolved_color(&imported, "colors/primary"),
        Color::from_rgb8(0x11, 0x22, 0x33),
    );
    assert_color(
        resolved_color(&imported, "colors/alias"),
        Color::from_rgb8(0x11, 0x22, 0x33),
    );
    assert!(matches!(
        variable(&imported, "colors/alias")
            .values_by_mode
            .values()
            .next(),
        Some(VariableValue::Alias(_))
    ));
    assert!((resolved_float(&imported, "spacing/gap") - 16.0).abs() < 1e-4);
    assert_eq!(resolved_string(&imported, "typography/family"), "Inter");
    assert!(resolved_boolean(&imported, "feature/dark"));

    let json_again = export_dtcg_tokens(&imported).expect("re-export");
    let root_again: Value = serde_json::from_str(&json_again).expect("json");
    assert_eq!(root_again["Brand"], root["Brand"]);
    let from_bytes = read_dtcg_tokens_bytes(json.as_bytes()).expect("bytes read");
    assert_color(
        resolved_color(&from_bytes, "colors/primary"),
        Color::from_rgb8(0x11, 0x22, 0x33),
    );
}

const GENERIC_DTCG: &str = r##"{
  "$schema": "https://design-tokens.github.io/community-group/format/",
  "color": {
    "$type": "color",
    "primary": {"$value": "#ff0000", "$description": "Primary red"},
    "brand": {"$value": {"colorSpace": "srgb", "components": [0, 0.5, 1], "alpha": 0.5}},
    "alias": {"$value": "{color.primary}"}
  },
  "space": {
    "$type": "dimension",
    "gap": {"$value": {"value": 16, "unit": "px"}},
    "rem": {"$value": "1.5rem"},
    "count": {"$type": "number", "$value": 12}
  },
  "type": {
    "$type": "typography",
    "body": {
      "$description": "Body text",
      "$value": {
        "fontFamily": "Inter",
        "fontSize": "16px",
        "fontWeight": 700,
        "lineHeight": 1.5,
        "letterSpacing": "0.5px"
      }
    }
  },
  "motion": {
    "$type": "motion",
    "fast": {
      "$value": {
        "duration": "150ms",
        "delay": "20ms",
        "timingFunction": "ease-out"
      }
    }
  },
  "flag": {"$value": true}
}"##;

#[test]
fn imports_generic_dtcg_groups_aliases_color_objects_dimensions_typography_and_motion() {
    let document = import_dtcg_tokens(GENERIC_DTCG).expect("import generic");
    document.validate().expect("valid");
    assert_eq!(document.name(), "Tokens");
    assert_eq!(document.variable_collections().len(), 1);
    assert_eq!(
        document
            .variable_collections()
            .values()
            .next()
            .map(|collection| collection.name.as_str()),
        Some("Tokens")
    );

    assert_color(
        resolved_color(&document, "color/primary"),
        Color::from_rgb8(0xFF, 0x00, 0x00),
    );
    assert_color(
        resolved_color(&document, "color/brand"),
        Color::new(0.0, 0.5, 1.0, 0.5),
    );
    assert_color(
        resolved_color(&document, "color/alias"),
        Color::from_rgb8(0xFF, 0x00, 0x00),
    );
    assert_eq!(
        variable(&document, "color/primary").description,
        "Primary red"
    );
    assert!((resolved_float(&document, "space/gap") - 16.0).abs() < 1e-4);
    assert!((resolved_float(&document, "space/rem") - 24.0).abs() < 1e-4);
    assert!((resolved_float(&document, "space/count") - 12.0).abs() < 1e-4);
    assert_eq!(resolved_string(&document, "type/body/fontFamily"), "Inter");
    assert!((resolved_float(&document, "type/body/fontSize") - 16.0).abs() < 1e-4);
    assert!((resolved_float(&document, "type/body/fontWeight") - 700.0).abs() < 1e-4);
    assert!((resolved_float(&document, "type/body/lineHeight") - 1.5).abs() < 1e-4);
    assert!((resolved_float(&document, "type/body/letterSpacing") - 0.5).abs() < 1e-4);
    assert_eq!(
        variable(&document, "type/body/fontSize").description,
        "Body text"
    );
    assert!((resolved_float(&document, "motion/fast/duration") - 150.0).abs() < 1e-4);
    assert!((resolved_float(&document, "motion/fast/delay") - 20.0).abs() < 1e-4);
    assert_eq!(
        resolved_string(&document, "motion/fast/timingFunction"),
        "ease-out"
    );
    assert!(resolved_boolean(&document, "flag"));

    let exported = export_dtcg_tokens(&document).expect("export generic");
    let root: Value = serde_json::from_str(&exported).expect("json");
    assert_eq!(root["Tokens"]["color"]["primary"]["$value"], "#FF0000");
    assert_eq!(root["Tokens"]["space"]["gap"]["$value"], 16.0);
    assert_eq!(root["Tokens"]["flag"]["$value"], true);
}

#[test]
fn dtcg_format_plumbing_and_detection() {
    let document = sample_document();
    let json = export_dtcg_tokens(&document).expect("export");
    assert_eq!(
        DocumentFormat::from_path(Path::new("tokens.design-tokens")),
        Some(DocumentFormat::DesignTokens)
    );
    assert_eq!(
        DocumentFormat::from_path(Path::new("DESIGN.md")),
        Some(DocumentFormat::Markdown)
    );
    assert_eq!(
        DocumentFormat::from_extension("design-tokens"),
        Some(DocumentFormat::DesignTokens)
    );
    assert_eq!(DocumentFormat::DesignTokens.extension(), "design-tokens");
    assert!(DocumentFormat::DesignTokens.is_supported());
    assert_eq!(
        DocumentFormat::detect(json.as_bytes()),
        DocumentFormat::DesignTokens
    );
    let bytes = write_document_as(&document, DocumentFormat::DesignTokens).expect("write as");
    assert_eq!(DocumentFormat::detect(&bytes), DocumentFormat::DesignTokens);
    let explicit =
        read_document_with_format(&bytes, DocumentFormat::DesignTokens).expect("explicit read");
    assert_color(
        resolved_color(&explicit, "colors/primary"),
        Color::from_rgb8(0x11, 0x22, 0x33),
    );
    let auto = read_document(json.as_bytes()).expect("auto read");
    assert_color(
        resolved_color(&auto, "colors/primary"),
        Color::from_rgb8(0x11, 0x22, 0x33),
    );
    let bytes_read = read_dtcg_tokens_bytes(json.as_bytes()).expect("bytes read");
    assert_eq!(bytes_read.variable_collections().len(), 1);
}

#[test]
fn dtcg_errors_and_limits() {
    assert!(matches!(import_dtcg_tokens(""), Err(IoError::EmptyInput)));
    assert!(matches!(
        import_dtcg_tokens("{"),
        Err(IoError::InvalidDesignTokens(_))
    ));
    assert!(matches!(
        import_dtcg_tokens("[]"),
        Err(IoError::InvalidDesignTokens(_))
    ));
    assert!(matches!(
        import_dtcg_tokens(r#"{"a":{"$type":"shadow","$value":"x"}}"#),
        Err(IoError::InvalidDesignTokens(_))
    ));
    assert!(matches!(
        import_dtcg_tokens(r##"{"color":{"$type":"color","$value":"not-a-color"}}"##),
        Err(IoError::InvalidDesignTokens(_))
    ));
    assert!(matches!(
        import_dtcg_tokens(
            r##"{"color":{"$type":"color","$value":{"colorSpace":"srgb","components":[2,0,0]}}}"##
        ),
        Err(IoError::InvalidDesignTokens(_))
    ));
    assert!(matches!(
        import_dtcg_tokens(
            r##"{"color":{"$type":"color","$value":{"colorSpace":"display-p3","components":[0,0,0]}}}"##
        ),
        Err(IoError::InvalidDesignTokens(_))
    ));
    assert!(matches!(
        import_dtcg_tokens(
            r##"{"a":{"$type":"color","$value":"#fff"},"b":{"$type":"color","$value":"{missing}"}}"##
        ),
        Err(IoError::InvalidDesignTokens(_))
    ));
    assert!(matches!(
        import_dtcg_tokens(
            r#"{"a":{"$type":"number","$value":1},"b":{"$type":"number","$value":"oops"}}"#
        ),
        Err(IoError::InvalidDesignTokens(_))
    ));

    let document = sample_document();
    let json = export_dtcg_tokens(&document).expect("export");
    let small_input = IoLimits {
        max_input_bytes: 4,
        ..IoLimits::default()
    };
    assert!(matches!(
        read_dtcg_tokens_bytes_with_limits(json.as_bytes(), &small_input),
        Err(IoError::InputTooLarge { .. })
    ));
    let small_output = IoLimits {
        max_output_bytes: 8,
        ..IoLimits::default()
    };
    assert!(matches!(
        export_dtcg_tokens_with_limits(&document, &small_output),
        Err(IoError::OutputTooLarge { .. })
    ));
    let few_nodes = IoLimits {
        max_nodes: 1,
        ..IoLimits::default()
    };
    assert!(matches!(
        import_dtcg_tokens_with_limits(GENERIC_DTCG, &few_nodes),
        Err(IoError::LimitExceeded { .. })
    ));
    assert!(matches!(
        export_dtcg_tokens_with_limits(&document, &few_nodes),
        Err(IoError::LimitExceeded { .. })
    ));
    let short_strings = IoLimits {
        max_string_bytes: 2,
        ..IoLimits::default()
    };
    assert!(matches!(
        export_dtcg_tokens_with_limits(&document, &short_strings),
        Err(IoError::LimitExceeded { .. })
    ));
    assert!(matches!(
        import_dtcg_tokens_with_limits(GENERIC_DTCG, &short_strings),
        Err(IoError::LimitExceeded { .. })
    ));
    let shallow = IoLimits {
        max_depth: 2,
        ..IoLimits::default()
    };
    assert!(matches!(
        import_dtcg_tokens_with_limits(
            r#"{"a":{"b":{"c":{"$type":"number","$value":1}}}}"#,
            &shallow
        ),
        Err(IoError::LimitExceeded { .. })
    ));
}
