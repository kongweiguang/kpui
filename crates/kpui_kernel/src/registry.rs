// @author kongweiguang

//! Registry-owned domains, routes, component drivers, and subscription indexes.

mod components;
mod transaction;

pub use components::ComponentCommit;
pub use transaction::{TransactionOutcome, TxBatch};

use crate::context::ReduceError;
use crate::driver::{
    ComponentDriver, ComponentId, ComponentVtable, DomainHandle, Mailbox, Reducer, Route,
};
use crate::route::{RouteArena, SignalArena};
use crate::store::StoreState;
use crate::subscription::{SubscriptionGraph, SubscriptionKey};
use core::any::{Any, TypeId};
use core::fmt;
use core::marker::PhantomData;
use core::num::{NonZeroU32, NonZeroU64};
use core::sync::atomic::{AtomicU64, Ordering};
use kpui_types::{Revision, RouteId, SignalId};
use std::sync::Arc;

static NEXT_REGISTRY_ID: AtomicU64 = AtomicU64::new(1);

fn alloc_registry_id() -> NonZeroU64 {
    let value = NEXT_REGISTRY_ID
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
            current.checked_add(1)
        })
        .unwrap_or(u64::MAX);
    NonZeroU64::new(value).unwrap_or(NonZeroU64::MAX)
}

trait ErasedDomain: fmt::Debug {
    fn state_any(&self) -> &dyn Any;
    fn take_checkpoint(&self) -> Box<dyn Any>;
    fn committed_snapshot(&self) -> Arc<dyn Any>;
    fn rollback_boxed(&mut self, checkpoint: Box<dyn Any>);
    fn reduce_boxed(
        &mut self,
        msg: Box<dyn Any>,
        tx: &mut crate::tx::Tx,
    ) -> Result<(), ReduceError>;
    fn bump_revision(&mut self) -> Revision;
}

struct DomainModel<S: StoreState, M: 'static> {
    state: S,
    reducer: Reducer<S, M>,
    revision: Revision,
}

impl<S: StoreState, M: 'static> fmt::Debug for DomainModel<S, M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DomainModel")
            .field("revision", &self.revision)
            .finish()
    }
}

impl<S: StoreState, M: 'static> ErasedDomain for DomainModel<S, M> {
    fn state_any(&self) -> &dyn Any {
        &self.state
    }

    fn take_checkpoint(&self) -> Box<dyn Any> {
        Box::new(self.state.checkpoint())
    }

    fn committed_snapshot(&self) -> Arc<dyn Any> {
        let checkpoint = self.state.checkpoint();
        Arc::new(S::reconstruct(&checkpoint))
    }

    fn rollback_boxed(&mut self, checkpoint: Box<dyn Any>) {
        if let Ok(checkpoint) = checkpoint.downcast::<S::Checkpoint>() {
            self.state.rollback(*checkpoint);
        }
    }

    fn reduce_boxed(
        &mut self,
        msg: Box<dyn Any>,
        tx: &mut crate::tx::Tx,
    ) -> Result<(), ReduceError> {
        let typed_msg = msg.downcast::<M>().map_err(|_| ReduceError::TypeMismatch)?;
        (self.reducer)(&mut self.state, *typed_msg, tx)
    }

    fn bump_revision(&mut self) -> Revision {
        self.revision = self.revision.next();
        self.revision
    }
}

#[derive(Debug)]
struct DomainEntry {
    generation: NonZeroU32,
    msg_type: TypeId,
    committed_arc: Arc<dyn Any>,
    model: Option<Box<dyn ErasedDomain>>,
}

#[derive(Debug)]
struct ActiveRoute {
    _target_domain: u32,
    _decode_fn: Box<dyn Any>,
}

/// Unified owner for domain state, independent routes, component drivers, and subscriptions.
#[derive(Debug)]
pub struct Registry {
    registry_id: NonZeroU64,
    domains: Vec<DomainEntry>,
    routes: RouteArena<ActiveRoute>,
    signals: SignalArena,
    components: Vec<ComponentVtable>,
    component_arena: components::ComponentArena,
    subscriptions: SubscriptionGraph,
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

impl Registry {
    /// Creates an empty registry with a saturating process-wide identity allocator.
    #[must_use]
    pub fn new() -> Self {
        Self {
            registry_id: alloc_registry_id(),
            domains: Vec::new(),
            routes: RouteArena::default(),
            signals: SignalArena::default(),
            components: Vec::new(),
            component_arena: components::ComponentArena::default(),
            subscriptions: SubscriptionGraph::default(),
        }
    }

    /// Returns the unique instance identifier of this registry.
    #[must_use]
    pub const fn id(&self) -> NonZeroU64 {
        self.registry_id
    }

    /// Returns the registry identity used by routes, components, and scope writers.
    #[must_use]
    pub const fn registry_id(&self) -> NonZeroU64 {
        self.registry_id
    }

    /// Registers a domain and its synchronous reducer.
    pub fn domain<S: StoreState, M: 'static>(
        &mut self,
        initial: S,
        reducer: Reducer<S, M>,
    ) -> Result<DomainHandle<S, M>, crate::context::RegisterError> {
        let index = u32::try_from(self.domains.len())
            .map_err(|_| crate::context::RegisterError::RegistryFull)?;
        let generation = NonZeroU32::MIN;
        let checkpoint = initial.checkpoint();
        let committed_arc = Arc::new(S::reconstruct(&checkpoint)) as Arc<dyn Any>;
        let model = DomainModel {
            state: initial,
            reducer,
            revision: Revision::INITIAL,
        };
        self.domains.push(DomainEntry {
            generation,
            msg_type: TypeId::of::<M>(),
            committed_arc,
            model: Some(Box::new(model)),
        });
        Ok(DomainHandle {
            registry_id: self.registry_id,
            index,
            generation,
            marker: PhantomData,
        })
    }

    /// Returns a reference to a domain's currently committed state.
    pub fn read_domain<S: StoreState, M: 'static>(
        &self,
        domain: DomainHandle<S, M>,
    ) -> Result<&S, ReduceError> {
        if domain.registry_id != self.registry_id {
            return Err(ReduceError::ForeignRegistry);
        }
        let entry = self
            .domains
            .get(domain.index as usize)
            .ok_or(ReduceError::StaleDomain)?;
        if entry.generation != domain.generation || entry.msg_type != TypeId::of::<M>() {
            return Err(ReduceError::StaleDomain);
        }
        entry
            .model
            .as_deref()
            .ok_or(ReduceError::StaleDomain)?
            .state_any()
            .downcast_ref::<S>()
            .ok_or(ReduceError::TypeMismatch)
    }

    /// Allocates a route with independent slot generation and validates mailbox ownership.
    pub fn route<P: crate::context::ActionPayload, M: 'static>(
        &mut self,
        target: Mailbox<M>,
        decode: fn(P) -> M,
    ) -> Result<Route<P>, crate::context::RegisterError> {
        if target.registry_id != self.registry_id {
            return Err(crate::context::RegisterError::ForeignRegistry);
        }
        let Some(domain) = self.domains.get(target.domain_index as usize) else {
            return Err(crate::context::RegisterError::StaleTarget);
        };
        if domain.generation != target.generation || domain.msg_type != TypeId::of::<M>() {
            return Err(crate::context::RegisterError::StaleTarget);
        }
        let active = ActiveRoute {
            _target_domain: target.domain_index,
            _decode_fn: Box::new(decode),
        };
        let id = self
            .routes
            .insert(active)
            .map_err(|_| crate::context::RegisterError::RegistryFull)?;
        Ok(Route {
            id,
            registry_id: self.registry_id,
            marker: PhantomData,
        })
    }

    /// Retires an owned route token and rejects tokens from other registries.
    pub fn retire_route<P: crate::context::ActionPayload>(
        &mut self,
        route: Route<P>,
    ) -> Result<(), crate::context::RegisterError> {
        if route.registry_id != self.registry_id {
            return Err(crate::context::RegisterError::ForeignRegistry);
        }
        self.routes
            .retire(route.id)
            .map(|_| ())
            .ok_or(crate::context::RegisterError::StaleTarget)
    }

    /// Allocates an independently generational presentation signal.
    pub fn signal(&mut self) -> Result<SignalId, crate::context::RegisterError> {
        self.signals
            .insert()
            .map_err(|_| crate::context::RegisterError::RegistryFull)
    }

    /// Retires a presentation signal if its exact generation is live.
    pub fn retire_signal(&mut self, signal: SignalId) -> bool {
        self.signals.retire(signal)
    }

    /// Registers or reuses one typed component driver slot.
    pub fn component<D: ComponentDriver>(
        &mut self,
    ) -> Result<ComponentId<D>, crate::context::RegisterError> {
        let vtable = ComponentVtable::for_driver::<D>();
        if let Some(existing) = self
            .components
            .iter()
            .position(|entry| entry.driver_type == vtable.driver_type)
        {
            return Ok(ComponentId {
                raw: existing as u32,
                registry_id: self.registry_id,
                marker: PhantomData,
            });
        }
        let raw = u32::try_from(self.components.len())
            .map_err(|_| crate::context::RegisterError::RegistryFull)?;
        self.components.push(vtable);
        Ok(ComponentId {
            raw,
            registry_id: self.registry_id,
            marker: PhantomData,
        })
    }

    /// Returns the number of registered domains.
    #[must_use]
    pub fn domain_count(&self) -> usize {
        self.domains.len()
    }

    /// Returns the number of live action routes.
    #[must_use]
    pub fn route_count(&self) -> usize {
        self.routes.len()
    }

    /// Reports whether an exact route generation is live.
    #[must_use]
    pub fn is_route_alive(&self, route: RouteId) -> bool {
        self.routes.is_alive(route)
    }

    /// Reports whether an exact signal generation is live.
    #[must_use]
    pub fn is_signal_alive(&self, signal: SignalId) -> bool {
        self.signals.is_alive(signal)
    }

    /// Returns the number of registered component drivers.
    #[must_use]
    pub fn component_count(&self) -> usize {
        self.components.len()
    }

    /// Replaces one scope's topic edges from the latest successful emit.
    pub fn replace_scope_subscriptions(
        &mut self,
        scope: kpui_types::ScopeId,
        keys: &[SubscriptionKey],
    ) {
        self.subscriptions.replace_scope(scope, keys);
    }

    /// Iterates the registered topic subscriptions for one scope without allocating.
    pub fn scope_subscriptions(
        &self,
        scope: kpui_types::ScopeId,
    ) -> impl Iterator<Item = SubscriptionKey> + '_ {
        self.subscriptions.scope_subscriptions(scope)
    }

    /// Removes every reverse-indexed topic edge for a scope.
    pub fn unsubscribe_scope(&mut self, scope: kpui_types::ScopeId) -> usize {
        self.subscriptions.unsubscribe_scope(scope)
    }

    /// Returns scopes dirtied by the last transaction's changed topics.
    #[must_use]
    pub fn dirty_scopes(&self) -> &[kpui_types::ScopeId] {
        self.subscriptions.dirty_scopes()
    }

    /// Clears the dirty-scope queue and advances its deduplication epoch.
    pub fn clear_dirty_scopes(&mut self) {
        self.subscriptions.clear_dirty();
    }
}

#[cfg(test)]
mod tests;
