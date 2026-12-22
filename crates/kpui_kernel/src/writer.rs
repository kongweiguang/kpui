// @author kongweiguang

//! Linear slot emission, bounded payload staging, and registry-checked action lowering.

use crate::driver::{ComponentDriver, ComponentId, ComponentProps};
use crate::payload::{EmitError, MAX_TREE_DEPTH, MountDescriptor, ScopePayloadBank};
use crate::reconcile::sibling_map::{SiblingEntry, SiblingHashTable, check_and_push_sibling};
use crate::slot::{
    BoundAction, MAX_SLOTS_PER_SCOPE, PropBinding, RegistryId, Slot, SlotFlags, SlotKind,
};
use kpui_types::{LocalNodeKey, NodeKey, RowKey, ScopeId, SourceSite, StyleId};

#[path = "reconcile/staged_chunk.rs"]
mod staging;
mod text;
pub use staging::StagedChunk;

#[derive(Debug)]
struct OpenContainer {
    slot_idx: u32,
    open_site: SourceSite,
    last_child: Option<u32>,
    child_keys_start: usize,
    sibling_hash: Option<SiblingHashTable>,
}

/// Reusable declarative slot writer with sticky validation and registry-bound action checks.
#[derive(Debug, Default)]
pub struct SlotWriter {
    slots: Vec<Slot>,
    sites: Vec<SourceSite>,
    payloads: ScopePayloadBank,
    component_props: Vec<ComponentProps>,
    registry_id: Option<RegistryId>,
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
    /// Creates an unbound writer that rejects registry-owned actions.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a writer that accepts actions owned by `registry_id`.
    #[must_use]
    pub fn for_registry(registry_id: RegistryId) -> Self {
        Self {
            registry_id: Some(registry_id),
            ..Self::default()
        }
    }

    /// Reserves slot, stack, dedup, and payload storage for reusable emits.
    #[must_use]
    pub fn with_capacity(slot_cap: usize, payload_bytes_cap: usize) -> Self {
        Self {
            slots: Vec::with_capacity(slot_cap.min(MAX_SLOTS_PER_SCOPE)),
            sites: Vec::with_capacity(slot_cap.min(MAX_SLOTS_PER_SCOPE)),
            payloads: ScopePayloadBank::with_capacity(payload_bytes_cap, slot_cap),
            open_stack: Vec::with_capacity(16),
            sibling_key_scratch: Vec::with_capacity(slot_cap.min(MAX_SLOTS_PER_SCOPE)),
            root_keys: Vec::with_capacity(8),
            ..Self::default()
        }
    }

    /// Reports whether an emit operation has set a sticky error.
    #[inline]
    #[must_use]
    pub const fn has_error(&self) -> bool {
        self.sticky_error.is_some()
    }

    /// Clears emitted data and reuses all backing capacities.
    pub fn clear_keep_capacity(&mut self) {
        self.slots.clear();
        self.sites.clear();
        self.payloads.clear_keep_capacity();
        self.component_props.clear();
        while let Some(mut open) = self.open_stack.pop() {
            if let Some(mut table) = open.sibling_hash.take() {
                table.clear_keep_capacity();
                self.hash_pool.push(table);
            }
        }
        if let Some(mut table) = self.root_hash.take() {
            table.clear_keep_capacity();
            self.hash_pool.push(table);
        }
        self.sibling_key_scratch.clear();
        self.root_keys.clear();
        self.last_root_slot = None;
        self.last_emitted_slot = None;
        self.sticky_error = None;
    }

    /// Opens a semantic container and records its source site.
    #[track_caller]
    pub fn begin_container(&mut self, key: NodeKey, style: StyleId) {
        self.open_container_slot(
            Slot::new(key, SlotKind::Container, style),
            SourceSite::capture(),
        );
    }

    /// Opens a persistent row container in its separate key namespace.
    #[track_caller]
    pub fn begin_row(&mut self, row: RowKey, style: StyleId) {
        let mut slot = Slot::new(NodeKey::from_row(row), SlotKind::Container, style);
        slot.flags |= SlotFlags::ROW_KEYED;
        self.open_container_slot(slot, SourceSite::capture());
    }

    /// Emits a container body and closes the container after the callback returns.
    #[track_caller]
    pub fn container(&mut self, key: NodeKey, style: StyleId, body: impl FnOnce(&mut Self)) {
        self.begin_container(key, style);
        body(self);
        self.end();
    }

    /// Emits a row body and closes its row container after the callback returns.
    #[track_caller]
    pub fn row(&mut self, row: RowKey, style: StyleId, body: impl FnOnce(&mut Self)) {
        self.begin_row(row, style);
        body(self);
        self.end();
    }

    /// Closes the most recently opened container or records a sticky pairing error.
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
        if let Some(mut table) = closed.sibling_hash.take() {
            table.clear_keep_capacity();
            self.hash_pool.push(table);
        }
        self.sibling_key_scratch.truncate(closed.child_keys_start);
        self.last_emitted_slot = Some(closed.slot_idx);
    }

    /// Emits a sub-scope attachment with a default container style.
    #[track_caller]
    pub fn sub_scope(&mut self, key: NodeKey, child_scope: ScopeId) {
        self.emit_mount(
            key,
            StyleId::DEFAULT,
            SlotKind::Container,
            child_scope,
            None,
        );
    }

    /// Emits a typed stateful component mount and owns its props until candidate commit.
    #[track_caller]
    pub fn component<D: ComponentDriver>(
        &mut self,
        key: NodeKey,
        driver: ComponentId<D>,
        props: D::Props,
    ) {
        let site = SourceSite::capture();
        if self.sticky_error.is_some() {
            return;
        }
        if self.registry_id != Some(driver.registry_id()) {
            self.sticky_error = Some(EmitError::ForeignRegistryComponent {
                expected: self.registry_id,
                actual: driver.registry_id(),
                site,
            });
            return;
        }
        let slot = Slot::new(key, SlotKind::Component, StyleId::DEFAULT);
        let Some(index) = self.push_slot_checked(slot, site) else {
            return;
        };
        self.payloads.push_mount(MountDescriptor::new(
            index,
            ScopeId::INVALID,
            Some(driver.raw()),
        ));
        self.component_props.push(ComponentProps::new::<D>(
            index,
            driver.raw(),
            driver.registry_id(),
            props,
        ));
    }

    /// Lowers an action only after checking its owning registry and appends it to the current slot range.
    #[track_caller]
    pub fn on_click(&mut self, action: BoundAction) {
        let site = SourceSite::capture();
        if self.sticky_error.is_some() {
            return;
        }
        let Some(target_idx) = self.last_emitted_slot else {
            self.sticky_error = Some(EmitError::BindingWithoutTarget { site });
            return;
        };
        let Some(registry_id) = self.registry_id else {
            self.sticky_error = Some(EmitError::ForeignRegistryRoute {
                expected: None,
                actual: action.registry_id(),
                site,
            });
            return;
        };
        let binding = match action.lower_for(registry_id) {
            Ok(binding) => binding,
            Err(EmitError::ForeignRegistryRoute {
                expected, actual, ..
            }) => {
                self.sticky_error = Some(EmitError::ForeignRegistryRoute {
                    expected,
                    actual,
                    site,
                });
                return;
            }
            Err(error) => {
                self.sticky_error = Some(error);
                return;
            }
        };
        let Some(slot) = self.slots.get(target_idx as usize) else {
            self.sticky_error = Some(EmitError::BindingWithoutTarget { site });
            return;
        };
        let (start, count) = if slot.binding == Slot::NONE_INDEX {
            (self.payloads.actions().len(), 0usize)
        } else {
            (
                (slot.binding & 0xffff) as usize,
                (slot.binding >> 16) as usize,
            )
        };
        if count == u16::MAX as usize || self.payloads.actions().len() >= u16::MAX as usize {
            self.sticky_error = Some(EmitError::SlotCapacityExceeded {
                limit: MAX_SLOTS_PER_SCOPE,
                site,
            });
            return;
        }
        if self.payloads.push_action(binding).is_err() {
            self.sticky_error = Some(EmitError::SlotCapacityExceeded {
                limit: MAX_SLOTS_PER_SCOPE,
                site,
            });
            return;
        }
        if let Some(slot) = self.slots.get_mut(target_idx as usize) {
            slot.binding = start as u32 | (((count + 1) as u32) << 16);
        }
    }

    /// Adds a property binding for a previously emitted target slot.
    #[track_caller]
    pub fn bind_prop(&mut self, binding: PropBinding) {
        let site = SourceSite::capture();
        if self.sticky_error.is_some() {
            return;
        }
        let Some(target) = self.slots.get_mut(binding.target_slot as usize) else {
            self.sticky_error = Some(EmitError::BindingWithoutTarget { site });
            return;
        };
        target.flags |= SlotFlags::HAS_PROP_BINDING;
        self.payloads.push_prop(binding);
    }

    /// Validates the candidate and transfers its vectors into an owned chunk.
    pub fn finish(self) -> Result<StagedChunk, EmitError> {
        self.validate_complete()?;
        Ok(StagedChunk {
            slots: self.slots,
            sites: self.sites,
            payloads: self.payloads,
            component_props: self.component_props,
            registry_id: self.registry_id,
        })
    }

    /// Swaps valid data into a reusable candidate while retaining writer capacities.
    pub fn finish_into(&mut self, out: &mut StagedChunk) -> Result<(), EmitError> {
        self.validate_complete()?;
        core::mem::swap(&mut self.slots, &mut out.slots);
        core::mem::swap(&mut self.sites, &mut out.sites);
        core::mem::swap(&mut self.payloads, &mut out.payloads);
        core::mem::swap(&mut self.component_props, &mut out.component_props);
        out.registry_id = self.registry_id;
        self.clear_keep_capacity();
        Ok(())
    }

    /// Opens a validated container slot and starts its sibling scope.
    fn open_container_slot(&mut self, slot: Slot, site: SourceSite) {
        if self.sticky_error.is_some() {
            return;
        }
        if self.open_stack.len() >= MAX_TREE_DEPTH {
            self.sticky_error = Some(EmitError::MaxDepthExceeded {
                limit: MAX_TREE_DEPTH,
                site,
            });
            return;
        }
        if let Some(index) = self.push_slot_checked(slot, site) {
            self.open_stack.push(OpenContainer {
                slot_idx: index,
                open_site: site,
                last_child: None,
                child_keys_start: self.sibling_key_scratch.len(),
                sibling_hash: None,
            });
        }
    }

    /// Emits a mount slot and associates its scope descriptor with the resulting slot index.
    fn emit_mount(
        &mut self,
        key: NodeKey,
        style: StyleId,
        kind: SlotKind,
        child_scope: ScopeId,
        component_id: Option<u32>,
    ) {
        if self.sticky_error.is_some() {
            return;
        }
        let slot = Slot::new(key, kind, style);
        let site = SourceSite::capture();
        if let Some(index) = self.push_slot_checked(slot, site) {
            self.payloads
                .push_mount(MountDescriptor::new(index, child_scope, component_id));
        }
    }

    /// Validates sticky errors, container balancing, and the maximum slot count.
    fn validate_complete(&self) -> Result<(), EmitError> {
        if let Some(error) = self.sticky_error {
            return Err(error);
        }
        if let Some(open) = self.open_stack.last() {
            return Err(EmitError::UnclosedContainers {
                open_count: self.open_stack.len(),
                last_open_site: open.open_site,
            });
        }
        Ok(())
    }

    /// Checks node identity and records its parent-local sibling key before linking the slot.
    fn push_slot_checked(&mut self, slot: Slot, site: SourceSite) -> Option<u32> {
        if !slot.key.is_defined() {
            self.sticky_error = Some(EmitError::InvalidNodeKey { site });
            return None;
        }
        if self.slots.len() >= MAX_SLOTS_PER_SCOPE {
            self.sticky_error = Some(EmitError::SlotCapacityExceeded {
                limit: MAX_SLOTS_PER_SCOPE,
                site,
            });
            return None;
        }
        let local_key = LocalNodeKey {
            key: slot.key,
            is_row_keyed: slot.flags & SlotFlags::ROW_KEYED != 0,
        };
        let entry = SiblingEntry {
            key: slot.key,
            is_row_keyed: local_key.is_row_keyed,
            site,
        };
        let duplicate = if let Some(parent) = self.open_stack.last_mut() {
            check_and_push_sibling(
                &mut self.sibling_key_scratch,
                parent.child_keys_start,
                &mut parent.sibling_hash,
                &mut self.hash_pool,
                entry,
            )
            .map(|first_site| (parent.slot_idx, first_site))
        } else {
            check_and_push_sibling(
                &mut self.root_keys,
                0,
                &mut self.root_hash,
                &mut self.hash_pool,
                entry,
            )
            .map(|first_site| (Slot::NONE_INDEX, first_site))
        };
        if let Some((parent_slot, first_site)) = duplicate {
            self.sticky_error = Some(EmitError::DuplicateSiblingKey {
                parent_slot,
                key: slot.key,
                local_key,
                first_site,
                duplicate_site: site,
            });
            return None;
        }
        let index = self.slots.len() as u32;
        self.slots.push(slot);
        self.sites.push(site);
        self.link_into_parent(index);
        self.last_emitted_slot = Some(index);
        Some(index)
    }

    /// Links a new slot into its open container or into the scope root list.
    fn link_into_parent(&mut self, child_index: u32) {
        if let Some(parent) = self.open_stack.last_mut() {
            if let Some(previous) = parent.last_child {
                if let Some(slot) = self.slots.get_mut(previous as usize) {
                    slot.next_sibling = child_index;
                }
            } else if let Some(slot) = self.slots.get_mut(parent.slot_idx as usize) {
                slot.first_child = child_index;
            }
            parent.last_child = Some(child_index);
        } else {
            if let Some(previous) = self.last_root_slot
                && let Some(slot) = self.slots.get_mut(previous as usize)
            {
                slot.next_sibling = child_index;
            }
            self.last_root_slot = Some(child_index);
        }
    }
}
