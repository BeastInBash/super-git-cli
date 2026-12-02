//! `super-git search`: find repositories, issues, pull requests or code
//! anywhere on GitHub, then act on a result.

use std::fmt;

use inquire::{Select, Text};

use super::{ask_long_text, confirm_and_run, repo as repo_commands, with_pager};
use crate::cli::RunOptions;
use crate::error::{Error, Result};
use crate::gh::contents;
use crate::gh::repo::{self, SearchResult};
use crate::gh::search::{self, CodeHit, IssueHit, IssueKind, Scope};
use crate::gh::{Gh, GhCommand, Runner, issue, pr};

/// What a search asks its caller to do once the user is finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing more.
    Done,
    /// Open the file browser on `repo` at `path`.
    Browse {
        /// `OWNER/NAME`.
        repo: String,
        /// The folder to start in (`""` for the root).
        path: String,
    },
}

/// What to search for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Repositories.
    Repos,
    /// Issues and pull requests.
    Issues(IssueKind),
    /// Code.
    Code,
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Repos => "Repositories",
            Self::Issues(IssueKind::Both) => "Issues and pull requests",
            Self::Issues(IssueKind::Issues) => "Issues",
            Self::Issues(IssueKind::PullRequests) => "Pull requests",
            Self::Code => "Code",
        })
    }
}

/// A search request; anything left out is asked for.
#[derive(Debug, Clone, Default)]
pub struct Request {
    /// What to search for.
    pub kind: Option<Kind>,
    /// The search words.
    pub query: Option<String>,
    /// Where to search.
    pub scope: Scope,
    /// `open` or `closed`, for issues and pull requests.
    pub state: Option<&'static str>,
    /// How many results to fetch.
    pub limit: u32,
}

/// Runs a search and lets the user act on results until they press Esc.
///
/// # Errors
/// Fails if `gh` fails or the user interrupts with Ctrl-C.
pub fn run<R: Runner>(gh: &Gh<R>, request: Request) -> Result<Outcome> {
    let kind = match request.kind {
        Some(kind) => kind,
        None => Select::new(
            "Search for:",
            vec![Kind::Repos, Kind::Issues(IssueKind::Both), Kind::Code],
        )
        .prompt()?,
    };
    let query = match request.query {
        Some(query) => query,
        None => Text::new("Search:")
            .with_help_message(query_help(kind))
            .with_validator(inquire::required!("Type something to search for"))
            .prompt()?,
    };
    let mut scope = request.scope;
    if kind != Kind::Repos && scope == Scope::default() {
        scope.repo = ask_scope(gh)?;
    }
    let limit = request.limit;
    match kind {
        Kind::Repos => {
            let hits = gh.find_repositories(&query, &scope, limit)?;
            browse_results(gh, &hits, "repositories", repo_action)
        }
        Kind::Issues(issue_kind) => {
            let hits = gh.find_issues(&query, issue_kind, request.state, &scope, limit)?;
            browse_results(gh, &hits, "issues or pull requests", issue_action)
        }
        Kind::Code => {
            let hits = gh.find_code(&query, &scope, limit)?;
            browse_results(gh, &hits, "code matches", code_action)
        }
    }
}

fn query_help(kind: Kind) -> &'static str {
    match kind {
        Kind::Repos => "Words, or qualifiers like `language:rust stars:>100`",
        Kind::Issues(_) => "Words, or qualifiers like `is:open label:bug author:octocat`",
        Kind::Code => "Words or symbols, e.g. `fn main` or `path:src/ NewCmd`",
    }
}

/// Inside a GitHub repository, asks whether to search only there.
fn ask_scope<R: Runner>(gh: &Gh<R>) -> Result<Option<String>> {
    let Ok(current) = gh.repo() else {
        return Ok(None);
    };
    let here = format!("This repository ({})", current.full_name);
    let everywhere = "All of GitHub".to_owned();
    let choice = Select::new("Search in:", vec![here.clone(), everywhere]).prompt()?;
    Ok((choice == here).then_some(current.full_name))
}

/// Shows `hits` and runs the chosen action on the chosen one, again and
/// again, until the user presses Esc (or an action opens the file browser).
fn browse_results<R, T, F>(gh: &Gh<R>, hits: &[T], what: &str, act: F) -> Result<Outcome>
where
    R: Runner,
    T: fmt::Display + Clone,
    F: Fn(&Gh<R>, &T) -> Result<Outcome>,
{
    if hits.is_empty() {
        println!("No {what} found.");
        return Ok(Outcome::Done);
    }
    let message = format!("{} {what} (Esc when done):", hits.len());
    let mut cursor = 0;
    loop {
        let picked = Select::new(&message, hits.to_vec())
            .with_page_size(15)
            .with_starting_cursor(cursor)
            .raw_prompt_skippable()?;
        let Some(picked) = picked else {
            return Ok(Outcome::Done);
        };
        cursor = picked.index;
        match act(gh, &picked.value) {
            Ok(Outcome::Done) | Err(Error::Cancelled) => {}
            Ok(outcome) => return Ok(outcome),
            Err(err) => eprintln!("error: {err}"),
        }
    }
}

/// Lets the user choose one of `actions`; Esc goes back to the results.
fn choose<A: fmt::Display>(item: &str, actions: Vec<A>) -> Result<Option<A>> {
    Ok(Select::new(item, actions).prompt_skippable()?)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RepoAction {
    Browse,
    Clone,
    Readme,
    Star,
    Open,
}

impl fmt::Display for RepoAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Browse => "Browse files",
            Self::Clone => "Clone",
            Self::Readme => "Show the README",
            Self::Star => "Star",
            Self::Open => "Open in browser",
        })
    }
}

fn repo_action<R: Runner>(gh: &Gh<R>, hit: &SearchResult) -> Result<Outcome> {
    use RepoAction::{Browse, Clone, Open, Readme, Star};
    let name = hit.full_name.as_str();
    let Some(action) = choose(name, vec![Browse, Clone, Readme, Star, Open])? else {
        return Ok(Outcome::Done);
    };
    match action {
        Browse => {
            return Ok(Outcome::Browse {
                repo: name.to_owned(),
                path: String::new(),
            });
        }
        Clone => repo_commands::clone_named(gh, name)?,
        Readme => gh.run(&with_pager(gh, repo::view(Some(name), false)))?,
        Star => {
            confirm_and_run(gh, &search::star(name), RunOptions::default())?;
            println!("★ Starred {name}");
        }
        Open => gh.spawn(&repo::view(Some(name), true))?,
    }
    Ok(Outcome::Done)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IssueAction {
    View,
    Comment,
    Open,
}

impl fmt::Display for IssueAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::View => "View with comments",
            Self::Comment => "Comment",
            Self::Open => "Open in browser",
        })
    }
}

fn issue_action<R: Runner>(gh: &Gh<R>, hit: &IssueHit) -> Result<Outcome> {
    use IssueAction::{Comment, Open, View};
    let title = format!("#{} {}", hit.number, hit.title);
    let Some(action) = choose(&title, vec![View, Comment, Open])? else {
        return Ok(Outcome::Done);
    };
    let repo = hit.repository.name_with_owner.as_str();
    let in_repo = |cmd: GhCommand| cmd.flag("--repo", repo);
    match action {
        View => {
            let cmd = if hit.is_pull_request {
                pr::view(hit.number, false).arg("--comments")
            } else {
                issue::view(hit.number, true, false)
            };
            gh.run(&with_pager(gh, in_repo(cmd)))?;
        }
        Comment => {
            let body = ask_long_text("Comment:", true)?;
            let cmd = if hit.is_pull_request {
                pr::comment(hit.number, &body)
            } else {
                issue::comment(hit.number, &body)
            };
            confirm_and_run(gh, &in_repo(cmd), RunOptions::default())?;
        }
        Open => {
            let cmd = if hit.is_pull_request {
                pr::view(hit.number, true)
            } else {
                issue::view(hit.number, false, true)
            };
            gh.spawn(&in_repo(cmd))?;
        }
    }
    Ok(Outcome::Done)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CodeAction {
    View,
    Browse,
    Open,
}

impl fmt::Display for CodeAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::View => "View the file at the match",
            Self::Browse => "Browse this folder",
            Self::Open => "Open on GitHub",
        })
    }
}

fn code_action<R: Runner>(gh: &Gh<R>, hit: &CodeHit) -> Result<Outcome> {
    use CodeAction::{Browse, Open, View};
    let repo = hit.repository.name_with_owner.as_str();
    let title = format!("{repo}  {}", hit.path);
    let Some(action) = choose(&title, vec![View, Browse, Open])? else {
        return Ok(Outcome::Done);
    };
    match action {
        View => {
            // The commit from the result's URL is the version that matched.
            let commit = hit.commit().unwrap_or("HEAD");
            let bytes = gh.file(repo, &hit.path, commit)?;
            if contents::is_binary(&bytes) {
                println!("{} is a binary file.", hit.path);
                return Ok(Outcome::Done);
            }
            let line = hit.line_in(&String::from_utf8_lossy(&bytes));
            let name = hit.path.rsplit('/').next().unwrap_or(&hit.path);
            crate::pager::show(name, &format!("{repo}/{}", hit.path), &bytes, line)?;
        }
        Browse => {
            return Ok(Outcome::Browse {
                repo: repo.to_owned(),
                path: contents::parent(&hit.path).to_owned(),
            });
        }
        Open => {
            let cmd = GhCommand::new(["browse", hit.path.as_str()])
                .flag("--commit", hit.commit().unwrap_or("HEAD"))
                .flag("--repo", repo);
            gh.spawn(&cmd)?;
        }
    }
    Ok(Outcome::Done)
}
