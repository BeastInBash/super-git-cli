//! A pull request's checks, followed live until they finish. Enter on a
//! GitHub Actions check opens its run.

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::widgets::TableState;

use super::app::{Action, RunAction};
use crate::gh::GhError;
use crate::gh::pr::{Check, PullRequest};
use crate::gh::run::RunState;

/// The checks pane's state.
#[derive(Debug)]
pub struct ChecksPane {
    /// The pull request.
    pub number: u64,
    /// The latest load.
    pub pr: Option<PullRequest>,
    /// Why the latest refresh failed, if it did.
    pub error: Option<String>,
    /// The selected check.
    pub table: TableState,
    /// Whether a refresh is in flight.
    pub loading: bool,
    /// Set when every check is seen finishing; the dashboard clears it.
    pub just_finished: Option<RunState>,
}

impl ChecksPane {
    /// A pane for PR `number`, waiting for its first load.
    pub fn new(number: u64) -> Self {
        Self {
            number,
            pr: None,
            error: None,
            table: TableState::default().with_selected(0),
            loading: false,
            just_finished: None,
        }
    }

    /// The checks, failing and running ones first.
    pub fn checks(&self) -> Vec<Check> {
        self.pr
            .as_ref()
            .map(PullRequest::checks)
            .unwrap_or_default()
    }

    /// Whether some checks are still queued or running (or nothing is known yet).
    pub fn is_live(&self) -> bool {
        self.pr.is_none() || self.checks().iter().any(|c| c.state.is_active())
    }

    /// Applies a refresh, noting when the last check has just finished.
    pub fn finish(&mut self, result: Result<PullRequest, GhError>) {
        self.loading = false;
        match result {
            Ok(pr) => {
                let was_live = self.pr.is_some() && self.is_live();
                self.pr = Some(pr);
                self.error = None;
                if was_live && !self.is_live() {
                    self.just_finished = self.pr.as_ref().and_then(|pr| pr.check_summary().state());
                }
                let count = self.checks().len();
                let selected = self.table.selected().unwrap_or(0);
                self.table
                    .select((count > 0).then(|| selected.min(count - 1)));
            }
            Err(err) => self.error = Some(err.to_string()),
        }
    }

    /// Handles a key press.
    pub fn handle_key(&mut self, key: KeyEvent) -> Action {
        let checks = self.checks();
        let selected = checks.get(self.table.selected().unwrap_or(0));
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => self.move_selection(1, checks.len()),
            KeyCode::Char('k') | KeyCode::Up => self.move_selection(-1, checks.len()),
            KeyCode::Enter | KeyCode::Char('l') => {
                return match selected.and_then(|c| run_id(&c.url)) {
                    Some(id) => Action::Run(RunAction::Watch, id),
                    None => {
                        Action::Notice("That check isn't a GitHub Actions run; press o to open it")
                    }
                };
            }
            KeyCode::Char('o') => {
                if let Some(check) = selected {
                    return Action::OpenUrl(check.url.clone());
                }
            }
            KeyCode::Char('r') => return Action::RefreshChecks,
            _ => {}
        }
        Action::None
    }

    fn move_selection(&mut self, delta: isize, count: usize) {
        if count == 0 {
            return;
        }
        let current = self.table.selected().unwrap_or(0);
        self.table
            .select(Some(current.saturating_add_signed(delta).min(count - 1)));
    }
}

/// The Actions run id in a check's link (`…/actions/runs/<id>/job/…`).
pub fn run_id(url: &str) -> Option<u64> {
    let (_, rest) = url.split_once("/actions/runs/")?;
    rest.split('/').next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn run_id_should_come_from_the_check_link() {
        assert_eq!(
            run_id("https://github.com/o/r/actions/runs/123/job/456"),
            Some(123)
        );
        assert_eq!(run_id("https://ci.example.com/build/9"), None);
    }
}
