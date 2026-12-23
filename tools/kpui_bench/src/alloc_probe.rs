// @author kongweiguang

//! Windowed global allocation accounting; this is the only authorized unsafe module.

#![allow(
    unsafe_code,
    reason = "GlobalAlloc instrumentation delegates to System and is the isolated WP-02 unsafe boundary"
)]

use core::alloc::{GlobalAlloc, Layout};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::alloc::System;

/// Lock-free allocator wrapper that accounts for allocation lifetime and measured staging peaks.
#[derive(Debug)]
pub(crate) struct CountingAlloc {
    alloc_count: AtomicU64,
    alloc_bytes: AtomicU64,
    dealloc_count: AtomicU64,
    dealloc_bytes: AtomicU64,
    live_bytes: AtomicU64,
    peak_live_bytes: AtomicU64,
    committed_heap_bytes: AtomicU64,
    peak_staging_bytes: AtomicU64,
    window_baseline_bytes: AtomicU64,
    window_live_peak_bytes: AtomicU64,
    window_tracking: AtomicBool,
    window_active: AtomicBool,
}

impl CountingAlloc {
    /// Creates an allocator counter with zeroed lifetime and window metrics.
    #[must_use]
    pub(crate) const fn new() -> Self {
        Self {
            alloc_count: AtomicU64::new(0),
            alloc_bytes: AtomicU64::new(0),
            dealloc_count: AtomicU64::new(0),
            dealloc_bytes: AtomicU64::new(0),
            live_bytes: AtomicU64::new(0),
            peak_live_bytes: AtomicU64::new(0),
            committed_heap_bytes: AtomicU64::new(0),
            peak_staging_bytes: AtomicU64::new(0),
            window_baseline_bytes: AtomicU64::new(0),
            window_live_peak_bytes: AtomicU64::new(0),
            window_tracking: AtomicBool::new(false),
            window_active: AtomicBool::new(false),
        }
    }

    /// Captures all cumulative counters and current window gauges for later delta calculation.
    #[must_use]
    pub(crate) fn snapshot(&self) -> AllocSnapshot {
        AllocSnapshot {
            alloc_count: self.alloc_count.load(Ordering::Acquire),
            alloc_bytes: self.alloc_bytes.load(Ordering::Acquire),
            dealloc_count: self.dealloc_count.load(Ordering::Acquire),
            dealloc_bytes: self.dealloc_bytes.load(Ordering::Acquire),
            live_bytes: self.live_bytes.load(Ordering::Acquire),
            peak_live_bytes: self.peak_live_bytes.load(Ordering::Acquire),
            committed_heap_bytes: self.committed_heap_bytes.load(Ordering::Acquire),
            peak_staging_bytes: self.peak_staging_bytes.load(Ordering::Acquire),
            window_live_peak_bytes: self.window_live_peak_bytes.load(Ordering::Acquire),
        }
    }

    /// Resets fixture-local live-heap high-water tracking around an external baseline.
    pub(crate) fn reset_window_peak(&self, baseline_bytes: u64) {
        let current = self.live_bytes.load(Ordering::Acquire);
        self.window_baseline_bytes
            .store(baseline_bytes, Ordering::Release);
        self.window_live_peak_bytes
            .store(current.saturating_sub(baseline_bytes), Ordering::Release);
        self.window_tracking.store(true, Ordering::Release);
    }

    /// Starts an isolated warm allocation window using current live bytes as its committed baseline.
    pub(crate) fn begin_window(&self) -> Result<(), String> {
        self.window_active
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| "allocator measurement window is already active".to_owned())?;
        let committed = self.live_bytes.load(Ordering::Acquire);
        self.committed_heap_bytes
            .store(committed, Ordering::Release);
        self.peak_staging_bytes.store(0, Ordering::Release);
        Ok(())
    }

    /// Advances the committed live-heap baseline after a completed buffer swap.
    pub(crate) fn mark_committed(&self) {
        if self.window_active.load(Ordering::Acquire) {
            self.committed_heap_bytes
                .store(self.live_bytes.load(Ordering::Acquire), Ordering::Release);
        }
    }

    /// Ends the measured window after all samples and allocator deltas have been captured.
    pub(crate) fn end_window(&self) {
        self.window_active.store(false, Ordering::Release);
        self.window_tracking.store(false, Ordering::Release);
    }

    /// Updates absolute and staging high-water marks after a successful allocation-side mutation.
    fn observe_live_bytes(&self, live: u64) {
        self.peak_live_bytes.fetch_max(live, Ordering::Relaxed);
        if self.window_tracking.load(Ordering::Acquire) {
            let baseline = self.window_baseline_bytes.load(Ordering::Acquire);
            self.window_live_peak_bytes
                .fetch_max(live.saturating_sub(baseline), Ordering::Relaxed);
        }
        if self.window_active.load(Ordering::Acquire) {
            let committed = self.committed_heap_bytes.load(Ordering::Acquire);
            self.peak_staging_bytes
                .fetch_max(live.saturating_sub(committed), Ordering::Relaxed);
        }
    }

    /// Adds a successful allocation to lifetime counters and records its immediate live-byte peak.
    fn record_alloc(&self, bytes: u64) {
        self.alloc_count.fetch_add(1, Ordering::Relaxed);
        self.alloc_bytes.fetch_add(bytes, Ordering::Relaxed);
        let live = self
            .live_bytes
            .fetch_add(bytes, Ordering::AcqRel)
            .saturating_add(bytes);
        self.observe_live_bytes(live);
    }

    /// Records a successful deallocation and updates the live heap before the measured window can end.
    fn record_dealloc(&self, bytes: u64) {
        self.dealloc_count.fetch_add(1, Ordering::Relaxed);
        self.dealloc_bytes.fetch_add(bytes, Ordering::Relaxed);
        let prior = self.live_bytes.fetch_sub(bytes, Ordering::AcqRel);
        self.observe_live_bytes(prior.saturating_sub(bytes));
    }

    /// Records a successful realloc as one allocation and one retirement while preserving live-byte gauges.
    fn record_realloc(&self, old_bytes: u64, new_bytes: u64) {
        self.alloc_count.fetch_add(1, Ordering::Relaxed);
        self.dealloc_count.fetch_add(1, Ordering::Relaxed);
        self.alloc_bytes.fetch_add(new_bytes, Ordering::Relaxed);
        self.dealloc_bytes.fetch_add(old_bytes, Ordering::Relaxed);
        let live = if new_bytes >= old_bytes {
            self.live_bytes
                .fetch_add(new_bytes - old_bytes, Ordering::AcqRel)
                .saturating_add(new_bytes - old_bytes)
        } else {
            let delta = old_bytes - new_bytes;
            self.live_bytes
                .fetch_sub(delta, Ordering::AcqRel)
                .saturating_sub(delta)
        };
        self.observe_live_bytes(live);
    }
}

// SAFETY: The wrapper forwards layouts and pointers unchanged to `System`; atomic accounting runs only after successful allocation and on valid deallocation calls.
unsafe impl GlobalAlloc for CountingAlloc {
    /// Delegates allocation to `System` and records bytes only when a non-null pointer is returned.
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: `GlobalAlloc::alloc` supplies a valid layout, and `System` owns the allocation contract.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            self.record_alloc(layout.size() as u64);
        }
        ptr
    }

    /// Delegates a valid allocation release and updates lifetime counters immediately afterward.
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: The caller guarantees this pointer and layout came from this allocator and are still live.
        unsafe { System.dealloc(ptr, layout) };
        self.record_dealloc(layout.size() as u64);
    }

    /// Delegates zeroed allocation and records bytes only after success.
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: `GlobalAlloc::alloc_zeroed` supplies a valid layout and `System` initializes the allocation.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            self.record_alloc(layout.size() as u64);
        }
        ptr
    }

    /// Delegates reallocation and accounts for the old-to-new live-byte transition on success.
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: The caller guarantees the pointer, old layout, and requested size satisfy `GlobalAlloc::realloc`.
        let next = unsafe { System.realloc(ptr, layout, new_size) };
        if !next.is_null() {
            self.record_realloc(layout.size() as u64, new_size as u64);
        }
        next
    }
}

/// Immutable snapshot of cumulative allocation counters and current heap gauges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AllocSnapshot {
    pub(crate) alloc_count: u64,
    pub(crate) alloc_bytes: u64,
    pub(crate) dealloc_count: u64,
    pub(crate) dealloc_bytes: u64,
    pub(crate) live_bytes: u64,
    pub(crate) peak_live_bytes: u64,
    pub(crate) committed_heap_bytes: u64,
    pub(crate) peak_staging_bytes: u64,
    pub(crate) window_live_peak_bytes: u64,
}

impl AllocSnapshot {
    /// Returns successful allocation calls and gross bytes allocated since an earlier snapshot.
    #[must_use]
    pub(crate) const fn allocation_delta(self, earlier: Self) -> (u64, u64) {
        (
            self.alloc_count.saturating_sub(earlier.alloc_count),
            self.alloc_bytes.saturating_sub(earlier.alloc_bytes),
        )
    }
}

/// Summary produced by the self-test allocation and budget probes.
#[derive(Clone, Debug)]
pub(crate) struct SelfTestReport {
    pub(crate) ten_k_core_bytes: usize,
    pub(crate) million_row_index_bytes: usize,
    pub(crate) warmed_emit_alloc_bytes: u64,
    pub(crate) probed_spike_bytes: u64,
    pub(crate) deliberate_failure_caught: bool,
    pub(crate) structural_budget_bytes: usize,
    pub(crate) text_cache_budget_bytes: usize,
    pub(crate) scratch_budget_bytes: usize,
}
