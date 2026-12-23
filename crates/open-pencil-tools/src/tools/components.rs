//! Component, component set, and instance tools.

use open_pencil_graph::{NodeId, NodeKind, Point};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::registry::{ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args};
use crate::tools::meta::EmptyArgs;
use crate::values::{format_node_id, node_summary, parse_node_id};
use crate::{ToolContext, ToolError};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateComponentArgs {
    pub node_ids: Option<Vec<String>>,
    pub name: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateInstanceArgs {
    pub component_id: String,
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub parent_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeIdArgs {
    pub id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SwapInstanceArgs {
    pub id: String,
    pub component_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ComponentIdArgs {
    pub component_id: String,
}

fn component_node_to_json(context: &ToolContext, id: NodeId) -> Result<Value, ToolError> {
    let document = context.document();
    let node = document
        .get(id)
        .ok_or_else(|| ToolError::NodeNotFound(id.to_string()))?;
    let mut value = node_summary(node);
    if let Some(object) = value.as_object_mut() {
        object.insert(
            "component_id".to_owned(),
            node.component_id
                .map_or(Value::Null, |id| json!(format_node_id(id))),
        );
        object.insert(
            "component_set_id".to_owned(),
            node.component_set_id
                .map_or(Value::Null, |id| json!(format_node_id(id))),
        );
        object.insert(
            "source_id".to_owned(),
            node.source_id
                .map_or(Value::Null, |id| json!(format_node_id(id))),
        );
        object.insert(
            "override_count".to_owned(),
            json!(node.instance_overrides.len()),
        );
    }
    Ok(value)
}

#[must_use]
pub fn list_components_tool() -> ToolDef {
    ToolDef {
        info: make_info::<EmptyArgs>(
            "list_components",
            "List components, component sets, and instances in the document.",
            ToolCategory::Component,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "count": {"type": "integer"},
                    "components": {"type": "array", "items": {"type": "object"}}
                }),
                &["count", "components"],
            ),
        ),
        handler: list_components,
    }
}

fn list_components(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let _: EmptyArgs = parse_args("list_components", arguments)?;
    let ids: Vec<NodeId> = context
        .document()
        .nodes()
        .filter(|node| {
            matches!(
                node.kind,
                NodeKind::Component | NodeKind::ComponentSet | NodeKind::Instance
            )
        })
        .map(|node| node.id)
        .collect();
    let components = ids
        .into_iter()
        .map(|id| component_node_to_json(context, id))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json!({
        "count": components.len(),
        "components": components,
    }))
}

#[must_use]
pub fn create_component_tool() -> ToolDef {
    ToolDef {
        info: make_info::<CreateComponentArgs>(
            "create_component",
            "Create a component from the selected nodes or explicit node ids.",
            ToolCategory::Component,
            ToolPolicy::mutating(),
            output_object(json!({"component": {"type": "object"}}), &["component"]),
        ),
        handler: create_component,
    }
}

fn create_component(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: CreateComponentArgs = parse_args("create_component", arguments)?;
    let ids: Vec<NodeId> = match &args.node_ids {
        Some(raw) => raw
            .iter()
            .map(|raw| parse_node_id(context.document(), raw))
            .collect::<Result<Vec<_>, _>>()?,
        None => context.selection().to_vec(),
    };
    if ids.is_empty() {
        return Err(ToolError::InvalidInput(
            "no nodes selected for component creation".to_owned(),
        ));
    }
    let name = args.name;
    let created = context.transact("Create component", |tx| {
        let id = tx.create_component_from_ids(&ids)?;
        if let Some(name) = &name {
            tx.rename(id, name.clone())?;
        }
        Ok(id)
    })?;
    context.select_one(created)?;
    Ok(json!({"component": component_node_to_json(context, created)?}))
}

#[must_use]
pub fn create_instance_tool() -> ToolDef {
    ToolDef {
        info: make_info::<CreateInstanceArgs>(
            "create_instance",
            "Create an instance of a main component on the current page or under a parent.",
            ToolCategory::Component,
            ToolPolicy::mutating(),
            output_object(json!({"instance": {"type": "object"}}), &["instance"]),
        ),
        handler: create_instance,
    }
}

fn create_instance(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: CreateInstanceArgs = parse_args("create_instance", arguments)?;
    let component_id = parse_node_id(context.document(), &args.component_id)?;
    let parent = match &args.parent_id {
        Some(raw) => parse_node_id(context.document(), raw)?,
        None => context
            .current_page()
            .ok_or_else(|| ToolError::InvalidInput("document has no current page".to_owned()))?,
    };
    let x = args.x.unwrap_or(0.0);
    let y = args.y.unwrap_or(0.0);
    if !x.is_finite() || !y.is_finite() {
        return Err(ToolError::InvalidInput(
            "instance position must be finite".to_owned(),
        ));
    }
    let created = context.transact("Create instance", |tx| {
        Ok(tx.create_instance(component_id, parent, Point::new(x, y))?)
    })?;
    context.select_one(created)?;
    Ok(json!({"instance": component_node_to_json(context, created)?}))
}

#[must_use]
pub fn detach_instance_tool() -> ToolDef {
    ToolDef {
        info: make_info::<NodeIdArgs>(
            "detach_instance",
            "Detach an instance into ordinary layers.",
            ToolCategory::Component,
            ToolPolicy::mutating(),
            output_object(json!({"node": {"type": "object"}}), &["node"]),
        ),
        handler: detach_instance,
    }
}

fn detach_instance(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: NodeIdArgs = parse_args("detach_instance", arguments)?;
    let id = parse_node_id(context.document(), &args.id)?;
    context.transact("Detach instance", |tx| {
        tx.detach_instance(id)?;
        Ok(())
    })?;
    Ok(json!({"node": component_node_to_json(context, id)?}))
}

#[must_use]
pub fn swap_instance_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SwapInstanceArgs>(
            "swap_instance",
            "Swap an instance to a different main component.",
            ToolCategory::Component,
            ToolPolicy::mutating(),
            output_object(json!({"instance": {"type": "object"}}), &["instance"]),
        ),
        handler: swap_instance,
    }
}

fn swap_instance(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: SwapInstanceArgs = parse_args("swap_instance", arguments)?;
    let id = parse_node_id(context.document(), &args.id)?;
    let component_id = parse_node_id(context.document(), &args.component_id)?;
    context.transact("Swap instance", |tx| {
        tx.swap_instance(id, component_id)?;
        Ok(())
    })?;
    Ok(json!({"instance": component_node_to_json(context, id)?}))
}

#[must_use]
pub fn sync_instance_tool() -> ToolDef {
    ToolDef {
        info: make_info::<NodeIdArgs>(
            "sync_instance",
            "Rebuild an instance from its main component while keeping overrides.",
            ToolCategory::Component,
            ToolPolicy::mutating(),
            output_object(json!({"instance": {"type": "object"}}), &["instance"]),
        ),
        handler: sync_instance,
    }
}

fn sync_instance(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: NodeIdArgs = parse_args("sync_instance", arguments)?;
    let id = parse_node_id(context.document(), &args.id)?;
    context.transact("Sync instance", |tx| {
        tx.sync_instance(id)?;
        Ok(())
    })?;
    Ok(json!({"instance": component_node_to_json(context, id)?}))
}

#[must_use]
pub fn reset_instance_overrides_tool() -> ToolDef {
    ToolDef {
        info: make_info::<NodeIdArgs>(
            "reset_instance_overrides",
            "Clear all overrides on an instance and rebuild it from its main component.",
            ToolCategory::Component,
            ToolPolicy::mutating(),
            output_object(json!({"instance": {"type": "object"}}), &["instance"]),
        ),
        handler: reset_instance_overrides,
    }
}

fn reset_instance_overrides(
    context: &mut ToolContext,
    arguments: &Value,
) -> Result<Value, ToolError> {
    let args: NodeIdArgs = parse_args("reset_instance_overrides", arguments)?;
    let id = parse_node_id(context.document(), &args.id)?;
    context.transact("Reset instance overrides", |tx| {
        tx.reset_instance_overrides(id)?;
        Ok(())
    })?;
    Ok(json!({"instance": component_node_to_json(context, id)?}))
}

#[must_use]
pub fn sync_component_instances_tool() -> ToolDef {
    ToolDef {
        info: make_info::<ComponentIdArgs>(
            "sync_component_instances",
            "Sync every instance of a main component from its current definition.",
            ToolCategory::Component,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "component_id": {"type": "string"},
                    "synced": {"type": "integer"}
                }),
                &["component_id", "synced"],
            ),
        ),
        handler: sync_component_instances,
    }
}

fn sync_component_instances(
    context: &mut ToolContext,
    arguments: &Value,
) -> Result<Value, ToolError> {
    let args: ComponentIdArgs = parse_args("sync_component_instances", arguments)?;
    let component_id = parse_node_id(context.document(), &args.component_id)?;
    let document = context.document();
    let component = document
        .get(component_id)
        .ok_or_else(|| ToolError::NodeNotFound(args.component_id.clone()))?;
    if component.kind != NodeKind::Component {
        return Err(ToolError::InvalidInput(
            "node is not a main component".to_owned(),
        ));
    }
    let instances: Vec<NodeId> = document
        .nodes()
        .filter(|node| node.kind == NodeKind::Instance && node.component_id == Some(component_id))
        .map(|node| node.id)
        .collect();
    let synced = instances.len();
    if synced > 0 {
        context.transact("Sync component instances", |tx| {
            for instance in &instances {
                tx.sync_instance(*instance)?;
            }
            Ok(())
        })?;
    }
    Ok(json!({
        "component_id": args.component_id,
        "synced": synced,
    }))
}
