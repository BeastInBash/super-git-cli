//! Pull request data and the `gh pr …` commands that act on it.

use std::fmt;

use serde::Deserialize;

use super::GhCommand;

/// Fields requested from `gh pr list --json`; must match [`PullRequest`].
const PR_JSON_FIELDS: &str = "number,title,author,headRefName,baseRefName,isDraft,state,url,body,reviewDecision,updatedAt,labels";

/// A pull request as reported by `gh pr list --json`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequest {
    /// The PR number.
    pub number: u64,
    /// The PR title.
    pub title: String,
    /// Who opened the PR.
    pub author: Author,
    /// The branch being merged.
    pub head_ref_name: String,
    /// The branch being merged into.
    pub base_ref_name: String,
    /// Whether the PR is a draft.
    pub is_draft: bool,
    /// `OPEN`, `CLOSED` or `MERGED`.
    pub state: String,
    /// The PR's web address.
    pub url: String,
    /// The PR description (Markdown).
    #[serde(default)]
    pub body: String,
    /// `APPROVED`, `CHANGES_REQUESTED`, `REVIEW_REQUIRED`, or empty.
    #[serde(default)]
    pub review_decision: String,
    /// When the PR last changed (RFC 3339).
    pub updated_at: String,
    /// Labels applied to the PR.
    #[serde(default)]
    pub labels: Vec<Label>,
}

/// A GitHub user, as embedded in `gh` JSON output.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Author {
    /// The user's login name.
    pub login: String,
}

/// A label on an issue or PR.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Label {
    /// The label's name.
    pub name: String,
}

impl PullRequest {
    /// A short, human-readable review status.
    pub fn review_status(&self) -> &'static str {
        match self.review_decision.as_str() {
            "APPROVED" => "approved",
            "CHANGES_REQUESTED" => "changes requested",
            "REVIEW_REQUIRED" => "review required",
            _ => "",
        }
    }
}

/// One line per PR, used in pickers: `#42 Fix the bug (alice: feat → main)`.
impl fmt::Display for PullRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let draft = if self.is_draft { " [draft]" } else { "" };
        write!(
            f,
            "#{} {}{draft} ({}: {} → {})",
            self.number, self.title, self.author.login, self.head_ref_name, self.base_ref_name
        )
    }
}

/// Which pull requests to list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum PrFilter {
    /// All open PRs.
    #[default]
    Open,
    /// Open PRs you authored.
    Mine,
    /// Open PRs waiting for your review.
    Review,
}

impl PrFilter {
    /// Every filter, in the order the TUI cycles through them.
    pub const ALL: [Self; 3] = [Self::Open, Self::Mine, Self::Review];

    /// A label for menus and tabs.
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Mine => "Mine",
            Self::Review => "Needs my review",
        }
    }

    /// The filter after this one, wrapping around.
    #[must_use]
    pub fn next(self) -> Self {
        match self {
            Self::Open => Self::Mine,
            Self::Mine => Self::Review,
            Self::Review => Self::Open,
        }
    }
}

/// How to merge a pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum MergeMethod {
    /// Squash all commits into one.
    Squash,
    /// Create a merge commit.
    Merge,
    /// Rebase the commits onto the base branch.
    Rebase,
}

impl MergeMethod {
    /// Every method, in the order offered to the user.
    pub const ALL: [Self; 3] = [Self::Squash, Self::Merge, Self::Rebase];

    fn flag(self) -> &'static str {
        match self {
            Self::Squash => "--squash",
            Self::Merge => "--merge",
            Self::Rebase => "--rebase",
        }
    }
}

impl fmt::Display for MergeMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Squash => "Squash and merge",
            Self::Merge => "Create a merge commit",
            Self::Rebase => "Rebase and merge",
        })
    }
}

/// Everything needed to open a pull request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewPullRequest {
    /// The branch to merge into.
    pub base: String,
    /// The PR title.
    pub title: String,
    /// The PR description (may be empty).
    pub body: String,
    /// Open the PR as a draft.
    pub draft: bool,
    /// Logins or `org/team` slugs to request reviews from.
    pub reviewers: Vec<String>,
    /// Labels to apply.
    pub labels: Vec<String>,
}

/// `gh pr list` for `filter`, returning JSON.
pub fn list(filter: PrFilter, limit: u32) -> GhCommand {
    let cmd = GhCommand::new(["pr", "list"])
        .flag("--state", "open")
        .flag("--limit", limit.to_string())
        .flag("--json", PR_JSON_FIELDS);
    match filter {
        PrFilter::Open => cmd,
        PrFilter::Mine => cmd.flag("--author", "@me"),
        PrFilter::Review => cmd.flag("--search", "review-requested:@me"),
    }
}

/// `gh pr create` with every value given up front, so `gh` never prompts.
pub fn create(pr: &NewPullRequest) -> GhCommand {
    let mut cmd = GhCommand::new(["pr", "create"])
        .flag("--base", &pr.base)
        .flag("--title", &pr.title)
        .flag("--body", &pr.body)
        .switch("--draft", pr.draft);
    for reviewer in &pr.reviewers {
        cmd = cmd.flag("--reviewer", reviewer);
    }
    for label in &pr.labels {
        cmd = cmd.flag("--label", label);
    }
    cmd
}

/// `gh pr checkout <number>`.
pub fn checkout(number: u64) -> GhCommand {
    GhCommand::new(["pr", "checkout"]).arg(number.to_string())
}

/// `gh pr view <number>`, in the terminal or (with `web`) in the browser.
pub fn view(number: u64, web: bool) -> GhCommand {
    GhCommand::new(["pr", "view"])
        .arg(number.to_string())
        .switch("--web", web)
}

/// `gh pr merge <number>` with an explicit method, so `gh` never prompts.
pub fn merge(number: u64, method: MergeMethod, delete_branch: bool) -> GhCommand {
    GhCommand::new(["pr", "merge"])
        .arg(number.to_string())
        .arg(method.flag())
        .switch("--delete-branch", delete_branch)
}

/// Splits a comma-separated list typed by a user, dropping blanks.
pub fn split_list(input: &str) -> Vec<String> {
    input
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn list_mine_should_filter_by_author() {
        let cmd = list(PrFilter::Mine, 30);
        assert!(cmd.to_string().contains("--author @me"));
    }

    #[test]
    fn list_review_should_search_review_requests() {
        let cmd = list(PrFilter::Review, 30);
        assert!(cmd.to_string().contains("--search review-requested:@me"));
    }

    #[test]
    fn create_should_pass_every_field_as_a_flag() {
        let pr = NewPullRequest {
            base: "main".into(),
            title: "Add login".into(),
            body: String::new(),
            draft: true,
            reviewers: vec!["alice".into(), "org/team".into()],
            labels: vec!["feature".into()],
        };
        assert_eq!(
            create(&pr).to_string(),
            "gh pr create --base main --title 'Add login' --body '' --draft \
             --reviewer alice --reviewer org/team --label feature"
        );
    }

    #[test]
    fn merge_should_include_method_and_delete_branch() {
        let cmd = merge(7, MergeMethod::Squash, true);
        assert_eq!(cmd.to_string(), "gh pr merge 7 --squash --delete-branch");
    }

    #[test]
    fn view_web_should_add_web_flag() {
        assert_eq!(view(7, true).to_string(), "gh pr view 7 --web");
    }

    #[test]
    fn split_list_should_trim_and_drop_blanks() {
        assert_eq!(split_list(" alice, ,bob ,"), ["alice", "bob"]);
    }

    #[test]
    fn filter_next_should_wrap_around() {
        assert_eq!(PrFilter::Review.next(), PrFilter::Open);
    }

    #[test]
    fn pull_request_should_parse_gh_json() {
        let json = include_str!("../../tests/fixtures/pr_list.json");
        let prs: Vec<PullRequest> = serde_json::from_str(json).unwrap();
        assert_eq!(prs.len(), 2);
    }

    #[test]
    fn display_should_mark_drafts() {
        let json = include_str!("../../tests/fixtures/pr_list.json");
        let prs: Vec<PullRequest> = serde_json::from_str(json).unwrap();
        assert_eq!(
            prs[1].to_string(),
            "#41 WIP: dark mode [draft] (bob: dark-mode → main)"
        );
    }
}
