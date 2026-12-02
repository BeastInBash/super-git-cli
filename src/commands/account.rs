//! Choosing which GitHub account `gh` (and so super-git) acts as.

use inquire::Select;

use crate::error::{Error, Result};
use crate::gh::auth::Account;
use crate::gh::{Gh, Runner};

/// The host whose active account is shown when several hosts are logged in.
const PRIMARY_HOST: &str = "github.com";

/// Settles the account before a command runs, and returns it.
///
/// - With `requested` (from `--account`), switches to that login.
/// - Otherwise, when several accounts exist and `interactive` is true, asks
///   which one to use, with the active account preselected.
/// - Otherwise keeps the active account.
///
/// # Errors
/// Fails if `gh` is not logged in, `requested` is unknown, the prompt is
/// cancelled, or `gh auth switch` fails.
pub fn choose_at_startup<R: Runner>(
    gh: &Gh<R>,
    requested: Option<&str>,
    interactive: bool,
) -> Result<Account> {
    let accounts = gh.accounts()?;
    if let Some(login) = requested {
        let account = find(&accounts, login)?;
        activate(gh, account)?;
        return Ok(account.clone());
    }
    if accounts.len() > 1 && interactive {
        let account = prompt(&accounts)?;
        activate(gh, &account)?;
        println!("✓ Using {} on {}", account.login, account.host);
        return Ok(account);
    }
    primary(&accounts).cloned().ok_or(Error::NotLoggedIn)
}

/// `super-git account [LOGIN]`: switches to `login`, or asks which account to use.
///
/// # Errors
/// Fails if `gh` is not logged in, `login` is unknown, the prompt is
/// cancelled, or `gh auth switch` fails.
pub fn switch<R: Runner>(gh: &Gh<R>, login: Option<&str>) -> Result<Account> {
    let accounts = gh.accounts()?;
    let account = match login {
        Some(login) => find(&accounts, login)?.clone(),
        None if accounts.len() > 1 => prompt(&accounts)?,
        None => {
            let only = primary(&accounts).ok_or(Error::NotLoggedIn)?;
            println!(
                "Only one account is logged in ({} on {}). Add another with `gh auth login`.",
                only.login, only.host
            );
            return Ok(only.clone());
        }
    };
    activate(gh, &account)?;
    println!("✓ Using {} on {}", account.login, account.host);
    Ok(account)
}

/// Asks the user to pick an account, starting on the active one.
fn prompt(accounts: &[Account]) -> Result<Account> {
    let start = primary(accounts)
        .and_then(|active| accounts.iter().position(|a| a == active))
        .unwrap_or(0);
    Ok(Select::new(
        "Which GitHub account do you want to use?",
        accounts.to_vec(),
    )
    .with_starting_cursor(start)
    .prompt()?)
}

/// Makes `account` active unless it already is.
fn activate<R: Runner>(gh: &Gh<R>, account: &Account) -> Result<()> {
    if !account.active {
        gh.switch_account(account)?;
    }
    Ok(())
}

/// Finds an account by login, ignoring case as GitHub does.
fn find<'a>(accounts: &'a [Account], login: &str) -> Result<&'a Account> {
    accounts
        .iter()
        .find(|a| a.login.eq_ignore_ascii_case(login))
        .ok_or_else(|| Error::UnknownAccount {
            login: login.to_owned(),
            available: accounts
                .iter()
                .map(|a| a.login.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        })
}

/// The active account to report: on github.com if there is one there,
/// otherwise on the first host.
fn primary(accounts: &[Account]) -> Option<&Account> {
    let mut active = accounts.iter().filter(|a| a.active);
    active
        .clone()
        .find(|a| a.host == PRIMARY_HOST)
        .or_else(|| active.next())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gh::auth::parse_accounts;
    use pretty_assertions::assert_eq;

    fn accounts() -> Vec<Account> {
        parse_accounts(include_str!("../../tests/fixtures/auth_status.json")).unwrap()
    }

    #[test]
    fn primary_should_prefer_github_com() {
        assert_eq!(
            primary(&accounts()).map(|a| a.login.as_str()),
            Some("alice")
        );
    }

    #[test]
    fn primary_should_fall_back_to_another_host() {
        let enterprise_only: Vec<Account> = accounts()
            .into_iter()
            .filter(|a| a.host != PRIMARY_HOST)
            .collect();
        assert_eq!(
            primary(&enterprise_only).map(|a| a.login.as_str()),
            Some("octo-enterprise")
        );
    }

    #[test]
    fn find_should_ignore_case() {
        assert_eq!(find(&accounts(), "ALICE-WORK").unwrap().login, "alice-work");
    }

    #[test]
    fn find_should_list_available_logins_when_unknown() {
        let err = find(&accounts(), "bob").unwrap_err();
        assert_eq!(
            err.to_string(),
            "no logged-in account named `bob` (available: octo-enterprise, alice, alice-work)"
        );
    }
}
