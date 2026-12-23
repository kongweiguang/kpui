// @author kongweiguang
#![deny(unsafe_code)]

//! Desktop text entry and selection models with explicit sensitive-data redaction.

use kpui_kernel::SlotWriter;
use kpui_text::TextError;
use kpui_text::session::{ImeCancelPolicy, ImeSessionId, Selection, TextSession};
use kpui_types::{NodeKey, StyleId};

/// Input behavior bits kept separate from the text session's document state.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct InputFlags(u8);

impl InputFlags {
    /// Marks document contents as sensitive for diagnostics and logging.
    pub const SENSITIVE: Self = Self(1 << 0);

    /// Creates an empty input flag set.
    #[must_use]
    pub const fn new() -> Self {
        Self(0)
    }

    /// Returns whether all bits in `flags` are present.
    #[must_use]
    pub const fn contains(self, flags: Self) -> bool {
        self.0 & flags.0 == flags.0
    }

    /// Idempotently enables or disables the requested bits.
    #[must_use]
    pub const fn with(mut self, flags: Self, enabled: bool) -> Self {
        if enabled {
            self.0 |= flags.0;
        } else {
            self.0 &= !flags.0;
        }
        self
    }
}

/// Single-line editor session with an explicit sensitive redaction boundary.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextInput {
    session: TextSession,
    flags: InputFlags,
}

impl TextInput {
    /// Creates an ordinary text input backed by a reversible `TextSession`.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            session: TextSession::new(text),
            flags: InputFlags::new(),
        }
    }

    /// Replaces input behavior flags.
    #[must_use]
    pub const fn with_flags(mut self, flags: InputFlags) -> Self {
        self.flags = flags;
        self
    }

    /// Marks the input contents sensitive or ordinary.
    #[must_use]
    pub const fn with_sensitive(mut self, sensitive: bool) -> Self {
        self.flags = self.flags.with(InputFlags::SENSITIVE, sensitive);
        self
    }

    /// Returns the current input flags.
    #[must_use]
    pub const fn flags(&self) -> InputFlags {
        self.flags
    }

    /// Returns whether input content is sensitive.
    #[must_use]
    pub const fn is_sensitive(&self) -> bool {
        self.flags.contains(InputFlags::SENSITIVE)
    }

    /// Returns the live reversible text session.
    #[must_use]
    pub const fn session(&self) -> &TextSession {
        &self.session
    }

    /// Returns mutable access to the live reversible text session.
    pub fn session_mut(&mut self) -> &mut TextSession {
        &mut self.session
    }

    /// Returns document contents for UI rendering and explicitly redacts sensitive values.
    #[must_use]
    pub fn redacted_value(&self) -> &str {
        if self.is_sensitive() {
            "[REDACTED]"
        } else {
            self.session.text()
        }
    }

    /// Emits ordinary text or a fixed redaction marker into retained scope payloads.
    pub fn emit(&self, writer: &mut SlotWriter, key: NodeKey, style: StyleId) {
        writer.text_styled(key, style, self.redacted_value());
    }
}

/// Search field that owns one text session and emits its query with a search affordance.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchInput {
    input: TextInput,
}

impl SearchInput {
    /// Creates a search field with an empty query.
    #[must_use]
    pub fn new() -> Self {
        Self {
            input: TextInput::new(String::new()),
        }
    }

    /// Returns the current search query.
    #[must_use]
    pub fn query(&self) -> &str {
        self.input.session().text()
    }

    /// Replaces the entire query and cancels any in-progress IME preedit first.
    pub fn set_query(&mut self, query: &str) -> Result<(), TextError> {
        if self.input.session().preedit().is_some() {
            self.input
                .session_mut()
                .on_focus_lost(ImeCancelPolicy::CancelActive);
        }
        let end = self.input.session().text().len();
        self.input
            .session_mut()
            .set_selection(Selection::new(0, end))?;
        self.input.session_mut().on_external_edit(query);
        Ok(())
    }

    /// Emits a search mark and current query through monomorphic styled slots.
    pub fn emit(&self, writer: &mut SlotWriter, key: NodeKey, style: StyleId) {
        writer.begin_container(key, style);
        writer.text_styled(key.child(1), style, "Search");
        writer.text_styled(key.child(2), style, self.query());
        writer.end();
    }
}

impl Default for SearchInput {
    /// Creates the same empty query as `SearchInput::new` for standard container integration.
    fn default() -> Self {
        Self::new()
    }
}

/// Owned option list with a checked selected index.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DropdownSelect {
    options: Vec<String>,
    selected: Option<usize>,
}

impl DropdownSelect {
    /// Creates an unselected dropdown from owned labels.
    #[must_use]
    pub fn new(options: Vec<String>) -> Self {
        Self {
            options,
            selected: None,
        }
    }

    /// Sets an initial selected option if its index is valid.
    #[must_use]
    pub fn with_selected(mut self, selected: usize) -> Self {
        let _ = self.select(selected);
        self
    }

    /// Returns the owned option labels as a read-only slice.
    #[must_use]
    pub fn options(&self) -> &[String] {
        &self.options
    }

    /// Returns the selected option index.
    #[must_use]
    pub const fn selected_index(&self) -> Option<usize> {
        self.selected
    }

    /// Returns the selected option label when a valid option is selected.
    #[must_use]
    pub fn selected_label(&self) -> Option<&str> {
        self.selected
            .and_then(|index| self.options.get(index))
            .map(String::as_str)
    }

    /// Selects an existing option and returns whether the index was valid.
    pub fn select(&mut self, selected: usize) -> bool {
        if selected >= self.options.len() {
            return false;
        }
        self.selected = Some(selected);
        true
    }

    /// Emits the current option label through one styled container.
    pub fn emit(&self, writer: &mut SlotWriter, key: NodeKey, style: StyleId) {
        writer.begin_container(key, style);
        if let Some(label) = self.selected_label() {
            writer.text_styled(key.child(1), style, label);
        }
        writer.end();
    }
}

/// Forwards composition edits, cancellation, and undo to the owned text transaction.
impl TextInput {
    /// Starts an IME composition for the current session identity.
    pub fn begin_composition(&mut self) -> Result<(), TextError> {
        let session_id = self.session.session_id();
        self.session.begin_composition(session_id)
    }

    /// Replaces provisional text without adding an undo record.
    pub fn update_composition(&mut self, text: &str) -> Result<(), TextError> {
        let session_id: ImeSessionId = self.session.session_id();
        self.session
            .update_composition(session_id, None, text, None)
    }

    /// Cancels provisional composition and restores the original selection.
    pub fn cancel_composition(&mut self) -> Result<(), TextError> {
        let session_id = self.session.session_id();
        self.session.cancel_composition(session_id)
    }

    /// Commits provisional text as one undoable operation.
    pub fn commit_composition(&mut self, text: &str) -> Result<(), TextError> {
        let session_id = self.session.session_id();
        self.session.commit_composition(session_id, text)
    }

    /// Reverses the most recently committed composition.
    pub fn undo(&mut self) -> bool {
        self.session.undo()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks IME cancellation, committed undo, and the sensitive redaction boundary.
    #[test]
    fn text_input_composition_cancel_undo_and_sensitive_redaction_work() {
        let mut input = TextInput::new("draft").with_sensitive(true);
        assert_eq!(input.redacted_value(), "[REDACTED]");
        assert!(input.is_sensitive());
        assert!(
            input
                .session_mut()
                .set_selection(Selection::new(0, 5))
                .is_ok()
        );
        assert!(input.begin_composition().is_ok());
        assert!(input.update_composition("中間").is_ok());
        assert_eq!(input.session().text(), "中間");
        assert!(input.cancel_composition().is_ok());
        assert_eq!(input.session().text(), "draft");
        assert!(input.begin_composition().is_ok());
        assert!(input.update_composition("final").is_ok());
        assert!(input.commit_composition("final").is_ok());
        assert_eq!(input.session().text(), "final");
        assert!(input.undo());
        assert_eq!(input.session().text(), "draft");
    }

    /// Emits input and dropdown controls and checks selection bounds remain explicit.
    #[test]
    fn dropdown_select_emits_and_rejects_out_of_range_options() {
        let mut writer = SlotWriter::new();
        let mut dropdown = DropdownSelect::new(vec!["One".to_owned(), "Two".to_owned()]);
        assert!(!dropdown.select(4));
        assert!(dropdown.select(1));
        dropdown.emit(
            &mut writer,
            NodeKey::from_str("kit/dropdown"),
            StyleId::DEFAULT,
        );
        SearchInput::default().emit(
            &mut writer,
            NodeKey::from_str("kit/search"),
            StyleId::DEFAULT,
        );
        assert_eq!(dropdown.selected_label(), Some("Two"));
        assert!(writer.finish().is_ok());
    }
}
