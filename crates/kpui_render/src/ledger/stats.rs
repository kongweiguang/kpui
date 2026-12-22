// @author kongweiguang

//! Ledger byte snapshots, submission watermark queries, and device-generation transitions.

use super::{
    DeviceGeneration, GpuResourceLedger, LeaseState, LedgerInner, RenderError, ResourceId,
    SubmissionId,
};
use std::sync::Arc;

impl GpuResourceLedger {
    /// Advances device generation and moves prior-generation allocations into the orphan bucket atomically.
    pub fn try_bump_device_generation(&self) -> Result<DeviceGeneration, RenderError> {
        let mut state = self.inner.lock();
        let next = state
            .device_generation
            .0
            .checked_add(1)
            .ok_or(RenderError::LedgerOverflow)?;
        let mut active = state.active_unretired_bytes;
        let mut pending = state.pending_retirement_bytes;
        let mut orphaned = state.device_lost_orphaned_bytes;
        for record in state.records.values() {
            match record.state {
                LeaseState::Live => {
                    active = active
                        .checked_sub(record.bytes)
                        .ok_or(RenderError::LedgerOverflow)?;
                }
                LeaseState::PendingRetirement => {
                    pending = pending
                        .checked_sub(record.bytes)
                        .ok_or(RenderError::LedgerOverflow)?;
                }
                LeaseState::OrphanedDeviceLost | LeaseState::Released => continue,
            }
            orphaned = orphaned
                .checked_add(record.bytes)
                .ok_or(RenderError::LedgerOverflow)?;
        }
        let generation = DeviceGeneration(next);
        for record in state.records.values_mut() {
            if record.state == LeaseState::Live || record.state == LeaseState::PendingRetirement {
                record.state = LeaseState::OrphanedDeviceLost;
            }
        }
        state.device_generation = generation;
        state.active_unretired_bytes = active;
        state.pending_retirement_bytes = pending;
        state.device_lost_orphaned_bytes = orphaned;
        Ok(generation)
    }

    /// Compatibility reset helper; generation never wraps on exhaustion.
    pub fn bump_device_generation(&self) -> DeviceGeneration {
        self.try_bump_device_generation()
            .unwrap_or_else(|_| self.device_generation())
    }
    /// Active allocations not yet requested for retirement.
    #[must_use]
    pub fn active_unretired_bytes(&self) -> u64 {
        self.inner.lock().active_unretired_bytes
    }
    /// Backward-compatible alias for active unretired bytes.
    #[must_use]
    pub fn live_bytes(&self) -> u64 {
        self.active_unretired_bytes()
    }
    /// Allocations whose retirement waits for all frame and GPU pins.
    #[must_use]
    pub fn pending_retirement_bytes(&self) -> u64 {
        self.inner.lock().pending_retirement_bytes
    }
    /// Sum of active and pending allocations; the byte buckets are disjoint.
    #[must_use]
    pub fn total_allocated_bytes(&self) -> u64 {
        let state = self.inner.lock();
        let Some(total) = state
            .active_unretired_bytes
            .checked_add(state.pending_retirement_bytes)
        else {
            return u64::MAX;
        };
        total
    }
    /// Bytes retained in an optional reusable pool; direct-retirement ledgers keep this at zero.
    #[must_use]
    pub fn pooled_free_bytes(&self) -> u64 {
        self.inner.lock().pooled_free_bytes
    }
    /// Bytes isolated from active accounting after device loss.
    #[must_use]
    pub fn device_lost_orphaned_bytes(&self) -> u64 {
        self.inner.lock().device_lost_orphaned_bytes
    }
    /// Backward-compatible alias for device-lost orphan bytes.
    #[must_use]
    pub fn orphaned_bytes(&self) -> u64 {
        self.device_lost_orphaned_bytes()
    }
    /// Lifetime high-water mark of active plus pending allocation bytes.
    #[must_use]
    pub fn high_water_bytes(&self) -> u64 {
        self.inner.lock().high_water_bytes
    }
    /// Backward-compatible alias for the byte high-water mark.
    #[must_use]
    pub fn peak_bytes(&self) -> u64 {
        self.high_water_bytes()
    }
    /// Number of allocation calls rejected for invalid size or counter exhaustion.
    #[must_use]
    pub fn alloc_failure_count(&self) -> u64 {
        self.inner.lock().alloc_failure_count
    }
    /// Highest submission ID explicitly confirmed complete.
    #[must_use]
    pub fn completed_submission(&self) -> SubmissionId {
        self.inner.lock().completed_submission
    }
    /// Returns the active device generation.
    #[must_use]
    pub fn device_generation(&self) -> DeviceGeneration {
        self.inner.lock().device_generation
    }
    /// Returns the authoritative pin count for an allocation.
    #[must_use]
    pub fn pin_count(&self, id: ResourceId) -> u32 {
        self.inner
            .lock()
            .records
            .get(&id)
            .map_or(0, |record| record.pin_count)
    }
    /// Returns the state, or `Released` after the record is removed.
    #[must_use]
    pub fn lease_state(&self, id: ResourceId) -> LeaseState {
        self.inner
            .lock()
            .records
            .get(&id)
            .map_or(LeaseState::Released, |record| record.state)
    }
    /// Returns whether a page can be safely evicted at this moment.
    #[must_use]
    pub fn is_evictable(&self, id: ResourceId) -> bool {
        let state = self.inner.lock();
        state.records.get(&id).is_some_and(|record| {
            record.state == LeaseState::Live
                && record.pin_count == 0
                && record.last_submission <= state.completed_submission
        })
    }
    /// Returns a shared state handle used only to transfer frame pins into a submission record.
    pub(crate) fn inner_handle(&self) -> Arc<LedgerInner> {
        Arc::clone(&self.inner)
    }
}
