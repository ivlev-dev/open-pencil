//! Read-only document and node query tools.

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::context::BudgetHandle;
use crate::registry::{ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args};
use crate::tools::meta::EmptyArgs;
use crate::values::{
    ToolNodeKind, format_node_id, node_summary, node_to_json, parse_node_id, resolve_page_arg,
    validate_string,
};
use crate::{ToolContext, ToolError};

/// Arguments for `get_node`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetNodeArgs {
    /// Node identifier.
    pub id: String,
}

/// Arguments for `find_nodes`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FindNodesArgs {
    /// Case-insensitive name substring.
    pub query: Option<String>,
    /// Exact node kind filter.
    pub kind: Option<ToolNodeKind>,
    /// Optional page id, index, or name; all pages when omitted.
    pub page: Option<String>,
    /// Maximum number of matches to return.
    pub limit: Option<usize>,
}

/// Arguments for `get_tree`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetTreeArgs {
    /// Page id, index, or name; defaults to the current page.
    pub page: Option<String>,
    /// Optional node whose subtree is returned instead of the whole page.
    pub root_id: Option<String>,
    /// Maximum child depth (0 returns only the root).
    pub depth: Option<usize>,
}

/// Descriptor for the `document_info` tool.
#[must_use]
pub fn document_info_tool() -> ToolDef {
    ToolDef {
        info: make_info::<EmptyArgs>(
            "document_info",
            "Return document name, kind, counts, current page, selection, and history state.",
            ToolCategory::Document,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "name": {"type": "string"},
                    "kind": {"type": "string"},
                    "revision": {"type": "integer"},
                    "page_count": {"type": "integer"},
                    "node_count": {"type": "integer"},
                    "current_page": {"type": ["string", "null"]},
                    "selection": {"type": "array", "items": {"type": "string"}},
                    "can_undo": {"type": "boolean"},
                    "can_redo": {"type": "boolean"}
                }),
                &["name", "kind", "revision", "page_count", "node_count"],
            ),
        ),
        handler: document_info,
    }
}

fn document_info(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let _: EmptyArgs = parse_args("document_info", arguments)?;
    let document = context.document();
    let selection: Vec<String> = context
        .selection()
        .iter()
        .map(|id| format_node_id(*id))
        .collect();
    Ok(json!({
        "name": document.name(),
        "kind": document.kind(),
        "revision": document.revision(),
        "page_count": document.pages().len(),
        "node_count": document.node_count(),
        "current_page": context.current_page().map(format_node_id),
        "selection": selection,
        "can_undo": context.can_undo(),
        "can_redo": context.can_redo(),
        "undo_label": context.undo_label(),
        "redo_label": context.redo_label(),
    }))
}

/// Descriptor for the `list_pages` tool.
#[must_use]
pub fn list_pages_tool() -> ToolDef {
    ToolDef {
        info: make_info::<EmptyArgs>(
            "list_pages",
            "List document pages with identifiers, names, and child counts.",
            ToolCategory::Document,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "current_page": {"type": ["string", "null"]},
                    "pages": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": {"type": "string"},
                                "index": {"type": "integer"},
                                "name": {"type": "string"},
                                "child_count": {"type": "integer"}
                            }
                        }
                    }
                }),
                &["pages"],
            ),
        ),
        handler: list_pages,
    }
}

fn list_pages(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let _: EmptyArgs = parse_args("list_pages", arguments)?;
    let document = context.document();
    let pages: Vec<Value> = document
        .pages()
        .iter()
        .enumerate()
        .map(|(index, page)| {
            let node = document.get(*page);
            json!({
                "id": format_node_id(*page),
                "index": index,
                "name": node.map(|node| node.name.as_str()).unwrap_or(""),
                "child_count": node.map_or(0, |node| node.children.len()),
            })
        })
        .collect();
    Ok(json!({
        "current_page": context.current_page().map(format_node_id),
        "pages": pages,
    }))
}

/// Descriptor for the `get_selection` tool.
#[must_use]
pub fn get_selection_tool() -> ToolDef {
    ToolDef {
        info: make_info::<EmptyArgs>(
            "get_selection",
            "Return the currently selected node identifiers and summaries.",
            ToolCategory::Selection,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "ids": {"type": "array", "items": {"type": "string"}},
                    "nodes": {"type": "array", "items": {"type": "object"}}
                }),
                &["ids", "nodes"],
            ),
        ),
        handler: get_selection,
    }
}

fn get_selection(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let _: EmptyArgs = parse_args("get_selection", arguments)?;
    let document = context.document();
    let ids: Vec<String> = context
        .selection()
        .iter()
        .map(|id| format_node_id(*id))
        .collect();
    let nodes: Vec<Value> = context
        .selection()
        .iter()
        .filter_map(|id| document.get(*id))
        .map(node_summary)
        .collect();
    Ok(json!({"ids": ids, "nodes": nodes}))
}

/// Descriptor for the `get_node` tool.
#[must_use]
pub fn get_node_tool() -> ToolDef {
    ToolDef {
        info: make_info::<GetNodeArgs>(
            "get_node",
            "Return all properties of one node by identifier.",
            ToolCategory::Node,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "id": {"type": "string"},
                    "kind": {"type": "string"},
                    "name": {"type": "string"},
                    "transform": {"type": "object"},
                    "fills": {"type": "array"},
                    "text": {"type": ["object", "null"]}
                }),
                &["id", "kind", "name"],
            ),
        ),
        handler: get_node,
    }
}

fn get_node(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: GetNodeArgs = parse_args("get_node", arguments)?;
    let document = context.document();
    let id = parse_node_id(document, &args.id)?;
    let node = document
        .get(id)
        .ok_or_else(|| ToolError::NodeNotFound(args.id.clone()))?;
    node_to_json(document, node)
}

/// Descriptor for the `find_nodes` tool.
#[must_use]
pub fn find_nodes_tool() -> ToolDef {
    ToolDef {
        info: make_info::<FindNodesArgs>(
            "find_nodes",
            "Search nodes by case-insensitive name substring and/or node kind.",
            ToolCategory::Node,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "count": {"type": "integer"},
                    "total": {"type": "integer"},
                    "truncated": {"type": "boolean"},
                    "matches": {"type": "array", "items": {"type": "object"}}
                }),
                &["count", "total", "truncated", "matches"],
            ),
        ),
        handler: find_nodes,
    }
}

fn find_nodes(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: FindNodesArgs = parse_args("find_nodes", arguments)?;
    let limits = context.limits().clone();
    if let Some(query) = &args.query {
        validate_string("query", query, limits.max_query_bytes)?;
    }
    let page_filter = match &args.page {
        Some(page) => Some(resolve_page_arg(
            context.document(),
            context.current_page(),
            Some(page),
        )?),
        None => None,
    };
    let max_results = limits.max_find_results.max(1);
    let limit = args.limit.unwrap_or(100).max(1).min(max_results);
    let kind_filter = args.kind.map(ToolNodeKind::to_graph);
    let document = context.document();
    let needle = args.query.as_ref().map(|query| query.to_lowercase());
    let mut total = 0usize;
    let mut matches = Vec::new();
    for node in document.nodes() {
        context.charge_operation()?;
        if document.is_page(node.id) {
            continue;
        }
        if let Some(page) = page_filter
            && document.page_of(node.id) != Some(page)
        {
            continue;
        }
        if let Some(kind) = kind_filter
            && node.kind != kind
        {
            continue;
        }
        if let Some(needle) = &needle
            && !node.name.to_lowercase().contains(needle)
        {
            continue;
        }
        total += 1;
        if matches.len() < limit {
            matches.push(node_summary(node));
        }
    }
    Ok(json!({
        "count": matches.len(),
        "total": total,
        "truncated": total > matches.len(),
        "matches": matches,
    }))
}

/// Descriptor for the `get_tree` tool.
#[must_use]
pub fn get_tree_tool() -> ToolDef {
    ToolDef {
        info: make_info::<GetTreeArgs>(
            "get_tree",
            "Return the layer tree of a page or subtree with bounded depth.",
            ToolCategory::Node,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "root": {"type": "string"},
                    "depth": {"type": "integer"},
                    "node_count": {"type": "integer"},
                    "tree": {"type": "object"}
                }),
                &["root", "depth", "node_count", "tree"],
            ),
        ),
        handler: get_tree,
    }
}

fn get_tree(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: GetTreeArgs = parse_args("get_tree", arguments)?;
    let limits = context.limits().clone();
    let document = context.document();
    let page = resolve_page_arg(document, context.current_page(), args.page.as_deref())?;
    let root = match &args.root_id {
        Some(raw) => parse_node_id(document, raw)?,
        None => page,
    };
    if !document.contains(root) {
        return Err(ToolError::NodeNotFound(root.to_string()));
    }
    let depth = args.depth.unwrap_or(16).min(limits.max_tree_depth);
    let mut visited = 0usize;
    let budget = context.budget();
    let tree = build_tree(
        document,
        root,
        depth,
        &mut visited,
        limits.max_tree_nodes,
        &budget,
    )?;
    Ok(json!({
        "page": format_node_id(page),
        "root": format_node_id(root),
        "depth": depth,
        "node_count": visited,
        "tree": tree,
    }))
}

pub(crate) fn build_tree(
    document: &open_pencil_graph::Document,
    id: open_pencil_graph::NodeId,
    depth: usize,
    visited: &mut usize,
    max_nodes: usize,
    budget: &BudgetHandle,
) -> Result<Value, ToolError> {
    budget.charge(1)?;
    if *visited >= max_nodes {
        return Err(ToolError::LimitExceeded(format!(
            "tree traversal exceeds the {max_nodes}-node limit"
        )));
    }
    *visited += 1;
    let node = document
        .get(id)
        .ok_or_else(|| ToolError::NodeNotFound(id.to_string()))?;
    let mut value = node_summary(node);
    if let Some(object) = value.as_object_mut() {
        if depth > 0 {
            let mut children = Vec::with_capacity(node.children.len());
            for child in &node.children {
                children.push(build_tree(
                    document,
                    *child,
                    depth - 1,
                    visited,
                    max_nodes,
                    budget,
                )?);
            }
            object.insert("children".to_owned(), Value::Array(children));
        } else if !node.children.is_empty() {
            object.insert("truncated".to_owned(), Value::Bool(true));
        }
    }
    Ok(value)
}
