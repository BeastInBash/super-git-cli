//! `super-git doctor`: checks the environment super-git depends on.

use crate::error::{Error, Result};
use crate::gh::{Gh, GhError, Runner};

/// Prints a checklist of `gh` installation, login and repository detection.
///
/// # Errors
/// Fails if `gh` is not installed or not logged in; a missing repository is
/// only reported, since many commands accept `--repo`.
pub fn run<R: Runner>(gh: &Gh<R>) -> Result<()> {
    let version = gh.version()?;
    println!("✓ {version}");

    let accounts = gh.accounts()?;
    if accounts.is_empty() {
        println!("✗ Not logged in; run `gh auth login`");
        return Err(Error::NotLoggedIn);
    }
    for account in &accounts {
        let mark = if account.is_valid() { "✓" } else { "✗" };
        println!("{mark} Account {account}");
    }
    if accounts.len() > 1 {
        println!("  Switch accounts with `super-git account`.");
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
