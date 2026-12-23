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
    /// Export a document as PNG, SVG, FIG, JAM, DECK, or PSD.
    Export(ExportArgs),
    /// Render a document page or node to PNG.
    Render(RenderArgs),
    /// Convert between FIG, JAM, DECK, SVG, and PSD documents.
    Convert(ConvertArgs),
    /// List available headless tools.
    Tools(ToolsArgs),
    /// Run the stdio MCP server.
    Mcp(McpArgs),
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

/// Document container formats for CLI export and conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum DocumentFormatArg {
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
}

/// Output formats for `export`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ExportFormatArg {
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
}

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
    /// Page id, zero-based index, or exact name for PNG and SVG export.
    #[arg(long)]
    pub page: Option<String>,
    /// Device pixel scale for PNG export.
    #[arg(long, default_value_t = 1.0)]
    pub scale: f32,
    /// Node id whose bounds define the PNG viewport.
    #[arg(long)]
    pub node: Option<String>,
    /// PNG background color or SVG background fill (`#rrggbb`, `#rrggbbaa`, or `transparent`).
    #[arg(long)]
    pub background: Option<String>,
    /// Padding in logical pixels around the SVG output bounds.
    #[arg(long, default_value_t = 0.0)]
    pub padding: f32,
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
pub struct ConvertArgs {
    /// Input document path, or `-` for stdin.
    pub input: String,
    /// Output document path, or `-` for stdout.
    #[arg(long, short)]
    pub output: String,
    /// Output document format; inferred from the output extension when omitted.
    #[arg(long, value_enum)]
    pub format: Option<DocumentFormatArg>,
}

/// Arguments for `tools`.
#[derive(Debug, Args)]
pub struct ToolsArgs {
    /// Print tool definitions and schemas as JSON.
    #[arg(long)]
    pub json: bool,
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

/// Arguments for `eval`.
#[derive(Debug, Args)]
pub struct EvalArgs {
    /// Code arguments are accepted only to explain that eval is disabled.
    #[arg(trailing_var_arg = true)]
    pub code: Vec<String>,
}
