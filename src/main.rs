//! The `super-git` binary: parses arguments and reports errors.

use std::io::IsTerminal;
use std::process::ExitCode;

use clap::Parser;
use super_git::Error;
use super_git::cli::Cli;

fn main() -> ExitCode {
    let cli = Cli::parse();
    if cli.command.is_none() && !cli.update && !std::io::stdout().is_terminal() {
        eprintln!("error: the dashboard needs a terminal; try `super-git --help`");
        return ExitCode::FAILURE;
    }
    match super_git::run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Error::Cancelled) => {
            eprintln!("Cancelled.");
            ExitCode::from(130)
        }
        Err(err) => {
            eprintln!("error: {}", error_chain(&err));
            ExitCode::FAILURE
        }
    }
}

/// Formats an error with all of its causes: `outer: inner: root`.
fn error_chain(err: &dyn std::error::Error) -> String {
    let mut message = err.to_string();
    let mut source = err.source();
    while let Some(cause) = source {
        message.push_str(": ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    message
}
