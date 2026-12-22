// @author kongweiguang

#![deny(unsafe_code)]

//! Deterministic headless KPUI test host, replay tools, and logical reconstruction oracle.

mod budget;
mod clock;
mod config;
mod effects;
mod events;
mod host;
mod oracle;
mod runtime;
pub mod shrinker;

pub use budget::{Budget, BudgetExceeded, BudgetMeasure, BudgetViolation, FrameMetrics};
pub use clock::{ClockAdvance, ClockError, ManualClock, TimerId};
pub use config::{ClockMode, TestConfig, TestError};
pub use effects::{DeterministicEffectQueue, EffectLoopError, ExecutionMode, SettleReport};
pub use events::{EventLog, TestEvent};
pub use host::{FrameReport, TestHost};
pub use oracle::{
    AuthoritativeRuntimeSnapshot, CanonicalScope, CanonicalSlot, DivergenceKind, DivergenceReport,
    EquivalenceReport,
};
pub use runtime::{InteractionState, RuntimeView, TestApplication, TestContext, TestRuntime};

#[cfg(test)]
mod tests;
