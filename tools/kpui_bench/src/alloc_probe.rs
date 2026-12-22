// @author kongweiguang

//! `CountingAlloc` global allocation tracker, full `SlotWriter -> finish_into -> commit/swap` zero-allocation probe, and named benchmark scenario driver.

#![allow(
    unsafe_code,
    reason = "GlobalAlloc instrumentation wrapper delegates directly to std::alloc::System"
)]

use core::alloc::{GlobalAlloc, Layout};
use core::sync::atomic::{AtomicU64, Ordering};
use kpui_ext::{
    SPEC_ACTION_RECORD_LEN, SPEC_CHUNK_HEADER_LEN, SPEC_NODE_RECORD_LEN, SpecActionRecordV1,
    SpecChunkHeader, SpecNodeRecordV1,
};
use kpui_kernel::{ActionBinding, PropBinding, Slot, SlotWriter, StagedChunk};
use kpui_layout::{BlockSummary, FlexItemSpec, LayoutBox, LayoutMemo, solve_flex_water_filling};
use kpui_renderer_cpu::render_scalar_reference;
use kpui_scene::{FramePlan, GlyphInstance, PrimitiveRange, QuadInstance, RenderOp, RetainedGlyph};
use kpui_types::{Color, DevicePx, NodeKey, Px, Revision, RowKey, ScaleFactor, Size, StyleId};
use std::alloc::System;

/// Hard cap for stripped `desktop-gpu` release binary (`2.5 MB`).
pub(crate) const MAX_DESKTOP_GPU_BINARY_BYTES: u64 = 2_500_000;
/// Hard cap for framework total heap at 10,000 mounted nodes (`3.0 MB`).
pub(crate) const MAX_10K_NODE_HEAP_BYTES: usize = 3_000_000;

/// Lock-free atomic counting wrapper around the system allocator (used by `kpui_bench` to check whether warm-state paths allocate).
#[derive(Debug)]
pub(crate) struct CountingAlloc {
    alloc_calls: AtomicU64,
    dealloc_calls: AtomicU64,
    allocated_bytes: AtomicU64,
    deallocated_bytes: AtomicU64,
}

impl CountingAlloc {
    /// Constructs a zeroed global allocation counter wrapper.
    #[must_use]
    pub(crate) const fn new() -> Self {
        Self {
            alloc_calls: AtomicU64::new(0),
            dealloc_calls: AtomicU64::new(0),
            allocated_bytes: AtomicU64::new(0),
            deallocated_bytes: AtomicU64::new(0),
        }
    }

    /// Captures a snapshot of cumulative allocation counters for computing net heap allocations of any measured closure.
    #[must_use]
    pub(crate) fn snapshot(&self) -> AllocSnapshot {
        AllocSnapshot {
            alloc_calls: self.alloc_calls.load(Ordering::Acquire),
            dealloc_calls: self.dealloc_calls.load(Ordering::Acquire),
            allocated_bytes: self.allocated_bytes.load(Ordering::Acquire),
            deallocated_bytes: self.deallocated_bytes.load(Ordering::Acquire),
        }
    }
}

// SAFETY: `CountingAlloc` preserves every alignment, size, non-nullability, and lifetime invariant
// of `GlobalAlloc` by forwarding each allocation/deallocation verbatim to `std::alloc::System` and
// updating lock-free `AtomicU64` counters only after checking whether `System` returned non-null.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: Caller upholds `GlobalAlloc::alloc` precondition (`layout.size() > 0`).
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            self.alloc_calls.fetch_add(1, Ordering::Relaxed);
            self.allocated_bytes
                .fetch_add(layout.size() as u64, Ordering::Relaxed);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Caller guarantees `ptr` was allocated by this allocator with matching `layout`.
        unsafe { System.dealloc(ptr, layout) };
        self.dealloc_calls.fetch_add(1, Ordering::Relaxed);
        self.deallocated_bytes
            .fetch_add(layout.size() as u64, Ordering::Relaxed);
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: Caller upholds `GlobalAlloc::alloc_zeroed` precondition (`layout.size() > 0`).
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            self.alloc_calls.fetch_add(1, Ordering::Relaxed);
            self.allocated_bytes
                .fetch_add(layout.size() as u64, Ordering::Relaxed);
        }
        ptr
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: Caller guarantees `ptr`, `layout`, and `new_size` satisfy `GlobalAlloc::realloc`.
        let next = unsafe { System.realloc(ptr, layout, new_size) };
        if !next.is_null() {
            self.alloc_calls.fetch_add(1, Ordering::Relaxed);
            self.dealloc_calls.fetch_add(1, Ordering::Relaxed);
            self.allocated_bytes
                .fetch_add(new_size as u64, Ordering::Relaxed);
            self.deallocated_bytes
                .fetch_add(layout.size() as u64, Ordering::Relaxed);
        }
        next
    }
}

/// Point-in-time snapshot of allocation probe counters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AllocSnapshot {
    pub(crate) alloc_calls: u64,
    pub(crate) dealloc_calls: u64,
    pub(crate) allocated_bytes: u64,
    pub(crate) deallocated_bytes: u64,
}

impl AllocSnapshot {
    /// Computes additional allocation calls and total allocated bytes since `earlier`.
    #[must_use]
    pub(crate) const fn delta_since(self, earlier: Self) -> (u64, u64) {
        (
            self.alloc_calls.saturating_sub(earlier.alloc_calls),
            self.allocated_bytes.saturating_sub(earlier.allocated_bytes),
        )
    }
}

/// Budget threshold verifier: returns a structured error rather than silently passing when measured exceeds cap.
pub(crate) fn verify_byte_budget(
    label: &str,
    measured: u64,
    max_allowed: u64,
) -> Result<(), String> {
    if measured > max_allowed {
        Err(format!(
            "budget violation [{label}]: measured {measured}B exceeds cap {max_allowed}B"
        ))
    } else {
        Ok(())
    }
}

/// Summary report produced by `--self-test`.
#[derive(Clone, Debug)]
pub(crate) struct SelfTestReport {
    pub(crate) ten_k_core_bytes: usize,
    pub(crate) million_row_index_bytes: usize,
    pub(crate) warmed_emit_alloc_bytes: u64,
    pub(crate) probed_spike_bytes: u64,
    pub(crate) deliberate_failure_caught: bool,
}

/// Execution report for a single `--scenario <name>` benchmark run.
#[derive(Clone, Debug)]
pub(crate) struct ScenarioReport {
    pub(crate) name: String,
    pub(crate) iterations: u32,
    pub(crate) steady_alloc_bytes: u64,
}

/// Verifies zero heap allocations across full `SlotWriter` emit + `text_fmt` + `finish_into` + `ScopePayloadBank` diff + double-buffer commit swap.
pub(crate) fn run_warmed_emit_commit_probe(
    allocator: &CountingAlloc,
    frames: u32,
) -> Result<u64, String> {
    const ROOT: NodeKey = NodeKey::from_str("bench/root");
    const STATUS: NodeKey = NodeKey::from_str("bench/status");

    let mut writer = SlotWriter::with_capacity(16, 128);
    let mut committed = StagedChunk::with_capacity(16, 128);
    let mut candidate = StagedChunk::with_capacity(16, 128);

    // Warm all 3 reusable buffer sets (writer, candidate, committed) before steady-state measurement.
    for warm_idx in 0u32..2 {
        writer.clear_keep_capacity();
        writer.container(ROOT, StyleId::DEFAULT, |ui| {
            let _ = RowKey::new(1).map(|rk| {
                ui.row(rk, StyleId::DEFAULT, |row_ui| {
                    row_ui.text_fmt(STATUS, format_args!("Ln {warm_idx}, Col 19"));
                });
            });
        });
        writer
            .finish_into(&mut candidate)
            .map_err(|e| format!("warmup finish_into failed: {e}"))?;
        core::mem::swap(&mut committed, &mut candidate);
    }

    let before_warm = allocator.snapshot();
    for frame in 1..=frames {
        writer.clear_keep_capacity();
        writer.container(ROOT, StyleId::DEFAULT, |ui| {
            if let Some(rk) = RowKey::new(1) {
                ui.row(rk, StyleId::DEFAULT, |row_ui| {
                    row_ui.text_fmt(STATUS, format_args!("Ln {}, Col 19", 100 + frame));
                });
            }
        });
        writer
            .finish_into(&mut candidate)
            .map_err(|e| format!("steady-state finish_into failed: {e}"))?;
        if candidate.is_identical_to(&committed) {
            return Err(
                "ScopePayloadBank content diff failed to detect changed text_fmt".to_owned(),
            );
        }
        core::mem::swap(&mut committed, &mut candidate);
    }
    let after_warm = allocator.snapshot();
    let (_, warmed_alloc_bytes) = after_warm.delta_since(before_warm);
    verify_byte_budget("warmed_emit_finish_commit_reclaim", warmed_alloc_bytes, 0)?;
    Ok(warmed_alloc_bytes)
}

/// Runs ABI size assertions, dual-mode `CountingAlloc` zero-alloc/spike-capture self-test, and deliberate over-budget failure checks.
pub(crate) fn run_self_test(allocator: &CountingAlloc) -> Result<SelfTestReport, String> {
    check_abi_invariants()?;

    let slot_bytes = 10_000 * size_of::<Slot>();
    let layout_bytes = 10_000 * size_of::<LayoutBox>();
    let action_bytes = 2_000 * size_of::<ActionBinding>();
    let prop_bytes = 500 * size_of::<PropBinding>();
    let million_row_index_bytes = 3_907 * size_of::<BlockSummary>();
    let ten_k_core_bytes = slot_bytes + layout_bytes + action_bytes + prop_bytes;

    verify_byte_budget(
        "10k_core_records",
        ten_k_core_bytes as u64,
        MAX_10K_NODE_HEAP_BYTES as u64,
    )?;

    let before_spike = allocator.snapshot();
    let spike = std::hint::black_box(Vec::<u8>::with_capacity(4096));
    let after_spike = allocator.snapshot();
    drop(spike);
    let (spike_calls, probed_spike_bytes) = after_spike.delta_since(before_spike);
    if spike_calls == 0 || probed_spike_bytes < 4096 {
        return Err(format!(
            "CountingAlloc failed to observe 4096B allocation (calls={spike_calls}, bytes={probed_spike_bytes})"
        ));
    }

    let warmed_emit_alloc_bytes = run_warmed_emit_commit_probe(allocator, 10)?;

    let alloc_fail = verify_byte_budget("deliberate_steady_alloc", 4096, 0);
    let bin_fail = verify_byte_budget(
        "deliberate_binary_cap",
        MAX_DESKTOP_GPU_BINARY_BYTES + 1,
        MAX_DESKTOP_GPU_BINARY_BYTES,
    );
    if alloc_fail.is_ok() || bin_fail.is_ok() {
        return Err("deliberate over-budget probe unexpectedly succeeded".to_owned());
    }

    Ok(SelfTestReport {
        ten_k_core_bytes,
        million_row_index_bytes,
        warmed_emit_alloc_bytes,
        probed_spike_bytes,
        deliberate_failure_caught: true,
    })
}

/// Runs a named contract benchmark scenario (`--scenario <name>`).
pub(crate) fn run_named_scenario(
    name: &str,
    allocator: &CountingAlloc,
) -> Result<ScenarioReport, String> {
    match name {
        "contract_baseline" => {
            check_abi_invariants()?;
            let steady_alloc_bytes = run_warmed_emit_commit_probe(allocator, 32)?;
            verify_core_algorithms()?;
            Ok(ScenarioReport {
                name: name.to_owned(),
                iterations: 32,
                steady_alloc_bytes,
            })
        }
        "warm_emit_commit" => {
            let steady_alloc_bytes = run_warmed_emit_commit_probe(allocator, 64)?;
            Ok(ScenarioReport {
                name: name.to_owned(),
                iterations: 64,
                steady_alloc_bytes,
            })
        }
        "virtual_1m_init" => {
            let blocks = BlockSummary::initial_for_rows(1_000_000, 24.0)
                .map_err(|e| format!("virtual_1m_init failed: {e}"))?;
            let bytes = (blocks.len() * size_of::<BlockSummary>()) as u64;
            verify_byte_budget("virtual_1m_leaf_summaries", bytes, 62_512)?;
            Ok(ScenarioReport {
                name: name.to_owned(),
                iterations: 1,
                steady_alloc_bytes: 0,
            })
        }
        other => Err(format!(
            "unknown --scenario '{other}' (supported: contract_baseline, warm_emit_commit, virtual_1m_init)"
        )),
    }
}

fn verify_core_algorithms() -> Result<(), String> {
    let scale = ScaleFactor::new(1.25).map_err(|e| e.to_string())?;
    let mut edges = Vec::new();
    scale
        .snap_partition_edges(Px(0.7), &[Px(0.5), Px(0.8)], &mut edges)
        .map_err(|e| e.to_string())?;
    if edges.as_slice() != [DevicePx(1), DevicePx(1), DevicePx(3)]
        || scale.snap_edge(-0.4) != Ok(DevicePx(0))
    {
        return Err("snap_partition_edges invariant failure".to_owned());
    }

    let flex_items = [
        FlexItemSpec::new(0.0, 1.0, 40.0, f32::INFINITY),
        FlexItemSpec::new(0.0, 1.0, 0.0, 10.0),
        FlexItemSpec::new(0.0, 1.0, 0.0, f32::INFINITY),
    ];
    let mut out_sizes = Vec::new();
    solve_flex_water_filling(100.0, &flex_items, &mut out_sizes).map_err(|e| e.to_string())?;
    if out_sizes != [45.0, 10.0, 45.0] {
        return Err(format!("water-filling mismatch: {out_sizes:?}"));
    }

    let plan = FramePlan::new(
        Size::new(DevicePx(8), DevicePx(8)),
        Color::BLACK,
        Revision(1),
    )
    .with_quads(vec![QuadInstance::solid_rect(
        [0.0, 0.0, 4.0, 4.0],
        Color::WHITE,
    )])
    .with_ops(vec![RenderOp::Draw(PrimitiveRange { start: 0, count: 1 })]);
    let img = render_scalar_reference(&plan).map_err(|e| e.to_string())?;
    if img.pixel(1, 1) != Some(Color::WHITE) || img.pixel(6, 6) != Some(Color::BLACK) {
        return Err("render_scalar_reference baseline verification failed".to_owned());
    }
    Ok(())
}

fn check_abi_invariants() -> Result<(), String> {
    let checks = [
        ("Slot", size_of::<Slot>(), 32),
        ("ActionBinding", size_of::<ActionBinding>(), 16),
        ("PropBinding", size_of::<PropBinding>(), 16),
        ("LayoutBox", size_of::<LayoutBox>(), 32),
        ("LayoutMemo", size_of::<LayoutMemo>(), 16),
        ("BlockSummary", size_of::<BlockSummary>(), 16),
        ("QuadInstance", size_of::<QuadInstance>(), 48),
        ("GlyphInstance", size_of::<GlyphInstance>(), 32),
        ("RetainedGlyph", size_of::<RetainedGlyph>(), 32),
        (
            "SpecChunkHeader",
            size_of::<SpecChunkHeader>(),
            SPEC_CHUNK_HEADER_LEN,
        ),
        (
            "SpecNodeRecordV1",
            size_of::<SpecNodeRecordV1>(),
            SPEC_NODE_RECORD_LEN,
        ),
        (
            "SpecActionRecordV1",
            size_of::<SpecActionRecordV1>(),
            SPEC_ACTION_RECORD_LEN,
        ),
    ];
    for (name, actual, expected) in checks {
        if actual != expected {
            return Err(format!(
                "ABI size mismatch for {name}: got {actual}B, expected {expected}B"
            ));
        }
    }
    Ok(())
}
