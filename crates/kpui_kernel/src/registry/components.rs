// @author kongweiguang

//! Component state arena with checkpointed props updates and deferred lifecycle effects.

mod lifecycle;
mod reconcile;

pub use reconcile::ComponentCommit;

use super::Registry;
use crate::context::{ComponentError, Effect, Tx};
use crate::driver::{ComponentProps, ComponentVtable};
use crate::tx::CommittedDomainSnapshot;
use core::any::Any;
use core::fmt;
use kpui_types::{NodeId, ScopeId};
use std::collections::HashMap;
use std::sync::Arc;

struct ComponentInstance {
    driver_raw: u32,
    registry_id: crate::slot::RegistryId,
    scope: ScopeId,
    vtable: ComponentVtable,
    props: Arc<dyn Any>,
    state: Box<dyn Any>,
}

impl fmt::Debug for ComponentInstance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ComponentInstance")
            .field("driver_raw", &self.driver_raw)
            .field("registry_id", &self.registry_id)
            .field("scope", &self.scope)
            .field("vtable", &self.vtable)
            .finish_non_exhaustive()
    }
}

enum JournalEntry {
    Mounted {
        node: NodeId,
    },
    PropsChanged {
        node: NodeId,
        checkpoint: Box<dyn Any>,
        old_props: Arc<dyn Any>,
    },
}

impl fmt::Debug for JournalEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Mounted { node } => f.debug_struct("Mounted").field("node", node).finish(),
            Self::PropsChanged { node, .. } => {
                f.debug_struct("PropsChanged").field("node", node).finish()
            }
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct ComponentArena {
    instances: HashMap<NodeId, ComponentInstance>,
    journal: Vec<JournalEntry>,
    effects: Vec<Effect>,
}

impl ComponentArena {
    fn mount(
        &mut self,
        registry_id: crate::slot::RegistryId,
        node: NodeId,
        props: &ComponentProps,
        scope: ScopeId,
        vtable: ComponentVtable,
    ) -> Result<(), ComponentError> {
        if self.instances.contains_key(&node)
            || props.registry_id != registry_id
            || props.vtable.driver_type != vtable.driver_type
        {
            return Err(ComponentError::TypeMismatch);
        }
        let (state, effects) = vtable.mount(props.props_any(), scope)?;
        self.instances.insert(
            node,
            ComponentInstance {
                driver_raw: props.driver_raw,
                registry_id,
                scope,
                vtable,
                props: props.props_arc(),
                state,
            },
        );
        self.effects.extend(effects);
        self.journal.push(JournalEntry::Mounted { node });
        Ok(())
    }

    fn props_changed(
        &mut self,
        node: NodeId,
        old_props: &ComponentProps,
        new_props: &ComponentProps,
        tx: &mut Tx,
    ) -> Result<(), ComponentError> {
        let (checkpoint, previous_props, vtable, scope) = {
            let instance = self
                .instances
                .get(&node)
                .ok_or(ComponentError::TypeMismatch)?;
            if instance.driver_raw != new_props.driver_raw
                || instance.registry_id != new_props.registry_id
                || !instance
                    .vtable
                    .props_equal(old_props.props_any(), instance.props.as_ref())
                || instance.vtable.driver_type != new_props.vtable.driver_type
            {
                return Err(ComponentError::TypeMismatch);
            }
            (
                instance.vtable.checkpoint(instance.state.as_ref())?,
                Arc::clone(&instance.props),
                instance.vtable,
                instance.scope,
            )
        };
        self.journal.push(JournalEntry::PropsChanged {
            node,
            checkpoint,
            old_props: previous_props,
        });
        let instance = self
            .instances
            .get_mut(&node)
            .ok_or(ComponentError::TypeMismatch)?;
        tx.begin_invocation(scope.index());
        let result = vtable.props_changed(
            instance.state.as_mut(),
            old_props.props_any(),
            new_props.props_any(),
            tx,
        );
        if result.is_ok() {
            tx.finish_invocation();
            instance.props = new_props.props_arc();
        }
        result.map(|_| ())
    }

    fn rollback_node(&mut self, node: NodeId) {
        let Some(index) = self.journal.iter().rposition(|entry| match entry {
            JournalEntry::Mounted { node: saved }
            | JournalEntry::PropsChanged { node: saved, .. } => *saved == node,
        }) else {
            return;
        };
        let entry = self.journal.swap_remove(index);
        match entry {
            JournalEntry::Mounted { node } => {
                if let Some(instance) = self.instances.remove(&node) {
                    let _ = instance.vtable.unmount(instance.state, instance.scope);
                }
            }
            JournalEntry::PropsChanged {
                node,
                checkpoint,
                old_props,
            } => {
                if let Some(instance) = self.instances.get_mut(&node) {
                    let _ = instance
                        .vtable
                        .rollback(instance.state.as_mut(), checkpoint);
                    instance.props = old_props;
                }
            }
        }
    }

    fn unmount(&mut self, node: NodeId) {
        if let Some(instance) = self.instances.remove(&node)
            && let Ok(effects) = instance.vtable.unmount(instance.state, instance.scope)
        {
            self.effects.extend(effects);
        }
    }

    fn commit(&mut self) {
        self.journal.clear();
    }

    fn abort(&mut self) {
        self.journal.clear();
        self.effects.clear();
    }

    fn take_effects(&mut self) -> Vec<Effect> {
        core::mem::take(&mut self.effects)
    }
}

impl Registry {
    pub(super) fn committed_domain_snapshots(&self) -> Vec<CommittedDomainSnapshot> {
        self.domains
            .iter()
            .map(|domain| CommittedDomainSnapshot {
                generation: domain.generation,
                msg_type: domain.msg_type,
                snapshot: Arc::clone(&domain.committed_arc),
            })
            .collect()
    }

    /// Returns unique owner scopes with mounted component instances in stable raw-ID order.
    #[must_use]
    pub fn mounted_component_scopes(&self) -> Vec<ScopeId> {
        let mut scopes = self
            .component_arena
            .instances
            .values()
            .map(|instance| instance.scope)
            .collect::<Vec<_>>();
        scopes.sort_unstable_by_key(|scope| scope.raw());
        scopes.dedup();
        scopes
    }
}
