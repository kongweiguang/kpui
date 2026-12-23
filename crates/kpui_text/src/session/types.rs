// @author kongweiguang

//! Session identities and reversible composition value records.

use crate::TextRange;
use core::num::NonZeroU64;
use kpui_types::Revision;

/// Monotonic non-zero identity for one text input method lifetime.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ImeSessionId(NonZeroU64);

impl ImeSessionId {
    /// Creates the first valid IME session identity.
    #[must_use]
    pub const fn initial() -> Self {
        Self(NonZeroU64::MIN)
    }

    /// Advances the session identity without allowing it to wrap to an older session.
    #[must_use]
    pub const fn next(self) -> Self {
        if self.0.get() == u64::MAX {
            self
        } else {
            match NonZeroU64::new(self.0.get() + 1) {
                Some(next) => Self(next),
                None => self,
            }
        }
    }

    /// Returns the non-zero transport representation used by `kpui_types` snapshots.
    #[must_use]
    pub const fn raw(self) -> u64 {
        self.0.get()
    }

    /// Checks whether this handle names the currently active IME session.
    #[must_use]
    pub fn is_current(self, current: Self) -> bool {
        self.0 == current.0
    }
}

/// Controls whether active preedit text is retained when its target loses focus.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImeCancelPolicy {
    /// Finalizes the visible preedit as one committed edit.
    #[default]
    CommitActive,
    /// Restores the original replaced text and selection.
    CancelActive,
}

/// Anchor/cursor selection preserving its direction across IME cancellation and undo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Selection {
    /// Fixed selection endpoint before direction is considered.
    pub anchor: usize,
    /// Active selection endpoint and caret position.
    pub cursor: usize,
}

impl Selection {
    /// Creates a selection with explicit anchor and active endpoint.
    #[must_use]
    pub const fn new(anchor: usize, cursor: usize) -> Self {
        Self { anchor, cursor }
    }

    /// Reports whether the active endpoint precedes the anchor.
    #[must_use]
    pub const fn is_reversed(self) -> bool {
        self.anchor > self.cursor
    }

    /// Returns the ordered half-open byte range covered by this selection.
    #[must_use]
    pub const fn range(self) -> TextRange {
        if self.anchor <= self.cursor {
            TextRange::new(self.anchor, self.cursor)
        } else {
            TextRange::new(self.cursor, self.anchor)
        }
    }

    /// Reports whether both selection endpoints are equal.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.anchor == self.cursor
    }
}

/// Saved composition data needed to restore exact original bytes and selection direction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreeditState {
    pub(super) session_id: ImeSessionId,
    pub(super) base_revision: Revision,
    pub(super) preedit_span: TextRange,
    pub(super) replaced_text: String,
    pub(super) original_selection: Selection,
}

impl PreeditState {
    /// Returns the session that owns this temporary replacement.
    #[must_use]
    pub const fn session_id(&self) -> ImeSessionId {
        self.session_id
    }

    /// Returns the committed document revision at composition start.
    #[must_use]
    pub const fn base_revision(&self) -> Revision {
        self.base_revision
    }

    /// Returns the current provisional UTF-8 byte span.
    #[must_use]
    pub const fn preedit_span(&self) -> TextRange {
        self.preedit_span
    }

    /// Returns the original selected bytes retained for cancellation and undo.
    #[must_use]
    pub fn replaced_text(&self) -> &str {
        &self.replaced_text
    }

    /// Returns the exact original anchor and cursor orientation.
    #[must_use]
    pub const fn original_selection(&self) -> Selection {
        self.original_selection
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct UndoRecord {
    pub(super) committed_span: TextRange,
    pub(super) replaced_text: String,
    pub(super) original_selection: Selection,
}
