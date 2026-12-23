// @author kongweiguang

//! Reversible IME composition transactions and text-caret navigation.

mod cursor;
mod types;
mod utf16;

#[cfg(test)]
mod tests;

pub use cursor::{next_grapheme, next_word, prev_grapheme, prev_word};
pub use utf16::{clamp_utf16_offset, utf16_range_to_utf8};

use crate::{TextError, TextRange};
use kpui_types::{ImeTargetSnapshot, Point, Px, Rect, Revision};
use types::UndoRecord;

pub use types::{ImeCancelPolicy, ImeSessionId, PreeditState, Selection};

/// Text buffer with provisional composition and one bounded atomic undo record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextSession {
    text: String,
    revision: Revision,
    selection: Selection,
    session_id: ImeSessionId,
    preedit: Option<PreeditState>,
    undo: Option<UndoRecord>,
}

impl TextSession {
    /// Creates a text session with a caret at the end of the initial UTF-8 buffer.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let caret = text.len();
        Self {
            text,
            revision: Revision::INITIAL,
            selection: Selection::new(caret, caret),
            session_id: ImeSessionId::initial(),
            preedit: None,
            undo: None,
        }
    }

    /// Returns the current UTF-8 document contents.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Returns the monotonic committed document revision.
    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.revision
    }

    /// Returns the current selection including its anchor/cursor direction.
    #[must_use]
    pub const fn selection(&self) -> Selection {
        self.selection
    }

    /// Returns the active session identity used to reject delayed IME messages.
    #[must_use]
    pub const fn session_id(&self) -> ImeSessionId {
        self.session_id
    }

    /// Returns the current provisional transaction, if composition is active.
    #[must_use]
    pub const fn preedit(&self) -> Option<&PreeditState> {
        self.preedit.as_ref()
    }

    /// Sets a valid UTF-8 selection while no provisional replacement is active.
    pub fn set_selection(&mut self, selection: Selection) -> Result<(), TextError> {
        if self.preedit.is_some() {
            return Err(TextError::CompositionAlreadyActive);
        }
        self.validate_selection(selection)?;
        self.selection = selection;
        Ok(())
    }

    /// Begins an IME transaction and temporarily replaces the selected bytes.
    pub fn begin_composition(&mut self, session_id: ImeSessionId) -> Result<(), TextError> {
        self.check_session(session_id)?;
        if self.preedit.is_some() {
            return Err(TextError::CompositionAlreadyActive);
        }
        self.validate_selection(self.selection)?;
        let selected = self.selection.range();
        let replaced_text = self.text[selected.start..selected.end].to_owned();
        self.text.replace_range(selected.start..selected.end, "");
        self.preedit = Some(PreeditState {
            session_id,
            base_revision: self.revision,
            preedit_span: TextRange::new(selected.start, selected.start),
            replaced_text,
            original_selection: self.selection,
        });
        self.selection = Selection::new(selected.start, selected.start);
        Ok(())
    }

    /// Replaces provisional composition bytes without changing document revision or undo history.
    pub fn update_composition(
        &mut self,
        session_id: ImeSessionId,
        base_rev_opt: Option<Revision>,
        preedit_text: &str,
        cursor_utf16_opt: Option<usize>,
    ) -> Result<(), TextError> {
        self.check_session(session_id)?;
        let state = self
            .preedit
            .as_ref()
            .ok_or(TextError::CompositionNotActive)?;
        self.check_revision(state.base_revision)?;
        if let Some(revision) = base_rev_opt {
            self.check_revision(revision)?;
        }
        if !state.session_id.is_current(session_id) {
            return Err(TextError::StaleImeSession {
                current: state.session_id.raw(),
                received: session_id.raw(),
            });
        }
        let start = state.preedit_span.start;
        let old_end = state.preedit_span.end;
        self.text.replace_range(start..old_end, preedit_text);
        let span = TextRange::new(start, start + preedit_text.len());
        let cursor = cursor_utf16_opt
            .map(|offset| clamp_utf16_offset(preedit_text, offset).0)
            .unwrap_or(preedit_text.len());
        self.selection = Selection::new(start + cursor, start + cursor);
        if let Some(state) = self.preedit.as_mut() {
            state.preedit_span = span;
        }
        Ok(())
    }

    /// Commits the composition as one undoable replacement of the original selection.
    pub fn commit_composition(
        &mut self,
        session_id: ImeSessionId,
        committed_text: &str,
    ) -> Result<(), TextError> {
        self.check_session(session_id)?;
        let state = self
            .preedit
            .as_ref()
            .ok_or(TextError::CompositionNotActive)?;
        self.check_revision(state.base_revision)?;
        let span = state.preedit_span;
        let replaced_text = state.replaced_text.clone();
        let original_selection = state.original_selection;
        self.text
            .replace_range(span.start..span.end, committed_text);
        let committed_span = TextRange::new(span.start, span.start + committed_text.len());
        let caret = committed_span.end;
        self.selection = Selection::new(caret, caret);
        self.undo = Some(UndoRecord {
            committed_span,
            replaced_text,
            original_selection,
        });
        self.preedit = None;
        self.revision = self.revision.next();
        Ok(())
    }

    /// Cancels provisional text and restores every original byte and selection endpoint.
    pub fn cancel_composition(&mut self, session_id: ImeSessionId) -> Result<(), TextError> {
        self.check_session(session_id)?;
        let state = self
            .preedit
            .as_ref()
            .ok_or(TextError::CompositionNotActive)?;
        self.check_revision(state.base_revision)?;
        self.restore_preedit();
        Ok(())
    }

    /// Ends focus ownership, applying the requested policy before issuing the next session ID.
    pub fn on_focus_lost(&mut self, policy: ImeCancelPolicy) -> (ImeSessionId, ImeSessionId) {
        let ended = self.session_id;
        if self.preedit.is_some() {
            match policy {
                ImeCancelPolicy::CommitActive => self.commit_visible_preedit(ended),
                ImeCancelPolicy::CancelActive => self.restore_preedit(),
            }
        }
        self.session_id = self.session_id.next();
        (ended, self.session_id)
    }

    /// Cancels provisional text, replaces the current selection, and invalidates old IME messages.
    pub fn on_external_edit(&mut self, replacement_text: &str) -> ImeSessionId {
        if self.preedit.is_some() {
            self.restore_preedit();
        }
        let range = self.selection.range();
        self.text
            .replace_range(range.start..range.end, replacement_text);
        let caret = range.start + replacement_text.len();
        self.selection = Selection::new(caret, caret);
        self.undo = None;
        self.revision = self.revision.next();
        self.session_id = self.session_id.next();
        self.session_id
    }

    /// Reverses the most recent committed composition as one text/selection transaction.
    pub fn undo(&mut self) -> bool {
        let Some(record) = self.undo.take() else {
            return false;
        };
        self.text.replace_range(
            record.committed_span.start..record.committed_span.end,
            &record.replaced_text,
        );
        self.selection = record.original_selection;
        self.revision = self.revision.next();
        true
    }

    /// Publishes translated geometry directly, so transform-only scroll needs no text re-layout.
    #[must_use]
    pub fn ime_target_snapshot(
        &self,
        local_composition_rect: Rect<Px>,
        local_caret_rect: Rect<Px>,
        world_offset: Point<Px>,
    ) -> ImeTargetSnapshot {
        ImeTargetSnapshot::new(
            self.session_id.raw(),
            translate_rect(local_composition_rect, world_offset),
            translate_rect(local_caret_rect, world_offset),
            self.revision,
        )
    }

    /// Rejects stale session IDs before any document state can be changed.
    fn check_session(&self, session_id: ImeSessionId) -> Result<(), TextError> {
        if session_id.is_current(self.session_id) {
            Ok(())
        } else {
            Err(TextError::StaleImeSession {
                current: self.session_id.raw(),
                received: session_id.raw(),
            })
        }
    }

    /// Requires a caller revision to match the current committed document version.
    fn check_revision(&self, revision: Revision) -> Result<(), TextError> {
        if revision == self.revision {
            Ok(())
        } else {
            Err(TextError::StaleDocumentRevision {
                current: self.revision.get(),
                received: revision.get(),
            })
        }
    }

    /// Validates both selection endpoints as in-bounds UTF-8 scalar boundaries.
    fn validate_selection(&self, selection: Selection) -> Result<(), TextError> {
        for offset in [selection.anchor, selection.cursor] {
            if offset > self.text.len() || !self.text.is_char_boundary(offset) {
                return Err(TextError::InvalidTextRange {
                    start: selection.range().start,
                    end: selection.range().end,
                    len: self.text.len(),
                });
            }
        }
        Ok(())
    }

    /// Restores the saved replacement regardless of revision because this path owns the buffer.
    fn restore_preedit(&mut self) {
        if let Some(state) = self.preedit.take() {
            self.text.replace_range(
                state.preedit_span.start..state.preedit_span.end,
                &state.replaced_text,
            );
            self.selection = state.original_selection;
        }
    }

    /// Commits visible provisional bytes, falling back to exact restoration if validation fails.
    fn commit_visible_preedit(&mut self, session_id: ImeSessionId) {
        let visible = self
            .preedit
            .as_ref()
            .map(|state| self.text[state.preedit_span.start..state.preedit_span.end].to_owned());
        if let Some(visible) = visible
            && self.commit_composition(session_id, &visible).is_err()
        {
            self.restore_preedit();
        }
    }
}

/// Translates an existing local rectangle without changing its measured dimensions.
fn translate_rect(rect: Rect<Px>, offset: Point<Px>) -> Rect<Px> {
    Rect::from_xywh(
        rect.origin.x.0 + offset.x.0,
        rect.origin.y.0 + offset.y.0,
        rect.size.width.0,
        rect.size.height.0,
    )
}
