//! `super-git --update`: reinstalls super-git from its GitHub repository
//! when a newer commit is available.

use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::Command;

use inquire::Confirm;
use serde::Deserialize;

use crate::error::{Error, Result};
use crate::gh::{Gh, GhCommand, Runner};

/// Where super-git's source lives (from `repository` in Cargo.toml).
const REPO_URL: &str = env!("CARGO_PKG_REPOSITORY");
/// The branch releases are taken from.
const BRANCH: &str = "main";
/// The commit this binary was built from; empty if unknown (see build.rs).
const BUILD_COMMIT: &str = env!("SUPER_GIT_COMMIT");
/// How many new commit subjects to list.
const MAX_LISTED_COMMITS: usize = 10;

/// How this build relates to the latest commit on GitHub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
    /// The build is the latest commit.
    UpToDate,
    /// GitHub has newer commits; their subjects, newest last.
    Available(Vec<String>),
    /// The build has commits GitHub does not (a local development build).
    LocalIsNewer,
    /// The build's commit is unknown or could not be compared.
    Unknown,
}

/// The parts of GitHub's compare API response we use.
#[derive(Debug, Deserialize)]
struct Comparison {
    status: String,
    commits: Vec<String>,
}

/// Checks for a newer version and, unless `check_only`, installs it.
///
/// # Errors
/// Fails if the user cancels, `cargo` is missing, or the install fails.
pub fn run<R: Runner>(gh: &Gh<R>, check_only: bool, assume_yes: bool) -> Result<()> {
    let version = env!("CARGO_PKG_VERSION");
    match short_commit(BUILD_COMMIT) {
        Some(commit) => println!("super-git {version} (commit {commit})"),
        None => println!("super-git {version} (unknown commit)"),
    }

    let status = check(gh, BUILD_COMMIT);
    match &status {
        UpdateStatus::UpToDate => {
            println!("✓ You are on the latest version.");
            return Ok(());
        }
        UpdateStatus::LocalIsNewer => {
            println!("✓ This build is newer than `{BRANCH}` on GitHub; nothing to update.");
            return Ok(());
        }
        UpdateStatus::Available(commits) => {
            println!(
                "A new version is available ({} new commits):",
                commits.len()
            );
            let skipped = commits.len().saturating_sub(MAX_LISTED_COMMITS);
            for subject in commits.iter().skip(skipped) {
                println!("  • {subject}");
            }
            if skipped > 0 {
                println!("  … and {skipped} earlier");
            }
        }
        UpdateStatus::Unknown => {
            println!("! Could not tell which version is installed; the latest will be installed.");
        }
    }
    if check_only {
        println!("Run `super-git --update` to install it.");
        return Ok(());
    }
    let interactive = io::stdin().is_terminal() && io::stdout().is_terminal();
    if !assume_yes && interactive && !Confirm::new("Update now?").with_default(true).prompt()? {
        return Ok(());
    }
    install()
}

/// Compares `build_commit` with the latest commit on GitHub.
fn check<R: Runner>(gh: &Gh<R>, build_commit: &str) -> UpdateStatus {
    if build_commit.is_empty() {
        return UpdateStatus::Unknown;
    }
    let Some(slug) = repo_slug(REPO_URL) else {
        return UpdateStatus::Unknown;
    };
    let cmd = GhCommand::new([
        "api",
        &format!("repos/{slug}/compare/{build_commit}...{BRANCH}"),
    ])
    .flag(
        "--jq",
        r#"{status, commits: [.commits[].commit.message | split("\n")[0]]}"#,
    );
    gh.capture(&cmd)
        .ok()
        .and_then(|json| serde_json::from_str::<Comparison>(&json).ok())
        .map_or(UpdateStatus::Unknown, interpret)
}

/// Maps the compare API's `status` (from this build to the branch) to an
/// [`UpdateStatus`].
fn interpret(comparison: Comparison) -> UpdateStatus {
    match comparison.status.as_str() {
        "identical" => UpdateStatus::UpToDate,
        "ahead" => UpdateStatus::Available(comparison.commits),
        "behind" => UpdateStatus::LocalIsNewer,
        // Diverged history: the branch has commits this build lacks.
        "diverged" if !comparison.commits.is_empty() => UpdateStatus::Available(comparison.commits),
        _ => UpdateStatus::Unknown,
    }
}

/// Runs `cargo install --git` for the latest commit, replacing this binary.
fn install() -> Result<()> {
    println!("\nInstalling the latest super-git (this takes a minute)…");
    let mut cmd = Command::new("cargo");
    cmd.args([
        "install", "--git", REPO_URL, "--branch", BRANCH, "--locked", "--force",
    ])
    // Use the system git, so the user's proxy and credential settings apply.
    .env("CARGO_NET_GIT_FETCH_WITH_CLI", "true");
    let exe = std::env::current_exe().ok();
    if let Some(root) = exe.as_deref().and_then(install_root) {
        cmd.arg("--root").arg(root);
    }

    let moved = exe
        .as_deref()
        .map(move_running_binary_aside)
        .transpose()?
        .flatten();
    let status = cmd.status().map_err(|err| {
        if err.kind() == io::ErrorKind::NotFound {
            Error::CargoMissing
        } else {
            Error::Terminal(err)
        }
    });
    let succeeded = matches!(&status, Ok(s) if s.success());
    if let (Some(original), Some(old)) = (exe.as_deref(), moved.as_deref()) {
        restore_or_clean_up(original, old, succeeded);
    }
    if !status?.success() {
        return Err(Error::UpdateFailed);
    }
    println!("\n✓ super-git is up to date. Run `super-git --version` to confirm.");
    Ok(())
}

/// The install root that holds `exe`, if it sits in a `bin` folder
/// (`~/.cargo/bin/super-git` → `~/.cargo`), so the update replaces it in place.
fn install_root(exe: &Path) -> Option<PathBuf> {
    let bin = exe.parent()?;
    (bin.file_name()? == "bin").then(|| bin.parent().map(Path::to_path_buf))?
}

/// Windows cannot overwrite a running executable, but it can rename one.
/// Returns the new path when the binary was moved.
#[cfg(windows)]
fn move_running_binary_aside(exe: &Path) -> Result<Option<PathBuf>> {
    let old = exe.with_extension("old.exe");
    // A leftover from a previous update may still exist; it is no longer running.
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old)?;
    Ok(Some(old))
}

#[cfg(not(windows))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "matches the Windows signature so callers need no cfg"
)]
fn move_running_binary_aside(_exe: &Path) -> Result<Option<PathBuf>> {
    Ok(None)
}

/// Puts the moved binary back if the install failed; otherwise tries to
/// delete it (Windows refuses while it runs, which is harmless).
fn restore_or_clean_up(original: &Path, old: &Path, succeeded: bool) {
    if succeeded {
        let _ = std::fs::remove_file(old);
    } else if !original.exists() {
        let _ = std::fs::rename(old, original);
    }
}

/// `https://github.com/owner/repo(.git)` → `owner/repo`.
fn repo_slug(url: &str) -> Option<&str> {
    let slug = url
        .strip_prefix("https://github.com/")?
        .trim_end_matches('/')
        .trim_end_matches(".git");
    (slug.split('/').count() == 2).then_some(slug)
}

fn short_commit(commit: &str) -> Option<&str> {
    commit.get(..7)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn comparison(status: &str, commits: &[&str]) -> Comparison {
        Comparison {
            status: status.to_owned(),
            commits: commits.iter().map(|&c| c.to_owned()).collect(),
        }
    }

    #[test]
    fn identical_should_be_up_to_date() {
        assert_eq!(
            interpret(comparison("identical", &[])),
            UpdateStatus::UpToDate
        );
    }

    #[test]
    fn ahead_branch_should_offer_its_commits() {
        assert_eq!(
            interpret(comparison("ahead", &["Add issues tab"])),
            UpdateStatus::Available(vec!["Add issues tab".into()])
        );
    }

    #[test]
    fn behind_branch_should_mean_local_build_is_newer() {
        assert_eq!(
            interpret(comparison("behind", &[])),
            UpdateStatus::LocalIsNewer
        );
    }

    #[test]
    fn diverged_with_new_commits_should_offer_them() {
        assert_eq!(
            interpret(comparison("diverged", &["Fix"])),
            UpdateStatus::Available(vec!["Fix".into()])
        );
    }

    #[test]
    fn repo_slug_should_strip_host_and_git_suffix() {
        assert_eq!(repo_slug("https://github.com/o/r.git"), Some("o/r"));
    }

    #[test]
    fn repo_slug_should_reject_other_hosts() {
        assert_eq!(repo_slug("https://gitlab.com/o/r"), None);
    }

    #[test]
    fn install_root_should_be_parent_of_bin() {
        let root = install_root(Path::new("/home/u/.cargo/bin/super-git"));
        assert_eq!(root, Some(PathBuf::from("/home/u/.cargo")));
    }

    #[test]
    fn install_root_should_be_none_outside_bin() {
        assert_eq!(
            install_root(Path::new("/home/u/project/target/debug/super-git")),
            None
        );
    }

    #[test]
    fn short_commit_should_handle_unknown_builds() {
        assert_eq!(short_commit(""), None);
    }
}
