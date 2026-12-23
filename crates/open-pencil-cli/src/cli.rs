//! Command-line argument definitions.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

/// Headless OpenPencil command-line interface.
#[derive(Debug, Parser)]
#[command(
    name = "open-pencil",
    version,
    about = "Inspect, convert, render, and serve OpenPencil documents headlessly."
)]
pub struct Cli {
    /// Command to run.
    #[command(subcommand)]
    pub command: Command,
}

/// Supported CLI commands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Print the version.
    Version,
    /// Print version and protocol metadata.
    Info(InfoArgs),
    /// Print the layer tree of a document.
    Tree(TreeArgs),
    /// Print all properties of one node by identifier.
    Node(NodeArgs),
    /// Export a document in a supported format.
    Export(ExportArgs),
    /// Render a document page or node to PNG.
    Render(RenderArgs),
    /// Convert between supported document formats.
    Convert(ConvertArgs),
    /// List available headless tools.
    Tools(ToolsArgs),
    /// Invoke one registered headless tool with JSON arguments.
    Tool(ToolArgs),
    /// Search document nodes by name and/or kind.
    Find(FindArgs),
    /// List variable collections, modes, and variables with their values.
    Variables(VariablesArgs),
    /// Extract unique design tokens from a document.
    Tokens(TokensArgs),
    /// Run basic design checks and report issues.
    ///
    /// Exits 0 even when issues are found; argument and input errors exit with code 2.
    Lint(LintArgs),
    /// Query nodes with a minimal XPath-like expression.
    Query(QueryArgs),
    /// Show published components and external library references of a document.
    Libraries(LibrariesArgs),
    /// Analyze colors, typography, spacing, repeated patterns, and overlaps.
    Analyze(AnalyzeArgs),
    /// List projects and documents in the local library.
    Documents(DocumentsArgs),
    /// List recently opened designs in the local library.
    Recent(RecentArgs),
    /// Export or import portable library project bundles.
    Bundle(BundleArgs),
    /// Generate or clean up cached design thumbnails.
    Thumbnails(ThumbnailsArgs),
    /// Read and update local catalog settings.
    Settings(SettingsArgs),
    /// Run the stdio MCP server.
    Mcp(McpArgs),
    /// Control a running OpenPencil app over the loopback IPC transport.
    Remote(RemoteArgs),
    /// JavaScript eval is not implemented in the headless CLI.
    Eval(EvalArgs),
}

/// Arguments for `info`.
#[derive(Debug, Args)]
pub struct InfoArgs {
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

/// Arguments for `tree`.
#[derive(Debug, Args)]
pub struct TreeArgs {
    /// Input document path, or `-` for stdin.
    pub input: String,
    /// Page id, zero-based index, or exact name.
    #[arg(long)]
    pub page: Option<String>,
    /// Maximum child depth.
    #[arg(long)]
    pub depth: Option<usize>,
    /// Print the tree as JSON.
    #[arg(long)]
    pub json: bool,
}

/// Arguments for `node`.
#[derive(Debug, Args)]
pub struct NodeArgs {
    /// Input document path, or `-` for stdin.
    pub input: String,
    /// Node identifier (`n1(g1)`, `1:1`, or bare arena index).
    #[arg(long)]
    pub id: String,
    /// Print pretty JSON instead of the text summary.
    #[arg(long)]
    pub json: bool,
}

/// Output document formats for CLI export and conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum DocumentFormatArg {
    /// PNG raster image.
    Png,
    /// Figma design archive.
    Fig,
    /// `FigJam` board archive.
    Jam,
    /// Slides deck archive.
    Deck,
    /// SVG document.
    Svg,
    /// Adobe Photoshop document.
    Psd,
    /// Adobe Photoshop large document.
    Psb,
    /// PDF document.
    Pdf,
    /// `PowerPoint` presentation.
    Pptx,
    /// Lottie animation JSON.
    Lottie,
    /// dotLottie animation package (`.lottie`).
    #[value(name = "dotlottie", alias = "dot-lottie")]
    DotLottie,
    /// Design Markdown document.
    #[value(name = "md", alias = "markdown", alias = "design-md")]
    Markdown,
    /// W3C DTCG design tokens JSON.
    #[value(name = "dtcg", alias = "design-tokens")]
    Dtcg,
    /// Spec bundle ZIP archive.
    #[value(name = "spec-bundle", alias = "spec")]
    SpecBundle,
    /// Spec bundle JSON document.
    #[value(name = "spec-bundle-json")]
    SpecBundleJson,
    /// Standalone HTML document.
    Html,
    /// CSS stylesheet for class-based HTML.
    Css,
    /// HTML using Tailwind utility classes.
    Tailwind,
    /// JSX components with inline styles.
    Jsx,
    /// JSX components using Tailwind utility classes.
    #[value(name = "tailwind-jsx")]
    TailwindJsx,
}

/// Output formats for `export`.
pub type ExportFormatArg = DocumentFormatArg;

/// Arguments for `export`.
#[derive(Debug, Args)]
pub struct ExportArgs {
    /// Input document path, or `-` for stdin.
    pub input: String,
    /// Output format; inferred from the output extension when omitted.
    #[arg(long, value_enum)]
    pub format: Option<ExportFormatArg>,
    /// Output path, or `-` for stdout.
    #[arg(long, short)]
    pub output: String,
    /// Page id, zero-based index, or exact name for PNG, SVG, and PDF export.
    #[arg(long)]
    pub page: Option<String>,
    /// Comma-separated page ids, indices, or names for PDF export; mutually exclusive with --page.
    #[arg(long, value_delimiter = ',')]
    pub pages: Vec<String>,
    /// Device pixel scale for PNG export.
    #[arg(long, default_value_t = 1.0)]
    pub scale: f32,
    /// Node id whose bounds define the PNG viewport.
    #[arg(long)]
    pub node: Option<String>,
    /// PNG/SVG background color or `PDF` background fill (`#rrggbb`, `#rrggbbaa`, or `transparent`).
    #[arg(long)]
    pub background: Option<String>,
    /// Padding in logical pixels around the SVG viewport or PDF page bounds.
    #[arg(long, default_value_t = 0.0)]
    pub padding: f32,
    /// Compress PDF content streams with `FlateDecode`.
    #[arg(long)]
    pub compress: bool,
    /// Document title stored in the PDF info dictionary.
    #[arg(long)]
    pub title: Option<String>,
}

/// Arguments for `render`.
#[derive(Debug, Args)]
pub struct RenderArgs {
    /// Input document path, or `-` for stdin.
    pub input: String,
    /// Output PNG path, or `-` for stdout.
    #[arg(long, short)]
    pub output: String,
    /// Page id, zero-based index, or exact name.
    #[arg(long)]
    pub page: Option<String>,
    /// Device pixel scale.
    #[arg(long, default_value_t = 1.0)]
    pub scale: f32,
    /// Node id whose bounds define the viewport.
    #[arg(long)]
    pub node: Option<String>,
    /// Background color (`#rrggbb`, `#rrggbbaa`, or `transparent`).
    #[arg(long)]
    pub background: Option<String>,
}

/// Arguments for `convert`.
#[derive(Debug, Args)]
#[command(
    after_help = "Inputs: fig, jam, deck, svg, psd, psb, html, jsx, pen, sketch, drawio/dio, mermaid/mmd, markdown/design-md, spec-bundle (ZIP or JSON), lottie JSON, dotlottie (.lottie), and DTCG design tokens. PDF and PPTX are export-only. Outputs: fig, jam, deck, svg, psd, psb, html, css, tailwind, jsx, tailwind-jsx, png, pdf, pptx, lottie, dotlottie, md, dtcg, spec-bundle, spec-bundle-json."
)]
pub struct ConvertArgs {
    /// Input document path, or `-` for stdin.
    pub input: String,
    /// Output document path, or `-` for stdout.
    #[arg(long, short)]
    pub output: String,
    /// Output document format; inferred from the output extension when omitted.
    #[arg(long, value_enum)]
    pub format: Option<DocumentFormatArg>,
    /// Page id, zero-based index, or exact name for PNG, SVG, and PDF output.
    #[arg(long)]
    pub page: Option<String>,
    /// Comma-separated page ids, indices, or names for PDF output; mutually exclusive with --page.
    #[arg(long, value_delimiter = ',')]
    pub pages: Vec<String>,
    /// Device pixel scale for PNG output.
    #[arg(long, default_value_t = 1.0)]
    pub scale: f32,
    /// Node id whose bounds define the PNG viewport.
    #[arg(long)]
    pub node: Option<String>,
    /// PNG/SVG background color or `PDF` background fill (`#rrggbb`, `#rrggbbaa`, or `transparent`).
    #[arg(long)]
    pub background: Option<String>,
    /// Padding in logical pixels around the SVG viewport or PDF page bounds.
    #[arg(long, default_value_t = 0.0)]
    pub padding: f32,
    /// Compress PDF content streams with `FlateDecode`.
    #[arg(long)]
    pub compress: bool,
    /// Document title stored in the PDF info dictionary.
    #[arg(long)]
    pub title: Option<String>,
}

/// Arguments for `tools`.
#[derive(Debug, Args)]
pub struct ToolsArgs {
    /// Print tool definitions and schemas as JSON.
    #[arg(long)]
    pub json: bool,
}

/// Arguments for `tool`.
#[derive(Debug, Args)]
pub struct ToolArgs {
    /// Registered tool name.
    pub name: String,
    /// JSON object with tool arguments.
    #[arg(long, default_value = "{}")]
    pub args: String,
    /// Input document path, or `-` for stdin.
    #[arg(long)]
    pub input: Option<String>,
    /// Print compact JSON result.
    #[arg(long)]
    pub json: bool,
}

/// Arguments for `find`.
#[derive(Debug, Args)]
pub struct FindArgs {
    /// Case-insensitive name substring.
    pub query: String,
    /// Input document path, or `-` for stdin.
    #[arg(long)]
    pub input: Option<String>,
    /// Exact node kind filter.
    #[arg(long)]
    pub kind: Option<String>,
    /// Page id, zero-based index, or exact name.
    #[arg(long)]
    pub page: Option<String>,
    /// Maximum number of matches to return.
    #[arg(long)]
    pub limit: Option<usize>,
    /// Print the result as JSON.
    #[arg(long)]
    pub json: bool,
}

/// Arguments for `variables`.
#[derive(Debug, Args)]
pub struct VariablesArgs {
    /// Input document path, or `-` for stdin.
    pub input: String,
    /// Print structured JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

/// Arguments for `tokens`.
#[derive(Debug, Args)]
pub struct TokensArgs {
    /// Input document path, or `-` for stdin.
    pub input: String,
    /// Limit extraction to one page by id, zero-based index, or exact name.
    #[arg(long)]
    pub page: Option<String>,
    /// Print structured JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

/// Arguments for `lint`.
#[derive(Debug, Args)]
#[command(
    after_help = "Exit status is 0 even when issues are reported; argument and input errors exit with code 2."
)]
pub struct LintArgs {
    /// Input document path, or `-` for stdin.
    pub input: String,
    /// Limit checks to one page by id, zero-based index, or exact name.
    #[arg(long)]
    pub page: Option<String>,
    /// Maximum number of issues to return.
    #[arg(long)]
    pub limit: Option<usize>,
    /// Print structured JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

/// Arguments for `query`.
#[derive(Debug, Args)]
#[command(
    after_help = "Supported syntax: //KIND, //KIND[@name='value'], //KIND[@width>100], with / (direct child) and // (descendant) steps. Predicates support attributes name, kind, id, width, height, x, y, rotation with =, !=, <, <=, >, >= and multiple predicates."
)]
pub struct QueryArgs {
    /// Input document path, or `-` for stdin.
    pub input: String,
    /// XPath-like query expression.
    pub expression: String,
    /// Limit the query to one page by id, zero-based index, or exact name.
    #[arg(long)]
    pub page: Option<String>,
    /// Maximum number of matched nodes to return.
    #[arg(long)]
    pub limit: Option<usize>,
    /// Print structured JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

/// Arguments for `libraries`.
#[derive(Debug, Args)]
#[command(
    after_help = "Components, component sets, and instances are read from the document graph. External library references are derived from node plugin_data and source.raw keys containing \"library\" and from unresolved instances; full .fig enabledLibraries bindings are not stored in the Rust graph yet."
)]
pub struct LibrariesArgs {
    /// Input document path, or `-` for stdin.
    pub input: String,
    /// Print structured JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

/// Sections available to `analyze`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum AnalyzeWhat {
    /// All analysis sections.
    All,
    /// Solid fill, stroke, and shadow color usage with similar-color clusters.
    Colors,
    /// Text styles grouped by family, size, and weight.
    Typography,
    /// Auto-layout gaps and paddings checked against a grid.
    Spacing,
    /// Repeated layer structures by kind, size, and child signature.
    Clusters,
    /// Intersecting sibling bounding boxes.
    Overlaps,
}

/// Arguments for `analyze`.
#[derive(Debug, Args)]
#[command(
    after_help = "All lists are deterministically sorted. --limit caps the number of entries in each returned list; --threshold sets the RGB distance (0-441) for similar-color clusters; --grid sets the spacing grid used for on-grid checks."
)]
pub struct AnalyzeArgs {
    /// Input document path, or `-` for stdin.
    pub input: String,
    /// Limit analysis to one page by id, zero-based index, or exact name.
    #[arg(long)]
    pub page: Option<String>,
    /// Analysis section to compute.
    #[arg(long, value_enum, default_value = "all")]
    pub what: AnalyzeWhat,
    /// Maximum number of entries in each returned list.
    #[arg(long)]
    pub limit: Option<usize>,
    /// RGB distance threshold for clustering similar colors.
    #[arg(long, default_value_t = 15.0)]
    pub threshold: f32,
    /// Base grid size used for spacing on-grid checks.
    #[arg(long, default_value_t = 8.0)]
    pub grid: f32,
    /// Print structured JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

/// Arguments for `documents`.
#[derive(Debug, Args)]
pub struct DocumentsArgs {
    /// Library data directory; uses the platform default when omitted.
    #[arg(long)]
    pub data_dir: Option<PathBuf>,
    /// Limit results to a project by name or id.
    #[arg(long)]
    pub project: Option<String>,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

/// Arguments for `recent`.
#[derive(Debug, Args)]
pub struct RecentArgs {
    /// Library data directory; uses the platform default when omitted.
    #[arg(long)]
    pub data_dir: Option<PathBuf>,
    /// Maximum number of recent designs to list.
    #[arg(long, default_value_t = 20)]
    pub limit: usize,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

/// Arguments for `bundle`.
#[derive(Debug, Args)]
pub struct BundleArgs {
    /// Library data directory; uses the platform default when omitted.
    #[arg(long, global = true)]
    pub data_dir: Option<PathBuf>,
    /// Print JSON instead of text.
    #[arg(long, global = true)]
    pub json: bool,
    /// Bundle operation to run.
    #[command(subcommand)]
    pub action: BundleAction,
}

/// Operations for `bundle`.
#[derive(Debug, Subcommand)]
pub enum BundleAction {
    /// Export one project and its designs as a portable ZIP bundle.
    Export {
        /// Project name or id.
        project: String,
        /// Output bundle path, or `-` for stdout.
        #[arg(long, short)]
        output: String,
    },
    /// Import a project bundle and remap colliding identifiers.
    Import {
        /// Input bundle path, or `-` for stdin.
        input: String,
    },
}

/// Arguments for `thumbnails`.
#[derive(Debug, Args)]
pub struct ThumbnailsArgs {
    /// Library data directory; uses the platform default when omitted.
    #[arg(long, global = true)]
    pub data_dir: Option<PathBuf>,
    /// Print JSON instead of text.
    #[arg(long, global = true)]
    pub json: bool,
    /// Thumbnail operation to run.
    #[command(subcommand)]
    pub action: ThumbnailsAction,
}

/// Operations for `thumbnails`.
#[derive(Debug, Subcommand)]
pub enum ThumbnailsAction {
    /// Generate or regenerate thumbnails for saved designs.
    Generate {
        /// Limit generation to a project by name or id.
        #[arg(long)]
        project: Option<String>,
        /// Limit generation to one design by name or id.
        #[arg(long)]
        design: Option<String>,
        /// Maximum thumbnail width or height in pixels.
        #[arg(long, default_value_t = 256)]
        size: u32,
    },
    /// Remove temporary, orphaned, and oversized cached thumbnails.
    Cleanup {
        /// Maximum total thumbnail cache size in bytes.
        #[arg(long, default_value_t = 67_108_864)]
        max_bytes: u64,
    },
}

/// Arguments for `settings`.
#[derive(Debug, Args)]
pub struct SettingsArgs {
    /// Library data directory; uses the platform default when omitted.
    #[arg(long, global = true)]
    pub data_dir: Option<PathBuf>,
    /// Print JSON instead of text.
    #[arg(long, global = true)]
    pub json: bool,
    /// Optional setting operation; lists settings when omitted.
    #[command(subcommand)]
    pub action: Option<SettingsAction>,
}

/// Operations for `settings`.
#[derive(Debug, Subcommand)]
pub enum SettingsAction {
    /// Read one setting.
    Get {
        /// Setting key.
        key: String,
    },
    /// Validate and persist one setting.
    Set {
        /// Setting key.
        key: String,
        /// New setting value.
        value: String,
    },
}

/// Arguments for `mcp`.
#[derive(Debug, Args)]
pub struct McpArgs {
    /// Workspace root allowed for file tools.
    #[arg(long)]
    pub root: Option<PathBuf>,
    /// Optional document opened before serving.
    #[arg(long)]
    pub file: Option<PathBuf>,
    /// Maximum input message size in bytes.
    #[arg(long)]
    pub max_message_bytes: Option<usize>,
    /// Hide a tool from tools/list and reject calls to it; repeatable.
    #[arg(long = "disabled-tool")]
    pub disabled_tools: Vec<String>,
}

/// Arguments for `remote`.
#[derive(Debug, Args)]
#[command(
    after_help = "Address and token resolve in order from flags, OPEN_PENCIL_IPC_ADDR/OPEN_PENCIL_IPC_TOKEN, and the discovery file (OPEN_PENCIL_IPC_DISCOVERY or the system temp directory). Ping works without a token."
)]
pub struct RemoteArgs {
    /// IPC server address; overrides `OPEN_PENCIL_IPC_ADDR` and the discovery file.
    #[arg(long, global = true)]
    pub addr: Option<String>,
    /// IPC authentication token; overrides `OPEN_PENCIL_IPC_TOKEN` and the discovery file.
    #[arg(long, global = true)]
    pub token: Option<String>,
    /// Print the response result as JSON.
    #[arg(long, global = true)]
    pub json: bool,
    /// Remote operation to run.
    #[command(subcommand)]
    pub action: RemoteAction,
}

/// Operations accepted by `remote`.
#[derive(Debug, Subcommand)]
pub enum RemoteAction {
    /// Check that a running app answers.
    Ping,
    /// Show running app and open document metadata.
    Info,
    /// Show the live layer tree of a page.
    Tree {
        /// Page id, zero-based index, or exact name.
        #[arg(long)]
        page: Option<String>,
        /// Maximum child depth.
        #[arg(long)]
        depth: Option<usize>,
    },
    /// Show selected node ids.
    Selection,
    /// Replace the selection with explicit node ids.
    Select {
        /// Node identifiers to select.
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// Invoke one registered headless tool in the running app.
    Tool {
        /// Registered tool name.
        name: String,
        /// JSON object with tool arguments.
        #[arg(long, default_value = "{}")]
        args: String,
    },
    /// Undo the latest editor history step.
    Undo,
    /// Redo the latest undone history step.
    Redo,
    /// Save the open document.
    Save,
}

/// Arguments for `eval`.
#[derive(Debug, Args)]
pub struct EvalArgs {
    /// Code arguments are accepted only to explain that eval is disabled.
    #[arg(trailing_var_arg = true)]
    pub code: Vec<String>,
}
