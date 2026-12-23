//! Mutating node, selection, and history tools.

use std::sync::Arc;

use open_pencil_graph::{
    CornerRadii, Paint, TextAlign, TextAutoResize, TextPayload, TextWrap, Transform, VerticalAlign,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::registry::{ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args};
use crate::tools::meta::EmptyArgs;
use crate::values::{
    ToolNodeKind, format_node_id, node_summary, node_to_json, parse_color, parse_node_id,
    validate_string,
};
use crate::{ToolContext, ToolError};

/// Arguments for `create_node`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateNodeArgs {
    /// Node kind to create.
    pub kind: ToolNodeKind,
    /// Parent node id; defaults to the current page.
    pub parent_id: Option<String>,
    /// Layer name; defaults to the kind name.
    pub name: Option<String>,
    /// X position relative to the parent.
    pub x: Option<f32>,
    /// Y position relative to the parent.
    pub y: Option<f32>,
    /// Width in logical pixels.
    pub width: Option<f32>,
    /// Height in logical pixels.
    pub height: Option<f32>,
    /// Rotation in degrees clockwise.
    pub rotation: Option<f32>,
    /// Layer opacity in `0.0..=1.0`.
    pub opacity: Option<f32>,
    /// Solid fill color as `#rrggbb`, `#rrggbbaa`, or `transparent`.
    pub fill: Option<String>,
    /// Text content for text-capable nodes.
    pub text: Option<String>,
    /// Uniform corner radius in logical pixels.
    pub corner_radius: Option<f32>,
    /// Visibility flag.
    pub visible: Option<bool>,
    /// Lock flag.
    pub locked: Option<bool>,
    /// Optional typography settings for text-capable nodes.
    pub style: Option<TextStyleArgs>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextAlignArg {
    Left,
    Center,
    Right,
    Justified,
}

impl TextAlignArg {
    pub(crate) const fn to_graph(self) -> TextAlign {
        match self {
            Self::Left => TextAlign::Left,
            Self::Center => TextAlign::Center,
            Self::Right => TextAlign::Right,
            Self::Justified => TextAlign::Justified,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VerticalAlignArg {
    Top,
    Center,
    Bottom,
}

impl VerticalAlignArg {
    pub(crate) const fn to_graph(self) -> VerticalAlign {
        match self {
            Self::Top => VerticalAlign::Top,
            Self::Center => VerticalAlign::Center,
            Self::Bottom => VerticalAlign::Bottom,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextWrapArg {
    Word,
    Character,
    NoWrap,
}

impl TextWrapArg {
    pub(crate) const fn to_graph(self) -> TextWrap {
        match self {
            Self::Word => TextWrap::Word,
            Self::Character => TextWrap::Character,
            Self::NoWrap => TextWrap::NoWrap,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextAutoResizeArg {
    None,
    Height,
    WidthAndHeight,
}

impl TextAutoResizeArg {
    pub(crate) const fn to_graph(self) -> TextAutoResize {
        match self {
            Self::None => TextAutoResize::None,
            Self::Height => TextAutoResize::Height,
            Self::WidthAndHeight => TextAutoResize::WidthAndHeight,
        }
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TextStyleArgs {
    /// Font family name.
    pub font_family: Option<String>,
    /// Font size in logical pixels.
    pub font_size: Option<f32>,
    /// Font weight from 1 to 1000.
    pub font_weight: Option<u16>,
    /// Italic style.
    pub italic: Option<bool>,
    /// Letter spacing in logical pixels.
    pub letter_spacing: Option<f32>,
    /// Explicit line height in logical pixels.
    pub line_height: Option<f32>,
    /// Horizontal text alignment.
    pub align: Option<TextAlignArg>,
    /// Vertical text alignment.
    pub vertical_align: Option<VerticalAlignArg>,
    /// Text wrapping mode.
    pub wrap: Option<TextWrapArg>,
    /// Auto-resize mode.
    pub auto_resize: Option<TextAutoResizeArg>,
}

pub(crate) fn validate_text_style(
    style: &TextStyleArgs,
    max_name_bytes: usize,
) -> Result<(), ToolError> {
    if let Some(family) = &style.font_family {
        if family.trim().is_empty() {
            return Err(ToolError::InvalidInput(
                "font_family must not be empty".to_owned(),
            ));
        }
        validate_string("font_family", family, max_name_bytes)?;
    }
    if let Some(size) = style.font_size
        && (!size.is_finite() || size <= 0.0)
    {
        return Err(ToolError::InvalidInput(
            "font_size must be finite and positive".to_owned(),
        ));
    }
    if let Some(weight) = style.font_weight
        && !(1..=1000).contains(&weight)
    {
        return Err(ToolError::InvalidInput(
            "font_weight must be between 1 and 1000".to_owned(),
        ));
    }
    if let Some(spacing) = style.letter_spacing
        && !spacing.is_finite()
    {
        return Err(ToolError::InvalidInput(
            "letter_spacing must be finite".to_owned(),
        ));
    }
    if let Some(height) = style.line_height
        && (!height.is_finite() || height <= 0.0)
    {
        return Err(ToolError::InvalidInput(
            "line_height must be finite and positive".to_owned(),
        ));
    }
    Ok(())
}

pub(crate) fn apply_text_style(payload: &mut TextPayload, style: &TextStyleArgs) {
    if let Some(family) = &style.font_family {
        payload.font_family = family.as_str().into();
    }
    if let Some(size) = style.font_size {
        payload.font_size = size;
    }
    if let Some(weight) = style.font_weight {
        payload.font_weight = weight;
    }
    if let Some(italic) = style.italic {
        payload.italic = italic;
    }
    if let Some(spacing) = style.letter_spacing {
        payload.letter_spacing = spacing;
    }
    if let Some(height) = style.line_height {
        payload.line_height = Some(height);
    }
    if let Some(align) = style.align {
        payload.align = align.to_graph();
    }
    if let Some(vertical) = style.vertical_align {
        payload.vertical_align = vertical.to_graph();
    }
    if let Some(wrap) = style.wrap {
        payload.wrap = wrap.to_graph();
    }
    if let Some(auto_resize) = style.auto_resize {
        payload.auto_resize = auto_resize.to_graph();
    }
}

/// Arguments for `update_node`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateNodeArgs {
    /// Node identifier.
    pub id: String,
    /// New layer name.
    pub name: Option<String>,
    /// New x position relative to the parent.
    pub x: Option<f32>,
    /// New y position relative to the parent.
    pub y: Option<f32>,
    /// New width.
    pub width: Option<f32>,
    /// New height.
    pub height: Option<f32>,
    /// New rotation in degrees.
    pub rotation: Option<f32>,
    /// New opacity in `0.0..=1.0`.
    pub opacity: Option<f32>,
    /// New visibility.
    pub visible: Option<bool>,
    /// New lock state.
    pub locked: Option<bool>,
    /// New solid fill color.
    pub fill: Option<String>,
    /// Remove all fills when true.
    pub clear_fill: Option<bool>,
    /// New text content for text-capable nodes.
    pub text: Option<String>,
    /// Typography changes for text-capable nodes.
    pub style: Option<TextStyleArgs>,
    /// New uniform corner radius.
    pub corner_radius: Option<f32>,
}

/// Arguments for `delete_node`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteNodeArgs {
    /// Node identifier.
    pub id: String,
}

/// Arguments for `duplicate_node`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DuplicateNodeArgs {
    /// Node identifier.
    pub id: String,
    /// X offset applied to the copy; defaults to 10.
    pub offset_x: Option<f32>,
    /// Y offset applied to the copy; defaults to 10.
    pub offset_y: Option<f32>,
    /// Optional name for the copy.
    pub name: Option<String>,
}

/// Arguments for `select_nodes`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SelectNodesArgs {
    /// Node identifiers to select; an empty list clears the selection.
    pub ids: Vec<String>,
}

/// Descriptor for the `create_node` tool.
#[must_use]
pub fn create_node_tool() -> ToolDef {
    ToolDef {
        info: make_info::<CreateNodeArgs>(
            "create_node",
            "Create a node and optionally set its geometry, fill, opacity, corner radius, and text.",
            ToolCategory::Node,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "kind": {"type": "string"},
                    "name": {"type": "string"},
                    "transform": {"type": "object"}
                }),
                &["id", "kind", "name"],
            ),
        ),
        handler: create_node,
    }
}

fn create_node(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: CreateNodeArgs = parse_args("create_node", arguments)?;
    let max_name_bytes = context.limits().max_name_bytes;
    let max_text_bytes = context.limits().max_text_bytes;
    let kind = args.kind.to_graph();
    let name = args.name.unwrap_or_else(|| kind.default_name().to_owned());
    validate_string("name", &name, max_name_bytes)?;
    if let Some(text) = &args.text {
        validate_string("text", text, max_text_bytes)?;
        if !kind.supports_text() {
            return Err(ToolError::InvalidInput(
                "text can only be set on text-capable node kinds".to_owned(),
            ));
        }
    }
    if let Some(style) = &args.style {
        if !kind.supports_text() {
            return Err(ToolError::InvalidInput(
                "style can only be set on text-capable node kinds".to_owned(),
            ));
        }
        validate_text_style(style, max_name_bytes)?;
    }
    if let Some(opacity) = args.opacity
        && (!opacity.is_finite() || !(0.0..=1.0).contains(&opacity))
    {
        return Err(ToolError::InvalidInput(
            "opacity must be finite and within 0.0..=1.0".to_owned(),
        ));
    }
    if let Some(radius) = args.corner_radius
        && (!radius.is_finite() || radius < 0.0)
    {
        return Err(ToolError::InvalidInput(
            "corner_radius must be finite and non-negative".to_owned(),
        ));
    }
    for (field, value) in [
        ("x", args.x),
        ("y", args.y),
        ("width", args.width),
        ("height", args.height),
        ("rotation", args.rotation),
    ] {
        if let Some(value) = value
            && !value.is_finite()
        {
            return Err(ToolError::InvalidInput(format!("{field} must be finite")));
        }
    }
    if args.width.is_some_and(|value| value < 0.0) || args.height.is_some_and(|value| value < 0.0) {
        return Err(ToolError::InvalidInput(
            "width and height must be non-negative".to_owned(),
        ));
    }
    let fill = match &args.fill {
        Some(text) => Some(parse_color(text)?),
        None => None,
    };
    let parent = match &args.parent_id {
        Some(raw) => parse_node_id(context.document(), raw)?,
        None => context
            .current_page()
            .ok_or_else(|| ToolError::PageNotFound("current page".to_owned()))?,
    };
    if !context.document().contains(parent) {
        return Err(ToolError::NodeNotFound(parent.to_string()));
    }
    if !context
        .document()
        .get(parent)
        .is_some_and(|node| node.kind.can_have_children())
    {
        return Err(ToolError::InvalidInput(format!(
            "node {parent} cannot contain children"
        )));
    }
    let default_size = kind.default_size();
    let transform = Transform {
        x: args.x.unwrap_or(0.0),
        y: args.y.unwrap_or(0.0),
        width: args.width.unwrap_or(default_size.width),
        height: args.height.unwrap_or(default_size.height),
        rotation: args.rotation.unwrap_or(0.0),
    };
    let created = context.transact("Create node", |transaction| {
        let id = transaction.create_node(Some(parent), kind, name.as_str())?;
        transaction.set_transform(id, transform)?;
        if kind.supports_text() {
            let mut payload = match &args.text {
                Some(text) => TextPayload::with_content(text.as_str()),
                None => TextPayload::default(),
            };
            if let Some(style) = &args.style {
                apply_text_style(&mut payload, style);
            }
            transaction.set_text(id, payload)?;
        }
        if let Some(color) = fill {
            transaction.set_fills(id, vec![Paint::solid(color)])?;
        }
        if let Some(opacity) = args.opacity {
            transaction.set_opacity(id, opacity)?;
        }
        if let Some(radius) = args.corner_radius {
            transaction.set_corner_radius(id, CornerRadii::uniform(radius))?;
        }
        if let Some(visible) = args.visible {
            transaction.set_visible(id, visible)?;
        }
        if let Some(locked) = args.locked {
            transaction.set_locked(id, locked)?;
        }
        Ok(id)
    })?;
    context.select_one(created)?;
    let document = context.document();
    let node = document
        .get(created)
        .ok_or_else(|| ToolError::NodeNotFound(created.to_string()))?;
    node_to_json(document, node)
}

/// Descriptor for the `update_node` tool.
#[must_use]
pub fn update_node_tool() -> ToolDef {
    ToolDef {
        info: make_info::<UpdateNodeArgs>(
            "update_node",
            "Update one node's name, geometry, rotation, opacity, visibility, lock, fill, corner radius, or text.",
            ToolCategory::Node,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "kind": {"type": "string"},
                    "name": {"type": "string"},
                    "transform": {"type": "object"}
                }),
                &["id", "kind", "name"],
            ),
        ),
        handler: update_node,
    }
}

fn update_node(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: UpdateNodeArgs = parse_args("update_node", arguments)?;
    let max_name_bytes = context.limits().max_name_bytes;
    let max_text_bytes = context.limits().max_text_bytes;
    let has_change = args.name.is_some()
        || args.x.is_some()
        || args.y.is_some()
        || args.width.is_some()
        || args.height.is_some()
        || args.rotation.is_some()
        || args.opacity.is_some()
        || args.visible.is_some()
        || args.locked.is_some()
        || args.fill.is_some()
        || args.clear_fill == Some(true)
        || args.text.is_some()
        || args.style.is_some()
        || args.corner_radius.is_some();
    if !has_change {
        return Err(ToolError::InvalidInput(
            "at least one property to update must be provided".to_owned(),
        ));
    }
    let id = parse_node_id(context.document(), &args.id)?;
    let node = context
        .document()
        .get(id)
        .ok_or_else(|| ToolError::NodeNotFound(args.id.clone()))?;
    let supports_text = node.kind.supports_text();
    if let Some(name) = &args.name {
        validate_string("name", name, max_name_bytes)?;
    }
    if let Some(text) = &args.text {
        validate_string("text", text, max_text_bytes)?;
        if !supports_text {
            return Err(ToolError::InvalidInput(
                "text can only be set on text-capable node kinds".to_owned(),
            ));
        }
    }
    if let Some(style) = &args.style {
        if !supports_text {
            return Err(ToolError::InvalidInput(
                "style can only be set on text-capable node kinds".to_owned(),
            ));
        }
        validate_text_style(style, max_name_bytes)?;
    }
    let next_text = if supports_text && (args.text.is_some() || args.style.is_some()) {
        let mut payload = node.text.as_deref().cloned().unwrap_or_default();
        if let Some(text) = &args.text {
            payload.content = Arc::<str>::from(text.as_str());
        }
        if let Some(style) = &args.style {
            apply_text_style(&mut payload, style);
        }
        Some(payload)
    } else {
        None
    };
    if let Some(opacity) = args.opacity
        && (!opacity.is_finite() || !(0.0..=1.0).contains(&opacity))
    {
        return Err(ToolError::InvalidInput(
            "opacity must be finite and within 0.0..=1.0".to_owned(),
        ));
    }
    if let Some(radius) = args.corner_radius
        && (!radius.is_finite() || radius < 0.0)
    {
        return Err(ToolError::InvalidInput(
            "corner_radius must be finite and non-negative".to_owned(),
        ));
    }
    for (field, value) in [
        ("x", args.x),
        ("y", args.y),
        ("width", args.width),
        ("height", args.height),
        ("rotation", args.rotation),
    ] {
        if let Some(value) = value
            && !value.is_finite()
        {
            return Err(ToolError::InvalidInput(format!("{field} must be finite")));
        }
    }
    if args.width.is_some_and(|value| value < 0.0) || args.height.is_some_and(|value| value < 0.0) {
        return Err(ToolError::InvalidInput(
            "width and height must be non-negative".to_owned(),
        ));
    }
    let fill = match &args.fill {
        Some(text) => Some(parse_color(text)?),
        None => None,
    };
    let existing_transform = node.transform;
    let next_transform = Transform {
        x: args.x.unwrap_or(existing_transform.x),
        y: args.y.unwrap_or(existing_transform.y),
        width: args.width.unwrap_or(existing_transform.width),
        height: args.height.unwrap_or(existing_transform.height),
        rotation: args.rotation.unwrap_or(existing_transform.rotation),
    };
    context.transact("Update node", |transaction| {
        if next_transform != existing_transform {
            transaction.set_transform(id, next_transform)?;
        }
        if let Some(name) = &args.name {
            transaction.rename(id, name.as_str())?;
        }
        if let Some(visible) = args.visible {
            transaction.set_visible(id, visible)?;
        }
        if let Some(locked) = args.locked {
            transaction.set_locked(id, locked)?;
        }
        if let Some(opacity) = args.opacity {
            transaction.set_opacity(id, opacity)?;
        }
        if let Some(color) = fill {
            transaction.set_fills(id, vec![Paint::solid(color)])?;
        } else if args.clear_fill == Some(true) {
            transaction.set_fills(id, Vec::new())?;
        }
        if let Some(radius) = args.corner_radius {
            transaction.set_corner_radius(id, CornerRadii::uniform(radius))?;
        }
        if let Some(payload) = next_text {
            transaction.set_text(id, payload)?;
        }
        Ok(())
    })?;
    let document = context.document();
    let node = document
        .get(id)
        .ok_or_else(|| ToolError::NodeNotFound(id.to_string()))?;
    node_to_json(document, node)
}

/// Descriptor for the `delete_node` tool.
#[must_use]
pub fn delete_node_tool() -> ToolDef {
    ToolDef {
        info: make_info::<DeleteNodeArgs>(
            "delete_node",
            "Delete one node and its subtree.",
            ToolCategory::Node,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "deleted_nodes": {"type": "integer"}
                }),
                &["id", "deleted_nodes"],
            ),
        ),
        handler: delete_node,
    }
}

fn delete_node(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: DeleteNodeArgs = parse_args("delete_node", arguments)?;
    let id = parse_node_id(context.document(), &args.id)?;
    if context.document().is_page(id) {
        return Err(ToolError::InvalidInput(
            "delete_node cannot delete a page root".to_owned(),
        ));
    }
    let deleted = context.transact("Delete node", |transaction| {
        Ok(transaction.delete_subtree(id)?)
    })?;
    Ok(json!({
        "id": format_node_id(id),
        "deleted_nodes": deleted,
    }))
}

/// Descriptor for the `duplicate_node` tool.
#[must_use]
pub fn duplicate_node_tool() -> ToolDef {
    ToolDef {
        info: make_info::<DuplicateNodeArgs>(
            "duplicate_node",
            "Duplicate one node and its subtree with an optional offset.",
            ToolCategory::Node,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "kind": {"type": "string"},
                    "name": {"type": "string"}
                }),
                &["id", "kind", "name"],
            ),
        ),
        handler: duplicate_node,
    }
}

fn duplicate_node(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: DuplicateNodeArgs = parse_args("duplicate_node", arguments)?;
    let max_name_bytes = context.limits().max_name_bytes;
    if let Some(name) = &args.name {
        validate_string("name", name, max_name_bytes)?;
    }
    let offset_x = args.offset_x.unwrap_or(10.0);
    let offset_y = args.offset_y.unwrap_or(10.0);
    if !offset_x.is_finite() || !offset_y.is_finite() {
        return Err(ToolError::InvalidInput(
            "duplicate offsets must be finite".to_owned(),
        ));
    }
    let id = parse_node_id(context.document(), &args.id)?;
    if context.document().is_page(id) {
        return Err(ToolError::InvalidInput(
            "duplicate_node expects a non-page node".to_owned(),
        ));
    }
    let parent = context
        .document()
        .parent(id)
        .ok_or_else(|| ToolError::InvalidInput("node has no parent".to_owned()))?;
    let copy = context.transact("Duplicate node", |transaction| {
        let copy = transaction.clone_subtree(id, Some(parent), None)?;
        if offset_x != 0.0 || offset_y != 0.0 {
            transaction.move_by(copy, offset_x, offset_y)?;
        }
        if let Some(name) = &args.name {
            transaction.rename(copy, name.as_str())?;
        }
        Ok(copy)
    })?;
    context.select_one(copy)?;
    let document = context.document();
    let node = document
        .get(copy)
        .ok_or_else(|| ToolError::NodeNotFound(copy.to_string()))?;
    node_to_json(document, node)
}

/// Descriptor for the `select_nodes` tool.
#[must_use]
pub fn select_nodes_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SelectNodesArgs>(
            "select_nodes",
            "Replace the editor selection with the given node identifiers; an empty list clears it.",
            ToolCategory::Selection,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "ids": {"type": "array", "items": {"type": "string"}},
                    "nodes": {"type": "array", "items": {"type": "object"}}
                }),
                &["ids", "nodes"],
            ),
        ),
        handler: select_nodes,
    }
}

fn select_nodes(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: SelectNodesArgs = parse_args("select_nodes", arguments)?;
    if args.ids.len() > 10_000 {
        return Err(ToolError::LimitExceeded(
            "selection exceeds the 10000-node limit".to_owned(),
        ));
    }
    let mut parsed = Vec::with_capacity(args.ids.len());
    for raw in &args.ids {
        let id = parse_node_id(context.document(), raw)?;
        if context.document().is_page(id) {
            return Err(ToolError::InvalidInput(format!(
                "page root {id} cannot be selected"
            )));
        }
        parsed.push(id);
    }
    context.select_nodes(&parsed)?;
    let document = context.document();
    let ids: Vec<Value> = context
        .selection()
        .iter()
        .map(|id| Value::String(format_node_id(*id)))
        .collect();
    let nodes: Vec<Value> = context
        .selection()
        .iter()
        .filter_map(|id| document.get(*id))
        .map(node_summary)
        .collect();
    let mut object = Map::with_capacity(2);
    object.insert("ids".to_owned(), Value::Array(ids));
    object.insert("nodes".to_owned(), Value::Array(nodes));
    Ok(Value::Object(object))
}

/// Descriptor for the `undo` tool.
#[must_use]
pub fn undo_tool() -> ToolDef {
    ToolDef {
        info: make_info::<EmptyArgs>(
            "undo",
            "Undo the latest document mutation.",
            ToolCategory::Edit,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "changed": {"type": "boolean"},
                    "label": {"type": ["string", "null"]},
                    "can_undo": {"type": "boolean"},
                    "can_redo": {"type": "boolean"}
                }),
                &["changed", "can_undo", "can_redo"],
            ),
        ),
        handler: undo,
    }
}

fn undo(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let _: EmptyArgs = parse_args("undo", arguments)?;
    let outcome = context.undo();
    Ok(json!({
        "changed": outcome.changed,
        "label": outcome.label,
        "can_undo": outcome.can_undo,
        "can_redo": outcome.can_redo,
    }))
}

/// Descriptor for the `redo` tool.
#[must_use]
pub fn redo_tool() -> ToolDef {
    ToolDef {
        info: make_info::<EmptyArgs>(
            "redo",
            "Redo the most recently undone document mutation.",
            ToolCategory::Edit,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "changed": {"type": "boolean"},
                    "label": {"type": ["string", "null"]},
                    "can_undo": {"type": "boolean"},
                    "can_redo": {"type": "boolean"}
                }),
                &["changed", "can_undo", "can_redo"],
            ),
        ),
        handler: redo,
    }
}

fn redo(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let _: EmptyArgs = parse_args("redo", arguments)?;
    let outcome = context.redo();
    Ok(json!({
        "changed": outcome.changed,
        "label": outcome.label,
        "can_undo": outcome.can_undo,
        "can_redo": outcome.can_redo,
    }))
}
