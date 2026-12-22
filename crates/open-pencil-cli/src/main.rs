//! Entry point for the `open-pencil` headless CLI binary.
#![forbid(unsafe_code)]

use std::process::ExitCode;

fn main() -> ExitCode {
    open_pencil_cli::run()
}
