// @author kongweiguang
#![deny(unsafe_code)]

//! Scenario dispatch, active WP-02 workload declarations, and shared benchmark reports.

mod contract_baseline;
mod desktop_painted_10k;
mod stress_10k;
mod theme_switch;
mod virtual_1m;
mod virtual_1m_init;
mod warm_emit_commit;

use crate::abi::check_abi_invariants;
use crate::alloc_probe::{CountingAlloc, SelfTestReport};
use crate::quantiles::Quantiles;
use kpui_layout::BlockSummary;
use std::mem::size_of;

/// Total 10k-node framework heap budget from the engineering guardrails.
pub(crate) const MAX_10K_NODE_HEAP_BYTES: usize = 3_145_728;
/// Structural records are limited to 1.50 MiB of the total 10k-node budget.
pub(crate) const STRUCTURAL_HEAP_BUDGET_BYTES: usize = 1_572_864;
/// Default compact text cache is limited to 768 KiB.
pub(crate) const TEXT_CACHE_BUDGET_BYTES: usize = 786_432;
/// Transient scratch and page slack are limited to 768 KiB.
pub(crate) const SCRATCH_BUDGET_BYTES: usize = 786_432;

/// A named benchmark result with warm-window timing and allocation evidence.
#[derive(Clone, Debug)]
pub(crate) struct ScenarioReport {
    pub(crate) name: String,
    pub(crate) iterations: usize,
    pub(crate) warmup_frames: usize,
    pub(crate) sample_count: usize,
    pub(crate) alloc_count: u64,
    pub(crate) steady_alloc_bytes: u64,
    pub(crate) committed_heap_bytes: u64,
    pub(crate) peak_staging_bytes: u64,
    pub(crate) committed_pool_bytes: Option<u64>,
    pub(crate) text_heap_bytes: Option<u64>,
    pub(crate) peak_live_bytes: Option<u64>,
    pub(crate) measurement_notes: Option<String>,
    pub(crate) percentiles_us: Option<Quantiles>,
    pub(crate) measurement_boundary: String,
}

/// Fixed baseline warm-up frame count shared by scenario results and metadata.
pub(crate) const WARMUP_FRAMES: usize = warm_emit_commit::WARMUP_FRAMES;
/// Fixed baseline timing sample count shared by scenario results and metadata.
pub(crate) const SAMPLE_COUNT: usize = warm_emit_commit::SAMPLE_COUNT;

/// A scenario failure carries a stable code so inactive work packages never appear successful.
#[derive(Clone, Debug)]
pub(crate) struct ScenarioError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

/// Dispatches only scenarios implemented in this work package and rejects all deferred names.
pub(crate) fn run_named_scenario(
    name: &str,
    allocator: &CountingAlloc,
) -> Result<ScenarioReport, ScenarioError> {
    match name {
        "contract_baseline" => contract_baseline::run(allocator),
        "warm_emit_commit" => warm_emit_commit::run(allocator),
        "stress_10k_240hz" => stress_10k::run(allocator),
        "desktop_painted_10k" => desktop_painted_10k::run(allocator),
        "virtual_1m_init" => virtual_1m_init::run(),
        "virtual_1m_splice" => virtual_1m::run(),
        "theme_switch_10k" => theme_switch::run(allocator),
        other => Err(ScenarioError {
            code: "scenario_not_active",
            message: format!(
                "scenario '{other}' is not active in this work package (active: contract_baseline, warm_emit_commit, virtual_1m_init, virtual_1m_splice, stress_10k_240hz, desktop_painted_10k, theme_switch_10k)"
            ),
        }),
    }
}

/// Runs ABI, allocation, budget, quantile, and intentional-failure checks for `--self-test`.
pub(crate) fn run_self_test(allocator: &CountingAlloc) -> Result<SelfTestReport, ScenarioError> {
    check_abi_invariants().map_err(internal_error)?;
    let ten_k_core_bytes = 10_000 * size_of::<kpui_kernel::Slot>()
        + 10_000 * size_of::<kpui_layout::LayoutBox>()
        + 2_000 * kpui_kernel::ACTION_BINDING_BYTES
        + 500 * size_of::<kpui_kernel::PropBinding>();
    verify_budget(
        "10k structural records",
        ten_k_core_bytes,
        STRUCTURAL_HEAP_BUDGET_BYTES,
    )?;
    let total_budget =
        STRUCTURAL_HEAP_BUDGET_BYTES + TEXT_CACHE_BUDGET_BYTES + SCRATCH_BUDGET_BYTES;
    if total_budget != MAX_10K_NODE_HEAP_BYTES {
        return Err(internal_error(
            "10k heap budget components do not sum to the total",
        ));
    }
    let million_row_index_bytes = 3_907 * size_of::<BlockSummary>();
    verify_budget(
        "million-row leaf summaries",
        million_row_index_bytes,
        62_512,
    )?;

    let before_spike = allocator.snapshot();
    let spike = std::hint::black_box(Vec::<u8>::with_capacity(4096));
    let after_spike = allocator.snapshot();
    drop(spike);
    let (spike_calls, probed_spike_bytes) = after_spike.allocation_delta(before_spike);
    if spike_calls == 0 || probed_spike_bytes < 4096 {
        return Err(internal_error(format!(
            "allocator did not observe 4096B allocation (calls={spike_calls}, bytes={probed_spike_bytes})"
        )));
    }

    let warm = warm_emit_commit::run_probe(
        allocator,
        warm_emit_commit::WARMUP_FRAMES,
        warm_emit_commit::SAMPLE_COUNT,
    )
    .map_err(internal_error)?;
    verify_budget(
        "warmed emit/reconcile/reclaim steady-state allocation",
        warm.alloc_bytes as usize,
        0,
    )?;
    let alloc_fail = verify_budget("deliberate steady allocation", 4096, 0);
    let binary_fail = verify_budget("deliberate binary cap", 2_500_001, 2_500_000);
    if alloc_fail.is_ok() || binary_fail.is_ok() {
        return Err(internal_error(
            "deliberate over-budget probe unexpectedly succeeded",
        ));
    }
    Ok(SelfTestReport {
        ten_k_core_bytes,
        million_row_index_bytes,
        warmed_emit_alloc_bytes: warm.alloc_bytes,
        probed_spike_bytes,
        deliberate_failure_caught: true,
        structural_budget_bytes: STRUCTURAL_HEAP_BUDGET_BYTES,
        text_cache_budget_bytes: TEXT_CACHE_BUDGET_BYTES,
        scratch_budget_bytes: SCRATCH_BUDGET_BYTES,
    })
}

/// Returns a stable scenario error for an internal contract failure.
pub(crate) fn internal_error(message: impl Into<String>) -> ScenarioError {
    ScenarioError {
        code: "scenario_failed",
        message: message.into(),
    }
}

/// Enforces an inclusive byte budget and reports both values on failure.
pub(crate) fn verify_budget(
    label: &str,
    measured: usize,
    limit: usize,
) -> Result<(), ScenarioError> {
    if measured > limit {
        Err(internal_error(format!(
            "budget violation [{label}]: measured {measured}B exceeds cap {limit}B"
        )))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms the three separately owned memory budgets sum to exactly 3 MiB.
    #[test]
    fn ten_k_heap_budget_is_partitioned_without_rounding() {
        assert_eq!(
            STRUCTURAL_HEAP_BUDGET_BYTES + TEXT_CACHE_BUDGET_BYTES + SCRATCH_BUDGET_BYTES,
            MAX_10K_NODE_HEAP_BYTES
        );
    }

    /// Confirms a deferred scenario is an explicit structured failure.
    #[test]
    fn inactive_scenario_returns_stable_error_code() {
        let allocator = CountingAlloc::new();
        let error = run_named_scenario("virtual_2m_splice", &allocator).unwrap_err();
        assert_eq!(error.code, "scenario_not_active");
    }
}
