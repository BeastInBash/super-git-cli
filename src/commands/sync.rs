//! `super-git sync`: commit local changes, bring in remote ones and push,
//! then offer a pull request for a feature branch.

use std::path::PathBuf;

use inquire::{Confirm, Text};

use super::pr;
use crate::cli::{NewArgs, RunOptions};
use crate::error::{Error, Result};
use crate::gh::{Gh, Runner};
use crate::git::{self, Change, FolderState, SyncPlan};

/// How many changed files to list before summarizing the rest.
const MAX_LISTED_CHANGES: usize = 12;

/// Syncs the repository in the current folder with GitHub.
///
/// `interactive` is false when there is no terminal to ask questions in;
/// the suggested commit message is used and no pull request is offered.
///
/// # Errors
/// Fails if the folder can't be synced, a prompt is cancelled, or a git or
/// `gh` step fails (on conflicts, after explaining how to resolve them).
pub fn run<R: Runner>(
    gh: &Gh<R>,
    message: Option<String>,
    opts: RunOptions,
    interactive: bool,
) -> Result<()> {
    let root = repository_root()?;
    if let Some(operation) = git::operation_in_progress(&root) {
        return Err(Error::CannotSync(format!(
            "{operation} is in progress; finish or abort it with git first, then sync again"
        )));
    }
    let branch = git::current_branch(&root).ok_or_else(|| {
        Error::CannotSync("you're not on a branch (detached HEAD); check out a branch first".into())
    })?;

    let changes = git::changes(&root);
    print_changes(&branch, &changes);
    let message = if changes.is_empty() {
        None
    } else {
        let suggestion = git::suggested_message(&changes);
        Some(match message {
            Some(message) => message,
            None if opts.yes || !interactive => suggestion,
            None => ask_message(&suggestion)?,
        })
    };

    let has_upstream = git::upstream(&root).is_some();
    let plan = SyncPlan {
        message,
        remote_branch_exists: !has_upstream && git::remote_branch_exists(&root, &branch),
        branch,
        has_upstream,
    };
    let steps = git::sync_steps(&plan);
    println!();
    for step in &steps {
        println!("  $ {step}");
    }
    if opts.dry_run {
        return Ok(());
    }
    if !opts.yes && interactive && !Confirm::new("Sync now?").with_default(true).prompt()? {
        return Err(Error::Cancelled);
    }

    for step in &steps {
        println!("\n$ {step}");
        if let Err(err) = step.run_live(&root) {
            if step.is_pull() && git::operation_in_progress(&root).is_some() {
                print_conflict_help();
                return Err(Error::SyncConflict);
            }
            return Err(err.into());
        }
    }
    println!("\n✓ {} is in sync with GitHub.", plan.branch);
    offer_pull_request(gh, &plan.branch, opts, interactive)
}

fn repository_root() -> Result<PathBuf> {
    let cwd = std::env::current_dir()?;
    match git::folder_state(&cwd) {
        FolderState::Published { root, .. } => Ok(root),
        FolderState::NotARepository => Err(Error::CannotSync(
            "this folder is not a git repository; to put it on GitHub, run `super-git repo new`"
                .into(),
        )),
        FolderState::NoCommits { .. } | FolderState::Unpublished { .. } => {
            Err(Error::CannotSync(
                "this repository isn't on GitHub yet (it has no `origin` remote); publish it with `super-git repo new`"
                    .into(),
            ))
        }
    }
}

fn print_changes(branch: &str, changes: &[Change]) {
    if changes.is_empty() {
        println!("No local changes on {branch}.");
        return;
    }
    let files = if changes.len() == 1 { "file" } else { "files" };
    println!("{} changed {files} on {branch}:", changes.len());
    for change in changes.iter().take(MAX_LISTED_CHANGES) {
        println!("  {:<9} {}", change.kind().label(), change.path);
    }
    if changes.len() > MAX_LISTED_CHANGES {
        println!("  …and {} more", changes.len() - MAX_LISTED_CHANGES);
    }
}

fn ask_message(suggestion: &str) -> Result<String> {
    let message = Text::new("Commit message:")
        .with_placeholder(suggestion)
        .with_help_message("Type your own, or press Enter to use the suggestion")
        .prompt()?;
    let message = message.trim();
    Ok(if message.is_empty() {
        suggestion.to_owned()
    } else {
        message.to_owned()
    })
}

fn print_conflict_help() {
    println!(
        "\nYour commits and the ones on GitHub change the same lines, so git stopped to let you choose.\n\
         1. Run `git status` to see the conflicting files and fix the parts marked <<<<<<< and >>>>>>>.\n\
         2. `git add <file>` for each fixed file, then `git rebase --continue`.\n\
         3. Run `super-git sync` again to push.\n\
         To undo the pull instead: `git rebase --abort` (your commit stays, unpushed)."
    );
}

/// On a branch other than the default one, points to its open pull request
/// or offers to open one.
fn offer_pull_request<R: Runner>(
    gh: &Gh<R>,
    branch: &str,
    opts: RunOptions,
    interactive: bool,
) -> Result<()> {
    // The push already succeeded, so GitHub lookups failing here (e.g. a
    // remote that isn't on GitHub) must not turn the sync into an error.
    let Ok(repo) = gh.repo() else {
        return Ok(());
    };
    if repo.default_branch == branch {
        return Ok(());
    }
    match gh.pull_request_for(branch) {
        Ok(Some(existing)) => {
            println!(
                "↻ Pull request #{} is up to date: {}",
                existing.number, existing.url
            );
            return Ok(());
        }
        Ok(None) => {}
        Err(err) => {
            println!("(Couldn't check for a pull request: {err})");
            return Ok(());
        }
    }
    if opts.yes || !interactive {
        println!("Open a pull request with: super-git pr new");
        return Ok(());
    }
    let question = format!("Open a pull request for {branch}?");
    if !Confirm::new(&question).with_default(true).prompt()? {
        return Ok(());
    }
    pr::new(
        gh,
        NewArgs {
            base: None,
            title: None,
            body: None,
            draft: false,
            reviewers: Vec::new(),
            labels: Vec::new(),
            no_prompt: false,
            run: RunOptions::default(),
        },
    )
}
