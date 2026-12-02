//! The file browser: a repository's folders and files on GitHub, navigated
//! with Vim keys, without cloning it.

use ratatui::crossterm::event::{KeyCode, KeyEvent};

use super::app::ListView;
use crate::gh::GhError;
use crate::gh::contents::{self, Entry, EntryKind};

/// Browsing state for one repository.
#[derive(Debug)]
pub struct Browser {
    /// The repository, as `OWNER/NAME`.
    pub repo: String,
    /// The branch being browsed; `None` until the default branch is known.
    pub branch: Option<String>,
    /// The folder being shown (`""` for the root).
    pub path: String,
    /// The folder's entries.
    pub entries: ListView<Entry>,
    /// Whether the browser was opened on its own (`repo browse`), so closing
    /// it quits instead of returning to the dashboard.
    pub standalone: bool,
    /// The entry to select once the folder loads (the folder we came out of).
    focus: Option<String>,
}

/// What the browser asks the dashboard to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserAction {
    /// Nothing.
    None,
    /// Close the browser.
    Close,
    /// Load the current folder.
    Load,
    /// Show this file in a pager.
    View(String),
    /// Save this file into the current folder.
    Save(String),
    /// Open this path (a file or folder, `""` for the root) on GitHub.
    Open(String),
    /// Ask which branch to browse.
    SwitchBranch,
    /// Tell the user something (e.g. why an entry can't be opened).
    Notice(&'static str),
}

impl Browser {
    /// A browser at the root of `repo`'s `branch` (the default branch if `None`).
    pub fn new(repo: String, branch: Option<String>, standalone: bool) -> Self {
        Self {
            repo,
            branch,
            path: String::new(),
            entries: ListView::default(),
            standalone,
            focus: None,
        }
    }

    /// The selected entry.
    pub fn selected(&self) -> Option<&Entry> {
        self.entries.selected()
    }

    /// `owner/name / src / tui`, for the title.
    pub fn location(&self) -> String {
        std::iter::once(self.repo.as_str())
            .chain(self.path.split('/').filter(|part| !part.is_empty()))
            .collect::<Vec<_>>()
            .join(" / ")
    }

    /// Applies a finished folder load. Returns an error to show, if any.
    pub fn finish(
        &mut self,
        request: u64,
        branch: Option<String>,
        result: Result<Vec<Entry>, GhError>,
    ) -> Option<GhError> {
        if request != self.entries.request {
            return None;
        }
        if branch.is_some() {
            self.branch = branch;
        }
        let error = self.entries.finish(request, result, |e| e.path.clone());
        if let Some(focus) = self.focus.take()
            && let Some(index) = self.entries.items.iter().position(|e| e.path == focus)
        {
            self.entries.select_index(index);
        }
        error
    }

    /// Switches to `branch`, back at the root.
    pub fn set_branch(&mut self, branch: String) -> BrowserAction {
        self.branch = Some(branch);
        self.path.clear();
        self.focus = None;
        self.entries.clear();
        BrowserAction::Load
    }

    /// Moves the selection by `delta` rows.
    pub fn move_selection(&mut self, delta: isize) {
        self.entries.move_selection(delta);
    }

    /// Handles a key that is not a movement key.
    pub fn handle_key(&mut self, key: KeyEvent) -> BrowserAction {
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => BrowserAction::Close,
            KeyCode::Char('l') | KeyCode::Right | KeyCode::Enter => self.open_selected(),
            KeyCode::Char('h') | KeyCode::Left | KeyCode::Backspace => self.go_up(),
            KeyCode::Char('o') => {
                let path = self.selected().map_or(&self.path, |e| &e.path);
                BrowserAction::Open(path.clone())
            }
            KeyCode::Char('d') => match self.selected() {
                Some(entry) if entry.kind == EntryKind::File => {
                    BrowserAction::Save(entry.path.clone())
                }
                Some(_) => BrowserAction::Notice("Only files can be downloaded"),
                None => BrowserAction::None,
            },
            KeyCode::Char('b') => BrowserAction::SwitchBranch,
            KeyCode::Char('r') => {
                self.focus = self.selected().map(|e| e.path.clone());
                BrowserAction::Load
            }
            _ => BrowserAction::None,
        }
    }

    fn open_selected(&mut self) -> BrowserAction {
        let Some(entry) = self.selected() else {
            return BrowserAction::None;
        };
        match entry.kind {
            EntryKind::Dir => {
                self.path = entry.path.clone();
                self.focus = None;
                self.entries.clear();
                BrowserAction::Load
            }
            EntryKind::File | EntryKind::Symlink => BrowserAction::View(entry.path.clone()),
            EntryKind::Submodule => {
                BrowserAction::Notice("That's a submodule (another repository); press o to open it")
            }
        }
    }

    fn go_up(&mut self) -> BrowserAction {
        if self.path.is_empty() {
            return BrowserAction::None;
        }
        self.focus = Some(std::mem::take(&mut self.path));
        self.path = contents::parent(self.focus.as_deref().unwrap_or_default()).to_owned();
        self.entries.clear();
        BrowserAction::Load
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use ratatui::crossterm::event::KeyModifiers;

    fn press(browser: &mut Browser, code: KeyCode) -> BrowserAction {
        browser.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn entries() -> Vec<Entry> {
        let mut entries: Vec<Entry> =
            serde_json::from_str(include_str!("../../tests/fixtures/contents.json")).unwrap();
        contents::sort_entries(&mut entries);
        entries
    }

    /// A browser showing the fixture listing at `path`.
    fn loaded(path: &str) -> Browser {
        let mut browser = Browser::new("o/r".into(), None, false);
        browser.path = path.into();
        let request = browser.entries.start_loading();
        browser.finish(request, Some("main".into()), Ok(entries()));
        browser
    }

    #[test]
    fn finish_should_record_the_branch() {
        assert_eq!(loaded("").branch.as_deref(), Some("main"));
    }

    #[test]
    fn l_on_a_folder_should_enter_it() {
        let mut browser = loaded("");
        assert_eq!(press(&mut browser, KeyCode::Char('l')), BrowserAction::Load);
        assert_eq!(browser.path, ".github");
    }

    #[test]
    fn enter_on_a_file_should_view_it() {
        let mut browser = loaded("");
        browser.entries.select_index(3);
        assert_eq!(
            press(&mut browser, KeyCode::Enter),
            BrowserAction::View("Cargo.toml".into())
        );
    }

    #[test]
    fn h_at_root_should_do_nothing() {
        let mut browser = loaded("");
        assert_eq!(press(&mut browser, KeyCode::Char('h')), BrowserAction::None);
    }

    #[test]
    fn h_should_go_up_and_reselect_the_folder_left() {
        let mut browser = loaded("src");
        press(&mut browser, KeyCode::Char('h'));
        assert_eq!(browser.path, "");
        let request = browser.entries.start_loading();
        browser.finish(request, Some("main".into()), Ok(entries()));
        assert_eq!(browser.selected().map(|e| e.name.as_str()), Some("src"));
    }

    #[test]
    fn d_on_a_folder_should_explain() {
        let mut browser = loaded("");
        assert!(matches!(
            press(&mut browser, KeyCode::Char('d')),
            BrowserAction::Notice(_)
        ));
    }

    #[test]
    fn stale_listing_should_be_ignored() {
        let mut browser = loaded("");
        browser.entries.start_loading();
        browser.finish(1, Some("dev".into()), Ok(Vec::new()));
        assert_eq!(browser.branch.as_deref(), Some("main"));
    }

    #[test]
    fn location_should_join_repo_and_path() {
        assert_eq!(loaded("src/tui").location(), "o/r / src / tui");
    }
}
