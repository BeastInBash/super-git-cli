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
mod git;
mod local;
mod pager;
mod time;
pub mod tui;

pub use error::{Error, Result};

use std::io::IsTerminal;

use cli::{
    Cli, Command, IssueCommand, PrCommand, ReleaseCommand, RepoCommand, RunCommand, WorkflowCommand,
};
use gh::pr::ReviewKind;
use gh::run::{RunQuery, RunView};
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
        Some(Command::Issue(command)) => {
            commands::account::choose_at_startup(&gh, account, is_interactive())?;
            issue_command(&gh, command)
        }
        Some(Command::Search(args)) => search(&gh, account, args),
        Some(Command::Sync { message, run }) => {
            commands::account::choose_at_startup(&gh, account, is_interactive())?;
            commands::sync::run(&gh, message, run, is_interactive())
        }
        Some(Command::Release(command)) => {
            commands::account::choose_at_startup(&gh, account, is_interactive())?;
            release_command(&gh, command)
        }
        Some(Command::Repo(command)) => repo_command(&gh, account, command),
        Some(Command::Run(command)) => {
            commands::account::choose_at_startup(&gh, account, is_interactive())?;
            run_command(&gh, command)
        }
        Some(Command::Workflow(command)) => {
            commands::account::choose_at_startup(&gh, account, is_interactive())?;
            match command {
                WorkflowCommand::List => commands::workflow::list(&gh),
                WorkflowCommand::Run {
                    workflow,
                    git_ref,
                    run,
                } => commands::workflow::run(&gh, workflow.as_deref(), git_ref, run),
            }
        }
        Some(Command::Pr(command)) => {
            commands::account::choose_at_startup(&gh, account, is_interactive())?;
            match command {
                PrCommand::List { filter, limit } => commands::pr::list(&gh, filter, limit),
                PrCommand::New(args) => commands::pr::new(&gh, args),
                PrCommand::Checkout { number } => commands::pr::checkout(&gh, number),
                PrCommand::View { number, web } => commands::pr::view(&gh, number, web),
                PrCommand::Merge(args) => commands::pr::merge(&gh, &args),
                PrCommand::Review {
                    number,
                    approve,
                    request_changes,
                    comment,
                    body,
                    run,
                } => {
                    let kind = match (approve, request_changes, comment) {
                        (true, _, _) => Some(ReviewKind::Approve),
                        (_, true, _) => Some(ReviewKind::RequestChanges),
                        (_, _, true) => Some(ReviewKind::Comment),
                        _ => None,
                    };
                    commands::pr::review(&gh, number, kind, body, run)
                }
                PrCommand::Comment { number, body, run } => {
                    commands::pr::comment(&gh, number, body, run)
                }
                PrCommand::Diff { number, name_only } => commands::pr::diff(&gh, number, name_only),
                PrCommand::Checks { number, watch } => commands::pr::checks(&gh, number, watch),
            }
        }
    }
}

fn repo_command(gh: &Gh, account: Option<&str>, command: RepoCommand) -> Result<()> {
    // The browser picks the account itself, after checking for a terminal.
    if !matches!(command, RepoCommand::Browse { .. }) {
        commands::account::choose_at_startup(gh, account, is_interactive())?;
    }
    match command {
        RepoCommand::New(args) => commands::repo::new(gh, args),
        RepoCommand::Clone { repo, dir } => commands::repo::clone(gh, repo, dir),
        RepoCommand::Fork {
            repo,
            clone,
            no_clone,
            run,
        } => {
            let clone = (clone || no_clone).then_some(clone);
            commands::repo::fork(gh, repo, clone, run)
        }
        RepoCommand::List {
            owner,
            filter,
            limit,
        } => commands::repo::list(gh, owner.as_deref(), filter, limit),
        RepoCommand::View { repo, web } => commands::repo::view(gh, repo.as_deref(), web),
        RepoCommand::Browse { repo, branch } => browse(gh, account, repo, branch),
    }
}

fn search(gh: &Gh, account: Option<&str>, args: cli::SearchArgs) -> Result<()> {
    use cli::SearchKind;
    use commands::search::{Kind, Outcome, Request};
    use gh::search::{IssueKind, Scope};
    if !is_interactive() {
        return Err(Error::CannotBrowse(
            "search needs an interactive terminal to show results".into(),
        ));
    }
    let account = commands::account::choose_at_startup(gh, account, true)?;
    let (kind, query, state) = match args.kind {
        None => (None, None, None),
        Some(SearchKind::Repos(query)) => (Some(Kind::Repos), Some(query), None),
        Some(SearchKind::Issues { query, prs, state }) => {
            let kind = if prs {
                IssueKind::Both
            } else {
                IssueKind::Issues
            };
            (Some(Kind::Issues(kind)), Some(query), state)
        }
        Some(SearchKind::Prs { query, state }) => (
            Some(Kind::Issues(IssueKind::PullRequests)),
            Some(query),
            state,
        ),
        Some(SearchKind::Code(query)) => (Some(Kind::Code), Some(query), None),
    };
    let request = match query {
        None => Request {
            kind,
            limit: 30,
            ..Request::default()
        },
        Some(query) => Request {
            kind,
            query: (!query.words.is_empty()).then(|| query.words.join(" ")),
            scope: Scope {
                repo: query.in_repo,
                owner: query.owner,
                language: query.language,
            },
            state: state.map(cli::SearchState::as_str),
            limit: query.limit,
        },
    };
    match commands::search::run(gh, request)? {
        Outcome::Done => Ok(()),
        Outcome::Browse { repo, path } => tui::browse(gh, account, repo, None, path),
    }
}

/// Opens the file browser on `repo` (or the current repository).
fn browse(
    gh: &Gh,
    account: Option<&str>,
    repo: Option<String>,
    branch: Option<String>,
) -> Result<()> {
    if !is_interactive() {
        return Err(Error::CannotBrowse(
            "the file browser needs an interactive terminal".into(),
        ));
    }
    let account = commands::account::choose_at_startup(gh, account, true)?;
    let repo = match repo {
        Some(repo) => gh::repo::normalize(&repo).ok_or_else(|| {
            Error::CannotBrowse(format!("`{repo}` is not OWNER/NAME or a GitHub URL"))
        })?,
        None => gh.repo().map(|r| r.full_name).map_err(|_| {
            Error::CannotBrowse(
                "this folder isn't a GitHub repository; pass one, e.g. `super-git repo browse cli/cli`"
                    .into(),
            )
        })?,
    };
    tui::browse(gh, account, repo, branch, String::new())
}

fn issue_command(gh: &Gh, command: IssueCommand) -> Result<()> {
    use commands::issue;
    match command {
        IssueCommand::List {
            filter,
            label,
            limit,
        } => issue::list(gh, filter, label.as_deref(), limit),
        IssueCommand::New(args) => issue::new(gh, args),
        IssueCommand::View { number, web } => issue::view(gh, number, web),
        IssueCommand::Comment { number, body, run } => issue::comment(gh, number, body, run),
        IssueCommand::Close {
            number,
            reason,
            comment,
            run,
        } => issue::close(gh, number, reason, comment, run),
        IssueCommand::Reopen { number, run } => issue::reopen(gh, number, run),
    }
}

fn release_command(gh: &Gh, command: ReleaseCommand) -> Result<()> {
    use commands::release;
    use gh::release::Download;
    match command {
        ReleaseCommand::List { limit } => release::list(gh, limit),
        ReleaseCommand::New(args) => release::new(gh, args),
        ReleaseCommand::View { tag, web } => release::view(gh, tag, web),
        ReleaseCommand::Download {
            tag,
            patterns,
            all,
            source,
            dir,
        } => {
            let what = match source {
                Some(format) => Some(Download::Source(format.as_str())),
                None if all || !patterns.is_empty() => Some(Download::Assets(patterns)),
                None => None,
            };
            release::download(gh, tag, what, dir)
        }
        ReleaseCommand::Delete {
            tag,
            cleanup_tag,
            keep_tag,
            run,
        } => {
            let cleanup = (cleanup_tag || keep_tag).then_some(cleanup_tag);
            release::delete(gh, tag, cleanup, run)
        }
    }
}

fn run_command(gh: &Gh, command: RunCommand) -> Result<()> {
    match command {
        RunCommand::List {
            filter,
            branch,
            workflow,
            limit,
        } => commands::run::list(
            gh,
            &RunQuery {
                filter,
                branch,
                workflow,
                limit,
            },
        ),
        RunCommand::View {
            id,
            log,
            failed,
            web,
        } => {
            let view = match (log, failed, web) {
                (true, _, _) => RunView::FullLogs,
                (_, true, _) => RunView::FailedLogs,
                (_, _, true) => RunView::Web,
                _ => RunView::Summary,
            };
            commands::run::view(gh, id, view)
        }
        RunCommand::Watch { id } => commands::run::watch(gh, id),
        RunCommand::Rerun {
            id,
            failed,
            all,
            run,
        } => {
            let failed_only = (failed || all).then_some(failed);
            commands::run::rerun(gh, id, failed_only, run)
        }
        RunCommand::Cancel { id, run } => commands::run::cancel(gh, id, run),
    }
}

/// Whether we can ask the user questions: both stdin and stdout are terminals.
fn is_interactive() -> bool {
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}
