// @author kongweiguang

//! Tiered structured-buffer residency and ledger-controlled submission retirement.

use kpui_render::{
    FrameResources, GpuResourceLedger, LeaseState, RenderError, ResourceLease, SubmissionId,
    SubmissionLease,
};
use std::sync::Arc;

const TIERS: [usize; 6] = [
    4 * 1024,
    16 * 1024,
    64 * 1024,
    256 * 1024,
    1024 * 1024,
    4 * 1024 * 1024,
];

#[derive(Debug)]
struct ResidentBuffer {
    capacity: usize,
    stride: u32,
    lease: ResourceLease,
    reserved: bool,
}

/// Opaque index into the D3D11 structured-buffer residency pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BufferReservation(usize);

/// Reusable structured-buffer byte tiers protected by `GpuResourceLedger` frame pins.
#[derive(Debug)]
pub struct StructuredBufferPool {
    ledger: Arc<GpuResourceLedger>,
    buffers: Vec<ResidentBuffer>,
}

impl Default for StructuredBufferPool {
    fn default() -> Self {
        Self::new(Arc::new(GpuResourceLedger::new()))
    }
}

impl StructuredBufferPool {
    /// Creates an empty pool bound to one accounting ledger.
    #[must_use]
    pub fn new(ledger: Arc<GpuResourceLedger>) -> Self {
        Self {
            ledger,
            buffers: Vec::new(),
        }
    }

    /// Returns the pool's authoritative resource ledger.
    #[must_use]
    pub fn ledger(&self) -> &GpuResourceLedger {
        &self.ledger
    }

    /// Reserves a sufficient tier, allocating only when no idle resident buffer can be reused.
    pub fn reserve(
        &mut self,
        stride: u32,
        elements: usize,
    ) -> Result<BufferReservation, RenderError> {
        let byte_count = usize::try_from(stride)
            .ok()
            .and_then(|stride| stride.checked_mul(elements))
            .ok_or(RenderError::LedgerOverflow)?;
        if byte_count == 0 {
            return Err(RenderError::ZeroByteAllocation);
        }
        if let Some((index, buffer)) = self.buffers.iter_mut().enumerate().find(|(_, buffer)| {
            !buffer.reserved && buffer.stride == stride && buffer.capacity >= byte_count
        }) {
            buffer.reserved = true;
            return Ok(BufferReservation(index));
        }
        let capacity = tier_for(byte_count).ok_or(RenderError::LedgerOverflow)?;
        let lease = self
            .ledger
            .allocate(u64::try_from(capacity).map_err(|_| RenderError::LedgerOverflow)?)?;
        let index = self.buffers.len();
        self.buffers.push(ResidentBuffer {
            capacity,
            stride,
            lease,
            reserved: true,
        });
        Ok(BufferReservation(index))
    }

    /// Pins a reserved buffer into the prepared frame so GPU use delays retirement.
    pub fn pin(
        &self,
        reservation: BufferReservation,
        frame: &mut FrameResources<'_>,
    ) -> Result<(), RenderError> {
        let buffer = self
            .buffers
            .get(reservation.0)
            .ok_or(RenderError::ExtensionFailed(
                "invalid structured buffer reservation",
            ))?;
        if !buffer.reserved {
            return Err(RenderError::ExtensionFailed(
                "structured buffer reservation is idle",
            ));
        }
        frame.pin_lease(&buffer.lease)
    }

    /// Pins a reserved buffer with a move-only guard for a D3D11 submission.
    pub fn pin_guard(
        &self,
        reservation: BufferReservation,
    ) -> Result<kpui_render::PinnedResourceGuard, RenderError> {
        let buffer = self
            .buffers
            .get(reservation.0)
            .ok_or(RenderError::ExtensionFailed(
                "invalid structured buffer reservation",
            ))?;
        if !buffer.reserved {
            return Err(RenderError::ExtensionFailed(
                "structured buffer reservation is idle",
            ));
        }
        self.ledger.pin(&buffer.lease)
    }

    /// Returns a buffer to the reusable resident pool after its command recording is complete.
    pub fn release(&mut self, reservation: BufferReservation) -> Result<(), RenderError> {
        let buffer = self
            .buffers
            .get_mut(reservation.0)
            .ok_or(RenderError::ExtensionFailed(
                "invalid structured buffer reservation",
            ))?;
        if !buffer.reserved {
            return Err(RenderError::ExtensionFailed(
                "structured buffer reservation was already released",
            ));
        }
        buffer.reserved = false;
        Ok(())
    }

    /// Completes the exact GPU submission whose move-only receipt owns the resource pins.
    pub fn complete_submission(&self, receipt: SubmissionLease) -> Result<(), RenderError> {
        self.ledger.complete_submission(receipt)
    }

    /// Creates a registered receipt for standalone pool clients that already hold pin guards.
    pub fn submission_receipt(
        &self,
        id: SubmissionId,
        frame: kpui_render::PreparedFrame,
    ) -> SubmissionLease {
        frame.into_submission_lease(id)
    }

    /// Returns resident bytes still tracked as active, pending, or orphaned by the ledger.
    #[must_use]
    pub fn active_bytes(&self) -> u64 {
        self.ledger.active_unretired_bytes()
    }

    #[cfg(test)]
    pub(crate) fn reserved_count(&self) -> usize {
        self.buffers.iter().filter(|buffer| buffer.reserved).count()
    }

    #[cfg(test)]
    pub(crate) fn total_pinned_count(&self) -> u32 {
        self.buffers
            .iter()
            .map(|buffer| self.ledger.pin_count(buffer.lease.id()))
            .sum()
    }

    /// Moves all resident allocations into the device-lost orphan bucket and reclaims unpinned buffers.
    pub fn on_device_lost(&mut self) -> Result<(), RenderError> {
        let generation = self.ledger.device_generation();
        let mut index = 0;
        while index < self.buffers.len() {
            if self.buffers[index].lease.device_generation() == generation {
                index += 1;
                continue;
            }
            let state = self.ledger.lease_state(self.buffers[index].lease.id());
            if state == LeaseState::Released {
                self.buffers.swap_remove(index);
                continue;
            }
            if state != LeaseState::OrphanedDeviceLost {
                let resource_id = self.buffers[index].lease.id();
                return Err(RenderError::ResourceNotLive(resource_id));
            }
            let buffer = self.buffers.swap_remove(index);
            match self.ledger.retire_orphaned(buffer.lease) {
                Ok(()) => {}
                Err(failure) => {
                    self.buffers.push(ResidentBuffer {
                        capacity: buffer.capacity,
                        stride: buffer.stride,
                        lease: failure.lease,
                        reserved: buffer.reserved,
                    });
                    return Err(failure.error);
                }
            }
        }
        Ok(())
    }
}

fn tier_for(requested: usize) -> Option<usize> {
    TIERS
        .iter()
        .copied()
        .find(|capacity| *capacity >= requested)
        .or_else(|| (requested <= 16 * 1024 * 1024).then_some(requested.next_multiple_of(4096)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms tier reuse keeps one active allocation and pins retire only on fence completion.
    #[test]
    fn structured_buffer_tiers_reuse_and_submission_pins_are_authoritative() {
        let ledger = Arc::new(GpuResourceLedger::new());
        let mut pool = StructuredBufferPool::new(Arc::clone(&ledger));
        let reservation = pool.reserve(48, 16).unwrap();
        let mut frame_resources = FrameResources::new(&ledger);
        pool.pin(reservation, &mut frame_resources).unwrap();
        pool.release(reservation).unwrap();
        let prepared = frame_resources.into_prepared_frame(kpui_types::Revision(1), 1);
        let receipt = prepared.into_submission_lease(SubmissionId(1));
        assert!(receipt.is_registered());
        pool.complete_submission(receipt).unwrap();
        assert_eq!(pool.reserve(48, 8).unwrap(), reservation);
    }
}
