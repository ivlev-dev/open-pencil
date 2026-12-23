//! Structural editing, batching, and component map tools.

use open_pencil_graph::{LayoutMode, NodeId, NodeKind, Padding, Transform};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::registry::{ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args};
use crate::tools::layout::{CounterAxisAlignArg, LayoutModeArg, PrimaryAxisAlignArg, SizingArg};
use crate::tools::mutate::{
    TextAutoResizeArg, TextStyleArgs, apply_text_style, validate_text_style,
};
use crate::tools::paint::BlendModeArg;
use crate::values::{
    ToolNodeKind, format_node_id, node_summary, node_to_json, parse_color, parse_node_id,
    validate_string,
};
use crate::{ToolContext, ToolError};

const MAX_STRUCTURE_NODES: usize = 1_000;
const MAX_DELETE_NODES: usize = 10_000;
const MAX_BATCH_OPERATIONS: usize = 2_000;

fn invalid(message: impl Into<String>) -> ToolError {
    ToolError::InvalidInput(message.into())
}

fn resolve_ids(
    context: &ToolContext,
    raw: Option<&Vec<String>>,
    max: usize,
) -> Result<Vec<NodeId>, ToolError> {
    let ids: Vec<NodeId> = match raw {
        Some(raw) => {
            if raw.len() > max {
                return Err(ToolError::LimitExceeded(format!(
                    "node list exceeds the {max}-node limit"
                )));
            }
            let mut ids = Vec::with_capacity(raw.len());
            for raw_id in raw {
                context.charge_operation()?;
                ids.push(parse_node_id(context.document(), raw_id)?);
            }
            ids
        }
        None => context.selection().to_vec(),
    };
    if ids.is_empty() {
        return Err(invalid("no node ids provided and selection is empty"));
    }
    if ids.iter().any(|id| context.document().is_page(*id)) {
        return Err(invalid("page roots cannot be used by this operation"));
    }
    Ok(ids)
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CloneNodesArgs {
    pub ids: Option<Vec<String>>,
    pub parent_id: Option<String>,
    pub index: Option<usize>,
    pub offset_x: Option<f32>,
    pub offset_y: Option<f32>,
}

#[must_use]
pub fn clone_nodes_tool() -> ToolDef {
    ToolDef {
        info: make_info::<CloneNodesArgs>(
            "clone_nodes",
            "Clone one or more node subtrees beside their originals or into a target parent.",
            ToolCategory::Structure,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "count": {"type": "integer"},
                    "ids": {"type": "array", "items": {"type": "string"}},
                    "clones": {"type": "array", "items": {"type": "object"}}
                }),
                &["count", "ids", "clones"],
            ),
        ),
        handler: clone_nodes,
    }
}

fn clone_nodes(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: CloneNodesArgs = parse_args("clone_nodes", arguments)?;
    let ids = resolve_ids(context, args.ids.as_ref(), MAX_STRUCTURE_NODES)?;
    let offset_x = args.offset_x.unwrap_or(0.0);
    let offset_y = args.offset_y.unwrap_or(0.0);
    if !offset_x.is_finite() || !offset_y.is_finite() {
        return Err(invalid("clone offsets must be finite"));
    }
    let target_parent = match &args.parent_id {
        Some(raw) => {
            let parent = parse_node_id(context.document(), raw)?;
            let node = context
                .document()
                .get(parent)
                .ok_or_else(|| ToolError::NodeNotFound(raw.clone()))?;
            if !node.kind.can_have_children() {
                return Err(invalid("target parent cannot contain children"));
            }
            Some(parent)
        }
        None => None,
    };
    let budget = context.budget();
    let clones = context.transact("Clone nodes", |tx| {
        let mut clones = Vec::with_capacity(ids.len());
        for id in &ids {
            budget.charge(1)?;
            if !tx.document().contains(*id) {
                continue;
            }
            let parent = match target_parent {
                Some(parent) => parent,
                None => tx
                    .document()
                    .parent(*id)
                    .ok_or_else(|| invalid("node has no parent"))?,
            };
            let index = match (args.index, target_parent) {
                (Some(index), Some(_)) => {
                    let len = tx.document().children(parent).map_or(0, <[NodeId]>::len);
                    if index > len {
                        return Err(invalid("index is outside the target parent's children"));
                    }
                    index
                }
                _ => tx.document().children(parent).map_or(0, <[NodeId]>::len),
            };
            let clone = tx.clone_subtree(
                *id,
                Some(parent),
                Some(u32::try_from(index).map_err(|_| invalid("index is too large"))?),
            )?;
            if offset_x != 0.0 || offset_y != 0.0 {
                tx.move_by(clone, offset_x, offset_y)?;
            }
            clones.push(clone);
        }
        Ok(clones)
    })?;
    context.select_nodes(&clones)?;
    let document = context.document();
    let mut summaries = Vec::with_capacity(clones.len());
    for id in &clones {
        if let Some(node) = document.get(*id) {
            summaries.push(node_summary(node));
        }
    }
    Ok(json!({
        "count": clones.len(),
        "ids": clones.iter().copied().map(format_node_id).collect::<Vec<_>>(),
        "clones": summaries,
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteNodesArgs {
    pub ids: Vec<String>,
}

#[must_use]
pub fn delete_nodes_tool() -> ToolDef {
    ToolDef {
        info: make_info::<DeleteNodesArgs>(
            "delete_nodes",
            "Delete multiple nodes by id, requiring every id to exist before deleting.",
            ToolCategory::Structure,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "deleted": {"type": "array", "items": {"type": "string"}},
                    "count": {"type": "integer"},
                    "deleted_nodes": {"type": "integer"}
                }),
                &["deleted", "count", "deleted_nodes"],
            ),
        ),
        handler: delete_nodes,
    }
}

fn delete_nodes(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: DeleteNodesArgs = parse_args("delete_nodes", arguments)?;
    if args.ids.is_empty() {
        return Err(invalid("delete_nodes requires at least one node id"));
    }
    if args.ids.len() > MAX_DELETE_NODES {
        return Err(ToolError::LimitExceeded(format!(
            "delete_nodes exceeds the {MAX_DELETE_NODES}-node limit"
        )));
    }
    let mut ids = Vec::with_capacity(args.ids.len());
    for raw in &args.ids {
        context.charge_operation()?;
        let id = parse_node_id(context.document(), raw)?;
        if context.document().is_page(id) {
            return Err(invalid("delete_nodes cannot delete page roots"));
        }
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    let budget = context.budget();
    let total = context.transact("Delete nodes", |tx| {
        let mut total = 0usize;
        for id in &ids {
            budget.charge(1)?;
            if tx.document().contains(*id) && !tx.document().is_page(*id) {
                total += tx.delete_subtree(*id)?;
            }
        }
        Ok(total)
    })?;
    Ok(json!({
        "deleted": ids.iter().copied().map(format_node_id).collect::<Vec<_>>(),
        "count": ids.len(),
        "deleted_nodes": total,
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FlattenNodesArgs {
    pub ids: Option<Vec<String>>,
}

#[must_use]
pub fn flatten_nodes_tool() -> ToolDef {
    ToolDef {
        info: make_info::<FlattenNodesArgs>(
            "flatten_nodes",
            "Flatten container nodes by moving their children into the parent while preserving absolute positions.",
            ToolCategory::Structure,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "flattened": {"type": "array", "items": {"type": "string"}},
                    "released": {"type": "array", "items": {"type": "string"}},
                    "count": {"type": "integer"}
                }),
                &["flattened", "released", "count"],
            ),
        ),
        handler: flatten_nodes,
    }
}

fn flatten_nodes(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: FlattenNodesArgs = parse_args("flatten_nodes", arguments)?;
    let ids = resolve_ids(context, args.ids.as_ref(), MAX_STRUCTURE_NODES)?;
    let budget = context.budget();
    let (flattened, released) = context.transact("Flatten nodes", |tx| {
        let mut flattened = Vec::new();
        let mut released = Vec::new();
        for id in &ids {
            budget.charge(1)?;
            if !tx.document().contains(*id) || tx.document().is_page(*id) {
                continue;
            }
            let node = tx
                .document()
                .get(*id)
                .ok_or_else(|| ToolError::NodeNotFound(id.to_string()))?
                .clone();
            let Some(parent) = node.parent else {
                return Err(invalid("cannot flatten a page root"));
            };
            if node.children.is_empty() {
                return Err(invalid(format!("node {id} has no children to flatten")));
            }
            let parent_abs = tx
                .document()
                .absolute_transform(parent)
                .ok_or_else(|| ToolError::NodeNotFound(parent.to_string()))?;
            let child_data: Vec<(NodeId, Transform)> = node
                .children
                .iter()
                .map(|child| {
                    tx.document()
                        .absolute_transform(*child)
                        .map(|abs| (*child, abs))
                        .ok_or_else(|| ToolError::NodeNotFound(child.to_string()))
                })
                .collect::<Result<Vec<_>, _>>()?;
            let insert_at = tx
                .document()
                .children(parent)
                .and_then(|children| children.iter().position(|child| *child == *id))
                .unwrap_or(0);
            for (offset, (child, abs)) in child_data.into_iter().enumerate() {
                tx.reparent(child, parent, insert_at + offset)?;
                let local = Transform {
                    x: abs.x - parent_abs.x,
                    y: abs.y - parent_abs.y,
                    width: abs.width,
                    height: abs.height,
                    rotation: abs.rotation - parent_abs.rotation,
                };
                tx.set_transform(child, local)?;
                released.push(child);
            }
            tx.delete_subtree(*id)?;
            flattened.push(*id);
        }
        Ok((flattened, released))
    })?;
    Ok(json!({
        "flattened": flattened.iter().copied().map(format_node_id).collect::<Vec<_>>(),
        "released": released.iter().copied().map(format_node_id).collect::<Vec<_>>(),
        "count": flattened.len(),
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReparentNodeArgs {
    pub id: String,
    pub parent_id: String,
    pub index: Option<usize>,
    pub preserve_position: Option<bool>,
}

#[must_use]
pub fn reparent_node_tool() -> ToolDef {
    ToolDef {
        info: make_info::<ReparentNodeArgs>(
            "reparent_node",
            "Move a node under another parent, optionally preserving its absolute position.",
            ToolCategory::Structure,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "parent_id": {"type": "string"},
                    "index": {"type": "integer"}
                }),
                &["id", "parent_id", "index"],
            ),
        ),
        handler: reparent_node,
    }
}

fn reparent_node(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: ReparentNodeArgs = parse_args("reparent_node", arguments)?;
    let id = parse_node_id(context.document(), &args.id)?;
    let parent = parse_node_id(context.document(), &args.parent_id)?;
    if context.document().is_page(id) {
        return Err(invalid("cannot reparent a page root"));
    }
    let preserve = args.preserve_position.unwrap_or(true);
    let index = context.transact("Reparent node", |tx| {
        let old_parent = tx
            .document()
            .parent(id)
            .ok_or_else(|| invalid("node has no parent"))?;
        let parent_node = tx
            .document()
            .get(parent)
            .ok_or_else(|| ToolError::NodeNotFound(parent.to_string()))?;
        if !parent_node.kind.can_have_children() {
            return Err(invalid("target parent cannot contain children"));
        }
        let target_len = parent_node.children.len();
        let index = match args.index {
            Some(index) => index,
            None if old_parent == parent => target_len.saturating_sub(1),
            None => target_len,
        };
        let abs_child = tx.document().absolute_transform(id);
        let abs_parent = tx.document().absolute_transform(parent);
        tx.reparent(id, parent, index)?;
        if preserve && let (Some(child), Some(parent_abs)) = (abs_child, abs_parent) {
            let local = Transform {
                x: child.x - parent_abs.x,
                y: child.y - parent_abs.y,
                width: child.width,
                height: child.height,
                rotation: child.rotation - parent_abs.rotation,
            };
            tx.set_transform(id, local)?;
        }
        Ok(index)
    })?;
    Ok(json!({
        "id": format_node_id(id),
        "parent_id": format_node_id(parent),
        "index": index,
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplaceNodeArgs {
    pub id: String,
    pub source_id: Option<String>,
    pub kind: Option<ToolNodeKind>,
    pub name: Option<String>,
    pub keep_transform: Option<bool>,
}

#[must_use]
pub fn replace_node_tool() -> ToolDef {
    ToolDef {
        info: make_info::<ReplaceNodeArgs>(
            "replace_node",
            "Replace a node with a clone of another node or a newly created node of a given kind.",
            ToolCategory::Structure,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "kind": {"type": "string"},
                    "name": {"type": "string"},
                    "replaced": {"type": "string"}
                }),
                &["id", "kind", "name", "replaced"],
            ),
        ),
        handler: replace_node,
    }
}

fn replace_node(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: ReplaceNodeArgs = parse_args("replace_node", arguments)?;
    if args.source_id.is_some() == args.kind.is_some() {
        return Err(invalid(
            "replace_node requires exactly one of source_id or kind",
        ));
    }
    let max_name = context.limits().max_name_bytes;
    if let Some(name) = &args.name {
        validate_string("name", name, max_name)?;
    }
    let id = parse_node_id(context.document(), &args.id)?;
    if context.document().is_page(id) {
        return Err(invalid("replace_node cannot replace a page root"));
    }
    let source = match &args.source_id {
        Some(raw) => {
            let source = parse_node_id(context.document(), raw)?;
            if source == id {
                return Err(invalid("a node cannot replace itself"));
            }
            if context.document().is_page(source) {
                return Err(invalid("source node cannot be a page root"));
            }
            if context.document().is_ancestor(source, id) {
                return Err(invalid("source node cannot be an ancestor of the target"));
            }
            Some(source)
        }
        None => None,
    };
    let keep_transform = args.keep_transform.unwrap_or(true);
    let replacement = context.transact("Replace node", |tx| {
        let target = tx
            .document()
            .get(id)
            .ok_or_else(|| ToolError::NodeNotFound(id.to_string()))?
            .clone();
        let parent = target
            .parent
            .ok_or_else(|| invalid("target node has no parent"))?;
        let index = tx
            .document()
            .children(parent)
            .and_then(|children| children.iter().position(|child| *child == id))
            .ok_or_else(|| invalid("target node is not in its parent's child list"))?;
        let new_id = match source {
            Some(source) => {
                let index_u32 = u32::try_from(index).map_err(|_| invalid("index is too large"))?;
                let cloned = tx.clone_subtree(source, Some(parent), Some(index_u32))?;
                if let Some(name) = &args.name {
                    tx.rename(cloned, name.as_str())?;
                }
                cloned
            }
            None => {
                let kind = args
                    .kind
                    .ok_or_else(|| invalid("kind is required when source_id is omitted"))?
                    .to_graph();
                let name = args
                    .name
                    .clone()
                    .unwrap_or_else(|| kind.default_name().to_owned());
                tx.create_node(Some(parent), kind, name.as_str())?
            }
        };
        if keep_transform {
            tx.set_transform(new_id, target.transform)?;
        }
        tx.delete_subtree(id)?;
        Ok(new_id)
    })?;
    context.select_one(replacement)?;
    let node = context
        .document()
        .get(replacement)
        .ok_or_else(|| ToolError::NodeNotFound(replacement.to_string()))?;
    let mut value = node_to_json(context.document(), node)?;
    if let Some(object) = value.as_object_mut() {
        object.insert("replaced".to_owned(), json!(format_node_id(id)));
    }
    Ok(value)
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchProps {
    pub name: Option<String>,
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub rotation: Option<f32>,
    pub opacity: Option<f32>,
    pub corner_radius: Option<f32>,
    pub visible: Option<bool>,
    pub locked: Option<bool>,
    pub clip_content: Option<bool>,
    pub fill: Option<String>,
    pub clear_fill: Option<bool>,
    pub text: Option<String>,
    pub style: Option<TextStyleArgs>,
    pub spacing: Option<f32>,
    pub padding: Option<f32>,
    pub padding_horizontal: Option<f32>,
    pub padding_vertical: Option<f32>,
    pub align: Option<PrimaryAxisAlignArg>,
    pub counter_align: Option<CounterAxisAlignArg>,
    pub sizing_horizontal: Option<SizingArg>,
    pub sizing_vertical: Option<SizingArg>,
    pub auto_resize: Option<TextAutoResizeArg>,
    pub direction: Option<LayoutModeArg>,
    pub blend_mode: Option<BlendModeArg>,
}

impl BatchProps {
    fn has_any(&self) -> bool {
        self.name.is_some()
            || self.x.is_some()
            || self.y.is_some()
            || self.width.is_some()
            || self.height.is_some()
            || self.rotation.is_some()
            || self.opacity.is_some()
            || self.corner_radius.is_some()
            || self.visible.is_some()
            || self.locked.is_some()
            || self.clip_content.is_some()
            || self.fill.is_some()
            || self.clear_fill == Some(true)
            || self.text.is_some()
            || self.style.is_some()
            || self.spacing.is_some()
            || self.padding.is_some()
            || self.padding_horizontal.is_some()
            || self.padding_vertical.is_some()
            || self.align.is_some()
            || self.counter_align.is_some()
            || self.sizing_horizontal.is_some()
            || self.sizing_vertical.is_some()
            || self.auto_resize.is_some()
            || self.direction.is_some()
            || self.blend_mode.is_some()
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchUpdateOperation {
    pub id: String,
    pub props: BatchProps,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchUpdateArgs {
    pub operations: Vec<BatchUpdateOperation>,
}

#[must_use]
pub fn batch_update_tool() -> ToolDef {
    ToolDef {
        info: make_info::<BatchUpdateArgs>(
            "batch_update",
            "Apply property updates to many nodes atomically in one transaction.",
            ToolCategory::Structure,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "updated": {"type": "integer"},
                    "results": {"type": "array", "items": {"type": "object"}}
                }),
                &["updated", "results"],
            ),
        ),
        handler: batch_update,
    }
}

fn batch_update(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: BatchUpdateArgs = parse_args("batch_update", arguments)?;
    if args.operations.is_empty() {
        return Err(invalid("batch_update requires at least one operation"));
    }
    if args.operations.len() > MAX_BATCH_OPERATIONS {
        return Err(ToolError::LimitExceeded(format!(
            "batch_update exceeds the {MAX_BATCH_OPERATIONS}-operation limit"
        )));
    }
    let limits = context.limits().clone();
    let mut parsed = Vec::with_capacity(args.operations.len());
    for operation in &args.operations {
        context.charge_operation()?;
        if !operation.props.has_any() {
            return Err(invalid(
                "each batch operation requires at least one property",
            ));
        }
        let id = parse_node_id(context.document(), &operation.id)?;
        if context.document().is_page(id) {
            return Err(invalid("batch_update cannot update page roots"));
        }
        let props = &operation.props;
        if let Some(name) = &props.name {
            validate_string("name", name, limits.max_name_bytes)?;
        }
        if let Some(text) = &props.text {
            validate_string("text", text, limits.max_text_bytes)?;
        }
        if let Some(style) = &props.style {
            validate_text_style(style, limits.max_name_bytes)?;
        }
        if let Some(opacity) = props.opacity
            && (!opacity.is_finite() || !(0.0..=1.0).contains(&opacity))
        {
            return Err(invalid("opacity must be finite and within 0.0..=1.0"));
        }
        if let Some(radius) = props.corner_radius
            && (!radius.is_finite() || radius < 0.0)
        {
            return Err(invalid("corner_radius must be finite and non-negative"));
        }
        if props.fill.is_some() && props.clear_fill == Some(true) {
            return Err(invalid("fill and clear_fill cannot be combined"));
        }
        if let Some(fill) = &props.fill {
            parse_color(fill)?;
        }
        for (field, value) in [
            ("x", props.x),
            ("y", props.y),
            ("width", props.width),
            ("height", props.height),
            ("rotation", props.rotation),
        ] {
            if value.is_some_and(|value| !value.is_finite()) {
                return Err(invalid(format!("{field} must be finite")));
            }
        }
        if props.width.is_some_and(|value| value < 0.0)
            || props.height.is_some_and(|value| value < 0.0)
        {
            return Err(invalid("width and height must be non-negative"));
        }
        for (field, value) in [
            ("spacing", props.spacing),
            ("padding", props.padding),
            ("padding_horizontal", props.padding_horizontal),
            ("padding_vertical", props.padding_vertical),
        ] {
            if value.is_some_and(|value| !value.is_finite() || value < 0.0) {
                return Err(invalid(format!("{field} must be finite and non-negative")));
            }
        }
        let Some(node) = context.document().get(id) else {
            return Err(ToolError::NodeNotFound(operation.id.clone()));
        };
        let needs_text =
            props.text.is_some() || props.style.is_some() || props.auto_resize.is_some();
        if needs_text && !node.kind.supports_text() {
            return Err(invalid(format!(
                "node {} does not support text properties",
                operation.id
            )));
        }
        let needs_layout = props.spacing.is_some()
            || props.padding.is_some()
            || props.padding_horizontal.is_some()
            || props.padding_vertical.is_some()
            || props.align.is_some()
            || props.counter_align.is_some()
            || props.sizing_horizontal.is_some()
            || props.sizing_vertical.is_some()
            || props.direction.is_some();
        if needs_layout && !node.kind.can_have_children() {
            return Err(invalid(format!(
                "node {} cannot contain layout children",
                operation.id
            )));
        }
        parsed.push((id, parsed.len()));
    }
    let budget = context.budget();
    let results = context.transact("Batch update", |tx| {
        let mut results = Vec::with_capacity(parsed.len());
        for (id, operation_index) in &parsed {
            budget.charge(1)?;
            let props = &args.operations[*operation_index].props;
            let mut updated: Vec<&'static str> = Vec::new();
            let node = tx
                .document()
                .get(*id)
                .ok_or_else(|| ToolError::NodeNotFound(id.to_string()))?
                .clone();
            if props.name.is_some()
                || props.x.is_some()
                || props.y.is_some()
                || props.width.is_some()
                || props.height.is_some()
                || props.rotation.is_some()
            {
                let next = Transform {
                    x: props.x.unwrap_or(node.transform.x),
                    y: props.y.unwrap_or(node.transform.y),
                    width: props.width.unwrap_or(node.transform.width),
                    height: props.height.unwrap_or(node.transform.height),
                    rotation: props.rotation.unwrap_or(node.transform.rotation),
                };
                tx.set_transform(*id, next)?;
                if props.x.is_some() {
                    updated.push("x");
                }
                if props.y.is_some() {
                    updated.push("y");
                }
                if props.width.is_some() {
                    updated.push("width");
                }
                if props.height.is_some() {
                    updated.push("height");
                }
                if props.rotation.is_some() {
                    updated.push("rotation");
                }
            }
            if let Some(name) = &props.name {
                tx.rename(*id, name.as_str())?;
                updated.push("name");
            }
            if let Some(value) = props.visible {
                tx.set_visible(*id, value)?;
                updated.push("visible");
            }
            if let Some(value) = props.locked {
                tx.set_locked(*id, value)?;
                updated.push("locked");
            }
            if let Some(value) = props.clip_content {
                tx.set_clip_content(*id, value)?;
                updated.push("clip_content");
            }
            if let Some(opacity) = props.opacity {
                tx.set_opacity(*id, opacity)?;
                updated.push("opacity");
            }
            if let Some(radius) = props.corner_radius {
                tx.set_corner_radius(*id, open_pencil_graph::CornerRadii::uniform(radius))?;
                updated.push("corner_radius");
            }
            if let Some(fill) = &props.fill {
                tx.set_fills(
                    *id,
                    vec![open_pencil_graph::Paint::solid(parse_color(fill)?)],
                )?;
                updated.push("fill");
            } else if props.clear_fill == Some(true) {
                tx.set_fills(*id, Vec::new())?;
                updated.push("clear_fill");
            }
            if let Some(blend_mode) = props.blend_mode {
                tx.set_blend_mode(*id, blend_mode.to_graph())?;
                updated.push("blend_mode");
            }
            if props.text.is_some() || props.style.is_some() || props.auto_resize.is_some() {
                let mut payload = node.text.as_deref().cloned().unwrap_or_default();
                if let Some(text) = &props.text {
                    payload.content = text.as_str().into();
                }
                if let Some(style) = &props.style {
                    apply_text_style(&mut payload, style);
                }
                if let Some(auto_resize) = props.auto_resize {
                    let style = TextStyleArgs {
                        font_family: None,
                        font_size: None,
                        font_weight: None,
                        italic: None,
                        letter_spacing: None,
                        line_height: None,
                        align: None,
                        vertical_align: None,
                        wrap: None,
                        auto_resize: Some(auto_resize),
                    };
                    apply_text_style(&mut payload, &style);
                    updated.push("auto_resize");
                }
                if props.text.is_some() {
                    updated.push("text");
                }
                if props.style.is_some() {
                    updated.push("style");
                }
                tx.set_text(*id, payload)?;
            }
            let mut layout = node.layout;
            let mut layout_changed = false;
            if let Some(spacing) = props.spacing {
                layout.gap = spacing;
                layout_changed = true;
                updated.push("spacing");
            }
            if let Some(padding) = props.padding {
                layout.padding = Padding::uniform(padding);
                layout_changed = true;
                updated.push("padding");
            }
            if let Some(value) = props.padding_horizontal {
                layout.padding.left = value;
                layout.padding.right = value;
                layout_changed = true;
                updated.push("padding_horizontal");
            }
            if let Some(value) = props.padding_vertical {
                layout.padding.top = value;
                layout.padding.bottom = value;
                layout_changed = true;
                updated.push("padding_vertical");
            }
            if let Some(align) = props.align {
                layout.primary_align = align.to_graph();
                layout_changed = true;
                updated.push("align");
            }
            if let Some(align) = props.counter_align {
                layout.counter_align = align.to_graph();
                layout_changed = true;
                updated.push("counter_align");
            }
            if let Some(sizing) = props.sizing_horizontal {
                layout.horizontal_sizing = sizing.to_graph();
                layout_changed = true;
                updated.push("sizing_horizontal");
            }
            if let Some(sizing) = props.sizing_vertical {
                layout.vertical_sizing = sizing.to_graph();
                layout_changed = true;
                updated.push("sizing_vertical");
            }
            if let Some(direction) = props.direction {
                layout.mode = match direction {
                    LayoutModeArg::Horizontal => LayoutMode::Horizontal,
                    LayoutModeArg::Vertical => LayoutMode::Vertical,
                    LayoutModeArg::Grid => LayoutMode::Grid,
                };
                layout_changed = true;
                updated.push("direction");
            }
            if layout_changed {
                tx.set_layout(*id, layout)?;
            }
            results.push(json!({
                "id": format_node_id(*id),
                "updated": updated,
            }));
        }
        Ok(results)
    })?;
    Ok(json!({
        "updated": results.len(),
        "results": results,
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConvertToComponentsArgs {
    pub ids: Option<Vec<String>>,
    pub name: Option<String>,
}

#[must_use]
pub fn convert_to_components_tool() -> ToolDef {
    ToolDef {
        info: make_info::<ConvertToComponentsArgs>(
            "convert_to_components",
            "Convert selected or explicit nodes into reusable components.",
            ToolCategory::Component,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "count": {"type": "integer"},
                    "converted": {"type": "array", "items": {"type": "object"}}
                }),
                &["count", "converted"],
            ),
        ),
        handler: convert_to_components,
    }
}

fn convert_to_components(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: ConvertToComponentsArgs = parse_args("convert_to_components", arguments)?;
    let ids = resolve_ids(context, args.ids.as_ref(), MAX_STRUCTURE_NODES)?;
    if let Some(name) = &args.name {
        validate_string("name", name, context.limits().max_name_bytes)?;
        if ids.len() != 1 {
            return Err(invalid(
                "name can only be set when converting a single node",
            ));
        }
    }
    let ids = {
        let mut unique = Vec::new();
        for id in ids {
            if !unique.contains(&id) {
                unique.push(id);
            }
        }
        unique
    };
    let budget = context.budget();
    context.transact("Convert to components", |tx| {
        for id in &ids {
            budget.charge(1)?;
            let kind = tx
                .document()
                .get(*id)
                .ok_or_else(|| ToolError::NodeNotFound(id.to_string()))?
                .kind;
            if kind != NodeKind::Component {
                if matches!(kind, NodeKind::Instance | NodeKind::ComponentSet) {
                    return Err(invalid("node kind cannot be converted to a component"));
                }
                tx.mark_as_component(*id)?;
            }
            if let Some(name) = &args.name {
                tx.rename(*id, name.as_str())?;
            }
        }
        Ok(())
    })?;
    context.select_nodes(&ids)?;
    let document = context.document();
    let converted: Vec<Value> = ids
        .iter()
        .filter_map(|id| document.get(*id))
        .map(|node| {
            json!({
                "id": format_node_id(node.id),
                "name": node.name.as_str(),
                "kind": node.kind,
            })
        })
        .collect();
    Ok(json!({
        "count": converted.len(),
        "converted": converted,
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CombineAsVariantsArgs {
    pub ids: Option<Vec<String>>,
    pub name: Option<String>,
}

#[must_use]
pub fn combine_as_variants_tool() -> ToolDef {
    ToolDef {
        info: make_info::<CombineAsVariantsArgs>(
            "combine_as_variants",
            "Combine selected or explicit nodes into a component set of variants.",
            ToolCategory::Component,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "component_set": {"type": "object"},
                    "variants": {"type": "array", "items": {"type": "string"}}
                }),
                &["component_set", "variants"],
            ),
        ),
        handler: combine_as_variants,
    }
}

fn combine_as_variants(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: CombineAsVariantsArgs = parse_args("combine_as_variants", arguments)?;
    let ids = resolve_ids(context, args.ids.as_ref(), MAX_STRUCTURE_NODES)?;
    if let Some(name) = &args.name {
        validate_string("name", name, context.limits().max_name_bytes)?;
    }
    let mut unique = Vec::new();
    for id in ids {
        if !unique.contains(&id) {
            unique.push(id);
        }
    }
    let budget = context.budget();
    let set_id = context.transact("Combine as variants", |tx| {
        for id in &unique {
            budget.charge(1)?;
            let kind = tx
                .document()
                .get(*id)
                .ok_or_else(|| ToolError::NodeNotFound(id.to_string()))?
                .kind;
            if kind != NodeKind::Component {
                if matches!(kind, NodeKind::Instance | NodeKind::ComponentSet) {
                    return Err(invalid("node kind cannot become a variant"));
                }
                tx.mark_as_component(*id)?;
            }
        }
        let set_id = tx.create_component_set_from_ids(&unique)?;
        if let Some(name) = &args.name {
            tx.rename(set_id, name.as_str())?;
        }
        Ok(set_id)
    })?;
    context.select_one(set_id)?;
    let document = context.document();
    let node = document
        .get(set_id)
        .ok_or_else(|| ToolError::NodeNotFound(set_id.to_string()))?;
    let mut summary = node_summary(node);
    if let Some(object) = summary.as_object_mut() {
        object.insert(
            "component_ids".to_owned(),
            json!(
                unique
                    .iter()
                    .copied()
                    .map(format_node_id)
                    .collect::<Vec<_>>()
            ),
        );
    }
    Ok(json!({
        "component_set": summary,
        "variants": unique.iter().copied().map(format_node_id).collect::<Vec<_>>(),
    }))
}

#[must_use]
pub fn export_component_map_tool() -> ToolDef {
    ToolDef {
        info: make_info::<crate::tools::meta::EmptyArgs>(
            "export_component_map",
            "Export a map of components, component sets, and instances with their relationships.",
            ToolCategory::Component,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "component_count": {"type": "integer"},
                    "instance_count": {"type": "integer"},
                    "component_set_count": {"type": "integer"},
                    "components": {"type": "array", "items": {"type": "object"}},
                    "instances": {"type": "array", "items": {"type": "object"}},
                    "component_sets": {"type": "array", "items": {"type": "object"}}
                }),
                &[
                    "component_count",
                    "instance_count",
                    "component_set_count",
                    "components",
                    "instances",
                    "component_sets",
                ],
            ),
        ),
        handler: export_component_map,
    }
}

fn export_component_map(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let _: crate::tools::meta::EmptyArgs = parse_args("export_component_map", arguments)?;
    let limits = context.limits().clone();
    let document = context.document();
    if document.node_count() > limits.max_tree_nodes {
        return Err(ToolError::LimitExceeded(format!(
            "document exceeds the {}-node component map limit",
            limits.max_tree_nodes
        )));
    }
    let mut components = Vec::new();
    let mut instances = Vec::new();
    let mut sets = Vec::new();
    for node in document.nodes() {
        context.charge_operation()?;
        match node.kind {
            NodeKind::Component => {
                let instance_count = document
                    .nodes()
                    .filter(|candidate| {
                        candidate.kind == NodeKind::Instance
                            && candidate.component_id == Some(node.id)
                    })
                    .count();
                components.push(json!({
                    "id": format_node_id(node.id),
                    "name": node.name.as_str(),
                    "component_set_id": node.component_set_id.map(format_node_id),
                    "instance_count": instance_count,
                    "child_count": node.children.len(),
                }));
            }
            NodeKind::Instance => {
                instances.push(json!({
                    "id": format_node_id(node.id),
                    "name": node.name.as_str(),
                    "component_id": node.component_id.map(format_node_id),
                    "override_count": node.instance_overrides.len(),
                }));
            }
            NodeKind::ComponentSet => {
                let children: Vec<String> =
                    node.children.iter().copied().map(format_node_id).collect();
                sets.push(json!({
                    "id": format_node_id(node.id),
                    "name": node.name.as_str(),
                    "children": children,
                }));
            }
            _ => {}
        }
    }
    Ok(json!({
        "component_count": components.len(),
        "instance_count": instances.len(),
        "component_set_count": sets.len(),
        "components": components,
        "instances": instances,
        "component_sets": sets,
    }))
}
