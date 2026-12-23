//! Command implementations.

use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};

use open_pencil_graph::{Color, DataValue, Document, DocumentKind, NodeId, NodeKind};
use open_pencil_io::{
    DocumentFormat, IoError, IoLimits, IoRegistry, PdfExportOptions, PdfPageSelector,
    SPEC_BUNDLE_FORMAT, SvgExportOptions, SvgPageSelector, export_css, export_jsx, export_pdf,
    export_spec_bundle, export_spec_bundle_json, export_svg_with_limits, export_tailwind,
    export_tailwind_jsx, read_document_with_format_and_limits, read_spec_bundle_archive,
    spec_bundle_to_document_with_limits,
};
use open_pencil_mcp::{McpConfig, McpServer};
use open_pencil_tools::{
    DEFAULT_MAX_RENDER_PIXELS, RenderOptions, ToolContext, ToolRegistry, parse_color,
    parse_node_id, parse_page_ref, render_document_png, resolve_page_arg, write_atomic,
};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::cli::{
    ConvertArgs, DocumentFormatArg, EvalArgs, ExportArgs, FindArgs, InfoArgs, McpArgs, NodeArgs,
    RenderArgs, ToolArgs, ToolsArgs, TreeArgs,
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
        "document_formats": [
            "fig", "jam", "deck", "svg", "html", "jsx", "pen", "sketch", "drawio", "mermaid",
            "markdown", "design-tokens", "lottie", "dotlottie", "spec-bundle",
            "pdf", "pptx"
        ],
        "vector_format": "svg",
        "raster_format": "png",
    });
    if args.json {
        print_line(
            &serde_json::to_string_pretty(&info)
                .map_err(|error| CliError::Serialization(error.to_string()))?,
        )
    } else {
        let stdout = std::io::stdout();
        let mut out = stdout.lock();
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
        Ok(())
    }
}

/// Runs `tree`.
pub fn tree(args: &TreeArgs) -> Result<(), CliError> {
    let document = read_document_input(&args.input)?;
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
    if args.json {
        print_line(
            &serde_json::to_string_pretty(&result)
                .map_err(|error| CliError::Serialization(error.to_string()))?,
        )
    } else {
        let stdout = std::io::stdout();
        let mut out = stdout.lock();
        if let Some(tree) = result.get("tree") {
            write_tree(&mut out, tree, 0)?;
        }
        Ok(())
    }
}

/// Runs `node`.
pub fn node(args: &NodeArgs) -> Result<(), CliError> {
    let document = read_document_input(&args.input)?;
    let mut context = ToolContext::from_document(document)?;
    let registry = ToolRegistry::builtin();
    let result = registry
        .execute(&mut context, "get_node", json!({"id": args.id}))
        .map_err(|error| match error {
            open_pencil_tools::ToolError::NodeNotFound(_)
            | open_pencil_tools::ToolError::InvalidInput(_)
            | open_pencil_tools::ToolError::InvalidArguments { .. } => {
                CliError::Input(error.to_string())
            }
            other => CliError::Tool(other),
        })?;
    if args.json {
        print_line(
            &serde_json::to_string_pretty(&result)
                .map_err(|error| CliError::Serialization(error.to_string()))?,
        )
    } else {
        let name = result["name"].as_str().unwrap_or("?");
        let kind = result["kind"].as_str().unwrap_or("?");
        let id = result["id"].as_str().unwrap_or("?");
        let transform = &result["transform"];
        let x = transform["x"].as_f64().unwrap_or(0.0);
        let y = transform["y"].as_f64().unwrap_or(0.0);
        let width = transform["width"].as_f64().unwrap_or(0.0);
        let height = transform["height"].as_f64().unwrap_or(0.0);
        print_line(&format!(
            "{name} [{kind}] {id} ({x}, {y}, {width}x{height})"
        ))
    }
}

pub(crate) fn write_tree<W: Write>(
    out: &mut W,
    value: &Value,
    depth: usize,
) -> Result<(), CliError> {
    if depth > 256 {
        return Err(CliError::Message(
            "tree output exceeds the display depth limit".to_owned(),
        ));
    }
    let name = value.get("name").and_then(Value::as_str).unwrap_or("?");
    let kind = value.get("kind").and_then(Value::as_str).unwrap_or("?");
    let id = value.get("id").and_then(Value::as_str).unwrap_or("?");
    let indent = "  ".repeat(depth);
    writeln!(out, "{indent}{name} [{kind}] {id}")
        .map_err(|error| CliError::io("write stdout", &error))?;
    if let Some(children) = value.get("children").and_then(Value::as_array) {
        for child in children {
            write_tree(out, child, depth.saturating_add(1))?;
        }
    }
    Ok(())
}

/// Runs `export`.
pub fn export(args: &ExportArgs) -> Result<(), CliError> {
    let format = match args.format {
        Some(format) => format.to_output_format(),
        None => infer_output_format(&args.output)?,
    };
    let options = WriteOptions {
        page: args.page.as_deref(),
        pages: &args.pages,
        scale: args.scale,
        node: args.node.as_deref(),
        background: args.background.as_deref(),
        padding: args.padding,
        compress: args.compress,
        title: args.title.as_deref(),
    };
    validate_write_options(format, &options)?;
    let document = read_input_document(&args.input)?;
    write_formatted(&document, &args.output, format, &options)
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
    let document = read_document_input(input)?;
    let png = render_png_bytes(&document, page_spec, node_spec, scale, background)?;
    write_output_bytes(output, &png)
}

fn render_png_bytes(
    document: &Document,
    page_spec: Option<&str>,
    node_spec: Option<&str>,
    scale: f32,
    background: Option<&str>,
) -> Result<Vec<u8>, CliError> {
    let page = resolve_page_arg(document, document.default_page(), page_spec)?;
    let node = match node_spec {
        Some(raw) => Some(parse_node_id(document, raw)?),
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
    let rendered = render_document_png(document, &options)?;
    Ok(rendered.png)
}

fn export_svg_bytes(
    document: &Document,
    page_spec: Option<&str>,
    padding: f32,
    background: Option<&str>,
) -> Result<Vec<u8>, CliError> {
    let page = match page_spec {
        Some(raw) => Some(SvgPageSelector::Id(resolve_page_arg(
            document,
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
    let markup = export_svg_with_limits(document, &options, &IoLimits::default())?;
    Ok(markup.into_bytes())
}

fn export_pdf_bytes(document: &Document, options: &WriteOptions<'_>) -> Result<Vec<u8>, CliError> {
    if options.page.is_some() && !options.pages.is_empty() {
        return Err(CliError::Usage(String::from(
            "--page and --pages cannot be used together",
        )));
    }
    let page = match options.page {
        Some(spec) => Some(PdfPageSelector::Id(resolve_page_arg(
            document,
            document.default_page(),
            Some(spec),
        )?)),
        None => None,
    };
    let pages = if options.pages.is_empty() {
        None
    } else {
        let mut selectors = Vec::with_capacity(options.pages.len());
        for spec in options.pages {
            let id = resolve_page_arg(document, document.default_page(), Some(spec.as_str()))?;
            selectors.push(PdfPageSelector::Id(id));
        }
        Some(selectors)
    };
    let background = match options.background {
        Some(text) => {
            let color = parse_color(text)?;
            if color.a == 0.0 { None } else { Some(color) }
        }
        None => None,
    };
    let pdf_options = PdfExportOptions {
        page,
        pages,
        bounds: None,
        padding: options.padding,
        background,
        title: options.title.map(str::to_owned),
        compress: options.compress,
    };
    Ok(export_pdf(document, &pdf_options)?)
}

/// Runs `convert`.
pub fn convert(args: &ConvertArgs) -> Result<(), CliError> {
    let format = match args.format {
        Some(format) => format.to_output_format(),
        None => infer_output_format(&args.output)?,
    };
    let options = WriteOptions {
        page: args.page.as_deref(),
        pages: &args.pages,
        scale: args.scale,
        node: args.node.as_deref(),
        background: args.background.as_deref(),
        padding: args.padding,
        compress: args.compress,
        title: args.title.as_deref(),
    };
    validate_write_options(format, &options)?;
    let document = read_input_document(&args.input)?;
    write_formatted(&document, &args.output, format, &options)
}

/// Runs `tools`.
pub fn tools(args: &ToolsArgs) -> Result<(), CliError> {
    let registry = ToolRegistry::builtin();
    if args.json {
        let tools: Vec<Value> = registry
            .definitions()
            .into_iter()
            .map(|info| {
                json!({
                    "name": info.name,
                    "description": info.description,
                    "category": info.category.as_str(),
                    "policy": {
                        "access": info.policy.access.as_str(),
                        "file_access": info.policy.file_access.as_str(),
                        "network": info.policy.network,
                    },
                    "input_schema": info.input_schema,
                    "output_schema": info.output_schema,
                })
            })
            .collect();
        let payload = json!({"count": tools.len(), "tools": tools});
        print_line(
            &serde_json::to_string_pretty(&payload)
                .map_err(|error| CliError::Serialization(error.to_string()))?,
        )
    } else {
        let stdout = std::io::stdout();
        let mut out = stdout.lock();
        for info in registry.definitions() {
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
        Ok(())
    }
}

/// Runs `tool`.
pub fn tool(args: &ToolArgs) -> Result<(), CliError> {
    let arguments: Value = serde_json::from_str(&args.args).map_err(|error| {
        CliError::rpc(
            open_pencil_protocol::PARSE_ERROR,
            format!("invalid JSON arguments: {error}"),
        )
    })?;
    let registry = ToolRegistry::builtin();
    if registry.get(&args.name).is_none() {
        let error = open_pencil_tools::ToolError::UnknownTool(args.name.clone());
        return Err(CliError::rpc(error.code(), error.to_string()));
    }
    let mut context = match &args.input {
        Some(input) => {
            let document = read_document_input(input)?;
            ToolContext::from_document(document)?
        }
        None => ToolContext::new(DocumentKind::Design),
    };
    let result = registry
        .execute(&mut context, &args.name, arguments)
        .map_err(|error| CliError::rpc(error.code(), error.to_string()))?;
    if args.json {
        print_line(
            &serde_json::to_string(&result)
                .map_err(|error| CliError::Serialization(error.to_string()))?,
        )
    } else {
        print_line(
            &serde_json::to_string_pretty(&result)
                .map_err(|error| CliError::Serialization(error.to_string()))?,
        )
    }
}

/// Runs `find`.
pub fn find(args: &FindArgs) -> Result<(), CliError> {
    if args.query.trim().is_empty() {
        return Err(CliError::rpc(
            open_pencil_protocol::INVALID_PARAMS,
            "query must not be empty",
        ));
    }
    let mut tool_args = Map::new();
    tool_args.insert("query".to_owned(), Value::String(args.query.clone()));
    if let Some(kind) = &args.kind {
        tool_args.insert("kind".to_owned(), Value::String(kind.clone()));
    }
    if let Some(page) = &args.page {
        tool_args.insert("page".to_owned(), Value::String(page.clone()));
    }
    if let Some(limit) = args.limit {
        tool_args.insert("limit".to_owned(), Value::from(limit));
    }
    let mut context = match &args.input {
        Some(input) => {
            let document = read_document_input(input)?;
            ToolContext::from_document(document)?
        }
        None => ToolContext::new(DocumentKind::Design),
    };
    let registry = ToolRegistry::builtin();
    let result = registry
        .execute(&mut context, "find_nodes", Value::Object(tool_args))
        .map_err(|error| CliError::rpc(error.code(), error.to_string()))?;
    if args.json {
        print_line(
            &serde_json::to_string_pretty(&result)
                .map_err(|error| CliError::Serialization(error.to_string()))?,
        )
    } else {
        let stdout = std::io::stdout();
        let mut out = stdout.lock();
        if let Some(matches) = result.get("matches").and_then(Value::as_array) {
            for item in matches {
                let name = item.get("name").and_then(Value::as_str).unwrap_or("?");
                let kind = item.get("kind").and_then(Value::as_str).unwrap_or("?");
                let id = item.get("id").and_then(Value::as_str).unwrap_or("?");
                writeln!(out, "{name} [{kind}] {id}")
                    .map_err(|error| CliError::io("write stdout", &error))?;
            }
        }
        Ok(())
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Png,
    Fig,
    Jam,
    Deck,
    Svg,
    Pdf,
    Pptx,
    Lottie,
    DotLottie,
    Markdown,
    Dtcg,
    SpecBundle,
    SpecBundleJson,
    Html,
    Css,
    Tailwind,
    Jsx,
    TailwindJsx,
}

impl DocumentFormatArg {
    const fn to_output_format(self) -> OutputFormat {
        match self {
            Self::Png => OutputFormat::Png,
            Self::Fig => OutputFormat::Fig,
            Self::Jam => OutputFormat::Jam,
            Self::Deck => OutputFormat::Deck,
            Self::Svg => OutputFormat::Svg,
            Self::Pdf => OutputFormat::Pdf,
            Self::Pptx => OutputFormat::Pptx,
            Self::Lottie => OutputFormat::Lottie,
            Self::DotLottie => OutputFormat::DotLottie,
            Self::Markdown => OutputFormat::Markdown,
            Self::Dtcg => OutputFormat::Dtcg,
            Self::SpecBundle => OutputFormat::SpecBundle,
            Self::SpecBundleJson => OutputFormat::SpecBundleJson,
            Self::Html => OutputFormat::Html,
            Self::Css => OutputFormat::Css,
            Self::Tailwind => OutputFormat::Tailwind,
            Self::Jsx => OutputFormat::Jsx,
            Self::TailwindJsx => OutputFormat::TailwindJsx,
        }
    }
}

struct WriteOptions<'a> {
    page: Option<&'a str>,
    pages: &'a [String],
    scale: f32,
    node: Option<&'a str>,
    background: Option<&'a str>,
    padding: f32,
    compress: bool,
    title: Option<&'a str>,
}

fn validate_write_options(
    format: OutputFormat,
    options: &WriteOptions<'_>,
) -> Result<(), CliError> {
    if !options.pages.is_empty() && format != OutputFormat::Pdf {
        return Err(CliError::Usage(String::from(
            "--pages is only supported for PDF output",
        )));
    }
    if (options.compress || options.title.is_some()) && format != OutputFormat::Pdf {
        return Err(CliError::Usage(String::from(
            "--compress and --title are only supported for PDF output",
        )));
    }
    if format == OutputFormat::Pdf && options.page.is_some() && !options.pages.is_empty() {
        return Err(CliError::Usage(String::from(
            "--page and --pages cannot be used together",
        )));
    }
    Ok(())
}

fn write_formatted(
    document: &Document,
    output: &str,
    format: OutputFormat,
    options: &WriteOptions<'_>,
) -> Result<(), CliError> {
    let registry = IoRegistry::new();
    let bytes = match format {
        OutputFormat::Png => render_png_bytes(
            document,
            options.page,
            options.node,
            options.scale,
            options.background,
        )?,
        OutputFormat::Svg => {
            export_svg_bytes(document, options.page, options.padding, options.background)?
        }
        OutputFormat::Pdf => export_pdf_bytes(document, options)?,
        OutputFormat::SpecBundle => export_spec_bundle(document)?,
        OutputFormat::SpecBundleJson => export_spec_bundle_json(document)?.into_bytes(),
        OutputFormat::Fig => write_fig_family(document, DocumentFormat::Fig)?,
        OutputFormat::Jam => write_fig_family(document, DocumentFormat::Jam)?,
        OutputFormat::Deck => write_fig_family(document, DocumentFormat::Deck)?,
        OutputFormat::Pptx => registry.write_document_as(document, DocumentFormat::Pptx)?,
        OutputFormat::Lottie => registry.write_document_as(document, DocumentFormat::Lottie)?,
        OutputFormat::DotLottie => {
            registry.write_document_as(document, DocumentFormat::DotLottie)?
        }
        OutputFormat::Markdown => registry.write_document_as(document, DocumentFormat::Markdown)?,
        OutputFormat::Dtcg => registry.write_document_as(document, DocumentFormat::DesignTokens)?,
        OutputFormat::Html => registry.write_document_as(document, DocumentFormat::Html)?,
        OutputFormat::Css => export_css(document)?.into_bytes(),
        OutputFormat::Tailwind => export_tailwind(document)?.into_bytes(),
        OutputFormat::Jsx => export_jsx(document)?.into_bytes(),
        OutputFormat::TailwindJsx => export_tailwind_jsx(document)?.into_bytes(),
    };
    write_output_bytes(output, &bytes)
}

fn write_fig_family(document: &Document, format: DocumentFormat) -> Result<Vec<u8>, CliError> {
    let registry = IoRegistry::new();
    let sanitized = sanitize_fig_plugin_data(document)?;
    let target = sanitized.as_ref().unwrap_or(document);
    Ok(registry.write_document_as(target, format)?)
}

fn sanitize_fig_plugin_data(document: &Document) -> Result<Option<Document>, CliError> {
    let mut sanitized: Option<Document> = None;
    for node in document.nodes() {
        let mut replacements = Vec::new();
        for (key, value) in &node.plugin_data {
            if matches!(value, DataValue::Array(_) | DataValue::Object(_)) {
                let text = serde_json::to_string(value)
                    .map_err(|error| CliError::Serialization(error.to_string()))?;
                replacements.push((key.clone(), DataValue::String(text)));
            }
        }
        if replacements.is_empty() {
            continue;
        }
        let target = sanitized.get_or_insert_with(|| document.clone());
        for (key, value) in replacements {
            target
                .set_plugin_value(node.id, key, value)
                .map_err(|error| CliError::IoFormat(IoError::Document(error)))?;
        }
    }
    Ok(sanitized)
}

fn infer_output_format(output: &str) -> Result<OutputFormat, CliError> {
    if output == "-" {
        return Err(CliError::Usage(String::from(
            "--format is required when writing to stdout ('-').",
        )));
    }
    let lower = output.to_ascii_lowercase();
    if lower.ends_with(".spec.json") {
        return Ok(OutputFormat::SpecBundleJson);
    }
    if lower.ends_with(".spec-bundle") || lower.ends_with(".spec-bundle.zip") {
        return Ok(OutputFormat::SpecBundle);
    }
    if lower.ends_with(".lottie.json") {
        return Ok(OutputFormat::Lottie);
    }
    if lower.ends_with(".dtcg.json") || lower.ends_with(".tokens.json") {
        return Ok(OutputFormat::Dtcg);
    }
    let extension = Path::new(output)
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("png") => Ok(OutputFormat::Png),
        Some("fig") => Ok(OutputFormat::Fig),
        Some("jam") => Ok(OutputFormat::Jam),
        Some("deck") => Ok(OutputFormat::Deck),
        Some("svg") => Ok(OutputFormat::Svg),
        Some("pdf") => Ok(OutputFormat::Pdf),
        Some("pptx") => Ok(OutputFormat::Pptx),
        Some("lottie") => Ok(OutputFormat::DotLottie),
        Some("md" | "markdown" | "design-md") => Ok(OutputFormat::Markdown),
        Some("design-tokens" | "dtcg") => Ok(OutputFormat::Dtcg),
        Some("spec-bundle") => Ok(OutputFormat::SpecBundle),
        Some("html" | "htm") => Ok(OutputFormat::Html),
        Some("css") => Ok(OutputFormat::Css),
        Some("jsx" | "tsx") => Ok(OutputFormat::Jsx),
        Some("json") => Err(CliError::Usage(format!(
            "cannot infer output format from .json output path: {output}; pass --format lottie, dtcg, or spec-bundle-json"
        ))),
        _ => Err(CliError::Usage(format!(
            "cannot infer export format from output path: {output}; pass --format"
        ))),
    }
}

enum InputKind {
    Document(DocumentFormat),
    SpecBundle,
}

fn classify_document_format(format: DocumentFormat) -> Result<InputKind, CliError> {
    match format {
        DocumentFormat::Pdf => Err(CliError::Usage(String::from(
            "cannot read PDF input: PDF is an export-only format",
        ))),
        DocumentFormat::Pptx => Err(CliError::Usage(String::from(
            "cannot read PPTX input: PPTX is an export-only format",
        ))),
        DocumentFormat::Unknown => Err(CliError::Usage(String::from(
            "could not determine input document format",
        ))),
        other if other.is_supported() => Ok(InputKind::Document(other)),
        other => Err(CliError::Usage(format!(
            "unsupported input format: {other}"
        ))),
    }
}

fn detect_json_input(bytes: &[u8]) -> Result<InputKind, CliError> {
    if let Ok(value) = serde_json::from_slice::<Value>(bytes)
        && value.get("format").and_then(Value::as_str) == Some(SPEC_BUNDLE_FORMAT)
    {
        return Ok(InputKind::SpecBundle);
    }
    let detected = DocumentFormat::detect(bytes);
    match detected {
        DocumentFormat::DesignTokens | DocumentFormat::Lottie | DocumentFormat::Pen => {
            Ok(InputKind::Document(detected))
        }
        _ => Err(CliError::Usage(String::from(
            "cannot determine JSON input format; expected Lottie animation, DTCG design tokens, or spec bundle JSON",
        ))),
    }
}

fn detect_bytes_input(bytes: &[u8]) -> Result<InputKind, CliError> {
    if bytes.is_empty() {
        return Err(CliError::IoFormat(IoError::EmptyInput));
    }
    if let Ok(value) = serde_json::from_slice::<Value>(bytes)
        && value.get("format").and_then(Value::as_str) == Some(SPEC_BUNDLE_FORMAT)
    {
        return Ok(InputKind::SpecBundle);
    }
    let detected = DocumentFormat::detect(bytes);
    match detected {
        DocumentFormat::Pdf => Err(CliError::Usage(String::from(
            "cannot read PDF input: PDF is an export-only format",
        ))),
        DocumentFormat::Pptx => Err(CliError::Usage(String::from(
            "cannot read PPTX input: PPTX is an export-only format",
        ))),
        DocumentFormat::Unknown => {
            if (bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06"))
                && read_spec_bundle_archive(bytes, &IoLimits::default()).is_ok()
            {
                return Ok(InputKind::SpecBundle);
            }
            if looks_like_markdown(bytes) {
                return Ok(InputKind::Document(DocumentFormat::Markdown));
            }
            Err(CliError::Usage(String::from(
                "could not determine input document format; pass a file with a recognized extension",
            )))
        }
        other => classify_document_format(other),
    }
}

fn looks_like_markdown(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let trimmed = text.trim_start();
    trimmed.starts_with('#') || trimmed.starts_with("---") || trimmed.starts_with("<!--")
}

fn detect_input_format(input: &str, bytes: &[u8]) -> Result<InputKind, CliError> {
    if input != "-" {
        let lower = input.to_ascii_lowercase();
        if lower.ends_with(".spec-bundle")
            || lower.ends_with(".spec-bundle.zip")
            || lower.ends_with(".spec.json")
        {
            return Ok(InputKind::SpecBundle);
        }
        if lower.ends_with(".lottie.json") {
            return Ok(InputKind::Document(DocumentFormat::Lottie));
        }
        if lower.ends_with(".dtcg.json") || lower.ends_with(".tokens.json") {
            return Ok(InputKind::Document(DocumentFormat::DesignTokens));
        }
        if let Some(format) = DocumentFormat::from_path(input) {
            return classify_document_format(format);
        }
        if lower.ends_with(".dtcg") {
            return Ok(InputKind::Document(DocumentFormat::DesignTokens));
        }
        if lower.ends_with(".json") {
            return detect_json_input(bytes);
        }
    }
    detect_bytes_input(bytes)
}

fn read_input_bytes(input: &str) -> Result<Vec<u8>, CliError> {
    let limits = IoLimits::default();
    let read_limit = limits.max_input_bytes.saturating_add(1);
    let mut bytes = Vec::new();
    if input == "-" {
        let stdin = std::io::stdin();
        let mut reader = stdin.lock().take(read_limit);
        reader
            .read_to_end(&mut bytes)
            .map_err(|error| CliError::io("read stdin", &error))?;
    } else {
        let file = File::open(input).map_err(|error| CliError::io("open input", &error))?;
        let mut reader = BufReader::new(file).take(read_limit);
        reader
            .read_to_end(&mut bytes)
            .map_err(|error| CliError::io("read input", &error))?;
    }
    if bytes.is_empty() {
        return Err(CliError::IoFormat(IoError::EmptyInput));
    }
    let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual > limits.max_input_bytes {
        return Err(CliError::IoFormat(IoError::InputTooLarge {
            actual,
            limit: limits.max_input_bytes,
        }));
    }
    Ok(bytes)
}

fn read_input_document(input: &str) -> Result<Document, CliError> {
    let bytes = read_input_bytes(input)?;
    let limits = IoLimits::default();
    match detect_input_format(input, &bytes)? {
        InputKind::SpecBundle => {
            let archive = read_spec_bundle_archive(&bytes, &limits)?;
            Ok(spec_bundle_to_document_with_limits(
                &archive.bundle,
                &limits,
            )?)
        }
        InputKind::Document(format) => Ok(read_document_with_format_and_limits(
            &bytes, format, &limits,
        )?),
    }
}

fn read_document_input(input: &str) -> Result<Document, CliError> {
    let registry = IoRegistry::new();
    if input == "-" {
        let stdin = std::io::stdin();
        let mut reader = stdin.lock();
        registry
            .read_reader(&mut reader, None)
            .map_err(CliError::from)
    } else {
        let file = File::open(input).map_err(|error| CliError::io("open input", &error))?;
        let mut reader = BufReader::new(file);
        registry
            .read_reader(&mut reader, None)
            .map_err(CliError::from)
    }
}

pub(crate) fn read_document_input_strict(input: &str) -> Result<Document, CliError> {
    read_document_input(input).map_err(|error| CliError::Input(error.to_string()))
}

pub(crate) fn resolve_page_filter(
    document: &Document,
    spec: Option<&str>,
) -> Result<Option<NodeId>, CliError> {
    spec.map(|raw| {
        parse_page_ref(document, raw).map_err(|error| CliError::Input(error.to_string()))
    })
    .transpose()
}

pub(crate) fn scope_node_ids(document: &Document, page: Option<NodeId>) -> Vec<NodeId> {
    let roots: Vec<NodeId> = match page {
        Some(page) => vec![page],
        None => document.pages().to_vec(),
    };
    let mut ids = Vec::new();
    for root in roots {
        ids.extend(document.subtree_preorder(root));
    }
    ids
}

pub(crate) const fn node_kind_name(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Canvas => "canvas",
        NodeKind::Frame => "frame",
        NodeKind::Group => "group",
        NodeKind::Section => "section",
        NodeKind::Rectangle => "rectangle",
        NodeKind::Ellipse => "ellipse",
        NodeKind::Line => "line",
        NodeKind::Polygon => "polygon",
        NodeKind::Star => "star",
        NodeKind::Vector => "vector",
        NodeKind::Text => "text",
        NodeKind::Component => "component",
        NodeKind::ComponentSet => "component_set",
        NodeKind::Instance => "instance",
        NodeKind::BooleanOperation => "boolean_operation",
        NodeKind::Connector => "connector",
        NodeKind::Sticky => "sticky",
        NodeKind::Slide => "slide",
        NodeKind::SlideRow => "slide_row",
        NodeKind::SlideGrid => "slide_grid",
        NodeKind::Spec => "spec",
        NodeKind::ShapeWithText => "shape_with_text",
    }
}

pub(crate) fn print_json<T: Serialize>(value: &T) -> Result<(), CliError> {
    let text = serde_json::to_string_pretty(value)
        .map_err(|error| CliError::Serialization(error.to_string()))?;
    print_line(&text)
}

pub(crate) fn write_output_bytes(output: &str, bytes: &[u8]) -> Result<(), CliError> {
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

pub(crate) fn print_line(text: &str) -> Result<(), CliError> {
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    writeln!(out, "{text}").map_err(|error| CliError::io("write stdout", &error))
}
