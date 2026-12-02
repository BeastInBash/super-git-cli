//! `super-git doctor`: checks the environment super-git depends on.

use crate::error::Result;
use crate::gh::{Gh, GhError, Runner};

/// Prints a checklist of `gh` installation, login and repository detection.
///
/// # Errors
/// Fails if `gh` is not installed or not logged in; a missing repository is
/// only reported, since many commands accept `--repo`.
pub fn run<R: Runner>(gh: &Gh<R>) -> Result<()> {
    let version = gh.version()?;
    println!("✓ {version}");

    match gh.auth_status() {
        Ok(_) => println!("✓ Logged in to GitHub"),
        Err(err) => {
            println!("✗ Not logged in; run `gh auth login`");
            return Err(err.into());
        }
    }

    match gh.repo() {
        Ok(repo) => println!(
            "✓ Repository {} (default branch: {})",
            repo.full_name, repo.default_branch
        ),
        Err(GhError::Failed { stderr, .. }) => {
            println!("! No repository detected: {}", stderr.trim());
            println!("  Run super-git inside a GitHub repository, or pass --repo OWNER/REPO.");
        }
        Err(err) => return Err(err.into()),
    }
    Ok(())
}
