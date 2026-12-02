//! Dashboard state and key handling, free of any terminal I/O.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::widgets::TableState;

use crate::gh::pr::{PrFilter, PullRequest};
use crate::gh::{GhError, Repo};

/// Something the event loop must do in response to a key press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Nothing beyond the state change already made.
    None,
    /// Reload the pull request list.
    Refresh,
    /// Check out the PR's branch.
    Checkout(u64),
    /// Show the PR with `gh pr view` in the terminal.
    View(u64),
    /// Open the PR in the browser.
    OpenInBrowser(u64),
    /// Start the interactive merge flow.
    Merge(u64),
    /// Choose another GitHub account.
    SwitchAccount,
}

/// Results delivered by background workers.
#[derive(Debug)]
pub enum Message {
    /// The repository was resolved (or not).
    Repo(Result<Repo, GhError>),
    /// A PR list finished loading.
    PullRequests {
        /// Matches [`App::start_loading`]'s return value; stale results are dropped.
        request: u64,
        /// The loaded PRs or the failure.
        result: Result<Vec<PullRequest>, GhError>,
    },
}

/// The tone of a status-bar message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
    /// Neutral information, such as the last command run.
    Info,
    /// Something succeeded.
    Success,
    /// Something failed.
    Error,
}

/// A message shown in the status bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// The tone of the message.
    pub kind: StatusKind,
    /// The text.
    pub text: String,
}

/// A layer drawn on top of the dashboard that captures input.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Overlay {
    /// No overlay.
    #[default]
    None,
    /// The key reference.
    Help,
}

/// All dashboard state.
#[derive(Debug, Default)]
pub struct App {
    /// The login of the GitHub account in use.
    pub account: Option<String>,
    /// `OWNER/REPO`, once known.
    pub repo: Option<String>,
    /// The active PR filter.
    pub filter: PrFilter,
    /// The PRs for the active filter.
    pub prs: Vec<PullRequest>,
    /// The table's selection and scroll position.
    pub table: TableState,
    /// Whether the detail pane is open.
    pub show_detail: bool,
    /// Which overlay, if any, covers the dashboard.
    pub overlay: Overlay,
    /// Whether a load is in flight.
    pub loading: bool,
    /// The latest status-bar message.
    pub status: Option<Status>,
    /// Set when the user asks to quit.
    pub should_quit: bool,
    request: u64,
}

impl App {
    /// The currently selected pull request.
    pub fn selected(&self) -> Option<&PullRequest> {
        self.table.selected().and_then(|i| self.prs.get(i))
    }

    /// Marks a new load as started and returns its request id.
    pub fn start_loading(&mut self) -> u64 {
        self.request += 1;
        self.loading = true;
        self.request
    }

    /// Sets the status-bar message.
    pub fn set_status(&mut self, kind: StatusKind, text: impl Into<String>) {
        self.status = Some(Status {
            kind,
            text: text.into(),
        });
    }

    /// Applies a result from a background worker.
    pub fn apply(&mut self, message: Message) {
        match message {
            Message::Repo(Ok(repo)) => self.repo = Some(repo.full_name),
            Message::Repo(Err(err)) => self.set_status(StatusKind::Error, err.to_string()),
            Message::PullRequests { request, .. } if request != self.request => {}
            Message::PullRequests { result, .. } => {
                self.loading = false;
                match result {
                    Ok(prs) => self.replace_prs(prs),
                    Err(err) => self.set_status(StatusKind::Error, err.to_string()),
                }
            }
        }
    }

    /// Updates state for `key` and returns any side effect to perform.
    pub fn handle_key(&mut self, key: KeyEvent) -> Action {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.should_quit = true;
            return Action::None;
        }
        if self.overlay == Overlay::Help {
            // Any key closes the help overlay.
            self.overlay = Overlay::None;
            return Action::None;
        }
        let selected = self.selected().map(|pr| pr.number);
        match key.code {
            KeyCode::Esc if self.show_detail => self.show_detail = false,
            KeyCode::Char('q') | KeyCode::Esc => self.should_quit = true,
            KeyCode::Char('?') => self.overlay = Overlay::Help,
            KeyCode::Down | KeyCode::Char('j') => self.move_selection(1),
            KeyCode::Up | KeyCode::Char('k') => self.move_selection(-1),
            KeyCode::Home | KeyCode::Char('g') => self.select_index(0),
            KeyCode::End | KeyCode::Char('G') => {
                self.select_index(self.prs.len().saturating_sub(1));
            }
            KeyCode::Enter => self.show_detail = !self.show_detail,
            KeyCode::Tab => return self.set_filter(self.filter.next()),
            KeyCode::Char(c @ '1'..='9') => {
                let index = usize::from(c as u8 - b'1');
                if let Some(&filter) = PrFilter::ALL.get(index) {
                    return self.set_filter(filter);
                }
            }
            KeyCode::Char('r') => return Action::Refresh,
            KeyCode::Char('a') => return Action::SwitchAccount,
            KeyCode::Char('c') => return selected.map_or(Action::None, Action::Checkout),
            KeyCode::Char('v') => return selected.map_or(Action::None, Action::View),
            KeyCode::Char('o') => return selected.map_or(Action::None, Action::OpenInBrowser),
            KeyCode::Char('m') => return selected.map_or(Action::None, Action::Merge),
            _ => {}
        }
        Action::None
    }

    fn set_filter(&mut self, filter: PrFilter) -> Action {
        if filter == self.filter {
            return Action::None;
        }
        self.filter = filter;
        self.prs.clear();
        self.table.select(None);
        Action::Refresh
    }

    /// Replaces the list, keeping the same PR selected when it still exists.
    fn replace_prs(&mut self, prs: Vec<PullRequest>) {
        let previous = self.selected().map(|pr| pr.number);
        self.prs = prs;
        let index = previous
            .and_then(|n| self.prs.iter().position(|pr| pr.number == n))
            .unwrap_or(0);
        self.select_index(index);
    }

    fn select_index(&mut self, index: usize) {
        let index = (!self.prs.is_empty()).then(|| index.min(self.prs.len() - 1));
        self.table.select(index);
    }

    fn move_selection(&mut self, delta: isize) {
        if self.prs.is_empty() {
            return;
        }
        let current = self.table.selected().unwrap_or(0);
        self.select_index(current.saturating_add_signed(delta));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn prs() -> Vec<PullRequest> {
        serde_json::from_str(include_str!("../../tests/fixtures/pr_list.json")).unwrap()
    }

    fn loaded_app() -> App {
        let mut app = App::default();
        let request = app.start_loading();
        app.apply(Message::PullRequests {
            request,
            result: Ok(prs()),
        });
        app
    }

    fn press(app: &mut App, code: KeyCode) -> Action {
        app.handle_key(KeyEvent::from(code))
    }

    #[test]
    fn loading_should_select_first_pr() {
        assert_eq!(loaded_app().selected().map(|pr| pr.number), Some(42));
    }

    #[test]
    fn stale_results_should_be_ignored() {
        let mut app = App::default();
        let stale = app.start_loading();
        app.start_loading();
        app.apply(Message::PullRequests {
            request: stale,
            result: Ok(prs()),
        });
        assert!(app.prs.is_empty());
    }

    #[test]
    fn moving_down_past_the_end_should_stay_on_last_pr() {
        let mut app = loaded_app();
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        assert_eq!(app.selected().map(|pr| pr.number), Some(41));
    }

    #[test]
    fn moving_up_from_the_top_should_stay_on_first_pr() {
        let mut app = loaded_app();
        press(&mut app, KeyCode::Up);
        assert_eq!(app.table.selected(), Some(0));
    }

    #[test]
    fn checkout_key_should_target_selected_pr() {
        let mut app = loaded_app();
        press(&mut app, KeyCode::Char('j'));
        assert_eq!(press(&mut app, KeyCode::Char('c')), Action::Checkout(41));
    }

    #[test]
    fn checkout_key_should_do_nothing_without_prs() {
        let mut app = App::default();
        assert_eq!(press(&mut app, KeyCode::Char('c')), Action::None);
    }

    #[test]
    fn tab_should_switch_filter_and_refresh() {
        let mut app = loaded_app();
        assert_eq!(press(&mut app, KeyCode::Tab), Action::Refresh);
        assert_eq!(app.filter, PrFilter::Mine);
    }

    #[test]
    fn selecting_the_active_filter_should_not_refresh() {
        let mut app = loaded_app();
        assert_eq!(press(&mut app, KeyCode::Char('1')), Action::None);
    }

    #[test]
    fn a_key_should_switch_account() {
        let mut app = loaded_app();
        assert_eq!(press(&mut app, KeyCode::Char('a')), Action::SwitchAccount);
    }

    #[test]
    fn escape_should_close_detail_before_quitting() {
        let mut app = loaded_app();
        app.show_detail = true;
        press(&mut app, KeyCode::Esc);
        assert!(!app.should_quit);
    }

    #[test]
    fn refresh_should_keep_the_selected_pr() {
        let mut app = loaded_app();
        press(&mut app, KeyCode::Down);
        let request = app.start_loading();
        let mut reordered = prs();
        reordered.reverse();
        app.apply(Message::PullRequests {
            request,
            result: Ok(reordered),
        });
        assert_eq!(app.selected().map(|pr| pr.number), Some(41));
    }
}
