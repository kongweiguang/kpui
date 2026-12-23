// @author kongweiguang

//! Reservation-before-allocation byte builder with non-in-place growth accounting.

use super::controller::{PayloadReservationToken, TextMemoryController};
use crate::TextError;

/// RAII reservation for one or more external shaping buffers.
#[derive(Debug)]
pub struct AllocationReservation {
    bytes: usize,
    _token: PayloadReservationToken,
}

impl AllocationReservation {
    /// Returns the payload capacity reserved before allocation.
    #[must_use]
    pub const fn bytes(&self) -> usize {
        self.bytes
    }
}

/// Byte buffer whose accounting is acquired before every allocation boundary.
#[derive(Debug)]
pub struct ReservationBackedBuilder {
    buffer: Vec<u8>,
    controller: TextMemoryController,
    reservation: PayloadReservationToken,
}

impl ReservationBackedBuilder {
    /// Reserves cache-first capacity before creating the initial byte buffer.
    pub fn new(controller: TextMemoryController, capacity: usize) -> Result<Self, TextError> {
        Self::with_funding(controller, capacity, false)
    }

    /// Reserves a known allocation upper bound while the final output buffer is assembled elsewhere.
    pub(crate) fn new_for_output(
        controller: TextMemoryController,
        capacity: usize,
    ) -> Result<Self, TextError> {
        let reservation = controller.try_reserve(capacity)?;
        Ok(Self {
            buffer: Vec::new(),
            controller,
            reservation,
        })
    }

    /// Reserves exclusively from the shared transient ledger before allocation.
    pub fn new_transient(
        controller: TextMemoryController,
        capacity: usize,
    ) -> Result<Self, TextError> {
        Self::with_funding(controller, capacity, true)
    }

    /// Creates the builder after the requested byte count has been reserved.
    fn with_funding(
        controller: TextMemoryController,
        capacity: usize,
        transient: bool,
    ) -> Result<Self, TextError> {
        let reservation = if transient {
            controller.try_reserve_transient(capacity)?
        } else {
            controller.try_reserve(capacity)?
        };
        let mut buffer = Vec::new();
        if buffer.try_reserve_exact(capacity).is_err() {
            drop(buffer);
            drop(reservation);
            return Err(TextError::BudgetExhausted);
        }
        Ok(Self {
            buffer,
            controller,
            reservation,
        })
    }

    /// Reserves external shaping-buffer capacity before its allocation begins.
    pub fn reserve_allocation(&self, bytes: usize) -> Result<AllocationReservation, TextError> {
        let token = if bytes == 0 {
            PayloadReservationToken::untracked()
        } else {
            self.controller.try_reserve(bytes)?
        };
        Ok(AllocationReservation {
            bytes,
            _token: token,
        })
    }

    /// Returns the accounted logical capacity of the backing allocation.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.buffer.capacity()
    }

    /// Returns bytes currently written to the builder.
    #[must_use]
    pub fn len(&self) -> usize {
        self.buffer.len()
    }

    /// Returns whether the builder currently has no payload bytes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    /// Returns an immutable view of written bytes.
    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        &self.buffer
    }

    /// Appends bytes after reserving a replacement allocation if capacity is insufficient.
    pub fn try_extend_from_slice(&mut self, bytes: &[u8]) -> Result<(), TextError> {
        let required = self
            .buffer
            .len()
            .checked_add(bytes.len())
            .ok_or(TextError::BudgetExhausted)?;
        if required > self.buffer.capacity() {
            self.try_grow_capacity(required - self.buffer.capacity())?;
        }
        self.buffer.extend_from_slice(bytes);
        Ok(())
    }

    /// Grows non-in-place by reserving the full replacement while the old buffer stays charged.
    pub fn try_grow_capacity(&mut self, additional: usize) -> Result<(), TextError> {
        if additional == 0 {
            return Ok(());
        }
        let old_capacity = self.buffer.capacity();
        let new_capacity = old_capacity
            .checked_add(additional)
            .ok_or(TextError::BudgetExhausted)?;
        if new_capacity > super::controller::MAX_SINGLE_PARAGRAPH_BYTES {
            return Err(TextError::BudgetExhausted);
        }
        let reservation = self.controller.try_reserve(new_capacity)?;
        let mut next_buffer = Vec::new();
        if next_buffer.try_reserve_exact(new_capacity).is_err() {
            drop(next_buffer);
            drop(reservation);
            return Err(TextError::BudgetExhausted);
        }
        next_buffer.extend_from_slice(&self.buffer);
        let old_buffer = core::mem::replace(&mut self.buffer, next_buffer);
        drop(old_buffer);
        let old_reservation = core::mem::replace(&mut self.reservation, reservation);
        drop(old_reservation);
        Ok(())
    }

    /// Returns an in-flight lease for a separately assembled output payload after staging bytes drop.
    pub(crate) fn into_reservation(self) -> PayloadReservationToken {
        let Self {
            buffer,
            controller: _,
            reservation,
        } = self;
        drop(buffer);
        reservation
    }
}
