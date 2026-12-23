//! SVG export tool.

use open_pencil_io::{SvgExportOptions, SvgPageSelector, export_svg_with_limits};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::policy::write_atomic;
use crate::registry::{
    FileAccess, ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args,
};
use crate::values::{parse_color, resolve_page_arg};
use crate::{ToolContext, ToolError};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportSvgArgs {
    /// Page id, index, or name; defaults to the first page.
    pub page: Option<String>,
    /// Padding in logical pixels around computed content bounds; defaults to 0.
    pub padding: Option<f32>,
    /// Optional background color (`#rrggbb`, `#rrggbbaa`, or `transparent`).
    pub background: Option<String>,
    /// Output SVG path allowed by the path policy.
    pub output: String,
}

#[must_use]
pub fn export_svg_tool() -> ToolDef {
    ToolDef {
        info: make_info::<ExportSvgArgs>(
            "export_svg",
            "Export one page of the document as standalone SVG and write it to an allowed path.",
            ToolCategory::Render,
            ToolPolicy::mutating().with_file_access(FileAccess::Write),
            output_object(
                json!({
                    "page": {"type": "string"},
                    "path": {"type": "string"},
                    "bytes": {"type": "integer"}
                }),
                &["page", "path", "bytes"],
            ),
        ),
        handler: export_svg,
    }
}

fn export_svg(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: ExportSvgArgs = parse_args("export_svg", arguments)?;
    let resolved = context.path_policy().resolve_write(&args.output)?;
    let page = args
        .page
        .as_deref()
        .map(|raw| resolve_page_arg(context.document(), context.current_page(), Some(raw)))
        .transpose()?;
    let padding = args.padding.unwrap_or(0.0);
    if !padding.is_finite() || padding < 0.0 {
        return Err(ToolError::InvalidInput(
            "padding must be finite and non-negative".to_owned(),
        ));
    }
    let background = args.background.as_deref().map(parse_color).transpose()?;
    let options = SvgExportOptions {
        page: page.map(SvgPageSelector::from),
        bounds: None,
        padding,
        background,
    };
    let limits = context.limits().io_limits.clone();
    let max_output_bytes = limits.max_output_bytes;
    context.check_budget()?;
    context.charge_operation()?;
    let svg = export_svg_with_limits(context.document(), &options, &limits)?;
    context.check_budget()?;
    let bytes = svg.into_bytes();
    let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual > max_output_bytes {
        return Err(ToolError::LimitExceeded(format!(
            "output is {actual} bytes, over the {max_output_bytes}-byte limit"
        )));
    }
    context.check_budget()?;
    write_atomic(&resolved, &bytes)?;
    context.check_budget()?;
    let page_id = page.map_or_else(
        || {
            context
                .document()
                .pages()
                .first()
                .copied()
                .map(crate::format_node_id)
                .unwrap_or_default()
        },
        crate::format_node_id,
    );
    Ok(json!({
        "page": page_id,
        "path": resolved.display().to_string(),
        "bytes": bytes.len(),
    }))
}
