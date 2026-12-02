//! A typed client for the GitHub CLI.
//!
//! super-git never talks to the GitHub API itself: it drives the user's
//! installed `gh`, so authentication, enterprise hosts and `gh` config all
//! keep working unchanged.

pub mod auth;
mod command;
pub mod contents;
mod error;
pub mod issue;
pub mod pr;
pub mod release;
pub mod repo;
pub mod run;
mod runner;
pub mod search;

use serde::Deserialize;
use serde::de::DeserializeOwned;

pub use command::GhCommand;
pub use error::GhError;
pub use runner::{Runner, SystemRunner};

use auth::Account;
use issue::{Issue, IssueFilter, RepoLabel};
use pr::{PrFilter, PullRequest};
use release::{Release, ReleaseDetails};
use repo::{License, RepoFilter, Repository, SearchResult};
use run::{Job, RunDetails, RunQuery, Workflow, WorkflowRun};

/// The repository `gh` resolved for the current directory (or `--repo`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Repo {
    /// `OWNER/REPO`.
    pub full_name: String,
    /// The default branch, usually `main`.
    pub default_branch: String,
}

/// High-level operations on top of a [`Runner`].
///
/// Generic over the runner (static dispatch) so tests can substitute a fake
/// without paying for dynamic dispatch in the real binary.
#[derive(Debug, Clone)]
pub struct Gh<R = SystemRunner> {
    runner: R,
}

impl<R: Runner> Gh<R> {
    /// Wraps a runner.
    pub fn new(runner: R) -> Self {
        Self { runner }
    }

    /// Returns `gh --version`'s first line.
    ///
    /// # Errors
    /// Fails with [`GhError::NotInstalled`] if `gh` is missing.
    pub fn version(&self) -> Result<String, GhError> {
        let out = self.runner.capture(&GhCommand::new(["--version"]))?;
        Ok(out.lines().next().unwrap_or_default().to_owned())
    }

    /// Lists every account `gh` is logged in with, on every host.
    ///
    /// # Errors
    /// Fails if `gh` fails or returns unexpected JSON.
    pub fn accounts(&self) -> Result<Vec<Account>, GhError> {
        let cmd = auth::status();
        let out = self.runner.capture(&cmd)?;
        auth::parse_accounts(&out).map_err(|source| GhError::Parse {
            command: cmd.summary(),
            source,
        })
    }

    /// Makes `account` the active one for its host (`gh auth switch`).
    ///
    /// # Errors
    /// Fails if `gh auth switch` fails.
    pub fn switch_account(&self, account: &Account) -> Result<(), GhError> {
        self.runner.capture(&auth::switch(account)).map(drop)
    }

    /// Resolves the target repository.
    ///
    /// Uses `gh api` rather than `gh repo view` because only the former
    /// honors `GH_REPO`, which is how `--repo` is passed down.
    ///
    /// # Errors
    /// Fails outside a GitHub repository when no `--repo` was given.
    pub fn repo(&self) -> Result<Repo, GhError> {
        self.json(&GhCommand::new(["api", "repos/{owner}/{repo}"]))
    }

    /// The default branch of `repo` (`OWNER/NAME`).
    ///
    /// # Errors
    /// Fails if `gh` fails or returns unexpected JSON.
    pub fn default_branch_of(&self, repo: &str) -> Result<String, GhError> {
        let repo: Repo = self.json(&contents::repository(repo))?;
        Ok(repo.default_branch)
    }

    /// The branches of `repo` (`OWNER/NAME`).
    ///
    /// # Errors
    /// Fails if `gh api` fails.
    pub fn branches_of(&self, repo: &str) -> Result<Vec<String>, GhError> {
        Ok(lines(&self.runner.capture(&contents::branches(repo))?))
    }

    /// The files and folders in `path` of `repo` on `branch`, folders first.
    ///
    /// # Errors
    /// Fails if `gh` fails or `path` is not a folder.
    pub fn contents(
        &self,
        repo: &str,
        path: &str,
        branch: &str,
    ) -> Result<Vec<contents::Entry>, GhError> {
        let mut entries: Vec<contents::Entry> = self.json(&contents::list(repo, path, branch))?;
        contents::sort_entries(&mut entries);
        Ok(entries)
    }

    /// A file's raw bytes.
    ///
    /// # Errors
    /// Fails if `gh` fails.
    pub fn file(&self, repo: &str, path: &str, branch: &str) -> Result<Vec<u8>, GhError> {
        self.runner
            .capture_bytes(&contents::raw(repo, path, branch))
    }

    /// Lists the branches of the target repository.
    ///
    /// # Errors
    /// Fails if `gh api` fails.
    pub fn branches(&self) -> Result<Vec<String>, GhError> {
        let cmd = GhCommand::new(["api", "repos/{owner}/{repo}/branches", "--paginate"])
            .flag("--jq", ".[].name");
        Ok(lines(&self.runner.capture(&cmd)?))
    }

    /// Lists open pull requests matching `filter`.
    ///
    /// # Errors
    /// Fails if `gh` fails or returns unexpected JSON.
    pub fn pull_requests(&self, filter: PrFilter, limit: u32) -> Result<Vec<PullRequest>, GhError> {
        self.json(&pr::list(filter, limit))
    }

    /// The open pull request from `branch`, if there is one.
    ///
    /// # Errors
    /// Fails if `gh` fails or returns unexpected JSON.
    pub fn pull_request_for(&self, branch: &str) -> Result<Option<pr::PrRef>, GhError> {
        let prs: Vec<pr::PrRef> = self.json(&pr::for_branch(branch))?;
        Ok(prs.into_iter().next())
    }

    /// Fetches one pull request, including its checks.
    ///
    /// # Errors
    /// Fails if `gh` fails or returns unexpected JSON.
    pub fn pull_request(&self, number: u64) -> Result<PullRequest, GhError> {
        self.json(&pr::details(number))
    }

    /// Lists workflow runs matching `query`.
    ///
    /// # Errors
    /// Fails if `gh` fails or returns unexpected JSON.
    pub fn runs(&self, query: &RunQuery) -> Result<Vec<WorkflowRun>, GhError> {
        self.json(&run::list(query))
    }

    /// Lists the jobs of a run, with their steps.
    ///
    /// # Errors
    /// Fails if `gh` fails or returns unexpected JSON.
    pub fn jobs(&self, run_id: u64) -> Result<Vec<Job>, GhError> {
        let cmd = run::jobs(run_id);
        let out = self.runner.capture(&cmd)?;
        run::parse_jobs(&out).map_err(|source| GhError::Parse {
            command: cmd.summary(),
            source,
        })
    }

    /// Fetches a run with its jobs and steps.
    ///
    /// # Errors
    /// Fails if `gh` fails or returns unexpected JSON.
    pub fn run_details(&self, run_id: u64) -> Result<RunDetails, GhError> {
        self.json(&run::details(run_id))
    }

    /// The log of a finished job, color codes included.
    ///
    /// # Errors
    /// Fails if `gh` fails, e.g. while the job is still running.
    pub fn job_log(&self, job_id: u64) -> Result<String, GhError> {
        match self.runner.capture(&run::job_log(job_id, true)) {
            // `gh` older than the flag: ask again without it.
            Err(GhError::Failed { stderr, .. }) if stderr.contains("unknown flag") => {
                self.runner.capture(&run::job_log(job_id, false))
            }
            result => result,
        }
    }

    /// Lists the repository's active workflows.
    ///
    /// # Errors
    /// Fails if `gh` fails or returns unexpected JSON.
    pub fn workflows(&self) -> Result<Vec<Workflow>, GhError> {
        self.json(&run::workflows())
    }

    /// Lists issues matching `filter` (and `label`).
    ///
    /// # Errors
    /// Fails if `gh` fails or returns unexpected JSON.
    pub fn issues(
        &self,
        filter: IssueFilter,
        label: Option<&str>,
        limit: u32,
    ) -> Result<Vec<Issue>, GhError> {
        self.json(&issue::list(filter, label, limit))
    }

    /// Lists the repository's labels.
    ///
    /// # Errors
    /// Fails if `gh` fails or returns unexpected JSON.
    pub fn labels(&self) -> Result<Vec<RepoLabel>, GhError> {
        self.json(&issue::labels())
    }

    /// Lists releases, newest first.
    ///
    /// # Errors
    /// Fails if `gh` fails or returns unexpected JSON.
    pub fn releases(&self, limit: u32) -> Result<Vec<Release>, GhError> {
        self.json(&release::list(limit))
    }

    /// Fetches a release with its notes and files (the latest when `tag` is `None`).
    ///
    /// # Errors
    /// Fails if `gh` fails or returns unexpected JSON.
    pub fn release(&self, tag: Option<&str>) -> Result<ReleaseDetails, GhError> {
        self.json(&release::details(tag))
    }

    /// Searches all of GitHub for repositories, most-starred first.
    ///
    /// # Errors
    /// Fails if `gh` fails or returns unexpected JSON.
    pub fn find_repositories(
        &self,
        query: &str,
        scope: &search::Scope,
        limit: u32,
    ) -> Result<Vec<SearchResult>, GhError> {
        self.json(&search::repos(query, scope, limit))
    }

    /// Searches issues and/or pull requests.
    ///
    /// # Errors
    /// Fails if `gh` fails or returns unexpected JSON.
    pub fn find_issues(
        &self,
        query: &str,
        kind: search::IssueKind,
        state: Option<&str>,
        scope: &search::Scope,
        limit: u32,
    ) -> Result<Vec<search::IssueHit>, GhError> {
        self.json(&search::issues(query, kind, state, scope, limit))
    }

    /// Searches code.
    ///
    /// # Errors
    /// Fails if `gh` fails or returns unexpected JSON.
    pub fn find_code(
        &self,
        query: &str,
        scope: &search::Scope,
        limit: u32,
    ) -> Result<Vec<search::CodeHit>, GhError> {
        self.json(&search::code(query, scope, limit))
    }

    /// Lists your repositories, or `owner`'s.
    ///
    /// # Errors
    /// Fails if `gh` fails or returns unexpected JSON.
    pub fn repositories(
        &self,
        owner: Option<&str>,
        filter: RepoFilter,
        limit: u32,
    ) -> Result<Vec<Repository>, GhError> {
        self.json(&repo::list(owner, filter, limit))
    }

    /// Searches all of GitHub for repositories.
    ///
    /// # Errors
    /// Fails if `gh` fails or returns unexpected JSON.
    pub fn search_repositories(
        &self,
        query: &str,
        limit: u32,
    ) -> Result<Vec<SearchResult>, GhError> {
        self.json(&repo::search(query, limit))
    }

    /// The login of the active account.
    ///
    /// # Errors
    /// Fails if `gh api` fails.
    pub fn login(&self) -> Result<String, GhError> {
        let cmd = GhCommand::new(["api", "user"]).flag("--jq", ".login");
        Ok(self.runner.capture(&cmd)?.trim().to_owned())
    }

    /// The organizations the active account belongs to.
    ///
    /// # Errors
    /// Fails if `gh api` fails.
    pub fn organizations(&self) -> Result<Vec<String>, GhError> {
        let cmd = GhCommand::new(["api", "user/orgs"]).flag("--jq", ".[].login");
        Ok(lines(&self.runner.capture(&cmd)?))
    }

    /// The names of the `.gitignore` templates GitHub offers.
    ///
    /// # Errors
    /// Fails if `gh` fails.
    pub fn gitignore_templates(&self) -> Result<Vec<String>, GhError> {
        Ok(lines(&self.runner.capture(&repo::gitignore_templates())?))
    }

    /// The contents of the `.gitignore` template `name`.
    ///
    /// # Errors
    /// Fails if `gh api` fails.
    pub fn gitignore_template(&self, name: &str) -> Result<String, GhError> {
        self.runner.capture(&repo::gitignore_template(name))
    }

    /// The licenses GitHub can add to a new repository.
    ///
    /// # Errors
    /// Fails if `gh` fails.
    pub fn licenses(&self) -> Result<Vec<License>, GhError> {
        Ok(repo::parse_licenses(
            &self.runner.capture(&repo::licenses())?,
        ))
    }

    /// Runs `cmd` and returns its stdout, for commands without a typed wrapper.
    ///
    /// # Errors
    /// Fails if `gh` cannot be started or exits unsuccessfully.
    pub fn capture(&self, cmd: &GhCommand) -> Result<String, GhError> {
        self.runner.capture(cmd)
    }

    /// Runs `cmd` attached to the terminal, so the user sees `gh`'s own
    /// output and prompts.
    ///
    /// # Errors
    /// Fails if `gh` cannot be started or exits unsuccessfully.
    pub fn run(&self, cmd: &GhCommand) -> Result<(), GhError> {
        self.runner.interactive(cmd)
    }

    /// Starts `cmd` in the background with its output discarded, e.g. to
    /// open a page in the browser.
    ///
    /// # Errors
    /// Fails if `gh` cannot be started.
    pub fn spawn(&self, cmd: &GhCommand) -> Result<(), GhError> {
        self.runner.detached(cmd)
    }

    fn json<T: DeserializeOwned>(&self, cmd: &GhCommand) -> Result<T, GhError> {
        let out = self.runner.capture(cmd)?;
        serde_json::from_str(&out).map_err(|source| GhError::Parse {
            command: cmd.summary(),
            source,
        })
    }
}

/// Non-empty, trimmed lines of `output`.
fn lines(output: &str) -> Vec<String> {
    output
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    /// Returns canned stdout for every captured command.
    struct FakeRunner(&'static str);

    impl Runner for FakeRunner {
        fn capture(&self, _cmd: &GhCommand) -> Result<String, GhError> {
            Ok(self.0.to_owned())
        }
        fn interactive(&self, _cmd: &GhCommand) -> Result<(), GhError> {
            Ok(())
        }
        fn detached(&self, _cmd: &GhCommand) -> Result<(), GhError> {
            Ok(())
        }
    }

    #[test]
    fn pull_requests_should_parse_runner_output() {
        let gh = Gh::new(FakeRunner(include_str!(
            "../../tests/fixtures/pr_list.json"
        )));
        let numbers: Vec<u64> = gh
            .pull_requests(PrFilter::Open, 30)
            .unwrap()
            .iter()
            .map(|pr| pr.number)
            .collect();
        assert_eq!(numbers, [42, 41]);
    }

    #[test]
    fn pull_requests_should_report_unexpected_json() {
        let gh = Gh::new(FakeRunner("not json"));
        let err = gh.pull_requests(PrFilter::Open, 30).unwrap_err();
        assert!(matches!(err, GhError::Parse { .. }));
    }

    #[test]
    fn repo_should_parse_default_branch() {
        let gh = Gh::new(FakeRunner(
            r#"{"full_name":"o/r","default_branch":"trunk","private":false}"#,
        ));
        assert_eq!(gh.repo().unwrap().default_branch, "trunk");
    }

    #[test]
    fn branches_should_return_one_name_per_line() {
        let gh = Gh::new(FakeRunner("main\nfeat/login\n"));
        assert_eq!(gh.branches().unwrap(), ["main", "feat/login"]);
    }
}
