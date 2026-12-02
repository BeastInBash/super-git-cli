//! The Local section: the repository on disk, lazygit-style. Panels for
//! status, changed files, branches, commits and stashes on the left, and a
//! preview (diff, log, commit) of the selected item on the right.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::text::Line;
use ratatui::widgets::TableState;

use super::app::Purpose;
use super::dialog::{Answer, Choice, Dialog};
use crate::local::{Branch, Commit, FileStatus, Git, Operation, Snapshot, Stash};

/// The Local section's panels, in order (keys `1`–`5`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Panel {
    /// Branch, upstream and any unfinished operation.
    Status,
    /// Changed files.
    #[default]
    Files,
    /// Local branches.
    Branches,
    /// Commits of the current branch.
    Commits,
    /// Stashed changes.
    Stash,
}

impl Panel {
    /// Every panel, in order.
    pub const ALL: [Self; 5] = [
        Self::Status,
        Self::Files,
        Self::Branches,
        Self::Commits,
        Self::Stash,
    ];

    /// The panel's title.
    pub fn label(self) -> &'static str {
        match self {
            Self::Status => "Status",
            Self::Files => "Files",
            Self::Branches => "Branches",
            Self::Commits => "Commits",
            Self::Stash => "Stash",
        }
    }

    fn step(self, offset: isize) -> Self {
        let index = Self::ALL.iter().position(|&p| p == self).unwrap_or(0);
        let count = Self::ALL.len().cast_signed();
        Self::ALL[(index.cast_signed() + offset)
            .rem_euclid(count)
            .cast_unsigned()]
    }
}

/// What the preview pane shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewKey {
    /// The graph of every branch.
    Graph,
    /// One changed file's diff.
    File(FileStatus),
    /// A branch's log.
    Branch(String),
    /// One commit.
    Commit(String),
    /// One stash entry.
    Stash(String),
}

/// The preview pane.
#[derive(Debug, Default)]
pub struct Preview {
    /// What is (or is being) loaded.
    pub key: Option<PreviewKey>,
    /// The lines, or an error; kept while a newer preview loads.
    pub lines: Option<Result<Vec<Line<'static>>, String>>,
    /// Lines scrolled past.
    pub scroll: usize,
}

/// A git command sequence to run in the background.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitJob {
    /// The commands, run in order until one fails.
    pub steps: Vec<Vec<String>>,
    /// The status message once they all succeed.
    pub success: String,
    /// What to offer if it fails in a known way.
    pub recover: Recover,
}

/// A follow-up question for a git job that failed in a known way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Recover {
    /// Nothing; just report the error.
    #[default]
    Nothing,
    /// A rejected push: offer to force it (with lease).
    ForcePush,
    /// A pull that needs to know whether to merge or rebase.
    PullHow,
}

impl GitJob {
    /// A job running `steps` in order.
    pub fn new<I, S>(steps: I, success: impl Into<String>) -> Self
    where
        I: IntoIterator<Item = Vec<S>>,
        S: Into<String>,
    {
        Self {
            steps: steps
                .into_iter()
                .map(|step| step.into_iter().map(Into::into).collect())
                .collect(),
            success: success.into(),
            recover: Recover::Nothing,
        }
    }

    fn one<S: Into<String>>(args: Vec<S>, success: impl Into<String>) -> Self {
        Self::new([args], success)
    }

    /// The first command, as typed, for the status bar.
    pub fn summary(&self) -> String {
        self.steps
            .first()
            .map(|args| format!("git {}", args.join(" ")))
            .unwrap_or_default()
    }
}

/// What a key in the Local section asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalKey {
    /// The key isn't the section's; let the dashboard handle it.
    Unhandled,
    /// Handled; nothing more to do.
    Done,
    /// Run git.
    Run(GitJob),
    /// Ask something first.
    Ask(Dialog),
    /// Show the preview full-screen.
    ShowPreview,
    /// Copy this text to the clipboard.
    Copy(String),
    /// Open a pull request from this branch.
    OpenPr(String),
    /// Tell the user something.
    Notice(&'static str),
}

/// The Local section's state.
#[derive(Debug, Default)]
pub struct LocalView {
    /// The repository, if super-git was started inside one.
    pub git: Option<Git>,
    /// The latest snapshot.
    pub snapshot: Option<Snapshot>,
    /// Why the last load failed, if it did.
    pub error: Option<String>,
    /// Whether a load is in flight.
    pub loading: bool,
    /// The focused panel.
    pub panel: Panel,
    /// Selection in Files.
    pub files: TableState,
    /// Selection in Branches.
    pub branches: TableState,
    /// Selection in Commits.
    pub commits: TableState,
    /// Selection in Stash.
    pub stashes: TableState,
    /// The preview pane.
    pub preview: Preview,
    pending_g: bool,
}

impl LocalView {
    /// The changed files.
    pub fn files_list(&self) -> &[FileStatus] {
        self.snapshot.as_ref().map_or(&[], |s| &s.status.files)
    }

    /// The branches.
    pub fn branch_list(&self) -> &[Branch] {
        self.snapshot.as_ref().map_or(&[], |s| &s.branches)
    }

    /// The commits.
    pub fn commit_list(&self) -> &[Commit] {
        self.snapshot.as_ref().map_or(&[], |s| &s.commits)
    }

    /// The stashes.
    pub fn stash_list(&self) -> &[Stash] {
        self.snapshot.as_ref().map_or(&[], |s| &s.stashes)
    }

    /// The selected file.
    pub fn selected_file(&self) -> Option<&FileStatus> {
        self.files_list().get(self.files.selected()?)
    }

    fn selected_branch(&self) -> Option<&Branch> {
        self.branch_list().get(self.branches.selected()?)
    }

    fn selected_commit(&self) -> Option<&Commit> {
        self.commit_list().get(self.commits.selected()?)
    }

    fn selected_stash(&self) -> Option<&Stash> {
        self.stash_list().get(self.stashes.selected()?)
    }

    /// Applies a finished load, keeping selections in range. Returns
    /// nothing; the error, if any, is shown in the Status panel.
    pub fn finish<E>(&mut self, result: Result<Snapshot, String>) -> Option<E> {
        self.loading = false;
        match result {
            Ok(snapshot) => {
                let changed = self.snapshot.as_ref() != Some(&snapshot);
                self.snapshot = Some(snapshot);
                self.error = None;
                let counts = [
                    self.files_list().len(),
                    self.branch_list().len(),
                    self.commit_list().len(),
                    self.stash_list().len(),
                ];
                clamp(&mut self.files, counts[0]);
                clamp(&mut self.branches, counts[1]);
                clamp(&mut self.commits, counts[2]);
                clamp(&mut self.stashes, counts[3]);
                if changed {
                    // Reload the preview: the diff or log may have changed.
                    self.preview.key = None;
                }
            }
            Err(err) => self.error = Some(err),
        }
        None
    }

    /// What the preview should show now.
    pub fn wanted_preview(&self) -> Option<PreviewKey> {
        self.git.as_ref()?;
        Some(match self.panel {
            Panel::Status => PreviewKey::Graph,
            Panel::Files => PreviewKey::File(self.selected_file()?.clone()),
            Panel::Branches => PreviewKey::Branch(self.selected_branch()?.name.clone()),
            Panel::Commits => PreviewKey::Commit(self.selected_commit()?.hash.clone()),
            Panel::Stash => PreviewKey::Stash(self.selected_stash()?.name.clone()),
        })
    }

    /// The preview's title.
    pub fn preview_title(&self) -> String {
        match &self.preview.key {
            Some(PreviewKey::Graph) | None => "Graph".to_owned(),
            Some(PreviewKey::File(file)) => file.path.clone(),
            Some(PreviewKey::Branch(name)) => format!("Log of {name}"),
            Some(PreviewKey::Commit(hash)) => format!("Commit {}", &hash[..hash.len().min(10)]),
            Some(PreviewKey::Stash(name)) => name.clone(),
        }
    }

    /// Handles a key press.
    pub fn handle_key(&mut self, key: KeyEvent) -> LocalKey {
        let after_g = std::mem::take(&mut self.pending_g);
        if self.git.is_none() {
            return match key.code {
                KeyCode::Char('I') => LocalKey::Ask(Dialog::confirm(
                    "Create a repository",
                    "Run `git init` in this folder?",
                    Purpose::Init,
                )),
                _ => LocalKey::Unhandled,
            };
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('d') => self.move_selection(10),
                KeyCode::Char('u') => self.move_selection(-10),
                _ => return LocalKey::Unhandled,
            }
            return LocalKey::Done;
        }
        match key.code {
            KeyCode::Tab | KeyCode::Char(']') => self.panel = self.panel.step(1),
            KeyCode::BackTab | KeyCode::Char('[') => self.panel = self.panel.step(-1),
            KeyCode::Char(c @ '1'..='5') => {
                self.panel = Panel::ALL[usize::from(c as u8 - b'1')];
            }
            KeyCode::Char('j') | KeyCode::Down => self.move_selection(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_selection(-1),
            KeyCode::Char('g') if after_g => self.move_selection(isize::MIN),
            KeyCode::Char('g') => self.pending_g = true,
            KeyCode::Char('G') | KeyCode::End => self.move_selection(isize::MAX),
            KeyCode::Char('J') => self.preview.scroll += 3,
            KeyCode::Char('K') => self.preview.scroll = self.preview.scroll.saturating_sub(3),
            KeyCode::Enter | KeyCode::Char('v') => return LocalKey::ShowPreview,
            KeyCode::Char('f' | 'p') if !self.has_remote() => {
                return LocalKey::Notice("Not on GitHub yet: press P to publish it");
            }
            KeyCode::Char('P') if !self.has_remote() => return self.publish(),
            KeyCode::Char('f') => {
                return LocalKey::Run(GitJob::one(vec!["fetch", "--all", "--prune"], "Fetched"));
            }
            KeyCode::Char('p') => return LocalKey::Run(pull(None)),
            KeyCode::Char('P') => return LocalKey::Run(self.push(false)),
            KeyCode::Char('O') => return self.operation_menu(),
            KeyCode::Char(c) => {
                return match self.panel {
                    Panel::Status if c == 'e' => self.edit_remote(),
                    Panel::Status => LocalKey::Unhandled,
                    Panel::Files => self.files_key(c),
                    Panel::Branches => self.branches_key(c),
                    Panel::Commits => self.commits_key(c),
                    Panel::Stash => self.stash_key(c),
                };
            }
            _ => return LocalKey::Unhandled,
        }
        LocalKey::Done
    }

    fn files_key(&self, key: char) -> LocalKey {
        let files = self.files_list();
        let file = self.selected_file();
        match key {
            ' ' => match file {
                Some(file) if file.is_conflict() => LocalKey::Ask(Dialog::pick(
                    format!("Conflict in {}", file.path),
                    vec![
                        Choice::new("Keep my version", "ours: the branch you are on"),
                        Choice::new("Keep their version", "theirs: the branch coming in"),
                        Choice::new("Mark as resolved", "you fixed the file yourself"),
                    ],
                    0,
                    Purpose::Resolve(file.path.clone()),
                )),
                Some(file) if file.fully_staged() => LocalKey::Run(GitJob::one(
                    vec!["restore", "--staged", "--", &file.path],
                    format!("Unstaged {}", file.path),
                )),
                Some(file) => LocalKey::Run(GitJob::one(
                    vec!["add", "--", &file.path],
                    format!("Staged {}", file.path),
                )),
                None => LocalKey::Done,
            },
            'a' if files.is_empty() => LocalKey::Notice("Nothing has changed"),
            'a' if files.iter().all(FileStatus::fully_staged) => LocalKey::Run(GitJob::one(
                vec!["restore", "--staged", "--", ":/"],
                "Unstaged everything",
            )),
            'a' => LocalKey::Run(GitJob::one(vec!["add", "--all"], "Staged everything")),
            'c' if files.is_empty() => LocalKey::Notice("Nothing to commit"),
            'c' => {
                let all = !files.iter().any(FileStatus::has_staged);
                let title = if all {
                    "Commit all changes (nothing is staged)"
                } else {
                    "Commit staged changes"
                };
                LocalKey::Ask(Dialog::commit(title, "", Purpose::Commit { all }))
            }
            'A' => LocalKey::Ask(Dialog::confirm(
                "Amend",
                "Add the staged changes to the last commit, keeping its message?",
                Purpose::Amend,
            )),
            'd' => file.map_or(LocalKey::Done, |file| {
                LocalKey::Ask(Dialog::danger(
                    "Discard changes",
                    format!(
                        "Throw away every change to {}?\nThis can't be undone.",
                        file.path
                    ),
                    Purpose::Discard(file.clone()),
                ))
            }),
            'D' if !files.is_empty() => LocalKey::Ask(Dialog::danger(
                "Discard everything",
                "Throw away ALL uncommitted changes, including new files?\nThis can't be undone.",
                Purpose::DiscardAll,
            )),
            'S' if !files.is_empty() => LocalKey::Ask(Dialog::input(
                "Stash all changes",
                "",
                "A name for this stash",
                Purpose::StashAll,
            )),
            'i' => file.map_or(LocalKey::Done, |file| {
                LocalKey::Ask(Dialog::confirm(
                    "Ignore",
                    format!("Add {} to .gitignore?", file.path),
                    Purpose::Ignore(file.path.clone()),
                ))
            }),
            _ => LocalKey::Unhandled,
        }
    }

    fn branches_key(&self, key: char) -> LocalKey {
        if key == 'n' {
            return LocalKey::Ask(Dialog::input(
                "New branch",
                "",
                "Created from the current commit and checked out",
                Purpose::NewBranch(None),
            ));
        }
        let Some(branch) = self.selected_branch() else {
            return LocalKey::Unhandled;
        };
        let name = branch.name.clone();
        match key {
            ' ' if branch.current => LocalKey::Notice("Already on this branch"),
            ' ' => LocalKey::Run(GitJob::one(
                vec!["switch", &name],
                format!("Switched to {name}"),
            )),
            'd' | 'D' if branch.current => {
                LocalKey::Notice("You can't delete the branch you are on")
            }
            'd' => LocalKey::Ask(Dialog::danger(
                "Delete branch",
                format!("Delete {name}? (Only if it is merged.)"),
                Purpose::DeleteBranch { name, force: false },
            )),
            'D' => LocalKey::Ask(Dialog::danger(
                "Force delete branch",
                format!(
                    "Delete {name} even if it has unmerged commits?\nThose commits will be lost."
                ),
                Purpose::DeleteBranch { name, force: true },
            )),
            'R' => LocalKey::Ask(Dialog::input(
                format!("Rename {name}"),
                &name,
                "The new name",
                Purpose::RenameBranch(name.clone()),
            )),
            'm' if branch.current => LocalKey::Notice("Pick another branch to merge into this one"),
            'm' => LocalKey::Ask(Dialog::confirm(
                "Merge",
                format!("Merge {name} into {}?", self.current_branch()),
                Purpose::Merge(name),
            )),
            'b' if branch.current => LocalKey::Notice("Pick another branch to rebase onto"),
            'b' => LocalKey::Ask(Dialog::confirm(
                "Rebase",
                format!("Rebase {} onto {name}?", self.current_branch()),
                Purpose::Rebase(name),
            )),
            'u' if !branch.upstream.is_empty() => {
                LocalKey::Notice("This branch already has an upstream")
            }
            'u' | 'o' if !self.has_remote() => self.publish(),
            'o' => LocalKey::OpenPr(name),
            'u' => LocalKey::Run(GitJob::one(
                vec!["push", "--set-upstream", "origin", &name],
                format!("Pushed {name} and set its upstream"),
            )),
            _ => LocalKey::Unhandled,
        }
    }

    fn commits_key(&self, key: char) -> LocalKey {
        let Some(commit) = self.selected_commit() else {
            return LocalKey::Unhandled;
        };
        let hash = commit.hash.clone();
        let short = commit.short.clone();
        match key {
            ' ' => LocalKey::Ask(Dialog::confirm(
                "Check out commit",
                format!("Check out {short}? You'll be on a detached HEAD (no branch)."),
                Purpose::CheckoutCommit(hash),
            )),
            'n' => LocalKey::Ask(Dialog::input(
                format!("New branch at {short}"),
                "",
                "Created at this commit and checked out",
                Purpose::NewBranch(Some(hash)),
            )),
            't' => LocalKey::Ask(Dialog::confirm(
                "Revert",
                format!("Add a commit that undoes {short} “{}”?", commit.subject),
                Purpose::Revert(hash),
            )),
            'X' => LocalKey::Ask(Dialog::pick(
                format!("Reset the branch to {short}"),
                vec![
                    Choice::new("Soft", "keep the changes, staged"),
                    Choice::new("Mixed", "keep the changes, unstaged"),
                    Choice::new("Hard", "throw the changes away (can't be undone)"),
                ],
                1,
                Purpose::Reset(hash),
            )),
            'T' => LocalKey::Ask(Dialog::input(
                format!("Tag {short}"),
                "",
                "e.g. v1.2.0",
                Purpose::Tag(hash),
            )),
            'y' => LocalKey::Copy(hash),
            _ => LocalKey::Unhandled,
        }
    }

    fn stash_key(&self, key: char) -> LocalKey {
        if key == 'n' {
            return self.files_key('S');
        }
        let Some(stash) = self.selected_stash() else {
            return LocalKey::Unhandled;
        };
        let name = stash.name.clone();
        match key {
            ' ' => LocalKey::Run(GitJob::one(
                vec!["stash", "apply", &name],
                format!("Applied {name}"),
            )),
            'o' => LocalKey::Run(GitJob::one(
                vec!["stash", "pop", &name],
                format!("Popped {name}"),
            )),
            'd' => LocalKey::Ask(Dialog::danger(
                "Drop stash",
                format!("Delete {name} “{}”?", stash.message),
                Purpose::StashDrop(name),
            )),
            _ => LocalKey::Unhandled,
        }
    }

    /// Continue, abort or skip an unfinished rebase, merge, … .
    fn operation_menu(&self) -> LocalKey {
        let Some(op) = self.snapshot.as_ref().and_then(|s| s.status.operation) else {
            return LocalKey::Notice("No merge or rebase in progress");
        };
        let mut choices = vec![
            Choice::new("Continue", "after resolving and staging every conflict"),
            Choice::new("Abort", "go back to how things were before"),
        ];
        if op == Operation::Rebase {
            choices.push(Choice::new("Skip", "drop the commit that conflicts"));
        }
        LocalKey::Ask(Dialog::pick(
            format!("{} in progress", op.command()),
            choices,
            0,
            Purpose::Operation(op),
        ))
    }

    /// Whether the repository has a remote to fetch from and push to.
    pub fn has_remote(&self) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|s| !s.remotes.is_empty())
    }

    /// `e`: change a remote's address (or add `origin` if there is none).
    pub fn edit_remote(&self) -> LocalKey {
        let Some(snapshot) = &self.snapshot else {
            return LocalKey::Done;
        };
        match snapshot.remotes.as_slice() {
            [] => LocalKey::Ask(remote_dialog("origin", "", false)),
            [only] => LocalKey::Ask(remote_dialog(&only.name, &only.url, true)),
            many => LocalKey::Ask(Dialog::pick(
                "Change which remote?",
                many.iter()
                    .map(|r| Choice::new(r.name.clone(), r.url.clone()))
                    .collect(),
                0,
                Purpose::PickRemote(many.to_vec()),
            )),
        }
    }

    /// Asks for a name to create the repository on GitHub with, the first
    /// step of publishing it.
    fn publish(&self) -> LocalKey {
        if self.snapshot.is_none() {
            return LocalKey::Done;
        }
        if self.commit_list().is_empty() {
            return LocalKey::Notice("Commit something first (Files › c), then publish");
        }
        let name = self.git.as_ref().map(Git::name).unwrap_or_default();
        LocalKey::Ask(Dialog::input(
            "Publish to GitHub",
            &name,
            "The new repository's name, or ORG/NAME to create it in an organization",
            Purpose::PublishName,
        ))
    }

    fn current_branch(&self) -> String {
        self.snapshot
            .as_ref()
            .and_then(|s| s.status.branch.clone())
            .unwrap_or_else(|| "HEAD".to_owned())
    }

    /// Pushes the current branch, setting its upstream the first time.
    pub fn push(&self, force: bool) -> GitJob {
        let status = self.snapshot.as_ref().map(|s| &s.status);
        let branch = status.and_then(|s| s.branch.clone());
        let mut args = vec!["push".to_owned()];
        if force {
            args.push("--force-with-lease".to_owned());
        }
        if let (Some(branch), Some(None)) = (&branch, status.map(|s| &s.upstream)) {
            args.extend([
                "--set-upstream".to_owned(),
                "origin".to_owned(),
                branch.clone(),
            ]);
        }
        let mut job = GitJob::one(args, "Pushed");
        if !force {
            job.recover = Recover::ForcePush;
        }
        job
    }

    fn move_selection(&mut self, delta: isize) {
        let (state, count) = match self.panel {
            Panel::Status => return,
            Panel::Files => (
                &mut self.files,
                self.snapshot.as_ref().map_or(0, |s| s.status.files.len()),
            ),
            Panel::Branches => (
                &mut self.branches,
                self.snapshot.as_ref().map_or(0, |s| s.branches.len()),
            ),
            Panel::Commits => (
                &mut self.commits,
                self.snapshot.as_ref().map_or(0, |s| s.commits.len()),
            ),
            Panel::Stash => (
                &mut self.stashes,
                self.snapshot.as_ref().map_or(0, |s| s.stashes.len()),
            ),
        };
        if count == 0 {
            return;
        }
        let current = state.selected().unwrap_or(0);
        state.select(Some(current.saturating_add_signed(delta).min(count - 1)));
        self.preview.scroll = 0;
    }
}

/// Asks for the address of remote `name`, starting from `url`.
pub fn remote_dialog(name: &str, url: &str, exists: bool) -> Dialog {
    let title = if exists {
        format!("Change the address of {name}")
    } else {
        format!("Add remote {name}")
    };
    Dialog::input(
        title,
        url,
        "e.g. https://github.com/OWNER/REPO.git or git@github.com:OWNER/REPO.git",
        Purpose::SetRemote {
            name: name.to_owned(),
            exists,
            push: None,
        },
    )
}

/// Sets remote `name` to `url` (adding it if it doesn't exist), then
/// pushes `push` to it if given.
pub fn set_remote_job(name: &str, url: &str, exists: bool, push: Option<&str>) -> GitJob {
    let verb = if exists { "set-url" } else { "add" };
    let mut steps = vec![vec![
        "remote".to_owned(),
        verb.to_owned(),
        name.to_owned(),
        url.to_owned(),
    ]];
    let success = match push {
        Some(branch) => {
            steps.push(vec![
                "push".to_owned(),
                "--set-upstream".to_owned(),
                name.to_owned(),
                branch.to_owned(),
            ]);
            format!("{name} is {url}; pushed {branch}")
        }
        None => format!("{name} is now {url}"),
    };
    GitJob::new(steps, success)
}

/// `git pull`, optionally saying how to combine diverged branches.
pub fn pull(rebase: Option<bool>) -> GitJob {
    let mut args = vec!["pull", "--no-edit"];
    match rebase {
        Some(true) => args.push("--rebase"),
        Some(false) => args.push("--no-rebase"),
        None => {}
    }
    let mut job = GitJob::one(args, "Pulled");
    if rebase.is_none() {
        job.recover = Recover::PullHow;
    }
    job
}

/// The git commands a dialog's answer stands for, or `None` if the purpose
/// isn't a local git one (or the answer doesn't fit it).
pub fn job_for(purpose: &Purpose, answer: &Answer) -> Option<GitJob> {
    let text = match answer {
        Answer::Text(text) => text.as_str(),
        _ => "",
    };
    let choice = match answer {
        Answer::Choice(i) => Some(*i),
        _ => None,
    };
    Some(match purpose {
        Purpose::Init => GitJob::one(vec!["init"], "Created a git repository"),
        Purpose::SetRemote { name, exists, push } => {
            set_remote_job(name, text, *exists, push.as_deref())
        }
        Purpose::Commit { all } => {
            let Answer::Commit { summary, body } = answer else {
                return None;
            };
            let mut commit = vec!["commit".to_owned(), "-m".to_owned(), summary.clone()];
            if !body.is_empty() {
                commit.extend(["-m".to_owned(), body.clone()]);
            }
            let mut steps = Vec::new();
            if *all {
                steps.push(vec!["add".to_owned(), "--all".to_owned()]);
            }
            steps.push(commit);
            GitJob::new(steps, format!("Committed “{summary}”"))
        }
        Purpose::Amend => GitJob::one(
            vec!["commit", "--amend", "--no-edit"],
            "Amended the last commit",
        ),
        Purpose::Discard(file) => {
            let path = file.path.as_str();
            if file.is_untracked() {
                GitJob::one(vec!["clean", "-f", "--", path], format!("Deleted {path}"))
            } else if file.staged == 'A' {
                GitJob::one(vec!["rm", "-f", "--", path], format!("Deleted {path}"))
            } else {
                GitJob::one(
                    vec![
                        "restore",
                        "--source=HEAD",
                        "--staged",
                        "--worktree",
                        "--",
                        path,
                    ],
                    format!("Discarded changes to {path}"),
                )
            }
        }
        Purpose::DiscardAll => GitJob::new(
            [vec!["reset", "--hard", "--quiet"], vec!["clean", "-fd"]],
            "Discarded every change",
        ),
        Purpose::StashAll => GitJob::one(
            vec!["stash", "push", "--include-untracked", "-m", text],
            format!("Stashed “{text}”"),
        ),
        Purpose::StashDrop(name) => {
            GitJob::one(vec!["stash", "drop", name], format!("Dropped {name}"))
        }
        Purpose::Ignore(path) => {
            GitJob::one(vec!["!ignore", path], format!("Added {path} to .gitignore"))
        }
        Purpose::NewBranch(start) => {
            let mut args = vec!["switch", "-c", text];
            if let Some(start) = start {
                args.push(start);
            }
            GitJob::one(args, format!("Created and switched to {text}"))
        }
        Purpose::DeleteBranch { name, force } => GitJob::one(
            vec!["branch", if *force { "-D" } else { "-d" }, name],
            format!("Deleted {name}"),
        ),
        Purpose::RenameBranch(old) => GitJob::one(
            vec!["branch", "-m", old, text],
            format!("Renamed {old} to {text}"),
        ),
        Purpose::Merge(name) => {
            GitJob::one(vec!["merge", "--no-edit", name], format!("Merged {name}"))
        }
        Purpose::Rebase(name) => GitJob::one(vec!["rebase", name], format!("Rebased onto {name}")),
        _ => return history_job(purpose, text, choice),
    })
}

/// The jobs for commit-history purposes (checkout, revert, reset, …).
fn history_job(purpose: &Purpose, text: &str, choice: Option<usize>) -> Option<GitJob> {
    Some(match purpose {
        Purpose::CheckoutCommit(hash) => GitJob::one(
            vec!["checkout", "--quiet", hash],
            format!("Checked out {}", &hash[..hash.len().min(7)]),
        ),
        Purpose::Revert(hash) => GitJob::one(
            vec!["revert", "--no-edit", hash],
            format!("Reverted {}", &hash[..hash.len().min(7)]),
        ),
        Purpose::Reset(hash) => {
            let mode = ["--soft", "--mixed", "--hard"][choice?.min(2)];
            GitJob::one(
                vec!["reset", mode, hash],
                format!("Reset ({}) to {}", &mode[2..], &hash[..hash.len().min(7)]),
            )
        }
        Purpose::Tag(hash) => GitJob::one(vec!["tag", text, hash], format!("Tagged {text}")),
        Purpose::Resolve(path) => match choice? {
            0 => GitJob::new(
                [
                    vec!["checkout", "--ours", "--", path],
                    vec!["add", "--", path],
                ],
                format!("Kept your version of {path}"),
            ),
            1 => GitJob::new(
                [
                    vec!["checkout", "--theirs", "--", path],
                    vec!["add", "--", path],
                ],
                format!("Kept their version of {path}"),
            ),
            _ => GitJob::one(
                vec!["add", "--", path],
                format!("Marked {path} as resolved"),
            ),
        },
        Purpose::Operation(op) => {
            let verb = ["--continue", "--abort", "--skip"][choice?.min(2)];
            GitJob::one(
                vec![op.command(), verb],
                format!("{} {}", op.command(), &verb[2..]),
            )
        }
        Purpose::ForcePush => {
            let mut job = GitJob::one(vec!["push", "--force-with-lease"], "Force-pushed");
            job.recover = Recover::Nothing;
            job
        }
        Purpose::PullHow => pull(Some(choice? == 1)),
        _ => return None,
    })
}

fn clamp(state: &mut TableState, count: usize) {
    if count == 0 {
        state.select(None);
    } else {
        state.select(Some(state.selected().unwrap_or(0).min(count - 1)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::Status;
    use pretty_assertions::assert_eq;
    use std::path::PathBuf;

    fn file(staged: char, unstaged: char, path: &str) -> FileStatus {
        FileStatus {
            staged,
            unstaged,
            path: path.into(),
            from: None,
        }
    }

    fn view(files: Vec<FileStatus>) -> LocalView {
        let mut view = LocalView {
            git: Some(Git {
                root: PathBuf::from("."),
            }),
            ..LocalView::default()
        };
        view.finish::<()>(Ok(Snapshot {
            status: Status {
                branch: Some("main".into()),
                files,
                ..Status::default()
            },
            ..Snapshot::default()
        }));
        view
    }

    fn press(view: &mut LocalView, c: char) -> LocalKey {
        view.handle_key(KeyEvent::from(KeyCode::Char(c)))
    }

    #[test]
    fn space_should_stage_an_unstaged_file() {
        let mut view = view(vec![file(' ', 'M', "a.rs")]);
        let LocalKey::Run(job) = press(&mut view, ' ') else {
            panic!("expected a job");
        };
        assert_eq!(job.steps, [["add", "--", "a.rs"]]);
    }

    #[test]
    fn space_should_unstage_a_staged_file() {
        let mut view = view(vec![file('M', ' ', "a.rs")]);
        let LocalKey::Run(job) = press(&mut view, ' ') else {
            panic!("expected a job");
        };
        assert_eq!(job.steps[0][0], "restore");
    }

    #[test]
    fn commit_without_staged_files_should_offer_to_commit_everything() {
        let mut view = view(vec![file(' ', 'M', "a.rs")]);
        let LocalKey::Ask(dialog) = press(&mut view, 'c') else {
            panic!("expected a dialog");
        };
        assert_eq!(dialog.purpose, Purpose::Commit { all: true });
        let job = job_for(
            &dialog.purpose,
            &Answer::Commit {
                summary: "Fix".into(),
                body: String::new(),
            },
        )
        .unwrap();
        assert_eq!(
            job.steps,
            [vec!["add", "--all"], vec!["commit", "-m", "Fix"]]
        );
    }

    #[test]
    fn discarding_a_new_file_should_delete_it() {
        let job = job_for(&Purpose::Discard(file('?', '?', "x")), &Answer::Yes).unwrap();
        assert_eq!(job.steps, [["clean", "-f", "--", "x"]]);
    }

    #[test]
    fn number_keys_should_switch_panels() {
        let mut view = view(Vec::new());
        press(&mut view, '4');
        assert_eq!(view.panel, Panel::Commits);
    }

    #[test]
    fn hard_reset_should_use_the_third_choice() {
        let job = job_for(&Purpose::Reset("abcdef123".into()), &Answer::Choice(2)).unwrap();
        assert_eq!(job.steps, [["reset", "--hard", "abcdef123"]]);
    }

    #[test]
    fn first_push_should_set_the_upstream() {
        let view = view(Vec::new());
        assert_eq!(
            view.push(false).steps,
            [["push", "--set-upstream", "origin", "main"]]
        );
    }

    fn commit() -> Commit {
        Commit {
            hash: "abc123".into(),
            short: "abc123".into(),
            author: "me".into(),
            date: 0,
            refs: String::new(),
            subject: "First".into(),
            pushed: false,
        }
    }

    #[test]
    fn push_without_a_remote_should_offer_to_publish() {
        let mut view = view(Vec::new());
        if let Some(snapshot) = view.snapshot.as_mut() {
            snapshot.commits.push(commit());
        }
        let LocalKey::Ask(dialog) = press(&mut view, 'P') else {
            panic!("expected the publish dialog");
        };
        assert_eq!(dialog.purpose, Purpose::PublishName);
        assert!(matches!(press(&mut view, 'p'), LocalKey::Notice(_)));
    }

    #[test]
    fn publishing_without_commits_should_ask_for_a_commit_first() {
        let mut view = view(Vec::new());
        assert!(matches!(press(&mut view, 'P'), LocalKey::Notice(_)));
    }

    #[test]
    fn push_with_a_remote_should_push() {
        let mut view = view(Vec::new());
        if let Some(snapshot) = view.snapshot.as_mut() {
            snapshot.remotes.push(crate::local::Remote {
                name: "origin".into(),
                url: "https://github.com/o/r.git".into(),
            });
        }
        assert!(matches!(press(&mut view, 'P'), LocalKey::Run(_)));
    }

    #[test]
    fn setting_a_new_origin_should_add_it_and_push() {
        let job = job_for(
            &Purpose::SetRemote {
                name: "origin".into(),
                exists: false,
                push: Some("main".into()),
            },
            &Answer::Text("git@github.com:o/r.git".into()),
        )
        .unwrap();
        assert_eq!(
            job.steps,
            [
                vec!["remote", "add", "origin", "git@github.com:o/r.git"],
                vec!["push", "--set-upstream", "origin", "main"],
            ]
        );
    }

    #[test]
    fn e_in_status_should_edit_the_only_remote() {
        let mut view = view(Vec::new());
        if let Some(snapshot) = view.snapshot.as_mut() {
            snapshot.remotes.push(crate::local::Remote {
                name: "origin".into(),
                url: "https://github.com/o/r.git".into(),
            });
        }
        press(&mut view, '1');
        let LocalKey::Ask(dialog) = press(&mut view, 'e') else {
            panic!("expected the remote dialog");
        };
        assert!(matches!(
            dialog.purpose,
            Purpose::SetRemote { exists: true, .. }
        ));
    }

    #[test]
    fn outside_a_repository_capital_i_should_offer_git_init() {
        let mut view = LocalView::default();
        assert!(matches!(press(&mut view, 'I'), LocalKey::Ask(_)));
        assert_eq!(press(&mut view, 'j'), LocalKey::Unhandled);
    }
}
