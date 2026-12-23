//! Arrangement tools: grouping, ungrouping, z-order, and node ordering.

use open_pencil_graph::NodeId;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::registry::{ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args};
use crate::values::{format_node_id, parse_node_id};
use crate::{ToolContext, ToolError};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupNodesArgs {
    pub node_ids: Option<Vec<String>>,
    pub name: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UngroupNodesArgs {
    pub id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeIdArgs {
    pub id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReorderNodeArgs {
    pub id: String,
    pub index: usize,
}

fn resolve_ids(
    context: &mut ToolContext,
    raw: Option<&Vec<String>>,
) -> Result<Vec<NodeId>, ToolError> {
    match raw {
        Some(raw) => raw
            .iter()
            .map(|id| parse_node_id(context.document(), id))
            .collect(),
        None => Ok(context.selection().to_vec()),
    }
}

#[must_use]
pub fn group_nodes_tool() -> ToolDef {
    ToolDef {
        info: make_info::<GroupNodesArgs>(
            "group_nodes",
            "Group selected nodes or explicit node ids into a new group.",
            ToolCategory::Node,
            ToolPolicy::mutating(),
            output_object(
                json!({"group": {"type": ["string", "null"]}, "name": {"type": "string"}}),
                &["group", "name"],
            ),
        ),
        handler: group_nodes,
    }
}

fn group_nodes(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: GroupNodesArgs = parse_args("group_nodes", arguments)?;
    let ids = resolve_ids(context, args.node_ids.as_ref())?;
    if ids.is_empty() {
        return Err(ToolError::InvalidInput(
            "no nodes selected for grouping".to_owned(),
        ));
    }
    context.select_nodes(&ids)?;
    let created = context.apply_editor("Group", open_pencil_editor::Editor::group_selection)?;
    let Some(created) = created else {
        return Err(ToolError::InvalidInput(
            "selected nodes cannot be grouped".to_owned(),
        ));
    };
    if let Some(name) = &args.name {
        let name = name.clone();
        context.apply_editor("Rename group", |editor| editor.rename_node(created, name))?;
    }
    let name = context
        .document()
        .get(created)
        .map_or_else(String::new, |node| node.name.to_string());
    Ok(json!({
        "group": format_node_id(created),
        "name": name,
    }))
}

#[must_use]
pub fn ungroup_nodes_tool() -> ToolDef {
    ToolDef {
        info: make_info::<UngroupNodesArgs>(
            "ungroup_nodes",
            "Ungroup the selected group or an explicit group node id.",
            ToolCategory::Node,
            ToolPolicy::mutating(),
            output_object(json!({"children": {"type": "array"}}), &["children"]),
        ),
        handler: ungroup_nodes,
    }
}

fn ungroup_nodes(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: UngroupNodesArgs = parse_args("ungroup_nodes", arguments)?;
    if let Some(raw) = &args.id {
        let id = parse_node_id(context.document(), raw)?;
        context.select_one(id)?;
    }
    let children =
        context.apply_editor("Ungroup", open_pencil_editor::Editor::ungroup_selection)?;
    Ok(json!({
        "children": children.iter().copied().map(format_node_id).collect::<Vec<_>>(),
    }))
}

#[must_use]
pub fn reorder_node_tool() -> ToolDef {
    ToolDef {
        info: make_info::<ReorderNodeArgs>(
            "reorder_node",
            "Move a node to a new zero-based index within its parent.",
            ToolCategory::Node,
            ToolPolicy::mutating(),
            output_object(
                json!({"id": {"type": "string"}, "index": {"type": "integer"}}),
                &["id", "index"],
            ),
        ),
        handler: reorder_node,
    }
}

fn reorder_node(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: ReorderNodeArgs = parse_args("reorder_node", arguments)?;
    let id = parse_node_id(context.document(), &args.id)?;
    let index = args.index;
    context.apply_editor("Reorder node", |editor| editor.reorder_node(id, index))?;
    Ok(json!({"id": format_node_id(id), "index": index}))
}

#[must_use]
pub fn bring_node_to_front_tool() -> ToolDef {
    ToolDef {
        info: make_info::<NodeIdArgs>(
            "bring_node_to_front",
            "Move a node to the end of its parent's child list.",
            ToolCategory::Node,
            ToolPolicy::mutating(),
            output_object(json!({"id": {"type": "string"}}), &["id"]),
        ),
        handler: bring_node_to_front,
    }
}

fn bring_node_to_front(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: NodeIdArgs = parse_args("bring_node_to_front", arguments)?;
    let id = parse_node_id(context.document(), &args.id)?;
    context.apply_editor("Bring to front", |editor| editor.bring_node_to_front(id))?;
    Ok(json!({"id": format_node_id(id)}))
}

#[must_use]
pub fn send_node_to_back_tool() -> ToolDef {
    ToolDef {
        info: make_info::<NodeIdArgs>(
            "send_node_to_back",
            "Move a node to the start of its parent's child list.",
            ToolCategory::Node,
            ToolPolicy::mutating(),
            output_object(json!({"id": {"type": "string"}}), &["id"]),
        ),
        handler: send_node_to_back,
    }
}

fn send_node_to_back(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: NodeIdArgs = parse_args("send_node_to_back", arguments)?;
    let id = parse_node_id(context.document(), &args.id)?;
    context.apply_editor("Send to back", |editor| editor.send_node_to_back(id))?;
    Ok(json!({"id": format_node_id(id)}))
}
