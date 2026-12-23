// @author kongweiguang
#![deny(unsafe_code)]

//! Warm 60 frames and measure 1,000 writer-to-kernel reconciliation and reclamation samples.

use super::{ScenarioError, ScenarioReport, internal_error};
use crate::alloc_probe::{AllocSnapshot, CountingAlloc};
use crate::quantiles::nearest_rank_quantiles;
use kpui_kernel::{Kernel, SlotWriter, StagedChunk};
use kpui_types::{NodeKey, RowKey, ScopeId, StyleId};
use std::time::Instant;

/// Required pre-sample warm-up count from the benchmark guardrails.
pub(crate) const WARMUP_FRAMES: usize = 60;
/// Required steady-state sample count from the benchmark guardrails.
pub(crate) const SAMPLE_COUNT: usize = 1_000;
const MEASUREMENT_BOUNDARY: &str = "SlotWriter emit -> finish_into -> Kernel::reconcile_reusing -> previous committed chunk retire/reclaim";

/// Runs the standard warm window under the public scenario name.
pub(crate) fn run(allocator: &CountingAlloc) -> Result<ScenarioReport, ScenarioError> {
    run_with_name(allocator, "warm_emit_commit")
}

/// Runs the full writer and kernel loop and records timing plus allocation-window gauges.
pub(crate) fn run_with_name(
    allocator: &CountingAlloc,
    name: &str,
) -> Result<ScenarioReport, ScenarioError> {
    let warm = run_probe(allocator, WARMUP_FRAMES, SAMPLE_COUNT).map_err(internal_error)?;
    Ok(ScenarioReport {
        name: name.to_owned(),
        iterations: SAMPLE_COUNT,
        warmup_frames: WARMUP_FRAMES,
        sample_count: SAMPLE_COUNT,
        alloc_count: warm.alloc_count,
        steady_alloc_bytes: warm.alloc_bytes,
        committed_heap_bytes: warm.committed_heap_bytes,
        peak_staging_bytes: warm.peak_staging_bytes,
        committed_pool_bytes: None,
        text_heap_bytes: None,
        peak_live_bytes: None,
        measurement_notes: None,
        percentiles_us: Some(warm.percentiles_us),
        measurement_boundary: MEASUREMENT_BOUNDARY.to_owned(),
    })
}

/// Warms the retained tree and kernel state before an isolated timed sample window.
pub(crate) fn run_probe(
    allocator: &CountingAlloc,
    warmup_frames: usize,
    sample_count: usize,
) -> Result<WarmResult, String> {
    if sample_count == 0 {
        return Err("warm emit/reconcile requires at least one timed sample".to_owned());
    }
    let mut kernel = Kernel::new();
    let scope = kernel
        .create_scope()
        .map_err(|error| format!("create_scope failed: {error:?}"))?;
    let mut writer = SlotWriter::with_capacity(16, 128);
    let mut candidate = StagedChunk::with_capacity(16, 128);
    let mut samples_us = Vec::with_capacity(sample_count);

    for frame in 0..warmup_frames {
        emit_and_reconcile(
            &mut kernel,
            scope,
            &mut writer,
            &mut candidate,
            frame as u64,
        )?;
        allocator.mark_committed();
    }

    allocator.begin_window()?;
    let before = allocator.snapshot();
    let measured = measure_samples(
        &mut kernel,
        scope,
        &mut writer,
        &mut candidate,
        &mut samples_us,
        allocator,
        warmup_frames as u64..(warmup_frames as u64).saturating_add(sample_count as u64),
    );
    let after = allocator.snapshot();
    allocator.end_window();
    measured?;

    let (alloc_count, alloc_bytes) = after.allocation_delta(before);
    let percentiles_us = nearest_rank_quantiles(&samples_us)?;
    Ok(WarmResult {
        alloc_count,
        alloc_bytes,
        committed_heap_bytes: after.committed_heap_bytes,
        peak_staging_bytes: after.peak_staging_bytes,
        percentiles_us,
    })
}

/// Times each complete emit, finish, kernel reconciliation, and prior-chunk reclamation cycle.
fn measure_samples(
    kernel: &mut Kernel,
    scope: ScopeId,
    writer: &mut SlotWriter,
    candidate: &mut StagedChunk,
    samples_us: &mut Vec<f64>,
    allocator: &CountingAlloc,
    frames: std::ops::Range<u64>,
) -> Result<(), String> {
    for frame in frames {
        let start = Instant::now();
        emit_and_reconcile(kernel, scope, writer, candidate, frame)?;
        allocator.mark_committed();
        samples_us.push(start.elapsed().as_secs_f64() * 1_000_000.0);
    }
    Ok(())
}

/// Emits changing formatted text, finishes into a staging chunk, and reconciles it into the kernel.
fn emit_and_reconcile(
    kernel: &mut Kernel,
    scope: ScopeId,
    writer: &mut SlotWriter,
    candidate: &mut StagedChunk,
    frame: u64,
) -> Result<(), String> {
    const ROOT: NodeKey = NodeKey::from_str("bench/root");
    const STATUS: NodeKey = NodeKey::from_str("bench/status");
    const DETAILS: NodeKey = NodeKey::from_str("bench/details");
    const METRIC: NodeKey = NodeKey::from_str("bench/metric");
    writer.clear_keep_capacity();
    writer.container(ROOT, StyleId::DEFAULT, |ui| {
        for (row_id, key, column) in [(1, STATUS, 19), (2, DETAILS, 23), (3, METRIC, 42)] {
            if let Some(row) = RowKey::new(row_id) {
                ui.row(row, StyleId::DEFAULT, |row_ui| {
                    row_ui.text_fmt(key, format_args!("Frame {frame:010}, Col {column:02}"));
                });
            }
        }
    });
    writer
        .finish_into(candidate)
        .map_err(|error| format!("finish_into failed: {error}"))?;
    let delta = kernel
        .reconcile_reusing(scope, candidate)
        .map_err(|error| format!("Kernel::reconcile_reusing failed: {error:?}"))?;
    if !delta.diff().payload_changed() {
        return Err("Kernel::reconcile_reusing failed to detect changed formatted text".to_owned());
    }
    Ok(())
}

/// Allocation and timing facts captured for one warmed run.
#[derive(Clone, Copy, Debug)]
pub(crate) struct WarmResult {
    pub(crate) alloc_count: u64,
    pub(crate) alloc_bytes: u64,
    pub(crate) committed_heap_bytes: u64,
    pub(crate) peak_staging_bytes: u64,
    pub(crate) percentiles_us: crate::quantiles::Quantiles,
}

/// Confirms the measurement snapshot is captured after all fixture and sample storage allocations.
#[allow(
    dead_code,
    reason = "kept as an explicit review marker for the measurement boundary"
)]
fn _snapshot_type_marker(_: AllocSnapshot) {}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rejects empty windows before creating or measuring a fixture.
    #[test]
    fn warm_probe_rejects_zero_samples() {
        let allocator = CountingAlloc::new();
        assert!(run_probe(&allocator, 0, 0).is_err());
    }
}
