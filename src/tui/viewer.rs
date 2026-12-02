//! A full-screen, scrollable text viewer inside the dashboard, used instead
//! of a pager for diffs, logs, files, READMEs and `gh … view` output.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::text::Line;

use super::ansi;
use super::input::TextInput;

/// How many columns `h` / `l` scroll sideways when lines are not wrapped.
const SIDE_STEP: usize = 8;

/// Lines kept above a line the viewer jumps to (a match or a marked line).
const CONTEXT: usize = 5;

/// What the viewer shows.
#[derive(Debug)]
pub enum Content {
    /// Still being fetched.
    Loading,
    /// Fetching failed with this message.
    Failed(String),
    /// The text, one entry per line.
    Ready(Vec<Line<'static>>),
}

/// A viewer's state.
#[derive(Debug)]
pub struct Viewer {
    /// Shown in the border.
    pub title: String,
    /// The text, or why there is none yet.
    pub content: Content,
    /// The first visible line.
    pub top: usize,
    /// Columns scrolled sideways (only when not wrapping).
    pub left: usize,
    /// Whether long lines wrap.
    pub wrap: bool,
    /// A line to highlight: a search match, or the line a code result is on.
    pub mark: Option<usize>,
    /// The find prompt, while it is open.
    pub find: Option<TextInput>,
    /// The last text searched for.
    pub term: String,
    /// Rows visible, recorded while drawing.
    pub page: usize,
    /// Columns visible, recorded while drawing.
    pub width: usize,
    /// Identifies the load that will fill it; older loads are ignored.
    pub request: u64,
    pending_g: bool,
}

/// What the viewer asks the dashboard to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewerAction {
    /// Nothing.
    None,
    /// Close the viewer.
    Close,
    /// Tell the user something.
    Notice(String),
}

impl Viewer {
    /// An empty viewer waiting for load `request`.
    pub fn new(title: impl Into<String>, request: u64) -> Self {
        Self {
            title: title.into(),
            content: Content::Loading,
            top: 0,
            left: 0,
            wrap: true,
            mark: None,
            find: None,
            term: String::new(),
            page: 20,
            width: 80,
            request,
            pending_g: false,
        }
    }

    /// Fills the viewer, unless a newer load replaced `request`. `mark`
    /// (0-based) is highlighted and scrolled into view.
    pub fn finish(
        &mut self,
        request: u64,
        result: Result<Vec<Line<'static>>, String>,
        mark: Option<usize>,
    ) {
        if request != self.request {
            return;
        }
        self.content = match result {
            Ok(lines) if lines.is_empty() => Content::Ready(vec![Line::from("(empty)")]),
            Ok(lines) => Content::Ready(lines),
            Err(err) => Content::Failed(err),
        };
        if let Some(line) = mark {
            self.mark = Some(line);
            self.top = line.saturating_sub(CONTEXT);
        }
    }

    /// The lines, once loaded.
    pub fn lines(&self) -> &[Line<'static>] {
        match &self.content {
            Content::Ready(lines) => lines,
            Content::Loading | Content::Failed(_) => &[],
        }
    }

    /// The highest useful `top`: the one that shows the last line at the
    /// bottom of the screen (estimating wrapped lines by their width).
    pub fn max_top(&self) -> usize {
        let lines = self.lines();
        let width = self.width.max(1);
        let mut rows = 0;
        for (i, line) in lines.iter().enumerate().rev() {
            rows += if self.wrap {
                line.width().div_ceil(width).max(1)
            } else {
                1
            };
            if rows > self.page {
                return i + 1;
            }
        }
        0
    }

    /// Handles a key press.
    pub fn handle_key(&mut self, key: KeyEvent) -> ViewerAction {
        if let Some(find) = self.find.as_mut() {
            match key.code {
                KeyCode::Esc => self.find = None,
                KeyCode::Enter => {
                    self.term = find.text().to_owned();
                    self.find = None;
                    return self.search(true, false);
                }
                _ => {
                    find.handle_key(key);
                }
            }
            return ViewerAction::None;
        }
        let after_g = std::mem::take(&mut self.pending_g);
        let half = isize::try_from(self.page / 2).unwrap_or(10).max(1);
        let full = isize::try_from(self.page).unwrap_or(20).max(1);
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('d') => self.scroll(half),
                KeyCode::Char('u') => self.scroll(-half),
                KeyCode::Char('f') => self.scroll(full),
                KeyCode::Char('b') => self.scroll(-full),
                _ => {}
            }
            return ViewerAction::None;
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return ViewerAction::Close,
            KeyCode::Char('j') | KeyCode::Down | KeyCode::Enter => self.scroll(1),
            KeyCode::Char('k') | KeyCode::Up => self.scroll(-1),
            KeyCode::Char(' ') | KeyCode::PageDown => self.scroll(full),
            KeyCode::Char('b') | KeyCode::PageUp => self.scroll(-full),
            KeyCode::Char('g') if after_g => self.top = 0,
            KeyCode::Char('g') => self.pending_g = true,
            KeyCode::Home => self.top = 0,
            KeyCode::Char('G') | KeyCode::End => self.top = self.max_top(),
            KeyCode::Char('w') => {
                self.wrap = !self.wrap;
                self.left = 0;
                let state = if self.wrap { "on" } else { "off" };
                return ViewerAction::Notice(format!("Line wrap {state}"));
            }
            KeyCode::Char('h') | KeyCode::Left if !self.wrap => {
                self.left = self.left.saturating_sub(SIDE_STEP);
            }
            KeyCode::Char('l') | KeyCode::Right if !self.wrap => self.left += SIDE_STEP,
            KeyCode::Char('/') => self.find = Some(TextInput::default()),
            KeyCode::Char('n') => return self.search(false, false),
            KeyCode::Char('N') => return self.search(false, true),
            _ => {}
        }
        ViewerAction::None
    }

    fn scroll(&mut self, delta: isize) {
        self.top = self.top.saturating_add_signed(delta).min(self.max_top());
    }

    /// Finds the next (or previous) line containing [`Self::term`], ignoring
    /// case, starting after the current match and wrapping around.
    fn search(&mut self, from_top_of_screen: bool, backwards: bool) -> ViewerAction {
        if self.term.is_empty() {
            return ViewerAction::None;
        }
        let needle = self.term.to_lowercase();
        let lines = self.lines();
        let count = lines.len();
        if count == 0 {
            return ViewerAction::None;
        }
        let start = match (self.mark, from_top_of_screen) {
            (Some(mark), false) => mark,
            _ => self.top.wrapping_sub(1).min(count - 1),
        };
        let found = (1..=count)
            .map(|step| {
                if backwards {
                    (start + count - step % count) % count
                } else {
                    (start + step) % count
                }
            })
            .find(|&i| ansi::plain(&lines[i]).to_lowercase().contains(&needle));
        match found {
            Some(line) => {
                self.mark = Some(line);
                if line < self.top || line >= self.top + self.page {
                    self.top = line.saturating_sub(CONTEXT).min(self.max_top());
                }
                ViewerAction::None
            }
            None => ViewerAction::Notice(format!("Not found: {}", self.term)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn loaded(count: usize) -> Viewer {
        let mut viewer = Viewer::new("t", 1);
        let lines = (0..count)
            .map(|i| Line::from(format!("line {i}")))
            .collect();
        viewer.finish(1, Ok(lines), None);
        viewer.page = 10;
        viewer
    }

    fn press(viewer: &mut Viewer, code: KeyCode) -> ViewerAction {
        viewer.handle_key(KeyEvent::from(code))
    }

    #[test]
    fn capital_g_should_show_the_last_page() {
        let mut viewer = loaded(100);
        press(&mut viewer, KeyCode::Char('G'));
        assert_eq!(viewer.top, 90);
    }

    #[test]
    fn scrolling_should_stop_at_the_end() {
        let mut viewer = loaded(5);
        press(&mut viewer, KeyCode::Char('j'));
        assert_eq!(viewer.top, 0);
    }

    #[test]
    fn find_should_jump_to_the_match_and_n_to_the_next() {
        let mut viewer = loaded(100);
        press(&mut viewer, KeyCode::Char('/'));
        for c in "LINE 5".chars() {
            press(&mut viewer, KeyCode::Char(c));
        }
        press(&mut viewer, KeyCode::Enter);
        assert_eq!(viewer.mark, Some(5));
        press(&mut viewer, KeyCode::Char('n'));
        assert_eq!(viewer.mark, Some(50));
        press(&mut viewer, KeyCode::Char('N'));
        assert_eq!(viewer.mark, Some(5));
    }

    #[test]
    fn a_missing_term_should_say_so() {
        let mut viewer = loaded(3);
        viewer.term = "nope".into();
        assert_eq!(
            press(&mut viewer, KeyCode::Char('n')),
            ViewerAction::Notice("Not found: nope".into())
        );
    }

    #[test]
    fn stale_loads_should_be_ignored() {
        let mut viewer = Viewer::new("t", 2);
        viewer.finish(1, Ok(vec![Line::from("old")]), None);
        assert!(matches!(viewer.content, Content::Loading));
    }

    #[test]
    fn a_marked_line_should_be_scrolled_into_view() {
        let mut viewer = Viewer::new("t", 1);
        let lines = (0..50).map(|i| Line::from(i.to_string())).collect();
        viewer.finish(1, Ok(lines), Some(30));
        assert_eq!((viewer.top, viewer.mark), (25, Some(30)));
    }
}
