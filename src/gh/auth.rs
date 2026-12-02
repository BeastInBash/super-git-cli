//! GitHub accounts known to `gh`, and switching between them.

use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;

use super::GhCommand;

/// One account `gh` is logged in with.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Account {
    /// The GitHub host, e.g. `github.com`.
    pub host: String,
    /// The account's login name.
    pub login: String,
    /// Whether `gh` currently uses this account for its host.
    pub active: bool,
    /// `success` when the stored token works.
    pub state: String,
}

impl Account {
    /// Whether the stored token was accepted by GitHub.
    pub fn is_valid(&self) -> bool {
        self.state == "success"
    }
}

/// `alice  github.com  (active)`, as shown in the account picker.
impl fmt::Display for Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}  {}", self.login, self.host)?;
        if self.active {
            f.write_str("  (active)")?;
        }
        if !self.is_valid() {
            f.write_str("  ⚠ needs `gh auth login` again")?;
        }
        Ok(())
    }
}

/// The shape of `gh auth status --json hosts`.
#[derive(Debug, Deserialize)]
struct AuthStatus {
    hosts: BTreeMap<String, Vec<Account>>,
}

/// `gh auth status --json hosts`: every account on every host.
pub fn status() -> GhCommand {
    GhCommand::new(["auth", "status"]).flag("--json", "hosts")
}

/// `gh auth switch` to `account`.
pub fn switch(account: &Account) -> GhCommand {
    GhCommand::new(["auth", "switch"])
        .flag("--hostname", &account.host)
        .flag("--user", &account.login)
}

/// Flattens `gh auth status --json hosts` output into a list ordered by
/// host, keeping `gh`'s account order within each host.
///
/// # Errors
/// Fails if `json` is not the expected shape.
pub fn parse_accounts(json: &str) -> Result<Vec<Account>, serde_json::Error> {
    let status: AuthStatus = serde_json::from_str(json)?;
    Ok(status.hosts.into_values().flatten().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    const TWO_ACCOUNTS: &str = include_str!("../../tests/fixtures/auth_status.json");

    #[test]
    fn parse_accounts_should_flatten_all_hosts() {
        let logins: Vec<String> = parse_accounts(TWO_ACCOUNTS)
            .unwrap()
            .into_iter()
            .map(|a| a.login)
            .collect();
        assert_eq!(logins, ["octo-enterprise", "alice", "alice-work"]);
    }

    #[test]
    fn parse_accounts_should_accept_no_hosts() {
        assert_eq!(parse_accounts(r#"{"hosts":{}}"#).unwrap(), Vec::new());
    }

    #[test]
    fn switch_should_name_host_and_user() {
        let account = Account {
            host: "github.com".into(),
            login: "alice-work".into(),
            active: false,
            state: "success".into(),
        };
        assert_eq!(
            switch(&account).to_string(),
            "gh auth switch --hostname github.com --user alice-work"
        );
    }

    #[test]
    fn display_should_mark_the_active_account() {
        let accounts = parse_accounts(TWO_ACCOUNTS).unwrap();
        assert_eq!(accounts[1].to_string(), "alice  github.com  (active)");
    }

    #[test]
    fn display_should_flag_broken_tokens() {
        let accounts = parse_accounts(TWO_ACCOUNTS).unwrap();
        assert!(accounts[0].to_string().contains("needs `gh auth login`"));
    }
}
