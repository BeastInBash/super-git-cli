//! Command-line interface definition.

use clap::{Args, Parser, Subcommand};

use crate::gh::issue::{CloseReason, IssueFilter};
use crate::gh::pr::{MergeMethod, PrFilter};
use crate::gh::repo::{RepoFilter, Visibility};
use crate::gh::run::RunFilter;

/// GitHub from your terminal, without memorizing `gh` flags.
///
/// Run with no arguments to open the interactive dashboard.
#[derive(Debug, Parser)]
#[command(name = "super-git", version, about, long_about = None)]
pub struct Cli {
    /// Target OWNER/REPO instead of the repository in the current directory.
    #[arg(
        short = 'R',
        long,
        global = true,
        env = "GH_REPO",
        value_name = "OWNER/REPO"
    )]
    pub repo: Option<String>,

    /// GitHub account to use; skips the account question when several are logged in.
    #[arg(
        short = 'a',
        long,
        global = true,
        env = "SUPER_GIT_ACCOUNT",
        value_name = "LOGIN"
    )]
    pub account: Option<String>,

    /// Update super-git to the latest version from GitHub.
    #[arg(long)]
    pub update: bool,

    /// What to do; omit to open the dashboard.
    #[command(subcommand)]
    pub command: Option<Command>,
}

/// Top-level commands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Open the interactive dashboard (the default).
    Tui,
    /// Work with pull requests.
    #[command(subcommand, visible_alias = "prs")]
    Pr(PrCommand),
    /// Work with issues.
    #[command(subcommand, visible_alias = "issues")]
    Issue(IssueCommand),
    /// Search repositories, issues, pull requests or code on GitHub.
    #[command(visible_alias = "find")]
    Search(SearchArgs),
    /// Commit your changes, pull, and push: one step to get in sync with GitHub.
    Sync {
        /// Commit message; a suggestion is offered if omitted.
        #[arg(short, long)]
        message: Option<String>,
        /// Confirmation and dry-run options.
        #[command(flatten)]
        run: RunOptions,
    },
    /// Create, download and manage releases.
    #[command(subcommand, visible_aliases = ["releases", "rel"])]
    Release(ReleaseCommand),
    /// Create, publish, clone, fork and browse repositories.
    #[command(subcommand, visible_alias = "repos")]
    Repo(RepoCommand),
    /// Work with GitHub Actions workflow runs.
    #[command(subcommand, visible_aliases = ["runs", "actions"])]
    Run(RunCommand),
    /// Work with GitHub Actions workflows.
    #[command(subcommand, visible_alias = "wf")]
    Workflow(WorkflowCommand),
    /// Choose which logged-in GitHub account to use (`gh auth switch`).
    #[command(visible_alias = "switch")]
    Account {
        /// Login to switch to; pick from a list if omitted.
        login: Option<String>,
    },
    /// Check that `gh` is installed, logged in and sees a repository.
    Doctor,
    /// Update super-git to the latest version (same as `--update`).
    #[command(visible_alias = "upgrade")]
    Update {
        /// Only report whether an update is available.
        #[arg(short, long)]
        check: bool,
        /// Update without asking for confirmation.
        #[arg(short, long)]
        yes: bool,
    },
}

/// Pull request commands. Anything you leave out is asked for interactively.
#[derive(Debug, Subcommand)]
pub enum PrCommand {
    /// List open pull requests.
    #[command(visible_alias = "ls")]
    List {
        /// Which pull requests to show.
        #[arg(short, long, value_enum, default_value_t)]
        filter: PrFilter,
        /// Maximum number to show.
        #[arg(short = 'L', long, default_value_t = 30)]
        limit: u32,
    },
    /// Open a new pull request from the current branch.
    #[command(visible_alias = "create")]
    New(NewArgs),
    /// Check out a pull request's branch locally.
    #[command(visible_alias = "co")]
    Checkout {
        /// PR number; pick from a list if omitted.
        number: Option<u64>,
    },
    /// Show a pull request.
    View {
        /// PR number; pick from a list if omitted.
        number: Option<u64>,
        /// Open in the browser instead.
        #[arg(short, long)]
        web: bool,
    },
    /// Approve, request changes, or comment as a review.
    Review {
        /// PR number; pick from a list if omitted.
        number: Option<u64>,
        /// Approve the changes.
        #[arg(long, conflicts_with_all = ["request_changes", "comment"])]
        approve: bool,
        /// Request changes before merging.
        #[arg(long, conflicts_with = "comment")]
        request_changes: bool,
        /// Leave a review comment without approving or blocking.
        #[arg(long)]
        comment: bool,
        /// The review message; asked for if omitted (press e for your editor).
        #[arg(short, long)]
        body: Option<String>,
        /// Confirmation and dry-run options.
        #[command(flatten)]
        run: RunOptions,
    },
    /// Comment on a pull request.
    Comment {
        /// PR number; pick from a list if omitted.
        number: Option<u64>,
        /// The comment; asked for if omitted (press e for your editor).
        #[arg(short, long)]
        body: Option<String>,
        /// Confirmation and dry-run options.
        #[command(flatten)]
        run: RunOptions,
    },
    /// Show a pull request's changes.
    Diff {
        /// PR number; pick from a list if omitted.
        number: Option<u64>,
        /// Only list the names of changed files.
        #[arg(long)]
        name_only: bool,
    },
    /// Show a pull request's CI checks.
    Checks {
        /// PR number; pick from a list if omitted.
        number: Option<u64>,
        /// Keep watching until every check finishes.
        #[arg(short, long)]
        watch: bool,
    },
    /// Merge a pull request.
    Merge(MergeArgs),
}

/// Issue commands. Omit the number to pick from a list.
#[derive(Debug, Subcommand)]
pub enum IssueCommand {
    /// List issues.
    #[command(visible_alias = "ls")]
    List {
        /// Which issues to show.
        #[arg(short, long, value_enum, default_value_t)]
        filter: IssueFilter,
        /// Only issues with this label.
        #[arg(short, long)]
        label: Option<String>,
        /// Maximum number to show.
        #[arg(short = 'L', long, default_value_t = 30)]
        limit: u32,
    },
    /// Open a new issue.
    #[command(visible_alias = "create")]
    New(NewIssueArgs),
    /// Show an issue with its comments.
    View {
        /// Issue number; pick from a list if omitted.
        number: Option<u64>,
        /// Open in the browser instead.
        #[arg(short, long)]
        web: bool,
    },
    /// Comment on an issue (press e to write it in your editor).
    Comment {
        /// Issue number; pick from a list if omitted.
        number: Option<u64>,
        /// The comment; asked for if omitted.
        #[arg(short, long)]
        body: Option<String>,
        /// Confirmation and dry-run options.
        #[command(flatten)]
        run: RunOptions,
    },
    /// Close an issue.
    Close {
        /// Issue number; pick from a list if omitted.
        number: Option<u64>,
        /// Why it is being closed; asked for if omitted.
        #[arg(short, long, value_enum)]
        reason: Option<CloseReason>,
        /// A closing comment.
        #[arg(short, long)]
        comment: Option<String>,
        /// Confirmation and dry-run options.
        #[command(flatten)]
        run: RunOptions,
    },
    /// Reopen a closed issue.
    Reopen {
        /// Issue number; pick from closed issues if omitted.
        number: Option<u64>,
        /// Confirmation and dry-run options.
        #[command(flatten)]
        run: RunOptions,
    },
}

/// Options for `issue new`.
#[derive(Debug, Args)]
pub struct NewIssueArgs {
    /// Title.
    #[arg(short, long)]
    pub title: Option<String>,
    /// Description.
    #[arg(short, long)]
    pub body: Option<String>,
    /// Add a label (repeatable, or comma-separated).
    #[arg(short, long = "label", value_delimiter = ',')]
    pub labels: Vec<String>,
    /// Assign someone (repeatable, or comma-separated).
    #[arg(short = 'A', long = "assignee", value_delimiter = ',')]
    pub assignees: Vec<String>,
    /// Assign it to yourself.
    #[arg(long)]
    pub assign_me: bool,
    /// Use the given values without asking for the rest.
    #[arg(long)]
    pub no_prompt: bool,
    /// Confirmation and dry-run options.
    #[command(flatten)]
    pub run: RunOptions,
}

/// `search`: pick what to search for, or name it.
#[derive(Debug, Args)]
pub struct SearchArgs {
    /// What to search; asked for if omitted.
    #[command(subcommand)]
    pub kind: Option<SearchKind>,
}

/// What to search for.
#[derive(Debug, Subcommand)]
pub enum SearchKind {
    /// Repositories, most-starred first.
    #[command(visible_alias = "repo")]
    Repos(SearchQuery),
    /// Issues (and pull requests with --prs).
    #[command(visible_alias = "issue")]
    Issues {
        /// The search.
        #[command(flatten)]
        query: SearchQuery,
        /// Include pull requests.
        #[arg(long)]
        prs: bool,
        /// Only open or only closed ones.
        #[arg(short, long, value_enum)]
        state: Option<SearchState>,
    },
    /// Pull requests.
    #[command(visible_alias = "pr")]
    Prs {
        /// The search.
        #[command(flatten)]
        query: SearchQuery,
        /// Only open or only closed ones.
        #[arg(short, long, value_enum)]
        state: Option<SearchState>,
    },
    /// Code.
    Code(SearchQuery),
}

/// The words and filters of a search.
#[derive(Debug, Args)]
pub struct SearchQuery {
    /// What to search for (several words are fine without quotes); asked for if omitted.
    pub words: Vec<String>,
    /// Only in this repository (OWNER/NAME).
    #[arg(long = "in", value_name = "OWNER/NAME")]
    pub in_repo: Option<String>,
    /// Only in repositories of this user or organization.
    #[arg(short, long)]
    pub owner: Option<String>,
    /// Only this language, e.g. rust.
    #[arg(short, long)]
    pub language: Option<String>,
    /// How many results to fetch.
    #[arg(short = 'L', long, default_value_t = 30)]
    pub limit: u32,
}

/// Open or closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum SearchState {
    /// Still open.
    Open,
    /// Closed (or merged).
    Closed,
}

impl SearchState {
    /// The value `gh search --state` expects.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Closed => "closed",
        }
    }
}

/// Release commands. Omit the tag to pick from a list.
#[derive(Debug, Subcommand)]
pub enum ReleaseCommand {
    /// List releases.
    #[command(visible_alias = "ls")]
    List {
        /// Maximum number to show.
        #[arg(short = 'L', long, default_value_t = 20)]
        limit: u32,
    },
    /// Create a release (suggests the next version).
    #[command(visible_alias = "create")]
    New(NewReleaseArgs),
    /// Show a release with its notes and files.
    View {
        /// Release tag; pick from a list if omitted.
        tag: Option<String>,
        /// Open in the browser instead.
        #[arg(short, long)]
        web: bool,
    },
    /// Download a release's files or source code.
    #[command(visible_alias = "dl")]
    Download {
        /// Release tag; pick from a list if omitted.
        tag: Option<String>,
        /// Only files matching this glob (repeatable); all files with `--all`.
        #[arg(short, long = "pattern", conflicts_with_all = ["all", "source"])]
        patterns: Vec<String>,
        /// Every attached file.
        #[arg(long, conflicts_with = "source")]
        all: bool,
        /// The source code archive instead of attached files.
        #[arg(long, value_enum)]
        source: Option<ArchiveFormat>,
        /// Folder to save into; asked for if omitted.
        #[arg(short = 'D', long)]
        dir: Option<String>,
    },
    /// Delete a release.
    #[command(visible_alias = "rm")]
    Delete {
        /// Release tag; pick from a list if omitted.
        tag: Option<String>,
        /// Also delete the git tag.
        #[arg(long, conflicts_with = "keep_tag")]
        cleanup_tag: bool,
        /// Keep the git tag (the default when not asked).
        #[arg(long)]
        keep_tag: bool,
        /// Confirmation and dry-run options.
        #[command(flatten)]
        run: RunOptions,
    },
}

/// Source code archive formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum ArchiveFormat {
    /// A .zip file.
    Zip,
    /// A .tar.gz file.
    #[value(name = "tar.gz", alias = "tgz")]
    TarGz,
}

impl ArchiveFormat {
    /// The value `gh release download --archive` expects.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::TarGz => "tar.gz",
        }
    }
}

/// Options for `release new`.
#[derive(Debug, Args)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool is an independent command-line flag"
)]
pub struct NewReleaseArgs {
    /// The tag, e.g. v1.2.0; the next version is suggested if omitted.
    pub tag: Option<String>,
    /// Title.
    #[arg(short, long)]
    pub title: Option<String>,
    /// Release notes.
    #[arg(short, long, conflicts_with = "generate_notes")]
    pub notes: Option<String>,
    /// Generate notes from merged pull requests and commits.
    #[arg(short, long)]
    pub generate_notes: bool,
    /// Branch to tag (default: the default branch).
    #[arg(long)]
    pub target: Option<String>,
    /// Save as a draft.
    #[arg(short, long)]
    pub draft: bool,
    /// Mark as a pre-release.
    #[arg(short, long)]
    pub prerelease: bool,
    /// Files to attach.
    #[arg(short, long = "file")]
    pub files: Vec<String>,
    /// Use the given values without asking for the rest.
    #[arg(long)]
    pub no_prompt: bool,
    /// Confirmation and dry-run options.
    #[command(flatten)]
    pub run: RunOptions,
}

/// Repository commands. Anything you leave out is asked for interactively.
#[derive(Debug, Subcommand)]
pub enum RepoCommand {
    /// Create a repository: publish the current folder, or start an empty one.
    #[command(visible_alias = "create")]
    New(NewRepoArgs),
    /// Clone a repository; pick one of yours or search GitHub if omitted.
    Clone {
        /// OWNER/NAME to clone.
        repo: Option<String>,
        /// Folder to clone into (default: the repository name).
        dir: Option<String>,
    },
    /// Fork a repository: the current one, or OWNER/NAME.
    Fork {
        /// OWNER/NAME to fork; the current repository (or a search) if omitted.
        repo: Option<String>,
        /// Clone the fork into this folder.
        #[arg(long, conflicts_with = "no_clone")]
        clone: bool,
        /// Do not clone the fork.
        #[arg(long)]
        no_clone: bool,
        /// Confirmation and dry-run options.
        #[command(flatten)]
        run: RunOptions,
    },
    /// List your repositories (or OWNER's).
    #[command(visible_alias = "ls")]
    List {
        /// Whose repositories; yours if omitted.
        owner: Option<String>,
        /// Which repositories to show.
        #[arg(short, long, value_enum, default_value_t)]
        filter: RepoFilter,
        /// Maximum number to show.
        #[arg(short = 'L', long, default_value_t = 30)]
        limit: u32,
    },
    /// Show a repository's README, or open it in the browser.
    View {
        /// OWNER/NAME; the current repository if omitted.
        repo: Option<String>,
        /// Open in the browser instead.
        #[arg(short, long)]
        web: bool,
    },
    /// Browse a repository's folders and files on GitHub, without cloning it.
    #[command(visible_aliases = ["files", "tree"])]
    Browse {
        /// OWNER/NAME or a GitHub URL; the current repository if omitted.
        repo: Option<String>,
        /// Branch to browse (default: the repository's default branch).
        #[arg(short, long)]
        branch: Option<String>,
    },
}

/// Options for `repo new`.
#[derive(Debug, Args)]
pub struct NewRepoArgs {
    /// Repository name, or ORG/NAME; suggested from the folder name if omitted.
    pub name: Option<String>,
    /// Who can see it; asked for if omitted.
    #[arg(short, long, value_enum)]
    pub visibility: Option<Visibility>,
    /// Description.
    #[arg(short, long)]
    pub description: Option<String>,
    /// Create an empty repository even if this folder could be published.
    #[arg(long)]
    pub empty: bool,
    /// Use the given values and defaults without asking.
    #[arg(long)]
    pub no_prompt: bool,
    /// Confirmation and dry-run options.
    #[command(flatten)]
    pub run: RunOptions,
}

/// Workflow run commands. Omit the run ID to pick from a list.
#[derive(Debug, Subcommand)]
pub enum RunCommand {
    /// List recent workflow runs.
    #[command(visible_alias = "ls")]
    List {
        /// Which runs to show.
        #[arg(short, long, value_enum, default_value_t)]
        filter: RunFilter,
        /// Only runs for this branch.
        #[arg(short, long)]
        branch: Option<String>,
        /// Only runs of this workflow (name or file name).
        #[arg(short, long)]
        workflow: Option<String>,
        /// Maximum number to show.
        #[arg(short = 'L', long, default_value_t = 20)]
        limit: u32,
    },
    /// Show a run's jobs, or its logs.
    View {
        /// Run ID; pick from a list if omitted.
        id: Option<u64>,
        /// Show the full log.
        #[arg(long, conflicts_with_all = ["failed", "web"])]
        log: bool,
        /// Show the log of failed steps only.
        #[arg(long, conflicts_with = "web")]
        failed: bool,
        /// Open in the browser instead.
        #[arg(short, long)]
        web: bool,
    },
    /// Follow a run live until it finishes.
    Watch {
        /// Run ID; pick from runs in progress if omitted.
        id: Option<u64>,
    },
    /// Run a workflow run's jobs again.
    Rerun {
        /// Run ID; pick from a list if omitted.
        id: Option<u64>,
        /// Rerun only the failed jobs.
        #[arg(long, conflicts_with = "all")]
        failed: bool,
        /// Rerun all jobs.
        #[arg(long)]
        all: bool,
        /// Confirmation and dry-run options.
        #[command(flatten)]
        run: RunOptions,
    },
    /// Cancel a run in progress.
    Cancel {
        /// Run ID; pick from runs in progress if omitted.
        id: Option<u64>,
        /// Confirmation and dry-run options.
        #[command(flatten)]
        run: RunOptions,
    },
}

/// Workflow commands.
#[derive(Debug, Subcommand)]
pub enum WorkflowCommand {
    /// List the repository's workflows.
    #[command(visible_alias = "ls")]
    List,
    /// Start a workflow manually; asks for the workflow, branch and inputs.
    Run {
        /// Workflow name or file name; pick from a list if omitted.
        workflow: Option<String>,
        /// Branch or tag to run on; pick a branch if omitted.
        #[arg(short, long = "ref")]
        git_ref: Option<String>,
        /// Confirmation and dry-run options.
        #[command(flatten)]
        run: RunOptions,
    },
}

/// Options shared by commands that run something on GitHub.
#[derive(Debug, Clone, Copy, Default, Args)]
pub struct RunOptions {
    /// Print the `gh` command instead of running it.
    #[arg(long)]
    pub dry_run: bool,
    /// Run without asking for confirmation.
    #[arg(short, long)]
    pub yes: bool,
}

/// Options for `pr new`.
#[derive(Debug, Args)]
pub struct NewArgs {
    /// Branch to merge into; defaults to the repository's default branch.
    #[arg(short = 'B', long)]
    pub base: Option<String>,
    /// PR title.
    #[arg(short, long)]
    pub title: Option<String>,
    /// PR description.
    #[arg(short, long)]
    pub body: Option<String>,
    /// Open as a draft.
    #[arg(short, long)]
    pub draft: bool,
    /// Request a review (repeatable, or comma-separated).
    #[arg(short, long = "reviewer", value_delimiter = ',')]
    pub reviewers: Vec<String>,
    /// Add a label (repeatable, or comma-separated).
    #[arg(short, long = "label", value_delimiter = ',')]
    pub labels: Vec<String>,
    /// Use the given values without prompting for the rest.
    #[arg(long)]
    pub no_prompt: bool,
    /// Confirmation and dry-run options.
    #[command(flatten)]
    pub run: RunOptions,
}

/// Options for `pr merge`.
#[derive(Debug, Args)]
pub struct MergeArgs {
    /// PR number; pick from a list if omitted.
    pub number: Option<u64>,
    /// How to merge; asked for if omitted.
    #[arg(short, long, value_enum)]
    pub method: Option<MergeMethod>,
    /// Delete the branch after merging.
    #[arg(short, long, conflicts_with = "keep_branch")]
    pub delete_branch: bool,
    /// Keep the branch after merging.
    #[arg(short, long)]
    pub keep_branch: bool,
    /// Confirmation and dry-run options.
    #[command(flatten)]
    pub run: RunOptions,
}

impl MergeArgs {
    /// Whether to delete the branch, or `None` if the user should be asked.
    pub fn delete_branch(&self) -> Option<bool> {
        match (self.delete_branch, self.keep_branch) {
            (true, _) => Some(true),
            (_, true) => Some(false),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_should_be_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn no_arguments_should_mean_no_command() {
        let cli = Cli::try_parse_from(["super-git"]).unwrap();
        assert!(cli.command.is_none());
    }

    #[test]
    fn update_flag_should_parse_without_a_command() {
        let cli = Cli::try_parse_from(["super-git", "--update"]).unwrap();
        assert!(cli.update && cli.command.is_none());
    }

    #[test]
    fn actions_alias_should_reach_run_commands() {
        let cli = Cli::try_parse_from(["super-git", "actions", "ls", "-f", "failed"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Run(RunCommand::List {
                filter: RunFilter::Failed,
                ..
            }))
        ));
    }

    #[test]
    fn reviewers_should_accept_comma_separated_values() {
        let cli = Cli::try_parse_from(["super-git", "pr", "new", "-r", "alice,bob"]).unwrap();
        let Some(Command::Pr(PrCommand::New(args))) = cli.command else {
            panic!("expected `pr new`");
        };
        assert_eq!(args.reviewers, ["alice", "bob"]);
    }
}
