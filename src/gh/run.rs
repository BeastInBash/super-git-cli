//! GitHub Actions: workflow runs, their jobs, and workflows
//! (`gh run …`, `gh workflow …`).

use std::fmt;

use serde::Deserialize;

use super::GhCommand;

/// Fields requested from `gh run list --json`; must match [`WorkflowRun`].
const RUN_JSON_FIELDS: &str = "databaseId,number,displayTitle,workflowName,headBranch,event,status,conclusion,createdAt,attempt,url";

/// One run of a workflow.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRun {
    /// The run's id, used by every `gh run` command.
    pub database_id: u64,
    /// The run number within its workflow.
    pub number: u64,
    /// The commit message or PR title that triggered the run.
    pub display_title: String,
    /// The workflow's name.
    pub workflow_name: String,
    /// The branch the run is for.
    pub head_branch: String,
    /// What triggered the run (`push`, `pull_request`, `schedule`, …).
    pub event: String,
    /// `queued`, `in_progress`, `completed`, …
    pub status: String,
    /// `success`, `failure`, … once completed; empty before.
    #[serde(default)]
    pub conclusion: String,
    /// When the run was created (RFC 3339).
    pub created_at: String,
    /// The attempt number (above 1 after reruns).
    pub attempt: u32,
    /// The run's web address.
    pub url: String,
}

impl WorkflowRun {
    /// The run's overall state.
    pub fn state(&self) -> RunState {
        RunState::new(&self.status, &self.conclusion)
    }
}

/// `✗ CI · Fix the bug (main, push)`, as shown in pickers.
impl fmt::Display for WorkflowRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} {} · {} ({}, {})",
            self.state().symbol(),
            self.workflow_name,
            self.display_title,
            self.head_branch,
            self.event
        )
    }
}

/// A run together with its jobs, from `gh run view --json`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RunDetails {
    /// The run itself.
    #[serde(flatten)]
    pub run: WorkflowRun,
    /// Its jobs, with their steps.
    #[serde(default)]
    pub jobs: Vec<Job>,
}

/// A job within a run.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    /// The job's id, used to fetch its log.
    #[serde(default)]
    pub database_id: u64,
    /// The job's name.
    pub name: String,
    /// `queued`, `in_progress`, `completed`, …
    pub status: String,
    /// `success`, `failure`, … once completed.
    #[serde(default)]
    pub conclusion: String,
    /// When the job started (RFC 3339), if it has.
    #[serde(default)]
    pub started_at: String,
    /// When the job finished (RFC 3339), if it has.
    #[serde(default)]
    pub completed_at: String,
    /// The job's steps.
    #[serde(default)]
    pub steps: Vec<Step>,
}

impl Job {
    /// The job's state.
    pub fn state(&self) -> RunState {
        RunState::new(&self.status, &self.conclusion)
    }
}

/// A step within a job.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    /// The step's name.
    pub name: String,
    /// `queued`, `in_progress`, `completed`, …
    pub status: String,
    /// `success`, `failure`, `skipped`, … once completed.
    #[serde(default)]
    pub conclusion: String,
    /// When the step started (RFC 3339), if it has.
    #[serde(default)]
    pub started_at: String,
    /// When the step finished (RFC 3339), if it has.
    #[serde(default)]
    pub completed_at: String,
}

impl Step {
    /// The step's state.
    pub fn state(&self) -> RunState {
        RunState::new(&self.status, &self.conclusion)
    }
}

/// The shape of `gh run view --json jobs`.
#[derive(Debug, Deserialize)]
struct JobsResponse {
    jobs: Vec<Job>,
}

/// Parses `gh run view --json jobs` output.
///
/// # Errors
/// Fails if `json` is not the expected shape.
pub fn parse_jobs(json: &str) -> Result<Vec<Job>, serde_json::Error> {
    serde_json::from_str::<JobsResponse>(json).map(|r| r.jobs)
}

/// The state of a run, job or step, combining `status` and `conclusion`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunState {
    /// Waiting to start.
    Queued,
    /// Running now.
    InProgress,
    /// Finished successfully.
    Success,
    /// Failed, timed out, or could not start.
    Failure,
    /// Cancelled.
    Cancelled,
    /// Skipped or neutral.
    Skipped,
    /// Waiting for someone to approve it.
    ActionRequired,
}

impl RunState {
    /// Interprets GitHub's `status` and `conclusion` strings.
    pub fn new(status: &str, conclusion: &str) -> Self {
        match status {
            "in_progress" => Self::InProgress,
            "completed" => match conclusion {
                "success" => Self::Success,
                "cancelled" => Self::Cancelled,
                "skipped" | "neutral" | "stale" => Self::Skipped,
                "action_required" => Self::ActionRequired,
                _ => Self::Failure,
            },
            "action_required" => Self::ActionRequired,
            _ => Self::Queued,
        }
    }

    /// Whether the run has not finished yet.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Queued | Self::InProgress)
    }

    /// A one-character icon.
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Queued => "○",
            Self::InProgress => "●",
            Self::Success => "✓",
            Self::Failure => "✗",
            Self::Cancelled => "⊘",
            Self::Skipped => "-",
            Self::ActionRequired => "!",
        }
    }

    /// A short word for tables.
    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::InProgress => "running",
            Self::Success => "success",
            Self::Failure => "failed",
            Self::Cancelled => "cancelled",
            Self::Skipped => "skipped",
            Self::ActionRequired => "approval",
        }
    }
}

/// Which runs to list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum RunFilter {
    /// The most recent runs.
    #[default]
    Recent,
    /// Failed runs.
    Failed,
    /// Runs still in progress.
    Running,
}

impl RunFilter {
    /// Every filter, in the order the TUI cycles through them.
    pub const ALL: [Self; 3] = [Self::Recent, Self::Failed, Self::Running];

    /// A label for menus and tabs.
    pub fn label(self) -> &'static str {
        match self {
            Self::Recent => "Recent",
            Self::Failed => "Failed",
            Self::Running => "Running",
        }
    }

    /// The filter after this one, wrapping around.
    #[must_use]
    pub fn next(self) -> Self {
        match self {
            Self::Recent => Self::Failed,
            Self::Failed => Self::Running,
            Self::Running => Self::Recent,
        }
    }
}

/// Narrows a run listing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunQuery {
    /// Which runs to include.
    pub filter: RunFilter,
    /// Only runs for this branch.
    pub branch: Option<String>,
    /// Only runs of this workflow (name, file name or id).
    pub workflow: Option<String>,
    /// The most runs to return.
    pub limit: u32,
}

/// Which view of a run to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunView {
    /// The run summary with its jobs.
    Summary,
    /// Logs of failed steps only.
    FailedLogs,
    /// The full log.
    FullLogs,
    /// The run's page in the browser.
    Web,
}

/// `gh run list` for `query`, returning JSON.
pub fn list(query: &RunQuery) -> GhCommand {
    let mut cmd = GhCommand::new(["run", "list"])
        .flag("--limit", query.limit.to_string())
        .flag("--json", RUN_JSON_FIELDS);
    match query.filter {
        RunFilter::Recent => {}
        RunFilter::Failed => cmd = cmd.flag("--status", "failure"),
        RunFilter::Running => cmd = cmd.flag("--status", "in_progress"),
    }
    if let Some(branch) = &query.branch {
        cmd = cmd.flag("--branch", branch);
    }
    if let Some(workflow) = &query.workflow {
        cmd = cmd.flag("--workflow", workflow);
    }
    cmd
}

/// `gh run view <id> --json jobs`.
pub fn jobs(id: u64) -> GhCommand {
    GhCommand::new(["run", "view"])
        .arg(id.to_string())
        .flag("--json", "jobs")
}

/// `gh run view <id> --json …`: the run and its jobs.
pub fn details(id: u64) -> GhCommand {
    GhCommand::new(["run", "view"])
        .arg(id.to_string())
        .flag("--json", format!("{RUN_JSON_FIELDS},jobs"))
}

/// The log of one job, which works as soon as that job has finished, even
/// while the rest of the run is still going. Newer `gh` versions refuse to
/// print the log's color codes unless `allow_escapes` is set.
pub fn job_log(job_id: u64, allow_escapes: bool) -> GhCommand {
    GhCommand::new(["api"])
        .switch("--allow-escape-sequences", allow_escapes)
        .arg(format!(
            "repos/{{owner}}/{{repo}}/actions/jobs/{job_id}/logs"
        ))
}

/// `gh run view <id>` in the chosen form.
pub fn view(id: u64, view: RunView) -> GhCommand {
    let cmd = GhCommand::new(["run", "view"]).arg(id.to_string());
    match view {
        RunView::Summary => cmd.arg("--verbose"),
        RunView::FailedLogs => cmd.arg("--log-failed"),
        RunView::FullLogs => cmd.arg("--log"),
        RunView::Web => cmd.arg("--web"),
    }
}

/// `gh run watch <id>`: live progress until the run finishes.
pub fn watch(id: u64) -> GhCommand {
    GhCommand::new(["run", "watch"])
        .arg(id.to_string())
        .arg("--compact")
        .arg("--exit-status")
}

/// `gh run rerun <id>`, optionally only the failed jobs.
pub fn rerun(id: u64, failed_only: bool) -> GhCommand {
    GhCommand::new(["run", "rerun"])
        .arg(id.to_string())
        .switch("--failed", failed_only)
}

/// `gh run cancel <id>`.
pub fn cancel(id: u64) -> GhCommand {
    GhCommand::new(["run", "cancel"]).arg(id.to_string())
}

/// A workflow defined in the repository.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Workflow {
    /// The workflow's id.
    pub id: u64,
    /// The workflow's name.
    pub name: String,
    /// The workflow file, e.g. `.github/workflows/ci.yml`.
    pub path: String,
    /// `active`, `disabled_manually`, …
    pub state: String,
}

/// `CI (.github/workflows/ci.yml)`, as shown in pickers.
impl fmt::Display for Workflow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.name, self.path)
    }
}

/// `gh workflow list`, returning JSON.
pub fn workflows() -> GhCommand {
    GhCommand::new(["workflow", "list"]).flag("--json", "id,name,path,state")
}

/// `gh workflow run <id> --ref <ref>`; `gh` asks for any inputs itself.
pub fn dispatch(workflow_id: u64, git_ref: &str) -> GhCommand {
    GhCommand::new(["workflow", "run"])
        .arg(workflow_id.to_string())
        .flag("--ref", git_ref)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn runs() -> Vec<WorkflowRun> {
        serde_json::from_str(include_str!("../../tests/fixtures/run_list.json")).unwrap()
    }

    #[test]
    fn runs_should_parse_gh_json() {
        assert_eq!(runs().len(), 3);
    }

    #[test]
    fn state_should_map_failure_conclusion() {
        assert_eq!(runs()[1].state(), RunState::Failure);
    }

    #[test]
    fn state_should_be_in_progress_before_a_conclusion() {
        assert_eq!(runs()[0].state(), RunState::InProgress);
    }

    #[test]
    fn timed_out_should_count_as_failure() {
        assert_eq!(RunState::new("completed", "timed_out"), RunState::Failure);
    }

    #[test]
    fn queued_should_be_active() {
        assert!(RunState::new("queued", "").is_active());
    }

    #[test]
    fn display_should_show_icon_workflow_and_title() {
        assert_eq!(runs()[1].to_string(), "✗ CI · Fix flaky test (main, push)");
    }

    #[test]
    fn list_failed_should_filter_by_status() {
        let query = RunQuery {
            filter: RunFilter::Failed,
            branch: Some("main".into()),
            limit: 20,
            ..RunQuery::default()
        };
        let cmd = list(&query).to_string();
        assert!(cmd.ends_with("--status failure --branch main"), "{cmd}");
    }

    #[test]
    fn rerun_failed_should_add_failed_flag() {
        assert_eq!(rerun(7, true).to_string(), "gh run rerun 7 --failed");
    }

    #[test]
    fn view_failed_logs_should_use_log_failed() {
        assert_eq!(
            view(7, RunView::FailedLogs).to_string(),
            "gh run view 7 --log-failed"
        );
    }

    #[test]
    fn dispatch_should_pass_ref() {
        assert_eq!(
            dispatch(9, "main").to_string(),
            "gh workflow run 9 --ref main"
        );
    }

    #[test]
    fn details_should_parse_run_and_jobs() {
        let json = include_str!("../../tests/fixtures/run_jobs.json").replacen(
            '{',
            r#"{"databaseId":1002,"number":7,"displayTitle":"Fix","workflowName":"CI","headBranch":"main","event":"push","status":"completed","conclusion":"failure","createdAt":"2026-12-02T09:00:00Z","attempt":1,"url":"u","#,
            1,
        );
        let details: RunDetails = serde_json::from_str(&json).unwrap();
        assert_eq!((details.run.number, details.jobs[1].database_id), (7, 2));
    }

    #[test]
    fn job_log_should_use_the_jobs_api() {
        assert_eq!(
            job_log(5, true).to_string(),
            "gh api --allow-escape-sequences 'repos/{owner}/{repo}/actions/jobs/5/logs'"
        );
    }

    #[test]
    fn parse_jobs_should_read_steps() {
        let jobs = parse_jobs(include_str!("../../tests/fixtures/run_jobs.json")).unwrap();
        assert_eq!(jobs[1].steps[1].state(), RunState::Failure);
    }
}
