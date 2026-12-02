//! Dashboard state and key handling, free of any terminal I/O.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::text::Line;
use ratatui::widgets::TableState;

use super::browser::{Browser, BrowserAction};
use super::checks_pane::ChecksPane;
use super::dialog::{Answer, Choice, Dialog, Outcome};
use super::local_view::{GitJob, LocalKey, LocalView, PreviewKey};
use super::pr_form::{Comparison, FormAction, PrForm};
use super::run_pane::RunPane;
use super::search::{HitAction, Results, Search, SearchAction};
use super::viewer::{Viewer, ViewerAction};
use crate::gh::auth::Account;
use crate::gh::contents::Entry;
use crate::gh::issue::{Issue, IssueFilter};
use crate::gh::pr::{MergeMethod, ReviewKind};
use crate::gh::pr::{PrFilter, PullRequest};
use crate::gh::release::{Release, ReleaseDetails};
use crate::gh::repo::Visibility;
use crate::gh::repo::{RepoFilter, Repository};
use crate::gh::run::{Job, RunDetails, RunFilter, RunState, RunView, WorkflowRun};
use crate::gh::{GhError, Repo};
use crate::local::{FileStatus, Operation, Remote, Snapshot};

/// The dashboard's top-level areas.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Section {
    /// The repository on disk: files, branches, commits, stashes.
    #[default]
    Local,
    /// Pull requests.
    PullRequests,
    /// Issues.
    Issues,
    /// GitHub Actions workflow runs.
    Actions,
    /// Releases.
    Releases,
    /// Your repositories.
    Repos,
}

impl Section {
    /// Every section, in tab order.
    pub const ALL: [Self; 6] = [
        Self::Local,
        Self::PullRequests,
        Self::Issues,
        Self::Actions,
        Self::Releases,
        Self::Repos,
    ];

    /// The tab label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Local => "Local",
            Self::PullRequests => "Pull requests",
            Self::Issues => "Issues",
            Self::Actions => "Actions",
            Self::Releases => "Releases",
            Self::Repos => "Repos",
        }
    }

    /// The section `offset` tabs away, stopping at the first and last.
    fn step(self, offset: isize) -> Self {
        let index = Self::ALL.iter().position(|&s| s == self).unwrap_or(0);
        let last = Self::ALL.len() - 1;
        Self::ALL[index.saturating_add_signed(offset).min(last)]
    }
}

/// How far `Ctrl-d` / `Ctrl-u` move the selection.
const HALF_PAGE: isize = 10;

/// What to do with a pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrAction {
    /// Check out its branch.
    Checkout,
    /// Show it with `gh pr view` in the terminal.
    View,
    /// Open it in the browser.
    Open,
    /// Start the interactive merge flow.
    Merge,
    /// Show the diff in the terminal.
    Diff,
    /// Leave a review.
    Review,
    /// Add a comment.
    Comment,
    /// Watch its checks until they finish.
    WatchChecks,
}

/// What to do with a workflow run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunAction {
    /// Show it (jobs pane, logs or browser).
    View(RunView),
    /// Follow it live in the run pane (or refresh the pane).
    Watch,
    /// Show the log of the job with this id.
    JobLog(u64),
    /// Rerun it; carries its state to decide what to offer.
    Rerun(RunState),
    /// Cancel it.
    Cancel,
}

/// What to do with an issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueAction {
    /// Show it with its comments in the terminal.
    View,
    /// Open it in the browser.
    Open,
    /// Add a comment.
    Comment,
    /// Close it.
    Close,
    /// Reopen it.
    Reopen,
}

/// What to do with a release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseAction {
    /// Show it in the terminal.
    View,
    /// Open it in the browser.
    Open,
    /// Download its files or source code.
    Download,
    /// Delete it (asks first, defaulting to no).
    Delete,
}

/// What to do with a repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoAction {
    /// Clone it into the current folder.
    Clone,
    /// Show its README in the terminal.
    View,
    /// Open it in the browser.
    Open,
}

/// What a dialog's answer is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Purpose {
    /// `git init` here.
    Init,
    /// Commit (staging everything first if `all`).
    Commit {
        /// Stage every change first.
        all: bool,
    },
    /// Add the staged changes to the last commit.
    Amend,
    /// Throw away a file's changes.
    Discard(FileStatus),
    /// Throw away every change.
    DiscardAll,
    /// Stash every change, under the name typed.
    StashAll,
    /// Delete a stash entry.
    StashDrop(String),
    /// Add a path to `.gitignore`.
    Ignore(String),
    /// Create a branch (at this commit, or the current one) and switch to it.
    NewBranch(Option<String>),
    /// Delete a branch.
    DeleteBranch {
        /// The branch.
        name: String,
        /// Even if it is not merged.
        force: bool,
    },
    /// Rename a branch.
    RenameBranch(String),
    /// Merge a branch into the current one.
    Merge(String),
    /// Rebase the current branch onto another.
    Rebase(String),
    /// Check out a commit (detached HEAD).
    CheckoutCommit(String),
    /// Revert a commit.
    Revert(String),
    /// Reset the branch to a commit (soft / mixed / hard).
    Reset(String),
    /// Tag a commit.
    Tag(String),
    /// Resolve a conflicted file.
    Resolve(String),
    /// Continue, abort or skip an unfinished operation.
    Operation(Operation),
    /// Force-push after a rejected push.
    ForcePush,
    /// Pull diverged branches by merging or rebasing.
    PullHow,
    /// Publish to GitHub: the name (`NAME` or `ORG/NAME`).
    PublishName,
    /// Publish to GitHub: who can see it, for this name.
    PublishVisibility(String),
    /// Publish to GitHub: the description, for this name and visibility.
    PublishDescription(String, Visibility),
    /// New repository: the name.
    NewRepoName,
    /// New repository: who can see it, for this name.
    NewRepoVisibility(String),
    /// New repository: the description, for this name and visibility.
    NewRepoDescription(String, Visibility),
    /// New repository: what to start it with.
    NewRepoStart(Box<RepoDraft>),
    /// Pick which remote to edit.
    PickRemote(Vec<Remote>),
    /// Where `origin` of a just-created repository should point: these
    /// addresses (HTTPS, SSH), or another one typed.
    OriginChoice(Vec<String>, Option<String>),
    /// Set a remote's address to the text typed.
    SetRemote {
        /// The remote's name.
        name: String,
        /// Whether it exists already (set-url) or must be added.
        exists: bool,
        /// The branch to push to it afterwards, if any.
        push: Option<String>,
    },
    /// Commit everything, pull and push (`s`).
    SyncCommit,
    /// Pull and push (`s`, nothing to commit).
    Sync,
    /// Run a `gh` command typed in the palette.
    GhCommand,
    /// Run a `git` command typed in the palette.
    GitCommand,
    /// Merge a PR: pick the method.
    PrMerge(u64),
    /// Merge a PR: keep or delete its branch.
    PrMergeBranch(u64, MergeMethod),
    /// Review a PR: pick the kind.
    PrReview(u64),
    /// Review a PR: the message.
    PrReviewBody(u64, ReviewKind),
    /// Comment on a PR.
    PrComment(u64),
    /// Comment on an issue.
    IssueComment(u64),
    /// Close an issue: pick the reason.
    IssueClose(u64),
    /// Reopen an issue.
    IssueReopen(u64),
    /// New issue: the title.
    NewIssue,
    /// New issue: the description, for this title.
    NewIssueBody(String),
    /// New release: pick a suggested tag (these), or type one.
    ReleaseTag(Vec<String>),
    /// New release: type the tag.
    ReleaseTagTyped,
    /// New release: how to write the notes, for this tag.
    ReleaseNotes(String),
    /// New release: the notes typed, for this tag.
    ReleaseNotesText(String),
    /// Download from a release.
    ReleaseDownload(String),
    /// Delete a release.
    ReleaseDelete(String),
    /// Rerun a run (failed jobs or all).
    Rerun(u64),
    /// Cancel a run.
    CancelRun(u64),
    /// New pull request: the base branch, one of these.
    PrBase(Vec<String>),
    /// Switch to one of these accounts.
    SwitchAccount(Vec<Account>),
    /// Browse one of these branches in the file browser.
    BrowserBranch(Vec<String>),
}

/// A new repository's answers so far, and the ways it can start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoDraft {
    /// `NAME` or `ORG/NAME`.
    pub name: String,
    /// Who can see it.
    pub visibility: Visibility,
    /// The description (may be empty).
    pub description: String,
    /// The choices offered, in order.
    pub starts: Vec<RepoStart>,
}

/// How a new repository starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoStart {
    /// Push the local folder's commits to it (it becomes `origin`).
    PushFolder,
    /// Add it as the local folder's `origin`, pushing nothing yet.
    ConnectFolder,
    /// Empty.
    Empty,
    /// With a README.
    Readme,
    /// With a README, then cloned into the current folder.
    ReadmeClone,
}

/// Something the event loop must do in response to a key press.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Nothing beyond the state change already made.
    None,
    /// Reload the current section's list.
    Refresh,
    /// Show this in the status bar.
    Notice(&'static str),
    /// Choose another GitHub account.
    SwitchAccount,
    /// Commit, pull and push the repository in the current folder.
    Sync,
    /// Something for the file browser to do.
    Browser(BrowserAction),
    /// Act on a search result.
    Hit(Box<HitAction>),
    /// A dialog was answered.
    Answer(Box<(Purpose, Answer)>),
    /// Run git in the local repository.
    Git(GitJob),
    /// Show the Local preview full-screen.
    ShowPreview,
    /// Copy text to the clipboard.
    Copy(String),
    /// Open a web address in the browser.
    OpenUrl(String),
    /// Reload the checks pane now.
    RefreshChecks,
    /// Open the new pull request form, from this branch or the current one.
    OpenPrForm(Option<String>),
    /// Create the pull request in the form.
    CreatePr,
    /// Create a repository on GitHub.
    NewRepo,
    /// Act on the pull request with this number.
    Pr(PrAction, u64),
    /// Act on the issue with this number.
    Issue(IssueAction, u64),
    /// Open a new issue.
    NewIssue,
    /// Act on the workflow run with this id.
    Run(RunAction, u64),
    /// Act on the release with this tag.
    Release(ReleaseAction, String),
    /// Create a release.
    NewRelease,
    /// Act on the repository with this `OWNER/NAME`.
    Repo(RepoAction, String),
}

/// Results delivered by background workers.
#[derive(Debug)]
pub enum Message {
    /// The repository was resolved (or not).
    Repo(Result<Repo, GhError>),
    /// A PR list finished loading.
    PullRequests {
        /// The id from [`ListView::start_loading`]; stale results are dropped.
        request: u64,
        /// The loaded PRs or the failure.
        result: Result<Vec<PullRequest>, GhError>,
    },
    /// An issue list finished loading.
    Issues {
        /// The id from [`ListView::start_loading`]; stale results are dropped.
        request: u64,
        /// The loaded issues or the failure.
        result: Result<Vec<Issue>, GhError>,
    },
    /// A run list finished loading.
    Runs {
        /// The id from [`ListView::start_loading`]; stale results are dropped.
        request: u64,
        /// The loaded runs or the failure.
        result: Result<Vec<WorkflowRun>, GhError>,
    },
    /// A repository list finished loading.
    Repos {
        /// The id from [`ListView::start_loading`]; stale results are dropped.
        request: u64,
        /// The loaded repositories or the failure.
        result: Result<Vec<Repository>, GhError>,
    },
    /// A release list finished loading.
    Releases {
        /// The id from [`ListView::start_loading`]; stale results are dropped.
        request: u64,
        /// The loaded releases or the failure.
        result: Result<Vec<Release>, GhError>,
    },
    /// A release's notes and files finished loading.
    ReleaseDetails {
        /// The release's tag.
        tag: String,
        /// The details or the failure.
        result: Box<Result<ReleaseDetails, GhError>>,
    },
    /// A folder listing for the file browser finished loading.
    Entries {
        /// The id from [`ListView::start_loading`]; stale results are dropped.
        request: u64,
        /// The branch that was listed, once known.
        branch: Option<String>,
        /// The entries or the failure.
        result: Result<Vec<Entry>, GhError>,
    },
    /// A file to save into the current folder arrived (handled by the dashboard).
    File {
        /// The file's path in the repository.
        path: String,
        /// The file's bytes or the failure.
        result: Result<Vec<u8>, GhError>,
    },
    /// A run's jobs finished loading.
    Jobs {
        /// The run the jobs belong to.
        run_id: u64,
        /// The loaded jobs or the failure.
        result: Result<Vec<Job>, GhError>,
    },
    /// The run pane's run finished loading.
    RunDetails {
        /// The run.
        run_id: u64,
        /// The run and its jobs, or the failure.
        result: Box<Result<RunDetails, GhError>>,
    },
    /// Text for the viewer finished loading.
    Viewer {
        /// The viewer's request id; stale results are dropped.
        request: u64,
        /// The lines, or why there are none.
        result: Result<Vec<Line<'static>>, String>,
        /// A line (0-based) to highlight and scroll to.
        mark: Option<usize>,
    },
    /// Search results arrived.
    Search {
        /// The results list's request id; stale results are dropped.
        request: u64,
        /// What was found.
        results: Results,
    },
    /// The local repository was read.
    Local(Result<Snapshot, String>),
    /// The Local preview finished loading.
    LocalPreview {
        /// What it shows.
        key: PreviewKey,
        /// The lines, or why there are none.
        result: Result<Vec<Line<'static>>, String>,
    },
    /// A git job finished.
    GitDone {
        /// The job.
        job: GitJob,
        /// Its success message, or git's error.
        result: Result<String, String>,
    },
    /// The logged-in accounts were listed (for switching).
    Accounts(Result<Vec<Account>, GhError>),
    /// A repository's branches were listed (for the file browser).
    Branches(Result<Vec<String>, GhError>),
    /// The new pull request's head was compared with its base.
    PrCompared {
        /// The base it was compared with.
        base: String,
        /// The branches on GitHub.
        branches: Vec<String>,
        /// The comparison.
        result: Result<Comparison, String>,
    },
    /// Creating a pull request finished: its address, or the error.
    PrCreated(Result<String, String>),
    /// An account switch finished.
    Switched(Result<Account, String>),
    /// The checks pane's pull request was loaded.
    Checks {
        /// The pull request's number.
        number: u64,
        /// It, with its checks, or the failure.
        result: Box<Result<PullRequest, GhError>>,
    },
    /// A repository was created on GitHub (its address, or the error);
    /// next, ask where `origin` should point, then push this branch.
    RepoCreated {
        /// The new repository's address, or the error.
        result: Result<String, String>,
        /// The branch to push once `origin` is set.
        push: Option<String>,
    },
    /// A background task (clone, star, …) finished.
    Finished {
        /// What to tell the user: success or failure.
        result: Result<String, String>,
        /// A section whose list should reload afterwards.
        reload: Option<Section>,
    },
}

/// The tone of a status-bar message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
    /// Neutral information, such as the last command run.
    Info,
    /// Something succeeded.
    Success,
    /// Something failed.
    Error,
}

/// A message shown in the status bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// The tone of the message.
    pub kind: StatusKind,
    /// The text.
    pub text: String,
}

/// A layer drawn on top of the dashboard that captures input.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Overlay {
    /// No overlay.
    #[default]
    None,
    /// The key reference.
    Help,
}

/// A loadable, selectable list shown as a table.
#[derive(Debug)]
pub struct ListView<T> {
    /// The loaded items.
    pub items: Vec<T>,
    /// The table's selection and scroll position.
    pub table: TableState,
    /// Whether a load is in flight.
    pub loading: bool,
    /// Whether a load has ever finished.
    pub loaded: bool,
    pub(super) request: u64,
}

impl<T> Default for ListView<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            table: TableState::default(),
            loading: false,
            loaded: false,
            request: 0,
        }
    }
}

impl<T> ListView<T> {
    /// The selected item.
    pub fn selected(&self) -> Option<&T> {
        self.table.selected().and_then(|i| self.items.get(i))
    }

    /// Marks a new load as started and returns its request id.
    pub fn start_loading(&mut self) -> u64 {
        self.request += 1;
        self.loading = true;
        self.request
    }

    /// Applies a finished load unless a newer one has started. Keeps the
    /// same item (by `key`) selected when it is still present.
    pub(super) fn finish<K: PartialEq>(
        &mut self,
        request: u64,
        result: Result<Vec<T>, GhError>,
        key: impl Fn(&T) -> K,
    ) -> Option<GhError> {
        if request != self.request {
            return None;
        }
        self.loading = false;
        self.loaded = true;
        match result {
            Ok(items) => {
                let previous = self.selected().map(&key);
                self.items = items;
                let index = previous
                    .and_then(|k| self.items.iter().position(|item| key(item) == k))
                    .unwrap_or(0);
                self.select_index(index);
                None
            }
            Err(err) => Some(err),
        }
    }

    pub(super) fn clear(&mut self) {
        self.items.clear();
        self.table.select(None);
        self.loaded = false;
    }

    pub(super) fn select_index(&mut self, index: usize) {
        let index = (!self.items.is_empty()).then(|| index.min(self.items.len() - 1));
        self.table.select(index);
    }

    pub(super) fn move_selection(&mut self, delta: isize) {
        if self.items.is_empty() {
            return;
        }
        let current = self.table.selected().unwrap_or(0);
        self.select_index(current.saturating_add_signed(delta));
    }
}

/// The jobs shown in the Actions detail pane.
#[derive(Debug)]
pub struct JobsView {
    /// The run they belong to.
    pub run_id: u64,
    /// `None` while loading, then the jobs or an error message.
    pub jobs: Option<Result<Vec<Job>, String>>,
}

/// The notes and files shown in the Releases detail pane.
#[derive(Debug)]
pub struct ReleaseDetailsView {
    /// The release they belong to.
    pub tag: String,
    /// `None` while loading, then the details or an error message.
    pub details: Option<Result<ReleaseDetails, String>>,
}

/// All dashboard state.
#[derive(Debug, Default)]
pub struct App {
    /// The login of the GitHub account in use.
    pub account: Option<String>,
    /// `OWNER/REPO`, once known.
    pub repo: Option<String>,
    /// The visible section.
    pub section: Section,
    /// The active PR filter.
    pub pr_filter: PrFilter,
    /// Pull requests for the active filter.
    pub prs: ListView<PullRequest>,
    /// The active issue filter.
    pub issue_filter: IssueFilter,
    /// Issues for the active filter.
    pub issues: ListView<Issue>,
    /// The active run filter.
    pub run_filter: RunFilter,
    /// Workflow runs for the active filter.
    pub runs: ListView<WorkflowRun>,
    /// Releases, newest first.
    pub releases: ListView<Release>,
    /// Notes and files of the selected release, when the detail pane shows them.
    pub release_details: Option<ReleaseDetailsView>,
    /// The active repository filter.
    pub repo_filter: RepoFilter,
    /// Your repositories for the active filter.
    pub repos: ListView<Repository>,
    /// Jobs of the selected run, when the detail pane shows them.
    pub jobs: Option<JobsView>,
    /// The file browser, when open; it covers the sections.
    pub browser: Option<Browser>,
    /// The search screen (kept while hidden, to return to the last search).
    pub search: Search,
    /// The live run pane, when open; it covers everything but the viewer.
    pub run_pane: Option<RunPane>,
    /// The text viewer, when open; it covers everything.
    pub viewer: Option<Viewer>,
    /// The terminal's width, recorded while drawing.
    pub width: u16,
    /// The Local section (the repository on disk).
    pub local: LocalView,
    /// The repository's default branch on GitHub, once known.
    pub default_branch: Option<String>,
    /// The new pull request form, when open.
    pub pr_form: Option<PrForm>,
    /// The open dialog, which takes every key.
    pub dialog: Option<Dialog>,
    /// The live checks pane, when open.
    pub checks: Option<ChecksPane>,
    /// The last request id handed out by [`App::next_request`].
    requests: u64,
    /// Whether the detail pane is open.
    pub show_detail: bool,
    /// Which overlay, if any, covers the dashboard.
    pub overlay: Overlay,
    /// The latest status-bar message.
    pub status: Option<Status>,
    /// Set when the user asks to quit.
    pub should_quit: bool,
    /// Set after a first `g`, so a second one jumps to the top (`gg`).
    pending_g: bool,
}

impl App {
    /// The selected pull request.
    pub fn selected_pr(&self) -> Option<&PullRequest> {
        self.prs.selected()
    }

    /// The selected issue.
    pub fn selected_issue(&self) -> Option<&Issue> {
        self.issues.selected()
    }

    /// The selected workflow run.
    pub fn selected_run(&self) -> Option<&WorkflowRun> {
        self.runs.selected()
    }

    /// The selected release.
    pub fn selected_release(&self) -> Option<&Release> {
        self.releases.selected()
    }

    /// The selected repository.
    pub fn selected_repo(&self) -> Option<&Repository> {
        self.repos.selected()
    }

    /// A fresh id for a viewer load.
    pub fn next_request(&mut self) -> u64 {
        self.requests += 1;
        self.requests
    }

    /// Opens the viewer with nothing in it yet; returns the id its load
    /// must carry.
    pub fn open_viewer(&mut self, title: impl Into<String>) -> u64 {
        let request = self.next_request();
        self.viewer = Some(Viewer::new(title, request));
        request
    }

    /// Opens the run pane on `run_id` (or keeps it, if it shows that run).
    pub fn open_run_pane(&mut self, run_id: u64) {
        if self.run_pane.as_ref().is_none_or(|p| p.run_id != run_id) {
            self.run_pane = Some(RunPane::new(run_id));
        }
    }

    /// Whether the visible screen is loading.
    pub fn loading(&self) -> bool {
        if let Some(browser) = &self.browser {
            return browser.entries.loading;
        }
        if self.search.open {
            return self.search.loading();
        }
        if self.section == Section::Local {
            return self.local.loading;
        }
        match self.section {
            Section::Local => self.local.loading,
            Section::PullRequests => self.prs.loading,
            Section::Issues => self.issues.loading,
            Section::Actions => self.runs.loading,
            Section::Releases => self.releases.loading,
            Section::Repos => self.repos.loading,
        }
    }

    /// Whether any listed run is still queued or running.
    pub fn has_active_runs(&self) -> bool {
        self.runs.items.iter().any(|run| run.state().is_active())
    }

    /// The run whose jobs the detail pane should show, if it is open.
    pub fn run_needing_jobs(&self) -> Option<u64> {
        (self.section == Section::Actions && self.show_detail)
            .then(|| self.selected_run().map(|run| run.database_id))
            .flatten()
    }

    /// Returns the run whose jobs must be fetched because the selection
    /// changed, marking them as loading. Returns `None` if they are current.
    pub fn jobs_to_load(&mut self) -> Option<u64> {
        let run_id = self.run_needing_jobs()?;
        if self.jobs.as_ref().is_some_and(|jobs| jobs.run_id == run_id) {
            return None;
        }
        self.jobs = Some(JobsView { run_id, jobs: None });
        Some(run_id)
    }

    /// The release whose details the detail pane should show, if it is open.
    pub fn release_needing_details(&self) -> Option<String> {
        (self.section == Section::Releases && self.show_detail)
            .then(|| self.selected_release().map(|r| r.tag_name.clone()))
            .flatten()
    }

    /// Returns the release whose details must be fetched because the
    /// selection changed, marking them as loading. `None` if they are current.
    pub fn release_details_to_load(&mut self) -> Option<String> {
        let tag = self.release_needing_details()?;
        if self
            .release_details
            .as_ref()
            .is_some_and(|view| view.tag == tag)
        {
            return None;
        }
        self.release_details = Some(ReleaseDetailsView {
            tag: tag.clone(),
            details: None,
        });
        Some(tag)
    }

    /// Sets the status-bar message.
    pub fn set_status(&mut self, kind: StatusKind, text: impl Into<String>) {
        // One line: git and gh errors often span several.
        let text: String = text.into();
        let text = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        self.status = Some(Status { kind, text });
    }

    /// Applies a result from a background worker.
    pub fn apply(&mut self, message: Message) {
        let error = match message {
            Message::Repo(Ok(repo)) => {
                self.repo = Some(repo.full_name);
                self.default_branch = Some(repo.default_branch);
                None
            }
            Message::PullRequests { request, result } => {
                self.prs.finish(request, result, |pr| pr.number)
            }
            Message::Issues { request, result } => {
                self.issues.finish(request, result, |issue| issue.number)
            }
            Message::Runs { request, result } => {
                self.runs.finish(request, result, |run| run.database_id)
            }
            Message::Repos { request, result } => self
                .repos
                .finish(request, result, |repo| repo.name_with_owner.clone()),
            Message::Releases { request, result } => {
                self.releases
                    .finish(request, result, |release| release.tag_name.clone())
            }
            Message::ReleaseDetails { tag, result } => {
                if let Some(view) = self.release_details.as_mut().filter(|v| v.tag == tag) {
                    view.details = Some((*result).map_err(|err| err.to_string()));
                }
                None
            }
            Message::Entries {
                request,
                branch,
                result,
            } => self
                .browser
                .as_mut()
                .and_then(|browser| browser.finish(request, branch, result)),
            Message::Jobs { run_id, result } => {
                if let Some(view) = self.jobs.as_mut().filter(|v| v.run_id == run_id) {
                    view.jobs = Some(result.map_err(|err| err.to_string()));
                }
                None
            }
            Message::RunDetails { run_id, result } => {
                if let Some(pane) = self.run_pane.as_mut().filter(|p| p.run_id == run_id) {
                    pane.finish(*result);
                }
                None
            }
            Message::Viewer {
                request,
                result,
                mark,
            } => {
                if let Some(viewer) = self.viewer.as_mut() {
                    viewer.finish(request, result, mark);
                }
                None
            }
            Message::Search { request, results } => {
                self.search.finish(request, results);
                None
            }
            Message::Local(result) => self.local.finish(result),
            Message::LocalPreview { key, result } => {
                if self.local.preview.key.as_ref() == Some(&key) {
                    self.local.preview.lines = Some(result);
                }
                None
            }
            Message::PrCompared {
                base,
                branches,
                result,
            } => self.pr_compared(&base, branches, result),
            Message::Checks { number, result } => {
                if let Some(pane) = self.checks.as_mut().filter(|p| p.number == number) {
                    pane.finish(*result);
                }
                None
            }
            // The dashboard handles these itself. A repository that isn't on
            // GitHub needs no message: the lists say so when opened.
            Message::Repo(Err(_))
            | Message::File { .. }
            | Message::GitDone { .. }
            | Message::Accounts(_)
            | Message::Branches(_)
            | Message::Switched(_)
            | Message::PrCreated(_)
            | Message::RepoCreated { .. } => None,
            Message::Finished { result, .. } => {
                match result {
                    Ok(text) => self.set_status(StatusKind::Success, text),
                    Err(text) => self.set_status(StatusKind::Error, text),
                }
                None
            }
        };
        if let Some(err) = error {
            self.set_status(StatusKind::Error, err.to_string());
        }
    }

    /// Updates state for `key` and returns any side effect to perform.
    ///
    /// Navigation follows Vim: `h`/`l` switch section, `j`/`k` move,
    /// `gg`/`G` jump to the top/bottom, `Ctrl-d`/`Ctrl-u` move half a page.
    /// Arrow keys keep working as a fallback.
    pub fn handle_key(&mut self, key: KeyEvent) -> Action {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('c') {
            self.should_quit = true;
            return Action::None;
        }
        if self.overlay == Overlay::Help {
            // Any key closes the help overlay.
            self.overlay = Overlay::None;
            return Action::None;
        }
        if let Some(action) = self.layer_key(key) {
            return action;
        }
        let after_g = std::mem::take(&mut self.pending_g);
        if self.browser.is_some() {
            if ctrl {
                self.ctrl_key(key);
                return Action::None;
            }
            return self.browser_key(key, after_g);
        }
        if self.search.open {
            if key.code == KeyCode::Char('?') && self.search.focus == super::search::Focus::Results
            {
                self.overlay = Overlay::Help;
                return Action::None;
            }
            return match self.search.handle_key(key) {
                SearchAction::None => Action::None,
                SearchAction::Close => {
                    self.search.open = false;
                    Action::None
                }
                SearchAction::Hit(hit) => Action::Hit(Box::new(hit)),
            };
        }
        if self.section == Section::Local
            && let Some(action) = self.local_key(key)
        {
            return action;
        }
        if ctrl {
            self.ctrl_key(key);
            return Action::None;
        }
        match key.code {
            KeyCode::Char(c @ (':' | '!')) => self.open_palette(c),
            KeyCode::Esc if self.show_detail => self.show_detail = false,
            KeyCode::Char('q') | KeyCode::Esc => self.should_quit = true,
            KeyCode::Char('?') => self.overlay = Overlay::Help,
            KeyCode::Char('j') | KeyCode::Down => self.move_selection(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_selection(-1),
            KeyCode::Char('g') if after_g => self.move_selection(isize::MIN),
            KeyCode::Char('g') => self.pending_g = true,
            KeyCode::Home => self.move_selection(isize::MIN),
            KeyCode::Char('G') | KeyCode::End => self.move_selection(isize::MAX),
            KeyCode::Enter => self.show_detail = !self.show_detail,
            KeyCode::Char('h') | KeyCode::Left => return self.set_section(self.section.step(-1)),
            KeyCode::Char('l') | KeyCode::Right => return self.set_section(self.section.step(1)),
            KeyCode::Tab => return self.next_filter(),
            KeyCode::Char(c @ '1'..='9') => return self.select_filter(usize::from(c as u8 - b'1')),
            KeyCode::Char('r') => return Action::Refresh,
            KeyCode::Char('a' | '@') => return Action::SwitchAccount,
            KeyCode::Char('s') => return Action::Sync,
            KeyCode::Char('/') => self.search.show(self.repo.clone()),
            KeyCode::Char(c) => {
                return match self.section {
                    Section::Local => Action::None,
                    Section::PullRequests => self.pr_key(c),
                    Section::Issues => self.issue_key(c),
                    Section::Actions => self.run_key(c),
                    Section::Releases => self.release_key(c),
                    Section::Repos => self.repo_key(c),
                };
            }
            _ => {}
        }
        Action::None
    }

    fn ctrl_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('d') => self.move_selection(HALF_PAGE),
            KeyCode::Char('u') => self.move_selection(-HALF_PAGE),
            _ => {}
        }
    }

    /// Shows a notice in the status bar instead of passing it on.
    fn notice(&mut self, action: Action) -> Action {
        if let Action::Notice(text) = action {
            self.set_status(StatusKind::Info, text);
            return Action::None;
        }
        action
    }

    fn pr_key(&self, key: char) -> Action {
        if key == 'n' {
            return Action::OpenPrForm(None);
        }
        let action = match key {
            'c' => PrAction::Checkout,
            'v' => PrAction::View,
            'o' => PrAction::Open,
            'm' => PrAction::Merge,
            'd' => PrAction::Diff,
            'R' => PrAction::Review,
            'C' => PrAction::Comment,
            'w' => PrAction::WatchChecks,
            _ => return Action::None,
        };
        self.selected_pr()
            .map_or(Action::None, |pr| Action::Pr(action, pr.number))
    }

    fn issue_key(&self, key: char) -> Action {
        if key == 'n' {
            return Action::NewIssue;
        }
        let Some(issue) = self.selected_issue() else {
            return Action::None;
        };
        let action = match key {
            'v' => IssueAction::View,
            'o' => IssueAction::Open,
            'c' => IssueAction::Comment,
            'x' if issue.is_closed() => IssueAction::Reopen,
            'x' => IssueAction::Close,
            _ => return Action::None,
        };
        Action::Issue(action, issue.number)
    }

    fn run_key(&self, key: char) -> Action {
        let Some(run) = self.selected_run() else {
            return Action::None;
        };
        let state = run.state();
        let action = match key {
            'v' => RunAction::View(RunView::Summary),
            'L' if state.is_active() => RunAction::Watch,
            'L' if state == RunState::Failure => RunAction::View(RunView::FailedLogs),
            'L' => RunAction::View(RunView::FullLogs),
            'o' => RunAction::View(RunView::Web),
            'w' => RunAction::Watch,
            'e' => RunAction::Rerun(state),
            'x' if state.is_active() => RunAction::Cancel,
            _ => return Action::None,
        };
        Action::Run(action, run.database_id)
    }

    fn release_key(&self, key: char) -> Action {
        if key == 'n' {
            return Action::NewRelease;
        }
        let action = match key {
            'v' => ReleaseAction::View,
            'o' => ReleaseAction::Open,
            'd' => ReleaseAction::Download,
            'x' => ReleaseAction::Delete,
            _ => return Action::None,
        };
        self.selected_release().map_or(Action::None, |release| {
            Action::Release(action, release.tag_name.clone())
        })
    }

    /// Opens the file browser on `repo`'s default branch.
    pub fn open_browser(&mut self, repo: String, standalone: bool) -> Action {
        self.browser = Some(Browser::new(repo, None, standalone));
        Action::Browser(BrowserAction::Load)
    }

    fn browser_key(&mut self, key: KeyEvent, after_g: bool) -> Action {
        match key.code {
            KeyCode::Char('?') => self.overlay = Overlay::Help,
            KeyCode::Char('j') | KeyCode::Down => self.move_selection(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_selection(-1),
            KeyCode::Char('g') if after_g => self.move_selection(isize::MIN),
            KeyCode::Char('g') => self.pending_g = true,
            KeyCode::Home => self.move_selection(isize::MIN),
            KeyCode::Char('G') | KeyCode::End => self.move_selection(isize::MAX),
            _ => {
                let Some(browser) = self.browser.as_mut() else {
                    return Action::None;
                };
                return match browser.handle_key(key) {
                    BrowserAction::None => Action::None,
                    BrowserAction::Close => {
                        self.should_quit = browser.standalone;
                        self.browser = None;
                        Action::None
                    }
                    BrowserAction::Notice(text) => {
                        self.set_status(StatusKind::Info, text);
                        Action::None
                    }
                    action => Action::Browser(action),
                };
            }
        }
        Action::None
    }

    fn repo_key(&mut self, key: char) -> Action {
        if key == 'n' {
            return Action::NewRepo;
        }
        if key == 'f'
            && let Some(repo) = self.selected_repo()
        {
            return self.open_browser(repo.name_with_owner.clone(), false);
        }
        let action = match key {
            'c' => RepoAction::Clone,
            'v' => RepoAction::View,
            'o' => RepoAction::Open,
            _ => return Action::None,
        };
        self.selected_repo().map_or(Action::None, |repo| {
            Action::Repo(action, repo.name_with_owner.clone())
        })
    }

    fn set_section(&mut self, section: Section) -> Action {
        if section == self.section {
            return Action::None;
        }
        self.section = section;
        let list_loaded = match section {
            Section::Local => self.local.snapshot.is_some() || self.local.loading,
            Section::PullRequests => self.prs.loaded || self.prs.loading,
            Section::Issues => self.issues.loaded || self.issues.loading,
            Section::Actions => self.runs.loaded || self.runs.loading,
            Section::Releases => self.releases.loaded || self.releases.loading,
            Section::Repos => self.repos.loaded || self.repos.loading,
        };
        if list_loaded {
            Action::None
        } else {
            Action::Refresh
        }
    }

    fn pr_compared(
        &mut self,
        base: &str,
        branches: Vec<String>,
        result: Result<Comparison, String>,
    ) -> Option<GhError> {
        if let Some(form) = self.pr_form.as_mut() {
            form.branches = branches;
            form.compared(base, result);
        }
        None
    }

    /// Routes a key to the dialog, viewer, run pane or checks pane, when
    /// one is open.
    fn layer_key(&mut self, key: KeyEvent) -> Option<Action> {
        if let Some(dialog) = self.dialog.as_mut() {
            return Some(match dialog.handle_key(key) {
                Outcome::Open => Action::None,
                Outcome::Cancelled => {
                    self.dialog = None;
                    Action::None
                }
                Outcome::Done(answer) => {
                    let purpose = dialog.purpose.clone();
                    self.dialog = None;
                    Action::Answer(Box::new((purpose, answer)))
                }
            });
        }
        if let Some(form) = self.pr_form.as_mut() {
            return Some(match form.handle_key(key) {
                FormAction::None => Action::None,
                FormAction::Close => {
                    self.pr_form = None;
                    Action::None
                }
                FormAction::PickBase => {
                    let branches = form.branches.clone();
                    if branches.is_empty() {
                        form.error = Some("Still listing the branches on GitHub…".to_owned());
                    } else {
                        let current = branches.iter().position(|b| *b == form.base).unwrap_or(0);
                        let choices = branches
                            .iter()
                            .map(|b| Choice::new(b.clone(), ""))
                            .collect();
                        self.dialog = Some(Dialog::pick(
                            "Merge into",
                            choices,
                            current,
                            Purpose::PrBase(branches),
                        ));
                    }
                    Action::None
                }
                FormAction::Create => Action::CreatePr,
            });
        }
        if let Some(viewer) = self.viewer.as_mut() {
            if key.code == KeyCode::Char('?') && viewer.find.is_none() {
                self.overlay = Overlay::Help;
                return Some(Action::None);
            }
            match viewer.handle_key(key) {
                ViewerAction::None => {}
                ViewerAction::Close => self.viewer = None,
                ViewerAction::Notice(text) => self.set_status(StatusKind::Info, text),
            }
            return Some(Action::None);
        }
        if let Some(pane) = self.run_pane.as_mut() {
            return Some(match key.code {
                KeyCode::Char('q') | KeyCode::Esc => {
                    self.run_pane = None;
                    Action::None
                }
                KeyCode::Char('?') => {
                    self.overlay = Overlay::Help;
                    Action::None
                }
                _ => {
                    let action = pane.handle_key(key);
                    self.notice(action)
                }
            });
        }
        if let Some(pane) = self.checks.as_mut() {
            return Some(match key.code {
                KeyCode::Char('q') | KeyCode::Esc => {
                    self.checks = None;
                    Action::None
                }
                _ => {
                    let action = pane.handle_key(key);
                    self.notice(action)
                }
            });
        }
        None
    }

    /// Routes a key to the Local section; `None` if it isn't one of its keys.
    fn local_key(&mut self, key: KeyEvent) -> Option<Action> {
        Some(match self.local.handle_key(key) {
            LocalKey::Unhandled => return None,
            LocalKey::Done => Action::None,
            LocalKey::Run(job) => Action::Git(job),
            LocalKey::Ask(dialog) => {
                self.dialog = Some(dialog);
                Action::None
            }
            LocalKey::ShowPreview => Action::ShowPreview,
            LocalKey::Copy(text) => Action::Copy(text),
            LocalKey::OpenPr(branch) => Action::OpenPrForm(Some(branch)),
            LocalKey::Notice(text) => {
                self.set_status(StatusKind::Info, text);
                Action::None
            }
        })
    }

    /// Asks for a `gh` (`:`) or `git` (`!`) command to run.
    fn open_palette(&mut self, key: char) {
        self.dialog = Some(if key == ':' {
            Dialog::input(
                "Run a gh command",
                "",
                "e.g. `pr status`, `repo view cli/cli`, `api user` (output opens in the viewer)",
                Purpose::GhCommand,
            )
        } else {
            Dialog::input(
                "Run a git command",
                "",
                "e.g. `log --oneline -20`, `blame src/main.rs`, `remote -v`",
                Purpose::GitCommand,
            )
        });
    }

    fn next_filter(&mut self) -> Action {
        match self.section {
            Section::Local | Section::Releases => Action::None,
            Section::PullRequests => self.set_pr_filter(self.pr_filter.next()),
            Section::Issues => self.set_issue_filter(self.issue_filter.next()),
            Section::Actions => self.set_run_filter(self.run_filter.next()),
            Section::Repos => self.set_repo_filter(self.repo_filter.next()),
        }
    }

    fn select_filter(&mut self, index: usize) -> Action {
        match self.section {
            Section::Local | Section::Releases => Action::None,
            Section::PullRequests => PrFilter::ALL
                .get(index)
                .map_or(Action::None, |&f| self.set_pr_filter(f)),
            Section::Issues => IssueFilter::ALL
                .get(index)
                .map_or(Action::None, |&f| self.set_issue_filter(f)),
            Section::Actions => RunFilter::ALL
                .get(index)
                .map_or(Action::None, |&f| self.set_run_filter(f)),
            Section::Repos => RepoFilter::ALL
                .get(index)
                .map_or(Action::None, |&f| self.set_repo_filter(f)),
        }
    }

    fn set_pr_filter(&mut self, filter: PrFilter) -> Action {
        if filter == self.pr_filter {
            return Action::None;
        }
        self.pr_filter = filter;
        self.prs.clear();
        Action::Refresh
    }

    fn set_run_filter(&mut self, filter: RunFilter) -> Action {
        if filter == self.run_filter {
            return Action::None;
        }
        self.run_filter = filter;
        self.runs.clear();
        Action::Refresh
    }

    fn set_issue_filter(&mut self, filter: IssueFilter) -> Action {
        if filter == self.issue_filter {
            return Action::None;
        }
        self.issue_filter = filter;
        self.issues.clear();
        Action::Refresh
    }

    fn set_repo_filter(&mut self, filter: RepoFilter) -> Action {
        if filter == self.repo_filter {
            return Action::None;
        }
        self.repo_filter = filter;
        self.repos.clear();
        Action::Refresh
    }

    fn move_selection(&mut self, delta: isize) {
        if let Some(browser) = self.browser.as_mut() {
            browser.move_selection(delta);
            return;
        }
        match self.section {
            Section::Local => {}
            Section::PullRequests => self.prs.move_selection(delta),
            Section::Issues => self.issues.move_selection(delta),
            Section::Actions => self.runs.move_selection(delta),
            Section::Releases => self.releases.move_selection(delta),
            Section::Repos => self.repos.move_selection(delta),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn prs() -> Vec<PullRequest> {
        serde_json::from_str(include_str!("../../tests/fixtures/pr_list.json")).unwrap()
    }

    fn runs() -> Vec<WorkflowRun> {
        serde_json::from_str(include_str!("../../tests/fixtures/run_list.json")).unwrap()
    }

    /// The dashboard on the Pull requests tab.
    fn pr_app() -> App {
        App {
            section: Section::PullRequests,
            ..App::default()
        }
    }

    fn loaded_app() -> App {
        let mut app = pr_app();
        let request = app.prs.start_loading();
        app.apply(Message::PullRequests {
            request,
            result: Ok(prs()),
        });
        app
    }

    fn actions_app() -> App {
        let mut app = loaded_app();
        app.section = Section::Actions;
        let request = app.runs.start_loading();
        app.apply(Message::Runs {
            request,
            result: Ok(runs()),
        });
        app
    }

    fn issues_app() -> App {
        let mut app = loaded_app();
        app.section = Section::Issues;
        let request = app.issues.start_loading();
        app.apply(Message::Issues {
            request,
            result: Ok(
                serde_json::from_str(include_str!("../../tests/fixtures/issue_list.json")).unwrap(),
            ),
        });
        app
    }

    fn releases_app() -> App {
        let mut app = loaded_app();
        app.section = Section::Releases;
        let request = app.releases.start_loading();
        app.apply(Message::Releases {
            request,
            result: Ok(serde_json::from_str(include_str!(
                "../../tests/fixtures/release_list.json"
            ))
            .unwrap()),
        });
        app
    }

    #[test]
    fn x_should_delete_the_selected_release() {
        let mut app = releases_app();
        assert_eq!(
            press(&mut app, KeyCode::Char('x')),
            Action::Release(ReleaseAction::Delete, "v1.3.0".to_owned())
        );
    }

    #[test]
    fn opening_release_detail_should_request_details_once() {
        let mut app = releases_app();
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.release_details_to_load().as_deref(), Some("v1.3.0"));
        assert_eq!(app.release_details_to_load(), None);
    }

    #[test]
    fn tab_in_releases_should_do_nothing() {
        let mut app = releases_app();
        assert_eq!(press(&mut app, KeyCode::Tab), Action::None);
    }

    fn repos_app() -> App {
        let mut app = actions_app();
        app.section = Section::Repos;
        let request = app.repos.start_loading();
        app.apply(Message::Repos {
            request,
            result: Ok(
                serde_json::from_str(include_str!("../../tests/fixtures/repo_list.json")).unwrap(),
            ),
        });
        app
    }

    fn press(app: &mut App, code: KeyCode) -> Action {
        app.handle_key(KeyEvent::from(code))
    }

    #[test]
    fn loading_should_select_first_pr() {
        assert_eq!(loaded_app().selected_pr().map(|pr| pr.number), Some(42));
    }

    #[test]
    fn stale_results_should_be_ignored() {
        let mut app = App::default();
        let stale = app.prs.start_loading();
        app.prs.start_loading();
        app.apply(Message::PullRequests {
            request: stale,
            result: Ok(prs()),
        });
        assert_eq!(app.prs.items, Vec::new());
    }

    #[test]
    fn moving_down_past_the_end_should_stay_on_last_pr() {
        let mut app = loaded_app();
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        assert_eq!(app.selected_pr().map(|pr| pr.number), Some(41));
    }

    #[test]
    fn moving_up_from_the_top_should_stay_on_first_pr() {
        let mut app = loaded_app();
        press(&mut app, KeyCode::Up);
        assert_eq!(app.prs.table.selected(), Some(0));
    }

    #[test]
    fn end_key_should_select_last_item() {
        let mut app = actions_app();
        press(&mut app, KeyCode::End);
        assert_eq!(app.selected_run().map(|r| r.database_id), Some(1001));
    }

    #[test]
    fn checkout_key_should_target_selected_pr() {
        let mut app = loaded_app();
        press(&mut app, KeyCode::Char('j'));
        assert_eq!(
            press(&mut app, KeyCode::Char('c')),
            Action::Pr(PrAction::Checkout, 41)
        );
    }

    #[test]
    fn checkout_key_should_do_nothing_without_prs() {
        let mut app = pr_app();
        assert_eq!(press(&mut app, KeyCode::Char('c')), Action::None);
    }

    #[test]
    fn tab_should_switch_filter_and_refresh() {
        let mut app = loaded_app();
        assert_eq!(press(&mut app, KeyCode::Tab), Action::Refresh);
        assert_eq!(app.pr_filter, PrFilter::Mine);
    }

    #[test]
    fn selecting_the_active_filter_should_not_refresh() {
        let mut app = loaded_app();
        assert_eq!(press(&mut app, KeyCode::Char('1')), Action::None);
    }

    #[test]
    fn a_key_should_switch_account() {
        let mut app = loaded_app();
        assert_eq!(press(&mut app, KeyCode::Char('a')), Action::SwitchAccount);
    }

    #[test]
    fn f_should_open_the_browser_on_the_selected_repo() {
        let mut app = repos_app();
        assert_eq!(
            press(&mut app, KeyCode::Char('f')),
            Action::Browser(BrowserAction::Load)
        );
        assert_eq!(
            app.browser.as_ref().map(|b| b.repo.as_str()),
            Some("alice/super-git-cli")
        );
    }

    #[test]
    fn q_in_the_browser_should_return_to_the_dashboard() {
        let mut app = repos_app();
        press(&mut app, KeyCode::Char('f'));
        press(&mut app, KeyCode::Char('q'));
        assert!(app.browser.is_none() && !app.should_quit);
    }

    #[test]
    fn q_in_a_standalone_browser_should_quit() {
        let mut app = App::default();
        app.open_browser("o/r".into(), true);
        press(&mut app, KeyCode::Char('q'));
        assert!(app.should_quit);
    }

    #[test]
    fn slash_should_open_search_and_esc_close_it() {
        let mut app = loaded_app();
        press(&mut app, KeyCode::Char('/'));
        assert!(app.search.open);
        press(&mut app, KeyCode::Char('q'));
        assert_eq!(app.search.input.text(), "q");
        press(&mut app, KeyCode::Esc);
        assert!(!app.search.open && !app.should_quit);
    }

    #[test]
    fn q_in_the_viewer_should_close_only_the_viewer() {
        let mut app = loaded_app();
        app.open_viewer("diff");
        press(&mut app, KeyCode::Char('q'));
        assert!(app.viewer.is_none() && !app.should_quit);
    }

    #[test]
    fn esc_in_the_run_pane_should_return_to_the_runs() {
        let mut app = actions_app();
        app.open_run_pane(1003);
        press(&mut app, KeyCode::Esc);
        assert!(app.run_pane.is_none() && !app.should_quit);
    }

    #[test]
    fn s_should_sync_from_any_section() {
        let mut app = releases_app();
        assert_eq!(press(&mut app, KeyCode::Char('s')), Action::Sync);
    }

    #[test]
    fn escape_should_close_detail_before_quitting() {
        let mut app = loaded_app();
        app.show_detail = true;
        press(&mut app, KeyCode::Esc);
        assert!(!app.should_quit);
    }

    #[test]
    fn refresh_should_keep_the_selected_pr() {
        let mut app = loaded_app();
        press(&mut app, KeyCode::Down);
        let request = app.prs.start_loading();
        let mut reordered = prs();
        reordered.reverse();
        app.apply(Message::PullRequests {
            request,
            result: Ok(reordered),
        });
        assert_eq!(app.selected_pr().map(|pr| pr.number), Some(41));
    }

    #[test]
    fn l_should_switch_to_unloaded_issues_and_refresh() {
        let mut app = loaded_app();
        assert_eq!(press(&mut app, KeyCode::Char('l')), Action::Refresh);
    }

    #[test]
    fn h_should_go_to_the_previous_section() {
        let mut app = actions_app();
        press(&mut app, KeyCode::Char('h'));
        assert_eq!(app.section, Section::Issues);
    }

    #[test]
    fn h_on_first_section_should_stay() {
        let mut app = App::default();
        assert_eq!(press(&mut app, KeyCode::Char('h')), Action::None);
        assert_eq!(app.section, Section::Local);
    }

    #[test]
    fn n_in_repos_should_start_a_new_repository() {
        let mut app = App {
            section: Section::Repos,
            ..App::default()
        };
        assert_eq!(press(&mut app, KeyCode::Char('n')), Action::NewRepo);
    }

    #[test]
    fn the_local_section_should_come_first() {
        let mut app = loaded_app();
        press(&mut app, KeyCode::Char('h'));
        assert_eq!(app.section, Section::Local);
    }

    #[test]
    fn a_dialog_should_take_every_key_and_hand_back_the_answer() {
        let mut app = pr_app();
        app.dialog = Some(Dialog::confirm("t", "ok?", Purpose::IssueReopen(3)));
        assert_eq!(press(&mut app, KeyCode::Char('j')), Action::None);
        assert_eq!(
            press(&mut app, KeyCode::Enter),
            Action::Answer(Box::new((Purpose::IssueReopen(3), Answer::Yes)))
        );
        assert!(app.dialog.is_none());
    }

    #[test]
    fn l_on_last_section_should_stay() {
        let mut app = repos_app();
        assert_eq!(press(&mut app, KeyCode::Char('l')), Action::None);
    }

    #[test]
    fn l_from_actions_should_open_repos_and_refresh() {
        let mut app = actions_app();
        assert_eq!(press(&mut app, KeyCode::Char('l')), Action::Refresh);
    }

    #[test]
    fn c_in_repos_should_clone_selected_repository() {
        let mut app = repos_app();
        press(&mut app, KeyCode::Char('j'));
        assert_eq!(
            press(&mut app, KeyCode::Char('c')),
            Action::Repo(RepoAction::Clone, "alice/dotfiles".into())
        );
    }

    #[test]
    fn tab_in_repos_should_switch_to_sources() {
        let mut app = repos_app();
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.repo_filter, RepoFilter::Sources);
    }

    #[test]
    fn switching_back_to_loaded_section_should_not_refresh() {
        let mut app = issues_app();
        assert_eq!(press(&mut app, KeyCode::Char('h')), Action::None);
    }

    #[test]
    fn shift_r_should_review_the_selected_pr() {
        let mut app = loaded_app();
        assert_eq!(
            press(&mut app, KeyCode::Char('R')),
            Action::Pr(PrAction::Review, 42)
        );
    }

    #[test]
    fn d_should_show_the_diff() {
        let mut app = loaded_app();
        assert_eq!(
            press(&mut app, KeyCode::Char('d')),
            Action::Pr(PrAction::Diff, 42)
        );
    }

    #[test]
    fn x_should_close_an_open_issue() {
        let mut app = issues_app();
        assert_eq!(
            press(&mut app, KeyCode::Char('x')),
            Action::Issue(IssueAction::Close, 7)
        );
    }

    #[test]
    fn x_should_reopen_a_closed_issue() {
        let mut app = issues_app();
        press(&mut app, KeyCode::Char('j'));
        assert_eq!(
            press(&mut app, KeyCode::Char('x')),
            Action::Issue(IssueAction::Reopen, 3)
        );
    }

    #[test]
    fn n_should_open_a_new_issue_even_without_issues() {
        let mut app = App {
            section: Section::Issues,
            ..App::default()
        };
        assert_eq!(press(&mut app, KeyCode::Char('n')), Action::NewIssue);
    }

    #[test]
    fn issue_filters_should_include_closed_on_key_4() {
        let mut app = issues_app();
        press(&mut app, KeyCode::Char('4'));
        assert_eq!(app.issue_filter, IssueFilter::Closed);
    }

    #[test]
    fn gg_should_jump_to_the_top() {
        let mut app = actions_app();
        press(&mut app, KeyCode::Char('G'));
        press(&mut app, KeyCode::Char('g'));
        press(&mut app, KeyCode::Char('g'));
        assert_eq!(app.runs.table.selected(), Some(0));
    }

    #[test]
    fn single_g_should_not_move() {
        let mut app = actions_app();
        press(&mut app, KeyCode::Char('G'));
        press(&mut app, KeyCode::Char('g'));
        assert_eq!(app.runs.table.selected(), Some(2));
    }

    #[test]
    fn g_then_other_key_should_not_jump() {
        let mut app = actions_app();
        press(&mut app, KeyCode::Char('G'));
        press(&mut app, KeyCode::Char('g'));
        press(&mut app, KeyCode::Char('k'));
        press(&mut app, KeyCode::Char('g'));
        assert_eq!(app.runs.table.selected(), Some(1));
    }

    #[test]
    fn ctrl_d_should_move_half_a_page_down() {
        let mut app = actions_app();
        app.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
        assert_eq!(app.runs.table.selected(), Some(2));
    }

    #[test]
    fn ctrl_d_should_not_trigger_section_keys() {
        let mut app = loaded_app();
        let action = app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert_eq!((action, app.should_quit), (Action::None, true));
    }

    #[test]
    fn shift_l_should_show_failed_logs_for_failed_run() {
        let mut app = actions_app();
        press(&mut app, KeyCode::Char('j'));
        assert_eq!(
            press(&mut app, KeyCode::Char('L')),
            Action::Run(RunAction::View(RunView::FailedLogs), 1002)
        );
    }

    #[test]
    fn cancel_key_should_ignore_finished_runs() {
        let mut app = actions_app();
        press(&mut app, KeyCode::Down);
        assert_eq!(press(&mut app, KeyCode::Char('x')), Action::None);
    }

    #[test]
    fn cancel_key_should_target_running_run() {
        let mut app = actions_app();
        assert_eq!(
            press(&mut app, KeyCode::Char('x')),
            Action::Run(RunAction::Cancel, 1003)
        );
    }

    #[test]
    fn rerun_key_should_carry_run_state() {
        let mut app = actions_app();
        press(&mut app, KeyCode::Down);
        assert_eq!(
            press(&mut app, KeyCode::Char('e')),
            Action::Run(RunAction::Rerun(RunState::Failure), 1002)
        );
    }

    #[test]
    fn has_active_runs_should_see_running_run() {
        assert!(actions_app().has_active_runs());
    }

    #[test]
    fn opening_detail_should_request_jobs_once() {
        let mut app = actions_app();
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.jobs_to_load(), Some(1003));
        assert_eq!(app.jobs_to_load(), None);
    }

    #[test]
    fn moving_selection_should_request_new_jobs() {
        let mut app = actions_app();
        press(&mut app, KeyCode::Enter);
        app.jobs_to_load();
        press(&mut app, KeyCode::Down);
        assert_eq!(app.jobs_to_load(), Some(1002));
    }

    #[test]
    fn jobs_for_another_run_should_be_ignored() {
        let mut app = actions_app();
        press(&mut app, KeyCode::Enter);
        app.jobs_to_load();
        app.apply(Message::Jobs {
            run_id: 999,
            result: Ok(Vec::new()),
        });
        assert!(app.jobs.as_ref().is_some_and(|v| v.jobs.is_none()));
    }
}
