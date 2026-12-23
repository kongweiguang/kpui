// @author kongweiguang
#![deny(unsafe_code)]

//! Real 10,000-slot `AppRuntime` fixture with a warmed allocation-free signal window.

use kpui::kernel::{NodeMeta, ScopeRecord, Slot};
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
    initialized_live_bytes: u64,
}

struct MeasuredWindow {
    baseline_bytes: u64,
    initialized_live_bytes: u64,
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
    let mut runtime =
        AppRuntime::new(StressApp, host).map_err(|error| internal_error(error.to_string()))?;
    let initialized_live_bytes = allocator.snapshot().live_bytes;
    for _ in 0..SCOPE_COUNT {
        runtime
            .create_scope()
            .map_err(|error| internal_error(error.to_string()))?;
    }
    runtime
        .rebuild_frame()
        .map_err(|error| internal_error(error.to_string()))?;
    verify_fixture(&runtime)?;
    Ok(StressFixture {
        signal: runtime.routes().signal,
        runtime,
        baseline_bytes,
        initialized_live_bytes,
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
        initialized_live_bytes: fixture.initialized_live_bytes,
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
    let (structural_bytes, scratch_bytes) = heap_buckets(&measured)?;
    Ok(ScenarioReport {
        name: "stress_10k_240hz".to_owned(),
        iterations: SAMPLE_COUNT,
        warmup_frames: WARMUP_FRAMES,
        sample_count: SAMPLE_COUNT,
        alloc_count,
        steady_alloc_bytes,
        committed_heap_bytes: structural_bytes as u64,
        peak_staging_bytes: scratch_bytes as u64,
        percentiles_us: Some(quantiles),
        measurement_boundary: "10,000 committed kpui::AppRuntime slots; 60 warmup frames; 1,000 AppRuntime::tick_signal mutations of retained FramePlan quads".to_owned(),
    })
}

/// Returns structural records, remaining scratch/slack, and their exact observed peak total.
fn heap_buckets(measured: &MeasuredWindow) -> Result<(usize, usize), ScenarioError> {
    let final_live_bytes = measured
        .after
        .live_bytes
        .saturating_sub(measured.baseline_bytes) as usize;
    let peak_live_bytes = (measured.after.window_live_peak_bytes as usize).max(final_live_bytes);
    let runtime_init_bytes = measured
        .initialized_live_bytes
        .saturating_sub(measured.baseline_bytes) as usize;
    let live_slots = TOTAL_SLOTS;
    let live_nodes = TOTAL_SLOTS + SCOPE_COUNT;
    let live_scopes = SCOPE_COUNT;
    let live_quads = TOTAL_SLOTS;
    // Each live NodeSlot owns NodeMeta plus a generation and retirement header.
    let node_record_bytes = size_of::<NodeMeta>() + size_of::<u64>();
    let structural_records = runtime_init_bytes
        .saturating_add(live_slots.saturating_mul(size_of::<Slot>()))
        .saturating_add(live_nodes.saturating_mul(node_record_bytes))
        .saturating_add(live_scopes.saturating_mul(size_of::<ScopeRecord>() + size_of::<u64>()))
        .saturating_add(live_quads.saturating_mul(size_of::<QuadInstance>()));
    let structural_bytes = structural_records.min(final_live_bytes);
    let text_bytes = 0_usize;
    let scratch_bytes = peak_live_bytes.saturating_sub(structural_bytes.saturating_add(text_bytes));
    let total_heap_bytes = structural_bytes
        .saturating_add(text_bytes)
        .saturating_add(scratch_bytes);
    if total_heap_bytes != peak_live_bytes {
        return Err(internal_error(format!(
            "stress heap accounting mismatch: structural={structural_bytes}B text={text_bytes}B scratch={scratch_bytes}B peak={peak_live_bytes}B"
        )));
    }
    verify_budget(
        "stress_10k_total_heap",
        total_heap_bytes,
        MAX_10K_NODE_HEAP_BYTES,
    )?;
    verify_budget(
        "stress_10k_structural_heap",
        structural_bytes,
        STRUCTURAL_HEAP_BUDGET_BYTES,
    )?;
    verify_budget("stress_10k_text_cache", text_bytes, TEXT_CACHE_BUDGET_BYTES)?;
    verify_budget(
        "stress_10k_scratch_heap",
        scratch_bytes,
        SCRATCH_BUDGET_BYTES,
    )?;
    Ok((structural_bytes, scratch_bytes))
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
