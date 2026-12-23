// @author kongweiguang

//! Shared key contexts, strokes, bindings, and routing outcomes.

use kpui_kernel::BoundAction;

/// Production timeout for an incomplete multi-stroke chord.
pub const CHORD_TIMEOUT_MS: u64 = 1500;

/// 64-bit keybinding context mask with disjoint framework and application partitions.
///
/// Bits `0..32` belong to the framework. Bits `32..64` are reserved for application state.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct KeyContextFlags(pub u64);

impl KeyContextFlags {
    /// Context without active preconditions.
    pub const GLOBAL: Self = Self(0);
    /// A text-editing control currently holds keyboard focus.
    pub const TEXT_INPUT_FOCUSED: Self = Self(1 << 0);
    /// A non-modal popup or completion overlay is open.
    pub const OVERLAY_OPEN: Self = Self(1 << 1);
    /// A modal dialog focus trap is active.
    pub const MODAL_TRAPPED: Self = Self(1 << 2);
    /// An IME composition string is active.
    pub const IME_COMPOSING: Self = Self(1 << 3);
    /// A virtual list or data table holds focus.
    pub const LIST_FOCUSED: Self = Self(1 << 4);
    /// A tree navigation control holds focus.
    pub const TREE_FOCUSED: Self = Self(1 << 5);
    /// A split-pane or floating panel drag is in progress.
    pub const DOCK_DRAGGING: Self = Self(1 << 6);
    /// The focused control is read-only.
    pub const READ_ONLY: Self = Self(1 << 7);
    /// Mask covering framework-reserved lower bits.
    pub const FRAMEWORK_MASK: Self = Self(0x0000_0000_FFFF_FFFF);

    /// Constructs an application-defined bit in the upper 32-bit partition.
    #[inline]
    #[must_use]
    pub const fn app_bit(slot: u8) -> Option<Self> {
        if slot < 32 {
            Some(Self(1u64 << (32 + slot)))
        } else {
            None
        }
    }

    /// Returns the union of two context sets.
    #[inline]
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Idempotently enables or disables a context flag.
    #[inline]
    #[must_use]
    pub const fn with(self, flag: Self, enabled: bool) -> Self {
        if enabled {
            Self(self.0 | flag.0)
        } else {
            Self(self.0 & !flag.0)
        }
    }

    /// Returns whether all bits in `required` are present.
    #[inline]
    #[must_use]
    pub const fn satisfies(self, required: Self) -> bool {
        (self.0 & required.0) == required.0
    }
}

/// Constant-time activation predicate with required and excluded context bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct KeyContextPredicate {
    /// Context bits that must all be active.
    pub required: KeyContextFlags,
    /// Context bits that must all be inactive.
    pub excluded: KeyContextFlags,
}

impl KeyContextPredicate {
    /// Constructs a predicate with explicit required and excluded masks.
    #[inline]
    #[must_use]
    pub const fn new(required: KeyContextFlags, excluded: KeyContextFlags) -> Self {
        Self { required, excluded }
    }

    /// Constructs a predicate that is automatically disabled during IME composition.
    #[inline]
    #[must_use]
    pub const fn when_not_composing(required: KeyContextFlags) -> Self {
        Self {
            required,
            excluded: KeyContextFlags::IME_COMPOSING,
        }
    }

    /// Returns whether `active` satisfies both masks.
    #[inline]
    #[must_use]
    pub const fn matches(self, active: KeyContextFlags) -> bool {
        (active.0 & self.required.0) == self.required.0 && (active.0 & self.excluded.0) == 0
    }
}

/// Logical key plus its platform-normalized modifier bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyStroke {
    /// Platform-neutral virtual key identifier.
    pub key: u32,
    /// Modifier bit field supplied by the host.
    pub modifiers: u16,
}

impl KeyStroke {
    /// Escape key identifier used by the host-neutral chord engine.
    pub const ESCAPE_KEY: u32 = 27;

    /// Constructs a key stroke.
    #[must_use]
    pub const fn new(key: u32, modifiers: u16) -> Self {
        Self { key, modifiers }
    }

    /// Returns whether this stroke is an unmodified Escape key.
    #[must_use]
    pub const fn is_escape(self) -> bool {
        self.key == Self::ESCAPE_KEY && self.modifiers == 0
    }
}

/// Non-empty ordered key sequence used for shortcut matching.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct KeyChord {
    strokes: Box<[KeyStroke]>,
}

impl KeyChord {
    /// Builds a chord and rejects empty sequences.
    #[must_use]
    pub fn new(strokes: impl IntoIterator<Item = KeyStroke>) -> Option<Self> {
        let collected: Vec<_> = strokes.into_iter().collect();
        if collected.is_empty() {
            None
        } else {
            Some(Self {
                strokes: collected.into_boxed_slice(),
            })
        }
    }

    /// Returns the ordered strokes in this chord.
    #[must_use]
    pub fn strokes(&self) -> &[KeyStroke] {
        &self.strokes
    }
}

/// Source class used after context and predicate specificity are compared.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum KeyBindingSource {
    /// Framework fallback binding.
    Framework,
    /// Application default binding.
    #[default]
    App,
    /// Explicit user override.
    User,
}

/// Chord action and the context predicate that enables it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyBinding {
    /// Ordered key sequence.
    pub chord: KeyChord,
    /// Context predicate checked before routing.
    pub predicate: KeyContextPredicate,
    /// Application-defined action identifier.
    pub action: u64,
    /// User priority within a context class; larger values win after source priority.
    pub priority: i16,
    /// Framework, application, or user-provided binding origin.
    pub source: KeyBindingSource,
    /// Registry-bound action used by the disposition router.
    pub(super) bound_action: Option<BoundAction>,
}

impl KeyBinding {
    /// Creates one legacy action binding with deterministic priority inputs.
    #[must_use]
    pub const fn new(
        chord: KeyChord,
        predicate: KeyContextPredicate,
        priority: i16,
        action: u64,
    ) -> Self {
        Self {
            chord,
            predicate,
            action,
            priority,
            source: KeyBindingSource::App,
            bound_action: None,
        }
    }

    /// Creates a binding that dispatches an owner-checked registry action.
    #[must_use]
    pub fn routed(
        chord: KeyChord,
        predicate: KeyContextPredicate,
        priority: i16,
        source: KeyBindingSource,
        action: BoundAction,
    ) -> Self {
        Self {
            chord,
            predicate,
            action: action.payload(),
            priority,
            source,
            bound_action: Some(action),
        }
    }

    /// Replaces the origin class while preserving the binding action.
    #[must_use]
    pub fn with_source(mut self, source: KeyBindingSource) -> Self {
        self.source = source;
        self
    }
}

/// Runtime routing decision that distinguishes consumption from a true miss.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteDisposition {
    /// The active input method or a cancelled chord owns the key event.
    Consumed,
    /// No binding matched and later routing layers may inspect the event.
    Continue,
    /// A chord prefix consumed the event and awaits another stroke.
    Pending,
    /// A registry-owned route matched and may be dispatched by its owner.
    Dispatch(BoundAction),
}

/// Result from processing a chord stroke or timeout tick.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChordMatchResult {
    /// A binding matched and its action can be dispatched.
    Matched { action: u64 },
    /// A chord prefix is waiting for another stroke.
    Pending { consumed: usize, deadline_ms: u64 },
    /// Escape cancelled a pending chord.
    Cancelled,
    /// A pending chord expired without a single-stroke fallback.
    TimedOut,
    /// Escape belongs to the active IME composition.
    CancelIme,
    /// No binding matches the stroke.
    NoMatch,
}
