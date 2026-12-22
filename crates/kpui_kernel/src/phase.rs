// @author kongweiguang

//! One-way reentrancy-safe phase state machine (7 active phases + `Idle`) and callback-depth guard.

use core::fmt;

/// Runtime execution phase enum (7 active phases + `Idle`).
///
/// Constraint: state mutation is legal only in `Reduce`, slot emission only in `Emit`, and effects/syscalls only in
/// `Effects`. Transition authority is private to the kernel scheduler (`pub(crate)`); any out-of-order jump or transition
/// while inside a callback returns `PhaseError` (`KUI018`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Phase {
    /// Idle wait state (the only state allowed to drain external events synchronously without deferring platform callbacks).
    #[default]
    Idle,
    /// Input normalization and action route lookup phase.
    Dispatch,
    /// Pure synchronous transaction reduction phase (the only phase allowed to mutate domain and component state).
    Reduce,
    /// Atomic snapshot publication and topic dirty-range marking phase.
    Commit,
    /// Monomorphized `SlotWriter` emit and sibling reconciliation phase for dirty scopes.
    Emit,
    /// Constraint layout solving and viewport virtual-row measurement phase.
    Layout,
    /// Retained scene update, accessibility semantics export, and frame paint/submit phase.
    PaintAndSemantics,
    /// Post-commit side-effect execution phase (async task dispatch and window commands).
    Effects,
}

impl Phase {
    /// Reports whether advancing to `next` conforms to the authoritative one-way phase graph (spec `01` §6.3).
    ///
    /// Legal transitions (main pipeline plus controlled shortcuts and bounded cascades):
    /// - `Idle -> Dispatch`
    /// - `Dispatch -> Reduce | Idle`
    /// - `Reduce -> Commit | Idle`
    /// - `Commit -> Reduce` (bounded synchronous in-tx cascade, `<= 4` rounds)
    /// - `Commit -> Emit` (when `DirtyFlags::EMIT` scopes exist)
    /// - `Commit -> Layout` (no dirty `Emit` scopes, only `MEASURE | PLACE` geometry invalidation)
    /// - `Commit -> PaintAndSemantics` (fast path for high-frequency `PropBinding` paint/composite animations)
    /// - `Commit -> Effects | Idle`
    /// - `Emit -> Layout | PaintAndSemantics`
    /// - `Layout -> PaintAndSemantics`
    /// - `PaintAndSemantics -> Effects`
    /// - `Effects -> Dispatch` (drain deferred platform queue), `Effects -> Reduce` (immediate sync effect reply, sharing the `4`-round cap), or `Effects -> Idle`.
    #[inline]
    #[must_use]
    pub const fn can_advance_to(self, next: Self) -> bool {
        is_legal_transition(self, next)
    }
}

/// Authoritative phase transition table (single source of truth shared by scheduler and conformance tests).
#[inline]
#[must_use]
pub const fn is_legal_transition(from: Phase, to: Phase) -> bool {
    matches!(
        (from, to),
        (Phase::Idle, Phase::Dispatch)
            | (Phase::Dispatch, Phase::Reduce | Phase::Idle)
            | (Phase::Reduce, Phase::Commit | Phase::Idle)
            | (
                Phase::Commit,
                Phase::Reduce
                    | Phase::Emit
                    | Phase::Layout
                    | Phase::PaintAndSemantics
                    | Phase::Effects
                    | Phase::Idle
            )
            | (Phase::Emit, Phase::Layout | Phase::PaintAndSemantics)
            | (Phase::Layout, Phase::PaintAndSemantics)
            | (Phase::PaintAndSemantics, Phase::Effects)
            | (
                Phase::Effects,
                Phase::Dispatch | Phase::Reduce | Phase::Idle
            )
    )
}

/// Phase lock validation and transition error (maps to diagnostic `KUI018`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhaseError {
    /// Current active phase does not match the phase required by the operation.
    UnexpectedPhase { current: Phase, required: Phase },
    /// Attempted an illegal jump violating the one-way execution graph.
    IllegalTransition { from: Phase, to: Phase },
    /// Attempted a synchronous phase advance while inside a native callback or user hook (`callback_depth > 0`).
    ProhibitedReentry,
    /// Callback nesting depth was already `0` on leave.
    CallbackDepthUnderflow,
    /// Synchronous nested callback depth exceeded `u32::MAX`.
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
            Self::ProhibitedReentry => {
                write!(f, "phase transition prohibited while callback_depth > 0")
            }
            Self::CallbackDepthUnderflow => write!(f, "callback depth underflow on leave_callback"),
            Self::CallbackDepthOverflow => write!(f, "callback depth overflow on enter_callback"),
        }
    }
}

impl core::error::Error for PhaseError {}

/// Runtime one-way phase lock and native callback reentrancy depth guard.
///
/// Rationale: on Win32, calling `CreateWindowExW` or `SetWindowPos` during `Effects` synchronously re-enters `WndProc` on
/// the same thread stack. Whenever `current != Phase::Idle` **or** `callback_depth > 0`, external callbacks must be queued
/// for deferred drain, and all synchronous phase transitions are forbidden while `callback_depth > 0`.
#[derive(Debug)]
pub struct PhaseGuard {
    current: Phase,
    callback_depth: u32,
}

impl Default for PhaseGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl PhaseGuard {
    /// Creates a phase guard starting in `Phase::Idle` with callback depth `0`.
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            current: Phase::Idle,
            callback_depth: 0,
        }
    }

    /// Returns the current execution phase.
    #[inline]
    #[must_use]
    pub const fn current(&self) -> Phase {
        self.current
    }

    /// Returns the current nesting depth of synchronous native callbacks.
    #[inline]
    #[must_use]
    pub const fn callback_depth(&self) -> u32 {
        self.callback_depth
    }

    /// Reports whether an incoming synchronous platform event must be deferred instead of starting a new frame immediately.
    #[inline]
    #[must_use]
    pub const fn must_defer_platform_callback(&self) -> bool {
        !matches!(self.current, Phase::Idle) || self.callback_depth > 0
    }

    /// Asserts that the current phase equals `expected`.
    #[inline]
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

    /// Starts a new event dispatch round from `Phase::Idle` (rejects reentrancy when non-`Idle` or `callback_depth > 0`).
    #[inline]
    pub fn begin_dispatch(&mut self) -> Result<(), PhaseError> {
        self.require(Phase::Idle)?;
        self.advance_to(Phase::Dispatch)
    }

    /// Kernel-private: advances one-way along the checked graph; rejects synchronous reentrancy when `callback_depth > 0`.
    #[inline]
    pub(crate) fn advance_to(&mut self, next: Phase) -> Result<(), PhaseError> {
        if self.callback_depth > 0 {
            return Err(PhaseError::ProhibitedReentry);
        }
        if self.current.can_advance_to(next) {
            self.current = next;
            Ok(())
        } else {
            Err(PhaseError::IllegalTransition {
                from: self.current,
                to: next,
            })
        }
    }

    /// Marks entry into a native callback or user hook, blocking reentrant phase transitions.
    #[inline]
    pub fn enter_callback(&mut self) -> Result<(), PhaseError> {
        self.callback_depth = self
            .callback_depth
            .checked_add(1)
            .ok_or(PhaseError::CallbackDepthOverflow)?;
        Ok(())
    }

    /// Marks exit from a native callback or user hook.
    #[inline]
    pub fn leave_callback(&mut self) -> Result<(), PhaseError> {
        self.callback_depth = self
            .callback_depth
            .checked_sub(1)
            .ok_or(PhaseError::CallbackDepthUnderflow)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_guard_rejects_illegal_jumps_and_blocks_transitions_while_callback_active() {
        let mut guard = PhaseGuard::new();
        assert_eq!(
            guard.advance_to(Phase::Emit),
            Err(PhaseError::IllegalTransition {
                from: Phase::Idle,
                to: Phase::Emit,
            })
        );
        assert_eq!(guard.current(), Phase::Idle);

        // Even a legal Idle -> Dispatch edge is rejected while inside an OS callback frame.
        guard.enter_callback().unwrap();
        assert_eq!(
            guard.advance_to(Phase::Dispatch),
            Err(PhaseError::ProhibitedReentry)
        );
        assert_eq!(guard.current(), Phase::Idle);
        guard.leave_callback().unwrap();
    }

    #[test]
    fn phase_guard_supports_full_frame_and_authoritative_cascade_and_layout_shortcuts() {
        let mut guard = PhaseGuard::new();
        assert!(!guard.must_defer_platform_callback());

        // 1. Commit -> Reduce bounded cascade, then Commit -> Layout shortcut (no dirty Emit scopes).
        guard.advance_to(Phase::Dispatch).unwrap();
        guard.advance_to(Phase::Reduce).unwrap();
        guard.advance_to(Phase::Commit).unwrap();
        guard.advance_to(Phase::Reduce).unwrap();
        guard.advance_to(Phase::Commit).unwrap();
        guard.advance_to(Phase::Layout).unwrap();
        guard.advance_to(Phase::PaintAndSemantics).unwrap();
        guard.advance_to(Phase::Effects).unwrap();

        // 2. Effects -> Reduce immediate sync completion edge, then Commit -> Emit -> Layout -> Paint -> Effects -> Idle.
        guard.advance_to(Phase::Reduce).unwrap();
        guard.advance_to(Phase::Commit).unwrap();
        guard.advance_to(Phase::Emit).unwrap();
        guard.advance_to(Phase::Layout).unwrap();
        guard.advance_to(Phase::PaintAndSemantics).unwrap();
        guard.advance_to(Phase::Effects).unwrap();
        assert!(guard.must_defer_platform_callback());

        assert_eq!(
            guard.require(Phase::Reduce),
            Err(PhaseError::UnexpectedPhase {
                current: Phase::Effects,
                required: Phase::Reduce,
            })
        );

        guard.advance_to(Phase::Idle).unwrap();
        assert!(!guard.must_defer_platform_callback());
    }
}
