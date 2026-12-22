// @author kongweiguang

//! Atomic monomorphized `SlotWriter` (`O(N)` adaptive sibling dedup, row namespace isolation, bounded formatting) and `StagedChunk`.

mod sibling_map;

use crate::payload::{EmitError, MAX_TREE_DEPTH, ScopePayloadBank};
use crate::slot::{
    ActionBinding, ChunkHandle, MAX_SLOTS_PER_SCOPE, PropBinding, Slot, SlotFlags, SlotKind,
};
use core::fmt;
use kpui_types::{NodeKey, RowKey, SignalId, SourceSite, StyleId};
use sibling_map::{SiblingEntry, SiblingHashTable, check_and_push_sibling};

/// Atomic candidate chunk validated for structural completeness and sibling key uniqueness by `SlotWriter::finish`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StagedChunk {
    slots: Vec<Slot>,
    sites: Vec<SourceSite>,
    payloads: ScopePayloadBank,
    actions: Vec<ActionBinding>,
    props: Vec<PropBinding>,
    handle: ChunkHandle,
}

impl Default for ChunkHandle {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl StagedChunk {
    /// Pre-allocates a reusable candidate/committed chunk for zero-allocation double-buffered `SlotWriter::finish_into` cycles.
    #[must_use]
    pub fn with_capacity(slot_cap: usize, payload_bytes_cap: usize) -> Self {
        Self {
            slots: Vec::with_capacity(slot_cap),
            sites: Vec::with_capacity(slot_cap),
            payloads: ScopePayloadBank::with_capacity(payload_bytes_cap, slot_cap / 2),
            actions: Vec::with_capacity(slot_cap / 4),
            props: Vec::with_capacity(slot_cap / 8),
            handle: ChunkHandle::EMPTY,
        }
    }

    /// Returns the flat slice of 32-byte `Slot` records.
    #[inline]
    #[must_use]
    pub fn slots(&self) -> &[Slot] {
        &self.slots
    }

    /// Returns source-site anchors aligned 1:1 with `slots`.
    #[inline]
    #[must_use]
    pub fn sites(&self) -> &[SourceSite] {
        &self.sites
    }

    /// Returns the scope-local dynamic UTF-8 payload bank.
    #[inline]
    #[must_use]
    pub const fn payloads(&self) -> &ScopePayloadBank {
        &self.payloads
    }

    /// Returns all 16-byte `ActionBinding` records attached to this chunk.
    #[inline]
    #[must_use]
    pub fn actions(&self) -> &[ActionBinding] {
        &self.actions
    }

    /// Returns all 16-byte `PropBinding` records attached to this chunk.
    #[inline]
    #[must_use]
    pub fn props(&self) -> &[PropBinding] {
        &self.props
    }

    /// Returns the internal physical chunk storage handle (`pub(crate)`).
    #[inline]
    #[must_use]
    pub(crate) const fn chunk_handle(&self) -> ChunkHandle {
        self.handle
    }

    /// Reports whether this chunk exceeds one `64 KiB` regular page (`2,048` slots) and requires the oversize block pool.
    #[inline]
    #[must_use]
    pub const fn is_oversize_block(&self) -> bool {
        self.chunk_handle().storage_kind == ChunkHandle::STORAGE_OVERSIZE_BLOCK
    }

    /// Full equality check comparing `Slot` slices, action/prop bindings, and `ScopePayloadBank` dynamic content.
    #[must_use]
    pub fn is_identical_to(&self, previous: &Self) -> bool {
        self.slots == previous.slots
            && self.actions == previous.actions
            && self.props == previous.props
            && self.payloads.content_eq(&previous.payloads)
    }
}

#[derive(Debug)]
struct OpenContainer {
    slot_idx: u32,
    open_site: SourceSite,
    last_child: Option<u32>,
    child_keys_start: usize,
    sibling_hash: Option<SiblingHashTable>,
}

/// Monomorphized linear UI writer (no `'a` lifetime, no generic return, `O(N)` adaptive sibling dedup, bounded `text_fmt`, sticky-error rollback).
#[derive(Debug, Default)]
pub struct SlotWriter {
    slots: Vec<Slot>,
    sites: Vec<SourceSite>,
    payloads: ScopePayloadBank,
    actions: Vec<ActionBinding>,
    props: Vec<PropBinding>,
    open_stack: Vec<OpenContainer>,
    sibling_key_scratch: Vec<SiblingEntry>,
    root_keys: Vec<SiblingEntry>,
    root_hash: Option<SiblingHashTable>,
    hash_pool: Vec<SiblingHashTable>,
    last_root_slot: Option<u32>,
    last_emitted_slot: Option<u32>,
    sticky_error: Option<EmitError>,
}

impl SlotWriter {
    /// Creates an empty `SlotWriter`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Pre-allocates slot, container-stack, sibling-key, and text capacities for zero-allocation warm re-emits.
    #[must_use]
    pub fn with_capacity(slot_cap: usize, payload_bytes_cap: usize) -> Self {
        Self {
            slots: Vec::with_capacity(slot_cap),
            sites: Vec::with_capacity(slot_cap),
            payloads: ScopePayloadBank::with_capacity(payload_bytes_cap, slot_cap / 2),
            open_stack: Vec::with_capacity(16),
            sibling_key_scratch: Vec::with_capacity(slot_cap),
            root_keys: Vec::with_capacity(8),
            ..Self::default()
        }
    }

    /// Reports whether a fatal structural error has been captured during emit.
    #[inline]
    #[must_use]
    pub const fn has_error(&self) -> bool {
        self.sticky_error.is_some()
    }

    /// Clears staging buffers and returns all open-addressing hash tables to the pool while retaining capacity for warm zero-alloc frames.
    pub fn clear_keep_capacity(&mut self) {
        self.slots.clear();
        self.sites.clear();
        self.payloads.clear_keep_capacity();
        self.actions.clear();
        self.props.clear();
        while let Some(mut open) = self.open_stack.pop() {
            if let Some(mut ht) = open.sibling_hash.take() {
                ht.clear_keep_capacity();
                self.hash_pool.push(ht);
            }
        }
        if let Some(mut rht) = self.root_hash.take() {
            rht.clear_keep_capacity();
            self.hash_pool.push(rht);
        }
        self.sibling_key_scratch.clear();
        self.root_keys.clear();
        self.last_root_slot = None;
        self.last_emitted_slot = None;
        self.sticky_error = None;
    }

    /// Opens a standard semantic-key container slot; must be paired with a subsequent `end()`.
    #[track_caller]
    pub fn begin_container(&mut self, key: NodeKey, style: StyleId) {
        let site = SourceSite::capture();
        self.open_container_slot(Slot::new(key, SlotKind::Container, style), site);
    }

    /// Opens a virtual/list row container keyed by a non-zero `RowKey` (sets `SlotFlags::ROW_KEYED` to isolate its namespace).
    #[track_caller]
    pub fn begin_row(&mut self, row: RowKey, style: StyleId) {
        let site = SourceSite::capture();
        let mut slot = Slot::new(NodeKey::from_row(row), SlotKind::Container, style);
        slot.flags |= SlotFlags::ROW_KEYED;
        self.open_container_slot(slot, site);
    }

    /// Scoped helper for a row container: sets `SlotFlags::ROW_KEYED` and automatically calls `end()` when `body` returns.
    #[track_caller]
    pub fn row(&mut self, row: RowKey, style: StyleId, body: impl FnOnce(&mut Self)) {
        self.begin_row(row, style);
        body(self);
        self.end();
    }

    fn open_container_slot(&mut self, slot: Slot, site: SourceSite) {
        if self.sticky_error.is_some() {
            return;
        }
        if self.open_stack.len() >= MAX_TREE_DEPTH {
            self.sticky_error = Some(EmitError::NestingDepthExceeded {
                limit: MAX_TREE_DEPTH,
                site,
            });
            return;
        }
        if let Some(idx) = self.push_slot_checked(slot, site) {
            let child_keys_start = self.sibling_key_scratch.len();
            self.open_stack.push(OpenContainer {
                slot_idx: idx,
                open_site: site,
                last_child: None,
                child_keys_start,
                sibling_hash: None,
            });
        }
    }

    /// Closes the most recently opened container and returns its dedup table to the pool; records `EmitError::UnbalancedContainerClose` if empty.
    #[track_caller]
    pub fn end(&mut self) {
        let site = SourceSite::capture();
        if self.sticky_error.is_some() {
            return;
        }
        let Some(mut closed) = self.open_stack.pop() else {
            self.sticky_error = Some(EmitError::UnbalancedContainerClose { site });
            return;
        };
        if let Some(mut ht) = closed.sibling_hash.take() {
            ht.clear_keep_capacity();
            self.hash_pool.push(ht);
        }
        self.sibling_key_scratch.truncate(closed.child_keys_start);
        self.last_emitted_slot = Some(closed.slot_idx);
    }

    /// Scoped helper for a container: automatically calls `end()` when `body` returns.
    #[track_caller]
    pub fn container(&mut self, key: NodeKey, style: StyleId, body: impl FnOnce(&mut Self)) {
        self.begin_container(key, style);
        body(self);
        self.end();
    }

    /// Emits a text leaf with default style, copying `text` into the scope-local `ScopePayloadBank`.
    #[track_caller]
    pub fn text(&mut self, key: NodeKey, text: &str) {
        let site = SourceSite::capture();
        self.emit_text_at(key, StyleId::DEFAULT, text, site);
    }

    /// Emits a text leaf with the given `StyleId`.
    #[track_caller]
    pub fn styled_text(&mut self, key: NodeKey, style: StyleId, text: &str) {
        let site = SourceSite::capture();
        self.emit_text_at(key, style, text, site);
    }

    /// Streams formatted text into `ScopePayloadBank` under the `MAX_SCOPE_PAYLOAD_BYTES` cap (no unbounded staging alloc; propagates `fmt::Error`).
    #[track_caller]
    pub fn text_fmt(&mut self, key: NodeKey, args: fmt::Arguments<'_>) {
        let site = SourceSite::capture();
        if self.sticky_error.is_some() {
            return;
        }
        match self.payloads.push_fmt(args, site) {
            Ok(payload_idx) => {
                let mut slot = Slot::new(key, SlotKind::Text, StyleId::DEFAULT);
                slot.payload = payload_idx;
                let _ = self.push_slot_checked(slot, site);
            }
            Err(err) => self.sticky_error = Some(err),
        }
    }

    /// Attaches a closure-free 16-byte click action binding to the most recently emitted slot.
    #[track_caller]
    pub fn on_click(&mut self, binding: ActionBinding) {
        let site = SourceSite::capture();
        if self.sticky_error.is_some() {
            return;
        }
        let Some(target_idx) = self.last_emitted_slot else {
            self.sticky_error = Some(EmitError::BindingWithoutTarget { site });
            return;
        };
        let Ok(action_idx) = u32::try_from(self.actions.len()) else {
            self.sticky_error = Some(EmitError::SlotLimitExceeded {
                limit: MAX_SLOTS_PER_SCOPE,
                site,
            });
            return;
        };
        self.actions.push(binding);
        if let Some(slot) = self.slots.get_mut(target_idx as usize) {
            slot.binding = action_idx;
        }
    }

    /// Registers a high-frequency presentation-layer `SignalId` property binding on the most recently emitted slot.
    #[track_caller]
    pub fn bind_prop(&mut self, signal: SignalId, prop_kind: u16, flags: u16) {
        let site = SourceSite::capture();
        if self.sticky_error.is_some() {
            return;
        }
        let Some(target_idx) = self.last_emitted_slot else {
            self.sticky_error = Some(EmitError::BindingWithoutTarget { site });
            return;
        };
        self.props
            .push(PropBinding::new(signal, target_idx, prop_kind, flags));
    }

    fn validate_complete(&self) -> Result<ChunkHandle, EmitError> {
        if let Some(err) = self.sticky_error {
            return Err(err);
        }
        if let Some(unclosed) = self.open_stack.last() {
            return Err(EmitError::UnclosedContainers {
                open_count: self.open_stack.len(),
                last_open_site: unclosed.open_site,
            });
        }
        let len_u16 = u16::try_from(self.slots.len()).unwrap_or(u16::MAX);
        Ok(ChunkHandle::for_staged_len(len_u16))
    }

    /// Finalizes emit and verifies pairing/uniqueness; rejects the candidate atomically on any unclosed container or sticky error.
    pub fn finish(self) -> Result<StagedChunk, EmitError> {
        let handle = self.validate_complete()?;
        Ok(StagedChunk {
            slots: self.slots,
            sites: self.sites,
            payloads: self.payloads,
            actions: self.actions,
            props: self.props,
            handle,
        })
    }

    /// Swaps the validated chunk into reusable `out` while retaining all `SlotWriter` capacities (zero-alloc warm double-buffering).
    pub fn finish_into(&mut self, out: &mut StagedChunk) -> Result<(), EmitError> {
        let handle = self.validate_complete()?;
        core::mem::swap(&mut self.slots, &mut out.slots);
        core::mem::swap(&mut self.sites, &mut out.sites);
        core::mem::swap(&mut self.payloads, &mut out.payloads);
        core::mem::swap(&mut self.actions, &mut out.actions);
        core::mem::swap(&mut self.props, &mut out.props);
        out.handle = handle;
        self.clear_keep_capacity();
        Ok(())
    }

    fn emit_text_at(&mut self, key: NodeKey, style: StyleId, text: &str, site: SourceSite) {
        if self.sticky_error.is_some() {
            return;
        }
        match self.payloads.push_str(text, site) {
            Ok(payload_idx) => {
                let mut slot = Slot::new(key, SlotKind::Text, style);
                slot.payload = payload_idx;
                let _ = self.push_slot_checked(slot, site);
            }
            Err(err) => self.sticky_error = Some(err),
        }
    }

    fn push_slot_checked(&mut self, slot: Slot, site: SourceSite) -> Option<u32> {
        if !slot.key.is_defined() {
            self.sticky_error = Some(EmitError::InvalidNodeKey { site });
            return None;
        }
        if self.slots.len() >= MAX_SLOTS_PER_SCOPE {
            self.sticky_error = Some(EmitError::SlotLimitExceeded {
                limit: MAX_SLOTS_PER_SCOPE,
                site,
            });
            return None;
        }
        let entry = SiblingEntry {
            key: slot.key,
            is_row_keyed: (slot.flags & SlotFlags::ROW_KEYED) != 0,
            site,
        };
        if let Some(parent) = self.open_stack.last_mut() {
            if let Some(first_site) = check_and_push_sibling(
                &mut self.sibling_key_scratch,
                parent.child_keys_start,
                &mut parent.sibling_hash,
                &mut self.hash_pool,
                entry,
            ) {
                self.sticky_error = Some(EmitError::DuplicateSiblingKey {
                    parent_slot: parent.slot_idx,
                    key: slot.key,
                    first_site,
                    duplicate_site: site,
                });
                return None;
            }
        } else if let Some(first_site) = check_and_push_sibling(
            &mut self.root_keys,
            0,
            &mut self.root_hash,
            &mut self.hash_pool,
            entry,
        ) {
            self.sticky_error = Some(EmitError::DuplicateSiblingKey {
                parent_slot: Slot::NONE_INDEX,
                key: slot.key,
                first_site,
                duplicate_site: site,
            });
            return None;
        }

        let idx = self.slots.len() as u32;
        self.slots.push(slot);
        self.sites.push(site);
        self.link_into_parent(idx);
        self.last_emitted_slot = Some(idx);
        Some(idx)
    }

    fn link_into_parent(&mut self, child_idx: u32) {
        if let Some(parent) = self.open_stack.last_mut() {
            match parent.last_child {
                None => {
                    if let Some(p_slot) = self.slots.get_mut(parent.slot_idx as usize) {
                        p_slot.first_child = child_idx;
                    }
                }
                Some(prev_sib) => {
                    if let Some(s_slot) = self.slots.get_mut(prev_sib as usize) {
                        s_slot.next_sibling = child_idx;
                    }
                }
            }
            parent.last_child = Some(child_idx);
        } else {
            if let Some(prev_root) = self.last_root_slot
                && let Some(r_slot) = self.slots.get_mut(prev_root as usize)
            {
                r_slot.next_sibling = child_idx;
            }
            self.last_root_slot = Some(child_idx);
        }
    }
}

#[cfg(test)]
mod tests;
