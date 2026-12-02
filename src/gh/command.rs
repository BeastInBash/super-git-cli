//! A `gh` invocation as plain data, so it can be previewed, tested and run.

use std::fmt;

/// The arguments of one `gh` invocation (without the leading `gh`).
///
/// Keeping commands as data lets super-git show users the exact `gh` command
/// it is about to run, and lets tests assert on arguments without spawning
/// processes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GhCommand {
    args: Vec<String>,
    env: Vec<(String, String)>,
}

impl GhCommand {
    /// Starts a command from its leading arguments, e.g. `["pr", "list"]`.
    pub fn new<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            args: args.into_iter().map(Into::into).collect(),
            env: Vec::new(),
        }
    }

    /// Sets an environment variable for this invocation only. It is not
    /// part of the previewed command.
    #[must_use]
    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Appends a single argument.
    #[must_use]
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    /// Appends `flag value`.
    #[must_use]
    pub fn flag(self, flag: &str, value: impl Into<String>) -> Self {
        self.arg(flag).arg(value)
    }

    /// Appends `flag value` only when there is a value.
    #[must_use]
    pub fn flag_opt(self, flag: &str, value: Option<&str>) -> Self {
        match value {
            Some(value) => self.flag(flag, value),
            None => self,
        }
    }

    /// Appends `flag` only when `enabled` is true.
    #[must_use]
    pub fn switch(self, flag: &str, enabled: bool) -> Self {
        if enabled { self.arg(flag) } else { self }
    }

    /// The command without its flags, e.g. `gh pr list`, for error messages.
    pub fn summary(&self) -> String {
        let words = self.args.iter().take_while(|a| !a.starts_with('-'));
        std::iter::once("gh")
            .chain(words.map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The arguments passed to `gh`.
    pub fn args(&self) -> &[String] {
        &self.args
    }

    /// Extra environment variables for this invocation.
    pub fn envs(&self) -> &[(String, String)] {
        &self.env
    }
}

/// Renders the command the way a user would type it in a POSIX shell.
impl fmt::Display for GhCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("gh")?;
        for arg in &self.args {
            write!(f, " {}", shell_quote(arg))?;
        }
        Ok(())
    }
}

/// Quotes `arg` for a POSIX shell only when it needs quoting.
fn shell_quote(arg: &str) -> String {
    let is_safe = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@,+%".contains(c));
    if is_safe {
        arg.to_owned()
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn display_should_leave_plain_arguments_unquoted() {
        let cmd = GhCommand::new(["pr", "checkout", "42"]);
        assert_eq!(cmd.to_string(), "gh pr checkout 42");
    }

    #[test]
    fn display_should_quote_arguments_with_spaces() {
        let cmd = GhCommand::new(["pr", "create"]).flag("--title", "Fix the bug");
        assert_eq!(cmd.to_string(), "gh pr create --title 'Fix the bug'");
    }

    #[test]
    fn display_should_escape_single_quotes() {
        let cmd = GhCommand::new(["pr", "create"]).flag("--title", "it's");
        assert_eq!(cmd.to_string(), r"gh pr create --title 'it'\''s'");
    }

    #[test]
    fn display_should_quote_empty_arguments() {
        let cmd = GhCommand::new(["pr", "create"]).flag("--body", "");
        assert_eq!(cmd.to_string(), "gh pr create --body ''");
    }

    #[test]
    fn summary_should_stop_at_the_first_flag() {
        let cmd = GhCommand::new(["pr", "list"]).flag("--json", "number,title");
        assert_eq!(cmd.summary(), "gh pr list");
    }

    #[test]
    fn switch_should_omit_disabled_flags() {
        let cmd = GhCommand::new(["pr", "create"]).switch("--draft", false);
        assert_eq!(cmd.args(), ["pr", "create"]);
    }
}
