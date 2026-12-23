//! Vector network creation, path editing, conversion, and hit testing tools.

use open_pencil_graph::{
    NodeId, NodeKind, Point, SegmentKind, Transform, VectorHit, VectorHitKind, VectorNetwork,
    VectorSegment, VectorSegmentControls, VectorSegmentHit, VertexType,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::registry::{ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args};
use crate::values::{format_node_id, parse_node_id, validate_string};
use crate::{ToolContext, ToolError};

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

fn require_vector_node(
    context: &ToolContext,
    raw: &str,
) -> Result<(NodeId, VectorNetwork), ToolError> {
    let id = require_node(context, raw)?;
    let node = context
        .document()
        .get(id)
        .ok_or_else(|| ToolError::NodeNotFound(raw.to_owned()))?;
    if node.kind != NodeKind::Vector {
        return Err(invalid("node must be a vector path"));
    }
    Ok((id, node.vector_network.clone().unwrap_or_default()))
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PointArg {
    /// Horizontal coordinate.
    pub x: f32,
    /// Vertical coordinate.
    pub y: f32,
}

impl PointArg {
    fn to_point(self) -> Result<Point, ToolError> {
        if !self.x.is_finite() || !self.y.is_finite() {
            return Err(invalid("point coordinates must be finite"));
        }
        Ok(Point::new(self.x, self.y))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VertexTypeArg {
    Corner,
    Smooth,
    Mirrored,
}

impl VertexTypeArg {
    const fn to_graph(self) -> VertexType {
        match self {
            Self::Corner => VertexType::Corner,
            Self::Smooth => VertexType::Smooth,
            Self::Mirrored => VertexType::Mirrored,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SegmentKindArg {
    Line,
    Quadratic,
    Cubic,
}

impl SegmentKindArg {
    const fn to_graph(self) -> SegmentKind {
        match self {
            Self::Line => SegmentKind::Line,
            Self::Quadratic => SegmentKind::Quadratic,
            Self::Cubic => SegmentKind::Cubic,
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SegmentControlsArg {
    Line,
    Quadratic {
        control: PointArg,
    },
    Cubic {
        control1: PointArg,
        control2: PointArg,
    },
}

impl SegmentControlsArg {
    fn to_graph(self) -> Result<VectorSegmentControls, ToolError> {
        match self {
            Self::Line => Ok(VectorSegmentControls::Line),
            Self::Quadratic { control } => Ok(VectorSegmentControls::Quadratic {
                control: control.to_point()?,
            }),
            Self::Cubic { control1, control2 } => Ok(VectorSegmentControls::Cubic {
                control1: control1.to_point()?,
                control2: control2.to_point()?,
            }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CoordinateSpaceArg {
    #[default]
    Local,
    World,
}

fn charge_network(context: &ToolContext, network: &VectorNetwork) -> Result<(), ToolError> {
    context.check_budget()?;
    let count = network
        .vertices
        .len()
        .saturating_add(network.segments.len())
        .max(1);
    context.charge_operations(u64::try_from(count).unwrap_or(u64::MAX))?;
    context.check_budget()
}

fn parse_network_value(value: &Value) -> Result<VectorNetwork, ToolError> {
    let network: VectorNetwork = match value {
        Value::String(text) => serde_json::from_str(text)
            .map_err(|error| invalid(format!("invalid vector network JSON: {error}")))?,
        other => serde_json::from_value(other.clone())
            .map_err(|error| invalid(format!("invalid vector network: {error}")))?,
    };
    network
        .validate()
        .map_err(|error| invalid(format!("invalid vector network: {error}")))?;
    Ok(network)
}

fn parse_network_args(
    vector_network: Option<Value>,
    path: Option<&str>,
) -> Result<VectorNetwork, ToolError> {
    match (vector_network, path) {
        (Some(value), None) => parse_network_value(&value),
        (None, Some(data)) => VectorNetwork::from_svg_path(data)
            .map_err(|error| invalid(format!("invalid SVG path: {error}"))),
        (Some(_), Some(_)) => Err(invalid("pass either vector_network or path, not both")),
        (None, None) => Err(invalid("vector_network or path is required")),
    }
}

fn network_response(id: NodeId, network: &VectorNetwork) -> Result<Value, ToolError> {
    let value = serde_json::to_value(network)
        .map_err(|error| ToolError::Serialization(error.to_string()))?;
    Ok(json!({
        "id": format_node_id(id),
        "svg_path": network.to_svg_path(),
        "vector_network": value,
    }))
}

fn hit_to_json(hit: VectorHit) -> Value {
    let (kind, index) = match hit.kind {
        VectorHitKind::Vertex(index) => ("vertex", index),
        VectorHitKind::HandleIn(index) => ("handle_in", index),
        VectorHitKind::HandleOut(index) => ("handle_out", index),
        VectorHitKind::Segment(index) => ("segment", index),
    };
    json!({
        "kind": kind,
        "index": index,
        "point": {"x": hit.point.x, "y": hit.point.y},
        "distance": hit.distance,
        "parameter": hit.parameter,
    })
}

fn segment_hit_to_json(hit: VectorSegmentHit) -> Value {
    json!({
        "segment": hit.segment,
        "t": hit.t,
        "point": {"x": hit.point.x, "y": hit.point.y},
        "distance": hit.distance,
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetVectorNetworkArgs {
    pub id: String,
}

#[must_use]
pub fn get_vector_network_tool() -> ToolDef {
    ToolDef {
        info: make_info::<GetVectorNetworkArgs>(
            "get_vector_network",
            "Return the vector network and SVG path data of a vector node.",
            ToolCategory::Design,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "svg_path": {"type": "string"},
                    "vector_network": {"type": "object"}
                }),
                &["id", "svg_path", "vector_network"],
            ),
        ),
        handler: get_vector_network,
    }
}

fn get_vector_network(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: GetVectorNetworkArgs = parse_args("get_vector_network", arguments)?;
    let (id, network) = require_vector_node(context, &args.id)?;
    network_response(id, &network)
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateVectorPathArgs {
    /// Parent node id; defaults to the current page.
    pub parent_id: Option<String>,
    /// Layer name.
    pub name: Option<String>,
    /// SVG path data.
    pub path: Option<String>,
    /// Vector network JSON object or string.
    pub vector_network: Option<Value>,
    /// Node x position.
    pub x: Option<f32>,
    /// Node y position.
    pub y: Option<f32>,
    /// Node width.
    pub width: Option<f32>,
    /// Node height.
    pub height: Option<f32>,
}

#[must_use]
pub fn create_vector_path_tool() -> ToolDef {
    ToolDef {
        info: make_info::<CreateVectorPathArgs>(
            "create_vector_path",
            "Create a vector path node from SVG path data or a VectorNetwork JSON.",
            ToolCategory::Design,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "svg_path": {"type": "string"},
                    "vector_network": {"type": "object"}
                }),
                &["id", "svg_path", "vector_network"],
            ),
        ),
        handler: create_vector_path,
    }
}

fn create_vector_path(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: CreateVectorPathArgs = parse_args("create_vector_path", arguments)?;
    context.check_budget()?;
    let mut network = parse_network_args(args.vector_network, args.path.as_deref())?;
    charge_network(context, &network)?;
    let parent = match args.parent_id.as_deref() {
        Some(raw) => require_node(context, raw)?,
        None => context
            .current_page()
            .ok_or_else(|| invalid("context has no current page"))?,
    };
    let name = args.name.unwrap_or_else(|| "Vector".to_owned());
    let limits = context.limits().clone();
    validate_string("name", &name, limits.max_name_bytes)?;
    let bounds = network.bounds().unwrap_or_default();
    if bounds.x != 0.0 || bounds.y != 0.0 {
        network
            .translate(-bounds.x, -bounds.y)
            .map_err(|error| invalid(error.to_string()))?;
    }
    for (field, value) in [
        ("x", args.x),
        ("y", args.y),
        ("width", args.width),
        ("height", args.height),
    ] {
        if value.is_some_and(|number| !number.is_finite()) {
            return Err(invalid(format!("{field} must be finite")));
        }
    }
    let x = args.x.unwrap_or(bounds.x);
    let y = args.y.unwrap_or(bounds.y);
    let width = args.width.unwrap_or(bounds.width.max(1.0));
    let height = args.height.unwrap_or(bounds.height.max(1.0));
    if width < 0.0 || height < 0.0 {
        return Err(invalid("width and height must be non-negative"));
    }
    let id = context.transact("Create vector path", |tx| {
        let id = tx.create_node(Some(parent), NodeKind::Vector, name.as_str())?;
        tx.set_transform(id, Transform::new(x, y, width, height))?;
        tx.set_vector_network(id, Some(network.clone()))?;
        Ok(id)
    })?;
    context.check_budget()?;
    let stored = context
        .document()
        .vector_network(id)
        .ok_or_else(|| invalid("vector network was not stored"))?;
    network_response(id, stored)
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetVectorNetworkArgs {
    pub id: String,
    /// Vector network JSON object or string.
    pub vector_network: Option<Value>,
    /// SVG path data.
    pub path: Option<String>,
}

#[must_use]
pub fn set_vector_network_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SetVectorNetworkArgs>(
            "set_vector_network",
            "Replace a vector node's geometry from SVG path data or a VectorNetwork JSON.",
            ToolCategory::Design,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "svg_path": {"type": "string"},
                    "vector_network": {"type": "object"}
                }),
                &["id", "svg_path", "vector_network"],
            ),
        ),
        handler: set_vector_network,
    }
}

fn set_vector_network(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: SetVectorNetworkArgs = parse_args("set_vector_network", arguments)?;
    context.check_budget()?;
    let (id, _) = require_vector_node(context, &args.id)?;
    let network = parse_network_args(args.vector_network, args.path.as_deref())?;
    charge_network(context, &network)?;
    context.transact("Set vector network", |tx| {
        tx.set_vector_network(id, Some(network.clone()))?;
        Ok(())
    })?;
    context.check_budget()?;
    let stored = context
        .document()
        .vector_network(id)
        .ok_or_else(|| invalid("vector network was not stored"))?;
    network_response(id, stored)
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveVertexArgs {
    pub id: String,
    /// Vertex index.
    pub vertex: usize,
    /// New local x.
    pub x: f32,
    /// New local y.
    pub y: f32,
}

#[must_use]
pub fn move_vertex_tool() -> ToolDef {
    ToolDef {
        info: make_info::<MoveVertexArgs>(
            "move_vertex",
            "Move one vertex of a vector path to a local position.",
            ToolCategory::Design,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "svg_path": {"type": "string"},
                    "vector_network": {"type": "object"}
                }),
                &["id", "svg_path", "vector_network"],
            ),
        ),
        handler: move_vertex,
    }
}

fn move_vertex(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: MoveVertexArgs = parse_args("move_vertex", arguments)?;
    let (id, _) = require_vector_node(context, &args.id)?;
    let point = PointArg {
        x: args.x,
        y: args.y,
    }
    .to_point()?;
    context.transact("Move vector vertex", |tx| {
        tx.move_vector_vertex(id, args.vertex, point)?;
        Ok(())
    })?;
    let network = context
        .document()
        .vector_network(id)
        .ok_or_else(|| invalid("vector network is missing"))?;
    network_response(id, network)
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddVertexArgs {
    pub id: String,
    pub x: f32,
    pub y: f32,
}

#[must_use]
pub fn add_vertex_tool() -> ToolDef {
    ToolDef {
        info: make_info::<AddVertexArgs>(
            "add_vertex",
            "Append a vertex to a vector path.",
            ToolCategory::Design,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "vertex": {"type": "integer"},
                    "svg_path": {"type": "string"},
                    "vector_network": {"type": "object"}
                }),
                &["id", "vertex", "svg_path", "vector_network"],
            ),
        ),
        handler: add_vertex,
    }
}

fn add_vertex(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: AddVertexArgs = parse_args("add_vertex", arguments)?;
    let (id, _) = require_vector_node(context, &args.id)?;
    let point = PointArg {
        x: args.x,
        y: args.y,
    }
    .to_point()?;
    let index = context.transact("Add vector vertex", |tx| {
        let index = tx.add_vector_vertex(id, point.x, point.y)?;
        Ok(index)
    })?;
    let network = context
        .document()
        .vector_network(id)
        .ok_or_else(|| invalid("vector network is missing"))?;
    let mut response = network_response(id, network)?;
    if let Some(object) = response.as_object_mut() {
        object.insert("vertex".to_owned(), json!(index));
    }
    Ok(response)
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveVertexArgs {
    pub id: String,
    pub vertex: usize,
}

#[must_use]
pub fn remove_vertex_tool() -> ToolDef {
    ToolDef {
        info: make_info::<RemoveVertexArgs>(
            "remove_vertex",
            "Remove a vertex and its attached segments from a vector path.",
            ToolCategory::Design,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "svg_path": {"type": "string"},
                    "vector_network": {"type": "object"}
                }),
                &["id", "svg_path", "vector_network"],
            ),
        ),
        handler: remove_vertex,
    }
}

fn remove_vertex(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: RemoveVertexArgs = parse_args("remove_vertex", arguments)?;
    let (id, _) = require_vector_node(context, &args.id)?;
    context.transact("Remove vector vertex", |tx| {
        tx.remove_vector_vertex(id, args.vertex)?;
        Ok(())
    })?;
    let network = context
        .document()
        .vector_network(id)
        .ok_or_else(|| invalid("vector network is missing"))?;
    network_response(id, network)
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetVertexHandlesArgs {
    pub id: String,
    pub vertex: usize,
    pub handle_in: Option<PointArg>,
    pub handle_out: Option<PointArg>,
    pub vertex_type: Option<VertexTypeArg>,
}

#[must_use]
pub fn set_vertex_handles_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SetVertexHandlesArgs>(
            "set_vertex_handles",
            "Set relative Bezier handles and handle behavior on a vector vertex.",
            ToolCategory::Design,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "svg_path": {"type": "string"},
                    "vector_network": {"type": "object"}
                }),
                &["id", "svg_path", "vector_network"],
            ),
        ),
        handler: set_vertex_handles,
    }
}

fn set_vertex_handles(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: SetVertexHandlesArgs = parse_args("set_vertex_handles", arguments)?;
    let (id, _) = require_vector_node(context, &args.id)?;
    let handle_in = args.handle_in.map(PointArg::to_point).transpose()?;
    let handle_out = args.handle_out.map(PointArg::to_point).transpose()?;
    let vertex_type = args.vertex_type.map(VertexTypeArg::to_graph);
    context.transact("Set vertex handles", |tx| {
        tx.set_vector_vertex_handles(id, args.vertex, handle_in, handle_out, vertex_type)?;
        Ok(())
    })?;
    let network = context
        .document()
        .vector_network(id)
        .ok_or_else(|| invalid("vector network is missing"))?;
    network_response(id, network)
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddSegmentArgs {
    pub id: String,
    pub start: usize,
    pub end: usize,
    pub controls: Option<SegmentControlsArg>,
}

#[must_use]
pub fn add_segment_tool() -> ToolDef {
    ToolDef {
        info: make_info::<AddSegmentArgs>(
            "add_segment",
            "Add a line, quadratic, or cubic segment between two vector vertices.",
            ToolCategory::Design,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "segment": {"type": "integer"},
                    "svg_path": {"type": "string"},
                    "vector_network": {"type": "object"}
                }),
                &["id", "segment", "svg_path", "vector_network"],
            ),
        ),
        handler: add_segment,
    }
}

fn add_segment(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: AddSegmentArgs = parse_args("add_segment", arguments)?;
    let (id, _) = require_vector_node(context, &args.id)?;
    let controls = match args.controls {
        Some(controls) => controls.to_graph()?,
        None => VectorSegmentControls::Line,
    };
    let segment = VectorSegment::new(args.start, args.end, controls);
    let index = context.transact("Add vector segment", |tx| {
        let index = tx.add_vector_segment(id, segment)?;
        Ok(index)
    })?;
    let network = context
        .document()
        .vector_network(id)
        .ok_or_else(|| invalid("vector network is missing"))?;
    let mut response = network_response(id, network)?;
    if let Some(object) = response.as_object_mut() {
        object.insert("segment".to_owned(), json!(index));
    }
    Ok(response)
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveSegmentArgs {
    pub id: String,
    pub segment: usize,
}

#[must_use]
pub fn remove_segment_tool() -> ToolDef {
    ToolDef {
        info: make_info::<RemoveSegmentArgs>(
            "remove_segment",
            "Remove one segment from a vector path.",
            ToolCategory::Design,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "svg_path": {"type": "string"},
                    "vector_network": {"type": "object"}
                }),
                &["id", "svg_path", "vector_network"],
            ),
        ),
        handler: remove_segment,
    }
}

fn remove_segment(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: RemoveSegmentArgs = parse_args("remove_segment", arguments)?;
    let (id, _) = require_vector_node(context, &args.id)?;
    context.transact("Remove vector segment", |tx| {
        tx.remove_vector_segment(id, args.segment)?;
        Ok(())
    })?;
    let network = context
        .document()
        .vector_network(id)
        .ok_or_else(|| invalid("vector network is missing"))?;
    network_response(id, network)
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClosePathArgs {
    pub id: String,
}

#[must_use]
pub fn close_path_tool() -> ToolDef {
    ToolDef {
        info: make_info::<ClosePathArgs>(
            "close_path",
            "Close an open vector path by connecting its last endpoint to its start.",
            ToolCategory::Design,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "closed": {"type": "boolean"},
                    "svg_path": {"type": "string"},
                    "vector_network": {"type": "object"}
                }),
                &["id", "closed", "svg_path", "vector_network"],
            ),
        ),
        handler: close_path,
    }
}

fn close_path(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: ClosePathArgs = parse_args("close_path", arguments)?;
    let (id, _) = require_vector_node(context, &args.id)?;
    let closed = context.transact("Close vector path", |tx| Ok(tx.close_vector_path(id)?))?;
    let network = context
        .document()
        .vector_network(id)
        .ok_or_else(|| invalid("vector network is missing"))?;
    let mut response = network_response(id, network)?;
    if let Some(object) = response.as_object_mut() {
        object.insert("closed".to_owned(), json!(closed));
    }
    Ok(response)
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConvertPathArgs {
    pub id: String,
    /// Target segment kind.
    pub to: SegmentKindArg,
    /// Convert only this segment index; omit to convert all segments.
    pub segment: Option<usize>,
}

#[must_use]
pub fn convert_path_tool() -> ToolDef {
    ToolDef {
        info: make_info::<ConvertPathArgs>(
            "convert_path",
            "Convert one or all segments of a vector path to line, quadratic, or cubic geometry.",
            ToolCategory::Design,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "svg_path": {"type": "string"},
                    "vector_network": {"type": "object"}
                }),
                &["id", "svg_path", "vector_network"],
            ),
        ),
        handler: convert_path,
    }
}

fn convert_path(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: ConvertPathArgs = parse_args("convert_path", arguments)?;
    let (id, _) = require_vector_node(context, &args.id)?;
    let target = args.to.to_graph();
    context.transact("Convert vector path", |tx| {
        match args.segment {
            Some(index) => tx.convert_vector_segment(id, index, target)?,
            None => tx.convert_vector_segments(id, target)?,
        }
        Ok(())
    })?;
    let network = context
        .document()
        .vector_network(id)
        .ok_or_else(|| invalid("vector network is missing"))?;
    network_response(id, network)
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HitTestVectorNetworkArgs {
    pub id: String,
    pub x: f32,
    pub y: f32,
    /// Hit tolerance in coordinate-space units.
    pub tolerance: Option<f32>,
    /// Coordinate space of the query point.
    pub coordinate_space: Option<CoordinateSpaceArg>,
}

#[must_use]
pub fn hit_test_vector_network_tool() -> ToolDef {
    ToolDef {
        info: make_info::<HitTestVectorNetworkArgs>(
            "hit_test_vector_network",
            "Hit test vector vertices, handles, and segments at a local or world point.",
            ToolCategory::Design,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "hit": {"type": ["object", "null"]}
                }),
                &["id", "hit"],
            ),
        ),
        handler: hit_test_vector_network,
    }
}

fn hit_test_vector_network(
    context: &mut ToolContext,
    arguments: &Value,
) -> Result<Value, ToolError> {
    let args: HitTestVectorNetworkArgs = parse_args("hit_test_vector_network", arguments)?;
    let id = require_node(context, &args.id)?;
    let point = PointArg {
        x: args.x,
        y: args.y,
    }
    .to_point()?;
    let tolerance = args.tolerance.unwrap_or(8.0);
    if !tolerance.is_finite() || tolerance < 0.0 {
        return Err(invalid("tolerance must be finite and non-negative"));
    }
    if context.document().vector_network(id).is_none() {
        return Err(invalid("node has no vector network"));
    }
    context.check_budget()?;
    context.charge_operation()?;
    let hit = match args.coordinate_space.unwrap_or_default() {
        CoordinateSpaceArg::Local => context
            .document()
            .hit_test_vector_local(id, point, tolerance),
        CoordinateSpaceArg::World => context
            .document()
            .hit_test_vector_world(id, point, tolerance),
    };
    context.check_budget()?;
    Ok(json!({
        "id": format_node_id(id),
        "hit": hit.map(hit_to_json),
    }))
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PathPointArgs {
    pub id: String,
    pub x: f32,
    pub y: f32,
    /// Coordinate space of the query point.
    pub coordinate_space: Option<CoordinateSpaceArg>,
}

#[must_use]
pub fn path_point_tool() -> ToolDef {
    ToolDef {
        info: make_info::<PathPointArgs>(
            "path_point",
            "Find the closest point on a vector path to a local or world query point.",
            ToolCategory::Design,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "point": {"type": ["object", "null"]}
                }),
                &["id", "point"],
            ),
        ),
        handler: path_point,
    }
}

fn path_point(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: PathPointArgs = parse_args("path_point", arguments)?;
    let id = require_node(context, &args.id)?;
    let point = PointArg {
        x: args.x,
        y: args.y,
    }
    .to_point()?;
    if context.document().vector_network(id).is_none() {
        return Err(invalid("node has no vector network"));
    }
    context.check_budget()?;
    context.charge_operation()?;
    let hit = match args.coordinate_space.unwrap_or_default() {
        CoordinateSpaceArg::Local => context.document().vector_path_point_local(id, point),
        CoordinateSpaceArg::World => context.document().vector_path_point_world(id, point),
    };
    context.check_budget()?;
    Ok(json!({
        "id": format_node_id(id),
        "point": hit.map(segment_hit_to_json),
    }))
}
