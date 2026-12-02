//! Searching GitHub inside the dashboard: a search bar whose results update
//! as you type (after a short pause), and keys to act on a result.

use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::app::ListView;
use super::input::TextInput;
use crate::gh::GhError;
use crate::gh::repo::SearchResult;
use crate::gh::search::{CodeHit, IssueHit};

/// How long typing must pause before a search starts.
pub const DEBOUNCE: Duration = Duration::from_millis(350);

/// Shorter queries are not searched (GitHub's results would be noise).
const MIN_QUERY_CHARS: usize = 2;

/// What to search for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Kind {
    /// Repositories.
    #[default]
    Repos,
    /// Issues and pull requests.
    Issues,
    /// Code.
    Code,
}

impl Kind {
    /// Every kind, in tab order.
    pub const ALL: [Self; 3] = [Self::Repos, Self::Issues, Self::Code];

    /// The tab label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Repos => "Repositories",
            Self::Issues => "Issues & PRs",
            Self::Code => "Code",
        }
    }

    /// An example query, shown while the search bar is empty.
    pub fn placeholder(self) -> &'static str {
        match self {
            Self::Repos => "e.g. ratatui   or   language:rust stars:>500 tui",
            Self::Issues => "e.g. crash on start   or   is:open label:bug author:octocat",
            Self::Code => "e.g. fn main   or   path:src/ NewCmd",
        }
    }

    fn step(self, offset: isize) -> Self {
        let index = Self::ALL.iter().position(|&k| k == self).unwrap_or(0);
        let count = Self::ALL.len().cast_signed();
        Self::ALL[(index.cast_signed() + offset)
            .rem_euclid(count)
            .cast_unsigned()]
    }
}

/// Which part of the search screen has the keyboard.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Focus {
    /// The search bar.
    #[default]
    Input,
    /// The results list.
    Results,
}

/// A search to run in the background.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    /// What to search for.
    pub kind: Kind,
    /// The words typed.
    pub text: String,
    /// Only in this repository, if set.
    pub repo: Option<String>,
    /// The results list's request id.
    pub request: u64,
}

/// Search results delivered by a background search.
#[derive(Debug)]
pub enum Results {
    /// Repositories found.
    Repos(Result<Vec<SearchResult>, GhError>),
    /// Issues and pull requests found.
    Issues(Result<Vec<IssueHit>, GhError>),
    /// Code found.
    Code(Result<Vec<CodeHit>, GhError>),
}

/// Something to do with a search result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HitAction {
    /// Show a repository's README.
    Readme(String),
    /// Open the file browser on a repository, at a folder.
    Browse {
        /// `OWNER/NAME`.
        repo: String,
        /// The folder (`""` for the root).
        path: String,
    },
    /// Clone a repository into the current folder.
    Clone(String),
    /// Star a repository.
    Star(String),
    /// Open a repository in the browser.
    OpenRepo(String),
    /// Show an issue or pull request with its comments.
    ViewIssue(IssueHit),
    /// Open an issue or pull request in the browser.
    OpenIssue(IssueHit),
    /// Show the file a code result is in, at the match.
    ViewCode(CodeHit),
    /// Open a code result on GitHub.
    OpenCode(CodeHit),
}

/// What the search screen asks the dashboard to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchAction {
    /// Nothing.
    None,
    /// Hide the search screen.
    Close,
    /// Act on a result.
    Hit(HitAction),
}

/// The search screen's state. It is kept when hidden, so `/` comes back to
/// the last search.
#[derive(Debug, Default)]
pub struct Search {
    /// Whether it is showing.
    pub open: bool,
    /// What is searched for.
    pub kind: Kind,
    /// The search bar.
    pub input: TextInput,
    /// Which part has the keyboard.
    pub focus: Focus,
    /// The repository the dashboard is in, if any.
    pub here: Option<String>,
    /// Whether to search only [`Self::here`] (for issues and code).
    pub only_here: bool,
    /// Repository results.
    pub repos: ListView<SearchResult>,
    /// Issue and pull request results.
    pub issues: ListView<IssueHit>,
    /// Code results.
    pub code: ListView<CodeHit>,
    /// Why the last search failed, if it did.
    pub error: Option<String>,
    /// When to search, after the query or kind changed.
    due_at: Option<Instant>,
    /// The last query sent for each kind, to skip repeating it.
    searched: [Option<(String, Option<String>)>; 3],
    pending_g: bool,
}

impl Search {
    /// Shows the search screen with the cursor in the search bar.
    pub fn show(&mut self, here: Option<String>) {
        if self.here.is_none() && here.is_some() {
            // Inside a repository, issues and code are searched there first.
            self.only_here = true;
        }
        self.here = here;
        self.open = true;
        self.focus = Focus::Input;
    }

    /// The repository searches are limited to, if any.
    pub fn scope(&self) -> Option<&str> {
        if self.kind == Kind::Repos || !self.only_here {
            None
        } else {
            self.here.as_deref()
        }
    }

    /// How many results the current kind has.
    pub fn result_count(&self) -> usize {
        match self.kind {
            Kind::Repos => self.repos.items.len(),
            Kind::Issues => self.issues.items.len(),
            Kind::Code => self.code.items.len(),
        }
    }

    /// Whether the current kind's search is in flight or about to start.
    pub fn loading(&self) -> bool {
        self.due_at.is_some()
            || match self.kind {
                Kind::Repos => self.repos.loading,
                Kind::Issues => self.issues.loading,
                Kind::Code => self.code.loading,
            }
    }

    /// Returns the search to run once typing has paused for [`DEBOUNCE`].
    pub fn due(&mut self, now: Instant) -> Option<Query> {
        if now < self.due_at? {
            return None;
        }
        self.due_at = None;
        let text = self.input.text().trim().to_owned();
        let repo = self.scope().map(str::to_owned);
        let slot = self.kind as usize;
        if text.chars().count() < MIN_QUERY_CHARS {
            self.searched[slot] = None;
            self.list_clear();
            return None;
        }
        let key = Some((text.clone(), repo.clone()));
        if self.searched[slot] == key {
            return None;
        }
        self.searched[slot] = key;
        self.error = None;
        // Old results go at once, so nothing is done to a stale one.
        self.list_clear();
        let request = match self.kind {
            Kind::Repos => self.repos.start_loading(),
            Kind::Issues => self.issues.start_loading(),
            Kind::Code => self.code.start_loading(),
        };
        Some(Query {
            kind: self.kind,
            text,
            repo,
            request,
        })
    }

    /// Applies finished results, unless a newer search replaced them.
    pub fn finish(&mut self, request: u64, results: Results) {
        let error = match results {
            Results::Repos(result) => self.repos.finish(request, result, |r| r.full_name.clone()),
            Results::Issues(result) => self.issues.finish(request, result, |i| {
                (i.repository.name_with_owner.clone(), i.number)
            }),
            Results::Code(result) => self.code.finish(request, result, |c| c.url.clone()),
        };
        if let Some(err) = error {
            self.error = Some(err.to_string());
        }
    }

    /// Handles a key press.
    pub fn handle_key(&mut self, key: KeyEvent) -> SearchAction {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Tab => return self.set_kind(self.kind.step(1)),
            KeyCode::BackTab => return self.set_kind(self.kind.step(-1)),
            KeyCode::Char('t') if ctrl => {
                if self.here.is_some() && self.kind != Kind::Repos {
                    self.only_here = !self.only_here;
                    self.due_at = Some(Instant::now());
                }
                return SearchAction::None;
            }
            _ => {}
        }
        match self.focus {
            Focus::Input => self.input_key(key),
            Focus::Results => self.results_key(key, ctrl),
        }
    }

    fn input_key(&mut self, key: KeyEvent) -> SearchAction {
        match key.code {
            KeyCode::Esc => return SearchAction::Close,
            KeyCode::Enter | KeyCode::Down => {
                // Enter searches at once instead of waiting for the pause.
                if self.due_at.is_some() {
                    self.due_at = Some(Instant::now());
                }
                self.focus = Focus::Results;
            }
            _ => {
                if self.input.handle_key(key) {
                    self.due_at = Some(Instant::now() + DEBOUNCE);
                }
            }
        }
        SearchAction::None
    }

    fn results_key(&mut self, key: KeyEvent, ctrl: bool) -> SearchAction {
        let after_g = std::mem::take(&mut self.pending_g);
        if ctrl {
            match key.code {
                KeyCode::Char('d') => self.move_selection(10),
                KeyCode::Char('u') => self.move_selection(-10),
                _ => {}
            }
            return SearchAction::None;
        }
        match key.code {
            KeyCode::Char('q') => return SearchAction::Close,
            KeyCode::Esc | KeyCode::Char('/' | 'i') => self.focus = Focus::Input,
            KeyCode::Up | KeyCode::Char('k') if self.selected_index() == Some(0) => {
                self.focus = Focus::Input;
            }
            KeyCode::Char('j') | KeyCode::Down => self.move_selection(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_selection(-1),
            KeyCode::Char('g') if after_g => self.move_selection(isize::MIN),
            KeyCode::Char('g') => self.pending_g = true,
            KeyCode::Char('G') | KeyCode::End => self.move_selection(isize::MAX),
            KeyCode::Enter => return self.hit_key('v'),
            KeyCode::Char(c) => return self.hit_key(c),
            _ => {}
        }
        SearchAction::None
    }

    fn hit_key(&self, key: char) -> SearchAction {
        let action = match self.kind {
            Kind::Repos => self.repos.selected().and_then(|hit| {
                let name = hit.full_name.clone();
                Some(match key {
                    'v' => HitAction::Readme(name),
                    'f' => HitAction::Browse {
                        repo: name,
                        path: String::new(),
                    },
                    'c' => HitAction::Clone(name),
                    's' => HitAction::Star(name),
                    'o' => HitAction::OpenRepo(name),
                    _ => return None,
                })
            }),
            Kind::Issues => self.issues.selected().and_then(|hit| match key {
                'v' => Some(HitAction::ViewIssue(hit.clone())),
                'o' => Some(HitAction::OpenIssue(hit.clone())),
                _ => None,
            }),
            Kind::Code => self.code.selected().and_then(|hit| match key {
                'v' => Some(HitAction::ViewCode(hit.clone())),
                'f' => Some(HitAction::Browse {
                    repo: hit.repository.name_with_owner.clone(),
                    path: crate::gh::contents::parent(&hit.path).to_owned(),
                }),
                'o' => Some(HitAction::OpenCode(hit.clone())),
                _ => None,
            }),
        };
        action.map_or(SearchAction::None, SearchAction::Hit)
    }

    fn set_kind(&mut self, kind: Kind) -> SearchAction {
        self.kind = kind;
        // Search the new kind for the same words right away.
        self.due_at = Some(Instant::now());
        if self.result_count() == 0 {
            self.focus = Focus::Input;
        }
        SearchAction::None
    }

    fn selected_index(&self) -> Option<usize> {
        match self.kind {
            Kind::Repos => self.repos.table.selected(),
            Kind::Issues => self.issues.table.selected(),
            Kind::Code => self.code.table.selected(),
        }
    }

    fn move_selection(&mut self, delta: isize) {
        match self.kind {
            Kind::Repos => self.repos.move_selection(delta),
            Kind::Issues => self.issues.move_selection(delta),
            Kind::Code => self.code.move_selection(delta),
        }
    }

    fn list_clear(&mut self) {
        match self.kind {
            Kind::Repos => self.repos.clear(),
            Kind::Issues => self.issues.clear(),
            Kind::Code => self.code.clear(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn typed(text: &str) -> Search {
        let mut search = Search::default();
        search.show(Some("o/r".into()));
        for c in text.chars() {
            search.handle_key(KeyEvent::from(KeyCode::Char(c)));
        }
        search
    }

    #[test]
    fn typing_should_wait_for_a_pause() {
        let mut search = typed("tui");
        assert_eq!(search.due(Instant::now()), None);
        let later = Instant::now() + DEBOUNCE;
        assert_eq!(search.due(later).map(|q| q.text), Some("tui".into()));
    }

    #[test]
    fn the_same_query_should_not_run_twice() {
        let mut search = typed("tui");
        let later = Instant::now() + DEBOUNCE;
        search.due(later);
        search.handle_key(KeyEvent::from(KeyCode::Char('x')));
        search.handle_key(KeyEvent::from(KeyCode::Backspace));
        assert_eq!(search.due(later + DEBOUNCE), None);
    }

    #[test]
    fn a_new_query_should_clear_old_results() {
        let mut search = typed("tui");
        let query = search.due(Instant::now() + DEBOUNCE).unwrap();
        let hits = serde_json::from_str(
            r#"[{"fullName":"a/b","description":"","language":"","stargazersCount":1,"url":"u"}]"#,
        )
        .unwrap();
        search.finish(query.request, Results::Repos(Ok(hits)));
        search.handle_key(KeyEvent::from(KeyCode::Char('s')));
        search.due(Instant::now() + DEBOUNCE);
        assert_eq!((search.result_count(), search.loading()), (0, true));
    }

    #[test]
    fn one_character_should_not_search() {
        let mut search = typed("t");
        assert_eq!(search.due(Instant::now() + DEBOUNCE), None);
    }

    #[test]
    fn issues_inside_a_repo_should_search_there_first() {
        let mut search = typed("crash");
        search.handle_key(KeyEvent::from(KeyCode::Tab));
        let query = search.due(Instant::now()).unwrap();
        assert_eq!(
            (query.kind, query.repo.as_deref()),
            (Kind::Issues, Some("o/r"))
        );
    }

    #[test]
    fn ctrl_t_should_widen_to_all_of_github() {
        let mut search = typed("crash");
        search.handle_key(KeyEvent::from(KeyCode::Tab));
        search.handle_key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL));
        assert_eq!(search.due(Instant::now()).unwrap().repo, None);
    }

    #[test]
    fn esc_in_the_search_bar_should_close() {
        let mut search = typed("x");
        assert_eq!(
            search.handle_key(KeyEvent::from(KeyCode::Esc)),
            SearchAction::Close
        );
    }

    #[test]
    fn f_on_a_repo_result_should_browse_it() {
        let mut search = typed("tui");
        let query = search.due(Instant::now() + DEBOUNCE).unwrap();
        let hits = serde_json::from_str(
            r#"[{"fullName":"a/b","description":"","language":"","stargazersCount":1,"url":"u"}]"#,
        )
        .unwrap();
        search.finish(query.request, Results::Repos(Ok(hits)));
        search.handle_key(KeyEvent::from(KeyCode::Enter));
        assert_eq!(
            search.handle_key(KeyEvent::from(KeyCode::Char('f'))),
            SearchAction::Hit(HitAction::Browse {
                repo: "a/b".into(),
                path: String::new()
            })
        );
    }
}
