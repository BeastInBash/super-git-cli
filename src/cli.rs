//! Command-line interface definition.

use clap::{Args, Parser, Subcommand};

use crate::gh::pr::{MergeMethod, PrFilter};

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
    /// Merge a pull request.
    Merge(MergeArgs),
}

/// Options shared by commands that run something on GitHub.
#[derive(Debug, Clone, Copy, Args)]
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
    fn reviewers_should_accept_comma_separated_values() {
        let cli = Cli::try_parse_from(["super-git", "pr", "new", "-r", "alice,bob"]).unwrap();
        let Some(Command::Pr(PrCommand::New(args))) = cli.command else {
            panic!("expected `pr new`");
        };
        assert_eq!(args.reviewers, ["alice", "bob"]);
    }
}
