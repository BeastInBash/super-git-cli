//! `super-git pr …`

use inquire::{Confirm, Select, Text};

use super::{ask_long_text, confirm_and_run, pick_branch, truncate, with_pager};
use crate::cli::{MergeArgs, NewArgs, RunOptions};
use crate::error::{Error, Result};
use crate::gh::pr::{self, MergeMethod, NewPullRequest, PrFilter, PullRequest, ReviewKind};
use crate::gh::{Gh, Runner};

/// How many PRs to offer in the interactive picker.
const PICKER_LIMIT: u32 = 100;

/// Prints open pull requests as a table.
///
/// # Errors
/// Fails if `gh` fails.
pub fn list<R: Runner>(gh: &Gh<R>, filter: PrFilter, limit: u32) -> Result<()> {
    let prs = gh.pull_requests(filter, limit)?;
    if prs.is_empty() {
        println!("No pull requests match \"{}\".", filter.label());
        return Ok(());
    }
    for pr in &prs {
        let draft = if pr.is_draft { "draft" } else { "" };
        println!(
            "#{:<6} {:<60} {:<16} {:<5} {:<9} {}",
            pr.number,
            truncate(&pr.title, 60),
            truncate(&pr.author.login, 16),
            draft,
            pr.check_summary().to_string(),
            pr.review_status(),
        );
    }
    Ok(())
}

/// Opens a pull request, prompting for anything not given on the command line.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn new<R: Runner>(gh: &Gh<R>, args: NewArgs) -> Result<()> {
    let prompt = !args.no_prompt;
    let base = match args.base {
        Some(base) => base,
        None if prompt => pick_branch(gh, "Merge into:")?,
        None => gh.repo()?.default_branch,
    };
    let title = match args.title {
        Some(title) => title,
        None => Text::new("Title:")
            .with_validator(inquire::required!("A title is required"))
            .prompt()?,
    };
    let body = match args.body {
        Some(body) => body,
        None if prompt => ask_long_text("Description:", false)?,
        None => String::new(),
    };
    let draft = args.draft
        || (prompt
            && Confirm::new("Open as a draft?")
                .with_default(false)
                .prompt()?);
    let reviewers = if args.reviewers.is_empty() && prompt {
        pr::split_list(
            &Text::new("Reviewers:")
                .with_help_message("Optional. Comma-separated logins or org/team names.")
                .prompt()?,
        )
    } else {
        args.reviewers
    };

    let new = NewPullRequest {
        base,
        head: None,
        title,
        body,
        draft,
        reviewers,
        labels: args.labels,
    };
    confirm_and_run(gh, &pr::create(&new), args.run)
}

/// Checks out a pull request, picking one if no number is given.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn checkout<R: Runner>(gh: &Gh<R>, number: Option<u64>) -> Result<()> {
    let number = resolve_number(gh, number, "Check out which pull request?")?;
    Ok(gh.run(&pr::checkout(number))?)
}

/// Shows a pull request in the terminal or the browser.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn view<R: Runner>(gh: &Gh<R>, number: Option<u64>, web: bool) -> Result<()> {
    let number = resolve_number(gh, number, "View which pull request?")?;
    Ok(gh.run(&pr::view(number, web))?)
}

/// Merges a pull request, prompting for the PR, method and branch cleanup.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn merge<R: Runner>(gh: &Gh<R>, args: &MergeArgs) -> Result<()> {
    let number = resolve_number(gh, args.number, "Merge which pull request?")?;
    let method = match args.method {
        Some(method) => method,
        None => Select::new("Merge method:", MergeMethod::ALL.to_vec()).prompt()?,
    };
    let delete_branch = match args.delete_branch() {
        Some(delete) => delete,
        None => Confirm::new("Delete the branch after merging?")
            .with_default(true)
            .prompt()?,
    };
    confirm_and_run(gh, &pr::merge(number, method, delete_branch), args.run)
}

/// Merges a pull request already chosen elsewhere (e.g. in the TUI),
/// still asking for method, cleanup and confirmation.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn merge_number<R: Runner>(gh: &Gh<R>, number: u64) -> Result<()> {
    let args = MergeArgs {
        number: Some(number),
        method: None,
        delete_branch: false,
        keep_branch: false,
        run: RunOptions::default(),
    };
    merge(gh, &args)
}

/// Leaves a review, asking for its kind and message when not given.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn review<R: Runner>(
    gh: &Gh<R>,
    number: Option<u64>,
    kind: Option<ReviewKind>,
    body: Option<String>,
    opts: RunOptions,
) -> Result<()> {
    let number = resolve_number(gh, number, "Review which pull request?")?;
    let kind = match kind {
        Some(kind) => kind,
        None => Select::new("Your review:", ReviewKind::ALL.to_vec()).prompt()?,
    };
    let body = match body {
        Some(body) => body,
        None if kind.needs_body() => ask_long_text("What should change?", true)?,
        None => ask_long_text("Message:", false)?,
    };
    confirm_and_run(gh, &pr::review(number, kind, &body), opts)
}

/// Adds a comment to a pull request.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn comment<R: Runner>(
    gh: &Gh<R>,
    number: Option<u64>,
    body: Option<String>,
    opts: RunOptions,
) -> Result<()> {
    let number = resolve_number(gh, number, "Comment on which pull request?")?;
    let body = match body {
        Some(body) => body,
        None => ask_long_text("Comment:", true)?,
    };
    confirm_and_run(gh, &pr::comment(number, &body), opts)
}

/// Shows a pull request's diff (through `gh`'s pager).
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn diff<R: Runner>(gh: &Gh<R>, number: Option<u64>, name_only: bool) -> Result<()> {
    let number = resolve_number(gh, number, "Show the changes of which pull request?")?;
    Ok(gh.run(&with_pager(gh, pr::diff(number, name_only)))?)
}

/// Prints a pull request's checks, or watches them until they finish.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn checks<R: Runner>(gh: &Gh<R>, number: Option<u64>, watch: bool) -> Result<()> {
    let number = resolve_number(gh, number, "Show checks of which pull request?")?;
    if watch {
        return Ok(gh.run(&pr::watch_checks(number))?);
    }
    let pr = gh.pull_request(number)?;
    let checks = pr.checks();
    if checks.is_empty() {
        println!("#{number} has no checks.");
        return Ok(());
    }
    println!("#{number} {}  {}", pr.title, pr.check_summary());
    for check in &checks {
        println!(
            "  {} {:<10} {:<48} {}",
            check.state.symbol(),
            check.state.label(),
            truncate(&check.name, 48),
            check.workflow,
        );
    }
    Ok(())
}

fn resolve_number<R: Runner>(gh: &Gh<R>, number: Option<u64>, message: &str) -> Result<u64> {
    match number {
        Some(number) => Ok(number),
        None => pick_pull_request(gh, message).map(|pr| pr.number),
    }
}

/// Lets the user fuzzy-search open PRs and choose one.
fn pick_pull_request<R: Runner>(gh: &Gh<R>, message: &str) -> Result<PullRequest> {
    let prs = gh.pull_requests(PrFilter::Open, PICKER_LIMIT)?;
    if prs.is_empty() {
        return Err(Error::NothingToPick("open pull requests"));
    }
    Ok(Select::new(message, prs).with_page_size(15).prompt()?)
}
