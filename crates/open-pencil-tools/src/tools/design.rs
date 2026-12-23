//! Layer styling, geometry queries, and alignment tools.

use open_pencil_graph::{CornerRadii, NodeId, Rect};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::registry::{ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args};
use crate::rendering::{node_bounds, page_content_bounds};
use crate::values::{format_node_id, node_summary, parse_node_id, resolve_page_arg};
use crate::{ToolContext, ToolError};

const MAX_BATCH_NODES: usize = 5_000;

fn invalid(message: impl Into<String>) -> ToolError {
    ToolError::InvalidInput(message.into())
}

fn require_node(context: &ToolContext, raw: &str) -> Result<NodeId, ToolError> {
    let id = parse_node_id(context.document(), raw)?;
    if context.document().is_page(id) {
        return Err(invalid("operation requires a non-page node"));
    }
    Ok(id)
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetRadiusArgs {
    pub id: String,
    pub radius: Option<f32>,
    pub top_left: Option<f32>,
    pub top_right: Option<f32>,
    pub bottom_right: Option<f32>,
    pub bottom_left: Option<f32>,
}

#[must_use]
pub fn set_radius_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SetRadiusArgs>(
            "set_radius",
            "Set a uniform or per-corner corner radius on a node.",
            ToolCategory::Design,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "corner_radius": {"type": "object"}
                }),
                &["id", "corner_radius"],
            ),
        ),
        handler: set_radius,
    }
}

fn set_radius(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: SetRadiusArgs = parse_args("set_radius", arguments)?;
    if args.radius.is_none()
        && args.top_left.is_none()
        && args.top_right.is_none()
        && args.bottom_right.is_none()
        && args.bottom_left.is_none()
    {
        return Err(invalid("set_radius requires radius or a corner value"));
    }
    let id = require_node(context, &args.id)?;
    let existing = context
        .document()
        .get(id)
        .ok_or_else(|| ToolError::NodeNotFound(args.id.clone()))?
        .corner_radius;
    let mut radii = match args.radius {
        Some(radius) => CornerRadii::uniform(radius),
        None => existing,
    };
    if let Some(value) = args.top_left {
        radii.top_left = value;
    }
    if let Some(value) = args.top_right {
        radii.top_right = value;
    }
    if let Some(value) = args.bottom_right {
        radii.bottom_right = value;
    }
    if let Some(value) = args.bottom_left {
        radii.bottom_left = value;
    }
    if !radii.is_valid() {
        return Err(invalid("corner radii must be finite and non-negative"));
    }
    context.transact("Set radius", |tx| {
        tx.set_corner_radius(id, radii)?;
        Ok(())
    })?;
    let value =
        serde_json::to_value(radii).map_err(|error| ToolError::Serialization(error.to_string()))?;
    Ok(json!({
        "id": format_node_id(id),
        "corner_radius": value,
    }))
}

macro_rules! bool_property_tool {
    ($args:ident, $tool_fn:ident, $handler:ident, $name:literal, $description:literal, $field:ident, $field_name:literal, $method:ident) => {
        #[derive(Debug, Deserialize, JsonSchema)]
        #[serde(deny_unknown_fields)]
        pub struct $args {
            pub id: String,
            pub $field: bool,
        }

        #[must_use]
        pub fn $tool_fn() -> ToolDef {
            ToolDef {
                info: make_info::<$args>(
                    $name,
                    $description,
                    ToolCategory::Design,
                    ToolPolicy::mutating(),
                    output_object(
                        json!({
                            "id": {"type": "string"},
                            $field_name: {"type": "boolean"}
                        }),
                        &["id", $field_name],
                    ),
                ),
                handler: $handler,
            }
        }

        fn $handler(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
            let args: $args = parse_args($name, arguments)?;
            let id = require_node(context, &args.id)?;
            let value = args.$field;
            context.transact($description, |tx| {
                tx.$method(id, value)?;
                Ok(())
            })?;
            Ok(json!({
                "id": format_node_id(id),
                $field_name: value,
            }))
        }
    };
}

bool_property_tool!(
    SetVisibleArgs,
    set_visible_tool,
    set_visible,
    "set_visible",
    "Show or hide a node.",
    visible,
    "visible",
    set_visible
);

bool_property_tool!(
    SetLockedArgs,
    set_locked_tool,
    set_locked,
    "set_locked",
    "Lock or unlock a node.",
    locked,
    "locked",
    set_locked
);

bool_property_tool!(
    SetClipContentArgs,
    set_clip_content_tool,
    set_clip_content,
    "set_clip_content",
    "Enable or disable clipping children to a node's bounds.",
    clip_content,
    "clip_content",
    set_clip_content
);

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetOpacityArgs {
    pub id: String,
    pub opacity: f32,
}

#[must_use]
pub fn set_opacity_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SetOpacityArgs>(
            "set_opacity",
            "Set a node's layer opacity in the 0.0..=1.0 range.",
            ToolCategory::Design,
            ToolPolicy::mutating(),
            output_object(
                json!({"id": {"type": "string"}, "opacity": {"type": "number"}}),
                &["id", "opacity"],
            ),
        ),
        handler: set_opacity,
    }
}

fn set_opacity(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: SetOpacityArgs = parse_args("set_opacity", arguments)?;
    if !args.opacity.is_finite() || !(0.0..=1.0).contains(&args.opacity) {
        return Err(invalid("opacity must be finite and within 0.0..=1.0"));
    }
    let id = require_node(context, &args.id)?;
    context.transact("Set opacity", |tx| {
        tx.set_opacity(id, args.opacity)?;
        Ok(())
    })?;
    Ok(json!({"id": format_node_id(id), "opacity": args.opacity}))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetRotationArgs {
    pub id: String,
    pub rotation: f32,
}

#[must_use]
pub fn set_rotation_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SetRotationArgs>(
            "set_rotation",
            "Set a node's rotation in degrees clockwise.",
            ToolCategory::Design,
            ToolPolicy::mutating(),
            output_object(
                json!({"id": {"type": "string"}, "rotation": {"type": "number"}}),
                &["id", "rotation"],
            ),
        ),
        handler: set_rotation,
    }
}

fn set_rotation(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: SetRotationArgs = parse_args("set_rotation", arguments)?;
    if !args.rotation.is_finite() {
        return Err(invalid("rotation must be finite"));
    }
    let id = require_node(context, &args.id)?;
    context.transact("Set rotation", |tx| {
        tx.set_rotation(id, args.rotation)?;
        Ok(())
    })?;
    Ok(json!({"id": format_node_id(id), "rotation": args.rotation}))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetBoundsArgs {
    pub id: Option<String>,
    pub ids: Option<Vec<String>>,
    pub page: Option<String>,
    pub include_selection: Option<bool>,
}

fn bounds_json(rect: Rect) -> Value {
    json!({
        "x": rect.x,
        "y": rect.y,
        "width": rect.width,
        "height": rect.height,
    })
}

#[must_use]
pub fn get_bounds_tool() -> ToolDef {
    ToolDef {
        info: make_info::<GetBoundsArgs>(
            "get_bounds",
            "Return absolute bounds for one node, a list of nodes, the selection, or page content.",
            ToolCategory::Node,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "bounds": {"type": ["object", "null"]},
                    "count": {"type": "integer"},
                    "items": {"type": "array", "items": {"type": "object"}}
                }),
                &["bounds", "count", "items"],
            ),
        ),
        handler: get_bounds,
    }
}

fn get_bounds(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: GetBoundsArgs = parse_args("get_bounds", arguments)?;
    if args.id.is_some() && args.ids.is_some() {
        return Err(invalid("get_bounds accepts either id or ids, not both"));
    }
    let document = context.document();
    if let Some(raw) = &args.id {
        let id = parse_node_id(document, raw)?;
        let bounds = node_bounds(document, id);
        let items = bounds.map_or_else(Vec::new, |rect| {
            vec![json!({"id": format_node_id(id), "bounds": bounds_json(rect)})]
        });
        return Ok(json!({
            "bounds": bounds.map(bounds_json),
            "count": items.len(),
            "items": items,
        }));
    }
    let ids: Vec<NodeId> = if let Some(raw_ids) = &args.ids {
        if raw_ids.len() > MAX_BATCH_NODES {
            return Err(ToolError::LimitExceeded(format!(
                "ids exceed the {MAX_BATCH_NODES}-node limit"
            )));
        }
        raw_ids
            .iter()
            .map(|raw| parse_node_id(document, raw))
            .collect::<Result<Vec<_>, _>>()?
    } else if args.include_selection.unwrap_or(true) && !context.selection().is_empty() {
        context.selection().to_vec()
    } else {
        let page = resolve_page_arg(document, context.current_page(), args.page.as_deref())?;
        return Ok(json!({
            "bounds": page_content_bounds(document, page).map(bounds_json),
            "count": document.children(page).map_or(0, <[NodeId]>::len),
            "items": [],
        }));
    };
    let mut union: Option<Rect> = None;
    let mut items = Vec::with_capacity(ids.len());
    for id in ids {
        let bounds = node_bounds(document, id);
        if let Some(rect) = bounds {
            union = Some(match union {
                Some(existing) => existing.union(rect),
                None => rect,
            });
        }
        items.push(json!({
            "id": format_node_id(id),
            "bounds": bounds.map(bounds_json),
        }));
    }
    Ok(json!({
        "bounds": union.map(bounds_json),
        "count": items.len(),
        "items": items,
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetAncestorsArgs {
    pub id: String,
}

#[must_use]
pub fn get_ancestors_tool() -> ToolDef {
    ToolDef {
        info: make_info::<GetAncestorsArgs>(
            "get_ancestors",
            "Return a node's ancestor chain from its parent up to the page root.",
            ToolCategory::Node,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "ancestors": {"type": "array", "items": {"type": "object"}},
                    "page": {"type": ["string", "null"]}
                }),
                &["id", "ancestors", "page"],
            ),
        ),
        handler: get_ancestors,
    }
}

fn get_ancestors(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: GetAncestorsArgs = parse_args("get_ancestors", arguments)?;
    let document = context.document();
    let id = parse_node_id(document, &args.id)?;
    let ancestors: Vec<Value> = document
        .ancestors(id)
        .into_iter()
        .filter_map(|ancestor| document.get(ancestor).map(node_summary))
        .collect();
    Ok(json!({
        "id": format_node_id(id),
        "ancestors": ancestors,
        "page": document.page_of(id).map(format_node_id),
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArrangeOperationArg {
    AlignLeft,
    AlignRight,
    AlignTop,
    AlignBottom,
    AlignCenterHorizontal,
    AlignCenterVertical,
    DistributeHorizontal,
    DistributeVertical,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArrangeArgs {
    pub ids: Option<Vec<String>>,
    pub operation: ArrangeOperationArg,
}

#[must_use]
pub fn arrange_tool() -> ToolDef {
    ToolDef {
        info: make_info::<ArrangeArgs>(
            "arrange",
            "Align or distribute selected or explicit nodes using absolute bounds.",
            ToolCategory::Node,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "operation": {"type": "string"},
                    "moved": {"type": "integer"},
                    "ids": {"type": "array", "items": {"type": "string"}},
                    "bounds": {"type": ["object", "null"]}
                }),
                &["operation", "moved", "ids", "bounds"],
            ),
        ),
        handler: arrange,
    }
}

fn combine_bounds(items: &[(NodeId, Rect)]) -> Option<Rect> {
    items.iter().fold(None, |acc, (_, rect)| {
        Some(match acc {
            Some(existing) => existing.union(*rect),
            None => *rect,
        })
    })
}

fn arrange(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: ArrangeArgs = parse_args("arrange", arguments)?;
    let ids: Vec<NodeId> = match &args.ids {
        Some(raw) => {
            if raw.len() > MAX_BATCH_NODES {
                return Err(ToolError::LimitExceeded(format!(
                    "arrange ids exceed the {MAX_BATCH_NODES}-node limit"
                )));
            }
            raw.iter()
                .map(|id| parse_node_id(context.document(), id))
                .collect::<Result<Vec<_>, _>>()?
        }
        None => context.selection().to_vec(),
    };
    if ids.is_empty() {
        return Err(invalid("arrange requires node ids or a selection"));
    }
    if ids.iter().any(|id| context.document().is_page(*id)) {
        return Err(invalid("arrange cannot move page roots"));
    }
    let mut items: Vec<(NodeId, Rect)> = Vec::with_capacity(ids.len());
    for id in &ids {
        let transform = context
            .document()
            .absolute_transform(*id)
            .ok_or_else(|| ToolError::NodeNotFound(id.to_string()))?;
        items.push((*id, transform.bounds()));
    }
    let Some(union) = combine_bounds(&items) else {
        return Err(invalid("arrange selection has no bounds"));
    };
    let mut moves: Vec<(NodeId, f32, f32)> = Vec::new();
    match args.operation {
        ArrangeOperationArg::AlignLeft
        | ArrangeOperationArg::AlignRight
        | ArrangeOperationArg::AlignCenterHorizontal
        | ArrangeOperationArg::AlignTop
        | ArrangeOperationArg::AlignBottom
        | ArrangeOperationArg::AlignCenterVertical => {
            for (id, rect) in &items {
                let (dx, dy) = match args.operation {
                    ArrangeOperationArg::AlignLeft => (union.x - rect.x, 0.0),
                    ArrangeOperationArg::AlignRight => (union.right() - rect.right(), 0.0),
                    ArrangeOperationArg::AlignCenterHorizontal => {
                        ((union.x + (union.width - rect.width) / 2.0) - rect.x, 0.0)
                    }
                    ArrangeOperationArg::AlignTop => (0.0, union.y - rect.y),
                    ArrangeOperationArg::AlignBottom => (0.0, union.bottom() - rect.bottom()),
                    ArrangeOperationArg::AlignCenterVertical => {
                        (0.0, (union.y + (union.height - rect.height) / 2.0) - rect.y)
                    }
                    ArrangeOperationArg::DistributeHorizontal
                    | ArrangeOperationArg::DistributeVertical => (0.0, 0.0),
                };
                moves.push((*id, dx, dy));
            }
        }
        ArrangeOperationArg::DistributeHorizontal | ArrangeOperationArg::DistributeVertical => {
            let horizontal = args.operation == ArrangeOperationArg::DistributeHorizontal;
            let mut sorted = items.clone();
            sorted.sort_by(|a, b| {
                let left = if horizontal { a.1.x } else { a.1.y };
                let right = if horizontal { b.1.x } else { b.1.y };
                left.partial_cmp(&right)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            let count = sorted.len();
            if count >= 2 {
                let first = sorted[0].1;
                let last = sorted[count - 1].1;
                let start = if horizontal { first.x } else { first.y };
                let end = if horizontal {
                    last.right()
                } else {
                    last.bottom()
                };
                let occupied: f32 = sorted
                    .iter()
                    .map(
                        |(_, rect)| {
                            if horizontal { rect.width } else { rect.height }
                        },
                    )
                    .sum();
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "the small node count converts exactly to f32"
                )]
                let gap = (end - start - occupied) / (count - 1) as f32;
                let mut cursor = start;
                for (id, rect) in &sorted {
                    let delta = if horizontal {
                        cursor - rect.x
                    } else {
                        cursor - rect.y
                    };
                    moves.push((
                        *id,
                        if horizontal { delta } else { 0.0 },
                        if horizontal { 0.0 } else { delta },
                    ));
                    cursor += gap + if horizontal { rect.width } else { rect.height };
                }
            }
        }
    }
    context.transact("Arrange nodes", |tx| {
        for (id, dx, dy) in &moves {
            if tx.document().contains(*id) && (*dx != 0.0 || *dy != 0.0) {
                tx.move_by(*id, *dx, *dy)?;
            }
        }
        Ok(())
    })?;
    let document = context.document();
    let mut after = Vec::with_capacity(ids.len());
    for id in &ids {
        if let Some(transform) = document.absolute_transform(*id) {
            after.push((*id, transform.bounds()));
        }
    }
    Ok(json!({
        "operation": args.operation,
        "moved": moves.len(),
        "ids": ids.iter().copied().map(format_node_id).collect::<Vec<_>>(),
        "bounds": combine_bounds(&after).map(bounds_json),
    }))
}
