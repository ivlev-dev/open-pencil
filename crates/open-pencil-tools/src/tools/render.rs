//! CPU PNG rendering and file export tools.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use open_pencil_graph::Color;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::policy::write_atomic;
use crate::registry::{
    FileAccess, ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args,
};
use crate::rendering::{RenderOptions, RenderedImage, render_document_png};
use crate::values::{format_node_id, parse_color, parse_node_id, resolve_page_arg};
use crate::{ToolContext, ToolError};

/// Arguments for `render_png`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenderPngArgs {
    /// Page id, index, or name; defaults to the current page.
    pub page: Option<String>,
    /// Optional node whose bounds define the viewport.
    pub node_id: Option<String>,
    /// Device pixel scale between 0.01 and 16; defaults to 1.
    pub scale: Option<f32>,
    /// Background color (`#rrggbb`, `#rrggbbaa`, or `transparent`).
    pub background: Option<String>,
}

/// Arguments for `export_png`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportPngArgs {
    /// Page id, index, or name; defaults to the current page.
    pub page: Option<String>,
    /// Optional node whose bounds define the viewport.
    pub node_id: Option<String>,
    /// Device pixel scale between 0.01 and 16; defaults to 1.
    pub scale: Option<f32>,
    /// Background color (`#rrggbb`, `#rrggbbaa`, or `transparent`).
    pub background: Option<String>,
    /// Output PNG path allowed by the path policy.
    pub output: String,
}

/// Descriptor for the `render_png` tool.
#[must_use]
pub fn render_png_tool() -> ToolDef {
    ToolDef {
        info: make_info::<RenderPngArgs>(
            "render_png",
            "Render a page or node to PNG and return image metadata with base64-encoded PNG data.",
            ToolCategory::Render,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "page": {"type": "string"},
                    "node": {"type": ["string", "null"]},
                    "width": {"type": "integer"},
                    "height": {"type": "integer"},
                    "scale": {"type": "number"},
                    "bytes": {"type": "integer"},
                    "bounds": {"type": "object"},
                    "image": {
                        "type": "object",
                        "properties": {
                            "mime_type": {"type": "string"},
                            "base64": {"type": "string"}
                        }
                    }
                }),
                &["page", "width", "height", "bytes", "image"],
            ),
        ),
        handler: render_png,
    }
}

/// Descriptor for the `export_png` tool.
#[must_use]
pub fn export_png_tool() -> ToolDef {
    ToolDef {
        info: make_info::<ExportPngArgs>(
            "export_png",
            "Render a page or node to PNG and write it to a path allowed by the path policy.",
            ToolCategory::Render,
            ToolPolicy::mutating().with_file_access(FileAccess::Write),
            output_object(
                json!({
                    "page": {"type": "string"},
                    "node": {"type": ["string", "null"]},
                    "path": {"type": "string"},
                    "width": {"type": "integer"},
                    "height": {"type": "integer"},
                    "scale": {"type": "number"},
                    "bytes": {"type": "integer"},
                    "bounds": {"type": "object"}
                }),
                &["page", "path", "width", "height", "bytes"],
            ),
        ),
        handler: export_png,
    }
}

fn render_png(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: RenderPngArgs = parse_args("render_png", arguments)?;
    let (rendered, page, node, scale) = render_from_args(
        context,
        args.page.as_deref(),
        args.node_id.as_deref(),
        args.scale,
        args.background.as_deref(),
    )?;
    context.check_budget()?;
    let base64 = STANDARD.encode(&rendered.png);
    let mut value = render_metadata_json(&rendered, page, node, scale);
    if let Some(object) = value.as_object_mut() {
        let mut image = serde_json::Map::with_capacity(2);
        image.insert(
            "mime_type".to_owned(),
            Value::String("image/png".to_owned()),
        );
        image.insert("base64".to_owned(), Value::String(base64));
        object.insert("image".to_owned(), Value::Object(image));
    }
    context.check_budget()?;
    Ok(value)
}

fn export_png(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: ExportPngArgs = parse_args("export_png", arguments)?;
    let (rendered, page, node, scale) = render_from_args(
        context,
        args.page.as_deref(),
        args.node_id.as_deref(),
        args.scale,
        args.background.as_deref(),
    )?;
    context.check_budget()?;
    let resolved = context.path_policy().resolve_write(&args.output)?;
    context.check_budget()?;
    write_atomic(&resolved, &rendered.png)?;
    context.check_budget()?;
    let mut value = render_metadata_json(&rendered, page, node, scale);
    if let Some(object) = value.as_object_mut() {
        object.insert(
            "path".to_owned(),
            Value::String(resolved.display().to_string()),
        );
    }
    Ok(value)
}

fn render_from_args(
    context: &ToolContext,
    page_arg: Option<&str>,
    node_arg: Option<&str>,
    scale: Option<f32>,
    background: Option<&str>,
) -> Result<
    (
        RenderedImage,
        open_pencil_graph::NodeId,
        Option<open_pencil_graph::NodeId>,
        f32,
    ),
    ToolError,
> {
    context.check_budget()?;
    let document = context.document();
    let page = resolve_page_arg(document, context.current_page(), page_arg)?;
    let node = match node_arg {
        Some(raw) => Some(parse_node_id(document, raw)?),
        None => None,
    };
    let scale = scale.unwrap_or(1.0);
    let background = match background {
        Some(text) => parse_color(text)?,
        None => Color::TRANSPARENT,
    };
    let options = RenderOptions {
        page,
        node,
        scale,
        background,
        max_pixels: context.limits().max_render_pixels,
    };
    context.charge_operation()?;
    let rendered = render_document_png(document, &options)?;
    context.check_budget()?;
    Ok((rendered, page, node, scale))
}

fn render_metadata_json(
    rendered: &RenderedImage,
    page: open_pencil_graph::NodeId,
    node: Option<open_pencil_graph::NodeId>,
    scale: f32,
) -> Value {
    json!({
        "page": format_node_id(page),
        "node": node.map(format_node_id),
        "width": rendered.image.width(),
        "height": rendered.image.height(),
        "scale": scale,
        "bytes": rendered.png.len(),
        "bounds": {
            "x": rendered.bounds.x,
            "y": rendered.bounds.y,
            "width": rendered.bounds.width,
            "height": rendered.bounds.height,
        },
    })
}
