//! Command-line interface library for the `open-pencil` binary.

#![forbid(unsafe_code)]

mod analysis;
mod cli;
mod commands;
mod error;
mod libraries;
mod library;
mod lint;
mod query;
mod remote;
mod tokens;
mod variables;

use std::ffi::OsString;
use std::io::Write;
use std::process::ExitCode;

use clap::Parser;

pub use cli::{
    AnalyzeArgs, AnalyzeWhat, BundleAction, BundleArgs, Cli, Command, ConvertArgs,
    DocumentFormatArg, DocumentsArgs, EvalArgs, ExportArgs, ExportFormatArg, FindArgs, InfoArgs,
    LibrariesArgs, LintArgs, McpArgs, NodeArgs, QueryArgs, RecentArgs, RemoteAction, RemoteArgs,
    RenderArgs, SettingsAction, SettingsArgs, ThumbnailsAction, ThumbnailsArgs, TokensArgs,
    ToolArgs, ToolsArgs, TreeArgs, VariablesArgs,
};
pub use error::CliError;

/// Runs the CLI with the process arguments.
#[must_use]
pub fn run() -> ExitCode {
    run_from(std::env::args_os())
}

/// Runs the CLI with explicit arguments and returns the process exit code.
#[must_use]
pub fn run_from<I, T>(args: I) -> ExitCode
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(error) => {
            let code = if error.use_stderr() { 2 } else { 0 };
            let print_result = error.print();
            if print_result.is_err() {
                let stderr = std::io::stderr();
                let mut out = stderr.lock();
                let _ = writeln!(out, "failed to write CLI help or error output");
            }
            return ExitCode::from(code);
        }
    };
    match execute(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let stderr = std::io::stderr();
            let mut out = stderr.lock();
            if matches!(error, CliError::Rpc(..)) {
                let _ = writeln!(out, "{error}");
            } else {
                let _ = writeln!(out, "error: {error}");
            }
            ExitCode::from(error.exit_code())
        }
    }
}

fn execute(cli: Cli) -> Result<(), CliError> {
    match cli.command {
        Command::Version => commands::version(),
        Command::Info(args) => commands::info(&args),
        Command::Tree(args) => commands::tree(&args),
        Command::Node(args) => commands::node(&args),
        Command::Export(args) => commands::export(&args),
        Command::Render(args) => commands::render(&args),
        Command::Convert(args) => commands::convert(&args),
        Command::Tools(args) => commands::tools(&args),
        Command::Tool(args) => commands::tool(&args),
        Command::Find(args) => commands::find(&args),
        Command::Variables(args) => variables::variables(&args),
        Command::Tokens(args) => tokens::tokens(&args),
        Command::Lint(args) => lint::lint(&args),
        Command::Query(args) => query::query(&args),
        Command::Libraries(args) => libraries::libraries(&args),
        Command::Analyze(args) => analysis::analyze(&args),
        Command::Documents(args) => library::documents(&args),
        Command::Recent(args) => library::recent(&args),
        Command::Bundle(args) => library::bundle(&args),
        Command::Thumbnails(args) => library::thumbnails(&args),
        Command::Settings(args) => library::settings(&args),
        Command::Mcp(args) => commands::mcp(&args),
        Command::Remote(args) => remote::remote(&args),
        Command::Eval(args) => commands::eval(&args),
    }
}
