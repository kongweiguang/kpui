// @author kongweiguang
#![deny(unsafe_code)]

//! Million-row initial leaf-summary memory budget scenario.

use super::{ScenarioReport, internal_error, verify_budget};
use kpui_layout::BlockSummary;
use std::mem::size_of;

/// Measures the baseline million-row leaf summaries without activating future splice scenarios.
pub(crate) fn run() -> Result<ScenarioReport, super::ScenarioError> {
    let blocks = BlockSummary::initial_for_rows(1_000_000, 24.0)
        .map_err(|error| internal_error(format!("virtual_1m_init failed: {error}")))?;
    let bytes = blocks.len() * size_of::<BlockSummary>();
    verify_budget("virtual_1m_leaf_summaries", bytes, 62_512)?;
    Ok(ScenarioReport {
        name: "virtual_1m_init".to_owned(),
        iterations: 1,
        warmup_frames: 0,
        sample_count: 0,
        alloc_count: 0,
        steady_alloc_bytes: 0,
        committed_heap_bytes: bytes as u64,
        peak_staging_bytes: 0,
        committed_pool_bytes: None,
        text_heap_bytes: None,
        peak_live_bytes: None,
        measurement_notes: None,
        percentiles_us: None,
        measurement_boundary:
            "BlockSummary::initial_for_rows construction and retained summary capacity".to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms the one-million-row initial summaries remain within the frozen Wave-1 budget.
    #[test]
    fn million_row_initial_summaries_fit_budget() {
        let report = run().unwrap();
        assert_eq!(report.committed_heap_bytes, 62_512);
    }
}
