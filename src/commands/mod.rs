//! Non-TUI commands: one-shot actions that prompt for whatever is missing.

pub mod account;
pub mod doctor;
pub mod issue;
pub mod pr;
pub mod release;
pub mod repo;
pub mod run;
pub mod search;
pub mod sync;
pub mod update;
pub mod workflow;

use inquire::{Confirm, Editor, Select};

use crate::cli::RunOptions;
use crate::error::{Error, Result};
use crate::gh::{Gh, GhCommand, Runner};

/// Shows the `gh` command, asks for confirmation unless `--yes` was given,
/// and runs it unless `--dry-run` was given.
///
/// Always printing the command doubles as a way to learn `gh` itself.
fn confirm_and_run<R: Runner>(gh: &Gh<R>, cmd: &GhCommand, opts: RunOptions) -> Result<()> {
    confirm_with(gh, cmd, opts, "Run this?", true)
}

/// Like [`confirm_and_run`] for things that can't be undone: the question
/// names what is lost and defaults to "no".
fn confirm_destructive<R: Runner>(
    gh: &Gh<R>,
    cmd: &GhCommand,
    opts: RunOptions,
    question: &str,
) -> Result<()> {
    confirm_with(gh, cmd, opts, question, false)
}

fn confirm_with<R: Runner>(
    gh: &Gh<R>,
    cmd: &GhCommand,
    opts: RunOptions,
    question: &str,
    default: bool,
) -> Result<()> {
    println!("  $ {cmd}");
    if opts.dry_run {
        return Ok(());
    }
    // Declining is a cancellation, so callers (like the dashboard) don't report success.
    if !opts.yes && !Confirm::new(question).with_default(default).prompt()? {
        return Err(Error::Cancelled);
    }
    Ok(gh.run(cmd)?)
}

/// Asks for longer Markdown text: Enter skips (or submits), `e` opens
/// `$EDITOR`, so descriptions and comments can be written in nvim or vim.
fn ask_long_text(message: &str, required: bool) -> Result<String> {
    let help = if required {
        "Press e to write it in your editor, then Enter"
    } else {
        "Optional — press e to write it in your editor, or Enter to skip"
    };
    let mut prompt = Editor::new(message)
        .with_file_extension(".md")
        .with_help_message(help);
    if required {
        prompt = prompt.with_validator(inquire::required!("This can't be empty"));
    }
    Ok(prompt.prompt()?.trim().to_owned())
}

/// Pages `cmd`'s output with `less` when the user has no pager configured
/// (`gh` would otherwise print a long diff straight to the terminal).
/// A pager set in `GH_PAGER`, `PAGER` or `gh config` is left alone.
pub fn with_pager<R: Runner>(gh: &Gh<R>, cmd: GhCommand) -> GhCommand {
    let configured = ["GH_PAGER", "PAGER"]
        .iter()
        .any(|var| std::env::var_os(var).is_some_and(|v| !v.is_empty()))
        || gh
            .capture(&GhCommand::new(["config", "get", "pager"]))
            .is_ok_and(|pager| !pager.trim().is_empty());
    if configured || !on_path("less") {
        cmd
    } else {
        // -F: quit if it fits on one screen, -R: keep colors, -X: keep it on screen after quitting.
        cmd.env("GH_PAGER", "less -FRX")
    }
}

/// Whether `program` is an executable file on `PATH`.
/// On Windows the file is `program.exe`.
pub(crate) fn on_path(program: &str) -> bool {
    let file = format!("{program}{}", std::env::consts::EXE_SUFFIX);
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(&file).is_file()))
}

/// Offers the repository's branches, default branch first.
fn pick_branch<R: Runner>(gh: &Gh<R>, message: &str) -> Result<String> {
    let default = gh.repo()?.default_branch;
    let mut branches = gh.branches()?;
    branches.retain(|b| *b != default);
    branches.insert(0, default);
    Ok(Select::new(message, branches).prompt()?)
}

/// Shortens `s` to at most `max` characters, marking the cut with `…`.
fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_owned()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn on_path_should_find_git() {
        assert!(on_path("git"));
    }

    #[test]
    fn on_path_should_not_find_a_made_up_program() {
        assert!(!on_path("definitely-not-a-real-program-42"));
    }

    #[test]
    fn truncate_should_keep_short_strings() {
        assert_eq!(truncate("short", 10), "short");
    }

    #[test]
    fn truncate_should_cut_long_strings_to_max_chars() {
        assert_eq!(truncate("abcdefghij", 5), "abcd…");
    }

    #[test]
    fn truncate_should_count_characters_not_bytes() {
        assert_eq!(truncate("ééééé", 5), "ééééé");
    }
}
