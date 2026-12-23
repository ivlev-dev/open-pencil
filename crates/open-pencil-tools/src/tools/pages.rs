//! Page management tools: create, switch, rename, move, duplicate, delete, and copy nodes.

use open_pencil_graph::NodeId;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::registry::{ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args};
use crate::values::{format_node_id, parse_node_id};
use crate::{ToolContext, ToolError};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreatePageArgs {
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PageIdArgs {
    pub id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenamePageArgs {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MovePageArgs {
    pub id: String,
    pub index: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DuplicatePageArgs {
    pub id: String,
    pub index: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CopyNodesToPageArgs {
    pub node_ids: Vec<String>,
    pub page_id: String,
    pub offset: Option<f32>,
}

#[must_use]
pub fn create_page_tool() -> ToolDef {
    ToolDef {
        info: make_info::<CreatePageArgs>(
            "create_page",
            "Create a page and switch to it.",
            ToolCategory::Document,
            ToolPolicy::mutating(),
            output_object(
                json!({"id": {"type": "string"}, "name": {"type": "string"}}),
                &["id", "name"],
            ),
        ),
        handler: create_page,
    }
}

fn create_page(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: CreatePageArgs = parse_args("create_page", arguments)?;
    let name = args.name;
    let id = context.apply_editor("Create page", |editor| editor.create_page(name.clone()))?;
    Ok(json!({
        "id": format_node_id(id),
        "name": context.document().get(id).map(|node| node.name.as_str()).unwrap_or(&name),
    }))
}

#[must_use]
pub fn switch_page_tool() -> ToolDef {
    ToolDef {
        info: make_info::<PageIdArgs>(
            "switch_page",
            "Switch the current page.",
            ToolCategory::Document,
            ToolPolicy::mutating(),
            output_object(
                json!({"current_page": {"type": "string"}}),
                &["current_page"],
            ),
        ),
        handler: switch_page,
    }
}

fn switch_page(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: PageIdArgs = parse_args("switch_page", arguments)?;
    let page = parse_node_id(context.document(), &args.id)?;
    context.apply_editor("Switch page", |editor| editor.switch_page(page))?;
    Ok(json!({"current_page": format_node_id(page)}))
}

#[must_use]
pub fn rename_page_tool() -> ToolDef {
    ToolDef {
        info: make_info::<RenamePageArgs>(
            "rename_page",
            "Rename a page root.",
            ToolCategory::Document,
            ToolPolicy::mutating(),
            output_object(
                json!({"id": {"type": "string"}, "name": {"type": "string"}}),
                &["id", "name"],
            ),
        ),
        handler: rename_page,
    }
}

fn rename_page(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: RenamePageArgs = parse_args("rename_page", arguments)?;
    let page = parse_node_id(context.document(), &args.id)?;
    let name = args.name;
    context.apply_editor("Rename page", |editor| {
        editor.rename_page(page, name.clone())
    })?;
    Ok(json!({"id": format_node_id(page), "name": name}))
}

#[must_use]
pub fn move_page_tool() -> ToolDef {
    ToolDef {
        info: make_info::<MovePageArgs>(
            "move_page",
            "Move a page to a new zero-based index in the page list.",
            ToolCategory::Document,
            ToolPolicy::mutating(),
            output_object(
                json!({"id": {"type": "string"}, "index": {"type": "integer"}, "order": {"type": "array"}}),
                &["id", "index", "order"],
            ),
        ),
        handler: move_page,
    }
}

fn move_page(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: MovePageArgs = parse_args("move_page", arguments)?;
    let page = parse_node_id(context.document(), &args.id)?;
    let index = args.index;
    context.apply_editor("Move page", |editor| editor.move_page(page, index))?;
    let order: Vec<String> = context
        .document()
        .pages()
        .iter()
        .copied()
        .map(format_node_id)
        .collect();
    Ok(json!({
        "id": format_node_id(page),
        "index": index,
        "order": order,
    }))
}

#[must_use]
pub fn duplicate_page_tool() -> ToolDef {
    ToolDef {
        info: make_info::<DuplicatePageArgs>(
            "duplicate_page",
            "Duplicate a page and its subtree, optionally at a page index.",
            ToolCategory::Document,
            ToolPolicy::mutating(),
            output_object(
                json!({"id": {"type": "string"}, "source_id": {"type": "string"}, "name": {"type": "string"}}),
                &["id", "source_id", "name"],
            ),
        ),
        handler: duplicate_page,
    }
}

fn duplicate_page(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: DuplicatePageArgs = parse_args("duplicate_page", arguments)?;
    let source = parse_node_id(context.document(), &args.id)?;
    let index = args.index;
    let created = context.apply_editor("Duplicate page", |editor| {
        editor.duplicate_page(source, index)
    })?;
    let name = context
        .document()
        .get(created)
        .map_or_else(String::new, |node| node.name.to_string());
    Ok(json!({
        "id": format_node_id(created),
        "source_id": format_node_id(source),
        "name": name,
    }))
}

#[must_use]
pub fn delete_page_tool() -> ToolDef {
    ToolDef {
        info: make_info::<PageIdArgs>(
            "delete_page",
            "Delete a page and its subtree, refusing to remove the last page.",
            ToolCategory::Document,
            ToolPolicy::mutating(),
            output_object(
                json!({"deleted": {"type": "string"}, "deleted_nodes": {"type": "integer"}}),
                &["deleted", "deleted_nodes"],
            ),
        ),
        handler: delete_page,
    }
}

fn delete_page(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: PageIdArgs = parse_args("delete_page", arguments)?;
    let page = parse_node_id(context.document(), &args.id)?;
    let deleted_nodes = context.apply_editor("Delete page", |editor| editor.delete_page(page))?;
    Ok(json!({
        "deleted": format_node_id(page),
        "deleted_nodes": deleted_nodes,
    }))
}

#[must_use]
pub fn copy_nodes_to_page_tool() -> ToolDef {
    ToolDef {
        info: make_info::<CopyNodesToPageArgs>(
            "copy_nodes_to_page",
            "Copy top-level nodes onto another page while preserving absolute transforms.",
            ToolCategory::Document,
            ToolPolicy::mutating(),
            output_object(
                json!({"page_id": {"type": "string"}, "ids": {"type": "array"}}),
                &["page_id", "ids"],
            ),
        ),
        handler: copy_nodes_to_page,
    }
}

fn copy_nodes_to_page(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: CopyNodesToPageArgs = parse_args("copy_nodes_to_page", arguments)?;
    let page = parse_node_id(context.document(), &args.page_id)?;
    let ids: Vec<NodeId> = args
        .node_ids
        .iter()
        .map(|raw| parse_node_id(context.document(), raw))
        .collect::<Result<Vec<_>, _>>()?;
    let offset = args.offset.unwrap_or(0.0);
    if !offset.is_finite() {
        return Err(ToolError::InvalidInput("offset must be finite".to_owned()));
    }
    let created = context.apply_editor("Copy nodes to page", |editor| {
        editor.copy_nodes_to_page(&ids, page, offset)
    })?;
    Ok(json!({
        "page_id": format_node_id(page),
        "ids": created.iter().copied().map(format_node_id).collect::<Vec<_>>(),
    }))
}
