// @author kongweiguang

//! Platform-neutral keyboard context masks and deterministic multi-key chord routing.

mod types;

pub use types::{
    CHORD_TIMEOUT_MS, ChordMatchResult, KeyBinding, KeyBindingSource, KeyChord, KeyContextFlags,
    KeyContextPredicate, KeyStroke, RouteDisposition,
};

use kpui_kernel::BoundAction;

/// Deterministic context-priority chord router with a configurable prefix timeout.
#[derive(Clone, Debug)]
pub struct ChordKeymap {
    bindings: Vec<KeyBinding>,
    timeout_ms: u64,
    pending: Vec<KeyStroke>,
    deadline_ms: Option<u64>,
    fallback_action: Option<u64>,
    fallback_bound_action: Option<BoundAction>,
    last_bound_action: Option<BoundAction>,
}

impl Default for ChordKeymap {
    fn default() -> Self {
        Self::new(CHORD_TIMEOUT_MS)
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
            fallback_bound_action: None,
            last_bound_action: None,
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

    /// Routes one stroke to the next layer or an owner-checked action.
    ///
    /// `now_ms` comes from the caller's clock so tests and hosts can advance virtual time.
    pub fn route_stroke(
        &mut self,
        stroke: KeyStroke,
        active: KeyContextFlags,
        now_ms: u64,
    ) -> RouteDisposition {
        if active.satisfies(KeyContextFlags::IME_COMPOSING) {
            let _ = self.process_stroke(stroke, active, now_ms);
            return RouteDisposition::Consumed;
        }
        match self.process_stroke(stroke, active, now_ms) {
            ChordMatchResult::Matched { .. } => self
                .last_bound_action
                .take()
                .map_or(RouteDisposition::Consumed, RouteDisposition::Dispatch),
            ChordMatchResult::Pending { .. } => RouteDisposition::Pending,
            ChordMatchResult::Cancelled | ChordMatchResult::CancelIme => RouteDisposition::Consumed,
            ChordMatchResult::TimedOut | ChordMatchResult::NoMatch => RouteDisposition::Continue,
        }
    }

    /// Resolves a pending chord using a caller-supplied timestamp.
    pub fn tick_route(&mut self, now_ms: u64) -> RouteDisposition {
        match self.tick(now_ms) {
            ChordMatchResult::Matched { .. } => self
                .last_bound_action
                .take()
                .map_or(RouteDisposition::Consumed, RouteDisposition::Dispatch),
            ChordMatchResult::Pending { .. } => RouteDisposition::Pending,
            ChordMatchResult::Cancelled | ChordMatchResult::CancelIme => RouteDisposition::Consumed,
            ChordMatchResult::TimedOut | ChordMatchResult::NoMatch => RouteDisposition::Continue,
        }
    }

    /// Routes one stroke while applying IME protection and context priority.
    pub fn process_stroke(
        &mut self,
        stroke: KeyStroke,
        active: KeyContextFlags,
        now_ms: u64,
    ) -> ChordMatchResult {
        self.last_bound_action = None;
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
        self.last_bound_action = None;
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
        self.last_bound_action = self.fallback_bound_action;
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
            self.fallback_bound_action = exact.and_then(|index| self.bindings[index].bound_action);
            self.deadline_ms = Some(now_ms.saturating_add(self.timeout_ms));
            return ChordMatchResult::Pending {
                consumed: self.pending.len(),
                deadline_ms: now_ms.saturating_add(self.timeout_ms),
            };
        }
        if let Some(index) = exact {
            let binding = &self.bindings[index];
            let action = binding.action;
            self.last_bound_action = binding.bound_action;
            self.clear_pending();
            return ChordMatchResult::Matched { action };
        }
        self.clear_pending();
        ChordMatchResult::NoMatch
    }

    /// Compares context class, predicate specificity, source, priority, chord length, then registration order.
    fn binding_precedes(&self, candidate: usize, current: usize, active: KeyContextFlags) -> bool {
        let candidate_binding = &self.bindings[candidate];
        let current_binding = &self.bindings[current];
        let candidate_class = context_class(candidate_binding.predicate.required, active);
        let current_class = context_class(current_binding.predicate.required, active);
        let candidate_specificity = predicate_specificity(candidate_binding.predicate);
        let current_specificity = predicate_specificity(current_binding.predicate);
        let candidate_source = source_rank(candidate_binding.source);
        let current_source = source_rank(current_binding.source);
        candidate_class > current_class
            || (candidate_class == current_class
                && (candidate_specificity > current_specificity
                    || (candidate_specificity == current_specificity
                        && (candidate_source > current_source
                            || (candidate_source == current_source
                                && (candidate_binding.priority > current_binding.priority
                                    || (candidate_binding.priority
                                        == current_binding.priority
                                        && candidate_binding.chord.strokes().len()
                                            > current_binding.chord.strokes().len())))))))
    }

    /// Clears all chord progress and fallback state.
    fn clear_pending(&mut self) {
        self.pending.clear();
        self.deadline_ms = None;
        self.fallback_action = None;
        self.fallback_bound_action = None;
    }
}

/// Counts required and excluded context bits as predicate specificity.
fn predicate_specificity(predicate: KeyContextPredicate) -> u32 {
    predicate.required.0.count_ones() + predicate.excluded.0.count_ones()
}

/// Returns the frozen framework, application, and user source ordering.
fn source_rank(source: KeyBindingSource) -> u8 {
    match source {
        KeyBindingSource::Framework => 1,
        KeyBindingSource::App => 2,
        KeyBindingSource::User => 3,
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
