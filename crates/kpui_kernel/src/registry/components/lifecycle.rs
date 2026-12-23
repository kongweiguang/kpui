// @author kongweiguang

//! Public component operations routed through registered erased driver tables.

use super::super::Registry;
use super::ComponentInstance;
use crate::context::{ComponentError, Effect, ReadCtx, Tx};
use crate::driver::{
    ComponentDriver, ComponentId, ComponentPaintCtx, ComponentVtable, ImeCursorArea, ImeQueryCtx,
};
use crate::reconcile::SlotWriter;
use crate::store::StoreState;
use kpui_types::NodeId;

impl Registry {
    /// Runs a component update with a checkpoint so an error restores its local state.
    pub fn update_component<D: ComponentDriver>(
        &mut self,
        driver: ComponentId<D>,
        node: NodeId,
        msg: D::Msg,
    ) -> Result<Vec<Effect>, ComponentError> {
        let vtable = self.component_vtable(driver)?;
        let snapshots = self.committed_domain_snapshots();
        let instance = self
            .component_arena
            .instances
            .get_mut(&node)
            .ok_or(ComponentError::TypeMismatch)?;
        if instance.vtable.driver_type != vtable.driver_type {
            return Err(ComponentError::TypeMismatch);
        }
        let checkpoint = vtable.checkpoint(instance.state.as_ref())?;
        let mut tx = Tx::with_committed_snapshots(self.registry_id, snapshots);
        tx.begin_invocation(instance.scope.index());
        let result = vtable.update(
            instance.state.as_mut(),
            instance.props.as_ref(),
            Box::new(msg),
            &mut tx,
        );
        if let Err(error) = result {
            vtable.rollback(instance.state.as_mut(), checkpoint)?;
            return Err(error);
        }
        tx.finish_invocation();
        Ok(tx.take_effects())
    }

    /// Emits a mounted component through its registered driver vtable.
    pub fn emit_component<D: ComponentDriver>(
        &self,
        driver: ComponentId<D>,
        node: NodeId,
        cx: &ReadCtx,
        ui: &mut SlotWriter,
    ) -> Result<(), ComponentError> {
        let instance = self.component_instance(driver, node)?;
        instance
            .vtable
            .emit(instance.state.as_ref(), instance.props.as_ref(), cx, ui)
    }

    /// Runs a mounted component's retained custom scene painter.
    pub fn paint_component_scene<D: ComponentDriver>(
        &self,
        driver: ComponentId<D>,
        node: NodeId,
        cx: &mut ComponentPaintCtx,
    ) -> Result<(), ComponentError> {
        let instance = self.component_instance(driver, node)?;
        instance
            .vtable
            .paint(instance.state.as_ref(), instance.props.as_ref(), cx)
    }

    /// Queries a mounted component's current IME caret geometry.
    pub fn component_ime_cursor_area<D: ComponentDriver>(
        &self,
        driver: ComponentId<D>,
        node: NodeId,
        cx: &ImeQueryCtx,
    ) -> Result<Option<ImeCursorArea>, ComponentError> {
        let instance = self.component_instance(driver, node)?;
        instance
            .vtable
            .ime(instance.state.as_ref(), instance.props.as_ref(), cx)
    }

    /// Returns one mounted component's typed state for host integration and inspection.
    pub fn component_state<D: ComponentDriver>(
        &self,
        driver: ComponentId<D>,
        node: NodeId,
    ) -> Result<&D::State, ComponentError> {
        let instance = self.component_instance(driver, node)?;
        instance
            .state
            .downcast_ref::<D::State>()
            .ok_or(ComponentError::TypeMismatch)
    }

    /// Replaces the unique mounted state of driver `D` in `scope` without lifecycle callbacks.
    pub fn restore_component_state<D: ComponentDriver>(
        &mut self,
        scope: kpui_types::ScopeId,
        state: D::State,
    ) -> Result<(), ComponentError> {
        let node = self.component_node_for_scope::<D>(scope)?;
        self.restore_component_state_at::<D>(node, state)
    }

    /// Rebuilds and installs the unique mounted state for `D` without mounting or effects.
    pub fn reconstruct_component<D: ComponentDriver>(
        &mut self,
        scope: kpui_types::ScopeId,
        checkpoint: &<D::State as StoreState>::Checkpoint,
    ) -> Result<(), ComponentError> {
        let node = self.component_node_for_scope::<D>(scope)?;
        let state = <D::State as StoreState>::reconstruct(checkpoint);
        self.restore_component_state_at::<D>(node, state)
    }

    /// Rebuilds the mounted state at one exact node without running lifecycle hooks.
    ///
    /// Targeting the node identity avoids scope-level ambiguity when one driver has multiple mounts.
    pub fn reconstruct_component_at<D: ComponentDriver>(
        &mut self,
        driver: ComponentId<D>,
        node: NodeId,
        checkpoint: &<D::State as StoreState>::Checkpoint,
    ) -> Result<(), ComponentError> {
        self.component_instance(driver, node)?;
        let state = <D::State as StoreState>::reconstruct(checkpoint);
        self.restore_component_state_at::<D>(node, state)
    }

    /// Finds one driver state in its owner scope and rejects missing or ambiguous matches.
    fn component_node_for_scope<D: ComponentDriver>(
        &self,
        scope: kpui_types::ScopeId,
    ) -> Result<NodeId, ComponentError> {
        let mut has_scope = false;
        let mut matching_node = None;
        for (&node, instance) in &self.component_arena.instances {
            if instance.scope != scope {
                continue;
            }
            has_scope = true;
            if instance.vtable.driver_type == core::any::TypeId::of::<D>()
                && matching_node.replace(node).is_some()
            {
                return Err(ComponentError::TypeMismatch);
            }
        }
        matching_node.ok_or(if has_scope {
            ComponentError::TypeMismatch
        } else {
            ComponentError::MissingScope
        })
    }

    /// Moves a reconstructed state into its existing type-erased allocation without hooks.
    fn restore_component_state_at<D: ComponentDriver>(
        &mut self,
        node: NodeId,
        state: D::State,
    ) -> Result<(), ComponentError> {
        let instance = self
            .component_arena
            .instances
            .get_mut(&node)
            .ok_or(ComponentError::MissingScope)?;
        if instance.vtable.driver_type != core::any::TypeId::of::<D>() {
            return Err(ComponentError::TypeMismatch);
        }
        *instance
            .state
            .downcast_mut::<D::State>()
            .ok_or(ComponentError::TypeMismatch)? = state;
        Ok(())
    }

    fn component_vtable<D: ComponentDriver>(
        &self,
        driver: ComponentId<D>,
    ) -> Result<ComponentVtable, ComponentError> {
        if driver.registry_id != self.registry_id {
            return Err(ComponentError::TypeMismatch);
        }
        let vtable = self
            .components
            .get(driver.raw as usize)
            .copied()
            .ok_or(ComponentError::TypeMismatch)?;
        if vtable.driver_type != core::any::TypeId::of::<D>() {
            return Err(ComponentError::TypeMismatch);
        }
        Ok(vtable)
    }

    fn component_instance<D: ComponentDriver>(
        &self,
        driver: ComponentId<D>,
        node: NodeId,
    ) -> Result<&ComponentInstance, ComponentError> {
        let vtable = self.component_vtable(driver)?;
        let instance = self
            .component_arena
            .instances
            .get(&node)
            .ok_or(ComponentError::TypeMismatch)?;
        if instance.registry_id != self.registry_id
            || instance.driver_raw != driver.raw
            || instance.vtable.driver_type != vtable.driver_type
        {
            return Err(ComponentError::TypeMismatch);
        }
        Ok(instance)
    }
}
