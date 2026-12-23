//! Text content, font, and typography tools.

use std::collections::BTreeMap;

use open_pencil_graph::{NodeId, TextPayload};
use open_pencil_text::TextEngine;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::registry::{ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args};
use crate::tools::mutate::{
    TextAlignArg, TextAutoResizeArg, TextStyleArgs, TextWrapArg, VerticalAlignArg,
    apply_text_style, validate_text_style,
};
use crate::values::{format_node_id, node_to_json, parse_node_id, validate_string};
use crate::{ToolContext, ToolError};

fn invalid(message: impl Into<String>) -> ToolError {
    ToolError::InvalidInput(message.into())
}

fn text_node(context: &ToolContext, raw: &str) -> Result<NodeId, ToolError> {
    let id = parse_node_id(context.document(), raw)?;
    let node = context
        .document()
        .get(id)
        .ok_or_else(|| ToolError::NodeNotFound(raw.to_owned()))?;
    if !node.kind.supports_text() {
        return Err(invalid("node does not support text"));
    }
    Ok(id)
}

fn text_payload(context: &ToolContext, id: NodeId) -> Result<TextPayload, ToolError> {
    Ok(context
        .document()
        .get(id)
        .and_then(|node| node.text.as_deref().cloned())
        .unwrap_or_default())
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetTextArgs {
    pub id: String,
    pub text: String,
    pub style: Option<TextStyleArgs>,
}

#[must_use]
pub fn set_text_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SetTextArgs>(
            "set_text",
            "Set a text-capable node's content and optional typography style.",
            ToolCategory::Text,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "text": {"type": ["object", "null"]}
                }),
                &["id", "text"],
            ),
        ),
        handler: set_text,
    }
}

fn set_text(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: SetTextArgs = parse_args("set_text", arguments)?;
    let limits = context.limits().clone();
    validate_string("text", &args.text, limits.max_text_bytes)?;
    if let Some(style) = &args.style {
        validate_text_style(style, limits.max_name_bytes)?;
    }
    let id = text_node(context, &args.id)?;
    let mut payload = text_payload(context, id)?;
    payload.content = args.text.as_str().into();
    if let Some(style) = &args.style {
        apply_text_style(&mut payload, style);
    }
    context.transact("Set text", |tx| {
        tx.set_text(id, payload)?;
        Ok(())
    })?;
    let node = context
        .document()
        .get(id)
        .ok_or_else(|| ToolError::NodeNotFound(id.to_string()))?;
    node_to_json(context.document(), node)
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetFontArgs {
    pub id: String,
    pub font_family: Option<String>,
    pub font_size: Option<f32>,
    pub font_weight: Option<u16>,
    pub italic: Option<bool>,
}

#[must_use]
pub fn set_font_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SetFontArgs>(
            "set_font",
            "Set a text node's font family, size, weight, or italic flag.",
            ToolCategory::Text,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "font_family": {"type": "string"},
                    "font_size": {"type": "number"},
                    "font_weight": {"type": "integer"},
                    "italic": {"type": "boolean"}
                }),
                &["id", "font_family", "font_size", "font_weight", "italic"],
            ),
        ),
        handler: set_font,
    }
}

fn set_font(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: SetFontArgs = parse_args("set_font", arguments)?;
    if args.font_family.is_none()
        && args.font_size.is_none()
        && args.font_weight.is_none()
        && args.italic.is_none()
    {
        return Err(invalid("set_font requires at least one font property"));
    }
    let limits = context.limits().clone();
    if let Some(family) = &args.font_family {
        if family.trim().is_empty() {
            return Err(invalid("font_family must not be empty"));
        }
        validate_string("font_family", family, limits.max_name_bytes)?;
    }
    let style = TextStyleArgs {
        font_family: args.font_family.clone(),
        font_size: args.font_size,
        font_weight: args.font_weight,
        italic: args.italic,
        letter_spacing: None,
        line_height: None,
        align: None,
        vertical_align: None,
        wrap: None,
        auto_resize: None,
    };
    validate_text_style(&style, limits.max_name_bytes)?;
    let id = text_node(context, &args.id)?;
    let mut payload = text_payload(context, id)?;
    apply_text_style(&mut payload, &style);
    context.transact("Set font", |tx| {
        tx.set_text(id, payload)?;
        Ok(())
    })?;
    let payload = text_payload(context, id)?;
    Ok(json!({
        "id": format_node_id(id),
        "font_family": payload.font_family.as_str(),
        "font_size": payload.font_size,
        "font_weight": payload.font_weight,
        "italic": payload.italic,
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetTextPropertiesArgs {
    pub id: String,
    pub align: Option<TextAlignArg>,
    pub vertical_align: Option<VerticalAlignArg>,
    pub wrap: Option<TextWrapArg>,
    pub auto_resize: Option<TextAutoResizeArg>,
    pub line_height: Option<f32>,
    pub clear_line_height: Option<bool>,
    pub letter_spacing: Option<f32>,
}

#[must_use]
pub fn set_text_properties_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SetTextPropertiesArgs>(
            "set_text_properties",
            "Set a text node's alignment, wrapping, auto-resize, line height, or letter spacing.",
            ToolCategory::Text,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "text": {"type": ["object", "null"]}
                }),
                &["id", "text"],
            ),
        ),
        handler: set_text_properties,
    }
}

fn set_text_properties(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: SetTextPropertiesArgs = parse_args("set_text_properties", arguments)?;
    if args.align.is_none()
        && args.vertical_align.is_none()
        && args.wrap.is_none()
        && args.auto_resize.is_none()
        && args.line_height.is_none()
        && args.clear_line_height != Some(true)
        && args.letter_spacing.is_none()
    {
        return Err(invalid(
            "set_text_properties requires at least one property",
        ));
    }
    if args.line_height.is_some() && args.clear_line_height == Some(true) {
        return Err(invalid(
            "line_height and clear_line_height cannot be combined",
        ));
    }
    if let Some(height) = args.line_height
        && (!height.is_finite() || height <= 0.0)
    {
        return Err(invalid("line_height must be finite and positive"));
    }
    if let Some(spacing) = args.letter_spacing
        && !spacing.is_finite()
    {
        return Err(invalid("letter_spacing must be finite"));
    }
    let id = text_node(context, &args.id)?;
    let mut payload = text_payload(context, id)?;
    if let Some(align) = args.align {
        payload.align = align.to_graph();
    }
    if let Some(vertical) = args.vertical_align {
        payload.vertical_align = vertical.to_graph();
    }
    if let Some(wrap) = args.wrap {
        payload.wrap = wrap.to_graph();
    }
    if let Some(auto_resize) = args.auto_resize {
        payload.auto_resize = auto_resize.to_graph();
    }
    if let Some(height) = args.line_height {
        payload.line_height = Some(height);
    } else if args.clear_line_height == Some(true) {
        payload.line_height = None;
    }
    if let Some(spacing) = args.letter_spacing {
        payload.letter_spacing = spacing;
    }
    context.transact("Set text properties", |tx| {
        tx.set_text(id, payload)?;
        Ok(())
    })?;
    let node = context
        .document()
        .get(id)
        .ok_or_else(|| ToolError::NodeNotFound(id.to_string()))?;
    node_to_json(context.document(), node)
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListAvailableFontsArgs {
    pub family: Option<String>,
    pub limit: Option<usize>,
}

#[must_use]
pub fn list_available_fonts_tool() -> ToolDef {
    ToolDef {
        info: make_info::<ListAvailableFontsArgs>(
            "list_available_fonts",
            "List font family names available to the host, with optional substring filter.",
            ToolCategory::Font,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "count": {"type": "integer"},
                    "total": {"type": "integer"},
                    "truncated": {"type": "boolean"},
                    "fonts": {"type": "array", "items": {"type": "string"}}
                }),
                &["count", "total", "truncated", "fonts"],
            ),
        ),
        handler: list_available_fonts,
    }
}

fn list_available_fonts(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: ListAvailableFontsArgs = parse_args("list_available_fonts", arguments)?;
    if let Some(family) = &args.family {
        validate_string("family", family, context.limits().max_query_bytes)?;
    }
    let max_results = context.limits().max_find_results.max(1);
    let limit = args.limit.unwrap_or(200).clamp(1, max_results);
    let mut engine = TextEngine::new();
    let mut names = engine.family_names();
    if let Some(filter) = &args.family {
        let needle = filter.to_lowercase();
        names.retain(|name| name.to_lowercase().contains(&needle));
    }
    names.sort_by(|a, b| {
        a.to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b))
    });
    let total = names.len();
    let truncated = total > limit;
    if truncated {
        names.truncate(limit);
    }
    Ok(json!({
        "count": names.len(),
        "total": total,
        "truncated": truncated,
        "fonts": names,
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FontScopeArg {
    Page,
    Document,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetFontStatusArgs {
    pub family: Option<String>,
    pub scope: Option<FontScopeArg>,
}

#[must_use]
pub fn get_font_status_tool() -> ToolDef {
    ToolDef {
        info: make_info::<GetFontStatusArgs>(
            "get_font_status",
            "Report whether font families used by text nodes are available in the host font collection.",
            ToolCategory::Font,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "faithful": {"type": "boolean"},
                    "faces": {"type": "array", "items": {"type": "object"}},
                    "issues": {"type": "array", "items": {"type": "object"}},
                    "node_count": {"type": "integer"}
                }),
                &["faithful", "faces", "issues", "node_count"],
            ),
        ),
        handler: get_font_status,
    }
}

fn get_font_status(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: GetFontStatusArgs = parse_args("get_font_status", arguments)?;
    if let Some(family) = &args.family {
        validate_string("family", family, context.limits().max_query_bytes)?;
    }
    let scope = args.scope.unwrap_or(FontScopeArg::Page);
    let document = context.document();
    let roots: Vec<NodeId> = match scope {
        FontScopeArg::Page => context.current_page().into_iter().collect(),
        FontScopeArg::Document => document.pages().to_vec(),
    };
    let max_nodes = context.limits().max_tree_nodes;
    let mut usage: BTreeMap<String, (usize, Vec<NodeId>)> = BTreeMap::new();
    let mut visited = 0usize;
    let mut text_nodes = 0usize;
    for root in roots {
        for id in document.subtree_preorder(root) {
            visited += 1;
            if visited > max_nodes {
                return Err(ToolError::LimitExceeded(format!(
                    "font status scan exceeds the {max_nodes}-node limit"
                )));
            }
            let Some(node) = document.get(id) else {
                continue;
            };
            let Some(payload) = node.text.as_deref() else {
                continue;
            };
            if !node.kind.supports_text() {
                continue;
            }
            text_nodes += 1;
            let family = payload.font_family.trim().to_string();
            let entry = usage.entry(family).or_insert_with(|| (0, Vec::new()));
            entry.0 += 1;
            if entry.1.len() < 5 {
                entry.1.push(id);
            }
        }
    }
    let needle = args.family.as_ref().map(|value| value.to_lowercase());
    let mut engine = TextEngine::new();
    let mut faces = Vec::new();
    let mut issues = Vec::new();
    for (family, (node_count, sample)) in &usage {
        if let Some(needle) = &needle
            && !family.to_lowercase().contains(needle)
        {
            continue;
        }
        let available = !family.is_empty() && engine.has_family(family);
        let status = if available { "available" } else { "missing" };
        faces.push(json!({
            "family": family,
            "available": available,
            "status": status,
            "node_count": node_count,
            "node_ids": sample.iter().copied().map(format_node_id).collect::<Vec<_>>(),
        }));
        if !available {
            let message = if family.is_empty() {
                "text node has no font family"
            } else {
                "font family is not available in the host collection"
            };
            issues.push(json!({
                "family": family,
                "message": message,
            }));
        }
    }
    Ok(json!({
        "faithful": issues.is_empty(),
        "faces": faces,
        "issues": issues,
        "node_count": text_nodes,
    }))
}
