//! The interactive dashboard: pull requests and GitHub Actions runs.
//!
//! `gh` calls that only fetch data run on background threads and report back
//! over a channel, so the UI never freezes. Actions that need the terminal
//! (checkout, merge prompts, the pager) suspend the dashboard while they run.

mod app;
mod browser;
mod ui;

use std::io::{self, BufRead, Write};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{EnterAlternateScreen, enable_raw_mode};

use crate::cli::RunOptions;
use crate::commands;
use crate::error::{Error, Result};
use crate::gh::auth::Account;
use crate::gh::contents;
use crate::gh::issue;
use crate::gh::release;
use crate::gh::repo::{self, RepoFilter};
use crate::gh::run::{self, RunQuery, RunView};
use crate::gh::{Gh, GhCommand, Runner, pr};
use app::{
    Action, App, IssueAction, Message, PrAction, ReleaseAction, RepoAction, RunAction, Section,
    StatusKind,
};
use browser::{Browser, BrowserAction};

/// How many PRs or runs the dashboard loads per list.
const LIST_LIMIT: u32 = 100;

/// How long to wait for input before checking for background results.
const TICK: Duration = Duration::from_millis(100);

/// How often to reload runs while some are still queued or running.
const LIVE_REFRESH: Duration = Duration::from_secs(10);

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
    dashboard.load_repo();
    dashboard.refresh();
    start(dashboard)
}

/// Opens the file browser on its own for `repo` (`OWNER/NAME`), at `branch`
/// or the default branch. Quitting it exits.
///
/// # Errors
/// Fails if the terminal cannot be used.
pub fn browse<R>(gh: &Gh<R>, account: Account, repo: String, branch: Option<String>) -> Result<()>
where
    R: Runner + Clone + Send + 'static,
{
    let mut dashboard = Dashboard::new(gh.clone());
    dashboard.app.account = Some(account.login);
    dashboard.app.browser = Some(Browser::new(repo, branch, true));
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
        }
    }

    fn run(mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        while !self.app.should_quit {
            terminal.draw(|frame| ui::draw(frame, &mut self.app))?;
            while let Ok(message) = self.rx.try_recv() {
                match message {
                    Message::File { path, save, result } => {
                        self.file_arrived(&path, save, result, terminal)?;
                    }
                    message => self.app.apply(message),
                }
            }
            if event::poll(TICK)?
                && let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
            {
                let action = self.app.handle_key(key);
                self.perform(action, terminal)?;
            }
            if let Some(run_id) = self.app.jobs_to_load() {
                self.load_jobs(run_id);
            }
            if let Some(tag) = self.app.release_details_to_load() {
                self.load_release_details(tag);
            }
            self.refresh_live_runs();
        }
        Ok(())
    }

    fn perform(&mut self, action: Action, terminal: &mut DefaultTerminal) -> Result<()> {
        match action {
            Action::None => {}
            Action::Refresh => self.refresh(),
            Action::SwitchAccount => self.switch_account(terminal)?,
            Action::Browser(action) => self.browser_action(action, terminal)?,
            Action::Sync => {
                let title = format!("Sync {}", current_dir_label());
                let result = suspended(terminal, &title, Pause::Yes, || {
                    commands::sync::run(&self.gh, None, RunOptions::default(), true)
                })?;
                self.report(result, "In sync with GitHub".to_owned());
                self.load_pull_requests();
            }
            Action::Pr(action, number) => self.pr_action(action, number, terminal)?,
            Action::Issue(action, number) => self.issue_action(action, number, terminal)?,
            Action::Release(action, tag) => self.release_action(action, &tag, terminal)?,
            Action::NewRelease => {
                let result = suspended(terminal, "New release", Pause::Yes, || {
                    commands::release::new_interactive(&self.gh)
                })?;
                self.report(result, "Release created".to_owned());
                self.load_releases();
            }
            Action::NewIssue => {
                let result = suspended(terminal, "New issue", Pause::Yes, || {
                    commands::issue::new_interactive(&self.gh)
                })?;
                self.report(result, "Issue created".to_owned());
                self.load_issues();
            }
            Action::Run(action, id) => self.run_action(action, id, terminal)?,
            Action::Repo(action, name) => self.repo_action(action, &name, terminal)?,
        }
        Ok(())
    }

    fn pr_action(
        &mut self,
        action: PrAction,
        number: u64,
        terminal: &mut DefaultTerminal,
    ) -> Result<()> {
        match action {
            PrAction::Open => self.open_in_browser(&pr::view(number, true)),
            PrAction::Checkout => {
                let result = self.run_in_terminal(terminal, &pr::checkout(number))?;
                self.report(result, format!("Checked out #{number}"));
            }
            PrAction::View => {
                let result = self.run_in_terminal(terminal, &pr::view(number, false))?;
                self.report_errors(result);
            }
            PrAction::Merge => {
                let title = format!("Merging #{number}");
                let result = suspended(terminal, &title, Pause::Yes, || {
                    commands::pr::merge_number(&self.gh, number)
                })?;
                self.report(result, format!("Merge of #{number} finished"));
                self.load_pull_requests();
            }
            PrAction::Diff => {
                let diff = commands::with_pager(&self.gh, pr::diff(number, false));
                let result = self.run_in_terminal(terminal, &diff)?;
                self.report_errors(result);
            }
            PrAction::WatchChecks => {
                let result = self.run_in_terminal(terminal, &pr::watch_checks(number))?;
                self.report(result, format!("All checks on #{number} passed"));
                self.load_pull_requests();
            }
            PrAction::Review => {
                let result = suspended(terminal, &format!("Review #{number}"), Pause::Yes, || {
                    commands::pr::review(&self.gh, Some(number), None, None, RunOptions::default())
                })?;
                self.report(result, format!("Reviewed #{number}"));
                self.load_pull_requests();
            }
            PrAction::Comment => {
                let result = suspended(
                    terminal,
                    &format!("Comment on #{number}"),
                    Pause::Yes,
                    || commands::pr::comment(&self.gh, Some(number), None, RunOptions::default()),
                )?;
                self.report(result, format!("Commented on #{number}"));
            }
        }
        Ok(())
    }

    fn issue_action(
        &mut self,
        action: IssueAction,
        number: u64,
        terminal: &mut DefaultTerminal,
    ) -> Result<()> {
        let no_options = RunOptions::default();
        let (result, success) = match action {
            IssueAction::Open => {
                self.open_in_browser(&issue::view(number, false, true));
                return Ok(());
            }
            IssueAction::View => {
                let result = self.run_in_terminal(terminal, &issue::view(number, true, false))?;
                self.report_errors(result);
                return Ok(());
            }
            IssueAction::Comment => {
                let result = suspended(
                    terminal,
                    &format!("Comment on #{number}"),
                    Pause::Yes,
                    || commands::issue::comment(&self.gh, Some(number), None, no_options),
                )?;
                (result, format!("Commented on #{number}"))
            }
            IssueAction::Close => {
                let result = suspended(terminal, &format!("Close #{number}"), Pause::Yes, || {
                    commands::issue::close(&self.gh, Some(number), None, None, no_options)
                })?;
                (result, format!("Closed #{number}"))
            }
            IssueAction::Reopen => {
                let result = suspended(terminal, &format!("Reopen #{number}"), Pause::Yes, || {
                    commands::issue::reopen(&self.gh, Some(number), no_options)
                })?;
                (result, format!("Reopened #{number}"))
            }
        };
        self.report(result, success);
        self.load_issues();
        Ok(())
    }

    fn run_action(
        &mut self,
        action: RunAction,
        id: u64,
        terminal: &mut DefaultTerminal,
    ) -> Result<()> {
        match action {
            RunAction::View(RunView::Web) => self.open_in_browser(&run::view(id, RunView::Web)),
            RunAction::View(view) => {
                let result = self.run_in_terminal(terminal, &run::view(id, view))?;
                self.report_errors(result);
            }
            RunAction::Watch => {
                let result = self.run_in_terminal(terminal, &run::watch(id))?;
                self.report(result, "Run finished successfully".to_owned());
                self.reload_runs();
            }
            RunAction::Rerun(state) => {
                let result = suspended(terminal, "Rerun workflow run", Pause::Yes, || {
                    commands::run::rerun_known(&self.gh, id, state)
                })?;
                self.report(result, "Rerun requested".to_owned());
                self.reload_runs();
            }
            RunAction::Cancel => {
                let result = suspended(terminal, "Cancel workflow run", Pause::Yes, || {
                    commands::run::cancel(&self.gh, Some(id), RunOptions::default())
                })?;
                self.report(result, "Cancellation requested".to_owned());
                self.reload_runs();
            }
        }
        Ok(())
    }

    fn release_action(
        &mut self,
        action: ReleaseAction,
        tag: &str,
        terminal: &mut DefaultTerminal,
    ) -> Result<()> {
        match action {
            ReleaseAction::Open => self.open_in_browser(&release::view(tag, true)),
            ReleaseAction::View => {
                let result = self.run_in_terminal(terminal, &release::view(tag, false))?;
                self.report_errors(result);
            }
            ReleaseAction::Download => {
                let title = format!("Download from {tag} (into {})", current_dir_label());
                let result = suspended(terminal, &title, Pause::Yes, || {
                    commands::release::download(&self.gh, Some(tag.to_owned()), None, None)
                })?;
                self.report(result, format!("Downloaded from {tag}"));
            }
            ReleaseAction::Delete => {
                let result = suspended(
                    terminal,
                    &format!("Delete release {tag}"),
                    Pause::Yes,
                    || {
                        commands::release::delete(
                            &self.gh,
                            Some(tag.to_owned()),
                            None,
                            RunOptions::default(),
                        )
                    },
                )?;
                if result.is_ok() {
                    self.app.release_details = None;
                    self.load_releases();
                }
                self.report(result, format!("Deleted release {tag}"));
            }
        }
        Ok(())
    }

    fn repo_action(
        &mut self,
        action: RepoAction,
        name: &str,
        terminal: &mut DefaultTerminal,
    ) -> Result<()> {
        match action {
            RepoAction::Open => self.open_in_browser(&repo::view(Some(name), true)),
            RepoAction::View => {
                let result = self.run_in_terminal(terminal, &repo::view(Some(name), false))?;
                self.report_errors(result);
            }
            RepoAction::Clone => {
                let title = format!("Cloning {name} into {}", current_dir_label());
                let result = suspended(terminal, &title, Pause::Yes, || {
                    commands::repo::clone_named(&self.gh, name)
                })?;
                self.report(result, format!("Cloned {name}"));
            }
        }
        Ok(())
    }

    fn browser_action(
        &mut self,
        action: BrowserAction,
        terminal: &mut DefaultTerminal,
    ) -> Result<()> {
        let Some(browser) = self.app.browser.as_ref() else {
            return Ok(());
        };
        let repo = browser.repo.clone();
        let branch = browser.branch.clone().unwrap_or_default();
        match action {
            BrowserAction::Load => self.load_entries(),
            BrowserAction::View(_) | BrowserAction::Save(_) if branch.is_empty() => {
                self.app.set_status(StatusKind::Info, "Still loading…");
            }
            BrowserAction::View(path) => self.load_file(repo, path, branch, false),
            BrowserAction::Save(path) => self.load_file(repo, path, branch, true),
            BrowserAction::Open(path) => {
                self.open_in_browser(&contents::open_in_browser(&repo, &path, &branch));
            }
            BrowserAction::SwitchBranch => {
                let result =
                    suspended(terminal, &format!("Branches of {repo}"), Pause::No, || {
                        pick_branch(&self.gh, &repo, &branch)
                    })?;
                match result {
                    Ok(chosen) => {
                        if let Some(browser) = self.app.browser.as_mut() {
                            browser.set_branch(chosen);
                        }
                        self.load_entries();
                    }
                    Err(err) => self.report_errors(Err(err)),
                }
            }
            BrowserAction::None | BrowserAction::Close | BrowserAction::Notice(_) => {}
        }
        Ok(())
    }

    /// Shows a fetched file in a pager, or saves it into the current folder.
    fn file_arrived(
        &mut self,
        path: &str,
        save: bool,
        result: std::result::Result<Vec<u8>, crate::gh::GhError>,
        terminal: &mut DefaultTerminal,
    ) -> Result<()> {
        let bytes = match result {
            Ok(bytes) => bytes,
            Err(err) => {
                self.app.set_status(StatusKind::Error, err.to_string());
                return Ok(());
            }
        };
        let name = path.rsplit('/').next().unwrap_or(path);
        if save {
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
            return Ok(());
        }
        if contents::is_binary(&bytes) {
            self.app.set_status(
                StatusKind::Info,
                format!("{name} is a binary file; press d to download it"),
            );
            return Ok(());
        }
        let label = match self.app.browser.as_ref() {
            Some(browser) => format!("{}/{path}", browser.repo),
            None => path.to_owned(),
        };
        let result = view_text(terminal, name, &label, &bytes)?;
        // Clear "Opening …" now that the file has been shown.
        self.app.status = None;
        self.report_errors(result);
        Ok(())
    }

    fn switch_account(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        let result = suspended(terminal, "Switch GitHub account", Pause::No, || {
            commands::account::switch(&self.gh, None)
        })?;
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
            Err(err) => self.report_errors(Err(err)),
        }
        Ok(())
    }

    /// Runs a `gh` command with the terminal handed over, then waits for Enter.
    fn run_in_terminal(
        &self,
        terminal: &mut DefaultTerminal,
        cmd: &GhCommand,
    ) -> Result<Result<()>> {
        let result = suspended(terminal, &format!("$ {cmd}"), Pause::Yes, || {
            self.gh.run(cmd)
        })?;
        Ok(result.map_err(Error::from))
    }

    fn open_in_browser(&mut self, cmd: &GhCommand) {
        match self.gh.spawn(cmd) {
            Ok(()) => self.app.set_status(StatusKind::Info, format!("$ {cmd}")),
            Err(err) => self.app.set_status(StatusKind::Error, err.to_string()),
        }
    }

    fn report(&mut self, result: Result<()>, success: String) {
        match result {
            Ok(()) => self.app.set_status(StatusKind::Success, success),
            Err(err) => self.report_errors(Err(err)),
        }
    }

    fn report_errors(&mut self, result: Result<()>) {
        match result {
            Ok(()) => {}
            Err(Error::Cancelled) => self.app.set_status(StatusKind::Info, "Cancelled"),
            Err(err) => self.app.set_status(StatusKind::Error, err.to_string()),
        }
    }

    /// Reloads the visible section.
    fn refresh(&mut self) {
        match self.app.section {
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

    fn load_file(&mut self, repo: String, path: String, branch: String, save: bool) {
        let verb = if save { "Downloading" } else { "Opening" };
        self.app
            .set_status(StatusKind::Info, format!("{verb} {path}…"));
        let gh = self.gh.clone();
        self.spawn_load(move || {
            let result = gh.file(&repo, &path, &branch);
            Message::File { path, save, result }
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

/// The folder super-git was started in, for messages.
/// Lets the user choose one of `repo`'s branches, starting at `current`.
fn pick_branch<R: Runner>(gh: &Gh<R>, repo: &str, current: &str) -> Result<String> {
    let branches = gh.branches_of(repo)?;
    let start = branches.iter().position(|b| b == current).unwrap_or(0);
    Ok(inquire::Select::new("Browse branch:", branches)
        .with_starting_cursor(start)
        .prompt()?)
}

/// Shows text in `bat` (with syntax highlighting) or `less`, falling back to
/// printing it. `name` gives the file type; `label` is shown as its title.
fn view_text(
    terminal: &mut DefaultTerminal,
    name: &str,
    label: &str,
    bytes: &[u8],
) -> Result<Result<()>> {
    let dir = std::env::temp_dir().join(format!("super-git-view-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(name);
    std::fs::write(&file, bytes)?;
    let bat = ["bat", "batcat"].into_iter().find(|p| commands::on_path(p));
    let mut command = match bat {
        Some(bat) => {
            let mut command = std::process::Command::new(bat);
            command
                .args(["--paging=always", "--file-name", label])
                .arg(&file);
            Some(command)
        }
        None if commands::on_path("less") => {
            let mut command = std::process::Command::new("less");
            command
                .args(["-R", "-P", &format!("{label} (q to go back)")])
                .arg(&file);
            Some(command)
        }
        None => None,
    };
    let pause = if command.is_some() {
        Pause::No
    } else {
        Pause::Yes
    };
    let result = suspended(terminal, label, pause, || {
        if let Some(command) = command.as_mut() {
            command.status().map(|_| ())
        } else {
            println!("{}", String::from_utf8_lossy(bytes));
            Ok(())
        }
    })?;
    let _ = std::fs::remove_dir_all(&dir);
    Ok(result.map_err(Error::from))
}

fn current_dir_label() -> String {
    std::env::current_dir().map_or_else(
        |_| "the current folder".to_owned(),
        |d| d.display().to_string(),
    )
}

/// Whether to wait for Enter before returning to the dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pause {
    /// Wait, so the user can read `gh`'s output.
    Yes,
    /// Return at once, e.g. after a prompt whose answer is the result.
    No,
}

/// Hands the terminal to `f` (for `gh` output or prompts), optionally waits
/// for Enter, then restores the dashboard.
fn suspended<T>(
    terminal: &mut DefaultTerminal,
    title: &str,
    pause: Pause,
    f: impl FnOnce() -> T,
) -> io::Result<T> {
    ratatui::restore();
    println!("\n  {title}\n");
    let output = f();
    if pause == Pause::Yes {
        print!("\n  Press Enter to return to super-git…");
        io::stdout().flush()?;
        io::stdin().lock().read_line(&mut String::new())?;
    }

    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen)?;
    terminal.clear()?;
    Ok(output)
}
