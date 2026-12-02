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

use std::io::IsTerminal;

use cli::{Cli, Command, PrCommand};
use gh::{Gh, SystemRunner};

/// Runs the command described by `cli`.
///
/// Before the dashboard or any `pr` command, the GitHub account is settled:
/// see [`commands::account::choose_at_startup`].
///
/// # Errors
/// Returns any failure from `gh`, prompts or the terminal.
pub fn run(cli: Cli) -> Result<()> {
    let gh = Gh::new(SystemRunner::new(cli.repo));
    let account = cli.account.as_deref();
    if cli.update {
        return commands::update::run(&gh, false, false);
    }
    match cli.command {
        Some(Command::Update { check, yes }) => commands::update::run(&gh, check, yes),
        Some(Command::Doctor) => commands::doctor::run(&gh),
        Some(Command::Account { login }) => {
            commands::account::switch(&gh, login.as_deref().or(account)).map(drop)
        }
        None | Some(Command::Tui) => {
            // Fail fast with a helpful message instead of an empty dashboard.
            gh.version()?;
            let account = commands::account::choose_at_startup(&gh, account, is_interactive())?;
            tui::run(&gh, account)
        }
        Some(Command::Pr(command)) => {
            commands::account::choose_at_startup(&gh, account, is_interactive())?;
            match command {
                PrCommand::List { filter, limit } => commands::pr::list(&gh, filter, limit),
                PrCommand::New(args) => commands::pr::new(&gh, args),
                PrCommand::Checkout { number } => commands::pr::checkout(&gh, number),
                PrCommand::View { number, web } => commands::pr::view(&gh, number, web),
                PrCommand::Merge(args) => commands::pr::merge(&gh, &args),
            }
        }
    }
}

/// Whether we can ask the user questions: both stdin and stdout are terminals.
fn is_interactive() -> bool {
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}
