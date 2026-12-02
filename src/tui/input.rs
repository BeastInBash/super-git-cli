//! A single-line text field with a cursor, edited with the usual
//! readline keys.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// The text and cursor of a one-line input.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextInput {
    text: String,
    /// The cursor, in characters from the start.
    cursor: usize,
}

impl TextInput {
    /// A field holding `text`, with the cursor at its end.
    pub fn with_text(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            cursor: text.chars().count(),
        }
    }

    /// The current text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The cursor's position, in characters.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Edits the text for `key`. Returns whether the text changed; keys it
    /// does not use (Enter, Esc, Tab, …) return `false` and change nothing.
    pub fn handle_key(&mut self, key: KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Char('u') if ctrl => {
                let at = self.byte_index(self.cursor);
                self.text.drain(..at);
                self.cursor = 0;
                true
            }
            KeyCode::Char('w') if ctrl => self.delete_word(),
            KeyCode::Backspace if ctrl || alt => self.delete_word(),
            KeyCode::Char('a') if ctrl => {
                self.cursor = 0;
                false
            }
            KeyCode::Char('e') if ctrl => {
                self.cursor = self.len();
                false
            }
            KeyCode::Char(c) if !ctrl => {
                let at = self.byte_index(self.cursor);
                self.text.insert(at, c);
                self.cursor += 1;
                true
            }
            KeyCode::Backspace if self.cursor > 0 => {
                self.cursor -= 1;
                let at = self.byte_index(self.cursor);
                self.text.remove(at);
                true
            }
            KeyCode::Delete if self.cursor < self.len() => {
                let at = self.byte_index(self.cursor);
                self.text.remove(at);
                true
            }
            KeyCode::Left => {
                self.cursor = self.cursor.saturating_sub(1);
                false
            }
            KeyCode::Right => {
                self.cursor = (self.cursor + 1).min(self.len());
                false
            }
            KeyCode::Home => {
                self.cursor = 0;
                false
            }
            KeyCode::End => {
                self.cursor = self.len();
                false
            }
            _ => false,
        }
    }

    /// Deletes the word before the cursor (and the spaces after it).
    fn delete_word(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }
        let chars: Vec<char> = self.text.chars().collect();
        let mut start = self.cursor;
        while start > 0 && chars[start - 1].is_whitespace() {
            start -= 1;
        }
        while start > 0 && !chars[start - 1].is_whitespace() {
            start -= 1;
        }
        let (from, to) = (self.byte_index(start), self.byte_index(self.cursor));
        self.text.drain(from..to);
        self.cursor = start;
        true
    }

    fn len(&self) -> usize {
        self.text.chars().count()
    }

    fn byte_index(&self, chars: usize) -> usize {
        self.text
            .char_indices()
            .nth(chars)
            .map_or(self.text.len(), |(i, _)| i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn typed(text: &str) -> TextInput {
        let mut input = TextInput::default();
        for c in text.chars() {
            input.handle_key(KeyEvent::from(KeyCode::Char(c)));
        }
        input
    }

    #[test]
    fn typing_should_insert_at_the_cursor() {
        let mut input = typed("ac");
        input.handle_key(KeyEvent::from(KeyCode::Left));
        input.handle_key(KeyEvent::from(KeyCode::Char('b')));
        assert_eq!(input.text(), "abc");
    }

    #[test]
    fn backspace_should_handle_multibyte_characters() {
        let mut input = typed("héé");
        input.handle_key(KeyEvent::from(KeyCode::Backspace));
        assert_eq!(input.text(), "hé");
    }

    #[test]
    fn ctrl_w_should_delete_the_previous_word() {
        let mut input = typed("fix the bug ");
        input.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL));
        assert_eq!((input.text(), input.cursor()), ("fix the ", 8));
    }

    #[test]
    fn enter_should_not_change_the_text() {
        let mut input = typed("x");
        assert!(!input.handle_key(KeyEvent::from(KeyCode::Enter)));
    }
}
