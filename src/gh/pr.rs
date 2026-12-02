//! Pull request data and the `gh pr …` commands that act on it.

use std::fmt;

use serde::Deserialize;

use super::GhCommand;
use super::run::RunState;

/// Fields requested from `gh pr list --json`; must match [`PullRequest`].
const PR_JSON_FIELDS: &str = "number,title,author,headRefName,baseRefName,isDraft,state,url,body,reviewDecision,updatedAt,labels,statusCheckRollup";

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
    /// CI checks and commit statuses on the PR's latest commit.
    #[serde(default)]
    pub status_check_rollup: Vec<CheckItem>,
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

impl PullRequest {
    /// The PR's CI checks, failing ones first.
    pub fn checks(&self) -> Vec<Check> {
        let mut checks: Vec<Check> = self
            .status_check_rollup
            .iter()
            .filter_map(CheckItem::to_check)
            .collect();
        checks.sort_by_key(|c| check_rank(c.state));
        checks
    }

    /// Counts of passed, failed and pending checks.
    pub fn check_summary(&self) -> CheckSummary {
        let mut summary = CheckSummary::default();
        for check in self
            .status_check_rollup
            .iter()
            .filter_map(CheckItem::to_check)
        {
            match check.state {
                RunState::Success => summary.passed += 1,
                RunState::Failure => summary.failed += 1,
                RunState::Queued | RunState::InProgress | RunState::ActionRequired => {
                    summary.pending += 1;
                }
                RunState::Cancelled | RunState::Skipped => summary.skipped += 1,
            }
        }
        summary
    }
}

/// Sort order for checks: what needs attention first.
fn check_rank(state: RunState) -> u8 {
    match state {
        RunState::Failure => 0,
        RunState::ActionRequired => 1,
        RunState::InProgress | RunState::Queued => 2,
        RunState::Success => 3,
        RunState::Cancelled | RunState::Skipped => 4,
    }
}

/// An entry of `statusCheckRollup`: a GitHub Actions (or app) check run,
/// or a legacy commit status.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "__typename")]
pub enum CheckItem {
    /// A check run, e.g. a GitHub Actions job.
    #[serde(rename_all = "camelCase")]
    CheckRun {
        /// The check's name.
        name: String,
        /// `QUEUED`, `IN_PROGRESS` or `COMPLETED`.
        #[serde(default)]
        status: String,
        /// `SUCCESS`, `FAILURE`, … once completed.
        #[serde(default)]
        conclusion: String,
        /// The workflow it belongs to, if any.
        #[serde(default)]
        workflow_name: String,
        /// Where to see its details.
        #[serde(default)]
        details_url: String,
    },
    /// A commit status set by an external service.
    #[serde(rename_all = "camelCase")]
    StatusContext {
        /// The status's name.
        context: String,
        /// `SUCCESS`, `FAILURE`, `ERROR`, `PENDING` or `EXPECTED`.
        #[serde(default)]
        state: String,
        /// Where to see its details.
        #[serde(default)]
        target_url: String,
    },
    /// Anything newer GitHub may add.
    #[serde(other)]
    Other,
}

impl CheckItem {
    fn to_check(&self) -> Option<Check> {
        match self {
            Self::CheckRun {
                name,
                status,
                conclusion,
                workflow_name,
                details_url,
            } => Some(Check {
                name: name.clone(),
                workflow: workflow_name.clone(),
                state: RunState::new(&status.to_lowercase(), &conclusion.to_lowercase()),
                url: details_url.clone(),
            }),
            Self::StatusContext {
                context,
                state,
                target_url,
            } => {
                let state = match state.to_lowercase().as_str() {
                    "success" => RunState::Success,
                    "failure" | "error" => RunState::Failure,
                    _ => RunState::Queued,
                };
                Some(Check {
                    name: context.clone(),
                    workflow: String::new(),
                    state,
                    url: target_url.clone(),
                })
            }
            Self::Other => None,
        }
    }
}

/// One CI check on a pull request, normalized from either kind of entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    /// The check's name.
    pub name: String,
    /// Its workflow, or empty for commit statuses.
    pub workflow: String,
    /// Its state.
    pub state: RunState,
    /// Where to see its details.
    pub url: String,
}

/// How a PR's checks add up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CheckSummary {
    /// Checks that passed.
    pub passed: usize,
    /// Checks that failed.
    pub failed: usize,
    /// Checks still queued or running.
    pub pending: usize,
    /// Checks skipped or cancelled.
    pub skipped: usize,
}

impl CheckSummary {
    /// The overall state, or `None` if there are no checks.
    pub fn state(self) -> Option<RunState> {
        if self.failed > 0 {
            Some(RunState::Failure)
        } else if self.pending > 0 {
            Some(RunState::InProgress)
        } else if self.passed > 0 {
            Some(RunState::Success)
        } else if self.skipped > 0 {
            Some(RunState::Skipped)
        } else {
            None
        }
    }

    fn counted(self) -> usize {
        self.passed + self.failed + self.pending
    }
}

/// `✓ 7`, `✗ 2/9`, `● 3/9` or nothing, as shown in the PR list.
impl fmt::Display for CheckSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(state) = self.state() else {
            return Ok(());
        };
        let total = self.counted();
        match state {
            RunState::Failure => write!(f, "{} {}/{total}", state.symbol(), self.failed),
            RunState::InProgress => write!(f, "{} {}/{total}", state.symbol(), self.pending),
            _ => write!(f, "{} {}", state.symbol(), self.passed),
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
    /// The branch with the changes; the current one if `None`.
    pub head: Option<String>,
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
        .flag_opt("--head", pr.head.as_deref())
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

/// `gh pr view <number>` as JSON, with the same fields as [`list`].
pub fn details(number: u64) -> GhCommand {
    GhCommand::new(["pr", "view"])
        .arg(number.to_string())
        .flag("--json", PR_JSON_FIELDS)
}

/// A pull request's number and address.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PrRef {
    /// The PR number.
    pub number: u64,
    /// Its web address.
    pub url: String,
}

/// `gh pr list --head <branch>`: open PRs from `branch`, as JSON.
pub fn for_branch(branch: &str) -> GhCommand {
    GhCommand::new(["pr", "list"])
        .flag("--head", branch)
        .flag("--state", "open")
        .flag("--json", "number,url")
}

/// The kind of review to leave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewKind {
    /// Approve the changes.
    Approve,
    /// Ask for changes before merging.
    RequestChanges,
    /// Comment without approving or blocking.
    Comment,
}

impl ReviewKind {
    /// Every kind, in the order offered to the user.
    pub const ALL: [Self; 3] = [Self::Approve, Self::RequestChanges, Self::Comment];

    /// Whether GitHub requires a message for this kind of review.
    pub fn needs_body(self) -> bool {
        !matches!(self, Self::Approve)
    }

    fn flag(self) -> &'static str {
        match self {
            Self::Approve => "--approve",
            Self::RequestChanges => "--request-changes",
            Self::Comment => "--comment",
        }
    }
}

impl fmt::Display for ReviewKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Approve => "✓ Approve",
            Self::RequestChanges => "✗ Request changes",
            Self::Comment => "💬 Comment only",
        })
    }
}

/// `gh pr review <number>` of the given kind, with an optional message.
pub fn review(number: u64, kind: ReviewKind, body: &str) -> GhCommand {
    let cmd = GhCommand::new(["pr", "review"])
        .arg(number.to_string())
        .arg(kind.flag());
    if body.is_empty() {
        cmd
    } else {
        cmd.flag("--body", body)
    }
}

/// `gh pr comment <number> --body <body>`.
pub fn comment(number: u64, body: &str) -> GhCommand {
    GhCommand::new(["pr", "comment"])
        .arg(number.to_string())
        .flag("--body", body)
}

/// `gh pr diff <number>`, optionally only the names of changed files.
pub fn diff(number: u64, name_only: bool) -> GhCommand {
    GhCommand::new(["pr", "diff"])
        .arg(number.to_string())
        .switch("--name-only", name_only)
}

/// `gh pr checks <number> --watch`: live check status until all finish.
pub fn watch_checks(number: u64) -> GhCommand {
    GhCommand::new(["pr", "checks"])
        .arg(number.to_string())
        .arg("--watch")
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
            head: None,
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
    fn check_summary_should_count_failures_first() {
        let pr = &prs()[0];
        assert_eq!(pr.check_summary().to_string(), "✗ 1/3");
    }

    #[test]
    fn checks_should_list_failures_first() {
        let names: Vec<String> = prs()[0].checks().into_iter().map(|c| c.name).collect();
        assert_eq!(names, ["test", "ci/circleci", "lint", "docs"]);
    }

    #[test]
    fn status_context_should_map_pending_state() {
        let pr = &prs()[0];
        let check = pr
            .checks()
            .into_iter()
            .find(|c| c.name == "ci/circleci")
            .unwrap();
        assert_eq!(check.state, RunState::Queued);
    }

    #[test]
    fn pr_without_checks_should_have_empty_summary() {
        assert_eq!(prs()[1].check_summary().to_string(), "");
    }

    #[test]
    fn review_request_changes_should_include_body() {
        assert_eq!(
            review(7, ReviewKind::RequestChanges, "Fix tests").to_string(),
            "gh pr review 7 --request-changes --body 'Fix tests'"
        );
    }

    #[test]
    fn approve_without_body_should_omit_body_flag() {
        assert_eq!(
            review(7, ReviewKind::Approve, "").to_string(),
            "gh pr review 7 --approve"
        );
    }

    fn prs() -> Vec<PullRequest> {
        serde_json::from_str(include_str!("../../tests/fixtures/pr_list.json")).unwrap()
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
