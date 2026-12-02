//! Issues and labels (`gh issue …`, `gh label list`).

use std::fmt;

use serde::Deserialize;

use super::GhCommand;
use super::pr::{Author, Label};

/// Fields requested from `gh issue list --json`; must match [`Issue`].
const ISSUE_JSON_FIELDS: &str =
    "number,title,author,labels,assignees,state,url,body,createdAt,updatedAt";

/// An issue as reported by `gh issue list --json`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    /// The issue number.
    pub number: u64,
    /// The title.
    pub title: String,
    /// Who opened it.
    pub author: Author,
    /// Labels applied to it.
    #[serde(default)]
    pub labels: Vec<Label>,
    /// People assigned to it.
    #[serde(default)]
    pub assignees: Vec<Author>,
    /// `OPEN` or `CLOSED`.
    pub state: String,
    /// Its web address.
    pub url: String,
    /// The description (Markdown).
    #[serde(default)]
    pub body: String,
    /// When it was opened (RFC 3339).
    pub created_at: String,
    /// When it last changed (RFC 3339).
    pub updated_at: String,
}

impl Issue {
    /// Whether the issue is closed.
    pub fn is_closed(&self) -> bool {
        self.state == "CLOSED"
    }

    /// Label names, comma-separated.
    pub fn label_names(&self) -> String {
        join(self.labels.iter().map(|l| l.name.as_str()))
    }

    /// Assignee logins, comma-separated.
    pub fn assignee_names(&self) -> String {
        join(self.assignees.iter().map(|a| a.login.as_str()))
    }
}

/// `#12 Crash on start (bug)`, as shown in pickers.
impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{} {}", self.number, self.title)?;
        if !self.labels.is_empty() {
            write!(f, " ({})", self.label_names())?;
        }
        Ok(())
    }
}

/// A label defined in the repository, as offered when creating an issue.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RepoLabel {
    /// The label's name.
    pub name: String,
    /// What it is for, possibly empty.
    #[serde(default)]
    pub description: String,
}

impl fmt::Display for RepoLabel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)?;
        if !self.description.is_empty() {
            write!(f, " — {}", self.description)?;
        }
        Ok(())
    }
}

/// Which issues to list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum IssueFilter {
    /// All open issues.
    #[default]
    Open,
    /// Open issues assigned to you.
    Assigned,
    /// Open issues you opened.
    Created,
    /// Recently closed issues.
    Closed,
}

impl IssueFilter {
    /// Every filter, in the order the TUI cycles through them.
    pub const ALL: [Self; 4] = [Self::Open, Self::Assigned, Self::Created, Self::Closed];

    /// A label for menus and tabs.
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Assigned => "Assigned to me",
            Self::Created => "Created by me",
            Self::Closed => "Closed",
        }
    }

    /// The filter after this one, wrapping around.
    #[must_use]
    pub fn next(self) -> Self {
        match self {
            Self::Open => Self::Assigned,
            Self::Assigned => Self::Created,
            Self::Created => Self::Closed,
            Self::Closed => Self::Open,
        }
    }
}

/// Why an issue is being closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum CloseReason {
    /// The work is done.
    Completed,
    /// It will not be worked on.
    NotPlanned,
}

impl CloseReason {
    /// Every reason, in the order offered to the user.
    pub const ALL: [Self; 2] = [Self::Completed, Self::NotPlanned];

    fn arg(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::NotPlanned => "not planned",
        }
    }
}

impl fmt::Display for CloseReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Completed => "Completed — it's done",
            Self::NotPlanned => "Not planned — won't fix, duplicate, stale",
        })
    }
}

/// Everything needed to open an issue.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewIssue {
    /// The title.
    pub title: String,
    /// The description (may be empty).
    pub body: String,
    /// Label names to apply.
    pub labels: Vec<String>,
    /// Logins to assign (`@me` for yourself).
    pub assignees: Vec<String>,
}

/// `gh issue list` for `filter`, returning JSON.
pub fn list(filter: IssueFilter, label: Option<&str>, limit: u32) -> GhCommand {
    let mut cmd = GhCommand::new(["issue", "list"])
        .flag("--limit", limit.to_string())
        .flag("--json", ISSUE_JSON_FIELDS);
    cmd = match filter {
        IssueFilter::Open => cmd,
        IssueFilter::Assigned => cmd.flag("--assignee", "@me"),
        IssueFilter::Created => cmd.flag("--author", "@me"),
        IssueFilter::Closed => cmd.flag("--state", "closed"),
    };
    match label {
        Some(label) => cmd.flag("--label", label),
        None => cmd,
    }
}

/// `gh issue create` with every value given up front, so `gh` never prompts.
pub fn create(issue: &NewIssue) -> GhCommand {
    let mut cmd = GhCommand::new(["issue", "create"])
        .flag("--title", &issue.title)
        .flag("--body", &issue.body);
    for label in &issue.labels {
        cmd = cmd.flag("--label", label);
    }
    for assignee in &issue.assignees {
        cmd = cmd.flag("--assignee", assignee);
    }
    cmd
}

/// `gh issue view <number>`: in the terminal (optionally with comments) or the browser.
pub fn view(number: u64, comments: bool, web: bool) -> GhCommand {
    GhCommand::new(["issue", "view"])
        .arg(number.to_string())
        .switch("--comments", comments)
        .switch("--web", web)
}

/// `gh issue comment <number> --body <body>`.
pub fn comment(number: u64, body: &str) -> GhCommand {
    GhCommand::new(["issue", "comment"])
        .arg(number.to_string())
        .flag("--body", body)
}

/// `gh issue close <number>` with a reason and optional closing comment.
pub fn close(number: u64, reason: CloseReason, comment: Option<&str>) -> GhCommand {
    let cmd = GhCommand::new(["issue", "close"])
        .arg(number.to_string())
        .flag("--reason", reason.arg());
    match comment {
        Some(comment) => cmd.flag("--comment", comment),
        None => cmd,
    }
}

/// `gh issue reopen <number>`.
pub fn reopen(number: u64) -> GhCommand {
    GhCommand::new(["issue", "reopen"]).arg(number.to_string())
}

/// `gh label list`, returning JSON.
pub fn labels() -> GhCommand {
    GhCommand::new(["label", "list"])
        .flag("--limit", "200")
        .flag("--json", "name,description")
}

fn join<'a>(names: impl Iterator<Item = &'a str>) -> String {
    names.collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn issues() -> Vec<Issue> {
        serde_json::from_str(include_str!("../../tests/fixtures/issue_list.json")).unwrap()
    }

    #[test]
    fn issues_should_parse_gh_json() {
        assert_eq!(issues()[0].assignee_names(), "alice, bob");
    }

    #[test]
    fn display_should_include_labels() {
        assert_eq!(
            issues()[0].to_string(),
            "#7 Crash on start (bug, help wanted)"
        );
    }

    #[test]
    fn closed_issue_should_report_closed() {
        assert!(issues()[1].is_closed());
    }

    #[test]
    fn list_assigned_should_filter_by_assignee() {
        let cmd = list(IssueFilter::Assigned, Some("bug"), 30).to_string();
        assert!(cmd.ends_with("--assignee @me --label bug"), "{cmd}");
    }

    #[test]
    fn create_should_pass_labels_and_assignees() {
        let issue = NewIssue {
            title: "Crash".into(),
            body: String::new(),
            labels: vec!["bug".into()],
            assignees: vec!["@me".into()],
        };
        assert_eq!(
            create(&issue).to_string(),
            "gh issue create --title Crash --body '' --label bug --assignee @me"
        );
    }

    #[test]
    fn close_should_quote_the_not_planned_reason() {
        assert_eq!(
            close(7, CloseReason::NotPlanned, None).to_string(),
            "gh issue close 7 --reason 'not planned'"
        );
    }

    #[test]
    fn view_should_include_comments_when_asked() {
        assert_eq!(
            view(7, true, false).to_string(),
            "gh issue view 7 --comments"
        );
    }
}
