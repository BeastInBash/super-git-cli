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

    /// There were no pull requests to choose from.
    #[error("no open pull requests found")]
    NoPullRequests,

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
