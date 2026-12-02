//! Non-TUI commands: one-shot actions that prompt for whatever is missing.

pub mod account;
pub mod doctor;
pub mod pr;
pub mod update;

use inquire::Confirm;

use crate::cli::RunOptions;
use crate::error::Result;
use crate::gh::{Gh, GhCommand, Runner};

/// Shows the `gh` command, asks for confirmation unless `--yes` was given,
/// and runs it unless `--dry-run` was given.
///
/// Always printing the command doubles as a way to learn `gh` itself.
fn confirm_and_run<R: Runner>(gh: &Gh<R>, cmd: &GhCommand, opts: RunOptions) -> Result<()> {
    println!("  $ {cmd}");
    if opts.dry_run {
        return Ok(());
    }
    if !opts.yes && !Confirm::new("Run this?").with_default(true).prompt()? {
        return Ok(());
    }
    Ok(gh.run(cmd)?)
}
