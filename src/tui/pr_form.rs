//! The new pull request screen: base branch, title, description,
//! reviewers and draft, with the commits and files it will contain.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::text::Line;

use super::dialog::TextArea;
use super::input::TextInput;
use crate::gh::pr::{NewPullRequest, split_list};

/// The form's fields, in Tab order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Field {
    /// The branch to merge into.
    Base,
    /// The title.
    #[default]
    Title,
    /// The description.
    Body,
    /// Reviewers, comma-separated.
    Reviewers,
    /// Draft or ready for review.
    Draft,
}

impl Field {
    const ALL: [Self; 5] = [
        Self::Base,
        Self::Title,
        Self::Body,
        Self::Reviewers,
        Self::Draft,
    ];

    fn step(self, offset: isize) -> Self {
        let index = Self::ALL.iter().position(|&f| f == self).unwrap_or(0);
        let count = Self::ALL.len().cast_signed();
        Self::ALL[(index.cast_signed() + offset)
            .rem_euclid(count)
            .cast_unsigned()]
    }
}

/// One commit going into the pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrCommit {
    /// The first line of its message.
    pub subject: String,
    /// The rest of its message.
    pub body: String,
}

/// What the form learned about `head` compared with `base`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comparison {
    /// The commits on `head` that `base` doesn't have, oldest first.
    pub commits: Vec<PrCommit>,
    /// The commits and changed files, ready to show.
    pub preview: Vec<Line<'static>>,
}

/// What a key in the form asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormAction {
    /// Nothing more.
    None,
    /// Close the form.
    Close,
    /// Pick the base branch.
    PickBase,
    /// Create the pull request.
    Create,
}

/// The new pull request form.
#[derive(Debug)]
pub struct PrForm {
    /// The branch with the changes.
    pub head: String,
    /// The branch to merge into.
    pub base: String,
    /// The branches on GitHub (`origin`), to pick the base from.
    pub branches: Vec<String>,
    /// Whether `head` has commits GitHub doesn't have yet (pushed first).
    pub needs_push: bool,
    /// The title.
    pub title: TextInput,
    /// The description.
    pub body: TextArea,
    /// Reviewers, comma-separated.
    pub reviewers: TextInput,
    /// Open as a draft.
    pub draft: bool,
    /// The focused field.
    pub focus: Field,
    /// The comparison with `base`, or why it failed; `None` while loading.
    pub comparison: Option<Result<Comparison, String>>,
    /// Why creating failed, or what's missing.
    pub error: Option<String>,
    /// Whether the pull request is being created.
    pub creating: bool,
    /// The last suggested title and description: while they're unchanged,
    /// a new comparison may replace them.
    suggested: (String, String),
}

impl PrForm {
    /// A form for merging `head` into `base`.
    pub fn new(head: String, base: String, needs_push: bool) -> Self {
        Self {
            head,
            base,
            branches: Vec::new(),
            needs_push,
            title: TextInput::default(),
            body: TextArea::default(),
            reviewers: TextInput::default(),
            draft: false,
            focus: Field::Title,
            comparison: None,
            error: None,
            creating: false,
            suggested: (String::new(), String::new()),
        }
    }

    /// Applies a loaded comparison, filling in the title and description
    /// from the commits unless they were typed already.
    pub fn compared(&mut self, base: &str, result: Result<Comparison, String>) {
        if base != self.base {
            return;
        }
        let untouched =
            self.title.text() == self.suggested.0 && self.body.text() == self.suggested.1;
        if let Ok(comparison) = &result
            && untouched
        {
            let (title, body) = suggest(&self.head, &comparison.commits);
            self.title = TextInput::with_text(&title);
            self.body = TextArea::with_text(&body);
            self.suggested = (title, body);
        }
        self.comparison = Some(result);
    }

    /// Changes the base branch; the comparison must be loaded again.
    pub fn set_base(&mut self, base: String) {
        if base != self.base {
            self.base = base;
            self.comparison = None;
        }
    }

    /// The pull request to create, or why it can't be yet.
    pub fn request(&self) -> Result<NewPullRequest, &'static str> {
        let title = self.title.text().trim();
        if title.is_empty() {
            return Err("The title can't be empty");
        }
        if matches!(&self.comparison, Some(Ok(c)) if c.commits.is_empty()) {
            return Err("There's nothing to merge: no commits that the base doesn't have");
        }
        Ok(NewPullRequest {
            base: self.base.clone(),
            head: Some(self.head.clone()),
            title: title.to_owned(),
            body: self.body.text().trim_end().to_owned(),
            draft: self.draft,
            reviewers: split_list(self.reviewers.text()),
            labels: Vec::new(),
        })
    }

    /// Handles a key press.
    pub fn handle_key(&mut self, key: KeyEvent) -> FormAction {
        if self.creating {
            return FormAction::None;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        if key.code == KeyCode::Esc {
            return FormAction::Close;
        }
        if (ctrl && key.code == KeyCode::Char('s')) || (alt && key.code == KeyCode::Enter) {
            return match self.request() {
                Ok(_) => FormAction::Create,
                Err(err) => {
                    self.error = Some(err.to_owned());
                    FormAction::None
                }
            };
        }
        self.error = None;
        match key.code {
            KeyCode::Tab => self.focus = self.focus.step(1),
            KeyCode::BackTab => self.focus = self.focus.step(-1),
            _ => return self.field_key(key),
        }
        FormAction::None
    }

    fn field_key(&mut self, key: KeyEvent) -> FormAction {
        let enter = key.code == KeyCode::Enter;
        match self.focus {
            Field::Base if enter || key.code == KeyCode::Char(' ') => return FormAction::PickBase,
            Field::Draft if enter || key.code == KeyCode::Char(' ') => self.draft = !self.draft,
            Field::Title | Field::Reviewers if enter => self.focus = self.focus.step(1),
            Field::Title => {
                self.title.handle_key(key);
            }
            Field::Body => {
                self.body.handle_key(key);
            }
            Field::Reviewers => {
                self.reviewers.handle_key(key);
            }
            Field::Base | Field::Draft => {}
        }
        FormAction::None
    }
}

/// A title and description from the commits: one commit gives its own
/// message; several give the branch name and a list of their subjects.
pub fn suggest(head: &str, commits: &[PrCommit]) -> (String, String) {
    match commits {
        [] => (title_from_branch(head), String::new()),
        [only] => (only.subject.clone(), only.body.trim().to_owned()),
        many => {
            let list = many
                .iter()
                .map(|c| format!("- {}", c.subject))
                .collect::<Vec<_>>()
                .join("\n");
            (title_from_branch(head), list)
        }
    }
}

/// `feat/add-login_page` → `Add login page`.
fn title_from_branch(head: &str) -> String {
    let name = head.rsplit('/').next().unwrap_or(head);
    let words = name.replace(['-', '_'], " ");
    let mut chars = words.trim().chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn commit(subject: &str, body: &str) -> PrCommit {
        PrCommit {
            subject: subject.into(),
            body: body.into(),
        }
    }

    fn press(form: &mut PrForm, code: KeyCode) -> FormAction {
        form.handle_key(KeyEvent::from(code))
    }

    fn loaded(commits: Vec<PrCommit>) -> PrForm {
        let mut form = PrForm::new("feat/add-login".into(), "main".into(), false);
        form.compared(
            "main",
            Ok(Comparison {
                commits,
                preview: Vec::new(),
            }),
        );
        form
    }

    #[test]
    fn one_commit_should_give_its_message() {
        let form = loaded(vec![commit("Add login", "With OAuth.\n")]);
        assert_eq!(form.title.text(), "Add login");
        assert_eq!(form.body.text(), "With OAuth.");
    }

    #[test]
    fn several_commits_should_be_listed_under_the_branch_name() {
        let form = loaded(vec![commit("One", ""), commit("Two", "")]);
        assert_eq!(form.title.text(), "Add login");
        assert_eq!(form.body.text(), "- One\n- Two");
    }

    #[test]
    fn typed_text_should_survive_a_late_comparison() {
        let mut form = PrForm::new("x".into(), "main".into(), false);
        press(&mut form, KeyCode::Char('A'));
        form.compared(
            "main",
            Ok(Comparison {
                commits: vec![commit("Other", "")],
                preview: Vec::new(),
            }),
        );
        assert_eq!(form.title.text(), "A");
    }

    #[test]
    fn ctrl_s_should_create_with_every_field() {
        let mut form = loaded(vec![commit("Add login", "")]);
        form.focus = Field::Reviewers;
        for c in "alice, bob".chars() {
            press(&mut form, KeyCode::Char(c));
        }
        form.focus = Field::Draft;
        press(&mut form, KeyCode::Char(' '));
        let ctrl_s = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
        assert_eq!(form.handle_key(ctrl_s), FormAction::Create);
        let pr = form.request().unwrap();
        assert_eq!(pr.head.as_deref(), Some("feat/add-login"));
        assert_eq!(pr.reviewers, ["alice", "bob"]);
        assert!(pr.draft);
    }

    #[test]
    fn nothing_to_merge_should_be_refused() {
        let mut form = loaded(Vec::new());
        let ctrl_s = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
        assert_eq!(form.handle_key(ctrl_s), FormAction::None);
        assert!(form.error.is_some());
    }

    #[test]
    fn tab_should_cycle_and_enter_on_base_should_pick() {
        let mut form = loaded(Vec::new());
        press(&mut form, KeyCode::BackTab);
        assert_eq!(form.focus, Field::Base);
        assert_eq!(press(&mut form, KeyCode::Enter), FormAction::PickBase);
    }
}
