// @author kongweiguang

//! Exclusive non-`Clone` VRAM lease `ResourceLease`, frame pin guard `PinnedResourceGuard`, and `GpuResourceLedger` with in-flight deferred retirement.

mod types;

use core::num::NonZeroU64;
use core::sync::atomic::{AtomicU64, Ordering};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub use types::{
    DeviceGeneration, LeaseState, RenderError, ResourceId, ResourceLease, SubmissionId,
};

#[derive(Clone, Copy, Debug)]
struct LeaseRecord {
    device: DeviceGeneration,
    bytes: u64,
    pin_count: u32,
    state: LeaseState,
    orphaned: bool,
}

#[derive(Debug)]
struct LedgerInner {
    ledger_id: NonZeroU64,
    live_bytes: AtomicU64,
    pending_retirement_bytes: AtomicU64,
    peak_bytes: AtomicU64,
    orphaned_bytes: AtomicU64,
    device_generation: AtomicU64,
    next_resource_id: AtomicU64,
    table: Mutex<HashMap<ResourceId, LeaseRecord>>,
}

static NEXT_LEDGER_INSTANCE_ID: AtomicU64 = AtomicU64::new(1);

fn alloc_ledger_id() -> NonZeroU64 {
    let raw = NEXT_LEDGER_INSTANCE_ID.fetch_add(1, Ordering::Relaxed);
    NonZeroU64::new(raw).unwrap_or(NonZeroU64::MIN)
}

/// RAII resource pin guard held by the current frame or an in-flight submission (non-`Clone`).
///
/// Invariant: whether `FrameResources` is dropped on mid-`RenderBackend::prepare` rollback or `SubmissionLease` is released after the GPU fence completes,
/// `Drop` decrements `pin_count` and settles the final byte accounting as soon as a `PendingRetirement` entry reaches zero.
#[derive(Debug)]
pub struct PinnedResourceGuard {
    inner: Arc<LedgerInner>,
    resource_id: ResourceId,
}

impl PinnedResourceGuard {
    /// Returns the pinned resource ID.
    #[inline]
    #[must_use]
    pub const fn resource_id(&self) -> ResourceId {
        self.resource_id
    }
}

impl Drop for PinnedResourceGuard {
    fn drop(&mut self) {
        let mut table = self
            .inner
            .table
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(rec) = table.get_mut(&self.resource_id) else {
            return;
        };
        rec.pin_count = rec.pin_count.saturating_sub(1);
        if rec.pin_count == 0 && rec.state == LeaseState::PendingRetirement {
            let bytes = rec.bytes;
            let was_orphaned = rec.orphaned;
            table.remove(&self.resource_id);
            let prev_pend = self.inner.pending_retirement_bytes.load(Ordering::Acquire);
            self.inner
                .pending_retirement_bytes
                .store(prev_pend.saturating_sub(bytes), Ordering::Release);
            if was_orphaned {
                let prev_orph = self.inner.orphaned_bytes.load(Ordering::Acquire);
                self.inner
                    .orphaned_bytes
                    .store(prev_orph.saturating_sub(bytes), Ordering::Release);
            } else {
                let prev_live = self.inner.live_bytes.load(Ordering::Acquire);
                self.inner
                    .live_bytes
                    .store(prev_live.saturating_sub(bytes), Ordering::Release);
            }
        }
    }
}

/// Collection of resource leases for an in-flight GPU submission bound to a `SubmissionId` (dropped to batch-unpin after fence completion).
#[derive(Debug)]
pub struct SubmissionLease {
    submission_id: SubmissionId,
    guards: Vec<PinnedResourceGuard>,
}

impl SubmissionLease {
    /// Constructs an in-flight submission lease bundle promoted from `PreparedFrame`.
    #[must_use]
    pub const fn new(submission_id: SubmissionId, guards: Vec<PinnedResourceGuard>) -> Self {
        Self {
            submission_id,
            guards,
        }
    }

    /// Returns the corresponding GPU submission batch ID.
    #[inline]
    #[must_use]
    pub const fn submission_id(&self) -> SubmissionId {
        self.submission_id
    }

    /// Returns the number of resources pinned in flight.
    #[inline]
    #[must_use]
    pub fn pinned_count(&self) -> usize {
        self.guards.len()
    }
}

/// Real-time exact VRAM and graphics resource ledger (authoritatively tracks `ledger_id`, `pin_count`, and `PendingRetirement` deferred retirement).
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
    /// Creates an empty ledger initialized at `DeviceGeneration(1)`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Arc::new(LedgerInner {
                ledger_id: alloc_ledger_id(),
                live_bytes: AtomicU64::new(0),
                pending_retirement_bytes: AtomicU64::new(0),
                peak_bytes: AtomicU64::new(0),
                orphaned_bytes: AtomicU64::new(0),
                device_generation: AtomicU64::new(DeviceGeneration::INITIAL.0),
                next_resource_id: AtomicU64::new(1),
                table: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// Returns this ledger's unique instance ID.
    #[inline]
    #[must_use]
    pub fn id(&self) -> NonZeroU64 {
        self.inner.ledger_id
    }

    /// Records a `bytes` VRAM allocation and returns its unique non-`Clone` `ResourceLease`.
    pub fn allocate(&self, bytes: u64) -> Result<ResourceLease, RenderError> {
        if bytes == 0 {
            return Err(RenderError::ZeroByteAllocation);
        }
        let mut table = self
            .inner
            .table
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let cur_live = self.inner.live_bytes.load(Ordering::Acquire);
        let new_live = cur_live
            .checked_add(bytes)
            .ok_or(RenderError::LedgerOverflow)?;
        let device_gen = DeviceGeneration(self.inner.device_generation.load(Ordering::Acquire));
        let id = ResourceId(self.inner.next_resource_id.fetch_add(1, Ordering::Relaxed));

        self.inner.live_bytes.store(new_live, Ordering::Release);
        self.inner.peak_bytes.fetch_max(new_live, Ordering::AcqRel);
        table.insert(
            id,
            LeaseRecord {
                device: device_gen,
                bytes,
                pin_count: 0,
                state: LeaseState::Live,
                orphaned: false,
            },
        );
        drop(table);

        Ok(ResourceLease {
            id,
            ledger_id: self.inner.ledger_id,
            device: device_gen,
            bytes,
            last_submission: SubmissionId(0),
        })
    }

    /// Pins a live resource for the current frame (validates `ledger_id`, `DeviceGeneration`, and `LeaseState::Live`).
    pub fn pin(&self, lease: &ResourceLease) -> Result<PinnedResourceGuard, RenderError> {
        if lease.ledger_id != self.inner.ledger_id {
            return Err(RenderError::ForeignLedgerLease(lease.id));
        }
        let mut table = self
            .inner
            .table
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(record) = table.get_mut(&lease.id) else {
            return Err(RenderError::ResourceNotLive(lease.id));
        };
        if record.state != LeaseState::Live {
            return Err(RenderError::ResourceNotLive(lease.id));
        }
        let current_gen = DeviceGeneration(self.inner.device_generation.load(Ordering::Acquire));
        if record.orphaned || record.device != current_gen || lease.device != current_gen {
            return Err(RenderError::StaleDeviceGeneration {
                lease_gen: lease.device,
                current_gen,
            });
        }
        record.pin_count = record
            .pin_count
            .checked_add(1)
            .ok_or(RenderError::LedgerOverflow)?;
        drop(table);

        Ok(PinnedResourceGuard {
            inner: Arc::clone(&self.inner),
            resource_id: lease.id,
        })
    }

    /// Requests retirement of a resource lease: if `pin_count > 0`, transitions to `PendingRetirement` without clearing in-flight bytes; otherwise releases immediately.
    pub fn retire(&self, lease: ResourceLease) -> Result<(), RenderError> {
        if lease.ledger_id != self.inner.ledger_id {
            return Err(RenderError::ForeignLedgerLease(lease.id));
        }
        let mut table = self
            .inner
            .table
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let current_gen = DeviceGeneration(self.inner.device_generation.load(Ordering::Acquire));
        let Some(record) = table.get_mut(&lease.id) else {
            return Err(RenderError::DoubleRetire(lease.id));
        };
        if record.state != LeaseState::Live {
            return Err(RenderError::DoubleRetire(lease.id));
        }
        if record.orphaned || record.device != current_gen {
            let stale_gen = record.device;
            if record.pin_count > 0 {
                record.state = LeaseState::PendingRetirement;
                let prev_pend = self.inner.pending_retirement_bytes.load(Ordering::Acquire);
                self.inner
                    .pending_retirement_bytes
                    .store(prev_pend.saturating_add(record.bytes), Ordering::Release);
            } else {
                let bytes = record.bytes;
                table.remove(&lease.id);
                let prev_orph = self.inner.orphaned_bytes.load(Ordering::Acquire);
                self.inner
                    .orphaned_bytes
                    .store(prev_orph.saturating_sub(bytes), Ordering::Release);
            }
            return Err(RenderError::StaleDeviceGeneration {
                lease_gen: stale_gen,
                current_gen,
            });
        }
        if record.pin_count > 0 {
            record.state = LeaseState::PendingRetirement;
            let prev_pend = self.inner.pending_retirement_bytes.load(Ordering::Acquire);
            self.inner
                .pending_retirement_bytes
                .store(prev_pend.saturating_add(record.bytes), Ordering::Release);
            return Ok(());
        }
        let bytes = record.bytes;
        table.remove(&lease.id);
        let prev_live = self.inner.live_bytes.load(Ordering::Acquire);
        self.inner
            .live_bytes
            .store(prev_live.saturating_sub(bytes), Ordering::Release);
        Ok(())
    }

    /// Advances the device generation on driver reset (`Device Lost`) and moves previous-generation allocations into `orphaned_bytes`.
    pub fn bump_device_generation(&self) -> DeviceGeneration {
        let mut table = self
            .inner
            .table
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let next_gen = DeviceGeneration(
            self.inner
                .device_generation
                .fetch_add(1, Ordering::AcqRel)
                .saturating_add(1),
        );
        let mut moved_to_orphaned = 0u64;
        for record in table.values_mut() {
            if !record.orphaned && record.device != next_gen {
                record.orphaned = true;
                moved_to_orphaned = moved_to_orphaned.saturating_add(record.bytes);
            }
        }
        let prev_live = self.inner.live_bytes.load(Ordering::Acquire);
        self.inner.live_bytes.store(
            prev_live.saturating_sub(moved_to_orphaned),
            Ordering::Release,
        );
        let prev_orph = self.inner.orphaned_bytes.load(Ordering::Acquire);
        self.inner.orphaned_bytes.store(
            prev_orph.saturating_add(moved_to_orphaned),
            Ordering::Release,
        );
        next_gen
    }

    /// Bytes in use for the active device generation (includes `PendingRetirement` bytes still pinned by in-flight frames).
    #[inline]
    #[must_use]
    pub fn live_bytes(&self) -> u64 {
        self.inner.live_bytes.load(Ordering::Acquire)
    }

    /// Bytes awaiting deferred retirement after `retire` until the last in-flight frame/submission guard drops.
    #[inline]
    #[must_use]
    pub fn pending_retirement_bytes(&self) -> u64 {
        self.inner.pending_retirement_bytes.load(Ordering::Acquire)
    }

    /// High-water mark of live VRAM bytes observed over the ledger's lifetime.
    #[inline]
    #[must_use]
    pub fn peak_bytes(&self) -> u64 {
        self.inner.peak_bytes.load(Ordering::Acquire)
    }

    /// Orphaned resource bytes not yet reclaimed after device loss.
    #[inline]
    #[must_use]
    pub fn orphaned_bytes(&self) -> u64 {
        self.inner.orphaned_bytes.load(Ordering::Acquire)
    }

    /// Queries the current active frame pin count for the given resource.
    #[must_use]
    pub fn pin_count(&self, id: ResourceId) -> u32 {
        let table = self
            .inner
            .table
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        table.get(&id).map_or(0, |r| r.pin_count)
    }

    /// Queries the current lifecycle state of the given resource (returns `LeaseState::Released` once fully freed).
    #[must_use]
    pub fn lease_state(&self, id: ResourceId) -> LeaseState {
        let table = self
            .inner
            .table
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        table.get(&id).map_or(LeaseState::Released, |r| r.state)
    }

    /// Returns the active graphics device generation.
    #[inline]
    #[must_use]
    pub fn device_generation(&self) -> DeviceGeneration {
        DeviceGeneration(self.inner.device_generation.load(Ordering::Acquire))
    }
}
