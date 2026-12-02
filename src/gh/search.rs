//! Searching all of GitHub (`gh search repos|issues|code`).

use std::fmt;

use serde::Deserialize;

use super::GhCommand;
use super::pr::{Author, Label};

/// Fields requested from `gh search repos --json`; must match [`super::repo::SearchResult`].
const REPO_JSON_FIELDS: &str = "fullName,description,language,stargazersCount,url";

/// Fields requested from `gh search issues --json`; must match [`IssueHit`].
const ISSUE_JSON_FIELDS: &str =
    "number,title,repository,state,isPullRequest,url,author,updatedAt,commentsCount,labels";

/// Fields requested from `gh search code --json`; must match [`CodeHit`].
const CODE_JSON_FIELDS: &str = "path,repository,url,textMatches";

/// Where and how to search; empty fields mean "anywhere".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scope {
    /// Only in this repository (`OWNER/NAME`).
    pub repo: Option<String>,
    /// Only in repositories of this user or organization.
    pub owner: Option<String>,
    /// Only this programming language.
    pub language: Option<String>,
}

impl Scope {
    fn apply(&self, cmd: GhCommand) -> GhCommand {
        let mut cmd = cmd;
        if let Some(repo) = &self.repo {
            cmd = cmd.flag("--repo", repo);
        }
        if let Some(owner) = &self.owner {
            cmd = cmd.flag("--owner", owner);
        }
        if let Some(language) = &self.language {
            cmd = cmd.flag("--language", language);
        }
        cmd
    }
}

/// The repository a search result belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoRef {
    /// `OWNER/NAME`.
    pub name_with_owner: String,
}

/// An issue or pull request found by `gh search issues`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueHit {
    /// Its number in its repository.
    pub number: u64,
    /// The title.
    pub title: String,
    /// Where it lives.
    pub repository: RepoRef,
    /// `open` or `closed`.
    pub state: String,
    /// Whether it is a pull request rather than an issue.
    #[serde(default)]
    pub is_pull_request: bool,
    /// Its web address.
    pub url: String,
    /// Who opened it.
    pub author: Author,
    /// When it last changed (RFC 3339).
    pub updated_at: String,
    /// How many comments it has.
    #[serde(default)]
    pub comments_count: u64,
    /// Labels applied to it.
    #[serde(default)]
    pub labels: Vec<Label>,
}

/// `#12 PR Fix crash · cli/cli · open · 3 comments`, as shown in pickers.
impl fmt::Display for IssueHit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = if self.is_pull_request { "PR" } else { "issue" };
        write!(
            f,
            "#{} {kind}: {} · {} · {}",
            self.number, self.title, self.repository.name_with_owner, self.state
        )?;
        if self.comments_count > 0 {
            write!(f, " · {} comments", self.comments_count)?;
        }
        Ok(())
    }
}

/// A file matching a code search.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeHit {
    /// The file's path in its repository.
    pub path: String,
    /// Where it lives.
    pub repository: RepoRef,
    /// Its web address (pinned to the commit that was searched).
    pub url: String,
    /// Excerpts around the matches.
    #[serde(default)]
    pub text_matches: Vec<TextMatch>,
}

/// An excerpt of a file around one or more matches.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TextMatch {
    /// The excerpt.
    #[serde(default)]
    pub fragment: String,
    /// Where in the excerpt the matches are.
    #[serde(default)]
    pub matches: Vec<MatchSpan>,
}

/// One match inside a [`TextMatch`] fragment.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MatchSpan {
    /// Byte offsets `[start, end)` within the fragment.
    pub indices: [usize; 2],
}

impl CodeHit {
    /// The commit the result was found in, taken from its URL
    /// (`…/blob/<sha>/path`), so the exact matched version can be fetched.
    pub fn commit(&self) -> Option<&str> {
        let (_, rest) = self.url.split_once("/blob/")?;
        rest.split('/').next().filter(|sha| !sha.is_empty())
    }

    /// The line containing the first match, trimmed, for listing.
    pub fn first_line(&self) -> Option<&str> {
        let text_match = self.text_matches.first()?;
        let start = text_match.matches.first()?.indices[0];
        let fragment = text_match.fragment.as_str();
        let start = start.min(fragment.len());
        let line_start = fragment[..start].rfind('\n').map_or(0, |i| i + 1);
        let line_end = fragment[start..]
            .find('\n')
            .map_or(fragment.len(), |i| start + i);
        fragment.get(line_start..line_end).map(str::trim)
    }

    /// The 1-based line of the first match within the whole file `text`,
    /// found by locating the excerpt in it.
    pub fn line_in(&self, text: &str) -> Option<usize> {
        let text_match = self.text_matches.first()?;
        let offset = text.find(&text_match.fragment)?;
        let start = text_match.matches.first().map_or(0, |m| m.indices[0]);
        let position = (offset + start).min(text.len());
        Some(text[..position].matches('\n').count() + 1)
    }
}

/// `cli/cli  pkg/cmd/root.rs — fn main() {`, as shown in pickers.
impl fmt::Display for CodeHit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}  {}", self.repository.name_with_owner, self.path)?;
        if let Some(line) = self.first_line() {
            let line: String = line.chars().take(60).collect();
            write!(f, " — {line}")?;
        }
        Ok(())
    }
}

/// Which issues to search.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum IssueKind {
    /// Issues and pull requests.
    #[default]
    Both,
    /// Only issues.
    Issues,
    /// Only pull requests.
    PullRequests,
}

/// `gh search repos`, most-starred first.
pub fn repos(query: &str, scope: &Scope, limit: u32) -> GhCommand {
    let cmd = GhCommand::new(["search", "repos"]).arg(query);
    scope
        .apply(cmd)
        .flag("--sort", "stars")
        .flag("--limit", limit.to_string())
        .flag("--json", REPO_JSON_FIELDS)
}

/// `gh search issues` (or `prs`), optionally only open or closed ones.
pub fn issues(
    query: &str,
    kind: IssueKind,
    state: Option<&str>,
    scope: &Scope,
    limit: u32,
) -> GhCommand {
    let cmd = match kind {
        IssueKind::PullRequests => GhCommand::new(["search", "prs"]).arg(query),
        IssueKind::Issues => GhCommand::new(["search", "issues"]).arg(query),
        IssueKind::Both => GhCommand::new(["search", "issues"])
            .arg(query)
            .arg("--include-prs"),
    };
    let cmd = scope.apply(cmd);
    let cmd = match state {
        Some(state) => cmd.flag("--state", state),
        None => cmd,
    };
    cmd.flag("--limit", limit.to_string())
        .flag("--json", ISSUE_JSON_FIELDS)
}

/// `gh search code`.
pub fn code(query: &str, scope: &Scope, limit: u32) -> GhCommand {
    let cmd = GhCommand::new(["search", "code"]).arg(query);
    scope
        .apply(cmd)
        .flag("--limit", limit.to_string())
        .flag("--json", CODE_JSON_FIELDS)
}

/// Stars `repo` for the current account.
pub fn star(repo: &str) -> GhCommand {
    GhCommand::new(["api", "--method", "PUT", &format!("user/starred/{repo}")]).arg("--silent")
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn code_hits() -> Vec<CodeHit> {
        serde_json::from_str(include_str!("../../tests/fixtures/search_code.json")).unwrap()
    }

    fn issue_hits() -> Vec<IssueHit> {
        serde_json::from_str(include_str!("../../tests/fixtures/search_issues.json")).unwrap()
    }

    #[test]
    fn code_hit_should_know_its_commit() {
        assert_eq!(code_hits()[0].commit(), Some("7821464c"));
    }

    #[test]
    fn first_line_should_be_the_matched_line() {
        assert_eq!(code_hits()[0].first_line(), Some("fn main() {"));
    }

    #[test]
    fn line_in_should_count_lines_up_to_the_match() {
        let file = "fn fib(n: u64) -> u64 {\n    if n <= 1 {\n        return n;\n    }\n    fib(n - 1) + fib(n - 2)\n}\n\nfn main() {\n    println!(\"{}\", fib(47));\n}\n";
        assert_eq!(code_hits()[0].line_in(file), Some(8));
    }

    #[test]
    fn line_in_should_give_up_when_the_file_changed() {
        assert_eq!(code_hits()[0].line_in("something else"), None);
    }

    #[test]
    fn issue_hit_should_show_kind_repo_and_comments() {
        assert_eq!(
            issue_hits()[1].to_string(),
            "#77 PR: Fix crash on start · cli/cli · closed · 3 comments"
        );
    }

    #[test]
    fn both_kinds_should_include_prs() {
        let cmd = issues(
            "crash",
            IssueKind::Both,
            Some("open"),
            &Scope::default(),
            30,
        );
        assert!(
            cmd.to_string()
                .starts_with("gh search issues crash --include-prs --state open")
        );
    }

    #[test]
    fn scope_should_add_repo_and_language() {
        let scope = Scope {
            repo: Some("cli/cli".into()),
            owner: None,
            language: Some("go".into()),
        };
        assert!(
            code("NewCmd", &scope, 30)
                .to_string()
                .starts_with("gh search code NewCmd --repo cli/cli --language go")
        );
    }
}
