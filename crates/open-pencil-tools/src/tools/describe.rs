//! Node, selection, and document description tool.

use std::collections::BTreeMap;

use open_pencil_graph::{Document, NodeId, NodeKind};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::registry::{ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args};
use crate::rendering::node_bounds;
use crate::values::{format_node_id, node_summary, node_to_json, parse_node_id};
use crate::{ToolContext, ToolError};

const DEFAULT_TEXT_PREVIEW_CHARS: usize = 120;
const MAX_TEXT_PREVIEW_CHARS: usize = 1_000;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DescribeArgs {
    pub id: Option<String>,
    pub max_text_chars: Option<usize>,
}

fn kind_label(kind: NodeKind) -> String {
    match serde_json::to_value(kind) {
        Ok(Value::String(label)) => label,
        _ => "unknown".to_owned(),
    }
}

fn node_path(document: &Document, id: NodeId) -> String {
    let mut names: Vec<String> = document
        .ancestors(id)
        .into_iter()
        .rev()
        .filter_map(|ancestor| document.get(ancestor))
        .map(|node| node.name.to_string())
        .collect();
    if let Some(node) = document.get(id) {
        names.push(node.name.to_string());
    }
    names.join(" / ")
}

fn preview_text(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let preview: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{preview}…")
    } else {
        preview
    }
}

#[must_use]
pub fn describe_tool() -> ToolDef {
    ToolDef {
        info: make_info::<DescribeArgs>(
            "describe",
            "Describe a node, the current selection, or the document with hierarchy, geometry, style, and text details.",
            ToolCategory::Node,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "kind": {"type": "string"},
                    "summary": {"type": "string"},
                    "node": {"type": ["object", "null"]},
                    "selection": {"type": ["object", "null"]},
                    "document": {"type": ["object", "null"]}
                }),
                &["kind", "summary"],
            ),
        ),
        handler: describe,
    }
}

fn describe(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: DescribeArgs = parse_args("describe", arguments)?;
    let max_chars = args
        .max_text_chars
        .unwrap_or(DEFAULT_TEXT_PREVIEW_CHARS)
        .clamp(1, MAX_TEXT_PREVIEW_CHARS);
    let document = context.document();
    if let Some(raw) = &args.id {
        let id = parse_node_id(document, raw)?;
        let node = document
            .get(id)
            .ok_or_else(|| ToolError::NodeNotFound(raw.clone()))?;
        let mut details = node_to_json(document, node)?;
        if let Some(object) = details.as_object_mut() {
            object.insert("path".to_owned(), json!(node_path(document, id)));
            object.insert(
                "descendant_count".to_owned(),
                json!(document.subtree_ids(id).len().saturating_sub(1)),
            );
            object.insert(
                "bound_variables_count".to_owned(),
                json!(node.bound_variables.len()),
            );
            let mut text_info = Value::Null;
            if let Some(payload) = node.text.as_deref() {
                text_info = json!({
                    "preview": preview_text(&payload.content, max_chars),
                    "character_count": payload.content.chars().count(),
                    "font_family": payload.font_family.as_str(),
                    "font_size": payload.font_size,
                    "font_weight": payload.font_weight,
                    "italic": payload.italic,
                    "letter_spacing": payload.letter_spacing,
                    "line_height": payload.line_height,
                    "align": payload.align,
                    "vertical_align": payload.vertical_align,
                    "wrap": payload.wrap,
                    "auto_resize": payload.auto_resize,
                });
            }
            object.insert("text_details".to_owned(), text_info);
        }
        let bounds = node_bounds(document, id);
        let summary = format!(
            "{} \"{}\" ({}){}",
            kind_label(node.kind),
            node.name,
            format_node_id(id),
            bounds.map_or_else(String::new, |rect| format!(
                " at {:.1},{:.1} size {:.1}x{:.1}",
                rect.x, rect.y, rect.width, rect.height
            ))
        );
        return Ok(json!({
            "kind": "node",
            "summary": summary,
            "node": details,
            "selection": null,
            "document": null,
        }));
    }
    if !context.selection().is_empty() {
        let ids = context.selection().to_vec();
        let mut union: Option<open_pencil_graph::Rect> = None;
        let mut nodes = Vec::new();
        for id in &ids {
            if let Some(node) = document.get(*id) {
                nodes.push(node_summary(node));
            }
            if let Some(rect) = node_bounds(document, *id) {
                union = Some(match union {
                    Some(existing) => existing.union(rect),
                    None => rect,
                });
            }
        }
        let bounds = union.map(|rect| {
            json!({
                "x": rect.x,
                "y": rect.y,
                "width": rect.width,
                "height": rect.height,
            })
        });
        let summary = format!("Selection of {} node(s)", ids.len());
        return Ok(json!({
            "kind": "selection",
            "summary": summary,
            "node": null,
            "selection": {
                "ids": ids.iter().copied().map(format_node_id).collect::<Vec<_>>(),
                "node_count": ids.len(),
                "bounds": bounds,
                "nodes": nodes,
            },
            "document": null,
        }));
    }
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut hidden = 0usize;
    let mut locked = 0usize;
    for node in document.nodes() {
        if document.is_page(node.id) {
            continue;
        }
        *counts.entry(kind_label(node.kind)).or_insert(0) += 1;
        if !node.visible {
            hidden += 1;
        }
        if node.locked {
            locked += 1;
        }
    }
    let current_page = context
        .current_page()
        .and_then(|page| document.get(page).map(|node| (page, node)));
    let page_index = current_page.and_then(|(page, _)| {
        document
            .pages()
            .iter()
            .position(|candidate| *candidate == page)
    });
    let current_page_json = current_page.map(|(page, node)| {
        json!({
            "id": format_node_id(page),
            "name": node.name.as_str(),
            "index": page_index,
            "child_count": node.children.len(),
        })
    });
    let page_count = document.pages().len();
    let node_count = document.node_count().saturating_sub(page_count);
    let kind_name = match serde_json::to_value(document.kind()) {
        Ok(Value::String(label)) => label,
        _ => "unknown".to_owned(),
    };
    let summary = format!(
        "{kind_name} document \"{}\" with {page_count} page(s) and {node_count} node(s)",
        document.name()
    );
    Ok(json!({
        "kind": "document",
        "summary": summary,
        "node": null,
        "selection": null,
        "document": {
            "name": document.name(),
            "document_kind": document.kind(),
            "revision": document.revision(),
            "page_count": page_count,
            "node_count": document.node_count(),
            "selection_count": 0,
            "current_page": current_page_json,
            "node_counts_by_kind": counts,
            "hidden_count": hidden,
            "locked_count": locked,
        },
    }))
}
