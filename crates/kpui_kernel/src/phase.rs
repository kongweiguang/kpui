// @author kongweiguang

//! Checked one-way execution phases, post-commit scheduling, and callback-depth reentry protection.

use core::fmt;
use kpui_types::DirtyFlags;

/// Runtime execution phase enum with seven active phases and the idle state.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Phase {
    /// Wait state where external events may start synchronously.
    #[default]
    Idle,
    /// Input normalization and action route lookup.
    Dispatch,
    /// Synchronous transaction reduction.
    Reduce,
    /// Atomic state snapshot publication and invalidation.
    Commit,
    /// Component emission and sibling reconciliation.
    Emit,
    /// Constraint solving and placement.
    Layout,
    /// Retained scene, accessibility, and frame paint work.
    PaintAndSemantics,
    /// Post-commit effects and platform commands.
    Effects,
}

impl Phase {
    /// Reports whether the authoritative transition table permits the requested edge.
    #[must_use]
    pub const fn can_advance_to(self, next: Self) -> bool {
        is_legal_transition(self, next)
    }
}

/// Returns whether `(from, to)` is one of the twenty legal scheduler edges.
#[must_use]
pub const fn is_legal_transition(from: Phase, to: Phase) -> bool {
    matches!(
        (from, to),
        (Phase::Idle, Phase::Dispatch)
            | (
                Phase::Dispatch,
                Phase::Idle
                    | Phase::Reduce
                    | Phase::Emit
                    | Phase::Layout
                    | Phase::PaintAndSemantics
            )
            | (Phase::Reduce, Phase::Commit)
            | (
                Phase::Commit,
                Phase::Idle
                    | Phase::Reduce
                    | Phase::Emit
                    | Phase::Layout
                    | Phase::PaintAndSemantics
                    | Phase::Effects
            )
            | (
                Phase::Emit,
                Phase::Layout | Phase::PaintAndSemantics | Phase::Effects
            )
            | (Phase::Layout, Phase::PaintAndSemantics)
            | (Phase::PaintAndSemantics, Phase::Effects)
            | (Phase::Effects, Phase::Idle | Phase::Reduce)
    )
}

/// Inputs used to choose the next phase after commit.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PostCommitInput {
    immediate_cascade_within_budget: bool,
    dirty_emit_scopes: bool,
    dirty_flags: DirtyFlags,
    queued_effects: bool,
}

impl PostCommitInput {
    /// Creates a post-commit input with no pending work.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            immediate_cascade_within_budget: false,
            dirty_emit_scopes: false,
            dirty_flags: DirtyFlags::NONE,
            queued_effects: false,
        }
    }

    /// Sets whether an immediate cascade remains inside the four-round budget.
    #[must_use]
    pub const fn with_immediate_cascade(mut self, enabled: bool) -> Self {
        self.immediate_cascade_within_budget = enabled;
        self
    }

    /// Sets whether any component emission scopes are dirty.
    #[must_use]
    pub const fn with_dirty_emit_scopes(mut self, enabled: bool) -> Self {
        self.dirty_emit_scopes = enabled;
        self
    }

    /// Sets accumulated downstream invalidation flags.
    #[must_use]
    pub const fn with_dirty_flags(mut self, flags: DirtyFlags) -> Self {
        self.dirty_flags = flags;
        self
    }

    /// Sets whether committed effects are queued.
    #[must_use]
    pub const fn with_queued_effects(mut self, enabled: bool) -> Self {
        self.queued_effects = enabled;
        self
    }
}

/// Selects the single deterministic successor after a successful commit.
#[must_use]
pub const fn select_post_commit_phase(input: PostCommitInput) -> Phase {
    if input.immediate_cascade_within_budget {
        Phase::Reduce
    } else if input.dirty_emit_scopes {
        Phase::Emit
    } else if has_any(
        input.dirty_flags,
        DirtyFlags::MEASURE.union(DirtyFlags::PLACE),
    ) {
        Phase::Layout
    } else if has_any(
        input.dirty_flags,
        DirtyFlags::PAINT
            .union(DirtyFlags::COMPOSITE)
            .union(DirtyFlags::DAMAGE)
            .union(DirtyFlags::SEMANTICS)
            .union(DirtyFlags::SPATIAL)
            .union(DirtyFlags::RESOURCE),
    ) {
        Phase::PaintAndSemantics
    } else if input.queued_effects {
        Phase::Effects
    } else {
        Phase::Idle
    }
}

const fn has_any(flags: DirtyFlags, mask: DirtyFlags) -> bool {
    (flags.0 & mask.0) != 0
}

/// Structured phase lock failure, including `KUI018` prohibited callback reentry.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhaseError {
    /// Operation requires a different active phase.
    UnexpectedPhase { current: Phase, required: Phase },
    /// Requested edge is absent from the transition table.
    IllegalTransition { from: Phase, to: Phase },
    /// Synchronous phase advancement was requested inside a callback.
    ProhibitedReentry {
        current: Phase,
        requested: Phase,
        callback_depth: u32,
    },
    /// Callback depth was already zero when leaving.
    CallbackDepthUnderflow,
    /// Callback nesting exceeded the representable depth.
    CallbackDepthOverflow,
}

impl fmt::Display for PhaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedPhase { current, required } => {
                write!(
                    f,
                    "operation requires phase {required:?}, found {current:?}"
                )
            }
            Self::IllegalTransition { from, to } => {
                write!(f, "illegal phase transition from {from:?} to {to:?}")
            }
            Self::ProhibitedReentry {
                current,
                requested,
                callback_depth,
            } => write!(
                f,
                "phase transition from {current:?} to {requested:?} prohibited at callback depth {callback_depth}"
            ),
            Self::CallbackDepthUnderflow => write!(f, "callback depth underflow on leave_callback"),
            Self::CallbackDepthOverflow => write!(f, "callback depth overflow on enter_callback"),
        }
    }
}

impl core::error::Error for PhaseError {}

/// Runtime phase lock and callback nesting counter.
#[derive(Debug, Default)]
pub struct PhaseGuard {
    current: Phase,
    callback_depth: u32,
}

impl PhaseGuard {
    /// Creates a guard in `Idle` with no active callback.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            current: Phase::Idle,
            callback_depth: 0,
        }
    }

    /// Returns the active execution phase.
    #[must_use]
    pub const fn current(&self) -> Phase {
        self.current
    }

    /// Returns the number of nested callbacks.
    #[must_use]
    pub const fn callback_depth(&self) -> u32 {
        self.callback_depth
    }

    /// Reports whether a platform callback must be deferred.
    #[must_use]
    pub const fn must_defer_platform_callback(&self) -> bool {
        !matches!(self.current, Phase::Idle) || self.callback_depth > 0
    }

    /// Asserts that the current phase equals `expected`.
    pub fn require(&self, expected: Phase) -> Result<(), PhaseError> {
        if self.current == expected {
            Ok(())
        } else {
            Err(PhaseError::UnexpectedPhase {
                current: self.current,
                required: expected,
            })
        }
    }

    /// Starts a dispatch round from `Idle`.
    pub fn begin_dispatch(&mut self) -> Result<(), PhaseError> {
        self.require(Phase::Idle)?;
        self.advance_to(Phase::Dispatch)
    }

    /// Advances the checked graph, rejecting reentry while callback depth is nonzero.
    pub fn advance_to(&mut self, requested: Phase) -> Result<(), PhaseError> {
        if self.callback_depth > 0 {
            return Err(PhaseError::ProhibitedReentry {
                current: self.current,
                requested,
                callback_depth: self.callback_depth,
            });
        }
        if self.current.can_advance_to(requested) {
            self.current = requested;
            Ok(())
        } else {
            Err(PhaseError::IllegalTransition {
                from: self.current,
                to: requested,
            })
        }
    }

    /// Manually increments callback depth for legacy callback boundaries.
    pub fn enter_callback(&mut self) -> Result<(), PhaseError> {
        self.callback_depth = self
            .callback_depth
            .checked_add(1)
            .ok_or(PhaseError::CallbackDepthOverflow)?;
        Ok(())
    }

    /// Manually decrements callback depth for legacy callback boundaries.
    pub fn leave_callback(&mut self) -> Result<(), PhaseError> {
        self.callback_depth = self
            .callback_depth
            .checked_sub(1)
            .ok_or(PhaseError::CallbackDepthUnderflow)?;
        Ok(())
    }

    /// Enters a callback whose nesting depth is restored automatically on drop.
    pub fn callback_guard(&mut self) -> Result<CallbackDepthGuard<'_>, PhaseError> {
        self.enter_callback()?;
        Ok(CallbackDepthGuard { guard: self })
    }
}

/// RAII callback scope that always restores the phase guard's nesting depth.
#[derive(Debug)]
pub struct CallbackDepthGuard<'a> {
    guard: &'a mut PhaseGuard,
}

impl CallbackDepthGuard<'_> {
    /// Reports the phase held while the callback is active.
    #[must_use]
    pub const fn current(&self) -> Phase {
        self.guard.current
    }

    /// Attempts a transition through the active callback guard for structured reentry reporting.
    #[cfg(test)]
    pub(crate) fn advance_to(&mut self, requested: Phase) -> Result<(), PhaseError> {
        self.guard.advance_to(requested)
    }
}

impl Drop for CallbackDepthGuard<'_> {
    fn drop(&mut self) {
        self.guard.callback_depth = self.guard.callback_depth.saturating_sub(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHASES: [Phase; 8] = [
        Phase::Idle,
        Phase::Dispatch,
        Phase::Reduce,
        Phase::Commit,
        Phase::Emit,
        Phase::Layout,
        Phase::PaintAndSemantics,
        Phase::Effects,
    ];

    #[test]
    fn exhaustive_phase_matrix_has_exactly_twenty_legal_edges() {
        let expected = [
            (Phase::Idle, Phase::Dispatch),
            (Phase::Dispatch, Phase::Idle),
            (Phase::Dispatch, Phase::Reduce),
            (Phase::Dispatch, Phase::Emit),
            (Phase::Dispatch, Phase::Layout),
            (Phase::Dispatch, Phase::PaintAndSemantics),
            (Phase::Reduce, Phase::Commit),
            (Phase::Commit, Phase::Idle),
            (Phase::Commit, Phase::Reduce),
            (Phase::Commit, Phase::Emit),
            (Phase::Commit, Phase::Layout),
            (Phase::Commit, Phase::PaintAndSemantics),
            (Phase::Commit, Phase::Effects),
            (Phase::Emit, Phase::Layout),
            (Phase::Emit, Phase::PaintAndSemantics),
            (Phase::Emit, Phase::Effects),
            (Phase::Layout, Phase::PaintAndSemantics),
            (Phase::PaintAndSemantics, Phase::Effects),
            (Phase::Effects, Phase::Idle),
            (Phase::Effects, Phase::Reduce),
        ];
        let mut legal_count = 0;
        for from in PHASES {
            for to in PHASES {
                let actual = is_legal_transition(from, to);
                let expected_edge = expected.contains(&(from, to));
                assert_eq!(actual, expected_edge, "{from:?} -> {to:?}");
                legal_count += usize::from(actual);
            }
        }
        assert_eq!(legal_count, 20);
        assert!(!is_legal_transition(Phase::Reduce, Phase::Idle));
    }

    #[test]
    fn post_commit_selection_obeys_six_priority_levels_and_normalizes_spatial_resource() {
        assert_eq!(
            select_post_commit_phase(
                PostCommitInput::new()
                    .with_immediate_cascade(true)
                    .with_dirty_emit_scopes(true)
                    .with_dirty_flags(DirtyFlags::MEASURE)
                    .with_queued_effects(true),
            ),
            Phase::Reduce
        );
        assert_eq!(
            select_post_commit_phase(
                PostCommitInput::new()
                    .with_dirty_emit_scopes(true)
                    .with_dirty_flags(DirtyFlags::MEASURE)
                    .with_queued_effects(true),
            ),
            Phase::Emit
        );
        assert_eq!(
            select_post_commit_phase(
                PostCommitInput::new()
                    .with_dirty_flags(DirtyFlags::MEASURE)
                    .with_queued_effects(true),
            ),
            Phase::Layout
        );
        assert_eq!(
            select_post_commit_phase(
                PostCommitInput::new()
                    .with_dirty_flags(DirtyFlags::PAINT)
                    .with_queued_effects(true),
            ),
            Phase::PaintAndSemantics
        );
        assert_eq!(
            select_post_commit_phase(
                PostCommitInput::new()
                    .with_dirty_flags(DirtyFlags::SPATIAL)
                    .with_queued_effects(true),
            ),
            Phase::PaintAndSemantics
        );
        assert_eq!(
            select_post_commit_phase(
                PostCommitInput::new()
                    .with_dirty_flags(DirtyFlags::RESOURCE)
                    .with_queued_effects(true),
            ),
            Phase::PaintAndSemantics
        );
        assert_eq!(
            select_post_commit_phase(PostCommitInput::new().with_queued_effects(true)),
            Phase::Effects
        );
        assert_eq!(
            select_post_commit_phase(PostCommitInput::new()),
            Phase::Idle
        );
    }

    /// Checks that public advancement rejects illegal edges without changing the current phase.
    #[test]
    fn public_advance_to_enforces_the_legal_transition_table() {
        let mut guard = PhaseGuard::new();
        assert_eq!(
            guard.advance_to(Phase::Reduce),
            Err(PhaseError::IllegalTransition {
                from: Phase::Idle,
                to: Phase::Reduce,
            })
        );
        assert_eq!(guard.current(), Phase::Idle);
        assert_eq!(guard.advance_to(Phase::Dispatch), Ok(()));
        assert_eq!(
            guard.advance_to(Phase::Commit),
            Err(PhaseError::IllegalTransition {
                from: Phase::Dispatch,
                to: Phase::Commit,
            })
        );
        assert_eq!(guard.current(), Phase::Dispatch);
    }

    #[test]
    fn callback_guard_reports_structured_reentry_and_restores_depth() {
        let mut guard = PhaseGuard::new();
        {
            let mut callback = guard.callback_guard().unwrap();
            assert_eq!(callback.current(), Phase::Idle);
            assert_eq!(
                callback.advance_to(Phase::Dispatch),
                Err(PhaseError::ProhibitedReentry {
                    current: Phase::Idle,
                    requested: Phase::Dispatch,
                    callback_depth: 1,
                })
            );
        }
        assert_eq!(guard.callback_depth(), 0);
        assert_eq!(guard.advance_to(Phase::Dispatch), Ok(()));
    }
}
