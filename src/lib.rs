//! super-git: a friendly, interactive front-end for the GitHub CLI (`gh`).
//!
//! The crate is split into:
//! - [`gh`]: a typed wrapper that builds and runs `gh` commands,
//! - [`commands`]: one-shot commands that prompt for missing input,
//! - [`tui`]: the interactive dashboard,
//! - [`cli`]: the command-line definition tying them together.

pub mod cli;
pub mod commands;
mod error;
pub mod gh;
pub mod tui;

pub use error::{Error, Result};

use cli::{Cli, Command, PrCommand};
use gh::{Gh, SystemRunner};

/// Runs the command described by `cli`.
///
/// # Errors
/// Returns any failure from `gh`, prompts or the terminal.
pub fn run(cli: Cli) -> Result<()> {
    let gh = Gh::new(SystemRunner::new(cli.repo));
    match cli.command {
        None | Some(Command::Tui) => {
            // Fail fast with a helpful message instead of an empty dashboard.
            gh.version()?;
            tui::run(&gh)
        }
        Some(Command::Doctor) => commands::doctor::run(&gh),
        Some(Command::Pr(command)) => match command {
            PrCommand::List { filter, limit } => commands::pr::list(&gh, filter, limit),
            PrCommand::New(args) => commands::pr::new(&gh, args),
            PrCommand::Checkout { number } => commands::pr::checkout(&gh, number),
            PrCommand::View { number, web } => commands::pr::view(&gh, number, web),
            PrCommand::Merge(args) => commands::pr::merge(&gh, &args),
        },
    }
}
