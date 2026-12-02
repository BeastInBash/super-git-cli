//! The interactive dashboard: the local repository (lazygit-style) and
//! everything on GitHub: pull requests, issues, Actions, releases, repos.
//!
//! `git` and `gh` run on background threads and report back over a
//! channel, so the UI never freezes, and nothing ever takes over the
//! terminal: text opens in the built-in viewer, questions in dialogs.

mod ansi;
mod app;
mod browser;
mod checks_pane;
mod dialog;
mod input;
mod local_view;
mod logs;
mod pr_form;
mod run_pane;
mod search;
mod ui;
mod viewer;

use std::fmt::Write as _;
use std::io::Write;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEventKind};

use ratatui::style::Stylize;
use ratatui::text::{Line, Span};

use crate::error::Result;
use crate::gh::auth::Account;
use crate::gh::contents;
use crate::gh::issue::{self, CloseReason, NewIssue};
use crate::gh::pr::{MergeMethod, ReviewKind};
use crate::gh::release::{self, Download, NewRelease, Notes};
use crate::gh::repo::{self, Contents, NewRepository, RepoFilter, Visibility};
use crate::gh::run::{self, RunQuery, RunState, RunView};
use crate::gh::search::{self as gh_search, CodeHit, IssueHit, Scope};
use crate::gh::{Gh, GhCommand, GhError, Runner, pr};
use crate::local::Git;
use app::{
    Action, App, IssueAction, Message, PrAction, Purpose, ReleaseAction, RepoAction, RepoDraft,
    RepoStart, RunAction, Section, StatusKind,
};
use browser::{Browser, BrowserAction};
use checks_pane::ChecksPane;
use dialog::{Answer, Choice, Dialog};
use local_view::{GitJob, PreviewKey, Recover};
use pr_form::{Comparison, PrCommit, PrForm};
use search::{HitAction, Kind, Query, Results};

/// How many PRs or runs the dashboard loads per list.
const LIST_LIMIT: u32 = 100;

/// How long to wait for input before checking for background results.
const TICK: Duration = Duration::from_millis(100);

/// How often to reload runs while some are still queued or running.
const LIVE_REFRESH: Duration = Duration::from_secs(10);

/// How often the run pane reloads a run that is still going.
const RUN_PANE_REFRESH: Duration = Duration::from_secs(3);

/// How many search results to fetch (more makes GitHub noticeably slower).
const SEARCH_LIMIT: u32 = 30;

/// How often the Local section rereads the repository.
const LOCAL_REFRESH: Duration = Duration::from_secs(4);

/// How often the checks pane reloads checks that are still running.
const CHECKS_REFRESH: Duration = Duration::from_secs(5);

/// Runs the dashboard until the user quits.
///
/// # Errors
/// Fails if the terminal cannot be used.
pub fn run<R>(gh: &Gh<R>, account: Account) -> Result<()>
where
    R: Runner + Clone + Send + 'static,
{
    let mut dashboard = Dashboard::new(gh.clone());
    dashboard.app.account = Some(account.login);
    let here = std::env::current_dir()?;
    dashboard.app.local.git = Git::open(&here);
    if dashboard.app.local.git.is_none() {
        // Nothing local to show: start on your GitHub repositories.
        dashboard.app.section = Section::Repos;
    }
    dashboard.load_repo();
    dashboard.load_local();
    dashboard.refresh();
    start(dashboard)
}

/// Opens the file browser on its own for `repo` (`OWNER/NAME`), at `branch`
/// or the default branch. Quitting it exits.
///
/// # Errors
/// Fails if the terminal cannot be used.
pub fn browse<R>(
    gh: &Gh<R>,
    account: Account,
    repo: String,
    branch: Option<String>,
    path: String,
) -> Result<()>
where
    R: Runner + Clone + Send + 'static,
{
    let mut dashboard = Dashboard::new(gh.clone());
    dashboard.app.account = Some(account.login);
    let mut browser = Browser::new(repo, branch, true);
    browser.path = path;
    dashboard.app.browser = Some(browser);
    dashboard.load_entries();
    start(dashboard)
}

fn start<R>(dashboard: Dashboard<R>) -> Result<()>
where
    R: Runner + Clone + Send + 'static,
{
    let mut terminal = ratatui::init();
    let result = dashboard.run(&mut terminal);
    ratatui::restore();
    result
}

struct Dashboard<R> {
    gh: Gh<R>,
    app: App,
    tx: Sender<Message>,
    rx: Receiver<Message>,
    last_runs_load: Instant,
    last_pane_load: Instant,
    last_local_load: Instant,
    last_checks_load: Instant,
}

impl<R> Dashboard<R>
where
    R: Runner + Clone + Send + 'static,
{
    fn new(gh: Gh<R>) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            gh,
            app: App::default(),
            tx,
            rx,
            last_runs_load: Instant::now(),
            last_pane_load: Instant::now(),
            last_local_load: Instant::now(),
            last_checks_load: Instant::now(),
        }
    }

    fn run(mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        while !self.app.should_quit {
            terminal.draw(|frame| ui::draw(frame, &mut self.app))?;
            while let Ok(message) = self.rx.try_recv() {
                match message {
                    Message::File { path, result } => self.save_file(&path, result)?,
                    Message::Finished { result, reload } => {
                        if let Some(section) = reload {
                            self.reload(section);
                        }
                        self.app.apply(Message::Finished {
                            result,
                            reload: None,
                        });
                    }
                    Message::GitDone { job, result } => self.git_done(&job, result),
                    Message::Accounts(result) => self.accounts_arrived(result),
                    Message::Branches(result) => self.branches_arrived(result),
                    Message::Switched(result) => self.switched(result),
                    Message::PrCreated(result) => self.pr_created(result),
                    Message::RepoCreated { result, push } => self.repo_created(result, push),
                    message => self.app.apply(message),
                }
            }
            if event::poll(TICK)?
                && let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
            {
                let action = self.app.handle_key(key);
                self.perform(action);
            }
            if let Some(run_id) = self.app.jobs_to_load() {
                self.load_jobs(run_id);
            }
            if let Some(tag) = self.app.release_details_to_load() {
                self.load_release_details(tag);
            }
            self.refresh_live_runs();
            self.refresh_run_pane();
            self.refresh_checks();
            self.refresh_local();
            if let Some(query) = self.app.search.due(Instant::now()) {
                self.run_search(query);
            }
        }
        Ok(())
    }

    fn perform(&mut self, action: Action) {
        match action {
            Action::None => {}
            Action::Notice(text) => self.app.set_status(StatusKind::Info, text),
            Action::Refresh => self.refresh(),
            Action::SwitchAccount => {
                self.app.set_status(StatusKind::Info, "Listing accounts…");
                let gh = self.gh.clone();
                self.spawn_load(move || Message::Accounts(gh.accounts()));
            }
            Action::Browser(action) => self.browser_action(action),
            Action::Hit(hit) => self.hit_action(*hit),
            Action::Answer(answer) => {
                let (purpose, answer) = *answer;
                self.answer(purpose, answer);
            }
            Action::Git(job) => self.run_git(job),
            Action::ShowPreview => self.show_preview(),
            Action::Copy(text) => {
                copy_to_clipboard(&text);
                self.app
                    .set_status(StatusKind::Success, format!("Copied {text}"));
            }
            Action::OpenUrl(url) => self.open_url(&url),
            Action::RefreshChecks => self.load_checks(),
            Action::OpenPrForm(head) => self.open_pr_form(head),
            Action::CreatePr => self.create_pr(),
            Action::NewRepo => self.new_repo(),
            Action::Sync => self.sync(),
            Action::Pr(action, number) => self.pr_action(action, number),
            Action::Issue(action, number) => self.issue_action(action, number),
            Action::Release(action, tag) => self.release_action(action, &tag),
            Action::NewRelease => self.new_release(),
            Action::NewIssue => {
                self.app.dialog = Some(Dialog::input(
                    "New issue",
                    "",
                    "The title; next comes the description",
                    Purpose::NewIssue,
                ));
            }
            Action::Run(action, id) => self.run_action(action, id),
            Action::Repo(action, name) => self.repo_action(action, &name),
        }
    }

    fn pr_action(&mut self, action: PrAction, number: u64) {
        match action {
            PrAction::Open => self.open_in_browser(&pr::view(number, true)),
            PrAction::Checkout => {
                self.background(
                    pr::checkout(number),
                    format!("Checked out #{number}"),
                    Some(Section::Local),
                );
            }
            PrAction::View => {
                let cmd = pr::view(number, false).arg("--comments");
                self.show_gh_output(format!("Pull request #{number}"), cmd);
            }
            PrAction::Merge => {
                let choices = MergeMethod::ALL
                    .iter()
                    .map(|m| Choice::new(m.to_string(), ""))
                    .collect();
                self.app.dialog = Some(Dialog::pick(
                    format!("Merge #{number}"),
                    choices,
                    0,
                    Purpose::PrMerge(number),
                ));
            }
            PrAction::Diff => {
                self.show_gh_output(format!("Diff of #{number}"), pr::diff(number, false));
            }
            PrAction::WatchChecks => {
                self.app.checks = Some(ChecksPane::new(number));
                self.load_checks();
            }
            PrAction::Review => {
                let choices = ReviewKind::ALL
                    .iter()
                    .map(|k| Choice::new(k.to_string(), ""))
                    .collect();
                self.app.dialog = Some(Dialog::pick(
                    format!("Review #{number}"),
                    choices,
                    0,
                    Purpose::PrReview(number),
                ));
            }
            PrAction::Comment => {
                self.app.dialog = Some(Dialog::text(
                    format!("Comment on #{number}"),
                    true,
                    Purpose::PrComment(number),
                ));
            }
        }
    }

    fn issue_action(&mut self, action: IssueAction, number: u64) {
        self.app.dialog = Some(match action {
            IssueAction::Open => {
                self.open_in_browser(&issue::view(number, false, true));
                return;
            }
            IssueAction::View => {
                self.show_gh_output(format!("Issue #{number}"), issue::view(number, true, false));
                return;
            }
            IssueAction::Comment => Dialog::text(
                format!("Comment on #{number}"),
                true,
                Purpose::IssueComment(number),
            ),
            IssueAction::Close => Dialog::pick(
                format!("Close #{number}"),
                CloseReason::ALL
                    .iter()
                    .map(|r| Choice::new(r.to_string(), ""))
                    .collect(),
                0,
                Purpose::IssueClose(number),
            ),
            IssueAction::Reopen => Dialog::confirm(
                format!("Reopen #{number}"),
                format!("Reopen issue #{number}?"),
                Purpose::IssueReopen(number),
            ),
        });
    }

    fn run_action(&mut self, action: RunAction, id: u64) {
        match action {
            RunAction::View(RunView::Web) => self.open_in_browser(&run::view(id, RunView::Web)),
            RunAction::View(RunView::Summary) | RunAction::Watch => {
                self.app.open_run_pane(id);
                self.load_run_details();
            }
            RunAction::View(view) => {
                let which = if view == RunView::FailedLogs {
                    "Failed steps"
                } else {
                    "Log"
                };
                let title = format!("{which} · {}", self.run_title(id));
                let request = self.app.open_viewer(title);
                let gh = self.gh.clone();
                self.spawn_load(move || Message::Viewer {
                    request,
                    result: run_log(&gh, id, view),
                    mark: None,
                });
            }
            RunAction::JobLog(job_id) => {
                let job = self
                    .app
                    .run_pane
                    .as_ref()
                    .and_then(|pane| pane.selected_job())
                    .map_or_else(|| "Job".to_owned(), |job| job.name.clone());
                let request = self
                    .app
                    .open_viewer(format!("{job} · {}", self.run_title(id)));
                let gh = self.gh.clone();
                self.spawn_load(move || Message::Viewer {
                    request,
                    result: gh
                        .job_log(job_id)
                        .map(|log| logs::format(&log))
                        .map_err(|err| err.to_string()),
                    mark: None,
                });
            }
            RunAction::Rerun(state) => {
                self.app.dialog = Some(if state == RunState::Failure {
                    Dialog::pick(
                        "Rerun",
                        vec![
                            Choice::new("Only the failed jobs", "faster"),
                            Choice::new("Every job", ""),
                        ],
                        0,
                        Purpose::Rerun(id),
                    )
                } else {
                    Dialog::confirm(
                        "Rerun",
                        "Run every job of this run again?",
                        Purpose::Rerun(id),
                    )
                });
            }
            RunAction::Cancel => {
                self.app.dialog = Some(Dialog::danger(
                    "Cancel run",
                    format!("Cancel {}?", self.run_title(id)),
                    Purpose::CancelRun(id),
                ));
            }
        }
    }

    fn release_action(&mut self, action: ReleaseAction, tag: &str) {
        match action {
            ReleaseAction::Open => self.open_in_browser(&release::view(tag, true)),
            ReleaseAction::View => {
                self.show_gh_output(format!("Release {tag}"), release::view(tag, false));
            }
            ReleaseAction::Download => {
                self.app.dialog = Some(Dialog::pick(
                    format!("Download from {tag} into {}", current_dir_label()),
                    vec![
                        Choice::new("Every attached file", ""),
                        Choice::new("Source code", ".zip"),
                        Choice::new("Source code", ".tar.gz"),
                    ],
                    0,
                    Purpose::ReleaseDownload(tag.to_owned()),
                ));
            }
            ReleaseAction::Delete => {
                self.app.dialog = Some(Dialog::pick(
                    format!("Delete release {tag}? (Esc keeps it)"),
                    vec![
                        Choice::new("Delete the release, keep the tag", ""),
                        Choice::new("Delete the release and its tag", "can't be undone"),
                    ],
                    0,
                    Purpose::ReleaseDelete(tag.to_owned()),
                ));
            }
        }
    }

    /// Asks for a new release's tag, suggesting the next versions.
    fn new_release(&mut self) {
        let next = self
            .app
            .releases
            .items
            .first()
            .and_then(|latest| release::next_versions(&latest.tag_name));
        let (suggestions, details) = match next {
            Some(next) => (
                Vec::from(next),
                [
                    "patch: fixes",
                    "minor: new features",
                    "major: breaking changes",
                ],
            ),
            None => (
                vec!["v0.1.0".to_owned(), "v1.0.0".to_owned()],
                ["first release", "first stable release", ""],
            ),
        };
        let mut choices: Vec<Choice> = suggestions
            .iter()
            .zip(details)
            .map(|(tag, detail)| Choice::new(tag.clone(), detail))
            .collect();
        choices.push(Choice::new("Type another tag…", ""));
        self.app.dialog = Some(Dialog::pick(
            "New release: version",
            choices,
            0,
            Purpose::ReleaseTag(suggestions),
        ));
    }

    fn repo_action(&mut self, action: RepoAction, name: &str) {
        match action {
            RepoAction::Open => self.open_in_browser(&repo::view(Some(name), true)),
            RepoAction::View => self.show_readme(name),
            RepoAction::Clone => self.clone_repo(name),
        }
    }

    fn hit_action(&mut self, hit: HitAction) {
        match hit {
            HitAction::Readme(name) => self.show_readme(&name),
            HitAction::Browse { repo, path } => {
                self.app.open_browser(repo, false);
                if let Some(browser) = self.app.browser.as_mut() {
                    browser.path = path;
                }
                self.load_entries();
            }
            HitAction::Clone(name) => self.clone_repo(&name),
            HitAction::Star(name) => {
                self.background(gh_search::star(&name), format!("★ Starred {name}"), None);
            }
            HitAction::OpenRepo(name) => self.open_in_browser(&repo::view(Some(&name), true)),
            HitAction::ViewIssue(hit) => {
                let cmd = if hit.is_pull_request {
                    pr::view(hit.number, false).arg("--comments")
                } else {
                    issue::view(hit.number, true, false)
                };
                let title = format!(
                    "{}#{} {}",
                    hit.repository.name_with_owner, hit.number, hit.title
                );
                self.show_gh_output(title, in_repo(cmd, &hit));
            }
            HitAction::OpenIssue(hit) => {
                let cmd = if hit.is_pull_request {
                    pr::view(hit.number, true)
                } else {
                    issue::view(hit.number, false, true)
                };
                self.open_in_browser(&in_repo(cmd, &hit));
            }
            HitAction::ViewCode(hit) => {
                let repo = hit.repository.name_with_owner.clone();
                let commit = hit.commit().unwrap_or("HEAD").to_owned();
                self.view_file(repo, hit.path.clone(), commit, Some(hit));
            }
            HitAction::OpenCode(hit) => {
                let cmd = GhCommand::new(["browse", hit.path.as_str()])
                    .flag("--commit", hit.commit().unwrap_or("HEAD"))
                    .flag("--repo", &hit.repository.name_with_owner);
                self.open_in_browser(&cmd);
            }
        }
    }

    fn run_search(&self, query: Query) {
        let gh = self.gh.clone();
        self.spawn_load(move || {
            let scope = Scope {
                repo: query.repo,
                ..Scope::default()
            };
            let text = query.text.as_str();
            let results = match query.kind {
                Kind::Repos => Results::Repos(gh.find_repositories(text, &scope, SEARCH_LIMIT)),
                Kind::Issues => Results::Issues(gh.find_issues(
                    text,
                    gh_search::IssueKind::Both,
                    None,
                    &scope,
                    SEARCH_LIMIT,
                )),
                Kind::Code => Results::Code(gh.find_code(text, &scope, SEARCH_LIMIT)),
            };
            Message::Search {
                request: query.request,
                results,
            }
        });
    }

    /// Shows `cmd`'s output in the viewer, with the colors and Markdown
    /// rendering `gh` gives a terminal.
    fn show_gh_output(&mut self, title: String, cmd: GhCommand) {
        let width = self.app.width.saturating_sub(2).max(40);
        let cmd = cmd
            .env("GH_FORCE_TTY", width.to_string())
            .env("GH_PAGER", "cat");
        let request = self.app.open_viewer(title);
        let gh = self.gh.clone();
        self.spawn_load(move || Message::Viewer {
            request,
            result: gh
                .capture(&cmd)
                .map(|out| ansi::to_lines(&out))
                .map_err(|err| err.to_string()),
            mark: None,
        });
    }

    fn show_readme(&mut self, name: &str) {
        self.show_gh_output(name.to_owned(), repo::view(Some(name), false));
    }

    /// Shows a file of `repo` at `git_ref` in the viewer, highlighted by
    /// `bat` when it is installed. For a code search result, its match is
    /// marked and scrolled to.
    fn view_file(&mut self, repo: String, path: String, git_ref: String, hit: Option<CodeHit>) {
        let request = self.app.open_viewer(format!("{repo} / {path}"));
        let gh = self.gh.clone();
        self.spawn_load(move || {
            let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
            let result = match gh.file(&repo, &path, &git_ref) {
                Err(err) => Err(err.to_string()),
                Ok(bytes) if contents::is_binary(&bytes) => Err(format!(
                    "{name} is a binary file; press d in the file browser to download it"
                )),
                Ok(bytes) => Ok(bytes),
            };
            let (result, mark) = match result {
                Ok(bytes) => {
                    let text = String::from_utf8_lossy(&bytes);
                    let mark = hit.and_then(|hit| hit.line_in(&text)).map(|l| l - 1);
                    let lines = crate::pager::highlight(&name, &bytes)
                        .map_or_else(|| numbered(&text), |out| ansi::to_lines(&out));
                    (Ok(lines), mark)
                }
                Err(err) => (Err(err), None),
            };
            Message::Viewer {
                request,
                result,
                mark,
            }
        });
    }

    /// Clones `name` into the current folder in the background.
    fn clone_repo(&mut self, name: &str) {
        let dir = repo::repo_name(name).to_owned();
        if std::path::Path::new(&dir).exists() {
            let text = format!(
                "./{dir} already exists in {}; not cloned",
                current_dir_label()
            );
            self.app.set_status(StatusKind::Error, text);
            return;
        }
        let success = format!("Cloned {name} into {}/{dir}", current_dir_label());
        self.background(repo::clone(name, None), success, None);
    }

    /// Runs `cmd` in the background, then reports `success` or the error
    /// and reloads `reload`.
    fn background(&mut self, cmd: GhCommand, success: String, reload: Option<Section>) {
        self.app.set_status(StatusKind::Info, format!("$ {cmd} …"));
        let gh = self.gh.clone();
        self.spawn_load(move || Message::Finished {
            result: gh
                .capture(&cmd)
                .map(|_| success)
                .map_err(|err| err.to_string()),
            reload,
        });
    }

    /// `CI #12`, for titles, from the run pane or the runs list.
    fn run_title(&self, id: u64) -> String {
        let from_pane = self
            .app
            .run_pane
            .as_ref()
            .and_then(|pane| pane.details.as_ref())
            .map(|details| &details.run)
            .filter(|run| run.database_id == id);
        let from_list = || self.app.runs.items.iter().find(|r| r.database_id == id);
        from_pane.or_else(from_list).map_or_else(
            || format!("run {id}"),
            |run| format!("{} #{}", run.workflow_name, run.number),
        )
    }

    fn browser_action(&mut self, action: BrowserAction) {
        let Some(browser) = self.app.browser.as_ref() else {
            return;
        };
        let repo = browser.repo.clone();
        let branch = browser.branch.clone().unwrap_or_default();
        match action {
            BrowserAction::Load => self.load_entries(),
            BrowserAction::View(_) | BrowserAction::Save(_) if branch.is_empty() => {
                self.app.set_status(StatusKind::Info, "Still loading…");
            }
            BrowserAction::View(path) => self.view_file(repo, path, branch, None),
            BrowserAction::Save(path) => self.download_file(repo, path, branch),
            BrowserAction::Open(path) => {
                self.open_in_browser(&contents::open_in_browser(&repo, &path, &branch));
            }
            BrowserAction::SwitchBranch => {
                self.app
                    .set_status(StatusKind::Info, format!("Listing branches of {repo}…"));
                let gh = self.gh.clone();
                self.spawn_load(move || Message::Branches(gh.branches_of(&repo)));
            }
            BrowserAction::None | BrowserAction::Close | BrowserAction::Notice(_) => {}
        }
    }

    /// Saves a downloaded file into the current folder.
    fn save_file(
        &mut self,
        path: &str,
        result: std::result::Result<Vec<u8>, GhError>,
    ) -> Result<()> {
        let bytes = match result {
            Ok(bytes) => bytes,
            Err(err) => {
                self.app.set_status(StatusKind::Error, err.to_string());
                return Ok(());
            }
        };
        let name = path.rsplit('/').next().unwrap_or(path);
        let dir = std::env::current_dir()?;
        let target = dir.join(name);
        let (kind, text) = if target.exists() {
            (
                StatusKind::Error,
                format!(
                    "{name} already exists in {}; not overwritten",
                    dir.display()
                ),
            )
        } else {
            match std::fs::write(&target, &bytes) {
                Ok(()) => (
                    StatusKind::Success,
                    format!("Saved {name} in {}", dir.display()),
                ),
                Err(err) => (StatusKind::Error, format!("Couldn't save {name}: {err}")),
            }
        };
        self.app.set_status(kind, text);
        Ok(())
    }

    fn accounts_arrived(&mut self, result: std::result::Result<Vec<Account>, GhError>) {
        let accounts = match result {
            Ok(accounts) => accounts,
            Err(err) => return self.app.set_status(StatusKind::Error, err.to_string()),
        };
        if accounts.len() < 2 {
            self.app.set_status(
                StatusKind::Info,
                "Only one account is logged in; add another with `gh auth login` (or : then `auth login`)",
            );
            return;
        }
        let current = accounts.iter().position(|a| a.active).unwrap_or(0);
        let choices = accounts
            .iter()
            .map(|a| {
                let detail = match (a.active, a.is_valid()) {
                    (_, false) => "token no longer works",
                    (true, true) => "in use",
                    (false, true) => "",
                };
                Choice::new(format!("{} on {}", a.login, a.host), detail)
            })
            .collect();
        self.app.status = None;
        self.app.dialog = Some(Dialog::pick(
            "Switch GitHub account",
            choices,
            current,
            Purpose::SwitchAccount(accounts),
        ));
    }

    fn switched(&mut self, result: std::result::Result<Account, String>) {
        match result {
            Ok(account) => {
                let text = format!("Using {} on {}", account.login, account.host);
                self.app.set_status(StatusKind::Success, text);
                self.app.account = Some(account.login);
                self.load_repo();
                self.load_pull_requests();
                self.load_issues();
                self.reload_runs();
                self.app.release_details = None;
                self.load_releases();
                self.load_repos();
            }
            Err(err) => self.app.set_status(StatusKind::Error, err),
        }
    }

    fn branches_arrived(&mut self, result: std::result::Result<Vec<String>, GhError>) {
        let branches = match result {
            Ok(branches) => branches,
            Err(err) => return self.app.set_status(StatusKind::Error, err.to_string()),
        };
        let current = self
            .app
            .browser
            .as_ref()
            .and_then(|b| b.branch.as_ref())
            .and_then(|current| branches.iter().position(|b| b == current))
            .unwrap_or(0);
        let choices = branches
            .iter()
            .map(|b| Choice::new(b.clone(), ""))
            .collect();
        self.app.status = None;
        self.app.dialog = Some(Dialog::pick(
            "Browse branch",
            choices,
            current,
            Purpose::BrowserBranch(branches),
        ));
    }

    fn open_in_browser(&mut self, cmd: &GhCommand) {
        match self.gh.spawn(cmd) {
            Ok(()) => self.app.set_status(StatusKind::Info, format!("$ {cmd}")),
            Err(err) => self.app.set_status(StatusKind::Error, err.to_string()),
        }
    }

    /// Acts on a dialog's answer: runs what was asked, or asks the next
    /// question.
    fn answer(&mut self, purpose: Purpose, answer: Answer) {
        if let Some(job) = local_view::job_for(&purpose, &answer) {
            self.run_git(job);
            return;
        }
        let text = match &answer {
            Answer::Text(text) => text.clone(),
            _ => String::new(),
        };
        let choice = match answer {
            Answer::Choice(i) => Some(i),
            _ => None,
        };
        match purpose {
            Purpose::ReleaseTag(_)
            | Purpose::ReleaseTagTyped
            | Purpose::ReleaseNotes(_)
            | Purpose::ReleaseNotesText(_)
            | Purpose::ReleaseDownload(_)
            | Purpose::ReleaseDelete(_)
            | Purpose::Rerun(_)
            | Purpose::CancelRun(_)
            | Purpose::SwitchAccount(_)
            | Purpose::BrowserBranch(_) => self.answer_more(purpose, text, choice),
            Purpose::GhCommand => {
                let cmd = GhCommand::new(split_args(&text));
                self.show_gh_output(format!("$ {cmd}"), cmd);
            }
            Purpose::GitCommand => self.show_git_output(&text),
            Purpose::SyncCommit | Purpose::Sync => {
                let Answer::Commit { summary, body } = answer else {
                    return self.run_git(self.sync_job(None));
                };
                self.run_git(self.sync_job(Some((summary, body))));
            }
            Purpose::PrBase(branches) => {
                if let Some(base) = choice.and_then(|i| branches.get(i))
                    && let Some(form) = self.app.pr_form.as_mut()
                {
                    form.set_base(base.clone());
                    self.compare_pr();
                }
            }
            Purpose::NewRepoName
            | Purpose::NewRepoVisibility(_)
            | Purpose::NewRepoDescription(..)
            | Purpose::NewRepoStart(_) => self.answer_new_repo(purpose, text, choice),
            Purpose::PickRemote(remotes) => {
                if let Some(remote) = choice.and_then(|i| remotes.get(i)) {
                    self.app.dialog =
                        Some(local_view::remote_dialog(&remote.name, &remote.url, true));
                }
            }
            Purpose::OriginChoice(addresses, push) => self.origin_chosen(&addresses, push, choice),
            Purpose::PublishName
            | Purpose::PublishVisibility(_)
            | Purpose::PublishDescription(..) => self.answer_publish(purpose, text, choice),
            _ => self.answer_github(purpose, text, choice),
        }
    }

    /// Opens the new pull request form for `head` (the current branch if
    /// `None`), after checking it can have one.
    fn open_pr_form(&mut self, head: Option<String>) {
        let local = &self.app.local;
        let Some(snapshot) = local.snapshot.as_ref() else {
            return self.app.set_status(
                StatusKind::Info,
                "Pull requests are opened from a local repository: start super-git inside one",
            );
        };
        if !local.has_remote() {
            return self.app.set_status(
                StatusKind::Info,
                "Not on GitHub yet: publish it first (P in the Local tab)",
            );
        }
        let Some(head) = head.or_else(|| snapshot.status.branch.clone()) else {
            return self.app.set_status(
                StatusKind::Info,
                "You're not on a branch (detached HEAD); switch to one first",
            );
        };
        let base = self
            .app
            .default_branch
            .clone()
            .unwrap_or_else(|| "main".to_owned());
        if head == base {
            return self.app.set_status(
                StatusKind::Info,
                format!("{head} is the base branch: create a branch for your changes first (Local › Branches › n)"),
            );
        }
        if let Some(pr) = self
            .app
            .prs
            .items
            .iter()
            .find(|pr| pr.head_ref_name == head)
        {
            let text = format!(
                "{head} already has pull request #{}: {}",
                pr.number, pr.title
            );
            return self.app.set_status(StatusKind::Info, text);
        }
        let needs_push = snapshot
            .branches
            .iter()
            .find(|b| b.name == head)
            .is_none_or(|b| b.upstream.is_empty() || b.track.contains("ahead"));
        self.app.pr_form = Some(PrForm::new(head, base, needs_push));
        self.compare_pr();
    }

    /// Loads the commits and files the form's pull request would contain.
    fn compare_pr(&mut self) {
        let (Some(form), Some(git)) = (self.app.pr_form.as_ref(), self.app.local.git.clone())
        else {
            return;
        };
        let (head, base) = (form.head.clone(), form.base.clone());
        self.spawn_load(move || {
            let branches: Vec<String> = git
                .run(&[
                    "for-each-ref",
                    "--format=%(refname:lstrip=3)",
                    "refs/remotes/origin",
                ])
                .map(|out| {
                    out.lines()
                        .filter(|b| !b.is_empty() && *b != "HEAD")
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let result = compare(&git, &head, &base, &branches);
            Message::PrCompared {
                base,
                branches,
                result,
            }
        });
    }

    /// Pushes the branch if needed, then creates the form's pull request.
    fn create_pr(&mut self) {
        let (Some(form), Some(git)) = (self.app.pr_form.as_mut(), self.app.local.git.clone())
        else {
            return;
        };
        let Ok(new) = form.request() else {
            return;
        };
        form.creating = true;
        form.error = None;
        let push = form.needs_push.then(|| form.head.clone());
        let gh = self.gh.clone();
        self.spawn_load(move || {
            let result = (|| {
                if let Some(head) = push {
                    git.run(&["push", "--set-upstream", "origin", &head])
                        .map_err(|err| format!("Couldn't push {head}: {err}"))?;
                }
                gh.capture(&pr::create(&new))
                    .map(|out| out.trim().lines().last().unwrap_or_default().to_owned())
                    .map_err(|err| err.to_string())
            })();
            Message::PrCreated(result)
        });
    }

    fn pr_created(&mut self, result: std::result::Result<String, String>) {
        match result {
            Ok(url) => {
                self.app.pr_form = None;
                self.app.section = Section::PullRequests;
                self.app
                    .set_status(StatusKind::Success, format!("Opened {url}"));
                self.load_pull_requests();
                self.load_local();
            }
            Err(err) => {
                if let Some(form) = self.app.pr_form.as_mut() {
                    form.creating = false;
                    form.error = Some(err);
                }
            }
        }
    }

    /// Asks for a new repository's name. Inside a local repository that
    /// isn't on GitHub yet, its folder name is suggested.
    fn new_repo(&mut self) {
        let local = &self.app.local;
        let unpublished = local.snapshot.is_some() && !local.has_remote();
        let name = match (&local.git, unpublished) {
            (Some(git), true) => git.name(),
            _ => String::new(),
        };
        self.app.dialog = Some(Dialog::input(
            "New repository on GitHub",
            &name,
            "Its name, or ORG/NAME to create it in an organization",
            Purpose::NewRepoName,
        ));
    }

    /// Acts on the new repository questions.
    fn answer_new_repo(&mut self, purpose: Purpose, text: String, choice: Option<usize>) {
        match purpose {
            Purpose::NewRepoName => {
                let choices = Visibility::CHOICES
                    .iter()
                    .map(|v| Choice::new(v.to_string(), ""))
                    .collect();
                self.app.dialog = Some(Dialog::pick(
                    format!("{text}: who can see it?"),
                    choices,
                    0,
                    Purpose::NewRepoVisibility(text),
                ));
            }
            Purpose::NewRepoVisibility(name) => {
                let Some(&visibility) = choice.and_then(|i| Visibility::CHOICES.get(i)) else {
                    return;
                };
                self.app.dialog = Some(
                    Dialog::input(
                        format!("{name}: description"),
                        "",
                        "Optional; Enter to skip",
                        Purpose::NewRepoDescription(name, visibility),
                    )
                    .optional(),
                );
            }
            Purpose::NewRepoDescription(name, visibility) => {
                let draft = RepoDraft {
                    name,
                    visibility,
                    description: text,
                    starts: self.repo_starts(),
                };
                let choices = draft
                    .starts
                    .iter()
                    .map(|&start| self.start_choice(start, &draft.name))
                    .collect();
                self.app.dialog = Some(Dialog::pick(
                    format!("{}: start with", draft.name),
                    choices,
                    0,
                    Purpose::NewRepoStart(Box::new(draft)),
                ));
            }
            Purpose::NewRepoStart(draft) => {
                if let Some(&start) = choice.and_then(|i| draft.starts.get(i)) {
                    self.create_repo(&draft, start);
                }
            }
            _ => {}
        }
    }

    /// The ways a new repository can start: from this folder first, when
    /// it is a repository that isn't on GitHub yet.
    fn repo_starts(&self) -> Vec<RepoStart> {
        let local = &self.app.local;
        let mut starts = Vec::new();
        if local.snapshot.is_some() && !local.has_remote() {
            if !local.commit_list().is_empty() {
                starts.push(RepoStart::PushFolder);
            }
            starts.push(RepoStart::ConnectFolder);
        }
        starts.extend([RepoStart::Readme, RepoStart::Empty, RepoStart::ReadmeClone]);
        starts
    }

    fn start_choice(&self, start: RepoStart, name: &str) -> Choice {
        let folder = self
            .app
            .local
            .git
            .as_ref()
            .map(Git::name)
            .unwrap_or_default();
        let short = name.rsplit('/').next().unwrap_or(name);
        match start {
            RepoStart::PushFolder => Choice::new(
                format!("This folder ({folder})"),
                "push its commits; it becomes origin",
            ),
            RepoStart::ConnectFolder => Choice::new(
                format!("Connect this folder ({folder})"),
                "add it as origin; push later with P",
            ),
            RepoStart::Readme => Choice::new("A README", "a first commit on GitHub"),
            RepoStart::Empty => Choice::new("Nothing", "an empty repository"),
            RepoStart::ReadmeClone => {
                Choice::new("A README, and clone it here", format!("into ./{short}"))
            }
        }
    }

    /// Creates the repository on GitHub, then pushes, connects or clones.
    fn create_repo(&mut self, draft: &RepoDraft, start: RepoStart) {
        let name = draft.name.clone();
        if start == RepoStart::PushFolder {
            return self.publish(&name, draft.visibility, draft.description.clone());
        }
        let new = NewRepository {
            name: name.clone(),
            visibility: draft.visibility,
            description: draft.description.clone(),
            contents: Contents::Empty {
                readme: matches!(start, RepoStart::Readme | RepoStart::ReadmeClone),
                gitignore: None,
                license: None,
                clone: start == RepoStart::ReadmeClone,
            },
        };
        let cmd = repo::create(&new);
        if start != RepoStart::ConnectFolder {
            let success = match start {
                RepoStart::ReadmeClone => format!("Created {name} and cloned it"),
                _ => format!("Created {name} on GitHub"),
            };
            return self.background(cmd, success, Some(Section::Repos));
        }
        self.create_then_connect(&new, None);
    }

    /// Acts on the publish-to-GitHub questions.
    fn answer_publish(&mut self, purpose: Purpose, text: String, choice: Option<usize>) {
        match purpose {
            Purpose::PublishName => {
                let choices = Visibility::CHOICES
                    .iter()
                    .map(|v| Choice::new(v.to_string(), ""))
                    .collect();
                self.app.dialog = Some(Dialog::pick(
                    format!("Publish {text}: who can see it?"),
                    choices,
                    0,
                    Purpose::PublishVisibility(text),
                ));
            }
            Purpose::PublishVisibility(name) => {
                let Some(&visibility) = choice.and_then(|i| Visibility::CHOICES.get(i)) else {
                    return;
                };
                self.app.dialog = Some(
                    Dialog::input(
                        format!("Publish {name}: description"),
                        "",
                        "Optional; Enter to skip",
                        Purpose::PublishDescription(name, visibility),
                    )
                    .optional(),
                );
            }
            Purpose::PublishDescription(name, visibility) => self.publish(&name, visibility, text),
            _ => {}
        }
    }

    /// Acts on answers about pull requests and issues.
    fn answer_github(&mut self, purpose: Purpose, text: String, choice: Option<usize>) {
        match purpose {
            Purpose::PrMerge(number) => {
                let Some(&method) = choice.and_then(|i| MergeMethod::ALL.get(i)) else {
                    return;
                };
                self.app.dialog = Some(Dialog::pick(
                    format!("Merge #{number}: {method}"),
                    vec![
                        Choice::new("Delete the branch", "locally and on GitHub"),
                        Choice::new("Keep the branch", ""),
                    ],
                    0,
                    Purpose::PrMergeBranch(number, method),
                ));
            }
            Purpose::PrMergeBranch(number, method) => {
                let delete = choice == Some(0);
                let reload = Some(Section::PullRequests);
                self.background(
                    pr::merge(number, method, delete),
                    format!("Merged #{number}"),
                    reload,
                );
            }
            Purpose::PrReview(number) => {
                let Some(&kind) = choice.and_then(|i| ReviewKind::ALL.get(i)) else {
                    return;
                };
                let title = if kind.needs_body() {
                    format!("{kind} on #{number}: what should change?")
                } else {
                    format!("{kind} #{number}: message (optional)")
                };
                self.app.dialog = Some(Dialog::text(
                    title,
                    kind.needs_body(),
                    Purpose::PrReviewBody(number, kind),
                ));
            }
            Purpose::PrReviewBody(number, kind) => {
                let reload = Some(Section::PullRequests);
                self.background(
                    pr::review(number, kind, &text),
                    format!("Reviewed #{number}"),
                    reload,
                );
            }
            Purpose::PrComment(number) => {
                self.background(
                    pr::comment(number, &text),
                    format!("Commented on #{number}"),
                    None,
                );
            }
            Purpose::IssueComment(number) => {
                let reload = Some(Section::Issues);
                self.background(
                    issue::comment(number, &text),
                    format!("Commented on #{number}"),
                    reload,
                );
            }
            Purpose::IssueClose(number) => {
                let Some(&reason) = choice.and_then(|i| CloseReason::ALL.get(i)) else {
                    return;
                };
                let reload = Some(Section::Issues);
                self.background(
                    issue::close(number, reason, None),
                    format!("Closed #{number}"),
                    reload,
                );
            }
            Purpose::IssueReopen(number) => {
                let reload = Some(Section::Issues);
                self.background(issue::reopen(number), format!("Reopened #{number}"), reload);
            }
            Purpose::NewIssue => {
                self.app.dialog = Some(Dialog::text(
                    format!("“{text}”: description (optional)"),
                    false,
                    Purpose::NewIssueBody(text),
                ));
            }
            Purpose::NewIssueBody(title) => {
                let new = NewIssue {
                    title: title.clone(),
                    body: text,
                    labels: Vec::new(),
                    assignees: Vec::new(),
                };
                let reload = Some(Section::Issues);
                self.background(issue::create(&new), format!("Opened “{title}”"), reload);
            }
            // Local git purposes are handled by `job_for` above.
            _ => {}
        }
    }

    /// Acts on answers about releases, runs and accounts.
    fn answer_more(&mut self, purpose: Purpose, text: String, choice: Option<usize>) {
        match purpose {
            Purpose::ReleaseTag(suggestions) => match choice.and_then(|i| suggestions.get(i)) {
                Some(tag) => self.ask_release_notes(tag.clone()),
                None => {
                    self.app.dialog = Some(Dialog::input(
                        "New release: tag",
                        "v",
                        "e.g. v1.4.0",
                        Purpose::ReleaseTagTyped,
                    ));
                }
            },
            Purpose::ReleaseTagTyped => self.ask_release_notes(text),
            Purpose::ReleaseNotes(tag) => match choice {
                Some(0) => self.create_release(&tag, Notes::Generate),
                Some(1) => {
                    self.app.dialog = Some(Dialog::text(
                        format!("Release notes for {tag}"),
                        false,
                        Purpose::ReleaseNotesText(tag),
                    ));
                }
                _ => self.create_release(&tag, Notes::Text(String::new())),
            },
            Purpose::ReleaseNotesText(tag) => self.create_release(&tag, Notes::Text(text)),
            Purpose::ReleaseDownload(tag) => {
                let what = match choice {
                    Some(1) => Download::Source("zip"),
                    Some(2) => Download::Source("tar.gz"),
                    _ => Download::Assets(Vec::new()),
                };
                let success = format!("Downloaded from {tag} into {}", current_dir_label());
                self.background(release::download(&tag, &what, "."), success, None);
            }
            Purpose::ReleaseDelete(tag) => {
                self.app.release_details = None;
                let cmd = release::delete(&tag, choice == Some(1));
                self.background(
                    cmd,
                    format!("Deleted release {tag}"),
                    Some(Section::Releases),
                );
            }
            Purpose::Rerun(id) => {
                let failed_only = choice == Some(0);
                let success = if failed_only {
                    "Rerunning the failed jobs"
                } else {
                    "Rerunning every job"
                };
                self.background(
                    run::rerun(id, failed_only),
                    success.to_owned(),
                    Some(Section::Actions),
                );
            }
            Purpose::CancelRun(id) => {
                let success = "Cancellation requested".to_owned();
                self.background(run::cancel(id), success, Some(Section::Actions));
            }
            Purpose::SwitchAccount(accounts) => {
                let Some(account) = choice.and_then(|i| accounts.get(i)).cloned() else {
                    return;
                };
                let gh = self.gh.clone();
                self.spawn_load(move || {
                    let result = if account.active {
                        Ok(())
                    } else {
                        gh.switch_account(&account)
                    };
                    Message::Switched(result.map(|()| account).map_err(|err| err.to_string()))
                });
            }
            Purpose::BrowserBranch(branches) => {
                if let Some(branch) = choice.and_then(|i| branches.get(i)).cloned()
                    && let Some(browser) = self.app.browser.as_mut()
                {
                    browser.set_branch(branch);
                    self.load_entries();
                }
            }
            _ => {}
        }
    }

    /// Creates the repository on GitHub, adds it as `origin` and pushes.
    fn publish(&mut self, name: &str, visibility: Visibility, description: String) {
        let new = NewRepository {
            name: name.to_owned(),
            visibility,
            description,
            contents: Contents::Empty {
                readme: false,
                gitignore: None,
                license: None,
                clone: false,
            },
        };
        let branch = self
            .app
            .local
            .snapshot
            .as_ref()
            .and_then(|s| s.status.branch.clone());
        self.create_then_connect(&new, branch);
    }

    /// Creates an empty repository on GitHub; once it exists, asks where
    /// `origin` should point and then pushes `push` there.
    fn create_then_connect(&mut self, new: &NewRepository, push: Option<String>) {
        let cmd = repo::create(new);
        self.app.set_status(StatusKind::Info, format!("$ {cmd} …"));
        let gh = self.gh.clone();
        let name = new.name.clone();
        self.spawn_load(move || {
            let result = gh
                .capture(&cmd)
                .map_err(|err| err.to_string())
                .and_then(|out| {
                    let url = out
                        .trim()
                        .lines()
                        .last()
                        .unwrap_or_default()
                        .trim()
                        .to_owned();
                    if url.starts_with("http") {
                        Ok(url)
                    } else {
                        Err(format!("Created {name}, but gh didn't say where: {out}"))
                    }
                });
            Message::RepoCreated { result, push }
        });
    }

    /// Sets `origin` to the address picked (and pushes), or asks for
    /// another one.
    fn origin_chosen(&mut self, addresses: &[String], push: Option<String>, choice: Option<usize>) {
        let exists = self.has_origin();
        if let Some(url) = choice.and_then(|i| addresses.get(i)) {
            let job = local_view::set_remote_job("origin", url, exists, push.as_deref());
            self.run_git(job);
            return;
        }
        let mut dialog = local_view::remote_dialog("origin", &addresses[0], exists);
        dialog.purpose = Purpose::SetRemote {
            name: "origin".to_owned(),
            exists,
            push,
        };
        self.app.dialog = Some(dialog);
    }

    /// Whether the local repository already has an `origin` remote.
    fn has_origin(&self) -> bool {
        self.app
            .local
            .snapshot
            .as_ref()
            .is_some_and(|s| s.remotes.iter().any(|r| r.name == "origin"))
    }

    /// Asks where `origin` should point now that the repository exists.
    fn repo_created(&mut self, result: std::result::Result<String, String>, push: Option<String>) {
        let url = match result {
            Ok(url) => url,
            Err(err) => return self.app.set_status(StatusKind::Error, err),
        };
        self.load_repos();
        let https = format!("{}.git", url.trim_end_matches(".git"));
        let mut addresses = vec![https.clone()];
        let mut choices = vec![Choice::new(https, "HTTPS: works with gh's login")];
        if let Some(ssh) = crate::local::ssh_url(&url) {
            addresses.push(ssh.clone());
            choices.push(Choice::new(ssh, "SSH: needs an SSH key on GitHub"));
        }
        choices.push(Choice::new(
            "Another address…",
            "type the remote URL yourself",
        ));
        let what = if push.is_some() {
            "then push"
        } else {
            "push later with P"
        };
        self.app
            .set_status(StatusKind::Success, format!("Created {url}"));
        self.app.dialog = Some(Dialog::pick(
            format!("Set origin to ({what})"),
            choices,
            0,
            Purpose::OriginChoice(addresses, push),
        ));
    }

    fn ask_release_notes(&mut self, tag: String) {
        self.app.dialog = Some(Dialog::pick(
            format!("Release {tag}: notes"),
            vec![
                Choice::new("Generate them", "from merged pull requests and commits"),
                Choice::new("Write them now", ""),
                Choice::new("No notes", ""),
            ],
            0,
            Purpose::ReleaseNotes(tag),
        ));
    }

    fn create_release(&mut self, tag: &str, notes: Notes) {
        let new = NewRelease {
            tag: tag.to_owned(),
            title: None,
            notes,
            target: None,
            draft: false,
            prerelease: false,
            files: Vec::new(),
        };
        self.background(
            release::create(&new),
            format!("Published {tag}"),
            Some(Section::Releases),
        );
    }

    /// `s`: commit everything (asking for a message), pull, and push.
    fn sync(&mut self) {
        let Some(snapshot) = self.app.local.snapshot.as_ref() else {
            self.app.set_status(
                StatusKind::Info,
                "Sync needs a git repository in this folder",
            );
            return;
        };
        let files = &snapshot.status.files;
        self.app.dialog = Some(if files.is_empty() {
            let branch = snapshot.status.branch.clone().unwrap_or_default();
            Dialog::confirm("Sync", format!("Pull and push {branch}?"), Purpose::Sync)
        } else {
            let changes: Vec<crate::git::Change> = files
                .iter()
                .map(|f| crate::git::Change {
                    code: format!("{}{}", f.staged, f.unstaged),
                    path: f.path.clone(),
                })
                .collect();
            let message = crate::git::suggested_message(&changes);
            Dialog::commit(
                format!("Sync: commit {} changed files, pull, push", files.len()),
                &message,
                Purpose::SyncCommit,
            )
        });
    }

    fn sync_job(&self, commit: Option<(String, String)>) -> GitJob {
        let mut steps: Vec<Vec<String>> = Vec::new();
        let own = |args: &[&str]| args.iter().map(|&a| a.to_owned()).collect::<Vec<_>>();
        if let Some((summary, body)) = commit {
            steps.push(own(&["add", "--all"]));
            let mut args = own(&["commit", "-m", &summary]);
            if !body.is_empty() {
                args.extend(own(&["-m", &body]));
            }
            steps.push(args);
        }
        let has_upstream = self
            .app
            .local
            .snapshot
            .as_ref()
            .is_some_and(|s| s.status.upstream.is_some());
        if has_upstream {
            steps.push(own(&["pull", "--rebase", "--autostash"]));
        }
        steps.extend(self.app.local.push(false).steps);
        GitJob {
            steps,
            success: "In sync with GitHub".to_owned(),
            recover: Recover::Nothing,
        }
    }

    /// Runs `job` in the background, then reports and rereads the repository.
    fn run_git(&mut self, job: GitJob) {
        let Some(git) = self.app.local.git.clone().or_else(|| {
            // `git init` runs where super-git was started.
            std::env::current_dir().ok().map(|root| Git { root })
        }) else {
            return;
        };
        self.app
            .set_status(StatusKind::Info, format!("$ {} …", job.summary()));
        self.spawn_load(move || {
            let mut result = Ok(job.success.clone());
            for step in &job.steps {
                let outcome = match step.first().map(String::as_str) {
                    Some("!ignore") => append_to_gitignore(&git, &step[1..]),
                    _ => git.run(step).map(drop),
                };
                if let Err(err) = outcome {
                    result = Err(err);
                    break;
                }
            }
            Message::GitDone { job, result }
        });
    }

    fn git_done(&mut self, job: &GitJob, result: std::result::Result<String, String>) {
        if self.app.local.git.is_none() {
            // A `git init` may just have made this a repository.
            self.app.local.git = std::env::current_dir().ok().and_then(|d| Git::open(&d));
        }
        self.load_local();
        match result {
            Ok(text) => {
                self.app.set_status(StatusKind::Success, text);
                if job
                    .steps
                    .iter()
                    .any(|s| s.first().is_some_and(|c| c == "push"))
                {
                    self.load_pull_requests();
                }
            }
            Err(err) => {
                let rejected = ["[rejected]", "fetch first", "non-fast-forward"]
                    .iter()
                    .any(|m| err.contains(m));
                let diverged = ["divergent", "reconcile"].iter().any(|m| err.contains(m));
                match job.recover {
                    Recover::ForcePush if rejected => {
                        self.app.dialog = Some(Dialog::danger(
                            "Push rejected",
                            "GitHub has commits you don't have.\nForce-push anyway (with lease), replacing them?\nPull first (p) to keep them.",
                            Purpose::ForcePush,
                        ));
                    }
                    Recover::PullHow if diverged => {
                        self.app.dialog = Some(Dialog::pick(
                            "Your branch and its upstream have diverged",
                            vec![
                                Choice::new("Merge", "add a merge commit"),
                                Choice::new("Rebase", "replay your commits on top"),
                            ],
                            0,
                            Purpose::PullHow,
                        ));
                    }
                    _ => self.app.set_status(StatusKind::Error, err),
                }
            }
        }
    }

    fn load_local(&mut self) {
        let Some(git) = self.app.local.git.clone() else {
            return;
        };
        self.app.local.loading = true;
        self.last_local_load = Instant::now();
        self.spawn_load(move || Message::Local(git.snapshot()));
    }

    /// Rereads the repository now and then while the Local section shows,
    /// and loads the preview for the selection.
    fn refresh_local(&mut self) {
        let visible = self.app.section == Section::Local
            && self.app.pr_form.is_none()
            && self.app.viewer.is_none()
            && self.app.run_pane.is_none()
            && self.app.checks.is_none()
            && self.app.browser.is_none()
            && !self.app.search.open;
        if !visible {
            return;
        }
        if self.app.dialog.is_none()
            && !self.app.local.loading
            && self.last_local_load.elapsed() >= LOCAL_REFRESH
        {
            self.load_local();
        }
        let Some(key) = self.app.local.wanted_preview() else {
            return;
        };
        if self.app.local.preview.key.as_ref() == Some(&key) {
            return;
        }
        if !matches!(&self.app.local.preview.key, Some(k) if same_kind(k, &key)) {
            self.app.local.preview.scroll = 0;
        }
        self.app.local.preview.key = Some(key.clone());
        let Some(git) = self.app.local.git.clone() else {
            return;
        };
        self.spawn_load(move || {
            let result = preview(&git, &key);
            Message::LocalPreview { key, result }
        });
    }

    /// Opens the Local preview in the viewer.
    fn show_preview(&mut self) {
        let title = self.app.local.preview_title();
        let lines = match &self.app.local.preview.lines {
            Some(Ok(lines)) => lines.clone(),
            _ => return,
        };
        let request = self.app.open_viewer(title);
        if let Some(viewer) = self.app.viewer.as_mut() {
            viewer.finish(request, Ok(lines), None);
        }
    }

    /// Runs `git <text>` in the repository and shows its output.
    fn show_git_output(&mut self, text: &str) {
        let root = self
            .app
            .local
            .git
            .as_ref()
            .map(|g| g.root.clone())
            .or_else(|| std::env::current_dir().ok());
        let Some(root) = root else {
            return;
        };
        let git = Git { root };
        let mut args = vec!["-c".to_owned(), "color.ui=always".to_owned()];
        args.extend(split_args(text));
        let request = self.app.open_viewer(format!("$ git {text}"));
        self.spawn_load(move || Message::Viewer {
            request,
            result: git.run(&args).map(|out| ansi::to_lines(&out)),
            mark: None,
        });
        self.load_local();
    }

    fn load_checks(&mut self) {
        let Some(pane) = self.app.checks.as_mut() else {
            return;
        };
        pane.loading = true;
        self.last_checks_load = Instant::now();
        let number = pane.number;
        let gh = self.gh.clone();
        self.spawn_load(move || Message::Checks {
            number,
            result: Box::new(gh.pull_request(number)),
        });
    }

    /// Keeps the checks pane live, and reports when the checks finish.
    fn refresh_checks(&mut self) {
        let Some(pane) = self.app.checks.as_mut() else {
            return;
        };
        if let Some(state) = pane.just_finished.take() {
            let kind = if state == RunState::Success {
                StatusKind::Success
            } else {
                StatusKind::Error
            };
            let text = format!(
                "{} Checks on #{} finished: {}",
                state.symbol(),
                pane.number,
                state.label()
            );
            self.app.set_status(kind, text);
            self.load_pull_requests();
            return;
        }
        if pane.is_live() && !pane.loading && self.last_checks_load.elapsed() >= CHECKS_REFRESH {
            self.load_checks();
        }
    }

    fn open_url(&mut self, url: &str) {
        let program = if cfg!(target_os = "macos") {
            "open"
        } else if cfg!(windows) {
            "explorer"
        } else {
            "xdg-open"
        };
        let started = std::process::Command::new(program)
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match started {
            Ok(_) => self
                .app
                .set_status(StatusKind::Info, format!("Opened {url}")),
            Err(err) => self
                .app
                .set_status(StatusKind::Error, format!("Couldn't open {url}: {err}")),
        }
    }

    /// Reloads the visible section.
    fn refresh(&mut self) {
        self.reload(self.app.section);
    }

    /// Reloads `section`'s list.
    fn reload(&mut self, section: Section) {
        match section {
            Section::Local => {
                self.load_local();
                // It may just have been published.
                if self.app.repo.is_none() {
                    self.load_repo();
                }
            }
            Section::PullRequests => self.load_pull_requests(),
            Section::Issues => self.load_issues(),
            Section::Actions => self.reload_runs(),
            Section::Releases => {
                self.app.release_details = None;
                self.load_releases();
            }
            Section::Repos => self.load_repos(),
        }
    }

    /// Reloads runs, and the jobs pane if it is open.
    fn reload_runs(&mut self) {
        self.load_runs();
        if let Some(run_id) = self.app.run_needing_jobs() {
            self.load_jobs(run_id);
        }
    }

    /// Keeps the Actions view live while runs are queued or running.
    fn refresh_live_runs(&mut self) {
        let due = self.last_runs_load.elapsed() >= LIVE_REFRESH;
        if due
            && self.app.section == Section::Actions
            && !self.app.runs.loading
            && self.app.has_active_runs()
        {
            self.reload_runs();
        }
    }

    /// Keeps the run pane live while its run is going, and reports when it
    /// finishes.
    fn refresh_run_pane(&mut self) {
        let Some(pane) = self.app.run_pane.as_mut() else {
            return;
        };
        if let Some(state) = pane.just_finished.take() {
            let kind = match state {
                run::RunState::Success => StatusKind::Success,
                run::RunState::Failure => StatusKind::Error,
                _ => StatusKind::Info,
            };
            let text = format!("{} Run finished: {}", state.symbol(), state.label());
            self.app.set_status(kind, text);
            self.reload_runs();
            return;
        }
        if pane.is_live() && !pane.loading && self.last_pane_load.elapsed() >= RUN_PANE_REFRESH {
            self.load_run_details();
        }
    }

    fn load_run_details(&mut self) {
        let Some(pane) = self.app.run_pane.as_mut() else {
            return;
        };
        pane.loading = true;
        self.last_pane_load = Instant::now();
        let run_id = pane.run_id;
        let gh = self.gh.clone();
        self.spawn_load(move || Message::RunDetails {
            run_id,
            result: Box::new(gh.run_details(run_id)),
        });
    }

    fn load_repo(&self) {
        let gh = self.gh.clone();
        self.spawn_load(move || Message::Repo(gh.repo()));
    }

    fn load_pull_requests(&mut self) {
        let request = self.app.prs.start_loading();
        let filter = self.app.pr_filter;
        let gh = self.gh.clone();
        self.spawn_load(move || Message::PullRequests {
            request,
            result: gh.pull_requests(filter, LIST_LIMIT),
        });
    }

    fn load_issues(&mut self) {
        let request = self.app.issues.start_loading();
        let filter = self.app.issue_filter;
        let gh = self.gh.clone();
        self.spawn_load(move || Message::Issues {
            request,
            result: gh.issues(filter, None, LIST_LIMIT),
        });
    }

    fn load_runs(&mut self) {
        self.last_runs_load = Instant::now();
        let request = self.app.runs.start_loading();
        let query = RunQuery {
            filter: self.app.run_filter,
            limit: LIST_LIMIT,
            ..RunQuery::default()
        };
        let gh = self.gh.clone();
        self.spawn_load(move || Message::Runs {
            request,
            result: gh.runs(&query),
        });
    }

    fn load_repos(&mut self) {
        let request = self.app.repos.start_loading();
        let filter: RepoFilter = self.app.repo_filter;
        let gh = self.gh.clone();
        self.spawn_load(move || Message::Repos {
            request,
            result: gh.repositories(None, filter, LIST_LIMIT),
        });
    }

    fn load_releases(&mut self) {
        let request = self.app.releases.start_loading();
        let gh = self.gh.clone();
        self.spawn_load(move || Message::Releases {
            request,
            result: gh.releases(LIST_LIMIT),
        });
    }

    fn load_release_details(&self, tag: String) {
        let gh = self.gh.clone();
        self.spawn_load(move || {
            let result = Box::new(gh.release(Some(&tag)));
            Message::ReleaseDetails { tag, result }
        });
    }

    fn load_entries(&mut self) {
        let Some(browser) = self.app.browser.as_mut() else {
            return;
        };
        let request = browser.entries.start_loading();
        let (repo, path, branch) = (
            browser.repo.clone(),
            browser.path.clone(),
            browser.branch.clone(),
        );
        let gh = self.gh.clone();
        self.spawn_load(move || {
            let branch = match branch {
                Some(branch) => Ok(branch),
                None => gh.default_branch_of(&repo),
            };
            match branch {
                Ok(branch) => Message::Entries {
                    request,
                    result: gh.contents(&repo, &path, &branch),
                    branch: Some(branch),
                },
                Err(err) => Message::Entries {
                    request,
                    branch: None,
                    result: Err(err),
                },
            }
        });
    }

    fn download_file(&mut self, repo: String, path: String, branch: String) {
        self.app
            .set_status(StatusKind::Info, format!("Downloading {path}…"));
        let gh = self.gh.clone();
        self.spawn_load(move || {
            let result = gh.file(&repo, &path, &branch);
            Message::File { path, result }
        });
    }

    fn load_jobs(&self, run_id: u64) {
        let gh = self.gh.clone();
        self.spawn_load(move || Message::Jobs {
            run_id,
            result: gh.jobs(run_id),
        });
    }

    /// Runs `load` on a background thread and delivers its message.
    fn spawn_load(&self, load: impl FnOnce() -> Message + Send + 'static) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            // The receiver only disappears when the dashboard has exited.
            let _ = tx.send(load());
        });
    }
}

/// A run's whole log, or only its failed steps (`view`), formatted.
///
/// `gh run view --log` fails outright when any job has no stored log (a job
/// cancelled before it started); the log is then put together job by job.
fn run_log<R: Runner>(
    gh: &Gh<R>,
    id: u64,
    view: RunView,
) -> std::result::Result<Vec<Line<'static>>, String> {
    let failed_only = view == RunView::FailedLogs;
    match gh.capture(&run::view(id, view)) {
        Ok(log) if failed_only && log.trim().is_empty() => {
            // A run can fail without a failed step: show everything instead.
            let note = "No step failed (a job may have been cancelled); this is the whole log.";
            let mut lines = vec![Line::from(note).yellow(), Line::default()];
            lines.extend(run_log(gh, id, RunView::FullLogs)?);
            Ok(lines)
        }
        Ok(log) => Ok(logs::format(&log)),
        Err(err) => logs_by_job(gh, id, failed_only).ok_or_else(|| err.to_string()),
    }
}

/// The logs of a run's finished jobs (only the failed ones if
/// `failed_only` and any failed), one after another. `None` if the run
/// can't be read.
fn logs_by_job<R: Runner>(gh: &Gh<R>, id: u64, failed_only: bool) -> Option<Vec<Line<'static>>> {
    let jobs = gh.run_details(id).ok()?.jobs;
    let failed = |job: &&run::Job| job.state() == run::RunState::Failure;
    let any_failed = jobs.iter().any(|job| failed(&job));
    let mut lines = Vec::new();
    for job in jobs
        .iter()
        .filter(|job| !failed_only || !any_failed || failed(job))
    {
        if !lines.is_empty() {
            lines.push(Line::default());
        }
        lines.push(Line::from(vec![
            Span::raw("━━ ").cyan(),
            Span::raw(job.name.clone()).cyan().bold(),
            Span::raw(format!("  {}", job.state().label())).dark_gray(),
        ]));
        match gh.job_log(job.database_id) {
            Ok(log) => lines.extend(logs::format(&log)),
            Err(_) => lines.push(
                Line::from("No log was kept for this job.")
                    .dark_gray()
                    .italic(),
            ),
        }
    }
    Some(lines)
}

/// Adds the issue or PR's repository to `cmd`.
fn in_repo(cmd: GhCommand, hit: &IssueHit) -> GhCommand {
    cmd.flag("--repo", &hit.repository.name_with_owner)
}

/// `text` with line numbers, for when `bat` is not installed.
fn numbered(text: &str) -> Vec<Line<'static>> {
    let lines: Vec<&str> = text.lines().collect();
    let width = lines.len().to_string().len();
    lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let mut styled = ansi::to_line(line);
            styled
                .spans
                .insert(0, Span::raw(format!("{:>width$} │ ", i + 1)).dark_gray());
            styled
        })
        .collect()
}

/// The folder super-git was started in, for messages.
fn current_dir_label() -> String {
    std::env::current_dir().map_or_else(
        |_| "the current folder".to_owned(),
        |d| d.display().to_string(),
    )
}

/// Whether two previews show the same kind of thing (so scrolling is kept).
fn same_kind(a: &PreviewKey, b: &PreviewKey) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b) && a == b
}

/// Loads the Local preview for `key`.
fn preview(git: &Git, key: &PreviewKey) -> std::result::Result<Vec<Line<'static>>, String> {
    const LOG_FORMAT: &str =
        "--format=%C(yellow)%h%C(reset)%C(auto)%d%C(reset) %s %C(dim)· %an, %ar%C(reset)";
    let out = match key {
        PreviewKey::Graph => git.run(&[
            "log",
            "--graph",
            "--all",
            "--color=always",
            LOG_FORMAT,
            "-n",
            "300",
        ])?,
        PreviewKey::File(file) => {
            let diff = git.file_diff(file);
            if diff.trim().is_empty() {
                format!("No text changes to show for {}.", file.path)
            } else {
                diff
            }
        }
        PreviewKey::Branch(name) => git.run(&[
            "log",
            "--graph",
            "--color=always",
            LOG_FORMAT,
            "-n",
            "200",
            name.as_str(),
            "--",
        ])?,
        PreviewKey::Commit(hash) => git.run(&[
            "show",
            "--color=always",
            "--stat",
            "--patch",
            "--format=%C(yellow)commit %H%C(reset)%C(auto)%d%C(reset)%nAuthor: %an <%ae>%nDate:   %ad%n%n%w(0,4,4)%B",
            hash.as_str(),
        ])?,
        PreviewKey::Stash(name) => git.run(&["stash", "show", "--color=always", "--patch", name.as_str()])?,
    };
    Ok(ansi::to_lines(&out))
}

/// The commits on `head` that `base` (on GitHub, if known there) lacks,
/// and a preview of them and the changed files.
fn compare(
    git: &Git,
    head: &str,
    base: &str,
    remote_branches: &[String],
) -> std::result::Result<Comparison, String> {
    let base_ref = if remote_branches.iter().any(|b| b == base) {
        format!("origin/{base}")
    } else {
        base.to_owned()
    };
    let range = format!("{base_ref}..{head}");
    let log = git.run(&["log", "--reverse", "--format=%s%x1f%b%x1e", &range])?;
    let commits: Vec<PrCommit> = log
        .split('\x1e')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            let (subject, body) = entry.split_once('\x1f').unwrap_or((entry, ""));
            PrCommit {
                subject: subject.to_owned(),
                body: body.trim().to_owned(),
            }
        })
        .collect();
    let mut text = git.run(&[
        "log",
        "--color=always",
        "--format=%C(yellow)%h%C(reset) %s %C(dim)· %an, %ar%C(reset)",
        &range,
    ])?;
    let stat = git.run(&[
        "diff",
        "--color=always",
        "--stat=120",
        &format!("{base_ref}...{head}"),
    ])?;
    if !stat.trim().is_empty() {
        text.push('\n');
        text.push_str(&stat);
    }
    Ok(Comparison {
        commits,
        preview: ansi::to_lines(&text),
    })
}

/// Adds `paths` to the repository's `.gitignore`.
fn append_to_gitignore(git: &Git, paths: &[String]) -> std::result::Result<(), String> {
    let file = git.root.join(".gitignore");
    let mut text = std::fs::read_to_string(&file).unwrap_or_default();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    for path in paths {
        let _ = writeln!(text, "/{path}");
    }
    std::fs::write(&file, text).map_err(|err| format!("Couldn't write .gitignore: {err}"))
}

/// Splits a command line into arguments, honoring quotes and backslashes.
fn split_args(line: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_word = false;
    let mut quote = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (None, '\'' | '"') => {
                quote = Some(c);
                in_word = true;
            }
            (Some(q), c) if c == q => quote = None,
            (Some('"') | None, '\\') => {
                if let Some(next) = chars.next() {
                    current.push(next);
                    in_word = true;
                }
            }
            (None, c) if c.is_whitespace() => {
                if in_word {
                    args.push(std::mem::take(&mut current));
                    in_word = false;
                }
            }
            (_, c) => {
                current.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        args.push(current);
    }
    // `gh pr list` and `pr list` both work.
    if args.first().is_some_and(|a| a == "gh" || a == "git") {
        args.remove(0);
    }
    args
}

/// Puts `text` on the clipboard with the OSC 52 escape sequence, which
/// most terminals (and tmux with `set-clipboard on`) understand.
fn copy_to_clipboard(text: &str) {
    let mut stdout = std::io::stdout();
    let _ = write!(stdout, "\x1b]52;c;{}\x07", base64(text.as_bytes()));
    let _ = stdout.flush();
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(TABLE[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn split_args_should_honor_quotes() {
        assert_eq!(
            split_args(r#"gh issue create --title "Fix it" --body 'a b' x\ y"#),
            [
                "issue", "create", "--title", "Fix it", "--body", "a b", "x y"
            ]
        );
    }

    #[test]
    fn base64_should_pad() {
        assert_eq!(base64(b"abcd"), "YWJjZA==");
        assert_eq!(base64(b"abc"), "YWJj");
    }
}
