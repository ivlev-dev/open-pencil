//! Shared `.fig` <-> graph field conversion, order keys, and preserved-source helpers.

use std::collections::BTreeMap;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use open_pencil_fig::kiwi::{Encoder, Reader, Schema};
use open_pencil_fig::model;
use open_pencil_graph::{
    AutoLayout, BlendMode, Blur, BoxShadow, Color, CornerRadii, CounterAxisAlign, DataValue,
    Effect, GradientStop, ImagePaint, ImageScaleMode, LayoutMode, MaskType, Paint, PaintKind,
    PluginData, Point, PrimaryAxisAlign, SizingMode, Stroke, StrokeAlign, StrokeCap, StrokeJoin,
    TextAlign, TextAutoResize, TextPayload, TextWrap, Transform, VerticalAlign,
};
use smol_str::SmolStr;

use crate::{IoError, IoLimits};

/// Figma's unset GUID, all ones.
pub(super) const NO_GUID: u64 = u64::MAX;

/// Separator between a plugin id and a plugin-data key in [`PluginData`].
pub(super) const PLUGIN_KEY_SEPARATOR: char = '\u{001f}';

/// OpenPencil's plugin id used for plugin-data entries it owns.
pub(super) const OPEN_PENCIL_PLUGIN_ID: &str = "open-pencil";

/// Encodes bytes as standard padded Base64.
pub(super) fn encode_b64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

/// Decodes standard padded Base64, rejecting malformed text.
pub(super) fn decode_b64(text: &str) -> Result<Vec<u8>, IoError> {
    STANDARD
        .decode(text)
        .map_err(|_| IoError::InvalidSourceMetadata("invalid base64"))
}

/// The `session:local` name of a packed GUID.
pub(super) fn guid_to_string(guid: u64) -> String {
    format!("{}:{}", guid >> 32, guid & u64::from(u32::MAX))
}

/// Packs a model GUID.
pub(super) fn guid_from_model(guid: &model::GUID) -> u64 {
    u64::from(guid.session_id) << 32 | u64::from(guid.local_id)
}

/// Unpacks a packed GUID into the model struct.
pub(super) fn guid_to_model(guid: u64) -> model::GUID {
    model::GUID {
        session_id: u32::try_from(guid >> 32).unwrap_or(0),
        local_id: u32::try_from(guid & u64::from(u32::MAX)).unwrap_or(0),
    }
}

/// Parses a `session:local` decimal GUID string.
pub(super) fn parse_guid(text: &str) -> Option<u64> {
    let (session, local) = text.split_once(':')?;
    let session: u32 = session.parse().ok()?;
    let local: u32 = local.parse().ok()?;
    Some(u64::from(session) << 32 | u64::from(local))
}

/// Casts a sanitized finite `f64` to `f32`.
#[expect(
    clippy::cast_possible_truncation,
    reason = "graph geometry and colors are stored as f32; callers clamp and check finiteness"
)]
fn f64_to_f32(value: f64) -> f32 {
    value as f32
}

/// Sanitizes a finite number, with a fallback for `NaN` or infinities.
pub(super) fn finite_f32(value: f64, fallback: f32) -> f32 {
    if value.is_finite() {
        f64_to_f32(value)
    } else {
        fallback
    }
}

/// Sanitizes a value in the `0.0..=1.0` range.
pub(super) fn clamp_unit(value: f64, fallback: f32) -> f32 {
    if value.is_finite() {
        let value = f64_to_f32(value);
        value.clamp(0.0, 1.0)
    } else {
        fallback
    }
}

/// Sanitizes an optional non-negative value, using `fallback` when missing or invalid.
pub(super) fn non_negative(value: Option<f64>, fallback: f32) -> f32 {
    match value {
        Some(value) if value.is_finite() && value >= 0.0 => f64_to_f32(value),
        _ => fallback,
    }
}

/// Sanitizes an optional number, using `fallback` when missing or non-finite.
pub(super) fn finite_or(value: Option<f64>, fallback: f32) -> f32 {
    value.map_or(fallback, |value| finite_f32(value, fallback))
}

/// Checks a string against the byte budget and rejects NUL characters Kiwi cannot store.
pub(super) fn check_string(
    text: &str,
    limits: &IoLimits,
    what: &'static str,
) -> Result<(), IoError> {
    let length = u64::try_from(text.len()).unwrap_or(u64::MAX);
    let limit = u64::try_from(limits.max_string_bytes).unwrap_or(u64::MAX);
    if length > limit {
        return Err(IoError::LimitExceeded {
            kind: what,
            limit,
            actual: length,
        });
    }
    Ok(())
}

/// Checks a string for NUL before encoding it into Kiwi.
pub(super) fn check_kiwi_string(text: &str) -> Result<(), IoError> {
    if text.as_bytes().contains(&0) {
        return Err(IoError::InvalidValue("a string contains a NUL character"));
    }
    Ok(())
}

/// Builds a `DataValue::Object` from a list of key/value pairs.
pub(super) fn data_object<const N: usize>(entries: [(&str, DataValue); N]) -> DataValue {
    let mut map = BTreeMap::new();
    for (key, value) in entries {
        map.insert(SmolStr::new(key), value);
    }
    DataValue::Object(map)
}

/// Reads an object field by key.
pub(super) fn object_get<'a>(value: &'a DataValue, key: &str) -> Option<&'a DataValue> {
    let DataValue::Object(map) = value else {
        return None;
    };
    map.get(key)
}

/// Reads an object string field by key.
pub(super) fn object_str<'a>(value: &'a DataValue, key: &str) -> Option<&'a str> {
    match object_get(value, key)? {
        DataValue::String(text) => Some(text.as_str()),
        _ => None,
    }
}

/// Reads an object number field as `u64`.
pub(super) fn object_u64(value: &DataValue, key: &str) -> Option<u64> {
    let DataValue::Number(number) = object_get(value, key)? else {
        return None;
    };
    if !number.is_finite() || *number < 0.0 {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "source metadata stores small integer fields in JSON-like numbers"
    )]
    {
        Some(*number as u64)
    }
}

/// Returns the Kiwi definition index of a named schema definition.
pub(super) fn schema_definition(schema: &Schema, name: &'static str) -> Result<usize, IoError> {
    schema
        .definition(name)
        .ok_or(IoError::Fig(open_pencil_fig::Error::Schema(name)))
}

/// Returns a field's wire id in a message definition.
pub(super) fn schema_field_id(
    schema: &Schema,
    definition: usize,
    name: &'static str,
) -> Result<u32, IoError> {
    let field = schema
        .field(Some(definition), name)
        .ok_or(IoError::Fig(open_pencil_fig::Error::Schema(name)))?;
    Ok(schema.definitions[definition]
        .fields
        .get(field)
        .ok_or(IoError::Fig(open_pencil_fig::Error::Schema(name)))?
        .id)
}

/// Returns the wire value of a named enum member.
pub(super) fn schema_enum_value(
    schema: &Schema,
    enum_definition: i32,
    name: &'static str,
) -> Result<u32, IoError> {
    let definition = usize::try_from(enum_definition)
        .map_err(|_| IoError::Fig(open_pencil_fig::Error::Schema(name)))?;
    schema
        .enum_value(Some(definition), name)
        .ok_or(IoError::Fig(open_pencil_fig::Error::Schema(name)))
}

/// Splits the top-level `Message` into fields other than `nodeChanges`, preserving their exact
/// bytes, and returns the `nodeChanges` field id.
pub(super) fn split_message(
    schema: &Schema,
    message: &[u8],
    message_definition: usize,
    node_changes_field: u32,
) -> Result<Vec<u8>, IoError> {
    let fields = &schema.definitions[message_definition].fields;
    let mut reader = Reader::new(message);
    let mut rest = Vec::new();
    loop {
        let start = reader.position;
        let id = reader
            .varuint()
            .map_err(|_| IoError::Fig(open_pencil_fig::Error::Message))?;
        if id == 0 {
            break;
        }
        let field = fields
            .iter()
            .find(|field| field.id == id)
            .ok_or(IoError::Fig(open_pencil_fig::Error::Message))?;
        reader
            .skip_typed(schema, field.ty, field.is_array)
            .map_err(|_| IoError::Fig(open_pencil_fig::Error::Message))?;
        if id != node_changes_field {
            let bytes = message
                .get(start..reader.position)
                .ok_or(IoError::Fig(open_pencil_fig::Error::Truncated))?;
            rest.extend_from_slice(bytes);
        }
    }
    if reader.position != message.len() {
        return Err(IoError::Fig(open_pencil_fig::Error::Message));
    }
    Ok(rest)
}

/// Reassembles a Kiwi message with the given record byte strings as its `nodeChanges` array.
pub(super) fn assemble_message(
    message_rest: &[u8],
    node_changes_field: u32,
    records: &[Vec<u8>],
) -> Result<Vec<u8>, IoError> {
    let count = u32::try_from(records.len())
        .map_err(|_| IoError::FigWrite(open_pencil_fig::WriteError::TooLarge))?;
    let mut encoder = Encoder::new();
    encoder.write_raw(message_rest);
    encoder.write_varuint(node_changes_field);
    encoder.write_varuint(count);
    for record in records {
        encoder.write_raw(record);
    }
    encoder.write_varuint(0);
    Ok(encoder.into_bytes())
}

/// Reads the packed GUID from an encoded `NodeChange` without decoding the whole record.
pub(super) fn peek_record_guid(
    schema: &Schema,
    node_change_definition: usize,
    guid_field: u32,
    bytes: &[u8],
) -> Result<Option<u64>, IoError> {
    let fields = &schema.definitions[node_change_definition].fields;
    let mut reader = Reader::new(bytes);
    let mut guid = None;
    loop {
        let id = reader
            .varuint()
            .map_err(|_| IoError::Kiwi("malformed node record"))?;
        if id == 0 {
            break;
        }
        let field = fields
            .iter()
            .find(|field| field.id == id)
            .ok_or(IoError::Kiwi("unknown node record field"))?;
        if id == guid_field {
            let value = decode_guid_value(schema, field.ty, &mut reader)?
                .ok_or(IoError::Kiwi("invalid GUID field"))?;
            guid = Some(value);
        } else {
            reader
                .skip_typed(schema, field.ty, field.is_array)
                .map_err(|_| IoError::Kiwi("malformed node record"))?;
        }
    }
    Ok(guid)
}

fn decode_guid_value(
    schema: &Schema,
    ty: i32,
    reader: &mut Reader<'_>,
) -> Result<Option<u64>, IoError> {
    let definition = usize::try_from(ty).map_err(|_| IoError::Kiwi("invalid GUID type"))?;
    let definition = schema
        .definitions
        .get(definition)
        .ok_or(IoError::Kiwi("invalid GUID type"))?;
    if definition.name != "GUID" {
        return Ok(None);
    }
    let mut session = 0u32;
    let mut local = 0u32;
    for field in &definition.fields {
        let value = reader
            .varuint()
            .map_err(|_| IoError::Kiwi("malformed GUID"))?;
        match field.name.as_str() {
            "sessionID" => session = value,
            "localID" => local = value,
            _ => {}
        }
    }
    Ok(Some(u64::from(session) << 32 | u64::from(local)))
}

/// Encodes a `NodeChange` into Kiwi bytes.
pub(super) fn encode_node_change(
    schema: &Schema,
    definition: usize,
    change: &model::NodeChange,
) -> Result<Vec<u8>, IoError> {
    open_pencil_fig::kiwi::to_message(schema, definition, change)
        .map_err(|error| IoError::FigWrite(open_pencil_fig::WriteError::Encode(error)))
}

/// Decodes a `NodeChange` from Kiwi bytes.
pub(super) fn decode_node_change(
    schema: &Schema,
    definition: usize,
    bytes: &[u8],
    at: usize,
) -> Result<model::NodeChange, IoError> {
    open_pencil_fig::kiwi::from_message(schema, bytes, at, definition)
        .map_err(|_| IoError::Fig(open_pencil_fig::Error::Message))
}

// ---------------------------------------------------------------------------------------------
// Graph field conversion
// ---------------------------------------------------------------------------------------------

/// The graph fields derived from one `.fig` `NodeChange`.
#[derive(Debug, Clone)]
pub(super) struct DerivedNode {
    pub(super) kind: open_pencil_graph::NodeKind,
    pub(super) name: String,
    pub(super) visible: bool,
    pub(super) locked: bool,
    pub(super) opacity: f32,
    pub(super) blend_mode: BlendMode,
    pub(super) is_mask: bool,
    pub(super) mask_type: MaskType,
    pub(super) transform: Transform,
    pub(super) corner_radius: CornerRadii,
    pub(super) fills: Vec<Paint>,
    pub(super) strokes: Vec<Stroke>,
    pub(super) effects: Vec<Effect>,
    pub(super) text: Option<Box<TextPayload>>,
    pub(super) layout: AutoLayout,
    pub(super) clip_content: bool,
    pub(super) symbol_id: Option<u64>,
    pub(super) plugin_data: PluginData,
}

/// Converts one `.fig` record into the graph representation shared by reading and patching.
pub(super) fn derive_node(
    nc: &model::NodeChange,
    limits: &IoLimits,
) -> Result<DerivedNode, IoError> {
    let plugin_data = plugin_data_from_nc(nc, limits)?;
    let kind = node_kind(nc, &plugin_data);
    let name = nc
        .name()
        .cloned()
        .unwrap_or_else(|| kind.default_name().to_owned());
    check_string(&name, limits, "string bytes")?;
    let transform = derive_transform(nc);
    let fills = derive_fills(nc, transform.width, transform.height, limits)?;
    let strokes = derive_strokes(nc, transform.width, transform.height, limits)?;
    let effects = derive_effects(nc, limits)?;
    let text = derive_text(nc, kind, limits)?;
    let layout = derive_layout(nc);
    let corner_radius = derive_corner_radii(nc);
    let clip_content = nc.frame_mask_disabled() == Some(false) && nc.resize_to_fit() != Some(true);
    let symbol_id = nc
        .symbol_data()
        .and_then(|symbol| symbol.symbol_id.as_ref())
        .map(guid_from_model)
        .filter(|guid| *guid != NO_GUID);
    Ok(DerivedNode {
        kind,
        name,
        visible: nc.visible().unwrap_or(true),
        locked: nc.locked().unwrap_or(false),
        opacity: clamp_unit(nc.opacity().unwrap_or(1.0), 1.0),
        blend_mode: nc
            .blend_mode()
            .map(map_blend_mode)
            .unwrap_or(BlendMode::Normal),
        is_mask: nc.mask().unwrap_or(false),
        mask_type: match nc.mask_type() {
            Some(model::MaskType::Outline) => MaskType::Vector,
            Some(model::MaskType::Luminance) => MaskType::Luminance,
            _ => MaskType::Alpha,
        },
        transform,
        corner_radius,
        fills,
        strokes,
        effects,
        text,
        layout,
        clip_content,
        symbol_id,
        plugin_data,
    })
}

fn plugin_value<'a>(nc: &'a model::NodeChange, wanted: &str) -> Option<&'a str> {
    nc.plugin_data()?.iter().find_map(|entry| {
        let plugin_id = entry.plugin_id.as_deref().unwrap_or("");
        let key = entry.key.as_deref()?;
        if plugin_id == OPEN_PENCIL_PLUGIN_ID && key == wanted {
            entry.value.as_deref()
        } else {
            None
        }
    })
}

/// Maps a `.fig` node type and its markers to a graph node kind.
pub(super) fn node_kind(
    nc: &model::NodeChange,
    _plugin_data: &PluginData,
) -> open_pencil_graph::NodeKind {
    use open_pencil_fig::model::NodeType;
    use open_pencil_graph::NodeKind;

    if let Some(NodeType::Frame) = nc.r#type() {
        let plugin_node_type = plugin_value(nc, "nodeType");
        let has_variant_prop = nc.component_prop_defs().is_some_and(|defs| {
            defs.iter()
                .any(|def| matches!(def.r#type, Some(model::ComponentPropType::Variant)))
        });
        if plugin_node_type == Some("COMPONENT_SET")
            || has_variant_prop
            || nc.is_state_group() == Some(true)
        {
            return NodeKind::ComponentSet;
        }
        if plugin_node_type == Some("SPEC") {
            return NodeKind::Spec;
        }
        let is_group = nc.resize_to_fit() == Some(true)
            && matches!(nc.stack_mode(), None | Some(model::StackMode::None));
        if is_group {
            return NodeKind::Group;
        }
    }
    match nc.r#type() {
        Some(NodeType::Canvas) => NodeKind::Canvas,
        Some(NodeType::Group) => NodeKind::Group,
        Some(NodeType::Frame) => NodeKind::Frame,
        Some(NodeType::BooleanOperation) => NodeKind::BooleanOperation,
        Some(NodeType::Vector) => NodeKind::Vector,
        Some(NodeType::Star) => NodeKind::Star,
        Some(NodeType::Line) => NodeKind::Line,
        Some(NodeType::Ellipse) => NodeKind::Ellipse,
        Some(NodeType::Rectangle | NodeType::RoundedRectangle) => NodeKind::Rectangle,
        Some(NodeType::RegularPolygon) => NodeKind::Polygon,
        Some(NodeType::Text | NodeType::TextPath) => NodeKind::Text,
        Some(NodeType::Symbol | NodeType::CodeComponent) => NodeKind::Component,
        Some(NodeType::Instance | NodeType::CodeInstance) => NodeKind::Instance,
        Some(NodeType::Sticky) => NodeKind::Sticky,
        Some(NodeType::ShapeWithText) => NodeKind::ShapeWithText,
        Some(NodeType::Connector) => NodeKind::Connector,
        Some(NodeType::Section | NodeType::SectionOverlay) => NodeKind::Section,
        Some(NodeType::Slide) => NodeKind::Slide,
        Some(NodeType::SlideRow) => NodeKind::SlideRow,
        Some(NodeType::SlideGrid) => NodeKind::SlideGrid,
        _ => NodeKind::Rectangle,
    }
}

/// Maps a graph kind to the `.fig` node type written for it.
pub(super) fn model_node_type(kind: open_pencil_graph::NodeKind) -> model::NodeType {
    use open_pencil_graph::NodeKind;
    match kind {
        NodeKind::Canvas => model::NodeType::Canvas,
        NodeKind::Frame | NodeKind::ComponentSet | NodeKind::Spec => model::NodeType::Frame,
        NodeKind::Group => model::NodeType::Frame,
        NodeKind::Section => model::NodeType::Section,
        NodeKind::Rectangle => model::NodeType::Rectangle,
        NodeKind::Ellipse => model::NodeType::Ellipse,
        NodeKind::Line => model::NodeType::Line,
        NodeKind::Polygon => model::NodeType::RegularPolygon,
        NodeKind::Star => model::NodeType::Star,
        NodeKind::Vector => model::NodeType::Vector,
        NodeKind::Text => model::NodeType::Text,
        NodeKind::Component => model::NodeType::Symbol,
        NodeKind::Instance => model::NodeType::Instance,
        NodeKind::BooleanOperation => model::NodeType::BooleanOperation,
        NodeKind::Connector => model::NodeType::Connector,
        NodeKind::Sticky => model::NodeType::Sticky,
        NodeKind::Slide => model::NodeType::Slide,
        NodeKind::SlideRow => model::NodeType::SlideRow,
        NodeKind::SlideGrid => model::NodeType::SlideGrid,
        NodeKind::ShapeWithText => model::NodeType::ShapeWithText,
    }
}

fn map_blend_mode(mode: &model::BlendMode) -> BlendMode {
    match mode {
        model::BlendMode::PassThrough => BlendMode::PassThrough,
        model::BlendMode::Normal | model::BlendMode::Unset => BlendMode::Normal,
        model::BlendMode::Darken => BlendMode::Darken,
        model::BlendMode::Multiply | model::BlendMode::LinearBurn => BlendMode::Multiply,
        model::BlendMode::ColorBurn => BlendMode::ColorBurn,
        model::BlendMode::Lighten => BlendMode::Lighten,
        model::BlendMode::Screen | model::BlendMode::LinearDodge => BlendMode::Screen,
        model::BlendMode::ColorDodge => BlendMode::ColorDodge,
        model::BlendMode::Overlay => BlendMode::Overlay,
        model::BlendMode::SoftLight => BlendMode::SoftLight,
        model::BlendMode::HardLight => BlendMode::HardLight,
        model::BlendMode::Difference => BlendMode::Difference,
        model::BlendMode::Exclusion => BlendMode::Exclusion,
        model::BlendMode::Hue => BlendMode::Hue,
        model::BlendMode::Saturation => BlendMode::Saturation,
        model::BlendMode::Color => BlendMode::Color,
        model::BlendMode::Luminosity => BlendMode::Luminosity,
        model::BlendMode::Unlisted(_) => BlendMode::Normal,
    }
}

pub(super) fn model_mask_type(mask_type: MaskType) -> model::MaskType {
    match mask_type {
        MaskType::Alpha => model::MaskType::Alpha,
        MaskType::Vector => model::MaskType::Outline,
        MaskType::Luminance => model::MaskType::Luminance,
    }
}

pub(super) fn model_blend_mode(mode: BlendMode) -> model::BlendMode {
    match mode {
        BlendMode::Normal => model::BlendMode::Normal,
        BlendMode::Multiply => model::BlendMode::Multiply,
        BlendMode::Screen => model::BlendMode::Screen,
        BlendMode::Overlay => model::BlendMode::Overlay,
        BlendMode::Darken => model::BlendMode::Darken,
        BlendMode::Lighten => model::BlendMode::Lighten,
        BlendMode::ColorDodge => model::BlendMode::ColorDodge,
        BlendMode::ColorBurn => model::BlendMode::ColorBurn,
        BlendMode::HardLight => model::BlendMode::HardLight,
        BlendMode::SoftLight => model::BlendMode::SoftLight,
        BlendMode::Difference => model::BlendMode::Difference,
        BlendMode::Exclusion => model::BlendMode::Exclusion,
        BlendMode::Hue => model::BlendMode::Hue,
        BlendMode::Saturation => model::BlendMode::Saturation,
        BlendMode::Color => model::BlendMode::Color,
        BlendMode::Luminosity => model::BlendMode::Luminosity,
        BlendMode::PassThrough => model::BlendMode::PassThrough,
    }
}

fn derive_corner_radii(nc: &model::NodeChange) -> CornerRadii {
    let base = non_negative(nc.corner_radius(), 0.0);
    let corner = |value: Option<f64>| non_negative(value, base);
    CornerRadii {
        top_left: corner(nc.rectangle_top_left_corner_radius()),
        top_right: corner(nc.rectangle_top_right_corner_radius()),
        bottom_right: corner(nc.rectangle_bottom_right_corner_radius()),
        bottom_left: corner(nc.rectangle_bottom_left_corner_radius()),
    }
}

fn size_axis(value: Option<f64>) -> f32 {
    match value {
        None => 100.0,
        Some(value) if value.is_finite() && value >= 0.0 => f64_to_f32(value),
        Some(_) => 0.0,
    }
}

/// Computes the local matrix translation contributed by rotation/mirroring around the pivot.
fn local_origin(
    width: f32,
    height: f32,
    rotation_deg: f32,
    flip_x: bool,
    is_line: bool,
) -> (f64, f64) {
    let width = f64::from(width);
    let height = f64::from(height);
    let pivot_x = if is_line { 0.0 } else { width / 2.0 };
    let pivot_y = if is_line { 0.0 } else { height / 2.0 };
    // Scale about the center first when mirrored, then rotate about the pivot.
    let (m00, m01, m02, m10, m11, m12) = if flip_x {
        let sx = -1.0;
        let px = width / 2.0;
        (sx, 0.0, px - sx * px, 0.0, 1.0, 0.0)
    } else {
        (1.0, 0.0, 0.0, 0.0, 1.0, 0.0)
    };
    let radians = f64::from(rotation_deg).to_radians();
    let sin = radians.sin();
    let cos = radians.cos();
    // Rotation about (pivot_x, pivot_y).
    let r02 = sin * pivot_y + (1.0 - cos) * pivot_x;
    let r12 = -sin * pivot_x + (1.0 - cos) * pivot_y;
    // Multiply scale matrix by rotation matrix.
    let tx = m00 * r02 + m01 * r12 + m02;
    let ty = m10 * r02 + m11 * r12 + m12;
    (tx, ty)
}

/// Derives the local transform from a record's size and matrix.
pub(super) fn derive_transform(nc: &model::NodeChange) -> Transform {
    let width = size_axis(nc.size().map(|size| size.x));
    let height = size_axis(nc.size().map(|size| size.y));
    let is_line = matches!(nc.r#type(), Some(model::NodeType::Line));
    let Some(matrix) = nc.transform() else {
        return Transform::new(0.0, 0.0, width, height);
    };
    let x = finite_f32(matrix.m02, 0.0);
    let y = finite_f32(matrix.m12, 0.0);
    let finite_matrix = matrix.m00.is_finite()
        && matrix.m01.is_finite()
        && matrix.m10.is_finite()
        && matrix.m11.is_finite()
        && matrix.m02.is_finite()
        && matrix.m12.is_finite();
    if !finite_matrix
        || matches!(
            nc.r#type(),
            Some(model::NodeType::Document | model::NodeType::Variable)
        )
    {
        return Transform::new(0.0, 0.0, width, height);
    }
    let identity = matrix.m00 == 1.0 && matrix.m01 == 0.0 && matrix.m10 == 0.0 && matrix.m11 == 1.0;
    if identity {
        return Transform::new(x, y, width, height);
    }
    let flip_x = matrix.m00 * matrix.m11 - matrix.m01 * matrix.m10 < 0.0;
    let sx = if flip_x { -1.0 } else { 1.0 };
    let sy = if matrix.m00 * matrix.m11 - matrix.m01 * matrix.m10 < 0.0 {
        -sx
    } else {
        sx
    };
    let turn = (sy * matrix.m10).atan2(sx * matrix.m00);
    let mut rotation = finite_f32(turn.to_degrees(), 0.0);
    if rotation.abs() < 1e-9 {
        rotation = 0.0;
    }
    let (origin_x, origin_y) = local_origin(width, height, rotation, flip_x, is_line);
    let x = finite_f32(matrix.m02 - origin_x, x);
    let y = finite_f32(matrix.m12 - origin_y, y);
    Transform {
        x,
        y,
        width,
        height,
        rotation,
    }
}

/// Builds the `.fig` local matrix for a graph transform.
pub(super) fn transform_to_matrix(
    transform: Transform,
    kind: open_pencil_graph::NodeKind,
) -> model::Matrix {
    let is_line = kind == open_pencil_graph::NodeKind::Line;
    let pivot_x = if is_line {
        0.0
    } else {
        f64::from(transform.width) / 2.0
    };
    let pivot_y = if is_line {
        0.0
    } else {
        f64::from(transform.height) / 2.0
    };
    let radians = f64::from(transform.rotation).to_radians();
    let sin = radians.sin();
    let cos = radians.cos();
    model::Matrix {
        m00: cos,
        m01: -sin,
        m02: f64::from(transform.x) + sin * pivot_y + (1.0 - cos) * pivot_x,
        m10: sin,
        m11: cos,
        m12: f64::from(transform.y) - sin * pivot_x + (1.0 - cos) * pivot_y,
    }
}

fn convert_color(color: &model::Color) -> Color {
    Color {
        r: clamp_unit(color.r, 0.0),
        g: clamp_unit(color.g, 0.0),
        b: clamp_unit(color.b, 0.0),
        a: clamp_unit(color.a, 1.0),
    }
}

fn convert_color_opt(color: Option<&model::Color>, fallback: Color) -> Color {
    color.map_or(fallback, convert_color)
}

fn to_model_color(color: Color) -> model::Color {
    model::Color {
        r: f64::from(color.r),
        g: f64::from(color.g),
        b: f64::from(color.b),
        a: f64::from(color.a),
    }
}

fn convert_stops(
    stops: Option<&Vec<model::ColorStop>>,
    limits: &IoLimits,
) -> Result<Vec<GradientStop>, IoError> {
    let Some(stops) = stops else {
        return Ok(Vec::new());
    };
    if stops.len() > limits.max_style_entries {
        return Err(IoError::LimitExceeded {
            kind: "gradient stops",
            limit: u64::try_from(limits.max_style_entries).unwrap_or(u64::MAX),
            actual: u64::try_from(stops.len()).unwrap_or(u64::MAX),
        });
    }
    Ok(stops
        .iter()
        .map(|stop| GradientStop {
            position: clamp_unit(stop.position, 0.0),
            color: convert_color(&stop.color),
        })
        .collect())
}

#[derive(Debug, Clone, Copy)]
struct Affine {
    m00: f64,
    m01: f64,
    m02: f64,
    m10: f64,
    m11: f64,
    m12: f64,
}

impl Affine {
    const IDENTITY: Self = Self {
        m00: 1.0,
        m01: 0.0,
        m02: 0.0,
        m10: 0.0,
        m11: 1.0,
        m12: 0.0,
    };

    fn from_matrix(matrix: &model::Matrix) -> Self {
        let values = [
            matrix.m00, matrix.m01, matrix.m02, matrix.m10, matrix.m11, matrix.m12,
        ];
        if values.iter().all(|value| value.is_finite()) {
            Self {
                m00: matrix.m00,
                m01: matrix.m01,
                m02: matrix.m02,
                m10: matrix.m10,
                m11: matrix.m11,
                m12: matrix.m12,
            }
        } else {
            Self::IDENTITY
        }
    }

    fn to_model(self) -> model::Matrix {
        model::Matrix {
            m00: self.m00,
            m01: self.m01,
            m02: self.m02,
            m10: self.m10,
            m11: self.m11,
            m12: self.m12,
        }
    }

    fn invert(self) -> Option<Self> {
        let det = self.m00 * self.m11 - self.m01 * self.m10;
        if !det.is_finite() || det.abs() < 1e-12 {
            return None;
        }
        let m00 = self.m11 / det;
        let m01 = -self.m01 / det;
        let m10 = -self.m10 / det;
        let m11 = self.m00 / det;
        Some(Self {
            m00,
            m01,
            m02: -(m00 * self.m02 + m01 * self.m12),
            m10,
            m11,
            m12: -(m10 * self.m02 + m11 * self.m12),
        })
    }

    fn apply(self, x: f64, y: f64) -> (f64, f64) {
        (
            self.m00 * x + self.m01 * y + self.m02,
            self.m10 * x + self.m11 * y + self.m12,
        )
    }
}

fn linear_points(transform: Option<&model::Matrix>, width: f32, height: f32) -> (Point, Point) {
    let inverse = transform
        .map(Affine::from_matrix)
        .and_then(Affine::invert)
        .unwrap_or(Affine::IDENTITY);
    let (from_x, from_y) = inverse.apply(0.0, 0.5);
    let (to_x, to_y) = inverse.apply(1.0, 0.5);
    let width = f64::from(width);
    let height = f64::from(height);
    (
        Point::new(
            finite_f32(from_x * width, 0.0),
            finite_f32(from_y * height, 0.0),
        ),
        Point::new(
            finite_f32(to_x * width, 0.0),
            finite_f32(to_y * height, 0.0),
        ),
    )
}

fn radial_params(transform: Option<&model::Matrix>, width: f32, height: f32) -> (Point, f32) {
    let width = f64::from(width);
    let height = f64::from(height);
    if let Some(affine) = transform.map(Affine::from_matrix)
        && affine.m00.abs() < 1e-12
        && affine.m01.abs() < 1e-12
        && affine.m10.abs() < 1e-12
        && affine.m11.abs() < 1e-12
    {
        return (
            Point::new(
                finite_f32(affine.m02 * width, 0.0),
                finite_f32(affine.m12 * height, 0.0),
            ),
            0.0,
        );
    }
    let inverse = transform
        .map(Affine::from_matrix)
        .and_then(Affine::invert)
        .unwrap_or(Affine::IDENTITY);
    let (center_x, center_y) = inverse.apply(0.5, 0.5);
    let dx = inverse.m00 * 0.5 * width;
    let dy = inverse.m10 * 0.5 * height;
    let radius = (dx * dx + dy * dy).sqrt();
    (
        Point::new(
            finite_f32(center_x * width, 0.0),
            finite_f32(center_y * height, 0.0),
        ),
        finite_f32(radius.max(0.0), 0.0),
    )
}

fn linear_transform(from: Point, to: Point, width: f32, height: f32) -> Option<model::Matrix> {
    let width = f64::from(width);
    let height = f64::from(height);
    let width = if width.abs() < 1e-9 { 1.0 } else { width };
    let height = if height.abs() < 1e-9 { 1.0 } else { height };
    let start = (f64::from(from.x) / width, f64::from(from.y) / height);
    let end = (f64::from(to.x) / width, f64::from(to.y) / height);
    let axis = (end.0 - start.0, end.1 - start.1);
    let length = (axis.0 * axis.0 + axis.1 * axis.1).sqrt();
    if !length.is_finite() || length < 1e-9 {
        return Some(Affine::IDENTITY.to_model());
    }
    let normal = (-axis.1 / length, axis.0 / length);
    // Inverse map from gradient space (x along the gradient, y across) to unit square.
    let inverse = Affine {
        m00: axis.0,
        m01: normal.0,
        m02: start.0 - normal.0 * 0.5,
        m10: axis.1,
        m11: normal.1,
        m12: start.1 - normal.1 * 0.5,
    };
    inverse.invert().map(Affine::to_model)
}

fn radial_transform(center: Point, radius: f32, width: f32, height: f32) -> Option<model::Matrix> {
    let width = f64::from(width);
    let height = f64::from(height);
    let width = if width.abs() < 1e-9 { 1.0 } else { width };
    let height = if height.abs() < 1e-9 { 1.0 } else { height };
    let radius = f64::from(radius).max(0.0);
    let scale_x = 2.0 * radius / width;
    let scale_y = 2.0 * radius / height;
    // Gradient center (0.5, 0.5) maps to (center.x, center.y); radius 0.5 to r pixels.
    let inverse = Affine {
        m00: scale_x,
        m01: 0.0,
        m02: f64::from(center.x) / width - 0.5 * scale_x,
        m10: 0.0,
        m11: scale_y,
        m12: f64::from(center.y) / height - 0.5 * scale_y,
    };
    if radius <= 0.0 {
        return Some(inverse.to_model());
    }
    inverse.invert().map(Affine::to_model)
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len().saturating_mul(2));
    for byte in bytes {
        output.push(char::from(HEX[usize::from(byte >> 4)]));
        output.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    output
}

fn image_ref(paint: &model::Paint) -> Option<SmolStr> {
    if let Some(image) = &paint.image {
        if let Some(hash) = &image.hash
            && !hash.is_empty()
        {
            return Some(SmolStr::new(hex_encode(hash)));
        }
        if let Some(blob) = image.data_blob {
            return Some(SmolStr::new(format!("blob:{blob}")));
        }
    }
    None
}

fn map_image_scale_mode(mode: Option<&model::ImageScaleMode>) -> ImageScaleMode {
    match mode {
        Some(model::ImageScaleMode::Fit) => ImageScaleMode::Fit,
        Some(model::ImageScaleMode::Tile) => ImageScaleMode::Tile,
        Some(model::ImageScaleMode::Stretch) => ImageScaleMode::Crop,
        Some(model::ImageScaleMode::Fill | model::ImageScaleMode::Unlisted(_)) | None => {
            ImageScaleMode::Fill
        }
    }
}

pub(super) fn model_image_scale_mode(mode: ImageScaleMode) -> model::ImageScaleMode {
    match mode {
        ImageScaleMode::Fill => model::ImageScaleMode::Fill,
        ImageScaleMode::Fit => model::ImageScaleMode::Fit,
        ImageScaleMode::Crop => model::ImageScaleMode::Stretch,
        ImageScaleMode::Tile => model::ImageScaleMode::Tile,
    }
}

fn convert_paint(
    paint: &model::Paint,
    width: f32,
    height: f32,
    limits: &IoLimits,
) -> Result<Option<Paint>, IoError> {
    let Some(paint_type) = paint.r#type.as_ref() else {
        return Ok(None);
    };
    let opacity = clamp_unit(paint.opacity.unwrap_or(1.0), 1.0);
    let visible = paint.visible.unwrap_or(true);
    let kind = match paint_type {
        model::PaintType::Solid => PaintKind::Solid(convert_color_opt(
            paint.color.as_ref(),
            Color::new(0.0, 0.0, 0.0, 1.0),
        )),
        model::PaintType::GradientLinear => {
            let stops = convert_stops(paint.stops.as_ref(), limits)?;
            let (from, to) = linear_points(paint.transform.as_ref(), width, height);
            PaintKind::LinearGradient { stops, from, to }
        }
        model::PaintType::GradientRadial => {
            let stops = convert_stops(paint.stops.as_ref(), limits)?;
            let (center, radius) = radial_params(paint.transform.as_ref(), width, height);
            PaintKind::RadialGradient {
                stops,
                center,
                radius,
            }
        }
        model::PaintType::Image => {
            let Some(image_ref) = image_ref(paint) else {
                return Ok(None);
            };
            PaintKind::Image(ImagePaint {
                image_ref,
                scale_mode: map_image_scale_mode(paint.image_scale_mode.as_ref()),
                adjustments: Default::default(),
            })
        }
        // Unsupported paint kinds stay in the preserved raw record and are omitted from the
        // typed fills/strokes list.
        _ => return Ok(None),
    };
    Ok(Some(Paint {
        kind,
        opacity,
        visible,
    }))
}

pub(super) fn paint_to_model(paint: &Paint, width: f32, height: f32) -> model::Paint {
    let mut output = model::Paint {
        r#type: Some(match &paint.kind {
            PaintKind::Solid(_) => model::PaintType::Solid,
            PaintKind::LinearGradient { .. } => model::PaintType::GradientLinear,
            PaintKind::RadialGradient { .. } => model::PaintType::GradientRadial,
            PaintKind::Image(_) => model::PaintType::Image,
            PaintKind::MeshGradient(_) | PaintKind::Shader(_) => model::PaintType::Solid,
        }),
        opacity: Some(f64::from(paint.opacity)),
        visible: Some(paint.visible),
        blend_mode: Some(model::BlendMode::Normal),
        ..model::Paint::default()
    };
    match &paint.kind {
        PaintKind::Solid(color) => {
            output.color = Some(to_model_color(*color));
        }
        PaintKind::LinearGradient { stops, from, to } => {
            output.stops = Some(stops_to_model(stops));
            output.transform = linear_transform(*from, *to, width, height);
        }
        PaintKind::RadialGradient {
            stops,
            center,
            radius,
        } => {
            output.stops = Some(stops_to_model(stops));
            output.transform = radial_transform(*center, *radius, width, height);
        }
        PaintKind::Image(image) => {
            output.image = Some(Box::new(model::Image {
                hash: decode_hex(&image.image_ref).map(serde_bytes::ByteBuf::from),
                ..model::Image::default()
            }));
            output.image_scale_mode = Some(model_image_scale_mode(image.scale_mode));
        }
        PaintKind::MeshGradient(mesh) => {
            let color = mesh
                .points
                .first()
                .map_or(Color::from_rgb8(0xd1, 0xd1, 0xd1), |point| point.color);
            output.color = Some(to_model_color(color));
        }
        PaintKind::Shader(shader) => {
            output.color = Some(to_model_color(shader.fallback));
        }
    }
    output
}

fn stops_to_model(stops: &[GradientStop]) -> Vec<model::ColorStop> {
    stops
        .iter()
        .map(|stop| model::ColorStop {
            color: to_model_color(stop.color),
            position: f64::from(stop.position),
        })
        .collect()
}

fn decode_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let mut bytes = Vec::with_capacity(text.len() / 2);
    let chars = text.as_bytes();
    let mut index = 0;
    while index + 1 < chars.len() {
        let high = hex_digit(chars[index])?;
        let low = hex_digit(chars[index + 1])?;
        bytes.push((high << 4) | low);
        index += 2;
    }
    Some(bytes)
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn derive_fills(
    nc: &model::NodeChange,
    width: f32,
    height: f32,
    limits: &IoLimits,
) -> Result<Vec<Paint>, IoError> {
    let Some(paints) = nc.fill_paints() else {
        return Ok(Vec::new());
    };
    if paints.len() > limits.max_style_entries {
        return Err(IoError::LimitExceeded {
            kind: "fill entries",
            limit: u64::try_from(limits.max_style_entries).unwrap_or(u64::MAX),
            actual: u64::try_from(paints.len()).unwrap_or(u64::MAX),
        });
    }
    let mut output = Vec::new();
    for paint in paints {
        if let Some(paint) = convert_paint(paint, width, height, limits)? {
            output.push(paint);
        }
    }
    Ok(output)
}

fn derive_strokes(
    nc: &model::NodeChange,
    width: f32,
    height: f32,
    limits: &IoLimits,
) -> Result<Vec<Stroke>, IoError> {
    let Some(paints) = nc.stroke_paints() else {
        return Ok(Vec::new());
    };
    if paints.len() > limits.max_style_entries {
        return Err(IoError::LimitExceeded {
            kind: "stroke entries",
            limit: u64::try_from(limits.max_style_entries).unwrap_or(u64::MAX),
            actual: u64::try_from(paints.len()).unwrap_or(u64::MAX),
        });
    }
    let weight = non_negative(nc.stroke_weight(), 1.0);
    let align = match nc.stroke_align() {
        Some(model::StrokeAlign::Inside) => StrokeAlign::Inside,
        Some(model::StrokeAlign::Outside) => StrokeAlign::Outside,
        _ => StrokeAlign::Center,
    };
    let cap = match nc.stroke_cap() {
        Some(model::StrokeCap::Round) => StrokeCap::Round,
        Some(model::StrokeCap::Square) => StrokeCap::Square,
        _ => StrokeCap::Butt,
    };
    let join = match nc.stroke_join() {
        Some(model::StrokeJoin::Round) => StrokeJoin::Round,
        Some(model::StrokeJoin::Bevel) => StrokeJoin::Bevel,
        _ => StrokeJoin::Miter,
    };
    let dash: Vec<f32> = nc
        .dash_pattern()
        .into_iter()
        .flatten()
        .map(|value| non_negative(Some(*value), 0.0))
        .collect();
    let mut output = Vec::new();
    for paint in paints {
        if let Some(paint) = convert_paint(paint, width, height, limits)? {
            let visible = paint.visible;
            output.push(Stroke {
                paint,
                weight,
                align,
                cap,
                join,
                dash_pattern: dash.clone(),
                visible,
            });
        }
    }
    Ok(output)
}

fn derive_effects(nc: &model::NodeChange, limits: &IoLimits) -> Result<Vec<Effect>, IoError> {
    let Some(effects) = nc.effects() else {
        return Ok(Vec::new());
    };
    if effects.len() > limits.max_style_entries {
        return Err(IoError::LimitExceeded {
            kind: "effect entries",
            limit: u64::try_from(limits.max_style_entries).unwrap_or(u64::MAX),
            actual: u64::try_from(effects.len()).unwrap_or(u64::MAX),
        });
    }
    let mut output = Vec::new();
    for effect in effects {
        let visible = effect.visible.unwrap_or(true);
        let radius = non_negative(effect.radius, 0.0);
        let is_layer_blur = matches!(
            effect.r#type.as_ref(),
            Some(model::EffectType::ForegroundBlur)
        ) || matches!(
            effect.r#type.as_ref(),
            Some(model::EffectType::Unlisted(name)) if name.as_str() == "LAYER_BLUR"
        );
        match effect.r#type.as_ref() {
            Some(model::EffectType::DropShadow | model::EffectType::InnerShadow) => {
                let shadow = BoxShadow {
                    color: convert_color_opt(effect.color.as_ref(), Color::new(0.0, 0.0, 0.0, 0.0)),
                    offset: Point::new(
                        finite_or(effect.offset.as_ref().map(|offset| offset.x), 0.0),
                        finite_or(effect.offset.as_ref().map(|offset| offset.y), 0.0),
                    ),
                    blur: radius,
                    spread: finite_or(effect.spread, 0.0),
                    visible,
                };
                if matches!(effect.r#type.as_ref(), Some(model::EffectType::DropShadow)) {
                    output.push(Effect::DropShadow(shadow));
                } else {
                    output.push(Effect::InnerShadow(shadow));
                }
            }
            _ if is_layer_blur => output.push(Effect::LayerBlur(Blur { radius, visible })),
            Some(model::EffectType::BackgroundBlur) => {
                output.push(Effect::BackgroundBlur(Blur { radius, visible }));
            }
            _ => {}
        }
    }
    Ok(output)
}

pub(super) fn effects_to_model(effects: &[Effect]) -> Vec<model::Effect> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::DropShadow(shadow) | Effect::InnerShadow(shadow) => Some(model::Effect {
                r#type: Some(match effect {
                    Effect::InnerShadow(_) => model::EffectType::InnerShadow,
                    _ => model::EffectType::DropShadow,
                }),
                offset: Some(model::Vector {
                    x: f64::from(shadow.offset.x),
                    y: f64::from(shadow.offset.y),
                }),
                radius: Some(f64::from(shadow.blur)),
                visible: Some(shadow.visible),
                blend_mode: Some(model::BlendMode::Normal),
                spread: Some(f64::from(shadow.spread)),
                color: Some(to_model_color(shadow.color)),
                ..model::Effect::default()
            }),
            Effect::LayerBlur(blur) | Effect::BackgroundBlur(blur) => Some(model::Effect {
                r#type: Some(match effect {
                    Effect::LayerBlur(_) => model::EffectType::ForegroundBlur,
                    _ => model::EffectType::BackgroundBlur,
                }),
                radius: Some(f64::from(blur.radius)),
                visible: Some(blur.visible),
                blend_mode: Some(model::BlendMode::Normal),
                ..model::Effect::default()
            }),
            Effect::ProgressiveBlur(_)
            | Effect::Glass(_)
            | Effect::Noise(_)
            | Effect::Dither(_) => None,
        })
        .collect()
}

fn parse_font_style(style: &str) -> (u16, bool) {
    let lowercase = style.to_ascii_lowercase();
    let italic = lowercase.contains("italic") || lowercase.contains("oblique");
    let mut normalized = String::new();
    for character in lowercase.chars() {
        if character.is_ascii_alphanumeric() {
            normalized.push(character);
        }
    }
    if italic {
        normalized = normalized.replace("italic", "").replace("oblique", "");
    }
    for width in [
        "ultracondensed",
        "ultracompressed",
        "extracompressed",
        "extracondensed",
        "compressed",
        "condensed",
        "narrow",
        "semicompressed",
        "semicondensed",
        "demicondensed",
        "semiexpanded",
        "semiextended",
        "expanded",
        "extended",
        "wide",
        "extraexpanded",
        "extraextended",
        "ultraexpanded",
        "ultraextended",
    ] {
        normalized = normalized.replace(width, "");
    }
    let weight = match normalized.as_str() {
        "thin" | "hairline" | "extrathin" | "ultrathin" => 100,
        "extralight" | "ultralight" => 200,
        "light" => 300,
        "regular" | "normal" | "book" | "roman" | "plain" | "" => 400,
        "medium" => 500,
        "semibold" | "demibold" => 600,
        "bold" => 700,
        "extrabold" | "ultrabold" => 800,
        "black" | "heavy" => 900,
        other => {
            let mut found = 400u16;
            for weight in [100u16, 200, 300, 400, 500, 600, 700, 800, 900] {
                if other.contains(&weight.to_string()) {
                    found = weight;
                    break;
                }
            }
            found
        }
    };
    (weight, italic)
}

fn style_name_for(weight: u16, italic: bool) -> String {
    let name = match weight {
        100 => "Thin",
        200 => "ExtraLight",
        300 => "Light",
        400 => "Regular",
        500 => "Medium",
        600 => "SemiBold",
        700 => "Bold",
        800 => "ExtraBold",
        900 => "Black",
        _ => "Regular",
    };
    if !italic {
        name.to_owned()
    } else if name == "Regular" {
        "Italic".to_owned()
    } else {
        format!("{name} Italic")
    }
}

fn derive_text(
    nc: &model::NodeChange,
    kind: open_pencil_graph::NodeKind,
    limits: &IoLimits,
) -> Result<Option<Box<TextPayload>>, IoError> {
    if !kind.supports_text() {
        return Ok(None);
    }
    let content = nc
        .text_data()
        .and_then(|text| text.characters.as_deref())
        .unwrap_or("");
    check_string(content, limits, "text bytes")?;
    let family = nc
        .font_name()
        .map(|font| font.family.as_str())
        .unwrap_or("Inter");
    check_string(family, limits, "font family bytes")?;
    let font_size = match nc.font_size() {
        Some(size) if size.is_finite() && size > 0.0 && size <= 1_000_000.0 => f64_to_f32(size),
        _ => 14.0,
    };
    let (font_weight, italic) = derive_text_face(nc);
    let line_height = derive_line_height(nc, font_size);
    let letter_spacing = derive_letter_spacing(nc, font_size);
    let align = match nc.text_align_horizontal() {
        Some(model::TextAlignHorizontal::Center) => TextAlign::Center,
        Some(model::TextAlignHorizontal::Right) => TextAlign::Right,
        Some(model::TextAlignHorizontal::Justified) => TextAlign::Justified,
        _ => TextAlign::Left,
    };
    let vertical_align = match nc.text_align_vertical() {
        Some(model::TextAlignVertical::Center) => VerticalAlign::Center,
        Some(model::TextAlignVertical::Bottom) => VerticalAlign::Bottom,
        _ => VerticalAlign::Top,
    };
    let auto_resize = match nc.text_auto_resize() {
        Some(model::TextAutoResize::Height) => TextAutoResize::Height,
        Some(model::TextAutoResize::WidthAndHeight) => TextAutoResize::WidthAndHeight,
        _ => TextAutoResize::None,
    };
    Ok(Some(Box::new(TextPayload {
        content: std::sync::Arc::from(content),
        font_family: SmolStr::new(family),
        font_size,
        font_weight,
        italic,
        letter_spacing,
        line_height,
        align,
        vertical_align,
        wrap: TextWrap::Word,
        auto_resize,
        ..TextPayload::default()
    })))
}

fn derive_text_face(nc: &model::NodeChange) -> (u16, bool) {
    if let (Some(font), Some(derived)) = (nc.font_name(), nc.derived_text_data())
        && let Some(metadata) = derived.font_meta_data.as_ref().and_then(|entries| {
            entries.iter().find(|entry| {
                entry
                    .key
                    .as_ref()
                    .is_some_and(|key| key.family == font.family && key.style == font.style)
            })
        })
        && let Some(weight) = metadata.font_weight
    {
        let weight = weight.clamp(1, 1000);
        let weight = u16::try_from(weight).unwrap_or_else(|_| parse_font_style(&font.style).0);
        let italic = match metadata.font_style.as_ref() {
            Some(model::FontStyle::Italic) => true,
            Some(model::FontStyle::Normal) => false,
            _ => parse_font_style(&font.style).1,
        };
        return (weight, italic);
    }
    nc.font_name()
        .map(|font| parse_font_style(&font.style))
        .unwrap_or((400, false))
}

fn derive_line_height(nc: &model::NodeChange, font_size: f32) -> Option<f32> {
    let line_height = nc.line_height()?;
    if !line_height.value.is_finite() || line_height.value <= 0.0 {
        return None;
    }
    let value = match line_height.units {
        model::NumberUnits::Pixels => finite_f32(line_height.value, 0.0),
        model::NumberUnits::Percent => {
            if (line_height.value - 100.0).abs() < f64::EPSILON {
                return None;
            }
            finite_f32(line_height.value, 0.0) * font_size / 100.0
        }
        model::NumberUnits::Raw => finite_f32(line_height.value, 0.0) * font_size,
        model::NumberUnits::Unlisted(_) => return None,
    };
    (value.is_finite() && value > 0.0).then_some(value)
}

fn derive_letter_spacing(nc: &model::NodeChange, font_size: f32) -> f32 {
    let Some(letter_spacing) = nc.letter_spacing() else {
        return 0.0;
    };
    if !letter_spacing.value.is_finite() {
        return 0.0;
    }
    match letter_spacing.units {
        model::NumberUnits::Pixels => finite_f32(letter_spacing.value, 0.0),
        model::NumberUnits::Percent => finite_f32(letter_spacing.value, 0.0) * font_size / 100.0,
        model::NumberUnits::Raw => finite_f32(letter_spacing.value, 0.0) * font_size,
        model::NumberUnits::Unlisted(_) => 0.0,
    }
}

fn derive_layout(nc: &model::NodeChange) -> AutoLayout {
    use open_pencil_graph::{LayoutMode, Padding};
    let mode = match nc.stack_mode() {
        Some(model::StackMode::Horizontal) => LayoutMode::Horizontal,
        Some(model::StackMode::Vertical) => LayoutMode::Vertical,
        Some(model::StackMode::Grid) => LayoutMode::Grid,
        _ => LayoutMode::None,
    };
    let base_padding = non_negative(nc.stack_padding(), 0.0);
    let padding = Padding {
        top: non_negative(nc.stack_vertical_padding(), base_padding),
        right: non_negative(nc.stack_padding_right(), base_padding),
        bottom: non_negative(nc.stack_padding_bottom(), base_padding),
        left: non_negative(nc.stack_horizontal_padding(), base_padding),
    };
    let primary_align = match nc.stack_primary_align_items().or(nc.stack_justify()) {
        Some(model::StackJustify::Center) => PrimaryAxisAlign::Center,
        Some(model::StackJustify::Max) => PrimaryAxisAlign::Max,
        Some(model::StackJustify::SpaceBetween | model::StackJustify::SpaceEvenly) => {
            PrimaryAxisAlign::SpaceBetween
        }
        _ => PrimaryAxisAlign::Min,
    };
    let counter_align = match nc.stack_counter_align_items() {
        Some(model::StackAlign::Center) => CounterAxisAlign::Center,
        Some(model::StackAlign::Max) => CounterAxisAlign::Max,
        _ => match nc.stack_counter_align() {
            Some(model::StackCounterAlign::Center) => CounterAxisAlign::Center,
            Some(model::StackCounterAlign::Max) => CounterAxisAlign::Max,
            Some(model::StackCounterAlign::Stretch) => CounterAxisAlign::Stretch,
            _ => CounterAxisAlign::Min,
        },
    };
    let primary_sizing = map_stack_sizing(
        nc.stack_primary_sizing(),
        matches!(mode, LayoutMode::Horizontal | LayoutMode::Vertical),
    );
    let counter_sizing = map_stack_sizing(nc.stack_counter_sizing(), false);
    let (horizontal_sizing, vertical_sizing) = match mode {
        LayoutMode::Horizontal => (primary_sizing, counter_sizing),
        LayoutMode::Vertical => (counter_sizing, primary_sizing),
        LayoutMode::Grid | LayoutMode::None => (primary_sizing, counter_sizing),
    };
    AutoLayout {
        mode,
        gap: non_negative(nc.stack_spacing(), 0.0),
        row_gap: non_negative(nc.grid_row_gap(), 0.0),
        column_gap: non_negative(nc.grid_column_gap(), 0.0),
        padding,
        primary_align,
        counter_align,
        wrap: matches!(nc.stack_wrap(), Some(model::StackWrap::Wrap)),
        horizontal_sizing,
        vertical_sizing,
        grid_columns: 1,
        grid_rows: 1,
    }
}

fn map_stack_sizing(sizing: Option<&model::StackSize>, default_hug: bool) -> SizingMode {
    match sizing {
        Some(model::StackSize::Fixed) => SizingMode::Fixed,
        Some(model::StackSize::ResizeToFit | model::StackSize::ResizeToFitWithImplicitSize) => {
            SizingMode::Hug
        }
        Some(model::StackSize::Unlisted(_)) => SizingMode::Fixed,
        None if default_hug => SizingMode::Hug,
        None => SizingMode::Fixed,
    }
}

pub(super) fn model_stack_size(sizing: SizingMode) -> model::StackSize {
    match sizing {
        SizingMode::Hug => model::StackSize::ResizeToFit,
        SizingMode::Fixed | SizingMode::Fill => model::StackSize::Fixed,
    }
}

pub(super) fn model_stack_mode(mode: LayoutMode) -> model::StackMode {
    match mode {
        LayoutMode::None => model::StackMode::None,
        LayoutMode::Horizontal => model::StackMode::Horizontal,
        LayoutMode::Vertical => model::StackMode::Vertical,
        LayoutMode::Grid => model::StackMode::Grid,
    }
}

pub(super) fn model_primary_align(align: PrimaryAxisAlign) -> model::StackJustify {
    match align {
        PrimaryAxisAlign::Min => model::StackJustify::Min,
        PrimaryAxisAlign::Center => model::StackJustify::Center,
        PrimaryAxisAlign::Max => model::StackJustify::Max,
        PrimaryAxisAlign::SpaceBetween => model::StackJustify::SpaceBetween,
    }
}

pub(super) fn model_counter_align(align: CounterAxisAlign) -> model::StackCounterAlign {
    match align {
        CounterAxisAlign::Min => model::StackCounterAlign::Min,
        CounterAxisAlign::Center => model::StackCounterAlign::Center,
        CounterAxisAlign::Max => model::StackCounterAlign::Max,
        CounterAxisAlign::Stretch => model::StackCounterAlign::Stretch,
    }
}

fn plugin_data_from_nc(nc: &model::NodeChange, limits: &IoLimits) -> Result<PluginData, IoError> {
    let Some(entries) = nc.plugin_data() else {
        return Ok(PluginData::new());
    };
    if entries.len() > limits.max_plugin_entries {
        return Err(IoError::LimitExceeded {
            kind: "plugin-data entries",
            limit: u64::try_from(limits.max_plugin_entries).unwrap_or(u64::MAX),
            actual: u64::try_from(entries.len()).unwrap_or(u64::MAX),
        });
    }
    let mut output = PluginData::new();
    for entry in entries {
        let plugin_id = entry.plugin_id.as_deref().unwrap_or("");
        let key = entry.key.as_deref().unwrap_or("");
        let value = entry.value.as_deref().unwrap_or("");
        check_string(plugin_id, limits, "plugin id bytes")?;
        check_string(key, limits, "plugin key bytes")?;
        check_string(value, limits, "plugin value bytes")?;
        let combined = format!("{plugin_id}{PLUGIN_KEY_SEPARATOR}{key}");
        output.insert(SmolStr::new(combined), DataValue::String(value.to_owned()));
    }
    Ok(output)
}

pub(super) fn plugin_data_to_model(
    plugin_data: &PluginData,
    limits: &IoLimits,
) -> Result<Vec<model::PluginData>, IoError> {
    if plugin_data.len() > limits.max_plugin_entries {
        return Err(IoError::LimitExceeded {
            kind: "plugin-data entries",
            limit: u64::try_from(limits.max_plugin_entries).unwrap_or(u64::MAX),
            actual: u64::try_from(plugin_data.len()).unwrap_or(u64::MAX),
        });
    }
    let mut output = Vec::with_capacity(plugin_data.len());
    for (key, value) in plugin_data {
        let key = key.as_str();
        let (plugin_id, entry_key) = key.split_once(PLUGIN_KEY_SEPARATOR).unwrap_or(("", key));
        let value = match value {
            DataValue::String(text) => text.clone(),
            DataValue::Null => String::new(),
            DataValue::Bool(value) => value.to_string(),
            DataValue::Number(value) => value.to_string(),
            DataValue::Array(_) | DataValue::Object(_) => {
                return Err(IoError::InvalidValue(
                    "plugin data values must be strings, numbers, booleans or null",
                ));
            }
        };
        check_string(plugin_id, limits, "plugin id bytes")?;
        check_string(entry_key, limits, "plugin key bytes")?;
        check_string(&value, limits, "plugin value bytes")?;
        output.push(model::PluginData {
            plugin_id: (!plugin_id.is_empty()).then(|| plugin_id.to_owned()),
            key: Some(entry_key.to_owned()),
            value: Some(value),
        });
    }
    Ok(output)
}

/// Ensures a plugin-data entry exists on the record, adding it when absent.
pub(super) fn ensure_plugin_entry(nc: &mut model::NodeChange, key: &str, value: &str) {
    let mut entries = nc.plugin_data().cloned().unwrap_or_default();
    let exists = entries.iter().any(|entry| {
        entry.plugin_id.as_deref() == Some(OPEN_PENCIL_PLUGIN_ID)
            && entry.key.as_deref() == Some(key)
    });
    if !exists {
        entries.push(model::PluginData {
            plugin_id: Some(OPEN_PENCIL_PLUGIN_ID.to_owned()),
            key: Some(key.to_owned()),
            value: Some(value.to_owned()),
        });
        nc.set_plugin_data(Some(entries));
    }
}

/// Applies a graph text payload to a `NodeChange`.
pub(super) fn apply_text(
    nc: &mut model::NodeChange,
    text: &TextPayload,
    limits: &IoLimits,
    preserve_layout: bool,
) -> Result<(), IoError> {
    let content = text.content.as_ref();
    let family = text.font_family.as_str();
    check_string(content, limits, "text bytes")?;
    check_string(family, limits, "font family bytes")?;
    check_kiwi_string(content)?;
    check_kiwi_string(family)?;
    let mut data = if preserve_layout {
        nc.text_data().cloned().unwrap_or_default()
    } else {
        model::TextData::default()
    };
    data.characters = Some(content.to_owned());
    nc.set_text_data(Some(data));
    let postscript = nc
        .font_name()
        .map(|font| font.postscript.clone())
        .unwrap_or_default();
    nc.set_font_name(Some(model::FontName {
        family: family.to_owned(),
        style: style_name_for(text.font_weight, text.italic),
        postscript,
    }));
    nc.set_font_size(Some(f64::from(text.font_size)));
    nc.set_line_height(Some(match text.line_height {
        Some(height) => model::Number {
            value: f64::from(height),
            units: model::NumberUnits::Pixels,
        },
        None => model::Number {
            value: 100.0,
            units: model::NumberUnits::Percent,
        },
    }));
    nc.set_letter_spacing(Some(model::Number {
        value: f64::from(text.letter_spacing),
        units: model::NumberUnits::Pixels,
    }));
    nc.set_text_align_horizontal(Some(match text.align {
        TextAlign::Left => model::TextAlignHorizontal::Left,
        TextAlign::Center => model::TextAlignHorizontal::Center,
        TextAlign::Right => model::TextAlignHorizontal::Right,
        TextAlign::Justified => model::TextAlignHorizontal::Justified,
    }));
    nc.set_text_align_vertical(Some(match text.vertical_align {
        VerticalAlign::Top => model::TextAlignVertical::Top,
        VerticalAlign::Center => model::TextAlignVertical::Center,
        VerticalAlign::Bottom => model::TextAlignVertical::Bottom,
    }));
    nc.set_text_auto_resize(Some(match text.auto_resize {
        TextAutoResize::None => model::TextAutoResize::None,
        TextAutoResize::Height => model::TextAutoResize::Height,
        TextAutoResize::WidthAndHeight => model::TextAutoResize::WidthAndHeight,
    }));
    // Saved glyph runs and baselines no longer match the changed text or style.
    nc.set_derived_text_data(None);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Order keys
// ---------------------------------------------------------------------------------------------

const ORDER_KEY_MIN: u32 = 33;
const ORDER_KEY_MAX: u32 = 126;
const INDEX_KEY_BASE: u32 = ORDER_KEY_MAX - ORDER_KEY_MIN + 1;

/// The order key for position `index` of a freshly numbered sibling list.
pub(super) fn fractional_position(index: usize) -> String {
    let index = u32::try_from(index).unwrap_or(u32::MAX);
    let num_tildes = index / INDEX_KEY_BASE;
    let last = char::from_u32(ORDER_KEY_MIN + (index % INDEX_KEY_BASE)).unwrap_or('!');
    let tilde = char::from_u32(ORDER_KEY_MAX).unwrap_or('~');
    let mut output = String::new();
    for _ in 0..num_tildes {
        output.push(tilde);
    }
    output.push(last);
    output
}
