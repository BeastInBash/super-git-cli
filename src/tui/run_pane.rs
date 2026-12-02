//! A workflow run followed live: its jobs and their steps, refreshed while
//! it runs, with each job's log a key away.

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::widgets::TableState;

use super::app::{Action, RunAction};
use crate::gh::GhError;
use crate::gh::run::{Job, RunDetails, RunState, RunView};

/// The run pane's state.
#[derive(Debug)]
pub struct RunPane {
    /// The run shown.
    pub run_id: u64,
    /// The latest details, once loaded.
    pub details: Option<RunDetails>,
    /// Why the latest refresh failed, if it did.
    pub error: Option<String>,
    /// The selected job.
    pub jobs: TableState,
    /// Whether a refresh is in flight.
    pub loading: bool,
    /// Set when the run is seen finishing; the dashboard clears it.
    pub just_finished: Option<RunState>,
}

impl RunPane {
    /// A pane for `run_id`, waiting for its first load.
    pub fn new(run_id: u64) -> Self {
        Self {
            run_id,
            details: None,
            error: None,
            jobs: TableState::default().with_selected(0),
            loading: false,
            just_finished: None,
        }
    }

    /// The run's state, once known.
    pub fn state(&self) -> Option<RunState> {
        self.details.as_ref().map(|d| d.run.state())
    }

    /// Whether the pane should keep refreshing: before the first load and
    /// while the run is queued or running.
    pub fn is_live(&self) -> bool {
        self.state().is_none_or(RunState::is_active)
    }

    /// The selected job.
    pub fn selected_job(&self) -> Option<&Job> {
        let jobs = &self.details.as_ref()?.jobs;
        jobs.get(self.jobs.selected().unwrap_or(0))
    }

    /// Applies a refresh, noting when the run has just finished.
    pub fn finish(&mut self, result: Result<RunDetails, GhError>) {
        self.loading = false;
        match result {
            Ok(details) => {
                let was_active = self.state().is_some_and(RunState::is_active);
                let state = details.run.state();
                if was_active && !state.is_active() {
                    self.just_finished = Some(state);
                }
                let count = details.jobs.len();
                self.details = Some(details);
                self.error = None;
                let selected = self.jobs.selected().unwrap_or(0);
                self.jobs
                    .select((count > 0).then(|| selected.min(count - 1)));
            }
            Err(err) => self.error = Some(err.to_string()),
        }
    }

    /// Handles a key press.
    pub fn handle_key(&mut self, key: KeyEvent) -> Action {
        let id = self.run_id;
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => self.move_selection(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_selection(-1),
            KeyCode::Char('g') | KeyCode::Home => self.move_selection(isize::MIN),
            KeyCode::Char('G') | KeyCode::End => self.move_selection(isize::MAX),
            KeyCode::Enter | KeyCode::Char('l') => {
                return match self.selected_job() {
                    Some(job) if job.state().is_active() => Action::Notice(
                        "This job is still running; its log appears when it finishes",
                    ),
                    Some(job) => Action::Run(RunAction::JobLog(job.database_id), id),
                    None => Action::None,
                };
            }
            KeyCode::Char('L') => {
                return match self.state() {
                    Some(RunState::Failure) => {
                        Action::Run(RunAction::View(RunView::FailedLogs), id)
                    }
                    Some(state) if !state.is_active() => {
                        Action::Run(RunAction::View(RunView::FullLogs), id)
                    }
                    _ => Action::Notice(
                        "The whole log is ready when the run finishes; Enter shows a finished job's log",
                    ),
                };
            }
            KeyCode::Char('o') => return Action::Run(RunAction::View(RunView::Web), id),
            KeyCode::Char('e') => {
                if let Some(state) = self.state() {
                    return Action::Run(RunAction::Rerun(state), id);
                }
            }
            KeyCode::Char('x') if self.state().is_some_and(RunState::is_active) => {
                return Action::Run(RunAction::Cancel, id);
            }
            KeyCode::Char('r') => return Action::Run(RunAction::Watch, id),
            _ => {}
        }
        Action::None
    }

    fn move_selection(&mut self, delta: isize) {
        let count = self.details.as_ref().map_or(0, |d| d.jobs.len());
        if count == 0 {
            return;
        }
        let current = self.jobs.selected().unwrap_or(0);
        self.jobs
            .select(Some(current.saturating_add_signed(delta).min(count - 1)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn details(status: &str, conclusion: &str) -> RunDetails {
        let json = include_str!("../../tests/fixtures/run_jobs.json").replacen(
            '{',
            &format!(
                r#"{{"databaseId":1002,"number":7,"displayTitle":"Fix","workflowName":"CI","headBranch":"main","event":"push","status":"{status}","conclusion":"{conclusion}","createdAt":"2026-12-02T09:00:00Z","attempt":1,"url":"u","#
            ),
            1,
        );
        serde_json::from_str(&json).unwrap()
    }

    fn press(pane: &mut RunPane, code: KeyCode) -> Action {
        pane.handle_key(KeyEvent::from(code))
    }

    #[test]
    fn finishing_should_be_noticed_once() {
        let mut pane = RunPane::new(1002);
        pane.finish(Ok(details("in_progress", "")));
        assert_eq!(pane.just_finished, None);
        pane.finish(Ok(details("completed", "failure")));
        assert_eq!(pane.just_finished, Some(RunState::Failure));
        assert!(!pane.is_live());
    }

    #[test]
    fn enter_should_open_the_selected_jobs_log() {
        let mut pane = RunPane::new(1002);
        pane.finish(Ok(details("completed", "failure")));
        press(&mut pane, KeyCode::Char('j'));
        assert_eq!(
            press(&mut pane, KeyCode::Enter),
            Action::Run(RunAction::JobLog(2), 1002)
        );
    }

    #[test]
    fn whole_log_of_a_failed_run_should_be_the_failed_steps() {
        let mut pane = RunPane::new(1002);
        pane.finish(Ok(details("completed", "failure")));
        assert_eq!(
            press(&mut pane, KeyCode::Char('L')),
            Action::Run(RunAction::View(RunView::FailedLogs), 1002)
        );
    }

    #[test]
    fn whole_log_of_a_running_run_should_explain() {
        let mut pane = RunPane::new(1002);
        pane.finish(Ok(details("in_progress", "")));
        assert!(matches!(
            press(&mut pane, KeyCode::Char('L')),
            Action::Notice(_)
        ));
    }
}
