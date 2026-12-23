//! Tool crate tests.

use std::path::PathBuf;

use crate::{PathPolicy, ToolContext, ToolError, ToolLimits, ToolRegistry};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use open_pencil_graph::{Color, Document, DocumentKind, NodeKind, Paint, Transform};
use open_pencil_io::{DocumentFormat, read_document, write_document_as};
use serde_json::{Value, json};

const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

fn registry() -> ToolRegistry {
    ToolRegistry::builtin()
}

fn run(registry: &ToolRegistry, context: &mut ToolContext, name: &str, args: Value) -> Value {
    registry
        .execute(context, name, args)
        .unwrap_or_else(|error| panic!("tool {name} failed: {error}"))
}

fn run_err(
    registry: &ToolRegistry,
    context: &mut ToolContext,
    name: &str,
    args: Value,
) -> ToolError {
    match registry.execute(context, name, args) {
        Ok(value) => panic!("tool {name} unexpectedly succeeded: {value}"),
        Err(error) => error,
    }
}

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn psd_bytes() -> Vec<u8> {
    let mut document = Document::new_named(DocumentKind::Design, "PSD tools test");
    let page = document.default_page().unwrap();
    let frame = document
        .create_node(Some(page), NodeKind::Frame, "Canvas")
        .unwrap()
        .0;
    document
        .set_transform(frame, Transform::new(0.0, 0.0, 64.0, 48.0))
        .unwrap();
    document.set_clip_content(frame, true).unwrap();
    let card = document
        .create_node(Some(frame), NodeKind::Rectangle, "Card")
        .unwrap()
        .0;
    document
        .set_transform(card, Transform::new(8.0, 8.0, 32.0, 24.0))
        .unwrap();
    document
        .set_fills(card, vec![Paint::solid(Color::from_rgb8(30, 80, 200))])
        .unwrap();
    write_document_as(&document, DocumentFormat::Psd).unwrap()
}

#[test]
fn registry_exposes_expected_tools_with_strict_schemas() {
    let registry = registry();
    assert!(registry.len() >= 15);
    let names = registry.names();
    for expected in [
        "document_info",
        "list_pages",
        "get_tree",
        "get_node",
        "find_nodes",
        "create_node",
        "update_node",
        "delete_node",
        "duplicate_node",
        "select_nodes",
        "apply_layout",
        "render_png",
        "export_png",
        "import_document",
        "export_document",
        "undo",
        "redo",
        "list_tools",
        "server_info",
        "get_selection",
    ] {
        assert!(names.contains(&expected), "missing tool {expected}");
    }
    let mut unique = names.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), names.len(), "tool names must be unique");

    for def in registry.tools() {
        let info = &def.info;
        assert!(!info.description.is_empty());
        assert!(!info.policy.network);
        assert_eq!(info.input_schema["type"], "object");
        assert_eq!(info.input_schema["additionalProperties"], false);
        assert!(info.input_schema["properties"].is_object());
        assert_eq!(info.output_schema["type"], "object");
    }
}

#[test]
fn node_lifecycle_and_history() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design);

    let info = run(&registry, &mut context, "document_info", json!({}));
    assert_eq!(info["revision"], 0);
    assert_eq!(info["node_count"], 1);

    let created = run(
        &registry,
        &mut context,
        "create_node",
        json!({
            "kind": "rectangle",
            "name": "Card",
            "x": 10.0,
            "y": 20.0,
            "width": 100.0,
            "height": 50.0,
            "fill": "#ff0000",
            "opacity": 0.5,
            "corner_radius": 8.0
        }),
    );
    let card_id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(created["kind"], "rectangle");
    assert_eq!(created["name"], "Card");
    assert_eq!(created["transform"]["x"], 10.0);
    assert_eq!(created["transform"]["width"], 100.0);
    assert_eq!(created["opacity"], 0.5);
    assert_eq!(created["fills"][0]["kind"]["solid"]["r"], 1.0);

    let selection = run(&registry, &mut context, "get_selection", json!({}));
    assert_eq!(selection["ids"], json!([card_id]));

    let text_created = run(
        &registry,
        &mut context,
        "create_node",
        json!({
            "kind": "text",
            "name": "Title",
            "text": "Hello",
            "x": 5.0,
            "y": 80.0,
            "width": 200.0,
            "height": 40.0
        }),
    );
    let text_id = text_created["id"].as_str().unwrap().to_owned();
    assert_eq!(text_created["text"]["content"], "Hello");

    let updated = run(
        &registry,
        &mut context,
        "update_node",
        json!({
            "id": card_id,
            "name": "Card2",
            "x": 30.0,
            "width": 120.0,
            "opacity": 0.75,
            "fill": "#00ff00",
            "visible": false,
            "locked": true,
            "corner_radius": 4.0
        }),
    );
    assert_eq!(updated["name"], "Card2");
    assert_eq!(updated["transform"]["x"], 30.0);
    assert_eq!(updated["transform"]["width"], 120.0);
    assert_eq!(updated["opacity"], 0.75);
    assert_eq!(updated["visible"], false);
    assert_eq!(updated["locked"], true);
    assert_eq!(updated["fills"][0]["kind"]["solid"]["g"], 1.0);

    let updated_text = run(
        &registry,
        &mut context,
        "update_node",
        json!({"id": text_id, "text": "Updated", "rotation": 15.0}),
    );
    assert_eq!(updated_text["text"]["content"], "Updated");
    assert_eq!(updated_text["transform"]["rotation"], 15.0);

    let found = run(
        &registry,
        &mut context,
        "find_nodes",
        json!({"query": "card"}),
    );
    assert_eq!(found["count"], 1);
    assert_eq!(found["matches"][0]["id"], card_id);

    let found_text = run(
        &registry,
        &mut context,
        "find_nodes",
        json!({"kind": "text"}),
    );
    assert_eq!(found_text["count"], 1);
    assert_eq!(found_text["matches"][0]["id"], text_id);

    let tree = run(&registry, &mut context, "get_tree", json!({"depth": 1}));
    let children = tree["tree"]["children"].as_array().unwrap();
    assert_eq!(children.len(), 2);

    let copy = run(
        &registry,
        &mut context,
        "duplicate_node",
        json!({"id": card_id}),
    );
    let copy_id = copy["id"].as_str().unwrap().to_owned();
    assert_ne!(copy_id, card_id);
    assert_eq!(copy["transform"]["x"], 40.0);
    assert_eq!(copy["name"], "Card2");

    let copied_node = run(&registry, &mut context, "get_node", json!({"id": copy_id}));
    assert_eq!(copied_node["transform"]["x"], 40.0);

    let deleted = run(
        &registry,
        &mut context,
        "delete_node",
        json!({"id": card_id}),
    );
    assert_eq!(deleted["deleted_nodes"], 1);
    assert!(matches!(
        run_err(&registry, &mut context, "get_node", json!({"id": card_id})),
        ToolError::NodeNotFound(_)
    ));

    let undone = run(&registry, &mut context, "undo", json!({}));
    assert_eq!(undone["changed"], true);
    assert_eq!(undone["label"], "Delete node");
    let restored = run(&registry, &mut context, "get_node", json!({"id": card_id}));
    assert_eq!(restored["name"], "Card2");

    let redone = run(&registry, &mut context, "redo", json!({}));
    assert_eq!(redone["changed"], true);
    assert!(matches!(
        run_err(&registry, &mut context, "get_node", json!({"id": card_id})),
        ToolError::NodeNotFound(_)
    ));
    let undone_again = run(&registry, &mut context, "undo", json!({}));
    assert_eq!(undone_again["changed"], true);

    let selected = run(
        &registry,
        &mut context,
        "select_nodes",
        json!({"ids": [card_id, text_id]}),
    );
    assert_eq!(selected["ids"].as_array().unwrap().len(), 2);
    let cleared = run(&registry, &mut context, "select_nodes", json!({"ids": []}));
    assert!(cleared["ids"].as_array().unwrap().is_empty());
}

#[test]
fn read_only_tools_do_not_mutate_the_document() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design);
    let created = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "ellipse", "name": "Circle", "width": 64.0, "height": 64.0, "fill": "#336699"}),
    );
    let id = created["id"].as_str().unwrap().to_owned();
    let before = context.document().clone();
    let revision = context.document().revision();
    let undo_label = context.undo_label().map(str::to_owned);
    assert!(context.can_undo());

    for (name, args) in [
        ("document_info", json!({})),
        ("list_pages", json!({})),
        ("get_tree", json!({})),
        ("get_node", json!({"id": id})),
        ("find_nodes", json!({"query": "circle"})),
        ("get_selection", json!({})),
        ("server_info", json!({})),
        ("list_tools", json!({})),
        ("render_png", json!({"scale": 0.5})),
    ] {
        let _ = run(&registry, &mut context, name, args);
        assert_eq!(
            context.document(),
            &before,
            "tool {name} mutated the document"
        );
        assert_eq!(context.document().revision(), revision);
    }
    assert_eq!(context.undo_label().map(str::to_owned), undo_label);
    assert!(!context.can_redo());
}

#[test]
fn render_png_produces_valid_png_and_respects_limits() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design);
    let created = run(
        &registry,
        &mut context,
        "create_node",
        json!({
            "kind": "rectangle",
            "name": "Box",
            "width": 100.0,
            "height": 50.0,
            "fill": "#ff0000"
        }),
    );
    let node_id = created["id"].as_str().unwrap().to_owned();

    let rendered = run(&registry, &mut context, "render_png", json!({"scale": 1.0}));
    assert_eq!(rendered["width"], 100);
    assert_eq!(rendered["height"], 50);
    let data = rendered["image"]["base64"].as_str().unwrap();
    let png = STANDARD.decode(data).unwrap();
    assert!(png.starts_with(&PNG_SIGNATURE));
    assert_eq!(rendered["image"]["mime_type"], "image/png");

    let scaled = run(
        &registry,
        &mut context,
        "render_png",
        json!({"scale": 2.0, "node_id": node_id, "background": "#ffffff"}),
    );
    assert_eq!(scaled["width"], 200);
    assert_eq!(scaled["height"], 100);

    let small_limits = ToolLimits {
        max_render_pixels: 100,
        ..ToolLimits::default()
    };
    let mut limited = ToolContext::new(DocumentKind::Design).with_limits(small_limits);
    run(
        &registry,
        &mut limited,
        "create_node",
        json!({"kind": "rectangle", "width": 100.0, "height": 50.0, "fill": "#000000"}),
    );
    assert!(matches!(
        run_err(&registry, &mut limited, "render_png", json!({})),
        ToolError::LimitExceeded(_)
    ));
}

#[test]
fn file_policy_confines_writes_to_root() {
    let registry = registry();
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("out")).unwrap();
    let policy = PathPolicy::restricted(root.path()).unwrap();
    let mut context = ToolContext::new(DocumentKind::Design).with_path_policy(policy);
    run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "width": 16.0, "height": 16.0, "fill": "#123456"}),
    );
    let exported = run(
        &registry,
        &mut context,
        "export_png",
        json!({"output": "out/page.png"}),
    );
    assert_eq!(exported["width"], 16);
    assert!(root.path().join("out/page.png").exists());
    let bytes = std::fs::read(root.path().join("out/page.png")).unwrap();
    assert!(bytes.starts_with(&PNG_SIGNATURE));
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "export_png",
            json!({"output": "../escape.png"})
        ),
        ToolError::AccessDenied(_)
    ));
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "export_png",
            json!({"output": outside.path().join("escape.png").to_string_lossy()})
        ),
        ToolError::AccessDenied(_)
    ));

    #[cfg(unix)]
    {
        let link_dir = root.path().join("linked");
        std::os::unix::fs::symlink(outside.path(), &link_dir).unwrap();
        assert!(matches!(
            run_err(
                &registry,
                &mut context,
                "export_png",
                json!({"output": "linked/x.png"})
            ),
            ToolError::AccessDenied(_)
        ));
    }
}

#[test]
fn import_and_export_document_roundtrip() {
    let registry = registry();
    let fixture = fixture_path("slots.fig");
    let fixture_text = fixture.to_string_lossy().to_string();
    let mut context = ToolContext::new(DocumentKind::Design);
    let imported = run(
        &registry,
        &mut context,
        "import_document",
        json!({"path": fixture_text}),
    );
    assert_eq!(imported["kind"], "design");
    let node_count = imported["node_count"].as_u64().unwrap();
    assert!(node_count > 1);
    assert!(imported["page_count"].as_u64().unwrap() >= 1);

    let output_dir = tempfile::tempdir().unwrap();
    let fig_out = output_dir.path().join("out.fig");
    let jam_out = output_dir.path().join("out.jam");
    let fig_result = run(
        &registry,
        &mut context,
        "export_document",
        json!({"path": fig_out.to_string_lossy()}),
    );
    assert_eq!(fig_result["format"], "fig");
    assert!(fig_out.exists());
    let jam_result = run(
        &registry,
        &mut context,
        "export_document",
        json!({"path": jam_out.to_string_lossy(), "format": "jam"}),
    );
    assert_eq!(jam_result["format"], "jam");
    assert_eq!(jam_result["kind"], "board");
    assert!(jam_out.exists());

    let fig_doc = read_document(&std::fs::read(&fig_out).unwrap()).unwrap();
    assert_eq!(fig_doc.kind(), DocumentKind::Design);
    assert_eq!(fig_doc.node_count(), usize::try_from(node_count).unwrap());
    let jam_doc = read_document(&std::fs::read(&jam_out).unwrap()).unwrap();
    assert_eq!(jam_doc.kind(), DocumentKind::Board);

    let restricted_root = fixture.parent().unwrap();
    let policy = PathPolicy::restricted(restricted_root).unwrap();
    let mut restricted = ToolContext::new(DocumentKind::Design).with_path_policy(policy);
    let imported = run(
        &registry,
        &mut restricted,
        "import_document",
        json!({"path": "slots.fig"}),
    );
    assert_eq!(imported["kind"], "design");
    assert!(matches!(
        run_err(
            &registry,
            &mut restricted,
            "import_document",
            json!({"path": "../gold-preview.fig"})
        ),
        ToolError::AccessDenied(_)
    ));
}

#[test]
fn import_and_export_svg_document() {
    let registry = registry();
    let output_dir = tempfile::tempdir().unwrap();
    let svg_path = output_dir.path().join("input.svg");
    std::fs::write(
        &svg_path,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="60">
  <rect id="Card" x="5" y="6" width="40" height="20" fill="#ff0000"/>
  <circle id="Dot" cx="70" cy="30" r="8" fill="#00ff00"/>
</svg>"##,
    )
    .unwrap();
    let mut context = ToolContext::new(DocumentKind::Design);
    let imported = run(
        &registry,
        &mut context,
        "import_document",
        json!({"path": svg_path.to_string_lossy()}),
    );
    assert_eq!(imported["kind"], "design");
    assert!(imported["node_count"].as_u64().unwrap() > 2);
    assert_eq!(imported["page_count"], 1);

    let svg_out = output_dir.path().join("out.svg");
    let exported = run(
        &registry,
        &mut context,
        "export_document",
        json!({"path": svg_out.to_string_lossy()}),
    );
    assert_eq!(exported["format"], "svg");
    assert_eq!(exported["kind"], "svg");
    assert!(exported["bytes"].as_u64().unwrap() > 0);
    let svg_text = std::fs::read_to_string(&svg_out).unwrap();
    assert!(svg_text.contains("<svg"));
    assert!(svg_text.contains("Card"));
    let svg_bytes = std::fs::read(&svg_out).unwrap();
    let reimported = read_document(&svg_bytes).unwrap();
    assert!(reimported.node_count() > 2);

    let explicit_out = output_dir.path().join("explicit.out");
    let explicit = run(
        &registry,
        &mut context,
        "export_document",
        json!({"path": explicit_out.to_string_lossy(), "format": "svg"}),
    );
    assert_eq!(explicit["format"], "svg");
    assert!(explicit_out.exists());

    let fig_out = output_dir.path().join("out.fig");
    let fig = run(
        &registry,
        &mut context,
        "export_document",
        json!({"path": fig_out.to_string_lossy(), "format": "fig"}),
    );
    assert_eq!(fig["format"], "fig");
    let fig_doc = read_document(&std::fs::read(&fig_out).unwrap()).unwrap();
    assert_eq!(
        fig_doc.node_count(),
        usize::try_from(imported["node_count"].as_u64().unwrap()).unwrap()
    );
}

#[test]
fn import_and_export_psd_document() {
    let registry = registry();
    let root = tempfile::tempdir().unwrap();
    let input = root.path().join("input.psd");
    std::fs::write(&input, psd_bytes()).unwrap();
    let policy = PathPolicy::restricted(root.path()).unwrap();
    let mut context = ToolContext::new(DocumentKind::Design).with_path_policy(policy);

    let imported = run(
        &registry,
        &mut context,
        "import_document",
        json!({"path": "input.psd"}),
    );
    assert_eq!(imported["kind"], "design");
    assert_eq!(imported["page_count"], 1);
    assert!(imported["node_count"].as_u64().unwrap() > 1);
    assert!(
        context
            .document()
            .nodes()
            .any(|node| node.name.as_str() == "Card")
    );

    let exported = run(
        &registry,
        &mut context,
        "export_document",
        json!({"path": "out.psd"}),
    );
    assert_eq!(exported["format"], "psd");
    assert_eq!(exported["kind"], "psd");
    let out = root.path().join("out.psd");
    let bytes = std::fs::read(&out).unwrap();
    assert!(bytes.starts_with(b"8BPS"));
    assert_eq!(exported["bytes"].as_u64().unwrap(), bytes.len() as u64);
    let reread = read_document(&bytes).unwrap();
    assert_eq!(reread.kind(), DocumentKind::Design);
    assert!(reread.nodes().any(|node| node.name.as_str() == "Card"));
    assert!(reread.images().next().is_some());

    let psb_export = run(
        &registry,
        &mut context,
        "export_document",
        json!({"path": "out.psb"}),
    );
    assert_eq!(psb_export["format"], "psd");
    assert!(root.path().join("out.psb").exists());
    assert!(
        std::fs::read(root.path().join("out.psb"))
            .unwrap()
            .starts_with(b"8BPS")
    );

    let explicit = run(
        &registry,
        &mut context,
        "export_document",
        json!({"path": "explicit.bin", "format": "PSB"}),
    );
    assert_eq!(explicit["format"], "psd");
    assert!(
        std::fs::read(root.path().join("explicit.bin"))
            .unwrap()
            .starts_with(b"8BPS")
    );

    let unknown_format = run_err(
        &registry,
        &mut context,
        "export_document",
        json!({"path": "bad.bin", "format": "bmp"}),
    );
    assert!(matches!(
        unknown_format,
        ToolError::InvalidInput(message) if message.contains("unsupported document format")
    ));
    let unknown_extension = run_err(
        &registry,
        &mut context,
        "export_document",
        json!({"path": "out.unknown"}),
    );
    assert!(matches!(
        unknown_extension,
        ToolError::InvalidInput(message) if message.contains("cannot determine document format")
    ));
}

#[test]
fn apply_layout_computes_geometry_and_is_undoable() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design);
    let frame = run(
        &registry,
        &mut context,
        "create_node",
        json!({
            "kind": "frame",
            "name": "Row",
            "x": 10.0,
            "y": 10.0,
            "width": 300.0,
            "height": 100.0
        }),
    );
    let frame_id = frame["id"].as_str().unwrap().to_owned();
    let first = run(
        &registry,
        &mut context,
        "create_node",
        json!({
            "kind": "rectangle",
            "name": "A",
            "parent_id": frame_id,
            "width": 50.0,
            "height": 20.0,
            "fill": "#ff0000"
        }),
    );
    let first_id = first["id"].as_str().unwrap().to_owned();
    let second = run(
        &registry,
        &mut context,
        "create_node",
        json!({
            "kind": "rectangle",
            "name": "B",
            "parent_id": frame_id,
            "width": 60.0,
            "height": 30.0,
            "fill": "#00ff00"
        }),
    );
    let second_id = second["id"].as_str().unwrap().to_owned();

    let result = run(
        &registry,
        &mut context,
        "apply_layout",
        json!({
            "node_id": frame_id,
            "mode": "horizontal",
            "gap": 10.0,
            "padding": 5.0
        }),
    );
    assert_eq!(result["updated"], 2);
    let first_node = run(&registry, &mut context, "get_node", json!({"id": first_id}));
    assert_eq!(first_node["transform"]["x"], 5.0);
    assert_eq!(first_node["transform"]["y"], 5.0);
    let second_node = run(
        &registry,
        &mut context,
        "get_node",
        json!({"id": second_id}),
    );
    assert_eq!(second_node["transform"]["x"], 65.0);
    assert_eq!(second_node["transform"]["y"], 5.0);
    let frame_node = run(&registry, &mut context, "get_node", json!({"id": frame_id}));
    assert_eq!(frame_node["layout"]["mode"], "horizontal");

    let undone = run(&registry, &mut context, "undo", json!({}));
    assert_eq!(undone["changed"], true);
    let first_restored = run(&registry, &mut context, "get_node", json!({"id": first_id}));
    assert_eq!(first_restored["transform"]["x"], 0.0);
    let frame_restored = run(&registry, &mut context, "get_node", json!({"id": frame_id}));
    assert_eq!(frame_restored["layout"]["mode"], "none");
}

#[test]
fn invalid_arguments_and_unknown_tools_are_structured_errors() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design);

    let unknown = run_err(&registry, &mut context, "does_not_exist", json!({}));
    assert!(matches!(unknown, ToolError::UnknownTool(_)));
    assert_eq!(unknown.code(), -32602);

    let extra = run_err(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "unexpected": true}),
    );
    assert!(matches!(extra, ToolError::InvalidArguments { .. }));
    assert_eq!(extra.code(), -32602);

    let missing = run_err(&registry, &mut context, "create_node", json!({}));
    assert!(matches!(missing, ToolError::InvalidArguments { .. }));

    let bad_color = run_err(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "fill": "nope"}),
    );
    assert!(matches!(bad_color, ToolError::InvalidInput(_)));
    assert_eq!(bad_color.code(), -32602);

    let not_found = run_err(
        &registry,
        &mut context,
        "update_node",
        json!({"id": "n999(g0)", "name": "x"}),
    );
    assert!(matches!(not_found, ToolError::NodeNotFound(_)));

    let text_on_rect = run_err(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "text": "no"}),
    );
    assert!(matches!(text_on_rect, ToolError::InvalidInput(_)));

    let non_object = run_err(&registry, &mut context, "document_info", json!([1, 2]));
    assert!(matches!(non_object, ToolError::InvalidArguments { .. }));
}

#[test]
fn colors_and_collections_round_trip_through_helpers() {
    let color = crate::parse_color("#ff8000").unwrap();
    assert_eq!(color, Color::new(1.0, 128.0 / 255.0, 0.0, 1.0));
    assert_eq!(crate::format_color(Color::WHITE), "#ffffffff");
}

#[test]
fn find_nodes_filters_pages_and_case_insensitive_names() {
    let registry = registry();
    let mut doc = Document::new_named(DocumentKind::Design, "Search");
    let page_one = doc.default_page().unwrap();
    let frame = doc
        .create_node(Some(page_one), NodeKind::Frame, "Alpha Frame")
        .unwrap()
        .0;
    let child = doc
        .create_node(Some(frame), NodeKind::Rectangle, "alpha child")
        .unwrap()
        .0;
    let page_two = doc.create_page("Second").unwrap().0;
    doc.create_node(Some(page_two), NodeKind::Rectangle, "Alpha Other")
        .unwrap();
    let unicode = doc
        .create_node(Some(page_two), NodeKind::Rectangle, "ÄÖÜ")
        .unwrap()
        .0;
    let mut context = ToolContext::from_document(doc).unwrap();

    let first = run(
        &registry,
        &mut context,
        "find_nodes",
        json!({"query": "ALPHA", "page": page_one.to_string()}),
    );
    assert_eq!(first["total"], 2);
    assert_eq!(first["matches"][0]["id"], frame.to_string());
    assert_eq!(first["matches"][1]["id"], child.to_string());

    let second = run(
        &registry,
        &mut context,
        "find_nodes",
        json!({"query": "äöü", "page": page_two.to_string()}),
    );
    assert_eq!(second["total"], 1);
    assert_eq!(second["matches"][0]["id"], unicode.to_string());
}

#[test]
fn snapshot_capture_and_restore_resets_history() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design);
    run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "One"}),
    );
    let snapshot = context.snapshot();
    run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "Two"}),
    );
    assert_eq!(context.document().node_count(), 3);
    context.restore_snapshot(snapshot).unwrap();
    assert_eq!(context.document().node_count(), 2);
    assert!(!context.can_undo());
    assert!(!context.can_redo());
}
