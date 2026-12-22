//! Command-line interface library for the `open-pencil` binary.

#![forbid(unsafe_code)]

mod cli;
mod commands;
mod error;

use std::ffi::OsString;
use std::io::Write;
use std::process::ExitCode;

use clap::Parser;

pub use cli::{
    Cli, Command, ConvertArgs, DocumentFormatArg, EvalArgs, ExportArgs, ExportFormatArg, InfoArgs,
    McpArgs, RenderArgs, ToolsArgs, TreeArgs,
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
            let _ = writeln!(out, "error: {error}");
            ExitCode::from(error.exit_code())
        }
    }
}

fn execute(cli: Cli) -> Result<(), CliError> {
    match cli.command {
        Command::Version => commands::version(),
        Command::Info(args) => commands::info(&args),
        Command::Tree(args) => commands::tree(&args),
        Command::Export(args) => commands::export(&args),
        Command::Render(args) => commands::render(&args),
        Command::Convert(args) => commands::convert(&args),
        Command::Tools(args) => commands::tools(&args),
        Command::Mcp(args) => commands::mcp(&args),
        Command::Eval(args) => commands::eval(&args),
    }
}
