#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::process::{Command, Output};

    use open_pencil_graph::{
        AutoLayout, Color, CornerRadii, DataValue, Document, DocumentKind, LayoutMode, NodeKind,
        Padding, Paint, Point, Stroke, TextPayload, Transform,
    };
    use open_pencil_io::write_document;
    use serde_json::Value;

    fn bin() -> &'static str {
        env!("CARGO_BIN_EXE_open-pencil")
    }

    fn run(args: &[&str]) -> Output {
        Command::new(bin())
            .args(args)
            .output()
            .expect("open-pencil binary runs")
    }

    fn stdout_text(output: &Output) -> String {
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn stderr_text(output: &Output) -> String {
        String::from_utf8_lossy(&output.stderr).into_owned()
    }

    fn write_fig(dir: &tempfile::TempDir, name: &str, document: &Document) -> String {
        let bytes = write_document(document).expect("document serializes to fig");
        let path: PathBuf = dir.path().join(name);
        std::fs::write(&path, bytes).expect("write temp fig");
        path.to_string_lossy().into_owned()
    }

    fn tokens_document() -> Document {
        let mut document = Document::new(DocumentKind::Design);
        let page = document.default_page().unwrap();
        {
            let mut tx = document.transaction();
            let frame = tx
                .create_node(Some(page), NodeKind::Frame, "Layout")
                .unwrap();
            tx.set_transform(frame, Transform::new(0.0, 0.0, 320.0, 200.0))
                .unwrap();
            tx.set_fills(frame, vec![Paint::solid(Color::from_rgb8(255, 0, 0))])
                .unwrap();
            tx.set_strokes(frame, vec![Stroke::solid(Color::from_rgb8(0, 0, 255), 2.0)])
                .unwrap();
            tx.set_corner_radius(frame, CornerRadii::uniform(8.0))
                .unwrap();
            tx.set_layout(
                frame,
                AutoLayout {
                    mode: LayoutMode::Horizontal,
                    gap: 12.0,
                    padding: Padding {
                        top: 8.0,
                        right: 16.0,
                        bottom: 8.0,
                        left: 16.0,
                    },
                    ..AutoLayout::default()
                },
            )
            .unwrap();
            let box_node = tx
                .create_node(Some(frame), NodeKind::Rectangle, "Box")
                .unwrap();
            tx.set_transform(box_node, Transform::new(0.0, 0.0, 100.0, 40.0))
                .unwrap();
            tx.set_fills(box_node, vec![Paint::solid(Color::from_rgb8(255, 0, 0))])
                .unwrap();
            tx.set_corner_radius(box_node, CornerRadii::uniform(4.0))
                .unwrap();
            let text = tx
                .create_node(Some(frame), NodeKind::Text, "Title")
                .unwrap();
            tx.set_transform(text, Transform::new(0.0, 0.0, 120.0, 20.0))
                .unwrap();
            tx.set_text(
                text,
                TextPayload {
                    content: "Hello".into(),
                    font_family: "Inter".into(),
                    font_size: 14.0,
                    font_weight: 600,
                    line_height: Some(20.0),
                    letter_spacing: 0.5,
                    ..TextPayload::default()
                },
            )
            .unwrap();
            tx.set_fills(text, vec![Paint::solid(Color::from_rgb8(0, 0, 0))])
                .unwrap();
            tx.commit().unwrap();
        }
        let (second_page, _) = document.create_page("Second").unwrap();
        {
            let mut tx = document.transaction();
            let accent = tx
                .create_node(Some(second_page), NodeKind::Rectangle, "Accent")
                .unwrap();
            tx.set_transform(accent, Transform::new(0.0, 0.0, 20.0, 20.0))
                .unwrap();
            tx.set_fills(accent, vec![Paint::solid(Color::from_rgb8(0, 255, 0))])
                .unwrap();
            tx.commit().unwrap();
        }
        document
    }

    fn lint_document() -> Document {
        let mut document = Document::new(DocumentKind::Design);
        let page = document.default_page().unwrap();
        {
            let mut tx = document.transaction();
            let frame = tx
                .create_node(Some(page), NodeKind::Frame, "Frame")
                .unwrap();
            tx.set_transform(frame, Transform::new(0.0, 0.0, 300.0, 200.0))
                .unwrap();
            let first = tx
                .create_node(Some(frame), NodeKind::Rectangle, "Button")
                .unwrap();
            tx.set_transform(first, Transform::new(0.0, 0.0, 50.0, 20.0))
                .unwrap();
            let second = tx
                .create_node(Some(frame), NodeKind::Rectangle, "Button")
                .unwrap();
            tx.set_transform(second, Transform::new(0.0, 30.0, 0.0, 20.0))
                .unwrap();
            let unnamed = tx
                .create_node(Some(frame), NodeKind::Rectangle, "")
                .unwrap();
            tx.set_transform(unnamed, Transform::new(10.0, 10.0, 10.0, 10.0))
                .unwrap();
            let empty_text = tx
                .create_node(Some(frame), NodeKind::Text, "Caption")
                .unwrap();
            tx.set_transform(empty_text, Transform::new(10.0, 10.0, 100.0, 20.0))
                .unwrap();
            tx.set_text(empty_text, TextPayload::default()).unwrap();
            tx.commit().unwrap();
        }
        document
    }

    fn query_document() -> Document {
        let mut document = Document::new(DocumentKind::Design);
        let page = document.default_page().unwrap();
        {
            let mut tx = document.transaction();
            let card = tx.create_node(Some(page), NodeKind::Frame, "Card").unwrap();
            tx.set_transform(card, Transform::new(0.0, 0.0, 200.0, 100.0))
                .unwrap();
            let box_node = tx
                .create_node(Some(card), NodeKind::Rectangle, "Box")
                .unwrap();
            tx.set_transform(box_node, Transform::new(10.0, 10.0, 120.0, 40.0))
                .unwrap();
            let small = tx
                .create_node(Some(card), NodeKind::Rectangle, "Small")
                .unwrap();
            tx.set_transform(small, Transform::new(10.0, 60.0, 40.0, 20.0))
                .unwrap();
            let inner = tx
                .create_node(Some(card), NodeKind::Frame, "Inner")
                .unwrap();
            tx.set_transform(inner, Transform::new(0.0, 0.0, 100.0, 50.0))
                .unwrap();
            let deep = tx
                .create_node(Some(inner), NodeKind::Rectangle, "Deep")
                .unwrap();
            tx.set_transform(deep, Transform::new(0.0, 0.0, 30.0, 30.0))
                .unwrap();
            let title = tx
                .create_node(Some(inner), NodeKind::Text, "Title")
                .unwrap();
            tx.set_transform(title, Transform::new(0.0, 0.0, 80.0, 20.0))
                .unwrap();
            tx.commit().unwrap();
        }
        let (second_page, _) = document.create_page("Second").unwrap();
        {
            let mut tx = document.transaction();
            let other = tx
                .create_node(Some(second_page), NodeKind::Rectangle, "Other")
                .unwrap();
            tx.set_transform(other, Transform::new(0.0, 0.0, 10.0, 10.0))
                .unwrap();
            tx.commit().unwrap();
        }
        document
    }

    fn libraries_document() -> Document {
        let mut document = Document::new(DocumentKind::Design);
        let page = document.default_page().unwrap();
        {
            let mut tx = document.transaction();
            let primary = tx
                .create_node(Some(page), NodeKind::Component, "Primary Button")
                .unwrap();
            let secondary = tx
                .create_node(Some(page), NodeKind::Component, "Secondary Button")
                .unwrap();
            tx.create_component_set_from_ids(&[primary, secondary])
                .unwrap();
            let icon = tx
                .create_node(Some(page), NodeKind::Component, "Icon")
                .unwrap();
            tx.set_plugin_value(icon, "componentKey", DataValue::String("icon-key".into()))
                .unwrap();
            tx.set_plugin_value(icon, "libraryId", DataValue::String("ext-lib-1".into()))
                .unwrap();
            tx.create_instance(icon, page, Point::new(200.0, 0.0))
                .unwrap();
            tx.create_instance(primary, page, Point::new(300.0, 0.0))
                .unwrap();
            tx.commit().unwrap();
        }
        document
    }

    fn analyze_document() -> Document {
        let mut document = Document::new(DocumentKind::Design);
        let page = document.default_page().unwrap();
        {
            let mut tx = document.transaction();
            let board = tx
                .create_node(Some(page), NodeKind::Frame, "Board")
                .unwrap();
            tx.set_transform(board, Transform::new(0.0, 0.0, 300.0, 200.0))
                .unwrap();
            tx.set_fills(board, vec![Paint::solid(Color::from_rgb8(255, 0, 0))])
                .unwrap();
            tx.set_layout(
                board,
                AutoLayout {
                    mode: LayoutMode::Horizontal,
                    gap: 12.0,
                    padding: Padding {
                        top: 8.0,
                        right: 16.0,
                        bottom: 8.0,
                        left: 16.0,
                    },
                    ..AutoLayout::default()
                },
            )
            .unwrap();
            let first = tx
                .create_node(Some(board), NodeKind::Rectangle, "A")
                .unwrap();
            tx.set_transform(first, Transform::new(10.0, 10.0, 100.0, 40.0))
                .unwrap();
            tx.set_fills(first, vec![Paint::solid(Color::from_rgb8(255, 0, 0))])
                .unwrap();
            let second = tx
                .create_node(Some(board), NodeKind::Rectangle, "B")
                .unwrap();
            tx.set_transform(second, Transform::new(60.0, 20.0, 100.0, 40.0))
                .unwrap();
            tx.set_fills(second, vec![Paint::solid(Color::from_rgb8(0, 0, 255))])
                .unwrap();
            let third = tx
                .create_node(Some(board), NodeKind::Rectangle, "C")
                .unwrap();
            tx.set_transform(third, Transform::new(200.0, 10.0, 50.0, 40.0))
                .unwrap();
            tx.set_fills(third, vec![Paint::solid(Color::from_rgb8(255, 0, 0))])
                .unwrap();
            let title = tx
                .create_node(Some(board), NodeKind::Text, "Title")
                .unwrap();
            tx.set_transform(title, Transform::new(0.0, 160.0, 120.0, 20.0))
                .unwrap();
            tx.set_text(
                title,
                TextPayload {
                    content: "Hello".into(),
                    font_family: "Inter".into(),
                    font_size: 14.0,
                    font_weight: 600,
                    line_height: Some(20.0),
                    letter_spacing: 0.5,
                    ..TextPayload::default()
                },
            )
            .unwrap();
            tx.set_fills(title, vec![Paint::solid(Color::from_rgb8(0, 0, 0))])
                .unwrap();
            let row = tx.create_node(Some(page), NodeKind::Frame, "Row").unwrap();
            tx.set_transform(row, Transform::new(0.0, 250.0, 200.0, 100.0))
                .unwrap();
            tx.set_fills(row, vec![Paint::solid(Color::from_rgb8(0, 0, 255))])
                .unwrap();
            tx.set_layout(
                row,
                AutoLayout {
                    mode: LayoutMode::Vertical,
                    gap: 16.0,
                    padding: Padding::uniform(8.0),
                    ..AutoLayout::default()
                },
            )
            .unwrap();
            let subtitle = tx
                .create_node(Some(row), NodeKind::Text, "Subtitle")
                .unwrap();
            tx.set_transform(subtitle, Transform::new(0.0, 10.0, 120.0, 20.0))
                .unwrap();
            tx.set_text(
                subtitle,
                TextPayload {
                    content: "World".into(),
                    font_family: "Inter".into(),
                    font_size: 14.0,
                    font_weight: 600,
                    line_height: Some(20.0),
                    letter_spacing: 0.5,
                    ..TextPayload::default()
                },
            )
            .unwrap();
            tx.set_fills(subtitle, vec![Paint::solid(Color::from_rgb8(0, 0, 0))])
                .unwrap();
            let accent = tx
                .create_node(Some(row), NodeKind::Rectangle, "Accent")
                .unwrap();
            tx.set_transform(accent, Transform::new(150.0, 10.0, 40.0, 40.0))
                .unwrap();
            tx.set_fills(accent, vec![Paint::solid(Color::from_rgb8(255, 5, 5))])
                .unwrap();
            let caption = tx
                .create_node(Some(row), NodeKind::Text, "Caption")
                .unwrap();
            tx.set_transform(caption, Transform::new(0.0, 70.0, 120.0, 20.0))
                .unwrap();
            tx.set_text(
                caption,
                TextPayload {
                    content: "Note".into(),
                    font_family: "Roboto".into(),
                    font_size: 12.0,
                    font_weight: 400,
                    line_height: None,
                    letter_spacing: 0.0,
                    ..TextPayload::default()
                },
            )
            .unwrap();
            tx.set_fills(caption, vec![Paint::solid(Color::from_rgb8(0, 0, 0))])
                .unwrap();
            tx.commit().unwrap();
        }
        let (second_page, _) = document.create_page("Second").unwrap();
        {
            let mut tx = document.transaction();
            let only = tx
                .create_node(Some(second_page), NodeKind::Rectangle, "Only")
                .unwrap();
            tx.set_transform(only, Transform::new(0.0, 0.0, 10.0, 10.0))
                .unwrap();
            tx.set_fills(only, vec![Paint::solid(Color::from_rgb8(0, 255, 0))])
                .unwrap();
            tx.commit().unwrap();
        }
        document
    }

    fn variables_pen(dir: &tempfile::TempDir) -> String {
        let path = dir.path().join("variables.pen");
        std::fs::write(
            &path,
            r##"{
  "version": "2.0",
  "themes": { "Mode": ["Light", "Dark"] },
  "variables": {
    "enabled": { "type": "boolean", "value": true },
    "label": { "type": "string", "value": "Hello" },
    "primary": {
      "type": "color",
      "value": [
        { "value": "#112233" },
        { "value": "#445566", "theme": { "Mode": "Dark" } }
      ]
    },
    "spacing": { "type": "number", "value": 8 }
  },
  "children": [
    { "type": "frame", "id": "root", "name": "Root", "x": 0, "y": 0, "width": 100, "height": 50 }
  ]
}"##,
        )
        .unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn variables_prints_collections_modes_and_values() {
        let dir = tempfile::tempdir().unwrap();
        let input = variables_pen(&dir);

        let json = run(&["variables", &input, "--json"]);
        assert!(json.status.success(), "stderr: {}", stderr_text(&json));
        assert!(stderr_text(&json).is_empty());
        let value: Value = serde_json::from_str(&stdout_text(&json)).unwrap();
        let collections = value["collections"].as_array().unwrap();
        assert_eq!(collections.len(), 1);
        assert_eq!(collections[0]["name"], "Variables");
        let modes = collections[0]["modes"].as_array().unwrap();
        assert_eq!(modes.len(), 2);
        assert_eq!(modes[0]["name"], "Light");
        assert_eq!(modes[1]["name"], "Dark");
        assert_eq!(value["active_modes"].as_object().unwrap().len(), 0);

        let variables = value["variables"].as_array().unwrap();
        assert_eq!(variables.len(), 4);
        let primary = variables
            .iter()
            .find(|item| item["name"] == "primary")
            .unwrap();
        assert_eq!(primary["type"], "color");
        let values = primary["values_by_mode"].as_object().unwrap();
        assert_eq!(values.len(), 2);
        assert!(
            values
                .values()
                .all(|item| item["kind"] == "color" && item["value"].is_string())
        );
        assert!(values.values().any(|item| item["value"] == "#112233ff"));
        assert!(values.values().any(|item| item["value"] == "#445566ff"));
        let spacing = variables
            .iter()
            .find(|item| item["name"] == "spacing")
            .unwrap();
        assert_eq!(spacing["type"], "float");
        assert!(
            spacing["values_by_mode"]
                .as_object()
                .unwrap()
                .values()
                .any(|item| item["kind"] == "float" && item["value"] == 8.0)
        );
        let label = variables
            .iter()
            .find(|item| item["name"] == "label")
            .unwrap();
        assert_eq!(label["type"], "string");
        assert!(
            label["values_by_mode"]
                .as_object()
                .unwrap()
                .values()
                .any(|item| item["kind"] == "string" && item["value"] == "Hello")
        );
        let enabled = variables
            .iter()
            .find(|item| item["name"] == "enabled")
            .unwrap();
        assert_eq!(enabled["type"], "boolean");
        assert!(
            enabled["values_by_mode"]
                .as_object()
                .unwrap()
                .values()
                .any(|item| item["kind"] == "boolean" && item["value"] == true)
        );

        let human = run(&["variables", &input]);
        assert!(human.status.success(), "stderr: {}", stderr_text(&human));
        let text = stdout_text(&human);
        assert!(text.contains("Collections:"));
        assert!(text.contains("Variables:"));
        assert!(text.contains("primary"));
        assert!(text.contains("color #112233ff"));
        assert!(text.contains("string \"Hello\""));
        assert!(text.contains("boolean true"));
    }

    #[test]
    fn tokens_extracts_deterministic_colors_typography_radii_and_spacing() {
        let dir = tempfile::tempdir().unwrap();
        let input = write_fig(&dir, "tokens.fig", &tokens_document());

        let json = run(&["tokens", &input, "--json"]);
        assert!(json.status.success(), "stderr: {}", stderr_text(&json));
        assert!(stderr_text(&json).is_empty());
        let value: Value = serde_json::from_str(&stdout_text(&json)).unwrap();
        assert_eq!(
            value["colors"],
            serde_json::json!(["#000000ff", "#0000ffff", "#00ff00ff", "#ff0000ff"])
        );
        let typography = value["typography"].as_array().unwrap();
        assert_eq!(typography.len(), 1);
        assert_eq!(typography[0]["font_family"], "Inter");
        assert_eq!(typography[0]["font_size"], 14.0);
        assert_eq!(typography[0]["font_weight"], 600);
        assert_eq!(typography[0]["line_height"], 20.0);
        assert_eq!(typography[0]["letter_spacing"], 0.5);
        assert_eq!(value["radii"], serde_json::json!([4.0, 8.0]));
        assert_eq!(value["spacing"]["gap"], serde_json::json!([12.0]));
        assert_eq!(value["spacing"]["padding"], serde_json::json!([8.0, 16.0]));

        let first_page = run(&["tokens", &input, "--json", "--page", "0"]);
        assert!(
            first_page.status.success(),
            "stderr: {}",
            stderr_text(&first_page)
        );
        let value: Value = serde_json::from_str(&stdout_text(&first_page)).unwrap();
        assert_eq!(
            value["colors"],
            serde_json::json!(["#000000ff", "#0000ffff", "#ff0000ff"])
        );

        let human = run(&["tokens", &input]);
        assert!(human.status.success(), "stderr: {}", stderr_text(&human));
        let text = stdout_text(&human);
        assert!(text.contains("Colors:"));
        assert!(text.contains("#ff0000ff"));
        assert!(text.contains("Typography:"));
        assert!(text.contains("Inter 14 600"));
        assert!(text.contains("gap: 12"));
        assert!(text.contains("padding: 8, 16"));

        let missing = run(&["tokens", &input, "--page", "Missing"]);
        assert_eq!(missing.status.code(), Some(2));
        assert!(!stderr_text(&missing).is_empty());
    }

    #[test]
    fn lint_reports_issues_with_exit_zero_and_input_errors_with_two() {
        let dir = tempfile::tempdir().unwrap();
        let input = write_fig(&dir, "lint.fig", &lint_document());

        let json = run(&["lint", &input, "--json"]);
        assert!(json.status.success(), "stderr: {}", stderr_text(&json));
        assert!(stderr_text(&json).is_empty());
        let value: Value = serde_json::from_str(&stdout_text(&json)).unwrap();
        assert_eq!(value["truncated"], false);
        let issues = value["issues"].as_array().unwrap();
        assert_eq!(value["issue_count"].as_u64().unwrap(), issues.len() as u64);
        let codes: Vec<&str> = issues
            .iter()
            .map(|issue| issue["code"].as_str().unwrap())
            .collect();
        assert!(codes.contains(&"empty_name"));
        assert!(codes.contains(&"empty_text"));
        assert!(codes.contains(&"duplicate_name"));
        assert!(codes.contains(&"zero_size"));
        for issue in issues {
            assert!(issue["code"].is_string());
            assert!(issue["severity"].is_string());
            assert!(issue["node_id"].is_string());
            assert!(issue["path"].as_str().unwrap().contains('/'));
            assert!(issue["message"].is_string());
        }

        let limited = run(&["lint", &input, "--json", "--limit", "1"]);
        assert!(limited.status.success());
        let value: Value = serde_json::from_str(&stdout_text(&limited)).unwrap();
        assert_eq!(value["issue_count"], 1);
        assert_eq!(value["issues"].as_array().unwrap().len(), 1);
        assert_eq!(value["truncated"], true);

        let human = run(&["lint", &input]);
        assert!(human.status.success(), "stderr: {}", stderr_text(&human));
        let text = stdout_text(&human);
        assert!(text.contains("empty_name"));
        assert!(text.contains("duplicate_name"));

        let missing = run(&["lint", &dir.path().join("missing.fig").to_string_lossy()]);
        assert_eq!(missing.status.code(), Some(2));
        assert!(!stderr_text(&missing).is_empty());
        assert!(stdout_text(&missing).is_empty());

        let bad_page = run(&["lint", &input, "--page", "Missing"]);
        assert_eq!(bad_page.status.code(), Some(2));
        assert!(!stderr_text(&bad_page).is_empty());
    }

    #[test]
    fn query_supports_kind_name_numeric_and_nested_steps() {
        let dir = tempfile::tempdir().unwrap();
        let input = write_fig(&dir, "query.fig", &query_document());

        let all = run(&["query", &input, "//rectangle", "--json"]);
        assert!(all.status.success(), "stderr: {}", stderr_text(&all));
        assert!(stderr_text(&all).is_empty());
        let value: Value = serde_json::from_str(&stdout_text(&all)).unwrap();
        assert_eq!(value["count"], 4);
        assert_eq!(value["total"], 4);
        let names: Vec<&str> = value["matches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["Box", "Small", "Deep", "Other"]);
        let first = &value["matches"][0];
        assert!(first["id"].is_string());
        assert_eq!(first["kind"], "rectangle");
        assert_eq!(first["transform"]["width"], 120.0);
        assert_eq!(first["transform"]["height"], 40.0);

        let by_name = run(&["query", &input, "//rectangle[@name='Box']", "--json"]);
        assert!(by_name.status.success());
        let value: Value = serde_json::from_str(&stdout_text(&by_name)).unwrap();
        assert_eq!(value["count"], 1);
        assert_eq!(value["matches"][0]["name"], "Box");

        let by_width = run(&["query", &input, "//rectangle[@width>100]", "--json"]);
        assert!(by_width.status.success());
        let value: Value = serde_json::from_str(&stdout_text(&by_width)).unwrap();
        assert_eq!(value["count"], 1);
        assert_eq!(value["matches"][0]["name"], "Box");

        let combined = run(&[
            "query",
            &input,
            "//frame[@name='Card']//rectangle[@height>=20]",
            "--json",
        ]);
        assert!(combined.status.success());
        let value: Value = serde_json::from_str(&stdout_text(&combined)).unwrap();
        let names: Vec<&str> = value["matches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["Box", "Small", "Deep"]);

        let nested = run(&["query", &input, "//frame[@name='Card']/rectangle", "--json"]);
        assert!(nested.status.success());
        let value: Value = serde_json::from_str(&stdout_text(&nested)).unwrap();
        let names: Vec<&str> = value["matches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["Box", "Small"]);

        let deep = run(&[
            "query",
            &input,
            "//frame[@name='Card']//text[@name='Title']",
            "--json",
        ]);
        assert!(deep.status.success());
        let value: Value = serde_json::from_str(&stdout_text(&deep)).unwrap();
        assert_eq!(value["count"], 1);
        assert_eq!(value["matches"][0]["kind"], "text");

        let page = run(&["query", &input, "//rectangle", "--json", "--page", "1"]);
        assert!(page.status.success());
        let value: Value = serde_json::from_str(&stdout_text(&page)).unwrap();
        assert_eq!(value["count"], 1);
        assert_eq!(value["matches"][0]["name"], "Other");

        let limited = run(&["query", &input, "//rectangle", "--json", "--limit", "1"]);
        assert!(limited.status.success());
        let value: Value = serde_json::from_str(&stdout_text(&limited)).unwrap();
        assert_eq!(value["count"], 1);
        assert_eq!(value["total"], 4);
        assert_eq!(value["truncated"], true);

        let human = run(&["query", &input, "//rectangle[@name='Box']"]);
        assert!(human.status.success());
        let text = stdout_text(&human);
        assert!(text.contains("Box [rectangle]"));
        assert!(text.contains("width=120"));

        for expression in [
            "rectangle",
            "//",
            "//bogus",
            "//rectangle[@bogus='x']",
            "//rectangle[@name~='Box']",
            "//rectangle[@width='100']",
            "//rectangle[@name='Box'",
        ] {
            let invalid = run(&["query", &input, expression, "--json"]);
            assert_eq!(
                invalid.status.code(),
                Some(2),
                "expression: {expression}, stderr: {}",
                stderr_text(&invalid)
            );
            assert!(!stderr_text(&invalid).is_empty());
            assert!(stdout_text(&invalid).is_empty());
        }

        let missing = run(&[
            "query",
            &dir.path().join("missing.fig").to_string_lossy(),
            "//rectangle",
        ]);
        assert_eq!(missing.status.code(), Some(2));
        assert!(!stderr_text(&missing).is_empty());
    }

    #[test]
    fn node_prints_properties_by_id_and_rejects_unknown_ids() {
        let dir = tempfile::tempdir().unwrap();
        let input = write_fig(&dir, "node.fig", &tokens_document());
        let tree = run(&["tree", &input, "--json"]);
        assert!(tree.status.success());
        let tree_json: Value = serde_json::from_str(&stdout_text(&tree)).unwrap();
        let frame = tree_json["tree"]["children"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| node["name"] == "Layout")
            .unwrap();
        let id = frame["id"].as_str().unwrap();
        let json = run(&["node", &input, "--id", id, "--json"]);
        assert!(json.status.success());
        let node: Value = serde_json::from_str(&stdout_text(&json)).unwrap();
        assert_eq!(node["name"], "Layout");
        assert_eq!(node["kind"], "frame");
        assert_eq!(node["transform"]["width"], 320.0);

        let text = run(&["node", &input, "--id", id]);
        assert!(text.status.success());
        assert!(stdout_text(&text).contains("Layout [frame]"));

        let missing = run(&["node", &input, "--id", "n999(g1)", "--json"]);
        assert_eq!(missing.status.code(), Some(2));
        assert!(!stderr_text(&missing).is_empty());
    }

    #[test]
    fn libraries_lists_components_instances_and_external_references() {
        let dir = tempfile::tempdir().unwrap();
        let input = write_fig(&dir, "libraries.fig", &libraries_document());

        let json = run(&["libraries", &input, "--json"]);
        assert!(json.status.success(), "stderr: {}", stderr_text(&json));
        assert!(stderr_text(&json).is_empty());
        let value: Value = serde_json::from_str(&stdout_text(&json)).unwrap();
        assert_eq!(value["file"], input);
        assert_eq!(value["document"], "Untitled");

        let components = value["publishes"]["components"].as_array().unwrap();
        assert_eq!(components.len(), 3);
        let icon = components
            .iter()
            .find(|component| component["name"] == "Icon")
            .unwrap();
        assert_eq!(icon["key"], "icon-key");
        assert!(icon["id"].is_string());
        assert!(icon.get("component_set").is_none());
        let primary = components
            .iter()
            .find(|component| component["name"] == "Primary Button")
            .unwrap();
        assert!(primary["component_set"].is_string());
        assert_eq!(primary["component_set_name"], "Component Set");
        let component_sets = value["publishes"]["component_sets"].as_array().unwrap();
        assert_eq!(component_sets.len(), 1);
        assert_eq!(component_sets[0]["name"], "Component Set");
        assert_eq!(
            component_sets[0]["id"], primary["component_set"],
            "component points at the listed set"
        );

        let instances = value["publishes"]["instances"].as_array().unwrap();
        assert_eq!(instances.len(), 2);
        let icon_instance = instances
            .iter()
            .find(|instance| instance["name"] == "Icon")
            .unwrap();
        assert_eq!(icon_instance["component_id"], icon["id"]);
        assert_eq!(icon_instance["key"], "icon-key");
        assert_eq!(icon_instance["external"], false);
        let primary_instance = instances
            .iter()
            .find(|instance| instance["name"] == "Primary Button")
            .unwrap();
        assert_eq!(primary_instance["component_id"], primary["id"]);
        assert!(primary_instance["component_set"].is_string());
        assert_eq!(primary_instance["component_set_name"], "Component Set");
        assert_eq!(primary_instance["external"], false);

        let uses = value["uses"].as_array().unwrap();
        assert_eq!(uses.len(), 1);
        assert_eq!(uses[0]["source"], "plugin_data");
        assert_eq!(uses[0]["path"], "plugin_data.libraryId");
        assert_eq!(uses[0]["value"], "ext-lib-1");
        assert_eq!(uses[0]["node_name"], "Icon");
        assert!(!value["limitations"].as_array().unwrap().is_empty());

        let human = run(&["libraries", &input]);
        assert!(human.status.success(), "stderr: {}", stderr_text(&human));
        let text = stdout_text(&human);
        assert!(text.contains("Publishes:"));
        assert!(text.contains("components: 3"));
        assert!(text.contains("component_sets: 1"));
        assert!(text.contains("instances: 2"));
        assert!(text.contains("Primary Button"));
        assert!(text.contains("key=icon-key"));
        assert!(text.contains("plugin_data.libraryId = ext-lib-1"));
        assert!(text.contains("Limitations:"));
    }

    #[test]
    fn libraries_reports_empty_uses_with_limitation_and_input_errors() {
        let dir = tempfile::tempdir().unwrap();
        let input = write_fig(&dir, "plain.fig", &analyze_document());

        let json = run(&["libraries", &input, "--json"]);
        assert!(json.status.success(), "stderr: {}", stderr_text(&json));
        let value: Value = serde_json::from_str(&stdout_text(&json)).unwrap();
        assert_eq!(value["uses"], serde_json::json!([]));
        let limitations = value["limitations"].as_array().unwrap();
        assert!(
            limitations
                .iter()
                .any(|item| item.as_str().unwrap().contains("enabledLibraries"))
        );
        assert!(limitations.iter().any(|item| {
            item.as_str()
                .unwrap()
                .contains("No external library references")
        }));

        let human = run(&["libraries", &input]);
        assert!(human.status.success(), "stderr: {}", stderr_text(&human));
        let text = stdout_text(&human);
        assert!(text.contains("Uses:"));
        assert!(text.contains("(none)"));

        let missing = run(&[
            "libraries",
            &dir.path().join("missing.fig").to_string_lossy(),
        ]);
        assert_eq!(missing.status.code(), Some(2));
        assert!(!stderr_text(&missing).is_empty());
        assert!(stdout_text(&missing).is_empty());

        let bad_arg = run(&["libraries", &input, "--bogus"]);
        assert_eq!(bad_arg.status.code(), Some(2));
        assert!(!stderr_text(&bad_arg).is_empty());

        let missing_arg = run(&["libraries"]);
        assert_eq!(missing_arg.status.code(), Some(2));
    }

    #[test]
    fn analyze_json_reports_colors_typography_spacing_clusters_and_overlaps() {
        let dir = tempfile::tempdir().unwrap();
        let input = write_fig(&dir, "analyze.fig", &analyze_document());

        let json = run(&["analyze", &input, "--json"]);
        assert!(json.status.success(), "stderr: {}", stderr_text(&json));
        assert!(stderr_text(&json).is_empty());
        let value: Value = serde_json::from_str(&stdout_text(&json)).unwrap();
        assert_eq!(value["document"], "Untitled");
        assert_eq!(value["node_count"], 10);
        assert!(value.get("page").is_none());

        let colors = &value["colors"];
        assert_eq!(colors["total_nodes"], 10);
        assert_eq!(colors["unique_colors"], 5);
        let entries = colors["colors"].as_array().unwrap();
        let pairs: Vec<(&str, u64)> = entries
            .iter()
            .map(|entry| {
                (
                    entry["hex"].as_str().unwrap(),
                    entry["count"].as_u64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("#000000ff", 3),
                ("#ff0000ff", 3),
                ("#0000ffff", 2),
                ("#00ff00ff", 1),
                ("#ff0505ff", 1),
            ]
        );
        let clusters = colors["clusters"].as_array().unwrap();
        assert_eq!(clusters.len(), 1);
        assert_eq!(clusters[0]["suggested_hex"], "#ff0000ff");
        assert_eq!(
            clusters[0]["colors"],
            serde_json::json!(["#ff0000ff", "#ff0505ff"])
        );
        assert_eq!(clusters[0]["total_count"], 4);

        let typography = &value["typography"];
        assert_eq!(typography["total_text_nodes"], 3);
        assert_eq!(typography["unique_styles"], 2);
        let styles = typography["styles"].as_array().unwrap();
        assert_eq!(styles.len(), 2);
        assert_eq!(styles[0]["family"], "Inter");
        assert_eq!(styles[0]["size"], 14.0);
        assert_eq!(styles[0]["weight"], 600);
        assert_eq!(styles[0]["line_height"], 20.0);
        assert_eq!(styles[0]["letter_spacing"], 0.5);
        assert_eq!(styles[0]["count"], 2);
        assert_eq!(styles[1]["family"], "Roboto");
        assert_eq!(styles[1]["size"], 12.0);
        assert_eq!(styles[1]["weight"], 400);
        assert_eq!(styles[1]["line_height"], Value::Null);
        assert_eq!(styles[1]["count"], 1);
        assert_eq!(
            typography["families"],
            serde_json::json!([
                {"value": "Inter", "count": 2},
                {"value": "Roboto", "count": 1}
            ])
        );
        assert_eq!(
            typography["sizes"],
            serde_json::json!([
                {"value": 12.0, "count": 1},
                {"value": 14.0, "count": 2}
            ])
        );
        assert_eq!(
            typography["weights"],
            serde_json::json!([
                {"value": 400, "count": 1},
                {"value": 600, "count": 2}
            ])
        );

        let spacing = &value["spacing"];
        assert_eq!(spacing["grid_size"], 8.0);
        assert_eq!(
            spacing["gaps"],
            serde_json::json!([
                {"value": 12.0, "count": 1, "on_grid": false},
                {"value": 16.0, "count": 1, "on_grid": true}
            ])
        );
        assert_eq!(
            spacing["paddings"],
            serde_json::json!([
                {"value": 8.0, "count": 6, "on_grid": true},
                {"value": 16.0, "count": 2, "on_grid": true}
            ])
        );
        assert_eq!(spacing["off_grid_gaps"], serde_json::json!([12.0]));
        assert_eq!(spacing["off_grid_paddings"], serde_json::json!([]));

        let pattern_clusters = value["clusters"]["clusters"].as_array().unwrap();
        assert_eq!(pattern_clusters.len(), 1);
        assert_eq!(pattern_clusters[0]["signature"], "rectangle:100x40|");
        assert_eq!(pattern_clusters[0]["count"], 2);
        assert_eq!(pattern_clusters[0]["avg_width"], 100.0);
        assert_eq!(pattern_clusters[0]["avg_height"], 40.0);
        assert_eq!(pattern_clusters[0]["width_range"], 0.0);
        assert_eq!(pattern_clusters[0]["height_range"], 0.0);
        assert_eq!(pattern_clusters[0]["confidence"], 100.0);
        let examples = pattern_clusters[0]["examples"].as_array().unwrap();
        assert_eq!(examples.len(), 2);
        assert_eq!(examples[0]["name"], "A");
        assert_eq!(examples[1]["name"], "B");

        let overlaps = &value["overlaps"];
        assert_eq!(overlaps["analyzed_nodes"], 10);
        assert_eq!(overlaps["overlap_count"], 1);
        let items = overlaps["overlaps"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["node_a"]["name"], "A");
        assert_eq!(items[0]["node_b"]["name"], "B");
        assert_eq!(items[0]["area"], 1500.0);
        assert_eq!(items[0]["ratio"], 0.375);
        assert_eq!(items[0]["intersection"]["x"], 60.0);
        assert_eq!(items[0]["intersection"]["y"], 20.0);
        assert_eq!(items[0]["intersection"]["width"], 50.0);
        assert_eq!(items[0]["intersection"]["height"], 30.0);
        assert_eq!(items[0]["intersection"]["area"], 1500.0);
        assert_eq!(items[0]["parent_name"], "Board");

        let repeat = run(&["analyze", &input, "--json"]);
        assert!(repeat.status.success());
        assert_eq!(stdout_text(&json), stdout_text(&repeat));
    }

    #[test]
    fn analyze_supports_sections_page_limit_threshold_grid_and_text() {
        let dir = tempfile::tempdir().unwrap();
        let input = write_fig(&dir, "analyze.fig", &analyze_document());

        let colors_only = run(&["analyze", &input, "--what", "colors", "--json"]);
        assert!(
            colors_only.status.success(),
            "stderr: {}",
            stderr_text(&colors_only)
        );
        let value: Value = serde_json::from_str(&stdout_text(&colors_only)).unwrap();
        assert!(value.get("colors").is_some());
        assert!(value.get("typography").is_none());
        assert!(value.get("spacing").is_none());
        assert!(value.get("clusters").is_none());
        assert!(value.get("overlaps").is_none());

        let limited = run(&[
            "analyze", &input, "--what", "colors", "--limit", "2", "--json",
        ]);
        assert!(limited.status.success());
        let value: Value = serde_json::from_str(&stdout_text(&limited)).unwrap();
        assert_eq!(value["colors"]["unique_colors"], 5);
        assert_eq!(value["colors"]["colors"].as_array().unwrap().len(), 2);
        assert_eq!(value["colors"]["clusters"].as_array().unwrap().len(), 1);

        let strict = run(&[
            "analyze",
            &input,
            "--what",
            "colors",
            "--threshold",
            "1",
            "--json",
        ]);
        assert!(strict.status.success());
        let value: Value = serde_json::from_str(&stdout_text(&strict)).unwrap();
        assert_eq!(value["colors"]["clusters"], serde_json::json!([]));

        let grid = run(&[
            "analyze", &input, "--what", "spacing", "--grid", "4", "--json",
        ]);
        assert!(grid.status.success());
        let value: Value = serde_json::from_str(&stdout_text(&grid)).unwrap();
        assert_eq!(value["spacing"]["off_grid_gaps"], serde_json::json!([]));
        assert_eq!(value["spacing"]["grid_size"], 4.0);
        for gap in value["spacing"]["gaps"].as_array().unwrap() {
            assert_eq!(gap["on_grid"], true);
        }

        let second_page = run(&["analyze", &input, "--page", "1", "--json"]);
        assert!(
            second_page.status.success(),
            "stderr: {}",
            stderr_text(&second_page)
        );
        let value: Value = serde_json::from_str(&stdout_text(&second_page)).unwrap();
        assert_eq!(value["node_count"], 1);
        assert!(value["page"].is_string());
        let colors = value["colors"]["colors"].as_array().unwrap();
        assert_eq!(colors.len(), 1);
        assert_eq!(colors[0]["hex"], "#00ff00ff");

        let first_page = run(&["analyze", &input, "--page", "0", "--json"]);
        assert!(first_page.status.success());
        let value: Value = serde_json::from_str(&stdout_text(&first_page)).unwrap();
        assert_eq!(value["node_count"], 9);
        assert_eq!(value["colors"]["unique_colors"], 4);

        let human = run(&["analyze", &input]);
        assert!(human.status.success(), "stderr: {}", stderr_text(&human));
        let text = stdout_text(&human);
        assert!(text.contains("Document: Untitled"));
        assert!(text.contains("Nodes: 10"));
        assert!(text.contains("Colors: 5 unique"));
        assert!(text.contains("#ff0000ff x3"));
        assert!(text.contains("similar: #ff0000ff, #ff0505ff"));
        assert!(text.contains("Typography: 2 styles across 3 text nodes"));
        assert!(text.contains("Inter 14 600 line-height=20 letter-spacing=0.5 x2"));
        assert!(text.contains("family Inter x2"));
        assert!(text.contains("Spacing (grid 8):"));
        assert!(text.contains("12 x1 off-grid"));
        assert!(text.contains("8 x6"));
        assert!(text.contains("Clusters: 1"));
        assert!(text.contains("rectangle:100x40| x2"));
        assert!(text.contains("Overlaps: 1"));
        assert!(text.contains("area=1500"));
        assert!(text.contains("ratio=0.375"));
    }

    #[test]
    fn analyze_rejects_missing_files_bad_pages_and_invalid_arguments() {
        let dir = tempfile::tempdir().unwrap();
        let missing_path = dir.path().join("missing.fig");
        let missing = missing_path.to_string_lossy();
        let error = run(&["analyze", &missing]);
        assert_eq!(error.status.code(), Some(2));
        assert!(!stderr_text(&error).is_empty());
        assert!(stdout_text(&error).is_empty());

        let input = write_fig(&dir, "analyze.fig", &analyze_document());
        for args in [
            vec!["analyze", &input, "--page", "Missing"],
            vec!["analyze", &input, "--what", "bogus"],
            vec!["analyze", &input, "--grid", "0"],
            vec!["analyze", &input, "--grid", "-4"],
            vec!["analyze", &input, "--threshold=-1"],
        ] {
            let output = run(&args);
            assert_eq!(
                output.status.code(),
                Some(2),
                "args: {args:?}, stderr: {}",
                stderr_text(&output)
            );
            assert!(!stderr_text(&output).is_empty());
            assert!(stdout_text(&output).is_empty());
        }

        let no_input = run(&["analyze"]);
        assert_eq!(no_input.status.code(), Some(2));
        assert!(!stderr_text(&no_input).is_empty());
    }
}
