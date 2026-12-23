// @author kongweiguang
#![deny(unsafe_code)]

//! Representative 10,000-slot painted desktop fixture with separately shaped text entries.

use crate::alloc_probe::{AllocSnapshot, CountingAlloc};
use crate::quantiles::{Quantiles, nearest_rank_quantiles};
use crate::scenarios::{
    SAMPLE_COUNT, ScenarioError, ScenarioReport, WARMUP_FRAMES, internal_error,
    stress_10k::committed_pool_bytes,
};
use kpui::kernel::{Slot, SlotKind};
use kpui::prelude::*;
use kpui::scene::QuadInstance;
use kpui::text::{
    DeterministicMetricsModel, ParagraphLayout, ParagraphRequest, layout_with_metrics_model,
};
use std::mem::size_of;
use std::sync::Arc;
use std::time::Instant;

const LAYOUT_ONLY_SLOTS: usize = 6_500;
const PAINTED_RECT_SLOTS: usize = 2_500;
const TEXT_ENTRIES: usize = 1_000;
const PAINTED_GRID_COLUMNS: usize = 50;
const PAINTED_GRID_ROWS: usize = PAINTED_RECT_SLOTS / PAINTED_GRID_COLUMNS;
const LAYOUT_ONLY_EXTRA_SLOTS: usize = LAYOUT_ONLY_SLOTS - 1 - PAINTED_GRID_ROWS;
const TOTAL_SLOTS: usize = LAYOUT_ONLY_SLOTS + PAINTED_RECT_SLOTS + TEXT_ENTRIES;
const ROOT_KEY: NodeKey = NodeKey::from_str("desktop_painted_10k/root");
const TEXT_LABEL: &str = "Project document — modified";

#[derive(Clone, Copy, Debug)]
struct DesktopRoutes {
    signal: SignalId,
    root_style: StyleId,
    row_style: StyleId,
    rect_style: StyleId,
    text_style: StyleId,
}

#[derive(Debug)]
struct DesktopApp;

impl Application for DesktopApp {
    type State = ValueState<u64>;
    type Message = u64;
    type Routes = DesktopRoutes;

    /// Starts the benchmark with an idle document state.
    fn initial_state(&self) -> Self::State {
        ValueState(0)
    }

    /// Registers the animated paint signal and the shared rectangle and text styles.
    fn register(
        &mut self,
        setup: &mut AppSetup<'_, Self::State, Self::Message>,
    ) -> Result<Self::Routes, kpui::kernel::RegisterError> {
        let signal = setup.signal(0.0)?;
        let root_style = setup
            .intern_style(root_style())
            .map_err(|_| kpui::kernel::RegisterError::RegistryFull)?;
        let row_style = setup
            .intern_style(row_style())
            .map_err(|_| kpui::kernel::RegisterError::RegistryFull)?;
        let rect_style = setup
            .intern_style(rect_style())
            .map_err(|_| kpui::kernel::RegisterError::RegistryFull)?;
        let text_style = setup
            .intern_style(text_style())
            .map_err(|_| kpui::kernel::RegisterError::RegistryFull)?;
        Ok(DesktopRoutes {
            signal,
            root_style,
            row_style,
            rect_style,
            text_style,
        })
    }

    /// Emits the exact 6,500 container, 2,500 painted rectangle, and 1,000 text slot mix.
    fn emit(
        &self,
        _state: &Self::State,
        routes: &Self::Routes,
        _scope: ScopeId,
        writer: &mut SlotWriter,
    ) {
        writer.begin_container(ROOT_KEY, routes.root_style);
        for row in 0..PAINTED_GRID_ROWS {
            writer.begin_container(ROOT_KEY.child(300_000 + row as u64), routes.row_style);
            for column in 0..PAINTED_GRID_COLUMNS {
                let index = row * PAINTED_GRID_COLUMNS + column;
                writer.begin_container(ROOT_KEY.child(100_000 + index as u64), routes.rect_style);
                writer.end();
            }
            writer.end();
        }
        for index in 0..LAYOUT_ONLY_EXTRA_SLOTS {
            writer.begin_container(ROOT_KEY.child(400_000 + index as u64), StyleId::DEFAULT);
            writer.end();
        }
        for index in 0..TEXT_ENTRIES {
            writer.text_styled(
                ROOT_KEY.child(200_000 + index as u64),
                routes.text_style,
                TEXT_LABEL,
            );
        }
        writer.end();
        writer.bind_prop(PropBinding::new(routes.signal, 2, PROP_COLOR, 0));
    }

    /// Returns the state reducer used by the typed runtime contract.
    fn reducer() -> Reducer<Self::State, Self::Message> {
        reduce_message
    }
}

/// Advances only benchmark state while measured presentation work stays signal-driven.
fn reduce_message(
    state: &mut ValueState<u64>,
    delta: u64,
    transaction: &mut Tx,
) -> Result<(), ReduceError> {
    state.0 = state.0.saturating_add(delta);
    transaction.changed(TopicId(1));
    Ok(())
}

struct DesktopFixture {
    runtime: AppRuntime<DesktopApp, HeadlessHost>,
    signal: SignalId,
    baseline_bytes: u64,
    committed_pool_bytes: u64,
    text_heap_bytes: u64,
    paragraphs: Vec<Arc<ParagraphLayout>>,
}

struct MeasuredWindow {
    before: AllocSnapshot,
    after: AllocSnapshot,
    samples_us: Vec<f64>,
    original_frame_hash: u64,
    final_frame_hash: u64,
}

struct AllocationWindow<'a>(&'a CountingAlloc);

impl Drop for AllocationWindow<'_> {
    /// Ends allocator peak tracking after the measured window snapshots are captured.
    fn drop(&mut self) {
        self.0.end_window();
    }
}

/// Builds, shapes, warms, and measures one public runtime-backed desktop fixture.
pub(crate) fn run(allocator: &CountingAlloc) -> Result<ScenarioReport, ScenarioError> {
    let mut fixture = prepare_fixture(allocator)?;
    let measured = measure_window(&mut fixture, allocator)?;
    report_window(&fixture, measured)
}

/// Commits all 10,000 slots and measures retained deterministic paragraph layouts separately.
fn prepare_fixture(allocator: &CountingAlloc) -> Result<DesktopFixture, ScenarioError> {
    let baseline_bytes = allocator.snapshot().live_bytes;
    allocator.reset_window_peak(baseline_bytes);
    let scale = ScaleFactor::new(1.25)
        .map_err(|error| internal_error(format!("invalid desktop scale factor: {error:?}")))?;
    let host = HeadlessHost::new(Size::new(Px(1_440.0), Px(900.0))).with_scale_factor(scale);
    let mut runtime =
        AppRuntime::new(DesktopApp, host).map_err(|error| internal_error(error.to_string()))?;
    runtime
        .create_scope()
        .map_err(|error| internal_error(error.to_string()))?;
    runtime
        .rebuild_frame()
        .map_err(|error| internal_error(error.to_string()))?;
    verify_fixture(&runtime, &[])?;
    let pool_bytes = committed_pool_bytes(runtime.kernel(), 1, TOTAL_SLOTS)?;

    let before_text = allocator.snapshot();
    let mut paragraphs = Vec::with_capacity(TEXT_ENTRIES);
    for scope in runtime.kernel().committed_scopes() {
        let slots = runtime
            .kernel()
            .committed_scope_slots(scope)
            .ok_or_else(|| internal_error("desktop fixture contains a stale scope"))?;
        for slot in slots
            .iter()
            .filter(|slot| SlotKind::from_raw(slot.kind) == Some(SlotKind::Text))
        {
            let text = runtime
                .kernel()
                .committed_text(scope, slot)
                .ok_or_else(|| internal_error("text slot has no committed string"))?;
            let request =
                ParagraphRequest::with_default_style(text, Px(12.0)).with_scale_factor(scale);
            let paragraph = layout_with_metrics_model(&request, desktop_text_model())
                .map_err(|error| internal_error(format!("desktop text shaping failed: {error}")))?;
            paragraphs.push(paragraph);
        }
    }
    let after_text = allocator.snapshot();
    let text_heap_bytes = after_text
        .live_bytes
        .checked_sub(before_text.live_bytes)
        .ok_or_else(|| internal_error("text shaping reduced live heap below its baseline"))?;
    if text_heap_bytes == 0 {
        return Err(internal_error(
            "1,000 shaped text entries produced no allocator-observed resident bytes",
        ));
    }
    verify_fixture(&runtime, &paragraphs)?;
    Ok(DesktopFixture {
        signal: runtime.routes().signal,
        runtime,
        baseline_bytes,
        committed_pool_bytes: pool_bytes,
        text_heap_bytes,
        paragraphs,
    })
}

/// Returns a deterministic shaping profile for this named fixture.
fn desktop_text_model() -> DeterministicMetricsModel {
    DeterministicMetricsModel {
        ascii_width_factor: 0.56,
        wide_width_factor: 1.0,
        line_height_min_factor: 1.2,
        aa_fringe_px: 0.25,
        italic_overhang_factor: 0.22,
        backend_salt: 0x4453_4b54_4f50,
    }
}

/// Runs 60 warmup updates and records 1,000 measured signal-driven frames.
fn measure_window(
    fixture: &mut DesktopFixture,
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
    verify_fixture(&fixture.runtime, &fixture.paragraphs)?;
    let before = allocator.snapshot();
    let original_frame_hash = frame_hash(fixture.runtime.frame_plan().quads());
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
        verify_fixture(&fixture.runtime, &fixture.paragraphs)?;
    }
    let after = allocator.snapshot();
    let final_frame_hash = frame_hash(fixture.runtime.frame_plan().quads());
    Ok(MeasuredWindow {
        before,
        after,
        samples_us,
        original_frame_hash,
        final_frame_hash,
    })
}

/// Validates geometry, text shaping, timing, and heap bucket arithmetic before reporting.
fn report_window(
    fixture: &DesktopFixture,
    measured: MeasuredWindow,
) -> Result<ScenarioReport, ScenarioError> {
    let (alloc_count, steady_alloc_bytes) = measured.after.allocation_delta(measured.before);
    if measured.original_frame_hash == measured.final_frame_hash {
        return Err(internal_error(
            "warmed desktop signal did not change any retained paint geometry",
        ));
    }
    let quantiles = nearest_rank_quantiles(&measured.samples_us).map_err(internal_error)?;
    verify_percentiles(quantiles)?;

    let final_live_bytes = measured
        .after
        .live_bytes
        .checked_sub(fixture.baseline_bytes)
        .ok_or_else(|| internal_error("final desktop heap is below its fixture baseline"))?;
    let peak_live_bytes = measured.after.window_live_peak_bytes.max(final_live_bytes);
    let structural_bytes = final_live_bytes
        .checked_sub(fixture.text_heap_bytes)
        .ok_or_else(|| internal_error("text heap exceeds total resident desktop heap"))?;
    if fixture.committed_pool_bytes > structural_bytes {
        return Err(internal_error(
            "authoritative slot pool bytes exceed allocator-observed structural heap",
        ));
    }
    let scratch_bytes = peak_live_bytes
        .checked_sub(final_live_bytes)
        .ok_or_else(|| internal_error("desktop peak heap is below its final live heap"))?;
    let accounted = structural_bytes
        .checked_add(fixture.text_heap_bytes)
        .and_then(|bytes| bytes.checked_add(scratch_bytes))
        .ok_or_else(|| internal_error("desktop heap bucket arithmetic overflowed"))?;
    if accounted != peak_live_bytes {
        return Err(internal_error(format!(
            "desktop heap accounting mismatch: structural={structural_bytes}B text={}B scratch={scratch_bytes}B peak={peak_live_bytes}B",
            fixture.text_heap_bytes
        )));
    }
    Ok(ScenarioReport {
        name: "desktop_painted_10k".to_owned(),
        iterations: SAMPLE_COUNT,
        warmup_frames: WARMUP_FRAMES,
        sample_count: SAMPLE_COUNT,
        alloc_count,
        steady_alloc_bytes,
        committed_heap_bytes: structural_bytes,
        peak_staging_bytes: scratch_bytes,
        committed_pool_bytes: Some(fixture.committed_pool_bytes),
        text_heap_bytes: Some(fixture.text_heap_bytes),
        peak_live_bytes: Some(peak_live_bytes),
        measurement_notes: Some(
            "Text bytes are the CountingAlloc live-byte delta around 1,000 public kpui_text deterministic paragraph layouts retained by the fixture, including paragraph and glyph-key storage. Structural bytes are final live heap minus that text delta. Scratch is peak live heap above final live heap. The current pre-PD-02 AppRuntime frame plan exposes painted rectangles as quads; glyph-to-retained-scene integration remains the PD-02 baseline.".to_owned(),
        ),
        percentiles_us: Some(quantiles),
        measurement_boundary: format!(
            "10,000 live AppRuntime slots: {LAYOUT_ONLY_SLOTS} layout-only containers, {PAINTED_RECT_SLOTS} painted rectangle nodes, and {TEXT_ENTRIES} text nodes; {} non-empty painted quads; {} retained shaped paragraphs; 60 warmup and 1,000 measured tick_signal frames; frame timings cover signal-driven retained-plan updates; allocator deltas are reported without a zero-allocation assertion",
            painted_quad_count(fixture.runtime.frame_plan().quads()),
            fixture.paragraphs.len()
        ),
    })
}

/// Checks exact slot composition, visible painted geometry, and retained text paragraph coverage.
fn verify_fixture(
    runtime: &AppRuntime<DesktopApp, HeadlessHost>,
    paragraphs: &[Arc<ParagraphLayout>],
) -> Result<(), ScenarioError> {
    let kernel = runtime.kernel();
    if kernel.live_scope_count() != 1
        || kernel.live_slot_count() != TOTAL_SLOTS
        || runtime.frame_metrics().slots != TOTAL_SLOTS
        || !paragraphs.is_empty() && paragraphs.len() != TEXT_ENTRIES
    {
        return Err(internal_error(
            "desktop fixture slot, scope, or paragraph count changed",
        ));
    }
    let scope = kernel
        .committed_scopes()
        .next()
        .ok_or_else(|| internal_error("desktop fixture has no committed scope"))?;
    let slots = kernel
        .committed_scope_slots(scope)
        .ok_or_else(|| internal_error("desktop fixture scope is stale"))?;
    let routes = runtime.routes();
    let layout_count = slots
        .iter()
        .filter(|slot| slot.kind == SlotKind::Container as u16 && slot.style != routes.rect_style)
        .count();
    let rect_count = slots
        .iter()
        .filter(|slot| slot.kind == SlotKind::Container as u16 && slot.style == routes.rect_style)
        .count();
    let text_count = slots
        .iter()
        .filter(|slot| SlotKind::from_raw(slot.kind) == Some(SlotKind::Text))
        .count();
    if layout_count != LAYOUT_ONLY_SLOTS
        || rect_count != PAINTED_RECT_SLOTS
        || text_count != TEXT_ENTRIES
    {
        return Err(internal_error(format!(
            "desktop slot mix mismatch: layout={layout_count}, painted={rect_count}, text={text_count}"
        )));
    }
    let quads = runtime.frame_plan().quads();
    let painted_quads = painted_quad_count(quads);
    if painted_quads < PAINTED_RECT_SLOTS.saturating_sub(1) {
        return Err(internal_error(format!(
            "painted rectangle geometry is missing: expected at least {}, found {painted_quads} of {} in {} total quads",
            PAINTED_RECT_SLOTS.saturating_sub(1),
            PAINTED_RECT_SLOTS,
            quads.len(),
        )));
    }
    if !paragraphs.is_empty()
        && paragraphs.iter().any(|paragraph| {
            paragraph.text() != TEXT_LABEL
                || paragraph.runs().iter().all(|run| run.glyphs().is_empty())
        })
    {
        return Err(internal_error(
            "text paragraph content or glyph coverage is invalid",
        ));
    }
    Ok(())
}

/// Counts frame quads carrying the fixture's painted rectangle color and positive geometry.
fn painted_quad_count(quads: &[QuadInstance]) -> usize {
    let color = painted_color().0;
    quads
        .iter()
        .filter(|quad| quad.bg_color_a == color && quad.bounds[2] > 0.0 && quad.bounds[3] > 0.0)
        .count()
}

/// Hashes visible frame contents without allocating a copy during a signal sample.
fn frame_hash(quads: &[QuadInstance]) -> u64 {
    quads.iter().fold(0xcbf2_9ce4_8422_2325, |hash, quad| {
        let bounds_hash = quad.bounds.iter().fold(hash, |value, bound| {
            (value ^ u64::from(bound.to_bits())).wrapping_mul(0x100_0000_01b3)
        });
        (bounds_hash ^ u64::from(quad.bg_color_a)).wrapping_mul(0x100_0000_01b3)
    })
}

/// Produces a bounded deterministic animation sequence with visibly distinct values.
fn animation_value(frame: usize) -> f32 {
    (frame % 240) as f32 / 239.0
}

/// Returns the shared premultiplied color used to identify painted rectangles.
fn painted_color() -> Color {
    Color::from_rgba8_premul(35, 118, 205, 255)
}

/// Creates a fixed viewport-sized column that keeps every painted row inside the fixture.
fn root_style() -> StyleEntry {
    StyleEntry::new().with_layout(
        LayoutStyle::new()
            .with_display(DisplayMode::FlexCol)
            .with_width(Sizing::Fixed(Px(1_440.0)))
            .with_height(Sizing::Fixed(Px(900.0))),
    )
}

/// Creates one fixed-height horizontal row for the painted rectangle grid.
fn row_style() -> StyleEntry {
    StyleEntry::new().with_layout(
        LayoutStyle::new()
            .with_display(DisplayMode::FlexRow)
            .with_width(Sizing::Fixed(Px(1_440.0)))
            .with_height(Sizing::Fixed(Px(18.0))),
    )
}

/// Creates fixed-size rectangle layout and a single retained paint color.
fn rect_style() -> StyleEntry {
    StyleEntry::new()
        .with_layout(
            LayoutStyle::new()
                .with_width(Sizing::Fixed(Px(16.0)))
                .with_height(Sizing::Fixed(Px(12.0))),
        )
        .with_paint(PaintStyle::new().with_background(ColorVal::literal(painted_color())))
}

/// Creates readable foreground and font metrics for text-bearing slots.
fn text_style() -> StyleEntry {
    StyleEntry::new().with_paint(
        PaintStyle::new()
            .with_foreground(ColorVal::literal(Color::WHITE))
            .with_font_size(Px(12.0)),
    )
}

/// Checks all four nearest-rank latency values are finite, ordered, and nonnegative.
fn verify_percentiles(quantiles: Quantiles) -> Result<(), ScenarioError> {
    if [quantiles.p50, quantiles.p95, quantiles.p99, quantiles.p999]
        .iter()
        .any(|value| !value.is_finite() || *value < 0.0)
        || !(quantiles.p50 <= quantiles.p95
            && quantiles.p95 <= quantiles.p99
            && quantiles.p99 <= quantiles.p999)
    {
        return Err(internal_error(
            "desktop frame latency percentiles are invalid",
        ));
    }
    Ok(())
}

const _: () = assert!(size_of::<Slot>() == 32);
