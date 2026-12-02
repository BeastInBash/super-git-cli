//! The crate-level error type.

use std::io;

use inquire::InquireError;

use crate::gh::GhError;

/// Errors produced by super-git commands.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A `gh` invocation failed.
    #[error(transparent)]
    Gh(#[from] GhError),

    /// An interactive prompt failed.
    #[error("prompt failed")]
    Prompt(#[source] InquireError),

    /// The user cancelled a prompt (Esc or Ctrl-C).
    #[error("cancelled")]
    Cancelled,

    /// `gh` has no logged-in accounts.
    #[error("you are not logged in to GitHub; run `gh auth login`")]
    NotLoggedIn,

    /// `--account` named a login `gh` does not know.
    #[error("no logged-in account named `{login}` (available: {available})")]
    UnknownAccount {
        /// The requested login.
        login: String,
        /// Comma-separated logins that are available.
        available: String,
    },

    /// Updating needs Rust's `cargo`, which is not installed.
    #[error(
        "updating needs Rust's `cargo`, which was not found; run ./install.sh from a clone of the repository"
    )]
    CargoMissing,

    /// `cargo install` failed while updating.
    #[error("the update failed; see cargo's output above (your current version is unchanged)")]
    UpdateFailed,

    /// A local `git` command failed.
    #[error(transparent)]
    Git(#[from] crate::git::GitError),

    /// A file could not be read or written.
    #[error("could not write {path}")]
    File {
        /// The file.
        path: String,
        /// The OS error.
        #[source]
        source: io::Error,
    },

    /// A workflow name matched none of the repository's workflows.
    #[error("no active workflow named `{name}` (available: {available})")]
    UnknownWorkflow {
        /// The requested name.
        name: String,
        /// Comma-separated names of the active workflows.
        available: String,
    },

    /// The folder can't be synced as it is; the message says why and what to do.
    #[error("{0}")]
    CannotSync(String),

    /// `git pull --rebase` stopped on conflicts; the user resolves them in git.
    #[error("sync stopped because of conflicts (see above)")]
    SyncConflict,

    /// The file browser can't open; the message says why.
    #[error("{0}")]
    CannotBrowse(String),

    /// A picker had nothing to offer, e.g. no open pull requests.
    #[error("no {0} found")]
    NothingToPick(&'static str),

    /// The terminal could not be set up or drawn to.
    #[error("terminal error")]
    Terminal(#[from] io::Error),
}

impl From<InquireError> for Error {
    fn from(err: InquireError) -> Self {
        match err {
            InquireError::OperationCanceled | InquireError::OperationInterrupted => Self::Cancelled,
            other => Self::Prompt(other),
        }
    }
}

/// Shorthand for results in this crate.
pub type Result<T, E = Error> = std::result::Result<T, E>;
