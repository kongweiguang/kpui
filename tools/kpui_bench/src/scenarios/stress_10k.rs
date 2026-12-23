// @author kongweiguang
#![deny(unsafe_code)]

//! Real 10,000-slot `AppRuntime` fixture with a warmed allocation-free signal window.

use kpui::kernel::{REGULAR_PAGE_SLOTS, Slot, SlotKind};
use kpui::prelude::*;
use kpui::scene::QuadInstance;
use std::mem::size_of;
use std::time::Instant;

use super::{
    MAX_10K_NODE_HEAP_BYTES, SAMPLE_COUNT, SCRATCH_BUDGET_BYTES, STRUCTURAL_HEAP_BUDGET_BYTES,
    ScenarioError, ScenarioReport, TEXT_CACHE_BUDGET_BYTES, WARMUP_FRAMES, internal_error,
    verify_budget,
};
use crate::alloc_probe::{AllocSnapshot, CountingAlloc};
use crate::quantiles::{Quantiles, nearest_rank_quantiles};

const SCOPE_COUNT: usize = 250;
const SLOTS_PER_SCOPE: usize = 40;
const TOTAL_SLOTS: usize = SCOPE_COUNT * SLOTS_PER_SCOPE;
const ROOT_KEY: NodeKey = NodeKey::from_str("stress_10k/root");

#[derive(Clone, Copy, Debug)]
struct StressRoutes {
    signal: SignalId,
}

#[derive(Debug)]
struct StressApp;

impl Application for StressApp {
    type State = ValueState<u64>;
    type Message = u64;
    type Routes = StressRoutes;

    fn initial_state(&self) -> Self::State {
        ValueState(0)
    }

    fn register(
        &mut self,
        setup: &mut AppSetup<'_, Self::State, Self::Message>,
    ) -> Result<Self::Routes, kpui::kernel::RegisterError> {
        setup.signal(0.0).map(|signal| StressRoutes { signal })
    }

    fn emit(
        &self,
        _state: &Self::State,
        routes: &Self::Routes,
        scope: ScopeId,
        writer: &mut SlotWriter,
    ) {
        writer.begin_container(ROOT_KEY, StyleId::DEFAULT);
        for local_slot in 1..SLOTS_PER_SCOPE {
            writer.begin_container(ROOT_KEY.child(local_slot as u64), StyleId::DEFAULT);
            writer.end();
        }
        writer.end();
        if scope.index() == 0 {
            writer.bind_prop(PropBinding::new(routes.signal, 0, PROP_COLOR, 0));
            writer.bind_prop(PropBinding::new(routes.signal, 0, PROP_OFFSET_X, 0));
        }
    }

    fn reducer() -> Reducer<Self::State, Self::Message> {
        reduce_message
    }
}

/// Keeps the application's reducer contract complete while all measured work stays presentation-only.
fn reduce_message(
    state: &mut ValueState<u64>,
    delta: u64,
    transaction: &mut Tx,
) -> Result<(), ReduceError> {
    state.0 = state.0.saturating_add(delta);
    transaction.changed(TopicId(1));
    Ok(())
}

struct StressFixture {
    runtime: AppRuntime<StressApp, HeadlessHost>,
    signal: SignalId,
    baseline_bytes: u64,
    committed_pool_bytes: u64,
}

struct MeasuredWindow {
    baseline_bytes: u64,
    committed_pool_bytes: u64,
    text_heap_bytes: usize,
    before: AllocSnapshot,
    after: AllocSnapshot,
    samples_us: Vec<f64>,
    original_quad: QuadInstance,
    final_quad: QuadInstance,
}

struct AllocationWindow<'a>(&'a CountingAlloc);

impl Drop for AllocationWindow<'_> {
    fn drop(&mut self) {
        self.0.end_window();
    }
}

/// Builds, warms, and measures the same public runtime used by the stress example binary.
pub(crate) fn run(allocator: &CountingAlloc) -> Result<ScenarioReport, ScenarioError> {
    let fixture = prepare_fixture(allocator)?;
    let measured = measure_window(fixture, allocator)?;
    report_window(measured)
}

/// Installs 250 independent scopes and commits their 10,000 static slots before measurement.
fn prepare_fixture(allocator: &CountingAlloc) -> Result<StressFixture, ScenarioError> {
    let baseline_bytes = allocator.snapshot().live_bytes;
    allocator.reset_window_peak(baseline_bytes);
    let viewport = Size::new(Px(1_152.0), Px(720.0));
    let scale = ScaleFactor::new(1.25)
        .map_err(|error| internal_error(format!("invalid stress scale factor: {error:?}")))?;
    let host = HeadlessHost::new(viewport).with_scale_factor(scale);
    let mut runtime = AppRuntime::new(StressApp, host)
        .map_err(|error| internal_error(error.to_string()))?
        .with_scope_grid(25);
    for _ in 0..SCOPE_COUNT {
        runtime
            .create_scope()
            .map_err(|error| internal_error(error.to_string()))?;
    }
    runtime
        .rebuild_frame()
        .map_err(|error| internal_error(error.to_string()))?;
    verify_fixture(&runtime)?;
    let committed_pool_bytes =
        committed_pool_bytes(runtime.kernel(), SCOPE_COUNT, SLOTS_PER_SCOPE)?;
    Ok(StressFixture {
        signal: runtime.routes().signal,
        runtime,
        baseline_bytes,
        committed_pool_bytes,
    })
}

/// Runs 60 warmup ticks and a measured 1,000-tick allocation-free window.
fn measure_window(
    mut fixture: StressFixture,
    allocator: &CountingAlloc,
) -> Result<MeasuredWindow, ScenarioError> {
    let mut samples_us = Vec::with_capacity(SAMPLE_COUNT);
    allocator.begin_window().map_err(internal_error)?;
    let _window = AllocationWindow(allocator);
    for frame in 0..WARMUP_FRAMES {
        fixture
            .runtime
            .tick_signal(fixture.signal, animation_value(frame))
            .map_err(|error| internal_error(error.to_string()))?;
    }
    let text_slots = fixture
        .runtime
        .kernel()
        .committed_scopes()
        .filter_map(|scope| fixture.runtime.kernel().committed_scope_slots(scope))
        .flatten()
        .filter(|slot| SlotKind::from_raw(slot.kind) == Some(SlotKind::Text))
        .count();
    let text_heap_bytes = match text_slots {
        0 => 0,
        count => {
            return Err(internal_error(format!(
                "stress fixture contains {count} text slots but has no text allocator measurement window"
            )));
        }
    };
    verify_fixture(&fixture.runtime)?;
    let before = allocator.snapshot();
    let original_quad = first_quad(&fixture.runtime, "fixture did not retain an animated quad")?;
    for frame in 0..SAMPLE_COUNT {
        let start = Instant::now();
        fixture
            .runtime
            .tick_signal(
                fixture.signal,
                animation_value(frame.saturating_add(WARMUP_FRAMES)),
            )
            .map_err(|error| internal_error(error.to_string()))?;
        samples_us.push(start.elapsed().as_secs_f64() * 1_000_000.0);
        verify_fixture(&fixture.runtime)?;
    }
    let after = allocator.snapshot();
    let final_quad = first_quad(&fixture.runtime, "animated quad disappeared from the frame")?;
    Ok(MeasuredWindow {
        baseline_bytes: fixture.baseline_bytes,
        committed_pool_bytes: fixture.committed_pool_bytes,
        text_heap_bytes,
        before,
        after,
        samples_us,
        original_quad,
        final_quad,
    })
}

/// Validates heap attribution, animation output, warmed allocation, and latency before reporting.
fn report_window(measured: MeasuredWindow) -> Result<ScenarioReport, ScenarioError> {
    let (alloc_count, steady_alloc_bytes) = measured.after.allocation_delta(measured.before);
    let quantiles = nearest_rank_quantiles(&measured.samples_us).map_err(internal_error)?;
    if measured.original_quad == measured.final_quad {
        return Err(internal_error(
            "animated quad color or bounds did not change during the sample window",
        ));
    }
    if alloc_count != 0 || steady_alloc_bytes != 0 {
        return Err(internal_error(format!(
            "warmed signal window allocated {alloc_count} times / {steady_alloc_bytes}B"
        )));
    }
    verify_latency(quantiles)?;
    let buckets = heap_buckets(&measured)?;
    Ok(ScenarioReport {
        name: "stress_10k_240hz".to_owned(),
        iterations: SAMPLE_COUNT,
        warmup_frames: WARMUP_FRAMES,
        sample_count: SAMPLE_COUNT,
        alloc_count,
        steady_alloc_bytes,
        committed_heap_bytes: buckets.structural_bytes as u64,
        peak_staging_bytes: buckets.scratch_bytes as u64,
        committed_pool_bytes: Some(buckets.committed_pool_bytes),
        text_heap_bytes: Some(buckets.text_bytes as u64),
        peak_live_bytes: Some(buckets.total_live_peak_bytes as u64),
        measurement_notes: Some(
            "Structural bytes use CountingAlloc live bytes after subtracting verified shaped-text bytes. This layout-only fixture contains no text slots, so text bytes are zero by slot inventory. Scratch is the observed peak live heap above final live heap; committed slot-pool page capacity is reported separately.".to_owned(),
        ),
        percentiles_us: Some(quantiles),
        measurement_boundary: "10,000 committed AppRuntime slots in 250 benchmark scopes using the opt-in 25-column grid; 8 observed 64 KiB slot pages; 60 warmup frames; 1,000 allocation-free signal updates through the production SceneStore".to_owned(),
    })
}

/// Partitions the allocator-observed live peak into measured text, structural, and scratch bytes.
fn heap_buckets(measured: &MeasuredWindow) -> Result<HeapBuckets, ScenarioError> {
    let final_live_bytes = measured
        .after
        .live_bytes
        .checked_sub(measured.baseline_bytes)
        .ok_or_else(|| internal_error("final live heap is below its fixture baseline"))?
        as usize;
    let total_live_peak_bytes =
        (measured.after.window_live_peak_bytes as usize).max(final_live_bytes);
    let text_bytes = measured.text_heap_bytes;
    let structural_bytes = final_live_bytes
        .checked_sub(text_bytes)
        .ok_or_else(|| internal_error("measured text heap exceeds final live heap"))?;
    let scratch_bytes = total_live_peak_bytes
        .checked_sub(final_live_bytes)
        .ok_or_else(|| internal_error("peak live heap is below final live heap"))?;
    let accounted = structural_bytes
        .checked_add(text_bytes)
        .and_then(|bytes| bytes.checked_add(scratch_bytes))
        .ok_or_else(|| internal_error("heap bucket arithmetic overflowed"))?;
    if accounted != total_live_peak_bytes {
        return Err(internal_error(format!(
            "stress heap accounting mismatch: structural={structural_bytes}B text={text_bytes}B scratch={scratch_bytes}B peak={total_live_peak_bytes}B"
        )));
    }
    if accounted > MAX_10K_NODE_HEAP_BYTES {
        return Err(internal_error(format!(
            "budget violation [stress_10k_total_heap]: measured {accounted}B exceeds cap {}B (structural={structural_bytes}B text={text_bytes}B scratch={scratch_bytes}B committed_pool={}B final_live={final_live_bytes}B peak_live={total_live_peak_bytes}B)",
            MAX_10K_NODE_HEAP_BYTES, measured.committed_pool_bytes
        )));
    }
    verify_budget(
        "stress_10k_structural_heap",
        structural_bytes,
        STRUCTURAL_HEAP_BUDGET_BYTES,
    )?;
    verify_budget("stress_10k_text_cache", text_bytes, TEXT_CACHE_BUDGET_BYTES)?;
    if scratch_bytes > SCRATCH_BUDGET_BYTES {
        return Err(internal_error(format!(
            "budget violation [stress_10k_scratch_heap]: measured {scratch_bytes}B exceeds cap {}B (structural={structural_bytes}B text={text_bytes}B scratch={scratch_bytes}B committed_pool={}B final_live={final_live_bytes}B peak_live={total_live_peak_bytes}B)",
            SCRATCH_BUDGET_BYTES, measured.committed_pool_bytes
        )));
    }
    Ok(HeapBuckets {
        structural_bytes,
        text_bytes,
        scratch_bytes,
        total_live_peak_bytes,
        committed_pool_bytes: measured.committed_pool_bytes,
    })
}

struct HeapBuckets {
    structural_bytes: usize,
    text_bytes: usize,
    scratch_bytes: usize,
    total_live_peak_bytes: usize,
    committed_pool_bytes: u64,
}

/// Counts observed committed regular pages and deterministic oversize chunk capacities.
pub(super) fn committed_pool_bytes(
    kernel: &kpui::kernel::Kernel,
    scope_count: usize,
    slots_per_scope: usize,
) -> Result<u64, ScenarioError> {
    if kernel.live_slot_block_count() != scope_count {
        return Err(internal_error(format!(
            "slot-pool block count {} does not match {scope_count} committed scopes",
            kernel.live_slot_block_count()
        )));
    }
    let oversize_per_scope = usize::from(slots_per_scope > REGULAR_PAGE_SLOTS);
    let expected_oversize = scope_count
        .checked_mul(oversize_per_scope)
        .ok_or_else(|| internal_error("expected oversize block count overflowed"))?;
    if kernel.oversize_block_count() != expected_oversize {
        return Err(internal_error(format!(
            "observed {} oversize blocks, expected {expected_oversize}",
            kernel.oversize_block_count()
        )));
    }
    let page_bytes = size_of::<Slot>()
        .checked_mul(REGULAR_PAGE_SLOTS)
        .and_then(|bytes| bytes.checked_mul(kernel.regular_page_count()))
        .ok_or_else(|| internal_error("regular page byte accounting overflowed"))?;
    let oversize_bytes = if expected_oversize == 0 {
        0
    } else {
        slots_per_scope
            .checked_next_power_of_two()
            .and_then(|capacity| capacity.checked_mul(size_of::<Slot>()))
            .and_then(|bytes| bytes.checked_mul(expected_oversize))
            .ok_or_else(|| internal_error("oversize block byte accounting overflowed"))?
    };
    page_bytes
        .checked_add(oversize_bytes)
        .and_then(|bytes| u64::try_from(bytes).ok())
        .ok_or_else(|| internal_error("committed pool byte total overflowed"))
}

/// Keeps CPU-active frame latency within the frozen 1.15 ms p95 budget.
fn verify_latency(quantiles: Quantiles) -> Result<(), ScenarioError> {
    if quantiles.p95 > 1_150.0 {
        Err(internal_error(format!(
            "CPU-active p95 {:.1}us exceeds 1150us",
            quantiles.p95
        )))
    } else {
        Ok(())
    }
}

/// Reads the first animated quad and keeps missing frame output explicit.
fn first_quad(
    runtime: &AppRuntime<StressApp, HeadlessHost>,
    message: &str,
) -> Result<QuadInstance, ScenarioError> {
    runtime
        .frame_plan()
        .quads()
        .first()
        .copied()
        .ok_or_else(|| internal_error(message))
}

/// Produces a bounded, deterministic 240-step animation sequence.
fn animation_value(frame: usize) -> f32 {
    (frame % 240) as f32 / 239.0
}

/// Verifies all static keys and committed scope sizes while leaving node storage untouched.
fn verify_fixture(runtime: &AppRuntime<StressApp, HeadlessHost>) -> Result<(), ScenarioError> {
    let kernel = runtime.kernel();
    if kernel.live_slot_count() != TOTAL_SLOTS
        || kernel.live_scope_count() != SCOPE_COUNT
        || kernel.live_node_count() != TOTAL_SLOTS + SCOPE_COUNT
        || runtime.frame_metrics().slots != TOTAL_SLOTS
    {
        return Err(internal_error(
            "stress fixture slot, scope, or node count changed",
        ));
    }
    for scope in kernel.committed_scopes() {
        let Some(slots) = kernel.committed_scope_slots(scope) else {
            return Err(internal_error("stress fixture contains a stale scope"));
        };
        if slots.len() != SLOTS_PER_SCOPE || slots.first().map(|slot| slot.key) != Some(ROOT_KEY) {
            return Err(internal_error(
                "stress scope slot count or root identity changed",
            ));
        }
        for (local_slot, slot) in slots.iter().enumerate().skip(1) {
            if slot.key != ROOT_KEY.child(local_slot as u64) {
                return Err(internal_error("stress child key order changed"));
            }
        }
    }
    Ok(())
}
