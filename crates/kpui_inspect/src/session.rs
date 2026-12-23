// @author kongweiguang

//! Shared semantic history, diagnostics, performance counters, and action callback contracts.

use crate::protocol::InspectError;
use kpui_diagnostics::DiagnosticReport;
use kpui_diagnostics::semantic_dump::{SemanticHistory, SemanticNode, SemanticSnapshot};

/// Current inspectable runtime counters serialized by `ui_perf`.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct PerfSnapshot {
    pub slots: usize,
    pub scopes: usize,
    pub frame_index: u64,
    pub snapshot_latency_us: u64,
    pub retained_revisions: usize,
    pub quads: usize,
    pub scale_factor: f32,
}

impl PerfSnapshot {
    /// Creates counters for one completed frame; retained revision count is filled by session state.
    #[must_use]
    pub const fn new(
        slots: usize,
        scopes: usize,
        frame_index: u64,
        snapshot_latency_us: u64,
        quads: usize,
        scale_factor: f32,
    ) -> Self {
        Self {
            slots,
            scopes,
            frame_index,
            snapshot_latency_us,
            retained_revisions: 0,
            quads,
            scale_factor,
        }
    }
}

/// Result returned after a validated action has been dispatched.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ActionOutcome {
    pub accepted: bool,
    pub message: String,
    pub revision: u64,
}

impl ActionOutcome {
    /// Creates an accepted action result with a stable message for clients.
    #[must_use]
    pub fn accepted(message: impl Into<String>) -> Self {
        Self {
            accepted: true,
            message: message.into(),
            revision: 0,
        }
    }
    /// Sets the semantic revision committed by the host after dispatch.
    #[must_use]
    pub const fn with_revision(mut self, revision: u64) -> Self {
        self.revision = revision;
        self
    }
}

/// Host callback contract for executing an action against the live application runtime.
pub trait InspectHandler: Send + Sync {
    /// Applies one action to a node that the server already validated as live.
    fn handle(&self, node_id: u64, action: &str) -> Result<ActionOutcome, InspectError>;
}

impl<F> InspectHandler for F
where
    F: Fn(u64, &str) -> Result<ActionOutcome, InspectError> + Send + Sync,
{
    fn handle(&self, node_id: u64, action: &str) -> Result<ActionOutcome, InspectError> {
        self(node_id, action)
    }
}

/// Mutable inspection data shared by request workers under one mutex.
#[derive(Clone, Debug)]
pub struct InspectState {
    history: SemanticHistory,
    diagnostics: DiagnosticReport,
    perf: PerfSnapshot,
}

impl InspectState {
    /// Creates a session state and seeds the semantic history with its first redacted revision.
    #[must_use]
    pub fn new(
        initial: SemanticSnapshot,
        diagnostics: DiagnosticReport,
        mut perf: PerfSnapshot,
    ) -> Self {
        let mut history = SemanticHistory::new();
        history.push(initial);
        perf.retained_revisions = history.len();
        Self {
            history,
            diagnostics,
            perf,
        }
    }

    /// Pushes a new immutable redacted revision and synchronizes the retained-window counter.
    pub fn push_snapshot(&mut self, snapshot: SemanticSnapshot) {
        self.history.push(snapshot);
        self.perf.retained_revisions = self.history.len();
    }

    /// Replaces diagnostics produced by the latest lint pass.
    pub fn set_diagnostics(&mut self, diagnostics: DiagnosticReport) {
        self.diagnostics = diagnostics;
    }

    /// Replaces counters from the current runtime frame.
    pub fn set_perf(&mut self, mut perf: PerfSnapshot) {
        perf.retained_revisions = self.history.len();
        self.perf = perf;
    }

    /// Returns the bounded semantic revision history.
    #[must_use]
    pub const fn history(&self) -> &SemanticHistory {
        &self.history
    }

    /// Returns mutable access needed to build protocol diffs under the session lock.
    pub fn history_mut(&mut self) -> &mut SemanticHistory {
        &mut self.history
    }

    /// Returns the current diagnostic report.
    #[must_use]
    pub const fn diagnostics(&self) -> &DiagnosticReport {
        &self.diagnostics
    }

    /// Returns the latest runtime counters.
    #[must_use]
    pub const fn perf(&self) -> &PerfSnapshot {
        &self.perf
    }

    /// Finds a retained node by its packed generational identity.
    #[must_use]
    pub fn node(&self, raw_id: u64) -> Option<&SemanticNode> {
        self.history
            .current()?
            .nodes()
            .iter()
            .find(|node| node.id().raw() == raw_id)
    }

    /// Returns the current semantic revision or zero for an unseeded history.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.history
            .current()
            .map_or(0, |snapshot| snapshot.revision().get())
    }
}
