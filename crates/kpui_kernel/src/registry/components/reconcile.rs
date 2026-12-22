// @author kongweiguang

//! Reconciliation hooks that commit or reverse component state and effects atomically.

use super::super::Registry;
use super::ComponentArena;
use crate::context::{Effect, Tx};
use crate::driver::{ComponentProps, ComponentVtable};
use crate::payload::MountDescriptor;
use crate::reconcile::{Kernel, ReconcileError, ReconcileHooks, StagedChunk};
use crate::slot::Slot;
use kpui_types::{NodeId, ScopeId};

/// Successful component reconciliation output with deferred lifecycle effects.
#[derive(Debug)]
pub struct ComponentCommit {
    delta: crate::diff::CommitDelta,
    effects: Vec<Effect>,
}

impl ComponentCommit {
    /// Returns the node identity changes committed by reconciliation.
    #[must_use]
    pub const fn delta(&self) -> &crate::diff::CommitDelta {
        &self.delta
    }

    /// Returns mount, props, and unmount effects staged for post-commit execution.
    #[must_use]
    pub fn effects(&self) -> &[Effect] {
        &self.effects
    }
}

struct ComponentReconcileHooks<'a> {
    registry_id: crate::slot::RegistryId,
    vtables: &'a [ComponentVtable],
    arena: &'a mut ComponentArena,
    tx: Tx,
}

impl ComponentReconcileHooks<'_> {
    fn vtable_for(&self, props: &ComponentProps) -> Result<ComponentVtable, ReconcileError> {
        if props.registry_id != self.registry_id {
            return Err(ReconcileError::HookRejected);
        }
        let vtable = self
            .vtables
            .get(props.driver_raw as usize)
            .copied()
            .ok_or(ReconcileError::HookRejected)?;
        if vtable.driver_type != props.vtable.driver_type
            || vtable.props_type != props.vtable.props_type
        {
            return Err(ReconcileError::HookRejected);
        }
        Ok(vtable)
    }

    fn finish(mut self) -> Vec<Effect> {
        let mut effects = self.tx.take_effects();
        effects.extend(self.arena.take_effects());
        effects
    }
}

impl ReconcileHooks for ComponentReconcileHooks<'_> {
    fn on_component_mount(
        &mut self,
        scope: ScopeId,
        node: NodeId,
        _slot: Slot,
        _mount: Option<MountDescriptor>,
        props: Option<&ComponentProps>,
    ) -> Result<(), ReconcileError> {
        let props = props.ok_or(ReconcileError::InvalidSlotTopology)?;
        let vtable = self.vtable_for(props)?;
        self.arena
            .mount(self.registry_id, node, props, scope, vtable)
            .map_err(|_| ReconcileError::HookRejected)
    }

    fn on_component_props_changed(
        &mut self,
        _scope: ScopeId,
        node: NodeId,
        _old_slot: Slot,
        _new_slot: Slot,
        old_props: &ComponentProps,
        new_props: &ComponentProps,
    ) -> Result<(), ReconcileError> {
        let vtable = self.vtable_for(new_props)?;
        if vtable.driver_type != old_props.vtable.driver_type {
            return Err(ReconcileError::HookRejected);
        }
        self.arena
            .props_changed(node, old_props, new_props, &mut self.tx)
            .map_err(|_| ReconcileError::HookRejected)
    }

    fn on_unmount(&mut self, _scope: ScopeId, node: NodeId, _old_slot: Slot) {
        self.arena.unmount(node);
    }

    fn on_rollback(&mut self, _scope: ScopeId, node: NodeId) {
        self.arena.rollback_node(node);
    }

    fn on_commit(&mut self, _scope: ScopeId) {
        self.arena.commit();
    }
}

impl Registry {
    /// Reconciles a component-bearing candidate and returns effects after atomic publication.
    pub fn reconcile_components(
        &mut self,
        kernel: &mut Kernel,
        scope: ScopeId,
        mut candidate: StagedChunk,
    ) -> Result<ComponentCommit, ReconcileError> {
        self.reconcile_components_reusing(kernel, scope, &mut candidate)
    }

    /// Reconciles a reusable component candidate with state and effects rolled back on hook failure.
    pub fn reconcile_components_reusing(
        &mut self,
        kernel: &mut Kernel,
        scope: ScopeId,
        candidate: &mut StagedChunk,
    ) -> Result<ComponentCommit, ReconcileError> {
        let snapshots = self.committed_domain_snapshots();
        let mut hooks = ComponentReconcileHooks {
            registry_id: self.registry_id,
            vtables: &self.components,
            arena: &mut self.component_arena,
            tx: Tx::with_committed_snapshots(self.registry_id, snapshots),
        };
        match kernel.reconcile_reusing_with_hooks(scope, candidate, &mut hooks) {
            Ok(delta) => Ok(ComponentCommit {
                delta,
                effects: hooks.finish(),
            }),
            Err(error) => {
                hooks.arena.abort();
                Err(error)
            }
        }
    }
}
