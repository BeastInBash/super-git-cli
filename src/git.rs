//! The few local `git` operations super-git needs, e.g. to publish a folder
//! that is not a repository yet.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What the current folder is, from git's point of view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderState {
    /// Not inside a git repository.
    NotARepository,
    /// A repository without any commits yet.
    NoCommits {
        /// The repository's top-level folder.
        root: PathBuf,
    },
    /// A repository with commits and no `origin` remote.
    Unpublished {
        /// The repository's top-level folder.
        root: PathBuf,
    },
    /// A repository that already has an `origin` remote.
    Published {
        /// The repository's top-level folder.
        root: PathBuf,
        /// Where `origin` points.
        origin: String,
    },
}

/// Works out the state of `dir`. A missing `git` counts as "not a repository".
pub fn folder_state(dir: &Path) -> FolderState {
    let Some(root) = output(dir, &["rev-parse", "--show-toplevel"]) else {
        return FolderState::NotARepository;
    };
    let root = PathBuf::from(root);
    if output(dir, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_none() {
        return FolderState::NoCommits { root };
    }
    match output(dir, &["remote", "get-url", "origin"]) {
        Some(origin) => FolderState::Published { root, origin },
        None => FolderState::Unpublished { root },
    }
}

/// Runs `git args…` in `dir` and returns its trimmed stdout, or `None` if it
/// fails or `git` is missing.
fn output(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// One `git` invocation, displayable as the command a user would type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitStep {
    args: Vec<String>,
}

impl GitStep {
    pub(crate) fn new(args: &[&str]) -> Self {
        Self {
            args: args.iter().map(|&a| a.to_owned()).collect(),
        }
    }

    /// Runs the step in `dir`, with git's output hidden unless it fails.
    ///
    /// # Errors
    /// Fails if `git` cannot be started or exits unsuccessfully.
    pub fn run(&self, dir: &Path) -> Result<(), GitError> {
        let out = Command::new("git")
            .args(&self.args)
            .current_dir(dir)
            .stdin(Stdio::null())
            .output()
            .map_err(|source| GitError::Spawn {
                command: self.to_string(),
                source,
            })?;
        if out.status.success() {
            Ok(())
        } else {
            Err(GitError::Failed {
                command: self.to_string(),
                stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            })
        }
    }
}

impl GitStep {
    /// Runs the step attached to the terminal, so git's own output (and any
    /// prompt, e.g. for a signing passphrase) reaches the user.
    ///
    /// # Errors
    /// Fails if git cannot be started or exits unsuccessfully.
    pub fn run_live(&self, dir: &Path) -> Result<(), GitError> {
        let status = Command::new("git")
            .args(&self.args)
            .current_dir(dir)
            .status()
            .map_err(|source| GitError::Spawn {
                command: self.to_string(),
                source,
            })?;
        if status.success() {
            Ok(())
        } else {
            Err(GitError::Failed {
                command: self.to_string(),
                stderr: String::new(),
            })
        }
    }

    /// Whether this step is a `git pull`.
    pub fn is_pull(&self) -> bool {
        self.args.first().is_some_and(|a| a == "pull")
    }
}

/// The checked-out branch, or `None` when HEAD is detached.
pub fn current_branch(dir: &Path) -> Option<String> {
    output(dir, &["symbolic-ref", "--quiet", "--short", "HEAD"])
}

/// The branch's upstream, e.g. `origin/main`, if it has one.
pub fn upstream(dir: &Path) -> Option<String> {
    output(
        dir,
        &[
            "rev-parse",
            "--abbrev-ref",
            "--symbolic-full-name",
            "@{upstream}",
        ],
    )
}

/// Whether `origin` has a branch called `branch` (asks the remote).
pub fn remote_branch_exists(dir: &Path, branch: &str) -> bool {
    output(
        dir,
        &["ls-remote", "--exit-code", "--heads", "origin", branch],
    )
    .is_some()
}

/// A rebase, merge or cherry-pick that was started and not finished.
pub fn operation_in_progress(dir: &Path) -> Option<&'static str> {
    let markers = [
        ("rebase-merge", "a rebase"),
        ("rebase-apply", "a rebase"),
        ("MERGE_HEAD", "a merge"),
        ("CHERRY_PICK_HEAD", "a cherry-pick"),
    ];
    markers.into_iter().find_map(|(marker, name)| {
        let path = output(dir, &["rev-parse", "--git-path", marker])?;
        dir.join(path).exists().then_some(name)
    })
}

/// A changed file in the working tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// The two-letter `git status --porcelain` code, e.g. ` M` or `??`.
    pub code: String,
    /// The path, relative to the repository root.
    pub path: String,
}

impl Change {
    /// What happened to the file, in words.
    pub fn kind(&self) -> ChangeKind {
        let code = self.code.as_str();
        if code == "??" || code.contains('A') {
            ChangeKind::Added
        } else if code.contains('D') {
            ChangeKind::Deleted
        } else if code.contains('R') {
            ChangeKind::Renamed
        } else {
            ChangeKind::Modified
        }
    }

    fn file_name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

/// What happened to a changed file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    /// A new file.
    Added,
    /// A changed file.
    Modified,
    /// A removed file.
    Deleted,
    /// A moved file.
    Renamed,
}

impl ChangeKind {
    /// A short label for lists.
    pub fn label(self) -> &'static str {
        match self {
            Self::Added => "new",
            Self::Modified => "modified",
            Self::Deleted => "deleted",
            Self::Renamed => "renamed",
        }
    }
}

/// Uncommitted changes, including untracked files.
pub fn changes(dir: &Path) -> Vec<Change> {
    // Not `output`: its trimming would eat the leading space of ` M path`.
    let out = Command::new("git")
        .args(["status", "--porcelain=v1", "--untracked-files=all"])
        .current_dir(dir)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    match out {
        Ok(out) if out.status.success() => parse_status(&String::from_utf8_lossy(&out.stdout)),
        _ => Vec::new(),
    }
}

fn parse_status(out: &str) -> Vec<Change> {
    out.lines()
        .filter(|line| line.len() > 3)
        .map(|line| {
            let path = &line[3..];
            // Renames are listed as `old -> new`; the new path is the one that remains.
            let path = path.rsplit(" -> ").next().unwrap_or(path);
            Change {
                code: line[..2].to_owned(),
                path: path.trim_matches('"').to_owned(),
            }
        })
        .collect()
}

/// A commit message describing `changes`, e.g. `Update main.rs, cli.rs` or
/// `Add 4 files`.
pub fn suggested_message(changes: &[Change]) -> String {
    let verb = if changes.iter().all(|c| c.kind() == ChangeKind::Added) {
        "Add"
    } else if changes.iter().all(|c| c.kind() == ChangeKind::Deleted) {
        "Delete"
    } else {
        "Update"
    };
    match changes {
        [] => "Update".to_owned(),
        [_, _, _, _, ..] => format!("{verb} {} files", changes.len()),
        _ => {
            let names: Vec<&str> = changes.iter().map(Change::file_name).collect();
            format!("{verb} {}", names.join(", "))
        }
    }
}

/// The state `sync` works from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncPlan {
    /// The commit message, or `None` when there is nothing to commit.
    pub message: Option<String>,
    /// The checked-out branch.
    pub branch: String,
    /// Whether the branch already tracks a remote branch.
    pub has_upstream: bool,
    /// Whether `origin` already has a branch with this name.
    pub remote_branch_exists: bool,
}

/// The git steps that commit (if needed), bring in remote changes and push.
pub fn sync_steps(plan: &SyncPlan) -> Vec<GitStep> {
    let mut steps = Vec::new();
    if let Some(message) = &plan.message {
        steps.push(GitStep::new(&["add", "--all"]));
        steps.push(GitStep::new(&["commit", "--message", message]));
    }
    if plan.has_upstream {
        steps.push(GitStep::new(&["pull", "--rebase"]));
        steps.push(GitStep::new(&["push"]));
    } else {
        if plan.remote_branch_exists {
            steps.push(GitStep::new(&["pull", "--rebase", "origin", &plan.branch]));
        }
        steps.push(GitStep::new(&[
            "push",
            "--set-upstream",
            "origin",
            &plan.branch,
        ]));
    }
    steps
}

impl fmt::Display for GitStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("git")?;
        for arg in &self.args {
            if arg.contains(' ') {
                write!(f, " '{arg}'")?;
            } else {
                write!(f, " {arg}")?;
            }
        }
        Ok(())
    }
}

/// The steps that give a folder in `state` its first commit.
pub fn first_commit_steps(state: &FolderState, message: &str) -> Vec<GitStep> {
    let commit = [
        GitStep::new(&["add", "--all"]),
        GitStep::new(&["commit", "--message", message]),
    ];
    match state {
        FolderState::NotARepository => std::iter::once(GitStep::new(&["init"]))
            .chain(commit)
            .collect(),
        FolderState::NoCommits { .. } => commit.to_vec(),
        FolderState::Unpublished { .. } | FolderState::Published { .. } => Vec::new(),
    }
}

/// A failed local `git` operation.
#[derive(Debug, thiserror::Error)]
pub enum GitError {
    /// `git` could not be started (usually: not installed).
    #[error("could not run `{command}`; is git installed?")]
    Spawn {
        /// The command.
        command: String,
        /// The OS error.
        #[source]
        source: io::Error,
    },
    /// `git` exited unsuccessfully.
    #[error("`{command}` failed: {stderr}")]
    Failed {
        /// The command.
        command: String,
        /// What git printed to stderr.
        stderr: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn rendered(steps: &[GitStep]) -> Vec<String> {
        steps.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn new_folder_should_be_initialised_then_committed() {
        assert_eq!(
            rendered(&first_commit_steps(
                &FolderState::NotARepository,
                "Initial commit"
            )),
            [
                "git init",
                "git add --all",
                "git commit --message 'Initial commit'"
            ]
        );
    }

    #[test]
    fn repository_without_commits_should_only_commit() {
        let state = FolderState::NoCommits {
            root: PathBuf::from("/x"),
        };
        assert_eq!(first_commit_steps(&state, "Init").len(), 2);
    }

    #[test]
    fn repository_with_commits_needs_no_steps() {
        let state = FolderState::Unpublished {
            root: PathBuf::from("/x"),
        };
        assert_eq!(first_commit_steps(&state, "Init"), Vec::new());
    }

    /// A fresh, empty folder under the system temp dir, removed on drop.
    fn change(code: &str, path: &str) -> Change {
        Change {
            code: code.to_owned(),
            path: path.to_owned(),
        }
    }

    #[test]
    fn status_should_parse_codes_and_renames() {
        assert_eq!(
            parse_status(" M src/main.rs\n?? notes.md\nR  old.rs -> new.rs\n"),
            [
                change(" M", "src/main.rs"),
                change("??", "notes.md"),
                change("R ", "new.rs")
            ]
        );
    }

    #[test]
    fn message_should_name_up_to_three_files() {
        let changes = [change(" M", "src/main.rs"), change("??", "notes.md")];
        assert_eq!(suggested_message(&changes), "Update main.rs, notes.md");
    }

    #[test]
    fn message_should_count_many_new_files() {
        let changes = vec![change("??", "a"); 5];
        assert_eq!(suggested_message(&changes), "Add 5 files");
    }

    #[test]
    fn sync_with_upstream_should_commit_pull_and_push() {
        let plan = SyncPlan {
            message: Some("Fix typo".into()),
            branch: "main".into(),
            has_upstream: true,
            remote_branch_exists: true,
        };
        assert_eq!(
            rendered(&sync_steps(&plan)),
            [
                "git add --all",
                "git commit --message 'Fix typo'",
                "git pull --rebase",
                "git push"
            ]
        );
    }

    #[test]
    fn new_branch_should_be_pushed_with_upstream() {
        let plan = SyncPlan {
            message: None,
            branch: "feat/x".into(),
            has_upstream: false,
            remote_branch_exists: false,
        };
        assert_eq!(
            rendered(&sync_steps(&plan)),
            ["git push --set-upstream origin feat/x"]
        );
    }

    #[test]
    fn untracked_existing_remote_branch_should_be_pulled_first() {
        let plan = SyncPlan {
            message: None,
            branch: "dev".into(),
            has_upstream: false,
            remote_branch_exists: true,
        };
        assert_eq!(
            sync_steps(&plan)[0].to_string(),
            "git pull --rebase origin dev"
        );
    }

    struct TempFolder(PathBuf);

    impl TempFolder {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("super-git-test-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempFolder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn changes_should_keep_the_first_path_intact() {
        let folder = TempFolder::new("changes");
        let git = |args: &[&str]| GitStep::new(args).run(&folder.0).unwrap();
        git(&["init", "--quiet"]);
        std::fs::write(folder.0.join("notes.txt"), "one\n").unwrap();
        git(&["add", "notes.txt"]);
        git(&[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.com",
            "commit",
            "--quiet",
            "-m",
            "init",
        ]);
        std::fs::write(folder.0.join("notes.txt"), "two\n").unwrap();
        assert_eq!(changes(&folder.0), [change(" M", "notes.txt")]);
    }

    #[test]
    fn folder_state_should_detect_a_plain_folder() {
        let folder = TempFolder::new("plain");
        assert_eq!(folder_state(&folder.0), FolderState::NotARepository);
    }

    #[test]
    fn folder_state_should_detect_a_repository_without_commits() {
        let folder = TempFolder::new("empty-repo");
        GitStep::new(&["init", "--quiet"]).run(&folder.0).unwrap();
        assert!(matches!(
            folder_state(&folder.0),
            FolderState::NoCommits { .. }
        ));
    }
}
