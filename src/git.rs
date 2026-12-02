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
    fn new(args: &[&str]) -> Self {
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
        assert!(first_commit_steps(&state, "Init").is_empty());
    }

    /// A fresh, empty folder under the system temp dir, removed on drop.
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
