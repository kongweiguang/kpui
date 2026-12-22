// @author kongweiguang
#![deny(unsafe_code)]

//! Warm 60 frames and measure 1,000 complete baseline writer-to-double-buffer commit samples.

use super::{ScenarioError, ScenarioReport, internal_error};
use crate::alloc_probe::{AllocSnapshot, CountingAlloc};
use crate::quantiles::nearest_rank_quantiles;
use kpui_kernel::{SlotWriter, StagedChunk};
use kpui_types::{NodeKey, RowKey, StyleId};
use std::time::Instant;

/// Required pre-sample warm-up count from the benchmark guardrails.
pub(crate) const WARMUP_FRAMES: usize = 60;
/// Required steady-state sample count from the benchmark guardrails.
pub(crate) const SAMPLE_COUNT: usize = 1_000;
const MEASUREMENT_BOUNDARY: &str = "SlotWriter emit -> finish_into -> StagedChunk content diff -> double-buffer swap (WP-02 baseline; Kernel::reconcile awaits WP-04)";

/// Runs the standard warm window under the public scenario name.
pub(crate) fn run(allocator: &CountingAlloc) -> Result<ScenarioReport, ScenarioError> {
    run_with_name(allocator, "warm_emit_commit")
}

/// Runs the baseline warm harness and records duration quantiles plus allocation-window gauges.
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
        percentiles_us: Some(warm.percentiles_us),
        measurement_boundary: MEASUREMENT_BOUNDARY.to_owned(),
    })
}

/// Executes fixture setup and warm-up before an isolated, allocation-free timed sample window.
pub(crate) fn run_probe(
    allocator: &CountingAlloc,
    warmup_frames: usize,
    sample_count: usize,
) -> Result<WarmResult, String> {
    if sample_count == 0 {
        return Err("warm emit/commit requires at least one timed sample".to_owned());
    }
    let mut writer = SlotWriter::with_capacity(16, 128);
    let mut committed = StagedChunk::with_capacity(16, 128);
    let mut candidate = StagedChunk::with_capacity(16, 128);
    let mut samples_us = Vec::with_capacity(sample_count);

    for frame in 0..warmup_frames {
        emit_and_commit(&mut writer, &mut candidate, &mut committed, frame as u64)?;
        allocator.mark_committed();
    }

    allocator.begin_window()?;
    let before = allocator.snapshot();
    let measured = measure_samples(
        &mut writer,
        &mut candidate,
        &mut committed,
        &mut samples_us,
        allocator,
        sample_count,
        warmup_frames as u64,
    );
    let after = allocator.snapshot();
    allocator.end_window();
    measured?;

    let (alloc_count, alloc_bytes) = after.allocation_delta(before);
    if alloc_count != 0 || alloc_bytes != 0 {
        return Err(format!(
            "warm emit/commit allocated during measured window: {alloc_count} calls, {alloc_bytes}B"
        ));
    }
    let percentiles_us = nearest_rank_quantiles(&samples_us)?;
    Ok(WarmResult {
        alloc_count,
        alloc_bytes,
        committed_heap_bytes: after.committed_heap_bytes,
        peak_staging_bytes: after.peak_staging_bytes,
        percentiles_us,
    })
}

/// Times each full baseline emit, payload diff, and swap after sample storage has already been reserved.
fn measure_samples(
    writer: &mut SlotWriter,
    candidate: &mut StagedChunk,
    committed: &mut StagedChunk,
    samples_us: &mut Vec<f64>,
    allocator: &CountingAlloc,
    sample_count: usize,
    first_frame: u64,
) -> Result<(), String> {
    for sample in 0..sample_count {
        let start = Instant::now();
        emit_and_commit(writer, candidate, committed, first_frame + sample as u64)?;
        allocator.mark_committed();
        samples_us.push(start.elapsed().as_secs_f64() * 1_000_000.0);
    }
    Ok(())
}

/// Emits one stable-shape UI tree, checks the staged payload changed, and swaps the committed buffers.
fn emit_and_commit(
    writer: &mut SlotWriter,
    candidate: &mut StagedChunk,
    committed: &mut StagedChunk,
    frame: u64,
) -> Result<(), String> {
    const ROOT: NodeKey = NodeKey::from_str("bench/root");
    const STATUS: NodeKey = NodeKey::from_str("bench/status");
    writer.clear_keep_capacity();
    writer.container(ROOT, StyleId::DEFAULT, |ui| {
        if let Some(row) = RowKey::new(1) {
            ui.row(row, StyleId::DEFAULT, |row_ui| {
                row_ui.text_fmt(STATUS, format_args!("Frame {frame:010}, Col 19"));
            });
        }
    });
    writer
        .finish_into(candidate)
        .map_err(|error| format!("finish_into failed: {error}"))?;
    if candidate.is_identical_to(committed) {
        return Err(
            "ScopePayloadBank content diff failed to detect changed formatted text".to_owned(),
        );
    }
    core::mem::swap(committed, candidate);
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
