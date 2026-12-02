//! Popup dialogs drawn over the dashboard: yes/no questions, text fields,
//! a multi-line editor, pickers and the commit message box. A dialog only
//! collects an answer; what to do with it is decided by its purpose.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::app::Purpose;
use super::input::TextInput;

/// Pickers with more options than this can be filtered by typing.
const FILTER_FROM: usize = 8;

/// A multi-line text editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextArea {
    lines: Vec<String>,
    /// The cursor's line.
    row: usize,
    /// The cursor's column, in characters.
    col: usize,
}

impl Default for TextArea {
    fn default() -> Self {
        Self {
            lines: vec![String::new()],
            row: 0,
            col: 0,
        }
    }
}

impl TextArea {
    /// An editor holding `text`, with the cursor at its end.
    pub fn with_text(text: &str) -> Self {
        let lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
        let row = lines.len() - 1;
        let col = lines[row].chars().count();
        Self { lines, row, col }
    }

    /// The lines.
    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    /// The cursor as `(row, column)`.
    pub fn cursor(&self) -> (usize, usize) {
        (self.row, self.col)
    }

    /// The whole text, trimmed.
    pub fn text(&self) -> String {
        self.lines.join("\n").trim().to_owned()
    }

    /// Edits the text for `key`; returns whether the key was used.
    pub fn handle_key(&mut self, key: KeyEvent) -> bool {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return false;
        }
        let line_len = |s: &Self| s.lines[s.row].chars().count();
        match key.code {
            KeyCode::Char(c) => {
                let at = byte_index(&self.lines[self.row], self.col);
                self.lines[self.row].insert(at, c);
                self.col += 1;
            }
            KeyCode::Enter => {
                let at = byte_index(&self.lines[self.row], self.col);
                let rest = self.lines[self.row].split_off(at);
                self.row += 1;
                self.lines.insert(self.row, rest);
                self.col = 0;
            }
            KeyCode::Backspace if self.col > 0 => {
                self.col -= 1;
                let at = byte_index(&self.lines[self.row], self.col);
                self.lines[self.row].remove(at);
            }
            KeyCode::Backspace if self.row > 0 => {
                let line = self.lines.remove(self.row);
                self.row -= 1;
                self.col = line_len(self);
                self.lines[self.row].push_str(&line);
            }
            KeyCode::Delete if self.col < line_len(self) => {
                let at = byte_index(&self.lines[self.row], self.col);
                self.lines[self.row].remove(at);
            }
            KeyCode::Delete if self.row + 1 < self.lines.len() => {
                let next = self.lines.remove(self.row + 1);
                self.lines[self.row].push_str(&next);
            }
            KeyCode::Left if self.col > 0 => self.col -= 1,
            KeyCode::Left if self.row > 0 => {
                self.row -= 1;
                self.col = line_len(self);
            }
            KeyCode::Right if self.col < line_len(self) => self.col += 1,
            KeyCode::Right if self.row + 1 < self.lines.len() => {
                self.row += 1;
                self.col = 0;
            }
            KeyCode::Up if self.row > 0 => {
                self.row -= 1;
                self.col = self.col.min(line_len(self));
            }
            KeyCode::Down if self.row + 1 < self.lines.len() => {
                self.row += 1;
                self.col = self.col.min(line_len(self));
            }
            KeyCode::Home => self.col = 0,
            KeyCode::End => self.col = line_len(self),
            KeyCode::Backspace
            | KeyCode::Delete
            | KeyCode::Left
            | KeyCode::Right
            | KeyCode::Up
            | KeyCode::Down => {}
            _ => return false,
        }
        true
    }
}

fn byte_index(s: &str, chars: usize) -> usize {
    s.char_indices().nth(chars).map_or(s.len(), |(i, _)| i)
}

/// One choice in a picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// What is shown.
    pub label: String,
    /// A dimmer explanation after it (may be empty).
    pub detail: String,
}

impl Choice {
    /// A choice with an explanation.
    pub fn new(label: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            detail: detail.into(),
        }
    }
}

/// What kind of answer a dialog collects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// Yes or no. `danger` makes "no" the default and the box red.
    Confirm {
        /// The question, possibly several lines.
        message: String,
        /// Whether it can't be undone.
        danger: bool,
    },
    /// One line of text.
    Input {
        /// The text field.
        input: TextInput,
        /// A hint shown below it.
        hint: String,
        /// Whether an empty answer is refused.
        required: bool,
    },
    /// Several lines of text.
    Text {
        /// The editor.
        area: TextArea,
        /// Whether an empty answer is refused.
        required: bool,
    },
    /// One of several choices.
    Pick {
        /// Every choice.
        choices: Vec<Choice>,
        /// Indexes into `choices` that match the filter.
        shown: Vec<usize>,
        /// The selected position within `shown`.
        selected: usize,
        /// Typed text narrowing the choices (long lists only).
        filter: TextInput,
    },
    /// A commit message: a summary line and an optional description.
    Commit {
        /// The summary line.
        summary: TextInput,
        /// The description.
        body: TextArea,
        /// Whether the description has the keyboard.
        in_body: bool,
    },
}

/// A dialog's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// Yes.
    Yes,
    /// The text typed.
    Text(String),
    /// The index (into the original choices) of the choice picked.
    Choice(usize),
    /// A commit message.
    Commit {
        /// The summary line.
        summary: String,
        /// The description (may be empty).
        body: String,
    },
}

/// What a key did to a dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Still open.
    Open,
    /// Closed without an answer.
    Cancelled,
    /// Closed with an answer.
    Done(Answer),
}

/// A popup asking for something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dialog {
    /// The title in its border.
    pub title: String,
    /// What it asks for.
    pub kind: Kind,
    /// What the answer is for.
    pub purpose: Purpose,
    /// Why the last answer was refused, if it was.
    pub error: Option<String>,
}

impl Dialog {
    fn new(title: impl Into<String>, kind: Kind, purpose: Purpose) -> Self {
        Self {
            title: title.into(),
            kind,
            purpose,
            error: None,
        }
    }

    /// Asks a yes/no question that defaults to yes.
    pub fn confirm(title: impl Into<String>, message: impl Into<String>, purpose: Purpose) -> Self {
        let message = message.into();
        Self::new(
            title,
            Kind::Confirm {
                message,
                danger: false,
            },
            purpose,
        )
    }

    /// Asks about something that can't be undone; defaults to no.
    pub fn danger(title: impl Into<String>, message: impl Into<String>, purpose: Purpose) -> Self {
        let message = message.into();
        Self::new(
            title,
            Kind::Confirm {
                message,
                danger: true,
            },
            purpose,
        )
    }

    /// Asks for one line of text, starting with `initial`.
    pub fn input(
        title: impl Into<String>,
        initial: &str,
        hint: impl Into<String>,
        purpose: Purpose,
    ) -> Self {
        let mut input = TextInput::default();
        for c in initial.chars() {
            input.handle_key(KeyEvent::from(KeyCode::Char(c)));
        }
        Self::new(
            title,
            Kind::Input {
                input,
                hint: hint.into(),
                required: true,
            },
            purpose,
        )
    }

    /// Asks for several lines of text.
    pub fn text(title: impl Into<String>, required: bool, purpose: Purpose) -> Self {
        Self::new(
            title,
            Kind::Text {
                area: TextArea::default(),
                required,
            },
            purpose,
        )
    }

    /// Offers `choices`, starting on `selected`.
    pub fn pick(
        title: impl Into<String>,
        choices: Vec<Choice>,
        selected: usize,
        purpose: Purpose,
    ) -> Self {
        let shown: Vec<usize> = (0..choices.len()).collect();
        let selected = selected.min(shown.len().saturating_sub(1));
        Self::new(
            title,
            Kind::Pick {
                choices,
                shown,
                selected,
                filter: TextInput::default(),
            },
            purpose,
        )
    }

    /// Asks for a commit message, starting with `summary`.
    pub fn commit(title: impl Into<String>, summary: &str, purpose: Purpose) -> Self {
        let mut input = TextInput::default();
        for c in summary.chars() {
            input.handle_key(KeyEvent::from(KeyCode::Char(c)));
        }
        Self::new(
            title,
            Kind::Commit {
                summary: input,
                body: TextArea::default(),
                in_body: false,
            },
            purpose,
        )
    }

    /// Accepts an empty answer (for optional text).
    #[must_use]
    pub fn optional(mut self) -> Self {
        if let Kind::Input { required, .. } | Kind::Text { required, .. } = &mut self.kind {
            *required = false;
        }
        self
    }

    /// Whether the picker can be filtered by typing.
    pub fn filterable(&self) -> bool {
        matches!(&self.kind, Kind::Pick { choices, .. } if choices.len() > FILTER_FROM)
    }

    /// Handles a key press.
    pub fn handle_key(&mut self, key: KeyEvent) -> Outcome {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        if key.code == KeyCode::Esc {
            return Outcome::Cancelled;
        }
        let filterable = self.filterable();
        self.error = None;
        match &mut self.kind {
            Kind::Confirm { danger, .. } => match key.code {
                KeyCode::Char('y' | 'Y') => Outcome::Done(Answer::Yes),
                KeyCode::Enter if !*danger => Outcome::Done(Answer::Yes),
                KeyCode::Char('n' | 'N' | 'q') | KeyCode::Enter => Outcome::Cancelled,
                _ => Outcome::Open,
            },
            Kind::Input {
                input, required, ..
            } => {
                if key.code == KeyCode::Enter {
                    let text = input.text().trim().to_owned();
                    if text.is_empty() && *required {
                        self.error = Some("This can't be empty".to_owned());
                        return Outcome::Open;
                    }
                    return Outcome::Done(Answer::Text(text));
                }
                input.handle_key(key);
                Outcome::Open
            }
            Kind::Text { area, required } => {
                let submit =
                    (ctrl && key.code == KeyCode::Char('s')) || (alt && key.code == KeyCode::Enter);
                if submit {
                    let text = area.text();
                    if text.is_empty() && *required {
                        self.error = Some("This can't be empty".to_owned());
                        return Outcome::Open;
                    }
                    return Outcome::Done(Answer::Text(text));
                }
                area.handle_key(key);
                Outcome::Open
            }
            Kind::Pick {
                choices,
                shown,
                selected,
                filter,
            } => pick_key(key, filterable, choices, shown, selected, filter),
            Kind::Commit {
                summary,
                body,
                in_body,
            } => {
                let submit = (ctrl && key.code == KeyCode::Char('s'))
                    || (alt && key.code == KeyCode::Enter)
                    || (!*in_body && key.code == KeyCode::Enter);
                if submit {
                    let text = summary.text().trim().to_owned();
                    if text.is_empty() {
                        self.error = Some("The summary can't be empty".to_owned());
                        return Outcome::Open;
                    }
                    return Outcome::Done(Answer::Commit {
                        summary: text,
                        body: body.text(),
                    });
                }
                if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
                    *in_body = !*in_body;
                } else if *in_body {
                    body.handle_key(key);
                } else {
                    summary.handle_key(key);
                }
                Outcome::Open
            }
        }
    }
}

/// Handles a key in a picker.
fn pick_key(
    key: KeyEvent,
    filterable: bool,
    choices: &[Choice],
    shown: &mut Vec<usize>,
    selected: &mut usize,
    filter: &mut TextInput,
) -> Outcome {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let up = matches!(key.code, KeyCode::Up)
        || (ctrl && key.code == KeyCode::Char('p'))
        || (!filterable && key.code == KeyCode::Char('k'));
    let down = matches!(key.code, KeyCode::Down)
        || (ctrl && key.code == KeyCode::Char('n'))
        || (!filterable && key.code == KeyCode::Char('j'));
    if up {
        *selected = selected.saturating_sub(1);
    } else if down {
        *selected = (*selected + 1).min(shown.len().saturating_sub(1));
    } else if key.code == KeyCode::Enter {
        return shown
            .get(*selected)
            .map_or(Outcome::Open, |&i| Outcome::Done(Answer::Choice(i)));
    } else if !filterable && key.code == KeyCode::Char('q') {
        return Outcome::Cancelled;
    } else if filterable && filter.handle_key(key) {
        let needle = filter.text().to_lowercase();
        *shown = choices
            .iter()
            .enumerate()
            .filter(|(_, c)| c.label.to_lowercase().contains(&needle))
            .map(|(i, _)| i)
            .collect();
        *selected = 0;
    }
    Outcome::Open
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn press(dialog: &mut Dialog, code: KeyCode) -> Outcome {
        dialog.handle_key(KeyEvent::from(code))
    }

    fn type_text(dialog: &mut Dialog, text: &str) {
        for c in text.chars() {
            dialog.handle_key(KeyEvent::from(KeyCode::Char(c)));
        }
    }

    #[test]
    fn an_optional_input_should_accept_nothing() {
        let mut dialog = Dialog::input("t", "", "", Purpose::Init).optional();
        assert_eq!(
            press(&mut dialog, KeyCode::Enter),
            Outcome::Done(Answer::Text(String::new()))
        );
    }

    #[test]
    fn danger_should_default_to_no() {
        let mut dialog = Dialog::danger("Delete", "Sure?", Purpose::Init);
        assert_eq!(press(&mut dialog, KeyCode::Enter), Outcome::Cancelled);
        let mut dialog = Dialog::danger("Delete", "Sure?", Purpose::Init);
        assert_eq!(
            press(&mut dialog, KeyCode::Char('y')),
            Outcome::Done(Answer::Yes)
        );
    }

    #[test]
    fn required_input_should_refuse_empty_text() {
        let mut dialog = Dialog::input("Branch", "", "", Purpose::Init);
        assert_eq!(press(&mut dialog, KeyCode::Enter), Outcome::Open);
        assert!(dialog.error.is_some());
        type_text(&mut dialog, "feat/x");
        assert_eq!(
            press(&mut dialog, KeyCode::Enter),
            Outcome::Done(Answer::Text("feat/x".into()))
        );
    }

    #[test]
    fn text_area_should_keep_lines_and_submit_on_ctrl_s() {
        let mut dialog = Dialog::text("Comment", true, Purpose::Init);
        type_text(&mut dialog, "one");
        press(&mut dialog, KeyCode::Enter);
        type_text(&mut dialog, "two");
        let outcome = dialog.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        assert_eq!(outcome, Outcome::Done(Answer::Text("one\ntwo".into())));
    }

    #[test]
    fn backspace_at_line_start_should_join_lines() {
        let mut area = TextArea::default();
        for c in "ab".chars() {
            area.handle_key(KeyEvent::from(KeyCode::Char(c)));
        }
        area.handle_key(KeyEvent::from(KeyCode::Enter));
        area.handle_key(KeyEvent::from(KeyCode::Char('c')));
        area.handle_key(KeyEvent::from(KeyCode::Home));
        area.handle_key(KeyEvent::from(KeyCode::Backspace));
        assert_eq!((area.text(), area.cursor()), ("abc".into(), (0, 2)));
    }

    #[test]
    fn long_pickers_should_filter_and_return_the_original_index() {
        let choices = (0..10)
            .map(|i| Choice::new(format!("branch-{i}"), ""))
            .collect();
        let mut dialog = Dialog::pick("Branch", choices, 0, Purpose::Init);
        type_text(&mut dialog, "7");
        assert_eq!(
            press(&mut dialog, KeyCode::Enter),
            Outcome::Done(Answer::Choice(7))
        );
    }

    #[test]
    fn short_pickers_should_move_with_j_and_k() {
        let choices = vec![Choice::new("a", ""), Choice::new("b", "")];
        let mut dialog = Dialog::pick("Pick", choices, 0, Purpose::Init);
        press(&mut dialog, KeyCode::Char('j'));
        assert_eq!(
            press(&mut dialog, KeyCode::Enter),
            Outcome::Done(Answer::Choice(1))
        );
    }

    #[test]
    fn commit_box_should_take_summary_and_description() {
        let mut dialog = Dialog::commit("Commit", "", Purpose::Init);
        type_text(&mut dialog, "Fix it");
        press(&mut dialog, KeyCode::Tab);
        type_text(&mut dialog, "Details");
        press(&mut dialog, KeyCode::Enter);
        type_text(&mut dialog, "more");
        let outcome = dialog.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        assert_eq!(
            outcome,
            Outcome::Done(Answer::Commit {
                summary: "Fix it".into(),
                body: "Details\nmore".into()
            })
        );
    }
}
