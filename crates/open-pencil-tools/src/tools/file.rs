//! Document archive import and export tools.

use open_pencil_io::{IoRegistry, PsdExportOptions, export_psd_with_limits};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::context::resolve_supported_format;
use crate::policy::write_atomic;
use crate::registry::{
    FileAccess, ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args,
};
use crate::{ToolContext, ToolError};

/// Arguments for `import_document`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportDocumentArgs {
    /// Input document path (`.fig`, `.jam`, `.deck`, `.svg`, or `.psd`).
    pub path: String,
}

/// Arguments for `export_document`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportDocumentArgs {
    /// Output document path.
    pub path: String,
    /// Optional explicit format (`fig`, `jam`, `deck`, `svg`, or `psd`); inferred from the path
    /// otherwise.
    pub format: Option<String>,
}

/// Descriptor for the `import_document` tool.
#[must_use]
pub fn import_document_tool() -> ToolDef {
    ToolDef {
        info: make_info::<ImportDocumentArgs>(
            "import_document",
            "Read a .fig/.jam/.deck/.svg/.psd document from an allowed path and replace the current document.",
            ToolCategory::File,
            ToolPolicy::mutating().with_file_access(FileAccess::Read),
            output_object(
                json!({
                    "path": {"type": "string"},
                    "name": {"type": "string"},
                    "kind": {"type": "string"},
                    "page_count": {"type": "integer"},
                    "node_count": {"type": "integer"}
                }),
                &["path", "name", "kind", "page_count", "node_count"],
            ),
        ),
        handler: import_document,
    }
}

fn import_document(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: ImportDocumentArgs = parse_args("import_document", arguments)?;
    context.check_budget()?;
    let path = context.open_document_path(&args.path)?;
    context.check_budget()?;
    let document = context.document();
    Ok(json!({
        "path": path.display().to_string(),
        "name": document.name(),
        "kind": document.kind(),
        "page_count": document.pages().len(),
        "node_count": document.node_count(),
    }))
}

/// Descriptor for the `export_document` tool.
#[must_use]
pub fn export_document_tool() -> ToolDef {
    ToolDef {
        info: make_info::<ExportDocumentArgs>(
            "export_document",
            "Serialize the current document as .fig/.jam/.deck/.svg/.psd and write it to an allowed path.",
            ToolCategory::File,
            ToolPolicy::mutating().with_file_access(FileAccess::Write),
            output_object(
                json!({
                    "path": {"type": "string"},
                    "format": {"type": "string"},
                    "kind": {"type": "string"},
                    "bytes": {"type": "integer"}
                }),
                &["path", "format", "kind", "bytes"],
            ),
        ),
        handler: export_document,
    }
}

fn export_document(context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: ExportDocumentArgs = parse_args("export_document", arguments)?;
    context.check_budget()?;
    let format = resolve_supported_format(args.format.as_deref(), &args.path)?;
    let resolved = context.path_policy().resolve_write(&args.path)?;
    let limits = context.limits().io_limits.clone();
    let max_output_bytes = limits.max_output_bytes;
    let psb = args
        .format
        .as_deref()
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("psb"))
        || path_ends_with_psb(&args.path);
    context.check_budget()?;
    let bytes = if format == open_pencil_io::DocumentFormat::Psd && psb {
        export_psd_with_limits(
            context.document(),
            &PsdExportOptions {
                psb: true,
                ..PsdExportOptions::default()
            },
            &limits,
        )?
    } else {
        let registry = IoRegistry::with_limits(limits);
        registry.write_document_as(context.document(), format)?
    };
    context.check_budget()?;
    let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual > max_output_bytes {
        return Err(ToolError::LimitExceeded(format!(
            "output is {actual} bytes, over the {max_output_bytes}-byte limit"
        )));
    }
    write_atomic(&resolved, &bytes)?;
    context.check_budget()?;
    let kind = match format.document_kind() {
        Some(kind) => json!(kind),
        None => json!(format.to_string()),
    };
    Ok(json!({
        "path": resolved.display().to_string(),
        "format": format.to_string(),
        "kind": kind,
        "bytes": bytes.len(),
    }))
}

fn path_ends_with_psb(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".psb")
}
