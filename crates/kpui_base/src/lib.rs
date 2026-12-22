// @author kongweiguang

//! Four unstyled, brand-neutral interaction foundations (semantic atoms, focus/overlay stack, anchor collision positioning, and chord keybinding context bitmaps).

/// 64-bit keybinding context mask (`O(1)` bitwise matching against focus state, replacing string expression evaluation).
///
/// Bit layout:
/// - **Low 32 bits (`0..32`)**: framework-reserved interaction context bits (including the `IME_COMPOSING` guard bit).
/// - **High 32 bits (`32..64`)**: downstream app bits (e.g., `kode` editor/terminal modes) via `KeyContextFlags::app_bit(0..32)` with zero collisions.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct KeyContextFlags(pub u64);

impl KeyContextFlags {
    /// Global context with no preconditions.
    pub const GLOBAL: Self = Self(0);
    /// A text-editing control currently holds keyboard focus.
    pub const TEXT_INPUT_FOCUSED: Self = Self(1 << 0);
    /// A non-modal popup menu or completion overlay is open.
    pub const OVERLAY_OPEN: Self = Self(1 << 1);
    /// An active modal dialog focus trap is present.
    pub const MODAL_TRAPPED: Self = Self(1 << 2);
    /// An IME composition string is active; `Enter`/`Escape`/arrow keys must not be hijacked by global shortcuts.
    pub const IME_COMPOSING: Self = Self(1 << 3);
    /// A virtual list or data table holds focus.
    pub const LIST_FOCUSED: Self = Self(1 << 4);
    /// A tree navigation control holds focus.
    pub const TREE_FOCUSED: Self = Self(1 << 5);
    /// A split-pane or floating panel drag is in progress.
    pub const DOCK_DRAGGING: Self = Self(1 << 6);
    /// The focused control is read-only.
    pub const READ_ONLY: Self = Self(1 << 7);
    /// Mask covering all 32 framework-reserved lower bits.
    pub const FRAMEWORK_MASK: Self = Self(0x0000_0000_FFFF_FFFF);

    /// Constructs an app-defined context bit in the upper 32 bits (`slot` in `0..32`); returns `None` above `31` to avoid clobbering or shift overflow.
    #[inline]
    #[must_use]
    pub const fn app_bit(slot: u8) -> Option<Self> {
        if slot < 32 {
            Some(Self(1u64 << (32 + slot)))
        } else {
            None
        }
    }

    /// Returns the union of two context bit sets.
    #[inline]
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Idempotently sets or clears the given context bit.
    #[inline]
    #[must_use]
    pub const fn with(self, flag: Self, enabled: bool) -> Self {
        if enabled {
            Self(self.0 | flag.0)
        } else {
            Self(self.0 & !flag.0)
        }
    }

    /// Returns whether the active context contains all bits in `required`.
    #[inline]
    #[must_use]
    pub const fn satisfies(self, required: Self) -> bool {
        (self.0 & required.0) == required.0
    }
}

/// `O(1)` keybinding activation predicate combining required and excluded bit masks.
///
/// Rationale: a positive `required` mask alone cannot express "when the editor is focused **and not** during IME composition";
/// adding `excluded` evaluates the condition in two bitwise ANDs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct KeyContextPredicate {
    pub required: KeyContextFlags,
    pub excluded: KeyContextFlags,
}

impl KeyContextPredicate {
    /// Constructs a keybinding predicate with explicit `required` and `excluded` context masks.
    #[inline]
    #[must_use]
    pub const fn new(required: KeyContextFlags, excluded: KeyContextFlags) -> Self {
        Self { required, excluded }
    }

    /// Constructs a safe keybinding predicate requiring `required` while automatically excluding `IME_COMPOSING`.
    #[inline]
    #[must_use]
    pub const fn when_not_composing(required: KeyContextFlags) -> Self {
        Self {
            required,
            excluded: KeyContextFlags::IME_COMPOSING,
        }
    }

    /// Returns whether `active` contains all `required` bits and none of the `excluded` bits.
    #[inline]
    #[must_use]
    pub const fn matches(self, active: KeyContextFlags) -> bool {
        (active.0 & self.required.0) == self.required.0 && (active.0 & self.excluded.0) == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_bits_stay_disjoint_from_framework_bits_and_ime_exclusion_blocks_shortcuts() {
        let editor_mode = KeyContextFlags::app_bit(0).unwrap();
        let diff_mode = KeyContextFlags::app_bit(31).unwrap();
        assert!(KeyContextFlags::app_bit(32).is_none());
        assert_eq!(editor_mode.0 & KeyContextFlags::FRAMEWORK_MASK.0, 0);
        assert_ne!(editor_mode, diff_mode);

        let pred = KeyContextPredicate::when_not_composing(
            KeyContextFlags::TEXT_INPUT_FOCUSED.union(editor_mode),
        );
        let ready = KeyContextFlags::TEXT_INPUT_FOCUSED.union(editor_mode);
        assert!(pred.matches(ready));

        let composing = ready.union(KeyContextFlags::IME_COMPOSING);
        assert!(!pred.matches(composing));
    }
}
