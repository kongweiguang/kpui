// @author kongweiguang

//! Linear submission receipts and transfer of frame pins into ledger-owned in-flight state.

use super::{LedgerInner, RenderError, ResourceId, SubmissionId, settle_record};
use core::num::NonZeroU64;
use std::sync::Arc;

impl LedgerInner {
    /// Registers one submission and disarms its frame guards without releasing their pin counts.
    pub(crate) fn register_submission(
        self: &Arc<Self>,
        submission_id: SubmissionId,
        mut guards: Vec<PinnedResourceGuard>,
    ) -> Result<SubmissionLease, RenderError> {
        if submission_id.0 == 0 {
            return Err(RenderError::InvalidSubmissionId);
        }
        if guards.iter().any(|guard| !Arc::ptr_eq(&guard.inner, self)) {
            return Err(RenderError::ForeignLedgerLease(ResourceId(0)));
        }
        let ids: Vec<ResourceId> = guards.iter().map(|guard| guard.resource_id).collect();
        let pinned_count = ids.len();
        let result = {
            let mut state = self.lock();
            if state.in_flight.contains_key(&submission_id) {
                Err(RenderError::SubmissionAlreadyRegistered(submission_id))
            } else if ids.iter().any(|id| {
                state
                    .records
                    .get(id)
                    .is_none_or(|record| record.pin_count == 0)
            }) {
                Err(RenderError::LedgerOverflow)
            } else {
                for id in &ids {
                    if let Some(record) = state.records.get_mut(id) {
                        record.last_submission = record.last_submission.max(submission_id);
                    }
                }
                state.in_flight.insert(submission_id, ids);
                Ok(())
            }
        };
        result?;
        for guard in &mut guards {
            guard.active = false;
        }
        drop(guards);
        Ok(SubmissionLease {
            ledger_id: Some(self.ledger_id),
            submission_id,
            registered: true,
            pinned_count,
        })
    }
}

/// RAII pin held by frame preparation; dropping it rolls back only an unsubmitted frame pin.
#[derive(Debug)]
pub struct PinnedResourceGuard {
    pub(super) inner: Arc<LedgerInner>,
    pub(super) resource_id: ResourceId,
    pub(super) active: bool,
}

impl PinnedResourceGuard {
    /// Returns the pinned allocation ID.
    #[must_use]
    pub const fn resource_id(&self) -> ResourceId {
        self.resource_id
    }
}

impl Drop for PinnedResourceGuard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        let mut state = self.inner.lock();
        let Some(record) = state.records.get_mut(&self.resource_id) else {
            return;
        };
        let Some(next_count) = record.pin_count.checked_sub(1) else {
            return;
        };
        record.pin_count = next_count;
        settle_record(&mut state, self.resource_id);
    }
}

/// Move-only submission receipt. Dropping it does not mark the GPU fence complete.
#[must_use]
#[derive(Debug)]
pub struct SubmissionLease {
    pub(super) ledger_id: Option<NonZeroU64>,
    pub(super) submission_id: SubmissionId,
    pub(super) registered: bool,
    pinned_count: usize,
}

impl SubmissionLease {
    /// Creates a non-completable token for a frame without ledger identity.
    pub(crate) const fn unbound(submission_id: SubmissionId) -> Self {
        Self {
            ledger_id: None,
            submission_id,
            registered: false,
            pinned_count: 0,
        }
    }

    /// Registers supplied guards with their owning ledger; empty input cannot identify a ledger.
    pub fn new(submission_id: SubmissionId, guards: Vec<PinnedResourceGuard>) -> Self {
        let Some(owner) = guards.first().map(|guard| Arc::clone(&guard.inner)) else {
            return Self::unbound(submission_id);
        };
        owner
            .register_submission(submission_id, guards)
            .unwrap_or_else(|_| Self::unbound(submission_id))
    }

    /// Returns the associated GPU submission ID.
    #[must_use]
    pub const fn submission_id(&self) -> SubmissionId {
        self.submission_id
    }
    /// Returns how many page/resource pins this submission holds.
    #[must_use]
    pub const fn pinned_count(&self) -> usize {
        self.pinned_count
    }
    /// Returns whether the ledger accepted and currently tracks this fence token.
    #[must_use]
    pub const fn is_registered(&self) -> bool {
        self.registered
    }
}
