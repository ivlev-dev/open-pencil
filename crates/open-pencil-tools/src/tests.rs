//! Tool crate tests.

use std::path::PathBuf;
use std::time::Duration;

use crate::{
    PathPolicy, TOOL_ACCESS_DENIED, TOOL_BUDGET_EXCEEDED, TOOL_EXECUTION_ERROR,
    TOOL_INVALID_PARAMS, TOOL_LIMIT_EXCEEDED, TOOL_TIMEOUT, ToolContext, ToolError,
    ToolExecutionOptions, ToolLimits, ToolRegistry,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use open_pencil_editor::EditorError;
use open_pencil_graph::{Color, Document, DocumentError, DocumentKind, NodeKind, Paint, Transform};
use open_pencil_io::{DocumentFormat, IoError, read_document, write_document_as};
use open_pencil_layout::LayoutError;
use open_pencil_render::RenderError;
use open_pencil_text::TextError;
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
        "list_variables",
        "create_variable_collection",
        "delete_variable_collection",
        "add_variable_mode",
        "create_variable",
        "delete_variable",
        "set_variable_value",
        "set_variable_alias",
        "resolve_variable",
        "bind_variable",
        "unbind_variable",
        "list_components",
        "create_component",
        "create_instance",
        "detach_instance",
        "swap_instance",
        "sync_instance",
        "reset_instance_overrides",
        "sync_component_instances",
        "create_page",
        "switch_page",
        "rename_page",
        "move_page",
        "duplicate_page",
        "delete_page",
        "copy_nodes_to_page",
        "group_nodes",
        "ungroup_nodes",
        "reorder_node",
        "bring_node_to_front",
        "send_node_to_back",
        "export_svg",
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
fn text_style_can_be_set_on_create_and_update() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design);
    let created = run(
        &registry,
        &mut context,
        "create_node",
        json!({
            "kind": "text",
            "name": "Headline",
            "text": "Hello",
            "style": {
                "font_family": "Inter",
                "font_size": 24.0,
                "font_weight": 600,
                "italic": true,
                "letter_spacing": 1.5,
                "line_height": 32.0,
                "align": "center",
                "vertical_align": "bottom",
                "wrap": "no_wrap",
                "auto_resize": "width_and_height"
            }
        }),
    );
    let id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(created["text"]["font_size"], 24.0);
    assert_eq!(created["text"]["font_weight"], 600);
    assert_eq!(created["text"]["italic"], true);
    assert_eq!(created["text"]["align"], "center");
    assert_eq!(created["text"]["vertical_align"], "bottom");
    assert_eq!(created["text"]["wrap"], "no_wrap");
    assert_eq!(created["text"]["auto_resize"], "width_and_height");

    let updated = run(
        &registry,
        &mut context,
        "update_node",
        json!({
            "id": id,
            "text": "Updated",
            "style": {"font_size": 14.0, "font_weight": 400, "align": "right"}
        }),
    );
    assert_eq!(updated["text"]["content"], "Updated");
    assert_eq!(updated["text"]["font_size"], 14.0);
    assert_eq!(updated["text"]["align"], "right");
    assert_eq!(updated["text"]["italic"], true);

    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "update_node",
            json!({"id": id, "style": {"font_size": -1.0}})
        ),
        ToolError::InvalidInput(_)
    ));
    let rect = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "Box"}),
    );
    let rect_id = rect["id"].as_str().unwrap().to_owned();
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "update_node",
            json!({"id": rect_id, "style": {"font_size": 12.0}})
        ),
        ToolError::InvalidInput(_)
    ));
}

#[test]
fn arrange_groups_ungroups_and_orders_nodes() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design);
    let first = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "A", "x": 0.0, "y": 0.0}),
    );
    let second = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "B", "x": 40.0, "y": 0.0}),
    );
    let first_id = first["id"].as_str().unwrap().to_owned();
    let second_id = second["id"].as_str().unwrap().to_owned();

    let grouped = run(
        &registry,
        &mut context,
        "group_nodes",
        json!({"node_ids": [first_id, second_id], "name": "Pair"}),
    );
    let group_id = grouped["group"].as_str().unwrap().to_owned();
    assert_eq!(grouped["name"], "Pair");
    let group = run(&registry, &mut context, "get_node", json!({"id": group_id}));
    assert_eq!(group["kind"], "group");

    let moved_front = run(
        &registry,
        &mut context,
        "bring_node_to_front",
        json!({"id": group_id}),
    );
    assert_eq!(moved_front["id"], group_id);
    let moved_back = run(
        &registry,
        &mut context,
        "send_node_to_back",
        json!({"id": group_id}),
    );
    assert_eq!(moved_back["id"], group_id);
    let reordered = run(
        &registry,
        &mut context,
        "reorder_node",
        json!({"id": group_id, "index": 0}),
    );
    assert_eq!(reordered["index"], 0);

    let ungrouped = run(
        &registry,
        &mut context,
        "ungroup_nodes",
        json!({"id": group_id}),
    );
    assert_eq!(ungrouped["children"].as_array().unwrap().len(), 2);
}

#[test]
fn pages_create_move_duplicate_copy_and_delete() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design);
    let pages = run(&registry, &mut context, "list_pages", json!({}));
    let first_page = pages["pages"][0]["id"].as_str().unwrap().to_owned();

    let second = run(
        &registry,
        &mut context,
        "create_page",
        json!({"name": "Second"}),
    );
    let second_page = second["id"].as_str().unwrap().to_owned();
    assert_eq!(second["name"], "Second");

    let shape = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "Card", "x": 25.0, "y": 35.0}),
    );
    let shape_id = shape["id"].as_str().unwrap().to_owned();

    let renamed = run(
        &registry,
        &mut context,
        "rename_page",
        json!({"id": second_page, "name": "Board"}),
    );
    assert_eq!(renamed["name"], "Board");

    let moved = run(
        &registry,
        &mut context,
        "move_page",
        json!({"id": second_page, "index": 0}),
    );
    assert_eq!(moved["order"], json!([second_page, first_page]));

    let copied = run(
        &registry,
        &mut context,
        "copy_nodes_to_page",
        json!({"node_ids": [shape_id], "page_id": first_page, "offset": 10.0}),
    );
    let copied_id = copied["ids"][0].as_str().unwrap().to_owned();
    let copied_node = run(
        &registry,
        &mut context,
        "get_node",
        json!({"id": copied_id}),
    );
    assert_eq!(copied_node["transform"]["x"], 35.0);
    assert_eq!(copied_node["transform"]["y"], 45.0);

    let duplicate = run(
        &registry,
        &mut context,
        "duplicate_page",
        json!({"id": second_page}),
    );
    let duplicate_id = duplicate["id"].as_str().unwrap().to_owned();
    assert_ne!(duplicate_id, second_page);
    let duplicate_page = run(&registry, &mut context, "list_pages", json!({}));
    assert_eq!(duplicate_page["pages"].as_array().unwrap().len(), 3);

    let switched = run(
        &registry,
        &mut context,
        "switch_page",
        json!({"id": first_page}),
    );
    assert_eq!(switched["current_page"], first_page);

    let deleted = run(
        &registry,
        &mut context,
        "delete_page",
        json!({"id": duplicate_id}),
    );
    assert_eq!(deleted["deleted"], duplicate_id);
    let after = run(&registry, &mut context, "list_pages", json!({}));
    assert_eq!(after["pages"].as_array().unwrap().len(), 2);

    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "switch_page",
            json!({"id": shape_id})
        ),
        ToolError::Editor(_)
    ));
}

#[test]
fn components_instances_swap_detach_sync_and_overrides() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design);

    let first = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "frame", "name": "Card", "width": 120.0, "height": 80.0}),
    );
    let first_id = first["id"].as_str().unwrap().to_owned();
    let component = run(
        &registry,
        &mut context,
        "create_component",
        json!({"node_ids": [first_id], "name": "Card/Master"}),
    );
    let component_id = component["component"]["id"].as_str().unwrap().to_owned();
    assert_eq!(component["component"]["kind"], "component");
    assert_eq!(component["component"]["name"], "Card/Master");

    let second = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "Tile", "width": 50.0, "height": 50.0}),
    );
    let second_id = second["id"].as_str().unwrap().to_owned();
    let other = run(
        &registry,
        &mut context,
        "create_component",
        json!({"node_ids": [second_id], "name": "Tile/Master"}),
    );
    let other_id = other["component"]["id"].as_str().unwrap().to_owned();

    let instance = run(
        &registry,
        &mut context,
        "create_instance",
        json!({"component_id": component_id, "x": 30.0, "y": 40.0}),
    );
    let instance_id = instance["instance"]["id"].as_str().unwrap().to_owned();
    assert_eq!(instance["instance"]["kind"], "instance");
    assert_eq!(instance["instance"]["component_id"], component_id);
    assert_eq!(instance["instance"]["x"], 30.0);

    let listed = run(&registry, &mut context, "list_components", json!({}));
    assert_eq!(listed["count"], 3);

    let swapped = run(
        &registry,
        &mut context,
        "swap_instance",
        json!({"id": instance_id, "component_id": other_id}),
    );
    assert_eq!(swapped["instance"]["component_id"], other_id);

    let synced = run(
        &registry,
        &mut context,
        "sync_instance",
        json!({"id": instance_id}),
    );
    assert_eq!(synced["instance"]["component_id"], other_id);

    let reset = run(
        &registry,
        &mut context,
        "reset_instance_overrides",
        json!({"id": instance_id}),
    );
    assert_eq!(reset["instance"]["override_count"], 0);

    let synced_all = run(
        &registry,
        &mut context,
        "sync_component_instances",
        json!({"component_id": other_id}),
    );
    assert_eq!(synced_all["synced"], 1);

    let detached = run(
        &registry,
        &mut context,
        "detach_instance",
        json!({"id": instance_id}),
    );
    assert_eq!(detached["node"]["kind"], "frame");
    assert!(detached["node"]["component_id"].is_null());

    let detached_id = detached["node"]["id"].as_str().unwrap().to_owned();
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "create_instance",
            json!({"component_id": detached_id})
        ),
        ToolError::Document(_)
    ));
}

#[test]
fn variables_collections_modes_values_aliases_and_bindings() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design);

    let node = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "Hero", "width": 100.0, "height": 50.0}),
    );
    let node_id = node["id"].as_str().unwrap().to_owned();

    let created_collection = run(
        &registry,
        &mut context,
        "create_variable_collection",
        json!({"name": "Brand"}),
    );
    let collection_id = created_collection["collection"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let default_mode = created_collection["collection"]["default_mode"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(created_collection["collection"]["name"], "Brand");

    let added_mode = run(
        &registry,
        &mut context,
        "add_variable_mode",
        json!({"collection_id": collection_id, "name": "Dark"}),
    );
    let dark_mode = added_mode["mode"]["id"].as_str().unwrap().to_owned();

    let color = run(
        &registry,
        &mut context,
        "create_variable",
        json!({
            "collection_id": collection_id,
            "name": "brand/color",
            "type": "color",
            "value": "#2563eb",
            "description": "Primary brand color"
        }),
    );
    let color_id = color["variable"]["id"].as_str().unwrap().to_owned();
    assert_eq!(color["variable"]["type"], "color");
    assert_eq!(color["variable"]["description"], "Primary brand color");
    assert_eq!(
        color["variable"]["values_by_mode"][&default_mode]["value"],
        "#2563ebff"
    );

    let updated = run(
        &registry,
        &mut context,
        "set_variable_value",
        json!({"id": color_id, "mode_id": dark_mode, "value": "#60a5fa"}),
    );
    assert_eq!(
        updated["variable"]["values_by_mode"][&dark_mode]["value"],
        "#60a5faff"
    );

    let radius = run(
        &registry,
        &mut context,
        "create_variable",
        json!({
            "collection_id": collection_id,
            "name": "radius",
            "type": "float",
            "value": 12.0
        }),
    );
    let radius_id = radius["variable"]["id"].as_str().unwrap().to_owned();
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "set_variable_alias",
            json!({"id": radius_id, "mode_id": dark_mode, "target_id": color_id})
        ),
        ToolError::Document(_)
    ));
    let alias_variable = run(
        &registry,
        &mut context,
        "create_variable",
        json!({
            "collection_id": collection_id,
            "name": "brand/alias",
            "type": "color"
        }),
    );
    let alias_id = alias_variable["variable"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let alias = run(
        &registry,
        &mut context,
        "set_variable_alias",
        json!({"id": alias_id, "mode_id": dark_mode, "target_id": color_id}),
    );
    assert_eq!(
        alias["variable"]["values_by_mode"][&dark_mode]["kind"],
        "alias"
    );
    let resolved_alias = run(
        &registry,
        &mut context,
        "resolve_variable",
        json!({"id": alias_id, "mode_id": dark_mode}),
    );
    assert_eq!(resolved_alias["value"]["value"], "#60a5faff");

    let bound = run(
        &registry,
        &mut context,
        "bind_variable",
        json!({
            "node_id": node_id,
            "key": "fills.0.color",
            "variable_id": color_id
        }),
    );
    assert_eq!(bound["key"], "fills.0.color");
    let resolved = run(
        &registry,
        &mut context,
        "resolve_variable",
        json!({"id": color_id, "node_id": node_id}),
    );
    assert_eq!(resolved["id"], color_id);

    let listed = run(&registry, &mut context, "list_variables", json!({}));
    assert_eq!(listed["collections"].as_array().unwrap().len(), 1);
    assert_eq!(listed["variables"].as_array().unwrap().len(), 3);

    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "bind_variable",
            json!({"node_id": node_id, "key": "opacity", "variable_id": color_id})
        ),
        ToolError::Document(_)
    ));

    let unbound = run(
        &registry,
        &mut context,
        "unbind_variable",
        json!({"node_id": node_id, "key": "fills.0.color"}),
    );
    assert_eq!(unbound["key"], "fills.0.color");

    let undone = run(&registry, &mut context, "undo", json!({}));
    assert_eq!(undone["changed"], true);
    let parsed_node = crate::parse_node_id(context.document(), &node_id).unwrap();
    assert!(
        context
            .document()
            .get(parsed_node)
            .unwrap()
            .bound_variables
            .contains_key("fills.0.color")
    );

    let deleted = run(
        &registry,
        &mut context,
        "delete_variable",
        json!({"id": radius_id}),
    );
    assert_eq!(deleted["deleted"], radius_id);
    let deleted_collection = run(
        &registry,
        &mut context,
        "delete_variable_collection",
        json!({"id": collection_id}),
    );
    assert_eq!(deleted_collection["deleted"], collection_id);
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
fn export_svg_tool_writes_svg_with_padding_and_background() {
    let registry = registry();
    let dir = tempfile::tempdir().unwrap();
    let mut context = ToolContext::new(DocumentKind::Design)
        .with_path_policy(PathPolicy::restricted(dir.path()).unwrap());
    run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "Card", "x": 10.0, "y": 20.0, "width": 80.0, "height": 40.0, "fill": "#ff0000"}),
    );
    let result = run(
        &registry,
        &mut context,
        "export_svg",
        json!({"output": "card.svg", "padding": 8.0, "background": "#ffffff"}),
    );
    let path = result["path"].as_str().unwrap();
    assert!(result["bytes"].as_u64().unwrap() > 0);
    let svg = std::fs::read_to_string(path).unwrap();
    assert!(svg.contains("<svg"));
    assert!(svg.contains("width=\"96\""));
    assert!(svg.contains("height=\"56\""));
    assert!(svg.contains("#ff0000"));
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "export_svg",
            json!({"output": "bad.svg", "padding": -1.0})
        ),
        ToolError::InvalidInput(_)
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

#[test]
fn registry_exposes_extended_parity_tools() {
    let registry = registry();
    assert!(
        registry.len() >= 110,
        "expected at least 110 tools, got {}",
        registry.len()
    );
    let names = registry.names();
    for expected in [
        "set_fill",
        "set_image_fill",
        "set_stroke",
        "set_effects",
        "set_blend_mode",
        "set_mask",
        "set_radius",
        "set_opacity",
        "set_rotation",
        "set_visible",
        "set_locked",
        "set_clip_content",
        "get_bounds",
        "get_ancestors",
        "arrange",
        "get_viewport",
        "set_viewport",
        "zoom_to_fit",
        "get_current_page",
        "get_page_tree",
        "select_all",
        "set_text",
        "set_font",
        "set_text_properties",
        "list_available_fonts",
        "get_font_status",
        "clone_nodes",
        "delete_nodes",
        "flatten_nodes",
        "reparent_node",
        "replace_node",
        "batch_update",
        "convert_to_components",
        "combine_as_variants",
        "export_component_map",
        "analyze_colors",
        "analyze_typography",
        "analyze_spacing",
        "analyze_clusters",
        "analyze_overlaps",
        "lint",
        "lint_fix",
        "describe",
        "calc",
        "export_design_tokens",
        "import_design_tokens",
        "get_variable",
        "get_collection",
        "list_collections",
        "get_variable_modes",
        "set_variable_mode",
        "set_variables",
        "get_bindings",
        "set_node_variable_mode",
        "update_variable",
        "update_collection",
        "remove_variable_mode",
        "set_default_variable_mode",
    ] {
        assert!(names.contains(&expected), "missing tool {expected}");
    }
}

#[test]
fn paint_effect_and_design_state_tools_apply_and_validate() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design);
    let created = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "Box", "width": 80.0, "height": 40.0}),
    );
    let id = created["id"].as_str().unwrap().to_owned();

    let solid = run(
        &registry,
        &mut context,
        "set_fill",
        json!({"id": id, "color": "#ff0000", "opacity": 0.5}),
    );
    assert_eq!(solid["count"], 1);
    assert_eq!(solid["fills"][0]["kind"]["solid"]["r"], 1.0);
    assert_eq!(solid["fills"][0]["opacity"], 0.5);

    let gradient = run(
        &registry,
        &mut context,
        "set_fill",
        json!({
            "id": id,
            "paints": [{
                "type": "linear_gradient",
                "stops": [
                    {"position": 0.0, "color": "#000000"},
                    {"position": 1.0, "color": "#ffffff"}
                ]
            }]
        }),
    );
    assert_eq!(
        gradient["fills"][0]["kind"]["linear_gradient"]["stops"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "set_fill",
            json!({"id": id, "color": "#000000", "paints": []})
        ),
        ToolError::InvalidInput(_)
    ));
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "set_fill",
            json!({"id": id, "paints": [{"type": "linear_gradient", "stops": []}]})
        ),
        ToolError::InvalidInput(_)
    ));
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "set_fill",
            json!({"id": id, "color": "#000000", "unknown": true})
        ),
        ToolError::InvalidArguments { .. }
    ));

    let cleared = run(
        &registry,
        &mut context,
        "set_fill",
        json!({"id": id, "clear": true}),
    );
    assert_eq!(cleared["count"], 0);

    let image = run(
        &registry,
        &mut context,
        "set_image_fill",
        json!({"id": id, "image_ref": "asset:hero", "scale_mode": "fit", "replace_existing": false}),
    );
    assert_eq!(image["count"], 1);
    assert_eq!(image["fills"][0]["kind"]["image"]["scale_mode"], "fit");
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "set_image_fill",
            json!({"id": id, "image_ref": ""})
        ),
        ToolError::InvalidInput(_)
    ));

    let stroke = run(
        &registry,
        &mut context,
        "set_stroke",
        json!({
            "id": id,
            "color": "#00ff00",
            "weight": 2.0,
            "align": "inside",
            "cap": "round",
            "join": "bevel",
            "dash_pattern": [4.0, 2.0]
        }),
    );
    assert_eq!(stroke["count"], 1);
    assert_eq!(stroke["strokes"][0]["weight"], 2.0);
    assert_eq!(stroke["strokes"][0]["align"], "inside");
    assert_eq!(stroke["strokes"][0]["cap"], "round");
    assert_eq!(stroke["strokes"][0]["join"], "bevel");
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "set_stroke",
            json!({"id": id, "color": "#000000", "weight": -1.0})
        ),
        ToolError::InvalidInput(_)
    ));

    let effects = run(
        &registry,
        &mut context,
        "set_effects",
        json!({
            "id": id,
            "effects": [
                {"type": "drop_shadow", "color": "#00000080", "offset_x": 2.0, "offset_y": 4.0, "blur": 8.0, "spread": 1.0},
                {"type": "layer_blur", "radius": 3.0, "visible": false}
            ]
        }),
    );
    assert_eq!(effects["count"], 2);
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "set_effects",
            json!({"id": id, "effects": [{"type": "layer_blur", "radius": -1.0}]})
        ),
        ToolError::InvalidInput(_)
    ));

    let blend = run(
        &registry,
        &mut context,
        "set_blend_mode",
        json!({"id": id, "blend_mode": "multiply"}),
    );
    assert_eq!(blend["blend_mode"], "multiply");

    let mask = run(
        &registry,
        &mut context,
        "set_mask",
        json!({"id": id, "mask_type": "luminance"}),
    );
    assert_eq!(mask["is_mask"], true);
    assert_eq!(mask["mask_type"], "luminance");

    let radius = run(
        &registry,
        &mut context,
        "set_radius",
        json!({"id": id, "radius": 8.0, "top_left": 2.0}),
    );
    assert_eq!(radius["corner_radius"]["top_left"], 2.0);
    assert_eq!(radius["corner_radius"]["bottom_right"], 8.0);
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "set_radius",
            json!({"id": id, "radius": -1.0})
        ),
        ToolError::InvalidInput(_)
    ));

    assert_eq!(
        run(
            &registry,
            &mut context,
            "set_opacity",
            json!({"id": id, "opacity": 0.5})
        )["opacity"],
        0.5
    );
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "set_opacity",
            json!({"id": id, "opacity": 2.0})
        ),
        ToolError::InvalidInput(_)
    ));
    assert_eq!(
        run(
            &registry,
            &mut context,
            "set_rotation",
            json!({"id": id, "rotation": 30.0})
        )["rotation"],
        30.0
    );
    assert_eq!(
        run(
            &registry,
            &mut context,
            "set_visible",
            json!({"id": id, "visible": false})
        )["visible"],
        false
    );
    assert_eq!(
        run(
            &registry,
            &mut context,
            "set_locked",
            json!({"id": id, "locked": true})
        )["locked"],
        true
    );
    assert_eq!(
        run(
            &registry,
            &mut context,
            "set_clip_content",
            json!({"id": id, "clip_content": true})
        )["clip_content"],
        true
    );
    let node = run(&registry, &mut context, "get_node", json!({"id": id}));
    assert_eq!(node["opacity"], 0.5);
    assert_eq!(node["transform"]["rotation"], 30.0);
    assert_eq!(node["visible"], false);
    assert_eq!(node["locked"], true);
    assert_eq!(node["blend_mode"], "multiply");

    let undone = run(&registry, &mut context, "undo", json!({}));
    assert_eq!(undone["changed"], true);
}

#[test]
fn text_font_and_viewport_tools_work() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design);
    let created = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "text", "name": "Greeting", "text": "Hello", "x": 10.0, "y": 20.0}),
    );
    let id = created["id"].as_str().unwrap().to_owned();

    let updated = run(
        &registry,
        &mut context,
        "set_text",
        json!({"id": id, "text": "Hello world", "style": {"font_size": 18.0, "align": "center"}}),
    );
    assert_eq!(updated["text"]["content"], "Hello world");
    assert_eq!(updated["text"]["font_size"], 18.0);
    assert_eq!(updated["text"]["align"], "center");

    let font = run(
        &registry,
        &mut context,
        "set_font",
        json!({"id": id, "font_family": "DefinitelyMissingFontXYZ", "font_size": 22.0, "font_weight": 700, "italic": true}),
    );
    assert_eq!(font["font_family"], "DefinitelyMissingFontXYZ");
    assert_eq!(font["font_size"], 22.0);
    assert_eq!(font["font_weight"], 700);
    assert_eq!(font["italic"], true);
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "set_font",
            json!({"id": id, "font_weight": 0})
        ),
        ToolError::InvalidInput(_)
    ));

    let properties = run(
        &registry,
        &mut context,
        "set_text_properties",
        json!({
            "id": id,
            "align": "right",
            "vertical_align": "center",
            "wrap": "no_wrap",
            "auto_resize": "height",
            "line_height": 26.0,
            "letter_spacing": 0.5
        }),
    );
    assert_eq!(properties["text"]["align"], "right");
    assert_eq!(properties["text"]["vertical_align"], "center");
    assert_eq!(properties["text"]["wrap"], "no_wrap");
    assert_eq!(properties["text"]["auto_resize"], "height");
    assert_eq!(properties["text"]["line_height"], 26.0);
    let cleared = run(
        &registry,
        &mut context,
        "set_text_properties",
        json!({"id": id, "clear_line_height": true}),
    );
    assert!(cleared["text"]["line_height"].is_null());

    let rect = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "NotText"}),
    );
    let rect_id = rect["id"].as_str().unwrap().to_owned();
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "set_text",
            json!({"id": rect_id, "text": "no"})
        ),
        ToolError::InvalidInput(_)
    ));
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "set_text_properties",
            json!({"id": id})
        ),
        ToolError::InvalidInput(_)
    ));

    let status = run(
        &registry,
        &mut context,
        "get_font_status",
        json!({"scope": "document"}),
    );
    assert_eq!(status["faithful"], false);
    assert!(
        status["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|issue| issue["family"] == "DefinitelyMissingFontXYZ")
    );
    let filtered = run(
        &registry,
        &mut context,
        "get_font_status",
        json!({"family": "missingfont", "scope": "document"}),
    );
    assert_eq!(filtered["faces"].as_array().unwrap().len(), 1);

    let fonts = run(
        &registry,
        &mut context,
        "list_available_fonts",
        json!({"limit": 3}),
    );
    assert!(fonts["count"].as_u64().unwrap() <= 3);
    assert!(fonts["truncated"].is_boolean());
    let none = run(
        &registry,
        &mut context,
        "list_available_fonts",
        json!({"family": "zzzz-no-such-family-zzzz"}),
    );
    assert_eq!(none["count"], 0);

    let page = run(&registry, &mut context, "get_current_page", json!({}));
    let page_id = page["id"].as_str().unwrap().to_owned();
    assert_eq!(page["name"], "Page 1");
    assert_eq!(page["index"], 0);
    let tree = run(
        &registry,
        &mut context,
        "get_page_tree",
        json!({"depth": 1}),
    );
    assert_eq!(tree["page"], page_id);
    assert!(tree["tree"]["children"].as_array().unwrap().len() >= 2);

    let viewport = run(&registry, &mut context, "get_viewport", json!({}));
    assert_eq!(viewport["zoom"], 1.0);
    let updated_viewport = run(
        &registry,
        &mut context,
        "set_viewport",
        json!({"pan_x": 12.0, "pan_y": -4.0, "zoom": 2.0}),
    );
    assert_eq!(updated_viewport["pan_x"], 12.0);
    assert_eq!(updated_viewport["zoom"], 2.0);
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "set_viewport",
            json!({"zoom": 0.0})
        ),
        ToolError::InvalidInput(_)
    ));
    assert!(matches!(
        run_err(&registry, &mut context, "set_viewport", json!({})),
        ToolError::InvalidInput(_)
    ));
    let fitted = run(
        &registry,
        &mut context,
        "zoom_to_fit",
        json!({"viewport_width": 400.0, "viewport_height": 300.0, "target": "page"}),
    );
    assert!(fitted["zoom"].as_f64().unwrap() > 0.0);
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "zoom_to_fit",
            json!({"viewport_width": 0.0, "viewport_height": 300.0})
        ),
        ToolError::InvalidInput(_)
    ));

    run(&registry, &mut context, "select_nodes", json!({"ids": []}));
    let selected = run(&registry, &mut context, "select_all", json!({}));
    assert!(selected["ids"].as_array().unwrap().len() >= 2);
}

#[test]
fn structure_batch_and_component_map_tools_work() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design);
    let frame = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "frame", "name": "Frame", "x": 10.0, "y": 20.0, "width": 100.0, "height": 100.0}),
    );
    let frame_id = frame["id"].as_str().unwrap().to_owned();
    let child = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "Child", "parent_id": frame_id, "x": 5.0, "y": 5.0, "width": 20.0, "height": 20.0, "fill": "#ff0000"}),
    );
    let child_id = child["id"].as_str().unwrap().to_owned();

    let bounds = run(
        &registry,
        &mut context,
        "get_bounds",
        json!({"id": child_id}),
    );
    assert_eq!(bounds["bounds"]["x"], 15.0);
    assert_eq!(bounds["bounds"]["y"], 25.0);
    let union = run(
        &registry,
        &mut context,
        "get_bounds",
        json!({"ids": [frame_id, child_id]}),
    );
    assert_eq!(union["count"], 2);
    assert_eq!(union["bounds"]["x"], 10.0);
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "get_bounds",
            json!({"id": "missing"})
        ),
        ToolError::InvalidInput(_) | ToolError::NodeNotFound(_)
    ));
    let ancestors = run(
        &registry,
        &mut context,
        "get_ancestors",
        json!({"id": child_id}),
    );
    assert!(
        ancestors["ancestors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["id"] == frame_id)
    );

    let cloned = run(
        &registry,
        &mut context,
        "clone_nodes",
        json!({"ids": [child_id], "offset_x": 5.0, "offset_y": 7.0}),
    );
    assert_eq!(cloned["count"], 1);
    let clone_id = cloned["ids"][0].as_str().unwrap().to_owned();
    let clone_node = run(&registry, &mut context, "get_node", json!({"id": clone_id}));
    assert_eq!(clone_node["transform"]["x"], 10.0);
    assert_eq!(clone_node["transform"]["y"], 12.0);
    assert_eq!(clone_node["parent"], frame_id);

    let page_id = run(&registry, &mut context, "get_current_page", json!({}))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reparented = run(
        &registry,
        &mut context,
        "reparent_node",
        json!({"id": child_id, "parent_id": page_id}),
    );
    assert_eq!(reparented["parent_id"], page_id);
    let after_reparent = run(&registry, &mut context, "get_node", json!({"id": child_id}));
    assert_eq!(after_reparent["transform"]["x"], 15.0);
    assert_eq!(after_reparent["transform"]["y"], 25.0);
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "reparent_node",
            json!({"id": page_id, "parent_id": frame_id})
        ),
        ToolError::InvalidInput(_)
    ));

    let flatten_child = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "Inside", "parent_id": frame_id, "x": 30.0, "y": 40.0, "width": 10.0, "height": 10.0}),
    );
    let flatten_child_id = flatten_child["id"].as_str().unwrap().to_owned();
    let flattened = run(
        &registry,
        &mut context,
        "flatten_nodes",
        json!({"ids": [frame_id]}),
    );
    assert_eq!(flattened["count"], 1);
    assert!(
        flattened["released"]
            .as_array()
            .unwrap()
            .contains(&json!(flatten_child_id))
    );
    let released = run(
        &registry,
        &mut context,
        "get_node",
        json!({"id": flatten_child_id}),
    );
    assert_eq!(released["parent"], page_id);
    assert_eq!(released["transform"]["x"], 40.0);
    assert_eq!(released["transform"]["y"], 60.0);

    let template = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "Template", "x": 70.0, "y": 80.0, "width": 30.0, "height": 30.0, "fill": "#00ff00"}),
    );
    let template_id = template["id"].as_str().unwrap().to_owned();
    let replaced = run(
        &registry,
        &mut context,
        "replace_node",
        json!({"id": clone_id, "source_id": template_id, "name": "Replaced"}),
    );
    let replacement_id = replaced["id"].as_str().unwrap().to_owned();
    assert_ne!(replacement_id, clone_id);
    assert_eq!(replaced["name"], "Replaced");
    assert_eq!(replaced["transform"]["x"], 20.0);
    assert_eq!(replaced["transform"]["y"], 32.0);
    assert!(matches!(
        run_err(&registry, &mut context, "get_node", json!({"id": clone_id})),
        ToolError::NodeNotFound(_)
    ));
    let ellipse = run(
        &registry,
        &mut context,
        "replace_node",
        json!({"id": template_id, "kind": "ellipse", "name": "Dot"}),
    );
    assert_eq!(ellipse["kind"], "ellipse");
    assert_eq!(ellipse["name"], "Dot");
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "replace_node",
            json!({"id": replacement_id})
        ),
        ToolError::InvalidInput(_)
    ));

    let container = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "frame", "name": "Layout", "x": 200.0, "y": 0.0, "width": 200.0, "height": 100.0}),
    );
    let container_id = container["id"].as_str().unwrap().to_owned();
    let batched = run(
        &registry,
        &mut context,
        "batch_update",
        json!({
            "operations": [
                {"id": replacement_id, "props": {"opacity": 0.5, "name": "Renamed", "visible": false, "blend_mode": "screen"}},
                {"id": container_id, "props": {"spacing": 8.0, "padding": 12.0, "direction": "horizontal", "align": "center", "sizing_horizontal": "hug"}}
            ]
        }),
    );
    assert_eq!(batched["updated"], 2);
    let renamed = run(
        &registry,
        &mut context,
        "get_node",
        json!({"id": replacement_id}),
    );
    assert_eq!(renamed["name"], "Renamed");
    assert_eq!(renamed["opacity"], 0.5);
    assert_eq!(renamed["blend_mode"], "screen");
    let layout = run(
        &registry,
        &mut context,
        "get_node",
        json!({"id": container_id}),
    );
    assert_eq!(layout["layout"]["mode"], "horizontal");
    assert_eq!(layout["layout"]["gap"], 8.0);
    assert_eq!(layout["layout"]["padding"]["top"], 12.0);

    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "batch_update",
            json!({
                "operations": [
                    {"id": replacement_id, "props": {"opacity": 0.9}},
                    {"id": container_id, "props": {"opacity": 2.0}}
                ]
            })
        ),
        ToolError::InvalidInput(_)
    ));
    let unchanged = run(
        &registry,
        &mut context,
        "get_node",
        json!({"id": replacement_id}),
    );
    assert_eq!(unchanged["opacity"], 0.5);
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "batch_update",
            json!({"operations": []})
        ),
        ToolError::InvalidInput(_)
    ));
    let many: Vec<Value> = (0..2001)
        .map(|_| json!({"id": replacement_id, "props": {"opacity": 0.5}}))
        .collect();
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "batch_update",
            json!({"operations": many})
        ),
        ToolError::LimitExceeded(_)
    ));

    let removed = run(
        &registry,
        &mut context,
        "delete_nodes",
        json!({"ids": [ellipse["id"], released["id"]]}),
    );
    assert_eq!(removed["count"], 2);
    assert!(matches!(
        run_err(&registry, &mut context, "delete_nodes", json!({"ids": []})),
        ToolError::InvalidInput(_)
    ));

    let component = run(
        &registry,
        &mut context,
        "convert_to_components",
        json!({"ids": [replacement_id], "name": "Card"}),
    );
    assert_eq!(component["converted"][0]["kind"], "component");
    assert_eq!(component["converted"][0]["name"], "Card");
    let instance = run(
        &registry,
        &mut context,
        "create_instance",
        json!({"component_id": replacement_id}),
    );
    assert_eq!(instance["instance"]["component_id"], replacement_id);

    let other = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "Variant", "x": 300.0, "y": 0.0}),
    );
    let other_id = other["id"].as_str().unwrap().to_owned();
    let variants = run(
        &registry,
        &mut context,
        "combine_as_variants",
        json!({"ids": [replacement_id, other_id], "name": "Card Variants"}),
    );
    let set_id = variants["component_set"]["id"].as_str().unwrap().to_owned();
    assert_eq!(variants["component_set"]["name"], "Card Variants");
    let variant_node = run(&registry, &mut context, "get_node", json!({"id": other_id}));
    assert_eq!(variant_node["component_set_id"], set_id);

    let map = run(&registry, &mut context, "export_component_map", json!({}));
    assert!(map["component_count"].as_u64().unwrap() >= 2);
    assert!(map["instance_count"].as_u64().unwrap() >= 1);
    assert!(map["component_set_count"].as_u64().unwrap() >= 1);
}

#[test]
fn analysis_lint_describe_and_calc_tools_work() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design);
    let page_id = run(&registry, &mut context, "get_current_page", json!({}))["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let collection = run(
        &registry,
        &mut context,
        "create_variable_collection",
        json!({"name": "Palette"}),
    );
    let collection_id = collection["collection"]["id"].as_str().unwrap().to_owned();
    let brand = run(
        &registry,
        &mut context,
        "create_variable",
        json!({"collection_id": collection_id, "name": "brand", "type": "color", "value": "#ff0000"}),
    );
    let brand_id = brand["variable"]["id"].as_str().unwrap().to_owned();

    let empty_name = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "", "x": 0.0, "y": 0.0, "width": 50.0, "height": 50.0, "fill": "#ff0000"}),
    );
    let empty_name_id = empty_name["id"].as_str().unwrap().to_owned();
    let second = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "Dup", "x": 60.0, "y": 0.0, "width": 50.0, "height": 50.0, "fill": "#fe0000"}),
    );
    let second_id = second["id"].as_str().unwrap().to_owned();
    let third = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "Dup", "x": 0.0, "y": 120.0, "width": 50.0, "height": 50.0, "fill": "#00000000"}),
    );
    let third_id = third["id"].as_str().unwrap().to_owned();
    let zero = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "ellipse", "name": "Zero", "x": 300.0, "y": 0.0, "width": 0.0, "height": 10.0}),
    );
    let zero_id = zero["id"].as_str().unwrap().to_owned();
    let text = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "text", "name": "Tiny", "text": "Hello", "x": 400.0, "y": 0.0, "style": {"font_size": 8.0, "font_family": "Inter"}}),
    );
    let text_id = text["id"].as_str().unwrap().to_owned();
    let overlap_a = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "OverlapA", "x": 500.0, "y": 0.0, "width": 50.0, "height": 50.0, "fill": "#111111"}),
    );
    let overlap_b = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "OverlapB", "x": 525.0, "y": 25.0, "width": 50.0, "height": 50.0, "fill": "#222222"}),
    );

    let colors = run(
        &registry,
        &mut context,
        "analyze_colors",
        json!({"include_similar": true, "threshold": 10.0}),
    );
    assert_eq!(
        colors["unique_colors"].as_u64().unwrap(),
        colors["colors"].as_array().unwrap().len() as u64
    );
    assert!(
        colors["colors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|color| color["hex"] == "#ff0000ff")
    );
    assert!(
        colors["similar_clusters"]
            .as_array()
            .unwrap()
            .iter()
            .any(|cluster| cluster["colors"].as_array().unwrap().len() >= 2)
    );
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "analyze_colors",
            json!({"threshold": 300.0})
        ),
        ToolError::InvalidInput(_)
    ));

    let typography = run(&registry, &mut context, "analyze_typography", json!({}));
    assert_eq!(typography["text_node_count"], 1);
    assert_eq!(typography["styles"][0]["font_size"], 8.0);
    assert_eq!(typography["families"][0]["family"], "Inter");

    let spacing = run(&registry, &mut context, "analyze_spacing", json!({}));
    assert!(spacing["total_gaps"].as_u64().unwrap() >= 1);
    assert!(
        spacing["common_gaps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|gap| gap["value"] == 10.0)
    );
    assert!(!spacing["samples"].as_array().unwrap().is_empty());

    let clusters = run(
        &registry,
        &mut context,
        "analyze_clusters",
        json!({"distance": 100.0}),
    );
    assert!(clusters["total_clusters"].as_u64().unwrap() >= 1);
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "analyze_clusters",
            json!({"distance": -1.0})
        ),
        ToolError::InvalidInput(_)
    ));

    let overlaps = run(&registry, &mut context, "analyze_overlaps", json!({}));
    assert!(overlaps["total"].as_u64().unwrap() >= 1);
    assert!(
        overlaps["overlaps"][0]["intersection"]["width"]
            .as_f64()
            .unwrap()
            > 0.0
    );
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "analyze_overlaps",
            json!({"min_overlap": -1.0})
        ),
        ToolError::InvalidInput(_)
    ));

    let lint = run(&registry, &mut context, "lint", json!({"limit": 100}));
    let issues = lint["issues"].as_array().unwrap();
    for rule in [
        "empty_name",
        "duplicate_name",
        "zero_size",
        "tiny_text",
        "transparent_fill",
        "unbound_color",
    ] {
        assert!(
            issues.iter().any(|issue| issue["rule"] == rule),
            "missing lint issue {rule}"
        );
    }
    assert!(lint["errors"].as_u64().unwrap() >= 1);
    assert!(lint["fixable"].as_u64().unwrap() >= 3);
    let limited = run(&registry, &mut context, "lint", json!({"limit": 1}));
    assert_eq!(limited["count"], 1);
    assert_eq!(limited["truncated"], true);
    let filtered = run(
        &registry,
        &mut context,
        "lint",
        json!({"rules": ["unbound_color"]}),
    );
    assert!(
        filtered["issues"]
            .as_array()
            .unwrap()
            .iter()
            .all(|issue| issue["rule"] == "unbound_color")
    );

    let before_dry = context.document().clone();
    let dry = run(
        &registry,
        &mut context,
        "lint_fix",
        json!({"dry_run": true}),
    );
    assert_eq!(dry["applied"], 0);
    assert!(dry["would_fix"].as_u64().unwrap() >= 3);
    assert_eq!(context.document(), &before_dry);
    let fixed = run(&registry, &mut context, "lint_fix", json!({}));
    assert!(fixed["applied"].as_u64().unwrap() >= 3);
    let after = run(&registry, &mut context, "lint", json!({}));
    assert!(
        !after["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|issue| issue["rule"] == "empty_name")
    );
    assert!(
        !after["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|issue| issue["rule"] == "duplicate_name")
    );
    assert!(
        !after["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|issue| issue["rule"] == "transparent_fill")
    );
    assert!(
        !after["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|issue| issue["rule"] == "unbound_color")
    );
    let bound_node = run(
        &registry,
        &mut context,
        "get_node",
        json!({"id": empty_name_id}),
    );
    assert_eq!(bound_node["name"], "Rectangle");
    let rebound = run(
        &registry,
        &mut context,
        "get_bindings",
        json!({"node_id": empty_name_id}),
    );
    assert_eq!(rebound["bindings"][0]["variable_id"], brand_id);
    assert!(matches!(
        run_err(&registry, &mut context, "lint_fix", json!({"ids": []})),
        ToolError::InvalidInput(_)
    ));

    run(&registry, &mut context, "select_nodes", json!({"ids": []}));
    let node_desc = run(
        &registry,
        &mut context,
        "describe",
        json!({"id": text_id, "max_text_chars": 3}),
    );
    assert_eq!(node_desc["kind"], "node");
    assert_eq!(node_desc["node"]["text_details"]["preview"], "Hel…");
    assert!(node_desc["summary"].as_str().unwrap().contains("Tiny"));
    let document_desc = run(&registry, &mut context, "describe", json!({}));
    assert_eq!(document_desc["kind"], "document");
    assert!(document_desc["document"]["node_counts_by_kind"].is_object());
    run(
        &registry,
        &mut context,
        "select_nodes",
        json!({"ids": [third_id, zero_id, overlap_a["id"], overlap_b["id"], second_id]}),
    );
    let selection_desc = run(&registry, &mut context, "describe", json!({}));
    assert_eq!(selection_desc["kind"], "selection");
    assert_eq!(selection_desc["selection"]["node_count"], 5);
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "describe",
            json!({"id": "missing"})
        ),
        ToolError::InvalidInput(_) | ToolError::NodeNotFound(_)
    ));

    let single = run(
        &registry,
        &mut context,
        "calc",
        json!({"expr": "2 + 3 * 4"}),
    );
    assert_eq!(single["result"], 14.0);
    let multi = run(
        &registry,
        &mut context,
        "calc",
        json!({"expr": "[\"(10 - 2) / 4\", \"2**3\", \"floor(3.7)\", \"max(1, 5, 3)\", \"sqrt(9)\"]"}),
    );
    assert_eq!(multi["count"], 5);
    assert_eq!(multi["results"][1]["result"], 8.0);
    assert_eq!(multi["results"][2]["result"], 3.0);
    assert_eq!(multi["results"][3]["result"], 5.0);
    assert_eq!(multi["results"][4]["result"], 3.0);
    for bad in ["1 / 0", "sqrt(-1)", "nope(1)", "1 +", "", "[1, 2]"] {
        assert!(
            matches!(
                run_err(&registry, &mut context, "calc", json!({"expr": bad})),
                ToolError::InvalidInput(_)
            ),
            "expression {bad} should fail"
        );
    }
    let huge = "1".repeat(4_097);
    assert!(matches!(
        run_err(&registry, &mut context, "calc", json!({"expr": huge})),
        ToolError::LimitExceeded(_)
    ));
    let page_check = run(&registry, &mut context, "get_node", json!({"id": page_id}));
    assert_eq!(page_check["is_page"], true);
}

#[test]
fn extended_variables_tokens_and_bindings_tools_work() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design);
    let node = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "Hero", "fill": "#2563eb"}),
    );
    let node_id = node["id"].as_str().unwrap().to_owned();

    let collection = run(
        &registry,
        &mut context,
        "create_variable_collection",
        json!({"name": "Theme"}),
    );
    let collection_id = collection["collection"]["id"].as_str().unwrap().to_owned();
    let default_mode = collection["collection"]["default_mode"]
        .as_str()
        .unwrap()
        .to_owned();
    let dark = run(
        &registry,
        &mut context,
        "add_variable_mode",
        json!({"collection_id": collection_id, "name": "Dark"}),
    );
    let dark_mode = dark["mode"]["id"].as_str().unwrap().to_owned();
    let color = run(
        &registry,
        &mut context,
        "create_variable",
        json!({"collection_id": collection_id, "name": "color/primary", "type": "color", "value": "#2563eb"}),
    );
    let color_id = color["variable"]["id"].as_str().unwrap().to_owned();
    run(
        &registry,
        &mut context,
        "set_variable_value",
        json!({"id": color_id, "mode_id": dark_mode, "value": "#60a5fa"}),
    );
    let spacing = run(
        &registry,
        &mut context,
        "create_variable",
        json!({"collection_id": collection_id, "name": "space/unit", "type": "float", "value": 8.0}),
    );
    let spacing_id = spacing["variable"]["id"].as_str().unwrap().to_owned();
    let alias = run(
        &registry,
        &mut context,
        "create_variable",
        json!({"collection_id": collection_id, "name": "color/alias", "type": "color"}),
    );
    let alias_id = alias["variable"]["id"].as_str().unwrap().to_owned();
    run(
        &registry,
        &mut context,
        "set_variable_alias",
        json!({"id": alias_id, "target_id": color_id}),
    );

    let detail = run(
        &registry,
        &mut context,
        "get_variable",
        json!({"id": color_id}),
    );
    assert_eq!(detail["variable"]["name"], "color/primary");
    assert_eq!(detail["resolved"]["value"], "#2563ebff");
    let detail_dark = run(
        &registry,
        &mut context,
        "get_variable",
        json!({"id": color_id, "mode_id": dark_mode}),
    );
    assert_eq!(detail_dark["resolved"]["value"], "#60a5faff");

    let list = run(&registry, &mut context, "list_collections", json!({}));
    assert_eq!(list["count"], 1);
    assert_eq!(list["collections"][0]["variable_count"], 3);
    let one = run(
        &registry,
        &mut context,
        "get_collection",
        json!({"id": collection_id}),
    );
    assert_eq!(one["variables"].as_array().unwrap().len(), 3);

    let modes = run(
        &registry,
        &mut context,
        "get_variable_modes",
        json!({"collection_id": collection_id}),
    );
    assert_eq!(
        modes["collections"][0]["modes"].as_array().unwrap().len(),
        2
    );
    assert_eq!(modes["collections"][0]["default_mode"], default_mode);
    assert_eq!(modes["collections"][0]["active_mode"], Value::Null);
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "get_variable_modes",
            json!({"collection_id": "missing"})
        ),
        ToolError::InvalidInput(_)
    ));

    let active = run(
        &registry,
        &mut context,
        "set_variable_mode",
        json!({"collection_id": collection_id, "mode_id": dark_mode}),
    );
    assert_eq!(active["active_mode"], dark_mode);
    let cleared_mode = run(
        &registry,
        &mut context,
        "set_variable_mode",
        json!({"collection_id": collection_id}),
    );
    assert_eq!(cleared_mode["active_mode"], Value::Null);
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "set_variable_mode",
            json!({"collection_id": collection_id, "mode_id": "missing"})
        ),
        ToolError::InvalidInput(_)
    ));

    let batch = run(
        &registry,
        &mut context,
        "set_variables",
        json!({
            "variables": [
                {"id": color_id, "value": "#111111"},
                {"id": spacing_id, "mode_id": dark_mode, "value": 12.0}
            ]
        }),
    );
    assert_eq!(batch["updated"], 2);
    let resolved_spacing = run(
        &registry,
        &mut context,
        "get_variable",
        json!({"id": spacing_id, "mode_id": dark_mode}),
    );
    assert_eq!(resolved_spacing["resolved"]["value"], 12.0);
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "set_variables",
            json!({"variables": [{"id": color_id, "value": 42.0}]})
        ),
        ToolError::InvalidInput(_)
    ));
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "set_variables",
            json!({"variables": []})
        ),
        ToolError::InvalidInput(_)
    ));

    run(
        &registry,
        &mut context,
        "set_variable_value",
        json!({"id": color_id, "value": "#2563eb"}),
    );
    run(
        &registry,
        &mut context,
        "bind_variable",
        json!({"node_id": node_id, "key": "fills.0.color", "variable_id": color_id}),
    );
    let bindings = run(
        &registry,
        &mut context,
        "get_bindings",
        json!({"node_id": node_id}),
    );
    assert_eq!(bindings["count"], 1);
    assert_eq!(bindings["bindings"][0]["key"], "fills.0.color");
    assert_eq!(bindings["bindings"][0]["resolved"]["value"], "#2563ebff");
    let filtered_bindings = run(
        &registry,
        &mut context,
        "get_bindings",
        json!({"variable_id": alias_id}),
    );
    assert_eq!(filtered_bindings["total"], 0);

    let node_mode = run(
        &registry,
        &mut context,
        "set_node_variable_mode",
        json!({"node_id": node_id, "collection_id": collection_id, "mode_id": dark_mode}),
    );
    assert_eq!(node_mode["mode_id"], dark_mode);
    let node_bindings = run(
        &registry,
        &mut context,
        "get_bindings",
        json!({"node_id": node_id}),
    );
    assert_eq!(
        node_bindings["bindings"][0]["resolved"]["value"],
        "#60a5faff"
    );
    let node_modes = run(
        &registry,
        &mut context,
        "get_variable_modes",
        json!({"node_id": node_id}),
    );
    assert_eq!(node_modes["node_modes"][&collection_id], dark_mode);

    let renamed = run(
        &registry,
        &mut context,
        "update_variable",
        json!({"id": spacing_id, "name": "space/u", "description": "Base unit"}),
    );
    assert_eq!(renamed["variable"]["name"], "space/u");
    assert_eq!(renamed["variable"]["description"], "Base unit");
    let renamed_collection = run(
        &registry,
        &mut context,
        "update_collection",
        json!({"id": collection_id, "name": "Design Theme"}),
    );
    assert_eq!(renamed_collection["collection"]["name"], "Design Theme");

    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "remove_variable_mode",
            json!({"collection_id": collection_id, "mode_id": default_mode})
        ),
        ToolError::InvalidInput(_)
    ));
    let third_mode = run(
        &registry,
        &mut context,
        "add_variable_mode",
        json!({"collection_id": collection_id, "name": "Light"}),
    );
    let light_mode = third_mode["mode"]["id"].as_str().unwrap().to_owned();
    let default_changed = run(
        &registry,
        &mut context,
        "set_default_variable_mode",
        json!({"collection_id": collection_id, "mode_id": light_mode}),
    );
    assert_eq!(default_changed["collection"]["default_mode"], light_mode);
    let removed_mode = run(
        &registry,
        &mut context,
        "remove_variable_mode",
        json!({"collection_id": collection_id, "mode_id": dark_mode}),
    );
    assert_eq!(removed_mode["removed_mode"], dark_mode);
    run(
        &registry,
        &mut context,
        "set_default_variable_mode",
        json!({"collection_id": collection_id, "mode_id": default_mode}),
    );

    let exported = run(
        &registry,
        &mut context,
        "export_design_tokens",
        json!({"format": "dtcg"}),
    );
    assert_eq!(exported["format"], "dtcg");
    assert_eq!(exported["token_count"], 3);
    assert_eq!(exported["issues"], json!([]));
    let primary = &exported["tokens"]["Design Theme"]["color"]["primary"];
    assert_eq!(primary["$type"], "color");
    assert_eq!(primary["$value"], "#2563ebff");
    assert_eq!(
        exported["tokens"]["Design Theme"]["color"]["alias"]["$value"],
        "#2563ebff"
    );
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "export_design_tokens",
            json!({"format": "yaml"})
        ),
        ToolError::InvalidArguments { .. }
    ));

    let css = run(
        &registry,
        &mut context,
        "export_design_tokens",
        json!({"format": "css"}),
    );
    assert_eq!(css["format"], "css");
    assert!(
        css["output"]
            .as_str()
            .unwrap()
            .contains("--color-primary: #2563ebff;")
    );
    assert!(css["output"].as_str().unwrap().contains("--space-u: 8;"));

    let root = tempfile::tempdir().unwrap();
    let policy = PathPolicy::restricted(root.path()).unwrap();
    let mut file_context = ToolContext::new(DocumentKind::Design).with_path_policy(policy);
    let file_collection = run(
        &registry,
        &mut file_context,
        "create_variable_collection",
        json!({"name": "FileTokens"}),
    );
    let file_collection_id = file_collection["collection"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    run(
        &registry,
        &mut file_context,
        "create_variable",
        json!({"collection_id": file_collection_id, "name": "color/accent", "type": "color", "value": "#00ff00"}),
    );
    let written = run(
        &registry,
        &mut file_context,
        "export_design_tokens",
        json!({"format": "dtcg", "output": "tokens.json"}),
    );
    assert!(written["path"].as_str().unwrap().ends_with("tokens.json"));
    assert!(root.path().join("tokens.json").exists());
    assert!(matches!(
        run_err(
            &registry,
            &mut file_context,
            "export_design_tokens",
            json!({"format": "dtcg", "output": "../escape.json"})
        ),
        ToolError::AccessDenied(_)
    ));

    let inline = json!({
        "color": {
            "$type": "color",
            "brand": {"$value": "#ff0000", "$description": "Brand color"},
            "alias": {"$value": "{color.brand}"}
        },
        "space": {"unit": {"$value": 8}},
        "flag": {"$value": true}
    });
    let imported = run(
        &registry,
        &mut context,
        "import_design_tokens",
        json!({"tokens": inline, "collection": "Imported"}),
    );
    assert_eq!(imported["created"], 4);
    assert_eq!(imported["updated"], 0);
    assert_eq!(imported["skipped"], 0);
    let imported_collection = imported["collection_id"].as_str().unwrap().to_owned();
    let imported_data = run(
        &registry,
        &mut context,
        "get_collection",
        json!({"id": imported_collection}),
    );
    let imported_default = imported_data["collection"]["default_mode"]
        .as_str()
        .unwrap()
        .to_owned();
    let variables = imported_data["variables"].as_array().unwrap();
    let brand = variables
        .iter()
        .find(|variable| variable["name"] == "color/brand")
        .unwrap();
    assert_eq!(
        brand["values_by_mode"][&imported_default]["value"],
        "#ff0000ff"
    );
    assert_eq!(brand["description"], "Brand color");
    let alias_variable = variables
        .iter()
        .find(|variable| variable["name"] == "color/alias")
        .unwrap();
    let alias_id_imported = alias_variable["id"].as_str().unwrap().to_owned();
    let resolved_alias = run(
        &registry,
        &mut context,
        "get_variable",
        json!({"id": alias_id_imported}),
    );
    assert_eq!(resolved_alias["resolved"]["value"], "#ff0000ff");

    let updated_inline = json!({
        "color": {
            "$type": "color",
            "brand": {"$value": "#00ff00"},
            "alias": {"$value": "{color.brand}"}
        },
        "space": {"unit": {"$value": 8}},
        "flag": {"$value": true}
    });
    let reimported = run(
        &registry,
        &mut context,
        "import_design_tokens",
        json!({"tokens": updated_inline, "collection": "Imported", "mode": "Dark"}),
    );
    assert_eq!(reimported["created"], 0);
    assert_eq!(reimported["updated"], 4);
    assert_eq!(reimported["token_count"], 4);
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "import_design_tokens",
            json!({"tokens": inline, "path": "tokens.json"})
        ),
        ToolError::InvalidInput(_)
    ));
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "import_design_tokens",
            json!({"tokens": {}})
        ),
        ToolError::InvalidInput(_)
    ));
    let mut deep = json!({"$value": 1});
    for index in 0..70 {
        deep = json!({format!("g{index}"): deep});
    }
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "import_design_tokens",
            json!({"tokens": deep})
        ),
        ToolError::LimitExceeded(_)
    ));
}

#[test]
fn vector_network_tools_create_edit_convert_and_hit_test() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design);
    let created = run(
        &registry,
        &mut context,
        "create_vector_path",
        json!({
            "name": "Triangle",
            "path": "M 0 0 L 40 0 L 40 40 Z",
            "x": 100.0,
            "y": 50.0
        }),
    );
    let id = created["id"].as_str().unwrap().to_owned();
    assert!(created["svg_path"].as_str().unwrap().contains('Z'));
    assert_eq!(
        created["vector_network"]["vertices"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        created["vector_network"]["segments"]
            .as_array()
            .unwrap()
            .len(),
        3
    );

    let fetched = run(
        &registry,
        &mut context,
        "get_vector_network",
        json!({"id": id}),
    );
    assert_eq!(fetched["vector_network"]["vertices"][1]["x"], 40.0);

    let moved = run(
        &registry,
        &mut context,
        "move_vertex",
        json!({"id": id, "vertex": 1, "x": 60.0, "y": 10.0}),
    );
    assert_eq!(moved["vector_network"]["vertices"][1]["x"], 60.0);

    let handles = run(
        &registry,
        &mut context,
        "set_vertex_handles",
        json!({
            "id": id,
            "vertex": 2,
            "handle_out": {"x": 5.0, "y": 0.0},
            "vertex_type": "mirrored"
        }),
    );
    assert_eq!(
        handles["vector_network"]["vertices"][2]["handle_out"]["x"],
        5.0
    );
    assert_eq!(
        handles["vector_network"]["vertices"][2]["handle_in"]["x"],
        -5.0
    );

    let added = run(
        &registry,
        &mut context,
        "add_vertex",
        json!({"id": id, "x": 10.0, "y": 20.0}),
    );
    assert_eq!(added["vertex"], 3);
    let segmented = run(
        &registry,
        &mut context,
        "add_segment",
        json!({"id": id, "start": 0, "end": 3}),
    );
    assert_eq!(segmented["segment"], 3);
    let converted = run(
        &registry,
        &mut context,
        "convert_path",
        json!({"id": id, "to": "cubic", "segment": 3}),
    );
    assert_eq!(
        converted["vector_network"]["segments"][3]["controls"]["type"],
        "cubic"
    );
    run(
        &registry,
        &mut context,
        "remove_segment",
        json!({"id": id, "segment": 3}),
    );
    let removed = run(
        &registry,
        &mut context,
        "remove_vertex",
        json!({"id": id, "vertex": 3}),
    );
    assert_eq!(
        removed["vector_network"]["vertices"]
            .as_array()
            .unwrap()
            .len(),
        3
    );

    let open = run(
        &registry,
        &mut context,
        "create_vector_path",
        json!({"path": "M 0 0 L 10 0 L 10 10"}),
    );
    let open_id = open["id"].as_str().unwrap().to_owned();
    let closed = run(
        &registry,
        &mut context,
        "close_path",
        json!({"id": open_id}),
    );
    assert_eq!(closed["closed"], true);
    assert_eq!(
        closed["vector_network"]["segments"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let replaced = run(
        &registry,
        &mut context,
        "set_vector_network",
        json!({"id": open_id, "path": "M 0 0 L 20 0 L 20 20 L 0 20 Z"}),
    );
    assert_eq!(
        replaced["vector_network"]["vertices"]
            .as_array()
            .unwrap()
            .len(),
        4
    );

    let hit = run(
        &registry,
        &mut context,
        "hit_test_vector_network",
        json!({"id": id, "x": 100.0, "y": 50.0, "tolerance": 2.0, "coordinate_space": "world"}),
    );
    assert_eq!(hit["hit"]["kind"], "vertex");
    assert_eq!(hit["hit"]["index"], 0);

    let nearest = run(
        &registry,
        &mut context,
        "path_point",
        json!({"id": id, "x": 30.0, "y": 5.0, "coordinate_space": "local"}),
    );
    assert_eq!(nearest["point"]["segment"], 0);
    assert!(nearest["point"]["distance"].as_f64().unwrap() < 1e-3);

    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "create_vector_path",
            json!({"path": "not a path"})
        ),
        ToolError::InvalidInput(_)
    ));
    let rectangle = run(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "Box"}),
    );
    let rect_id = rectangle["id"].as_str().unwrap().to_owned();
    assert!(matches!(
        run_err(
            &registry,
            &mut context,
            "set_vector_network",
            json!({"id": rect_id, "path": "M 0 0 L 10 0"})
        ),
        ToolError::InvalidInput(_)
    ));
}

#[test]
fn zero_and_small_budgets_fail_without_mutating_or_new_history() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design);
    let before = context.document().clone();
    let error = registry
        .execute_with_options(
            &mut context,
            "create_node",
            json!({"kind": "rectangle", "name": "Never"}),
            ToolExecutionOptions::default().with_timeout(Duration::ZERO),
        )
        .unwrap_err();
    assert!(matches!(error, ToolError::Timeout(_)));
    assert_eq!(error.code(), TOOL_TIMEOUT);
    assert_eq!(context.document(), &before);
    assert!(!context.can_undo());

    let mut zero_time = ToolContext::new(DocumentKind::Design).with_limits(ToolLimits {
        max_execution_ms: 0,
        ..ToolLimits::default()
    });
    let before = zero_time.document().clone();
    let error = run_err(
        &registry,
        &mut zero_time,
        "create_node",
        json!({"kind": "rectangle", "name": "Never"}),
    );
    assert!(matches!(error, ToolError::Timeout(_)));
    assert_eq!(zero_time.document(), &before);
    assert!(!zero_time.can_undo());

    let mut zero_ops = ToolContext::new(DocumentKind::Design).with_limits(ToolLimits {
        max_operations: 0,
        ..ToolLimits::default()
    });
    let before = zero_ops.document().clone();
    let error = run_err(
        &registry,
        &mut zero_ops,
        "create_node",
        json!({"kind": "rectangle", "name": "Never"}),
    );
    assert!(matches!(error, ToolError::BudgetExceeded(_)));
    assert_eq!(error.code(), TOOL_BUDGET_EXCEEDED);
    assert_eq!(zero_ops.document(), &before);
    assert!(!zero_ops.can_undo());

    for index in 0..5 {
        run(
            &registry,
            &mut context,
            "create_node",
            json!({"kind": "rectangle", "name": format!("Node {index}")}),
        );
    }
    let before = context.document().clone();
    let undo_label = context.undo_label().map(str::to_owned);
    let mut small = context.with_limits(ToolLimits {
        max_operations: 2,
        ..ToolLimits::default()
    });
    let error = run_err(&registry, &mut small, "find_nodes", json!({}));
    assert!(matches!(error, ToolError::BudgetExceeded(_)));
    assert_eq!(small.document(), &before);
    assert_eq!(small.undo_label().map(str::to_owned), undo_label);
}

#[test]
fn budget_failure_during_batch_update_rolls_back_document() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design);
    let mut ids = Vec::new();
    for index in 0..3 {
        let created = run(
            &registry,
            &mut context,
            "create_node",
            json!({"kind": "rectangle", "name": format!("Box {index}")}),
        );
        ids.push(created["id"].as_str().unwrap().to_owned());
    }
    let before = context.document().clone();
    let undo_label = context.undo_label().map(str::to_owned);
    let mut context = context.with_limits(ToolLimits {
        max_operations: 4,
        ..ToolLimits::default()
    });
    let operations: Vec<Value> = ids
        .iter()
        .map(|id| json!({"id": id, "props": {"name": "Renamed"}}))
        .collect();
    let error = run_err(
        &registry,
        &mut context,
        "batch_update",
        json!({"operations": operations}),
    );
    assert!(matches!(error, ToolError::BudgetExceeded(_)));
    assert_eq!(context.document(), &before);
    assert_eq!(context.undo_label().map(str::to_owned), undo_label);
    assert!(context.can_undo());
}

#[test]
fn idempotency_replays_mutating_calls_and_clears_on_undo() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design);
    let args = json!({"kind": "rectangle", "name": "Once"});
    let options = ToolExecutionOptions::default().with_idempotency_key("create-once");
    let first = registry
        .execute_with_options(&mut context, "create_node", args.clone(), options.clone())
        .unwrap();
    let second = registry
        .execute_with_options(&mut context, "create_node", args.clone(), options.clone())
        .unwrap();
    assert_eq!(first, second);
    assert_eq!(context.document().node_count(), 2);
    assert_eq!(context.idempotency_cache_len(), 1);
    assert_eq!(context.undo_label(), Some("Create node"));

    let conflict = registry
        .execute_with_options(
            &mut context,
            "create_node",
            json!({"kind": "rectangle", "name": "Different"}),
            options.clone(),
        )
        .unwrap_err();
    assert!(matches!(conflict, ToolError::InvalidInput(_)));
    assert_eq!(context.document().node_count(), 2);

    let undone = run(&registry, &mut context, "undo", json!({}));
    assert_eq!(undone["changed"], true);
    assert_eq!(context.document().node_count(), 1);
    assert_eq!(context.idempotency_cache_len(), 0);
    assert!(!context.can_undo());
    let replayed = registry
        .execute_with_options(&mut context, "create_node", args, options)
        .unwrap();
    assert_eq!(context.document().node_count(), 2);
    assert_eq!(context.undo_label(), Some("Create node"));
    assert!(context.document().contains(
        crate::parse_node_id(context.document(), replayed["id"].as_str().unwrap()).unwrap()
    ));
}

#[test]
fn idempotency_uses_distinct_keys_and_does_not_cache_errors() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design);
    for key in ["a", "b"] {
        run_with_key(
            &registry,
            &mut context,
            "create_node",
            json!({"kind": "rectangle", "name": key}),
            key,
        );
    }
    assert_eq!(context.document().node_count(), 3);
    assert_eq!(context.idempotency_cache_len(), 2);

    let bad = registry
        .execute_with_options(
            &mut context,
            "create_node",
            json!({"kind": "rectangle", "fill": "not-a-color"}),
            ToolExecutionOptions::default().with_idempotency_key("error-key"),
        )
        .unwrap_err();
    assert!(matches!(bad, ToolError::InvalidInput(_)));
    assert_eq!(context.idempotency_cache_len(), 2);
    let recovered = run_with_key(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "Recovered"}),
        "error-key",
    );
    assert!(recovered["id"].is_string());
    assert_eq!(context.document().node_count(), 4);
}

#[test]
fn idempotency_cache_respects_entry_and_size_limits() {
    let registry = registry();
    let mut context = ToolContext::new(DocumentKind::Design).with_limits(ToolLimits {
        max_idempotent_entries: 2,
        ..ToolLimits::default()
    });
    let first_args = json!({"kind": "rectangle", "name": "One"});
    let first = run_with_key(
        &registry,
        &mut context,
        "create_node",
        first_args.clone(),
        "k1",
    );
    run_with_key(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "Two"}),
        "k2",
    );
    run_with_key(
        &registry,
        &mut context,
        "create_node",
        json!({"kind": "rectangle", "name": "Three"}),
        "k3",
    );
    assert_eq!(context.idempotency_cache_len(), 2);
    assert_eq!(context.document().node_count(), 4);

    let replayed = run_with_key(
        &registry,
        &mut context,
        "create_node",
        first_args.clone(),
        "k1",
    );
    assert_ne!(replayed["id"], first["id"]);
    assert_eq!(context.document().node_count(), 5);

    let mut tiny = ToolContext::new(DocumentKind::Design).with_limits(ToolLimits {
        max_idempotent_result_bytes: 8,
        ..ToolLimits::default()
    });
    let tiny_first = run_with_key(
        &registry,
        &mut tiny,
        "create_node",
        json!({"kind": "rectangle", "name": "Tiny"}),
        "tiny-key",
    );
    assert_eq!(tiny.idempotency_cache_len(), 0);
    let tiny_second = run_with_key(
        &registry,
        &mut tiny,
        "create_node",
        json!({"kind": "rectangle", "name": "Tiny"}),
        "tiny-key",
    );
    assert_ne!(tiny_first["id"], tiny_second["id"]);
    assert_eq!(tiny.document().node_count(), 3);
}

fn run_with_key(
    registry: &ToolRegistry,
    context: &mut ToolContext,
    name: &str,
    args: Value,
    key: &str,
) -> Value {
    registry
        .execute_with_options(
            context,
            name,
            args,
            ToolExecutionOptions::default().with_idempotency_key(key),
        )
        .unwrap_or_else(|error| panic!("tool {name} failed: {error}"))
}

#[test]
fn every_tool_error_maps_to_a_structured_jsonrpc_error() {
    let cases: Vec<(ToolError, i64, &str)> = vec![
        (
            ToolError::UnknownTool("missing".to_owned()),
            TOOL_INVALID_PARAMS,
            "unknown_tool",
        ),
        (
            ToolError::InvalidArguments {
                tool: "create_node".to_owned(),
                message: "missing kind".to_owned(),
            },
            TOOL_INVALID_PARAMS,
            "invalid_arguments",
        ),
        (
            ToolError::InvalidInput("bad".to_owned()),
            TOOL_INVALID_PARAMS,
            "invalid_input",
        ),
        (
            ToolError::NodeNotFound("n1".to_owned()),
            TOOL_EXECUTION_ERROR,
            "node_not_found",
        ),
        (
            ToolError::PageNotFound("p1".to_owned()),
            TOOL_EXECUTION_ERROR,
            "page_not_found",
        ),
        (
            ToolError::AccessDenied("path".to_owned()),
            TOOL_ACCESS_DENIED,
            "access_denied",
        ),
        (
            ToolError::LimitExceeded("bytes".to_owned()),
            TOOL_LIMIT_EXCEEDED,
            "limit_exceeded",
        ),
        (
            ToolError::Timeout("slow".to_owned()),
            TOOL_TIMEOUT,
            "timeout",
        ),
        (
            ToolError::BudgetExceeded("steps".to_owned()),
            TOOL_BUDGET_EXCEEDED,
            "budget_exceeded",
        ),
        (
            ToolError::Document(DocumentError::CannotDeleteLastPage),
            TOOL_EXECUTION_ERROR,
            "document",
        ),
        (
            ToolError::Editor(EditorError::NoCurrentPage),
            TOOL_EXECUTION_ERROR,
            "editor",
        ),
        (
            ToolError::IoFormat(IoError::EmptyInput),
            TOOL_EXECUTION_ERROR,
            "io_format",
        ),
        (
            ToolError::Render(RenderError::InvalidViewport("size")),
            TOOL_EXECUTION_ERROR,
            "render",
        ),
        (
            ToolError::Layout(LayoutError::InvalidStyle("gap")),
            TOOL_EXECUTION_ERROR,
            "layout",
        ),
        (
            ToolError::Text(TextError::NoFontsInData),
            TOOL_EXECUTION_ERROR,
            "text",
        ),
        (
            ToolError::Io {
                operation: "read",
                message: "missing".to_owned(),
            },
            TOOL_EXECUTION_ERROR,
            "io",
        ),
        (
            ToolError::Serialization("bad json".to_owned()),
            TOOL_EXECUTION_ERROR,
            "serialization",
        ),
    ];
    for (error, code, kind) in cases {
        assert_eq!(error.code(), code);
        assert_eq!(error.kind(), kind);
        let rpc = error.to_jsonrpc("probe_tool");
        assert_eq!(rpc.code, code);
        assert_eq!(rpc.message, error.to_string());
        let data = rpc.data.unwrap();
        assert_eq!(data["tool"], json!("probe_tool"));
        assert_eq!(data["kind"], json!(kind));
        assert_eq!(data["code"], json!(code));
        assert!(data["details"].is_object());
    }
}
