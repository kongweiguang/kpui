// @author kongweiguang

//! FIFO effect settling with a hard work bound and replay-side suppression.

use core::fmt;
use kpui_diagnostics::DiagCode;
use kpui_kernel::Effect;
use std::collections::VecDeque;

type EffectHandler = dyn FnMut(Effect) -> Vec<Effect>;

/// Side-effect policy attached to one runtime execution.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExecutionMode {
    /// Normal host operation; settled effects reach the configured handler.
    #[default]
    Live,
    /// Replay operation; effects are discarded before any handler can run.
    ReadOnlyReplay,
}

/// Structured `KUI012` error when a cascade remains active at its step bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffectLoopError {
    max_steps: u32,
    remaining: usize,
}

impl EffectLoopError {
    /// Returns the diagnostic code for an overlong immediate cascade.
    #[must_use]
    pub const fn code(self) -> DiagCode {
        DiagCode::IdleWakeupLeak
    }

    /// Returns the configured per-call work bound.
    #[must_use]
    pub const fn max_steps(self) -> u32 {
        self.max_steps
    }

    /// Returns the number of effects still waiting after the bound.
    #[must_use]
    pub const fn remaining(self) -> usize {
        self.remaining
    }
}

impl fmt::Display for EffectLoopError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} effect(s) remain after {} steps ({})",
            self.remaining,
            self.max_steps,
            self.code().as_str()
        )
    }
}

impl core::error::Error for EffectLoopError {}

/// Summary of one bounded queue drain.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SettleReport {
    executed: u32,
    remaining: usize,
    suppressed: u64,
}

impl SettleReport {
    /// Returns effects handled by this settle call.
    #[must_use]
    pub const fn executed(self) -> u32 {
        self.executed
    }

    /// Returns effects still queued after this settle call.
    #[must_use]
    pub const fn remaining(self) -> usize {
        self.remaining
    }

    /// Returns replay effects suppressed before reaching a handler.
    #[must_use]
    pub const fn suppressed(self) -> u64 {
        self.suppressed
    }
}

/// Deterministic FIFO queue whose handler may append follow-up effects.
pub struct DeterministicEffectQueue {
    mode: ExecutionMode,
    pending: VecDeque<Effect>,
    handler: Option<Box<EffectHandler>>,
    executed_total: u64,
    suppressed_total: u64,
}

impl fmt::Debug for DeterministicEffectQueue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeterministicEffectQueue")
            .field("mode", &self.mode)
            .field("pending", &self.pending)
            .field("has_handler", &self.handler.is_some())
            .field("executed_total", &self.executed_total)
            .field("suppressed_total", &self.suppressed_total)
            .finish()
    }
}

impl Default for DeterministicEffectQueue {
    fn default() -> Self {
        Self::new(ExecutionMode::Live)
    }
}

impl DeterministicEffectQueue {
    /// Creates an empty effect queue under the supplied replay policy.
    #[must_use]
    pub fn new(mode: ExecutionMode) -> Self {
        Self {
            mode,
            pending: VecDeque::new(),
            handler: None,
            executed_total: 0,
            suppressed_total: 0,
        }
    }

    /// Replaces the effect consumer used by subsequent settle calls.
    pub fn set_handler(&mut self, handler: impl FnMut(Effect) -> Vec<Effect> + 'static) {
        self.handler = Some(Box::new(handler));
    }

    /// Queues an effect in FIFO order or suppresses it during read-only replay.
    pub fn enqueue(&mut self, effect: Effect) {
        if self.mode == ExecutionMode::ReadOnlyReplay {
            self.suppressed_total = self.suppressed_total.saturating_add(1);
        } else {
            self.pending.push_back(effect);
        }
    }

    /// Drains ready effects without advancing a clock or sleeping.
    pub fn settle(&mut self, max_steps: u32) -> Result<SettleReport, EffectLoopError> {
        let suppressed_before = self.suppressed_total;
        let mut executed = 0u32;
        while let Some(effect) = self.pending.pop_front() {
            if executed == max_steps {
                self.pending.push_front(effect);
                return Err(EffectLoopError {
                    max_steps,
                    remaining: self.pending.len(),
                });
            }
            executed = executed.saturating_add(1);
            self.executed_total = self.executed_total.saturating_add(1);
            if let Some(handler) = self.handler.as_mut() {
                self.pending.extend(handler(effect));
            }
        }
        Ok(SettleReport {
            executed,
            remaining: self.pending.len(),
            suppressed: self.suppressed_total.saturating_sub(suppressed_before),
        })
    }

    /// Returns the number of effects waiting to settle.
    #[must_use]
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// Returns effects consumed by handlers since construction.
    #[must_use]
    pub const fn executed_total(&self) -> u64 {
        self.executed_total
    }

    /// Returns effects blocked by read-only replay since construction.
    #[must_use]
    pub const fn suppressed_total(&self) -> u64 {
        self.suppressed_total
    }

    /// Returns the active effect execution mode.
    #[must_use]
    pub const fn mode(&self) -> ExecutionMode {
        self.mode
    }
}
