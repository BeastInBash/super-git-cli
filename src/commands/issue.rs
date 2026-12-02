//! `super-git issue …`: list, open, view, comment on, close and reopen issues.

use inquire::{Confirm, MultiSelect, Select, Text};

use super::{ask_long_text, confirm_and_run, truncate};
use crate::cli::{NewIssueArgs, RunOptions};
use crate::error::{Error, Result};
use crate::gh::issue::{self, CloseReason, Issue, IssueFilter, NewIssue};
use crate::gh::{Gh, Runner};
use crate::time;

/// How many issues to offer in pickers.
const PICKER_LIMIT: u32 = 100;

/// Prints issues as a table.
///
/// # Errors
/// Fails if `gh` fails.
pub fn list<R: Runner>(
    gh: &Gh<R>,
    filter: IssueFilter,
    label: Option<&str>,
    limit: u32,
) -> Result<()> {
    let issues = gh.issues(filter, label, limit)?;
    if issues.is_empty() {
        println!("No issues match \"{}\".", filter.label());
        return Ok(());
    }
    let now = time::now();
    for issue in &issues {
        println!(
            "#{:<6} {:<56} {:<24} {:<16} {}",
            issue.number,
            truncate(&issue.title, 56),
            truncate(&issue.label_names(), 24),
            truncate(&issue.author.login, 16),
            time::ago(&issue.updated_at, now),
        );
    }
    Ok(())
}

/// Opens an issue, asking for anything not given on the command line.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn new<R: Runner>(gh: &Gh<R>, args: NewIssueArgs) -> Result<()> {
    let prompt = !args.no_prompt;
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
    let labels = if args.labels.is_empty() && prompt {
        ask_labels(gh)?
    } else {
        args.labels
    };
    let mut assignees = args.assignees;
    if args.assign_me
        || (assignees.is_empty()
            && prompt
            && Confirm::new("Assign it to yourself?")
                .with_default(false)
                .prompt()?)
    {
        assignees.push("@me".to_owned());
    }
    let new = NewIssue {
        title,
        body,
        labels,
        assignees,
    };
    confirm_and_run(gh, &issue::create(&new), args.run)
}

/// Opens an issue with every question asked (used by the dashboard).
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn new_interactive<R: Runner>(gh: &Gh<R>) -> Result<()> {
    new(
        gh,
        NewIssueArgs {
            title: None,
            body: None,
            labels: Vec::new(),
            assignees: Vec::new(),
            assign_me: false,
            no_prompt: false,
            run: RunOptions::default(),
        },
    )
}

/// Shows an issue with its comments, or opens it in the browser.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn view<R: Runner>(gh: &Gh<R>, number: Option<u64>, web: bool) -> Result<()> {
    let number = resolve(gh, number, IssueFilter::Open, "View which issue?")?;
    Ok(gh.run(&issue::view(number, !web, web))?)
}

/// Adds a comment, written in the prompt or in `$EDITOR`.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn comment<R: Runner>(
    gh: &Gh<R>,
    number: Option<u64>,
    body: Option<String>,
    opts: RunOptions,
) -> Result<()> {
    let number = resolve(gh, number, IssueFilter::Open, "Comment on which issue?")?;
    let body = match body {
        Some(body) => body,
        None => ask_long_text("Comment:", true)?,
    };
    confirm_and_run(gh, &issue::comment(number, &body), opts)
}

/// Closes an issue, asking why and for an optional closing comment.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn close<R: Runner>(
    gh: &Gh<R>,
    number: Option<u64>,
    reason: Option<CloseReason>,
    comment: Option<String>,
    opts: RunOptions,
) -> Result<()> {
    let number = resolve(gh, number, IssueFilter::Open, "Close which issue?")?;
    let reason = match reason {
        Some(reason) => reason,
        None => Select::new("Why?", CloseReason::ALL.to_vec()).prompt()?,
    };
    let comment = match comment {
        Some(comment) => Some(comment),
        None => Some(ask_long_text("Closing comment:", false)?).filter(|c| !c.is_empty()),
    };
    confirm_and_run(gh, &issue::close(number, reason, comment.as_deref()), opts)
}

/// Reopens a closed issue.
///
/// # Errors
/// Fails if a prompt is cancelled or `gh` fails.
pub fn reopen<R: Runner>(gh: &Gh<R>, number: Option<u64>, opts: RunOptions) -> Result<()> {
    let number = resolve(gh, number, IssueFilter::Closed, "Reopen which issue?")?;
    confirm_and_run(gh, &issue::reopen(number), opts)
}

/// Lets the user pick labels from those defined in the repository.
fn ask_labels<R: Runner>(gh: &Gh<R>) -> Result<Vec<String>> {
    let labels = gh.labels()?;
    if labels.is_empty() {
        return Ok(Vec::new());
    }
    let chosen = MultiSelect::new("Labels:", labels)
        .with_help_message("Optional — space to select, type to filter, Enter when done")
        .prompt()?;
    Ok(chosen.into_iter().map(|l| l.name).collect())
}

fn resolve<R: Runner>(
    gh: &Gh<R>,
    number: Option<u64>,
    filter: IssueFilter,
    message: &str,
) -> Result<u64> {
    match number {
        Some(number) => Ok(number),
        None => pick(gh, filter, message).map(|issue| issue.number),
    }
}

/// Lets the user fuzzy-search issues matching `filter` and choose one.
fn pick<R: Runner>(gh: &Gh<R>, filter: IssueFilter, message: &str) -> Result<Issue> {
    let issues = gh.issues(filter, None, PICKER_LIMIT)?;
    if issues.is_empty() {
        return Err(Error::NothingToPick(match filter {
            IssueFilter::Closed => "closed issues",
            _ => "open issues",
        }));
    }
    Ok(Select::new(message, issues).with_page_size(15).prompt()?)
}
