//! Errors raised while talking to the `gh` binary.

use std::io;

/// Everything that can go wrong when invoking `gh`.
#[derive(Debug, thiserror::Error)]
pub enum GhError {
    /// `gh` is not on `PATH`.
    #[error(
        "the GitHub CLI (`gh`) was not found on your PATH; install it from https://cli.github.com"
    )]
    NotInstalled,

    /// The process could not be started for a reason other than a missing binary.
    #[error("failed to run `{command}`")]
    Spawn {
        /// The command that could not be started.
        command: String,
        /// The underlying OS error.
        #[source]
        source: io::Error,
    },

    /// `gh` ran but exited unsuccessfully.
    #[error("`{command}` failed{}{}", exit_suffix(*.code), stderr_suffix(.stderr))]
    Failed {
        /// The command that failed.
        command: String,
        /// The exit code, if the process was not killed by a signal.
        code: Option<i32>,
        /// What `gh` printed to stderr (empty for interactive commands).
        stderr: String,
    },

    /// `gh` succeeded but its JSON output did not match what we expected.
    #[error("could not understand the output of `{command}`")]
    Parse {
        /// The command whose output could not be parsed.
        command: String,
        /// The JSON error.
        #[source]
        source: serde_json::Error,
    },
}

fn exit_suffix(code: Option<i32>) -> String {
    code.map(|c| format!(" with exit code {c}"))
        .unwrap_or_default()
}

fn stderr_suffix(stderr: &str) -> String {
    let trimmed = stderr.trim();
    if trimmed.is_empty() {
        String::new()
    } else {
        format!(": {trimmed}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn failed_should_include_exit_code_and_stderr() {
        let err = GhError::Failed {
            command: "gh pr list".into(),
            code: Some(1),
            stderr: "no git remotes found\n".into(),
        };
        assert_eq!(
            err.to_string(),
            "`gh pr list` failed with exit code 1: no git remotes found"
        );
    }

    #[test]
    fn failed_should_omit_empty_stderr() {
        let err = GhError::Failed {
            command: "gh pr checkout 3".into(),
            code: Some(1),
            stderr: String::new(),
        };
        assert_eq!(
            err.to_string(),
            "`gh pr checkout 3` failed with exit code 1"
        );
    }
}
