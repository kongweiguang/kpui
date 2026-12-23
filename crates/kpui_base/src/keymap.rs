// @author kongweiguang

//! Platform-neutral keyboard context masks and deterministic multi-key chord routing.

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

/// Chord action and the context predicate that enables it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyBinding {
    /// Ordered key sequence.
    pub chord: KeyChord,
    /// Context predicate checked before routing.
    pub predicate: KeyContextPredicate,
    /// Application-defined action identifier.
    pub action: u64,
    /// User priority within a context class; larger values win.
    pub priority: i16,
}

impl KeyBinding {
    /// Creates one binding with deterministic priority inputs.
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
        }
    }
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

/// Deterministic context-priority chord router with a configurable prefix timeout.
#[derive(Clone, Debug)]
pub struct ChordKeymap {
    bindings: Vec<KeyBinding>,
    timeout_ms: u64,
    pending: Vec<KeyStroke>,
    deadline_ms: Option<u64>,
    fallback_action: Option<u64>,
}

impl Default for ChordKeymap {
    fn default() -> Self {
        Self::new(1000)
    }
}

impl ChordKeymap {
    /// Creates an empty keymap with the requested chord timeout.
    #[must_use]
    pub fn new(timeout_ms: u64) -> Self {
        Self {
            bindings: Vec::new(),
            timeout_ms,
            pending: Vec::new(),
            deadline_ms: None,
            fallback_action: None,
        }
    }

    /// Adds a binding; equal priority ties retain registration order.
    pub fn bind(&mut self, binding: KeyBinding) {
        self.bindings.push(binding);
    }

    /// Updates the timeout used for the next and subsequent chord prefixes.
    pub fn set_timeout_ms(&mut self, timeout_ms: u64) {
        self.timeout_ms = timeout_ms;
    }

    /// Returns the number of strokes in the currently pending prefix.
    #[must_use]
    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }

    /// Routes one stroke while applying IME protection and context priority.
    pub fn process_stroke(
        &mut self,
        stroke: KeyStroke,
        active: KeyContextFlags,
        now_ms: u64,
    ) -> ChordMatchResult {
        if active.satisfies(KeyContextFlags::IME_COMPOSING) {
            self.clear_pending();
            return if stroke.is_escape() {
                ChordMatchResult::CancelIme
            } else {
                ChordMatchResult::NoMatch
            };
        }
        if stroke.is_escape() && !self.pending.is_empty() {
            self.clear_pending();
            return ChordMatchResult::Cancelled;
        }
        if self.deadline_ms.is_some_and(|deadline| now_ms >= deadline) {
            self.clear_pending();
        }
        self.pending.push(stroke);
        self.resolve_pending(active, now_ms)
    }

    /// Expires a pending prefix, dispatching its single-stroke fallback when present.
    pub fn tick(&mut self, now_ms: u64) -> ChordMatchResult {
        let Some(deadline) = self.deadline_ms else {
            return ChordMatchResult::NoMatch;
        };
        if now_ms < deadline {
            return ChordMatchResult::Pending {
                consumed: self.pending.len(),
                deadline_ms: deadline,
            };
        }
        let result = self
            .fallback_action
            .map_or(ChordMatchResult::TimedOut, |action| {
                ChordMatchResult::Matched { action }
            });
        self.clear_pending();
        result
    }

    /// Cancels a pending prefix without dispatching a fallback action.
    pub fn cancel(&mut self) -> bool {
        let had_pending = !self.pending.is_empty();
        self.clear_pending();
        had_pending
    }

    /// Selects an exact match or leaves the highest-priority longer prefix pending.
    fn resolve_pending(&mut self, active: KeyContextFlags, now_ms: u64) -> ChordMatchResult {
        let mut exact = None;
        let mut longer = None;
        for (index, binding) in self.bindings.iter().enumerate() {
            if !binding.predicate.matches(active)
                || !binding.chord.strokes().starts_with(&self.pending)
            {
                continue;
            }
            if binding.chord.strokes().len() == self.pending.len() {
                if exact.is_none_or(|best| self.binding_precedes(index, best, active)) {
                    exact = Some(index);
                }
            } else if longer.is_none_or(|best| self.binding_precedes(index, best, active)) {
                longer = Some(index);
            }
        }
        if let Some(longer_index) = longer
            && exact
                .is_none_or(|exact_index| self.binding_precedes(longer_index, exact_index, active))
        {
            self.fallback_action = exact.map(|index| self.bindings[index].action);
            self.deadline_ms = Some(now_ms.saturating_add(self.timeout_ms));
            return ChordMatchResult::Pending {
                consumed: self.pending.len(),
                deadline_ms: now_ms.saturating_add(self.timeout_ms),
            };
        }
        if let Some(index) = exact {
            let action = self.bindings[index].action;
            self.clear_pending();
            return ChordMatchResult::Matched { action };
        }
        self.clear_pending();
        ChordMatchResult::NoMatch
    }

    /// Compares context class, explicit priority, chord length, then registration order.
    fn binding_precedes(&self, candidate: usize, current: usize, active: KeyContextFlags) -> bool {
        let candidate_binding = &self.bindings[candidate];
        let current_binding = &self.bindings[current];
        let candidate_class = context_class(candidate_binding.predicate.required, active);
        let current_class = context_class(current_binding.predicate.required, active);
        candidate_class > current_class
            || (candidate_class == current_class
                && (candidate_binding.priority > current_binding.priority
                    || (candidate_binding.priority == current_binding.priority
                        && candidate_binding.chord.strokes().len()
                            > current_binding.chord.strokes().len())))
    }

    /// Clears all chord progress and fallback state.
    fn clear_pending(&mut self) {
        self.pending.clear();
        self.deadline_ms = None;
        self.fallback_action = None;
    }
}

/// Returns the fixed specificity class used before user priority.
fn context_class(required: KeyContextFlags, active: KeyContextFlags) -> u8 {
    if active.satisfies(KeyContextFlags::MODAL_TRAPPED)
        && required.satisfies(KeyContextFlags::MODAL_TRAPPED)
    {
        4
    } else if active.satisfies(KeyContextFlags::OVERLAY_OPEN)
        && required.satisfies(KeyContextFlags::OVERLAY_OPEN)
    {
        3
    } else if active.satisfies(KeyContextFlags::TEXT_INPUT_FOCUSED)
        && required.satisfies(KeyContextFlags::TEXT_INPUT_FOCUSED)
    {
        2
    } else if required.satisfies(KeyContextFlags::MODAL_TRAPPED)
        || required.satisfies(KeyContextFlags::OVERLAY_OPEN)
        || required.satisfies(KeyContextFlags::TEXT_INPUT_FOCUSED)
    {
        0
    } else {
        1
    }
}
