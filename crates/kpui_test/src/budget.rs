// @author kongweiguang

//! Per-frame measurements and explicit hard-budget violations.

use core::fmt;

/// One hard budget dimension available to `Budget`.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetMeasure {
    /// Number of emitted scopes in the last frame.
    EmittedScopes,
    /// Number of nodes measured by the active test application.
    MeasuredNodes,
    /// Heap bytes reported by the application's steady-state allocation probe.
    SteadyAllocBytes,
    /// Number of stale generational handles observed by the application.
    StaleIds,
}

/// A single measured value that exceeded its configured limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BudgetExceeded {
    measure: BudgetMeasure,
    actual: u64,
    limit: u64,
}

impl BudgetExceeded {
    /// Returns the measured budget dimension.
    #[must_use]
    pub const fn measure(self) -> BudgetMeasure {
        self.measure
    }

    /// Returns the observed value.
    #[must_use]
    pub const fn actual(self) -> u64 {
        self.actual
    }

    /// Returns the configured upper bound.
    #[must_use]
    pub const fn limit(self) -> u64 {
        self.limit
    }
}

/// Aggregate report for every budget dimension that failed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BudgetViolation {
    exceeded: Vec<BudgetExceeded>,
}

impl BudgetViolation {
    /// Returns every exceeded dimension in stable declaration order.
    #[must_use]
    pub fn exceeded(&self) -> &[BudgetExceeded] {
        &self.exceeded
    }

    /// Reports whether at least one dimension exceeded its limit.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.exceeded.is_empty()
    }

    fn push_if_exceeded(&mut self, measure: BudgetMeasure, actual: u64, limit: u64) {
        if actual > limit {
            self.exceeded.push(BudgetExceeded {
                measure,
                actual,
                limit,
            });
        }
    }
}

impl fmt::Display for BudgetViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} test budget dimension(s) exceeded",
            self.exceeded.len()
        )
    }
}

impl core::error::Error for BudgetViolation {}

/// Single-frame workload budget with evolving private limits.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    max_emitted_scopes: u32,
    max_measured_nodes: u32,
    max_steady_alloc_bytes: u64,
    max_stale_ids: u32,
}

impl Default for Budget {
    fn default() -> Self {
        Self::new()
    }
}

impl Budget {
    /// Creates an unrestricted workload budget that still rejects stale handles.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            max_emitted_scopes: u32::MAX,
            max_measured_nodes: u32::MAX,
            max_steady_alloc_bytes: u64::MAX,
            max_stale_ids: 0,
        }
    }

    /// Sets the maximum number of scopes allowed to emit in one frame.
    #[must_use]
    pub const fn with_max_emitted_scopes(mut self, value: u32) -> Self {
        self.max_emitted_scopes = value;
        self
    }

    /// Sets the maximum number of measured nodes allowed in one frame.
    #[must_use]
    pub const fn with_max_measured_nodes(mut self, value: u32) -> Self {
        self.max_measured_nodes = value;
        self
    }

    /// Sets the maximum steady-state heap bytes allowed in one frame.
    #[must_use]
    pub const fn with_max_steady_alloc_bytes(mut self, value: u64) -> Self {
        self.max_steady_alloc_bytes = value;
        self
    }

    /// Sets the maximum tolerated stale handle count.
    #[must_use]
    pub const fn with_max_stale_ids(mut self, value: u32) -> Self {
        self.max_stale_ids = value;
        self
    }

    /// Returns the maximum emitted scope count.
    #[must_use]
    pub const fn max_emitted_scopes(&self) -> u32 {
        self.max_emitted_scopes
    }

    /// Returns the maximum measured node count.
    #[must_use]
    pub const fn max_measured_nodes(&self) -> u32 {
        self.max_measured_nodes
    }

    /// Returns the maximum steady-state allocation bytes.
    #[must_use]
    pub const fn max_steady_alloc_bytes(&self) -> u64 {
        self.max_steady_alloc_bytes
    }

    /// Returns the maximum stale handle count.
    #[must_use]
    pub const fn max_stale_ids(&self) -> u32 {
        self.max_stale_ids
    }

    /// Compares all tracked frame measurements against this budget.
    pub(crate) fn check(self, metrics: FrameMetrics) -> BudgetViolation {
        let mut violation = BudgetViolation::default();
        violation.push_if_exceeded(
            BudgetMeasure::EmittedScopes,
            u64::from(metrics.emitted_scopes),
            u64::from(self.max_emitted_scopes),
        );
        violation.push_if_exceeded(
            BudgetMeasure::MeasuredNodes,
            u64::from(metrics.measured_nodes),
            u64::from(self.max_measured_nodes),
        );
        violation.push_if_exceeded(
            BudgetMeasure::SteadyAllocBytes,
            metrics.steady_alloc_bytes,
            self.max_steady_alloc_bytes,
        );
        violation.push_if_exceeded(
            BudgetMeasure::StaleIds,
            u64::from(metrics.stale_ids),
            u64::from(self.max_stale_ids),
        );
        violation
    }
}

/// Counters reported for one headless dispatch frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameMetrics {
    emitted_scopes: u32,
    measured_nodes: u32,
    steady_alloc_bytes: u64,
    stale_ids: u32,
}

impl FrameMetrics {
    /// Returns a zeroed frame counter set.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            emitted_scopes: 0,
            measured_nodes: 0,
            steady_alloc_bytes: 0,
            stale_ids: 0,
        }
    }

    /// Adds emitted scopes to the frame's measured count.
    pub fn add_emitted_scopes(&mut self, count: u32) {
        self.emitted_scopes = self.emitted_scopes.saturating_add(count);
    }

    /// Adds measured nodes to the frame's measured count.
    pub fn add_measured_nodes(&mut self, count: u32) {
        self.measured_nodes = self.measured_nodes.saturating_add(count);
    }

    /// Adds bytes reported by a steady-state allocator probe.
    pub fn add_steady_alloc_bytes(&mut self, count: u64) {
        self.steady_alloc_bytes = self.steady_alloc_bytes.saturating_add(count);
    }

    /// Adds stale handle observations to the frame's measured count.
    pub fn add_stale_ids(&mut self, count: u32) {
        self.stale_ids = self.stale_ids.saturating_add(count);
    }

    /// Returns the number of emitted scopes.
    #[must_use]
    pub const fn emitted_scopes(self) -> u32 {
        self.emitted_scopes
    }

    /// Returns the number of measured nodes.
    #[must_use]
    pub const fn measured_nodes(self) -> u32 {
        self.measured_nodes
    }

    /// Returns steady-state allocation bytes reported by the application.
    #[must_use]
    pub const fn steady_alloc_bytes(self) -> u64 {
        self.steady_alloc_bytes
    }

    /// Returns stale generational handles observed by the application.
    #[must_use]
    pub const fn stale_ids(self) -> u32 {
        self.stale_ids
    }
}
