//! Command implementations.

use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use open_pencil_graph::{Color, Document};
use open_pencil_io::{
    DocumentFormat, IoError, IoRegistry, PsdExportOptions, SvgExportOptions, SvgPageSelector,
    export_psd_with_limits, export_svg_with_limits,
};
use open_pencil_mcp::{McpConfig, McpServer};
use open_pencil_tools::{
    DEFAULT_MAX_RENDER_PIXELS, RenderOptions, ToolContext, ToolRegistry, parse_color,
    parse_node_id, render_document_png, resolve_page_arg, write_atomic,
};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::cli::{
    ConvertArgs, DocumentFormatArg, EvalArgs, ExportArgs, ExportFormatArg, InfoArgs, McpArgs,
    RenderArgs, ToolsArgs, TreeArgs,
};
use crate::error::CliError;

/// Runs `version`.
pub fn version() -> Result<(), CliError> {
    print_line(&format!("open-pencil {}", env!("CARGO_PKG_VERSION")))
}

/// Runs `info`.
pub fn info(args: &InfoArgs) -> Result<(), CliError> {
    let info = json!({
        "name": "open-pencil",
        "version": env!("CARGO_PKG_VERSION"),
        "protocol_version": open_pencil_protocol::PROTOCOL_VERSION,
        "mcp_protocol_version": open_pencil_protocol::MCP_PROTOCOL_VERSION,
        "document_formats": ["fig", "jam", "deck", "svg", "psd", "psb"],
        "vector_format": "svg",
        "raster_format": "png",
    });
    if args.json {
        let stdout = std::io::stdout();
        let mut out = BufWriter::new(stdout.lock());
        write_json_pretty(&mut out, &info)?;
        out.flush()
            .map_err(|error| CliError::io("flush stdout", &error))
    } else {
        let stdout = std::io::stdout();
        let mut out = BufWriter::new(stdout.lock());
        writeln!(out, "open-pencil {}", env!("CARGO_PKG_VERSION"))
            .map_err(|error| CliError::io("write stdout", &error))?;
        writeln!(
            out,
            "protocol_version: {}",
            open_pencil_protocol::PROTOCOL_VERSION
        )
        .map_err(|error| CliError::io("write stdout", &error))?;
        writeln!(
            out,
            "mcp_protocol_version: {}",
            open_pencil_protocol::MCP_PROTOCOL_VERSION
        )
        .map_err(|error| CliError::io("write stdout", &error))?;
        out.flush()
            .map_err(|error| CliError::io("flush stdout", &error))
    }
}

/// Runs `tree`.
pub fn tree(args: &TreeArgs) -> Result<(), CliError> {
    let registry = IoRegistry::new();
    let document = read_document_input(&args.input, &registry)?;
    let mut context = ToolContext::from_document(document)?;
    let registry = ToolRegistry::builtin();
    let mut tool_args = Map::new();
    if let Some(page) = &args.page {
        tool_args.insert("page".to_owned(), Value::String(page.clone()));
    }
    if let Some(depth) = args.depth {
        tool_args.insert("depth".to_owned(), Value::from(depth));
    }
    let result = registry.execute(&mut context, "get_tree", Value::Object(tool_args))?;
    drop(context);
    let stdout = std::io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    if args.json {
        write_json_pretty(&mut out, &result)?;
    } else if let Some(tree) = result.get("tree") {
        write_tree(&mut out, tree, 0)?;
    }
    out.flush()
        .map_err(|error| CliError::io("flush stdout", &error))
}

fn write_tree<W: Write>(out: &mut W, value: &Value, depth: usize) -> Result<(), CliError> {
    if depth > 256 {
        return Err(CliError::Message(
            "tree output exceeds the display depth limit".to_owned(),
        ));
    }
    let name = value.get("name").and_then(Value::as_str).unwrap_or("?");
    let kind = value.get("kind").and_then(Value::as_str).unwrap_or("?");
    let id = value.get("id").and_then(Value::as_str).unwrap_or("?");
    write_indent(out, depth)?;
    writeln!(out, "{name} [{kind}] {id}").map_err(|error| CliError::io("write stdout", &error))?;
    if let Some(children) = value.get("children").and_then(Value::as_array) {
        for child in children {
            write_tree(out, child, depth.saturating_add(1))?;
        }
    }
    Ok(())
}

fn write_indent<W: Write>(out: &mut W, depth: usize) -> Result<(), CliError> {
    const INDENT: &[u8] = b"                                                                ";
    let mut remaining = depth;
    while remaining > 0 {
        let levels = remaining.min(INDENT.len() / 2);
        out.write_all(&INDENT[..levels * 2])
            .map_err(|error| CliError::io("write stdout", &error))?;
        remaining -= levels;
    }
    Ok(())
}

fn write_json_pretty<W: Write, T: Serialize>(out: &mut W, value: &T) -> Result<(), CliError> {
    serde_json::to_writer_pretty(&mut *out, value).map_err(|error| {
        if error.is_io() {
            CliError::Io {
                operation: "write stdout",
                message: error.to_string(),
            }
        } else {
            CliError::Serialization(error.to_string())
        }
    })?;
    out.write_all(b"\n")
        .map_err(|error| CliError::io("write stdout", &error))
}

/// Runs `export`.
pub fn export(args: &ExportArgs) -> Result<(), CliError> {
    let format = match args.format {
        Some(format) => format,
        None => infer_export_format(&args.output)?,
    };
    match format {
        ExportFormatArg::Png => render_to_png(
            &args.input,
            &args.output,
            args.page.as_deref(),
            args.node.as_deref(),
            args.scale,
            args.background.as_deref(),
        ),
        ExportFormatArg::Fig => export_document(&args.input, &args.output, DocumentFormat::Fig),
        ExportFormatArg::Jam => export_document(&args.input, &args.output, DocumentFormat::Jam),
        ExportFormatArg::Deck => export_document(&args.input, &args.output, DocumentFormat::Deck),
        ExportFormatArg::Svg => export_svg_document(
            &args.input,
            &args.output,
            args.page.as_deref(),
            args.padding,
            args.background.as_deref(),
        ),
        ExportFormatArg::Psd => export_document(&args.input, &args.output, DocumentFormat::Psd),
        ExportFormatArg::Psb => export_psb_document(&args.input, &args.output),
    }
}

/// Runs `render`.
pub fn render(args: &RenderArgs) -> Result<(), CliError> {
    render_to_png(
        &args.input,
        &args.output,
        args.page.as_deref(),
        args.node.as_deref(),
        args.scale,
        args.background.as_deref(),
    )
}

fn render_to_png(
    input: &str,
    output: &str,
    page_spec: Option<&str>,
    node_spec: Option<&str>,
    scale: f32,
    background: Option<&str>,
) -> Result<(), CliError> {
    let registry = IoRegistry::new();
    let document = read_document_input(input, &registry)?;
    let page = resolve_page_arg(&document, document.default_page(), page_spec)?;
    let node = match node_spec {
        Some(raw) => Some(parse_node_id(&document, raw)?),
        None => None,
    };
    let background = match background {
        Some(text) => parse_color(text)?,
        None => Color::TRANSPARENT,
    };
    let options = RenderOptions {
        page,
        node,
        scale,
        background,
        max_pixels: DEFAULT_MAX_RENDER_PIXELS,
    };
    let rendered = render_document_png(&document, &options)?;
    drop(document);
    let png = rendered.png;
    drop(rendered.image);
    write_output_bytes(output, &png)
}

fn export_document(input: &str, output: &str, format: DocumentFormat) -> Result<(), CliError> {
    let registry = IoRegistry::new();
    let document = read_document_input(input, &registry)?;
    let bytes = registry.write_document_as(&document, format)?;
    drop(document);
    write_output_bytes(output, &bytes)
}

fn export_psb_document(input: &str, output: &str) -> Result<(), CliError> {
    let registry = IoRegistry::new();
    let document = read_document_input(input, &registry)?;
    let options = PsdExportOptions {
        psb: true,
        ..PsdExportOptions::default()
    };
    let bytes = export_psd_with_limits(&document, &options, registry.limits())?;
    drop(document);
    write_output_bytes(output, &bytes)
}

fn export_svg_document(
    input: &str,
    output: &str,
    page_spec: Option<&str>,
    padding: f32,
    background: Option<&str>,
) -> Result<(), CliError> {
    let registry = IoRegistry::new();
    let document = read_document_input(input, &registry)?;
    let page = match page_spec {
        Some(raw) => Some(SvgPageSelector::Id(resolve_page_arg(
            &document,
            document.default_page(),
            Some(raw),
        )?)),
        None => None,
    };
    let background = match background {
        Some(text) => Some(parse_color(text)?),
        None => None,
    };
    let options = SvgExportOptions {
        page,
        bounds: None,
        padding,
        background,
    };
    let markup = export_svg_with_limits(&document, &options, registry.limits())?;
    drop(document);
    write_output_bytes(output, markup.as_bytes())
}

/// Runs `convert`.
pub fn convert(args: &ConvertArgs) -> Result<(), CliError> {
    let psb = matches!(args.format, Some(DocumentFormatArg::Psb))
        || (args.format.is_none()
            && Path::new(&args.output)
                .extension()
                .and_then(|value| value.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("psb")));
    if psb {
        return export_psb_document(&args.input, &args.output);
    }
    let format = match args.format {
        Some(format) => format.to_document_format(),
        None => infer_document_format(&args.output)?,
    };
    let registry = IoRegistry::new();
    let document = read_document_input(&args.input, &registry)?;
    let bytes = registry.write_document_as(&document, format)?;
    drop(document);
    write_output_bytes(&args.output, &bytes)
}

#[derive(Serialize)]
struct ToolsOutput<'a> {
    count: usize,
    tools: Vec<ToolOutput<'a>>,
}

#[derive(Serialize)]
struct ToolOutput<'a> {
    category: &'static str,
    description: &'static str,
    input_schema: &'a Value,
    name: &'static str,
    output_schema: &'a Value,
    policy: ToolPolicyOutput,
}

#[derive(Serialize)]
struct ToolPolicyOutput {
    access: &'static str,
    file_access: &'static str,
    network: bool,
}

/// Runs `tools`.
pub fn tools(args: &ToolsArgs) -> Result<(), CliError> {
    let registry = ToolRegistry::builtin();
    let stdout = std::io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    if args.json {
        let tools: Vec<ToolOutput<'_>> = registry
            .tools()
            .iter()
            .map(|def| {
                let info = &def.info;
                ToolOutput {
                    category: info.category.as_str(),
                    description: info.description,
                    input_schema: &info.input_schema,
                    name: info.name,
                    output_schema: &info.output_schema,
                    policy: ToolPolicyOutput {
                        access: info.policy.access.as_str(),
                        file_access: info.policy.file_access.as_str(),
                        network: info.policy.network,
                    },
                }
            })
            .collect();
        let payload = ToolsOutput {
            count: tools.len(),
            tools,
        };
        write_json_pretty(&mut out, &payload)?;
    } else {
        for def in registry.tools() {
            let info = &def.info;
            writeln!(
                out,
                "{}\t{}\t{}\t{}",
                info.name,
                info.policy.access.as_str(),
                info.category.as_str(),
                info.description
            )
            .map_err(|error| CliError::io("write stdout", &error))?;
        }
    }
    out.flush()
        .map_err(|error| CliError::io("flush stdout", &error))
}

/// Runs `mcp`.
pub fn mcp(args: &McpArgs) -> Result<(), CliError> {
    let mut config = McpConfig::new();
    if let Some(root) = &args.root {
        config = config.with_root(root);
    }
    if let Some(file) = &args.file {
        let canonical = std::fs::canonicalize(file)
            .map_err(|error| CliError::io("resolve document path", &error))?;
        if args.root.is_none() {
            let parent = canonical
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."));
            config = config.with_root(parent);
        }
        config = config.with_document(canonical);
    }
    if let Some(limit) = args.max_message_bytes {
        config = config.with_max_message_bytes(limit);
    }
    for tool in &args.disabled_tools {
        config = config.without_tool(tool.clone());
    }
    let mut server = McpServer::new(config)?;
    server.serve_stdio()?;
    Ok(())
}

/// Runs `eval`; deliberately disabled.
pub fn eval(_args: &EvalArgs) -> Result<(), CliError> {
    Err(CliError::Usage(String::from(
        "eval is not available: arbitrary JavaScript execution is disabled in the headless CLI.",
    )))
}

impl DocumentFormatArg {
    fn to_document_format(self) -> DocumentFormat {
        match self {
            Self::Fig => DocumentFormat::Fig,
            Self::Jam => DocumentFormat::Jam,
            Self::Deck => DocumentFormat::Deck,
            Self::Svg => DocumentFormat::Svg,
            Self::Psd | Self::Psb => DocumentFormat::Psd,
        }
    }
}

fn infer_export_format(output: &str) -> Result<ExportFormatArg, CliError> {
    if output == "-" {
        return Err(CliError::Usage(String::from(
            "--format is required when writing to stdout ('-').",
        )));
    }
    let extension = Path::new(output)
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("png") => Ok(ExportFormatArg::Png),
        Some("fig") => Ok(ExportFormatArg::Fig),
        Some("jam") => Ok(ExportFormatArg::Jam),
        Some("deck") => Ok(ExportFormatArg::Deck),
        Some("svg") => Ok(ExportFormatArg::Svg),
        Some("psd") => Ok(ExportFormatArg::Psd),
        Some("psb") => Ok(ExportFormatArg::Psb),
        _ => Err(CliError::Usage(format!(
            "cannot infer export format from output path: {output}; pass --format"
        ))),
    }
}

fn infer_document_format(output: &str) -> Result<DocumentFormat, CliError> {
    if output == "-" {
        return Err(CliError::Usage(String::from(
            "--format is required when writing to stdout ('-').",
        )));
    }
    match DocumentFormat::from_path(output) {
        Some(format) if format.is_supported() => Ok(format),
        _ => Err(CliError::Usage(format!(
            "cannot infer document format from output path: {output}; pass --format"
        ))),
    }
}

fn read_document_input(input: &str, registry: &IoRegistry) -> Result<Document, CliError> {
    let limit = registry.limits().max_input_bytes;
    let read_limit = limit.saturating_add(1);
    let bytes = if input == "-" {
        let stdin = std::io::stdin();
        let reader = stdin.lock();
        let capacity = usize::try_from(read_limit).unwrap_or(0).min(64 * 1024);
        let mut bytes = Vec::with_capacity(capacity);
        reader
            .take(read_limit)
            .read_to_end(&mut bytes)
            .map_err(IoError::Io)?;
        bytes
    } else {
        let file = File::open(input).map_err(|error| CliError::io("open input", &error))?;
        let metadata = file
            .metadata()
            .map_err(|error| CliError::io("open input", &error))?;
        let expected = metadata.len();
        if metadata.is_file() && expected > limit {
            return Err(IoError::InputTooLarge {
                actual: expected,
                limit,
            }
            .into());
        }
        let capacity = usize::try_from(expected.min(limit)).unwrap_or(0);
        let mut bytes = Vec::with_capacity(capacity);
        let mut limited = file.take(read_limit);
        limited.read_to_end(&mut bytes).map_err(IoError::Io)?;
        bytes
    };
    finish_document_input(registry, &bytes)
}

fn finish_document_input(registry: &IoRegistry, bytes: &[u8]) -> Result<Document, CliError> {
    let limit = registry.limits().max_input_bytes;
    let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual > limit {
        return Err(IoError::InputTooLarge { actual, limit }.into());
    }
    if bytes.is_empty() {
        return Err(IoError::EmptyInput.into());
    }
    registry.read_document(bytes).map_err(CliError::from)
}

fn write_output_bytes(output: &str, bytes: &[u8]) -> Result<(), CliError> {
    if output == "-" {
        let stdout = std::io::stdout();
        let mut out = stdout.lock();
        out.write_all(bytes)
            .map_err(|error| CliError::io("write stdout", &error))?;
        out.flush()
            .map_err(|error| CliError::io("flush stdout", &error))
    } else {
        write_atomic(Path::new(output), bytes).map_err(CliError::from)
    }
}

fn print_line(text: &str) -> Result<(), CliError> {
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    writeln!(out, "{text}").map_err(|error| CliError::io("write stdout", &error))
}
