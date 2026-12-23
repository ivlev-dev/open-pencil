//! Viewport, current page, and page tree tools.

use open_pencil_graph::{Point, Size};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::registry::{ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args};
use crate::tools::meta::EmptyArgs;
use crate::tools::read::build_tree;
use crate::values::{format_node_id, node_summary, resolve_page_arg};
use crate::{ToolContext, ToolError};

fn viewport_json(context: &ToolContext) -> Value {
    let viewport = context.editor().viewport();
    json!({
        "pan_x": viewport.pan.x,
        "pan_y": viewport.pan.y,
        "zoom": viewport.zoom,
    })
}

#[must_use]
pub fn get_viewport_tool() -> ToolDef {
    ToolDef {
        info: make_info::<EmptyArgs>(
            "get_viewport",
            "Return the current viewport pan and zoom.",
            ToolCategory::Viewport,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "pan_x": {"type": "number"},
                    "pan_y": {"type": "number"},
                    "zoom": {"type": "number"}
                }),
                &["pan_x", "pan_y", "zoom"],
            ),
        ),
        handler: get_viewport,
    }
}

fn get_viewport(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let _: EmptyArgs = parse_args("get_viewport", arguments)?;
    Ok(viewport_json(context))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetViewportArgs {
    pub pan_x: Option<f32>,
    pub pan_y: Option<f32>,
    pub zoom: Option<f32>,
}

#[must_use]
pub fn set_viewport_tool() -> ToolDef {
    ToolDef {
        info: make_info::<SetViewportArgs>(
            "set_viewport",
            "Set viewport pan and/or zoom without recording document history.",
            ToolCategory::Viewport,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "pan_x": {"type": "number"},
                    "pan_y": {"type": "number"},
                    "zoom": {"type": "number"}
                }),
                &["pan_x", "pan_y", "zoom"],
            ),
        ),
        handler: set_viewport,
    }
}

fn set_viewport(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: SetViewportArgs = parse_args("set_viewport", arguments)?;
    if args.pan_x.is_none() && args.pan_y.is_none() && args.zoom.is_none() {
        return Err(ToolError::InvalidInput(
            "set_viewport requires pan_x, pan_y, or zoom".to_owned(),
        ));
    }
    let current = context.editor().viewport();
    let pan = Point::new(
        args.pan_x.unwrap_or(current.pan.x),
        args.pan_y.unwrap_or(current.pan.y),
    );
    let zoom = args.zoom.unwrap_or(current.zoom);
    if !pan.is_finite() {
        return Err(ToolError::InvalidInput(
            "viewport pan must be finite".to_owned(),
        ));
    }
    if !zoom.is_finite() || zoom <= 0.0 {
        return Err(ToolError::InvalidInput(
            "viewport zoom must be finite and positive".to_owned(),
        ));
    }
    context.apply_editor_state(|editor| editor.set_viewport(pan, zoom))?;
    Ok(viewport_json(context))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ZoomTargetArg {
    Page,
    Selection,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ZoomToFitArgs {
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub padding: Option<f32>,
    pub target: Option<ZoomTargetArg>,
}

#[must_use]
pub fn zoom_to_fit_tool() -> ToolDef {
    ToolDef {
        info: make_info::<ZoomToFitArgs>(
            "zoom_to_fit",
            "Fit the current page or selection into a viewport of the given size.",
            ToolCategory::Viewport,
            ToolPolicy::mutating(),
            output_object(
                json!({
                    "pan_x": {"type": "number"},
                    "pan_y": {"type": "number"},
                    "zoom": {"type": "number"}
                }),
                &["pan_x", "pan_y", "zoom"],
            ),
        ),
        handler: zoom_to_fit,
    }
}

fn zoom_to_fit(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: ZoomToFitArgs = parse_args("zoom_to_fit", arguments)?;
    if !args.viewport_width.is_finite()
        || !args.viewport_height.is_finite()
        || args.viewport_width <= 0.0
        || args.viewport_height <= 0.0
    {
        return Err(ToolError::InvalidInput(
            "viewport dimensions must be finite and positive".to_owned(),
        ));
    }
    let padding = args.padding.unwrap_or(0.0);
    if !padding.is_finite() || padding < 0.0 {
        return Err(ToolError::InvalidInput(
            "padding must be finite and non-negative".to_owned(),
        ));
    }
    let size = Size::new(args.viewport_width, args.viewport_height);
    let target = args.target.unwrap_or(ZoomTargetArg::Page);
    context.apply_editor_state(|editor| match target {
        ZoomTargetArg::Page => editor.fit_to_page(size, padding),
        ZoomTargetArg::Selection => editor.fit_to_selection(size, padding),
    })?;
    Ok(viewport_json(context))
}

#[must_use]
pub fn get_current_page_tool() -> ToolDef {
    ToolDef {
        info: make_info::<EmptyArgs>(
            "get_current_page",
            "Return the current page identifier, name, index, and child count.",
            ToolCategory::Document,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "id": {"type": ["string", "null"]},
                    "name": {"type": ["string", "null"]},
                    "index": {"type": ["integer", "null"]},
                    "child_count": {"type": "integer"},
                    "page_count": {"type": "integer"}
                }),
                &["id", "child_count", "page_count"],
            ),
        ),
        handler: get_current_page,
    }
}

fn get_current_page(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let _: EmptyArgs = parse_args("get_current_page", arguments)?;
    let document = context.document();
    let page = context.current_page();
    let index = page.and_then(|page| document.pages().iter().position(|id| *id == page));
    let node = page.and_then(|page| document.get(page));
    Ok(json!({
        "id": page.map(format_node_id),
        "name": node.map(|node| node.name.as_str()),
        "index": index,
        "child_count": node.map_or(0, |node| node.children.len()),
        "page_count": document.pages().len(),
    }))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetPageTreeArgs {
    pub page: Option<String>,
    pub depth: Option<usize>,
}

#[must_use]
pub fn get_page_tree_tool() -> ToolDef {
    ToolDef {
        info: make_info::<GetPageTreeArgs>(
            "get_page_tree",
            "Return a page root and its layer tree with bounded depth.",
            ToolCategory::Node,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "page": {"type": "string"},
                    "name": {"type": "string"},
                    "depth": {"type": "integer"},
                    "node_count": {"type": "integer"},
                    "tree": {"type": "object"}
                }),
                &["page", "name", "depth", "node_count", "tree"],
            ),
        ),
        handler: get_page_tree,
    }
}

fn get_page_tree(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: GetPageTreeArgs = parse_args("get_page_tree", arguments)?;
    let limits = context.limits().clone();
    let document = context.document();
    let page = resolve_page_arg(document, context.current_page(), args.page.as_deref())?;
    let name = document
        .get(page)
        .map_or_else(String::new, |node| node.name.to_string());
    let depth = args.depth.unwrap_or(16).min(limits.max_tree_depth);
    let mut visited = 0usize;
    let budget = context.budget();
    let tree = build_tree(
        document,
        page,
        depth,
        &mut visited,
        limits.max_tree_nodes,
        &budget,
    )?;
    Ok(json!({
        "page": format_node_id(page),
        "name": name,
        "depth": depth,
        "node_count": visited,
        "tree": tree,
    }))
}

#[must_use]
pub fn select_all_tool() -> ToolDef {
    ToolDef {
        info: make_info::<EmptyArgs>(
            "select_all",
            "Select every top-level node on the current page.",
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
        handler: select_all,
    }
}

fn select_all(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let _: EmptyArgs = parse_args("select_all", arguments)?;
    context.apply_editor_state(open_pencil_editor::Editor::select_all)?;
    let document = context.document();
    let ids: Vec<String> = context
        .selection()
        .iter()
        .map(|id| format_node_id(*id))
        .collect();
    let nodes: Vec<Value> = context
        .selection()
        .iter()
        .filter_map(|id| document.get(*id).map(node_summary))
        .collect();
    Ok(json!({"ids": ids, "nodes": nodes}))
}
