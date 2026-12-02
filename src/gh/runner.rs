//! Process execution, behind a trait so the rest of the code can be tested
//! without a real `gh` binary.

use std::io;
use std::process::{Command, Stdio};

use super::{GhCommand, GhError};

/// Executes `gh` commands.
pub trait Runner {
    /// Runs `cmd` with captured output and returns its stdout.
    ///
    /// # Errors
    /// Returns an error if `gh` cannot be started or exits unsuccessfully.
    fn capture(&self, cmd: &GhCommand) -> Result<String, GhError>;

    /// Runs `cmd` attached to the user's terminal, so `gh` can prompt,
    /// page or print colored output itself.
    ///
    /// # Errors
    /// Returns an error if `gh` cannot be started or exits unsuccessfully.
    fn interactive(&self, cmd: &GhCommand) -> Result<(), GhError>;

    /// Like [`Runner::capture`], but returns stdout's raw bytes, so binary
    /// output (e.g. an image file) survives.
    ///
    /// # Errors
    /// Returns an error if `gh` cannot be started or exits unsuccessfully.
    fn capture_bytes(&self, cmd: &GhCommand) -> Result<Vec<u8>, GhError> {
        self.capture(cmd).map(String::into_bytes)
    }

    /// Starts `cmd` without waiting for it and with all output discarded,
    /// e.g. to open a browser tab.
    ///
    /// # Errors
    /// Returns an error if `gh` cannot be started.
    fn detached(&self, cmd: &GhCommand) -> Result<(), GhError>;
}

/// Runs the real `gh` binary found on `PATH`.
#[derive(Debug, Clone, Default)]
pub struct SystemRunner {
    repo: Option<String>,
}

impl SystemRunner {
    /// Creates a runner. When `repo` (`OWNER/REPO`) is given, every command
    /// targets it through `GH_REPO` instead of the repository in the
    /// current directory.
    pub fn new(repo: Option<String>) -> Self {
        Self { repo }
    }

    fn command(&self, cmd: &GhCommand) -> Command {
        let mut command = Command::new("gh");
        command.args(cmd.args());
        command.envs(cmd.envs().iter().map(|(k, v)| (k, v)));
        if let Some(repo) = &self.repo {
            command.env("GH_REPO", repo);
        }
        command
    }

    fn spawn_error(cmd: &GhCommand, source: io::Error) -> GhError {
        if source.kind() == io::ErrorKind::NotFound {
            GhError::NotInstalled
        } else {
            GhError::Spawn {
                command: cmd.summary(),
                source,
            }
        }
    }
}

impl Runner for SystemRunner {
    fn capture(&self, cmd: &GhCommand) -> Result<String, GhError> {
        let output = self
            .command(cmd)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| Self::spawn_error(cmd, e))?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            Err(GhError::Failed {
                command: cmd.summary(),
                code: output.status.code(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            })
        }
    }

    fn capture_bytes(&self, cmd: &GhCommand) -> Result<Vec<u8>, GhError> {
        let output = self
            .command(cmd)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| Self::spawn_error(cmd, e))?;
        if output.status.success() {
            Ok(output.stdout)
        } else {
            Err(GhError::Failed {
                command: cmd.summary(),
                code: output.status.code(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            })
        }
    }

    fn interactive(&self, cmd: &GhCommand) -> Result<(), GhError> {
        let status = self
            .command(cmd)
            .status()
            .map_err(|e| Self::spawn_error(cmd, e))?;
        if status.success() {
            Ok(())
        } else {
            Err(GhError::Failed {
                command: cmd.summary(),
                code: status.code(),
                stderr: String::new(),
            })
        }
    }

    fn detached(&self, cmd: &GhCommand) -> Result<(), GhError> {
        // The child is intentionally not awaited: it only opens a browser.
        self.command(cmd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(drop)
            .map_err(|e| Self::spawn_error(cmd, e))
    }
}
