// @author kongweiguang

//! Linear VRAM accounting, immediate frame pins, deferred retirement, and explicit fence completion.

mod stats;
mod submission;
mod types;

use core::num::NonZeroU64;
use core::sync::atomic::{AtomicU64, Ordering};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

pub use submission::{PinnedResourceGuard, SubmissionLease};

pub use types::{
    DeviceGeneration, LeaseState, RenderError, ResourceId, ResourceLease, RetireDisposition,
    RetireError, SubmissionId,
};

#[derive(Clone, Copy, Debug)]
struct LeaseRecord {
    device: DeviceGeneration,
    bytes: u64,
    pin_count: u32,
    last_submission: SubmissionId,
    state: LeaseState,
}

#[derive(Debug)]
struct LedgerState {
    device_generation: DeviceGeneration,
    next_resource_id: Option<NonZeroU64>,
    active_unretired_bytes: u64,
    pending_retirement_bytes: u64,
    pooled_free_bytes: u64,
    device_lost_orphaned_bytes: u64,
    high_water_bytes: u64,
    alloc_failure_count: u64,
    completed_submission: SubmissionId,
    records: HashMap<ResourceId, LeaseRecord>,
    in_flight: HashMap<SubmissionId, Vec<ResourceId>>,
    free_submission_ids: Vec<Vec<ResourceId>>,
}

/// Shared state identity used by frame guards and submission registration.
#[derive(Debug)]
pub(crate) struct LedgerInner {
    ledger_id: NonZeroU64,
    state: Mutex<LedgerState>,
}

impl LedgerInner {
    fn lock(&self) -> MutexGuard<'_, LedgerState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

static NEXT_LEDGER_INSTANCE_ID: AtomicU64 = AtomicU64::new(1);

fn alloc_ledger_id() -> NonZeroU64 {
    let result =
        NEXT_LEDGER_INSTANCE_ID.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
            next.checked_add(1)
        });
    let raw = result.unwrap_or(u64::MAX);
    NonZeroU64::new(raw).unwrap_or(NonZeroU64::MIN)
}

/// Exact VRAM ledger with mutually exclusive active and pending-retirement byte buckets.
#[derive(Debug)]
pub struct GpuResourceLedger {
    inner: Arc<LedgerInner>,
}

impl Default for GpuResourceLedger {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuResourceLedger {
    /// Creates an empty ledger at `DeviceGeneration::INITIAL`.
    #[must_use]
    pub fn new() -> Self {
        let mut free_submission_ids = Vec::with_capacity(64);
        for _ in 0..64 {
            free_submission_ids.push(Vec::with_capacity(64));
        }
        Self {
            inner: Arc::new(LedgerInner {
                ledger_id: alloc_ledger_id(),
                state: Mutex::new(LedgerState {
                    device_generation: DeviceGeneration::INITIAL,
                    next_resource_id: NonZeroU64::new(1),
                    active_unretired_bytes: 0,
                    pending_retirement_bytes: 0,
                    pooled_free_bytes: 0,
                    device_lost_orphaned_bytes: 0,
                    high_water_bytes: 0,
                    alloc_failure_count: 0,
                    completed_submission: SubmissionId(0),
                    records: HashMap::with_capacity(256),
                    in_flight: HashMap::with_capacity(64),
                    free_submission_ids,
                }),
            }),
        }
    }

    /// Returns this logical ledger's unique instance ID.
    #[must_use]
    pub fn id(&self) -> NonZeroU64 {
        self.inner.ledger_id
    }

    /// Records a GPU allocation and returns its exclusive lease.
    pub fn allocate(&self, bytes: u64) -> Result<ResourceLease, RenderError> {
        let mut state = self.inner.lock();
        if bytes == 0 {
            record_alloc_failure(&mut state);
            return Err(RenderError::ZeroByteAllocation);
        }
        let Some(id_raw) = state.next_resource_id else {
            record_alloc_failure(&mut state);
            return Err(RenderError::LedgerOverflow);
        };
        let Some(active) = state.active_unretired_bytes.checked_add(bytes) else {
            record_alloc_failure(&mut state);
            return Err(RenderError::LedgerOverflow);
        };
        let Some(total) = active.checked_add(state.pending_retirement_bytes) else {
            record_alloc_failure(&mut state);
            return Err(RenderError::LedgerOverflow);
        };
        let id = ResourceId(id_raw.get());
        state.next_resource_id = id_raw.get().checked_add(1).and_then(NonZeroU64::new);
        state.active_unretired_bytes = active;
        state.high_water_bytes = state.high_water_bytes.max(total);
        let generation = state.device_generation;
        state.records.insert(
            id,
            LeaseRecord {
                device: generation,
                bytes,
                pin_count: 0,
                last_submission: SubmissionId(0),
                state: LeaseState::Live,
            },
        );
        Ok(ResourceLease {
            id,
            ledger_id: self.inner.ledger_id,
            device: generation,
            bytes,
            last_submission: SubmissionId(0),
        })
    }

    /// Pins a live allocation for the current frame.
    pub fn pin(&self, lease: &ResourceLease) -> Result<PinnedResourceGuard, RenderError> {
        if lease.ledger_id != self.inner.ledger_id {
            return Err(RenderError::ForeignLedgerLease(lease.id));
        }
        let mut state = self.inner.lock();
        let current = state.device_generation;
        let Some(record) = state.records.get_mut(&lease.id) else {
            return Err(RenderError::ResourceNotLive(lease.id));
        };
        if record.device != current
            || lease.device != current
            || record.state == LeaseState::OrphanedDeviceLost
        {
            return Err(RenderError::StaleDeviceGeneration {
                lease_gen: lease.device,
                current_gen: current,
            });
        }
        if record.state != LeaseState::Live {
            return Err(RenderError::ResourceNotLive(lease.id));
        }
        if record.bytes != lease.bytes {
            return Err(RenderError::ResourceNotLive(lease.id));
        }
        record.pin_count = record
            .pin_count
            .checked_add(1)
            .ok_or(RenderError::LedgerOverflow)?;
        drop(state);
        Ok(PinnedResourceGuard {
            inner: Arc::clone(&self.inner),
            resource_id: lease.id,
            active: true,
        })
    }

    /// Requests retirement without consuming the lease on validation failure.
    pub fn request_retire(&self, lease: ResourceLease) -> Result<RetireDisposition, RetireError> {
        if lease.ledger_id != self.inner.ledger_id {
            let id = lease.id;
            return Err(RetireError {
                lease,
                error: RenderError::ForeignLedgerLease(id),
            });
        }
        let result = {
            let mut state = self.inner.lock();
            let current = state.device_generation;
            let Some(record) = state.records.get(&lease.id).copied() else {
                let id = lease.id;
                return Err(RetireError {
                    lease,
                    error: RenderError::DoubleRetire(id),
                });
            };
            if record.device != current
                || lease.device != current
                || record.state == LeaseState::OrphanedDeviceLost
            {
                Err(RenderError::StaleDeviceGeneration {
                    lease_gen: lease.device,
                    current_gen: current,
                })
            } else if record.state != LeaseState::Live || record.bytes != lease.bytes {
                Err(RenderError::DoubleRetire(lease.id))
            } else if record.pin_count == 0 && record.last_submission <= state.completed_submission
            {
                let Some(active) = state.active_unretired_bytes.checked_sub(record.bytes) else {
                    return Err(RetireError {
                        lease,
                        error: RenderError::LedgerOverflow,
                    });
                };
                state.active_unretired_bytes = active;
                state.records.remove(&lease.id);
                Ok(RetireDisposition::Retired)
            } else {
                let Some(active) = state.active_unretired_bytes.checked_sub(record.bytes) else {
                    return Err(RetireError {
                        lease,
                        error: RenderError::LedgerOverflow,
                    });
                };
                let Some(pending) = state.pending_retirement_bytes.checked_add(record.bytes) else {
                    return Err(RetireError {
                        lease,
                        error: RenderError::LedgerOverflow,
                    });
                };
                if let Some(current_record) = state.records.get_mut(&lease.id) {
                    current_record.state = LeaseState::PendingRetirement;
                }
                state.active_unretired_bytes = active;
                state.pending_retirement_bytes = pending;
                Ok(RetireDisposition::PendingRetirement)
            }
        };
        result.map_err(|error| RetireError { lease, error })
    }

    /// Compatibility retirement API; stale orphan bytes are explicitly reclaimed when no pins remain.
    pub fn retire(&self, lease: ResourceLease) -> Result<(), RenderError> {
        match self.request_retire(lease) {
            Ok(_) => Ok(()),
            Err(failure) => {
                if matches!(failure.error, RenderError::StaleDeviceGeneration { .. }) {
                    let _ = self.retire_orphaned(failure.lease);
                }
                Err(failure.error)
            }
        }
    }

    /// Explicitly releases a device-lost allocation after confirming that no frame pins remain.
    pub fn retire_orphaned(&self, lease: ResourceLease) -> Result<(), RetireError> {
        if lease.ledger_id != self.inner.ledger_id {
            let id = lease.id;
            return Err(RetireError {
                lease,
                error: RenderError::ForeignLedgerLease(id),
            });
        }
        let mut state = self.inner.lock();
        let Some(record) = state.records.get(&lease.id).copied() else {
            let id = lease.id;
            return Err(RetireError {
                lease,
                error: RenderError::DoubleRetire(id),
            });
        };
        if record.state != LeaseState::OrphanedDeviceLost || record.pin_count != 0 {
            let id = lease.id;
            return Err(RetireError {
                lease,
                error: RenderError::ResourceNotLive(id),
            });
        }
        let Some(orphaned) = state.device_lost_orphaned_bytes.checked_sub(record.bytes) else {
            return Err(RetireError {
                lease,
                error: RenderError::LedgerOverflow,
            });
        };
        state.device_lost_orphaned_bytes = orphaned;
        state.records.remove(&lease.id);
        Ok(())
    }

    /// Completes exactly one registered GPU submission and releases only that submission's pins.
    pub fn complete_submission(&self, lease: SubmissionLease) -> Result<(), RenderError> {
        if !lease.registered {
            return Err(RenderError::UnknownSubmission(lease.submission_id));
        }
        if lease.ledger_id != Some(self.inner.ledger_id) {
            return Err(RenderError::ForeignSubmission(lease.submission_id));
        }
        let mut state = self.inner.lock();
        let Some(ids) = state.in_flight.get(&lease.submission_id) else {
            return Err(RenderError::UnknownSubmission(lease.submission_id));
        };
        for (index, id) in ids.iter().enumerate() {
            if ids[..index].contains(id) {
                continue;
            }
            let count = ids.iter().filter(|candidate| *candidate == id).count();
            let count = u32::try_from(count).map_err(|_| RenderError::LedgerOverflow)?;
            if state
                .records
                .get(id)
                .is_none_or(|record| record.pin_count < count)
            {
                return Err(RenderError::LedgerOverflow);
            }
        }
        let Some(ids) = state.in_flight.remove(&lease.submission_id) else {
            return Err(RenderError::UnknownSubmission(lease.submission_id));
        };
        state.completed_submission = state.completed_submission.max(lease.submission_id);
        for (index, id) in ids.iter().enumerate() {
            if ids[..index].contains(id) {
                continue;
            }
            let count = ids.iter().filter(|candidate| *candidate == id).count();
            let Ok(count) = u32::try_from(count) else {
                continue;
            };
            if let Some(record) = state.records.get_mut(id)
                && let Some(remaining) = record.pin_count.checked_sub(count)
            {
                record.pin_count = remaining;
            }
            settle_record(&mut state, *id);
        }
        state.free_submission_ids.push(ids);
        Ok(())
    }
}

fn settle_record(state: &mut LedgerState, id: ResourceId) {
    let Some(record) = state.records.get(&id).copied() else {
        return;
    };
    if record.pin_count != 0 || record.last_submission > state.completed_submission {
        return;
    }
    match record.state {
        LeaseState::PendingRetirement => {
            if let Some(next) = state.pending_retirement_bytes.checked_sub(record.bytes) {
                state.pending_retirement_bytes = next;
                state.records.remove(&id);
            }
        }
        LeaseState::OrphanedDeviceLost => {
            if let Some(next) = state.device_lost_orphaned_bytes.checked_sub(record.bytes) {
                state.device_lost_orphaned_bytes = next;
                state.records.remove(&id);
            }
        }
        LeaseState::Live | LeaseState::Released => {}
    }
}

fn record_alloc_failure(state: &mut LedgerState) {
    if let Some(next) = state.alloc_failure_count.checked_add(1) {
        state.alloc_failure_count = next;
    }
}
