// @author kongweiguang

//! Validated candidate chunks transferred into the reconciliation transaction.

use crate::payload::ScopePayloadBank;
use crate::slot::{ActionBinding, PropBinding, RegistryId, Slot};
use kpui_types::SourceSite;

/// A complete validated candidate chunk ready for transactional reconciliation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StagedChunk {
    pub(super) slots: Vec<Slot>,
    pub(super) sites: Vec<SourceSite>,
    pub(super) payloads: ScopePayloadBank,
    pub(super) registry_id: Option<RegistryId>,
}

impl StagedChunk {
    /// Reserves reusable storage for a candidate chunk.
    #[must_use]
    pub fn with_capacity(slot_cap: usize, payload_bytes_cap: usize) -> Self {
        Self {
            slots: Vec::with_capacity(slot_cap.min(crate::slot::MAX_SLOTS_PER_SCOPE)),
            sites: Vec::with_capacity(slot_cap.min(crate::slot::MAX_SLOTS_PER_SCOPE)),
            payloads: ScopePayloadBank::with_capacity(payload_bytes_cap, slot_cap),
            registry_id: None,
        }
    }

    /// Returns the emitted slots in preorder.
    #[inline]
    #[must_use]
    pub fn slots(&self) -> &[Slot] {
        &self.slots
    }

    /// Returns source sites aligned with the emitted slots.
    #[inline]
    #[must_use]
    pub fn sites(&self) -> &[SourceSite] {
        &self.sites
    }

    /// Returns scope-private text and binding payloads.
    #[inline]
    #[must_use]
    pub const fn payloads(&self) -> &ScopePayloadBank {
        &self.payloads
    }

    /// Returns mutable scope payload storage for kernel-internal buffer reuse.
    pub(crate) fn payloads_mut(&mut self) -> &mut ScopePayloadBank {
        &mut self.payloads
    }

    /// Clears logical content while preserving every candidate buffer capacity.
    pub(crate) fn clear_keep_capacity(&mut self) {
        self.slots.clear();
        self.sites.clear();
        self.payloads.clear_keep_capacity();
        self.registry_id = None;
    }

    /// Returns slot and source-site capacities for kernel reuse regression tests.
    #[cfg(test)]
    pub(crate) fn buffer_capacities(&self) -> (usize, usize) {
        (self.slots.capacity(), self.sites.capacity())
    }

    /// Returns the number of lowered action records without exposing their ABI type.
    #[inline]
    #[must_use]
    pub fn action_count(&self) -> usize {
        self.payloads.actions().len()
    }

    /// Returns action records for kernel-internal reconciliation.
    #[inline]
    #[must_use]
    pub(crate) fn actions(&self) -> &[ActionBinding] {
        self.payloads.actions()
    }

    /// Returns property binding records.
    #[inline]
    #[must_use]
    pub fn props(&self) -> &[PropBinding] {
        self.payloads.props()
    }

    /// Reports whether the candidate uses the oversize allocation path.
    #[inline]
    #[must_use]
    pub const fn is_oversize_block(&self) -> bool {
        self.slots.len() > crate::slot::REGULAR_PAGE_SLOTS
    }

    /// Compares slot records and every content-bearing payload category.
    #[must_use]
    pub fn is_identical_to(&self, previous: &Self) -> bool {
        self.slots == previous.slots
            && self.registry_id == previous.registry_id
            && self.actions() == previous.actions()
            && self.payloads.content_eq(&previous.payloads)
    }

    /// Returns the registry provenance carried by lowered actions.
    #[inline]
    #[must_use]
    pub const fn registry_id(&self) -> Option<RegistryId> {
        self.registry_id
    }

    /// Splits candidate buffers for kernel-internal structural planning.
    pub(crate) fn take_parts(
        &mut self,
    ) -> (
        Vec<Slot>,
        Vec<SourceSite>,
        ScopePayloadBank,
        Option<RegistryId>,
    ) {
        (
            core::mem::take(&mut self.slots),
            core::mem::take(&mut self.sites),
            core::mem::take(&mut self.payloads),
            self.registry_id.take(),
        )
    }

    /// Restores kernel-owned buffers so the candidate can be emitted into again.
    pub(crate) fn replace_parts(
        &mut self,
        slots: Vec<Slot>,
        sites: Vec<SourceSite>,
        payloads: ScopePayloadBank,
        registry_id: Option<RegistryId>,
    ) {
        self.slots = slots;
        self.sites = sites;
        self.payloads = payloads;
        self.registry_id = registry_id;
    }

    /// Builds malformed candidate input for validator rollback tests.
    #[cfg(test)]
    pub(crate) fn from_parts_for_test(
        slots: Vec<Slot>,
        sites: Vec<SourceSite>,
        payloads: ScopePayloadBank,
        registry_id: Option<RegistryId>,
    ) -> Self {
        Self {
            slots,
            sites,
            payloads,
            registry_id,
        }
    }
}
