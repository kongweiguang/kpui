// @author kongweiguang

//! Kernel `Registry` with unique `registry_id`, independent generational `RouteArena`, and multi-domain checkpoint/rollback transactions.

use crate::context::{
    ActionPayload, CommittedDomainSnapshot, Effect, ReduceError, RegisterError, StoreState, Tx,
};
use crate::driver::{ComponentDriver, ComponentId, DomainHandle, Mailbox, Reducer, Route};
use core::any::{Any, TypeId};
use core::fmt;
use core::marker::PhantomData;
use core::num::{NonZeroU32, NonZeroU64};
use core::sync::atomic::{AtomicU64, Ordering};
use kpui_types::{Revision, RouteId, TopicId, next_generation};
use std::sync::Arc;

static NEXT_REGISTRY_ID: AtomicU64 = AtomicU64::new(1);

fn alloc_registry_id() -> NonZeroU64 {
    let raw = NEXT_REGISTRY_ID.fetch_add(1, Ordering::Relaxed);
    NonZeroU64::new(raw).unwrap_or(NonZeroU64::MIN)
}

trait ErasedDomain: fmt::Debug {
    fn state_any(&self) -> &dyn Any;
    fn take_checkpoint(&self) -> Box<dyn Any>;
    fn take_committed_projection(&self) -> Option<Arc<dyn Any>>;
    fn rollback_boxed(&mut self, checkpoint: Box<dyn Any>);
    fn reduce_boxed(&mut self, msg: Box<dyn Any>, tx: &mut Tx) -> Result<(), ReduceError>;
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

    fn take_committed_projection(&self) -> Option<Arc<dyn Any>> {
        self.state
            .committed_projection()
            .map(|proj| Arc::new(proj) as Arc<dyn Any>)
    }

    fn rollback_boxed(&mut self, checkpoint: Box<dyn Any>) {
        if let Ok(cp) = checkpoint.downcast::<S::Checkpoint>() {
            self.state.rollback(*cp);
        }
    }

    fn reduce_boxed(&mut self, msg: Box<dyn Any>, tx: &mut Tx) -> Result<(), ReduceError> {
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
    committed_arc: Option<Arc<dyn Any>>,
    model: Option<Box<dyn ErasedDomain>>,
}

#[derive(Debug)]
struct ActiveRoute {
    _target_domain: u32,
    _decode_fn: Box<dyn Any>,
}

#[derive(Debug)]
struct RouteSlot {
    generation: u32,
    permanently_retired: bool,
    active: Option<ActiveRoute>,
}

#[derive(Debug)]
struct StagedCommand {
    registry_id: NonZeroU64,
    domain_index: u32,
    domain_generation: NonZeroU32,
    msg: Box<dyn Any>,
}

/// Multi-domain command batch executed atomically by `Registry::execute_transaction`.
#[derive(Debug, Default)]
pub struct TxBatch {
    commands: Vec<StagedCommand>,
}

impl TxBatch {
    /// Creates an empty transaction batch.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            commands: Vec::new(),
        }
    }

    /// Appends a strongly typed reducer message targeting `domain`.
    pub fn push<S: StoreState, M: 'static>(&mut self, domain: DomainHandle<S, M>, msg: M) {
        self.commands.push(StagedCommand {
            registry_id: domain.registry_id,
            domain_index: domain.index,
            domain_generation: domain.generation,
            msg: Box::new(msg),
        });
    }

    /// Returns the number of commands in the batch.
    #[inline]
    #[must_use]
    pub fn len(&self) -> usize {
        self.commands.len()
    }

    /// Reports whether the batch contains no commands.
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
}

/// Change summary and released effects queue from a committed multi-domain transaction (private fields).
#[derive(Debug)]
pub struct TransactionOutcome {
    tx: Tx,
    effects: Vec<Effect>,
}

impl TransactionOutcome {
    /// Returns the FIFO slice of committed effects queued for `Phase::Effects`.
    #[inline]
    #[must_use]
    pub fn effects(&self) -> &[Effect] {
        &self.effects
    }

    /// Reports whether this committed transaction invalidates subscribers of `(domain_index, sub_topic)`.
    #[inline]
    #[must_use]
    pub fn invalidates_subscription(&self, domain_index: u32, sub_topic: TopicId) -> bool {
        self.tx.invalidates_subscription(domain_index, sub_topic)
    }
}

/// Unified kernel registry for domains, independently generational action routes, and `ComponentDriver` types.
#[derive(Debug)]
pub struct Registry {
    registry_id: NonZeroU64,
    domains: Vec<DomainEntry>,
    routes: Vec<RouteSlot>,
    free_route_slots: Vec<u32>,
    live_route_count: usize,
    components: Vec<TypeId>,
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

impl Registry {
    /// Creates an empty registry with a globally unique `registry_id`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            registry_id: alloc_registry_id(),
            domains: Vec::new(),
            routes: Vec::new(),
            free_route_slots: Vec::new(),
            live_route_count: 0,
            components: Vec::new(),
        }
    }

    /// Returns the unique instance identifier of this registry.
    #[inline]
    #[must_use]
    pub const fn id(&self) -> NonZeroU64 {
        self.registry_id
    }

    /// Registers a domain with initial `StoreState` and synchronous `Reducer`.
    pub fn domain<S: StoreState, M: 'static>(
        &mut self,
        initial: S,
        reducer: Reducer<S, M>,
    ) -> Result<DomainHandle<S, M>, RegisterError> {
        let index = u32::try_from(self.domains.len()).map_err(|_| RegisterError::RegistryFull)?;
        let generation = NonZeroU32::MIN;
        let committed_arc = initial
            .committed_projection()
            .map(|proj| Arc::new(proj) as Arc<dyn Any>);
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
        let model = entry.model.as_deref().ok_or(ReduceError::StaleDomain)?;
        model
            .state_any()
            .downcast_ref::<S>()
            .ok_or(ReduceError::TypeMismatch)
    }

    /// Allocates a `Route<P>` with its own route-slot generation for `target` (rejects foreign `Registry` mailboxes).
    pub fn route<P: ActionPayload, M: 'static>(
        &mut self,
        target: Mailbox<M>,
        decode: fn(P) -> M,
    ) -> Result<Route<P>, RegisterError> {
        if target.registry_id != self.registry_id {
            return Err(RegisterError::ForeignRegistry);
        }
        let Some(domain) = self.domains.get(target.domain_index as usize) else {
            return Err(RegisterError::StaleTarget);
        };
        if domain.generation != target.generation || domain.msg_type != TypeId::of::<M>() {
            return Err(RegisterError::StaleTarget);
        }
        let active = ActiveRoute {
            _target_domain: target.domain_index,
            _decode_fn: Box::new(decode),
        };
        let id = if let Some(reuse_idx) = self.free_route_slots.pop() {
            let slot = self
                .routes
                .get_mut(reuse_idx as usize)
                .ok_or(RegisterError::RegistryFull)?;
            let generation = NonZeroU32::new(slot.generation).ok_or(RegisterError::RegistryFull)?;
            slot.active = Some(active);
            RouteId::new(reuse_idx, generation)
        } else {
            let idx = u32::try_from(self.routes.len()).map_err(|_| RegisterError::RegistryFull)?;
            let generation = NonZeroU32::MIN;
            self.routes.push(RouteSlot {
                generation: generation.get(),
                permanently_retired: false,
                active: Some(active),
            });
            RouteId::new(idx, generation)
        };
        self.live_route_count += 1;
        Ok(Route {
            id,
            marker: PhantomData,
        })
    }

    /// Retires a live `RouteId`, bumping its slot generation for reuse; retires permanently at `u32::MAX` to prevent ABA wrap.
    pub fn retire_route(&mut self, route_id: RouteId) -> bool {
        if !self.is_route_alive(route_id) {
            return false;
        }
        let Some(slot) = self.routes.get_mut(route_id.index() as usize) else {
            return false;
        };
        slot.active = None;
        self.live_route_count = self.live_route_count.saturating_sub(1);
        if let Some(next_gen) = next_generation(slot.generation) {
            slot.generation = next_gen;
            self.free_route_slots.push(route_id.index());
        } else {
            slot.permanently_retired = true;
        }
        true
    }

    /// Atomically executes a single domain command (rolls back via checkpoint and discards effects on error).
    pub fn dispatch<S: StoreState, M: 'static>(
        &mut self,
        domain: DomainHandle<S, M>,
        msg: M,
    ) -> Result<TransactionOutcome, ReduceError> {
        let mut batch = TxBatch::new();
        batch.push(domain, msg);
        self.execute_transaction(batch)
    }

    /// Atomically executes a cross-domain transaction:
    /// 1. Exposes consistent pre-transaction committed snapshots to `tx.read_committed`;
    /// 2. Captures `StoreState::checkpoint` the first time each domain is touched;
    /// 3. On any `Err(ReduceError)`, rolls back every mutated domain in reverse order and discards all queued `Effect`s.
    pub fn execute_transaction(
        &mut self,
        batch: TxBatch,
    ) -> Result<TransactionOutcome, ReduceError> {
        for cmd in &batch.commands {
            if cmd.registry_id != self.registry_id {
                return Err(ReduceError::ForeignRegistry);
            }
            let entry = self
                .domains
                .get(cmd.domain_index as usize)
                .ok_or(ReduceError::StaleDomain)?;
            if entry.generation != cmd.domain_generation {
                return Err(ReduceError::StaleDomain);
            }
        }

        let pre_tx_snapshots: Vec<CommittedDomainSnapshot> = self
            .domains
            .iter()
            .map(|d| CommittedDomainSnapshot {
                generation: d.generation,
                msg_type: d.msg_type,
                snapshot: d.committed_arc.clone(),
            })
            .collect();

        let mut tx = Tx::with_committed_snapshots(self.registry_id, pre_tx_snapshots);
        let mut checkpoints: Vec<(usize, Box<dyn Any>)> = Vec::new();

        for cmd in batch.commands {
            let idx = cmd.domain_index as usize;
            if !checkpoints.iter().any(|(saved, _)| *saved == idx) {
                let cp = self.domains[idx]
                    .model
                    .as_deref()
                    .ok_or(ReduceError::StaleDomain)?
                    .take_checkpoint();
                checkpoints.push((idx, cp));
            }

            let mut model = self.domains[idx]
                .model
                .take()
                .ok_or(ReduceError::StaleDomain)?;
            tx.enter_domain_mutable(cmd.domain_index);
            let res = model.reduce_boxed(cmd.msg, &mut tx);
            self.domains[idx].model = Some(model);

            if let Err(err) = res {
                self.rollback_checkpoints(checkpoints);
                return Err(err);
            }
        }

        for &(idx, _) in &checkpoints {
            if let Some(ref mut model) = self.domains[idx].model {
                let _ = model.bump_revision();
                self.domains[idx].committed_arc = model.take_committed_projection();
            }
        }

        let effects = tx.take_effects();
        Ok(TransactionOutcome { tx, effects })
    }

    fn rollback_checkpoints(&mut self, mut checkpoints: Vec<(usize, Box<dyn Any>)>) {
        while let Some((idx, cp)) = checkpoints.pop() {
            if let Some(ref mut model) = self.domains[idx].model {
                model.rollback_boxed(cp);
            }
        }
    }

    /// Registers a `ComponentDriver` (idempotently reusing the slot if already registered).
    pub fn component<D: ComponentDriver>(&mut self) -> Result<ComponentId<D>, RegisterError> {
        let tid = TypeId::of::<D>();
        if let Some(existing) = self.components.iter().position(|t| *t == tid) {
            return Ok(ComponentId {
                raw: existing as u32,
                marker: PhantomData,
            });
        }
        let raw = u32::try_from(self.components.len()).map_err(|_| RegisterError::RegistryFull)?;
        self.components.push(tid);
        Ok(ComponentId {
            raw,
            marker: PhantomData,
        })
    }

    /// Returns the number of registered domains.
    #[inline]
    #[must_use]
    pub fn domain_count(&self) -> usize {
        self.domains.len()
    }

    /// Returns the number of currently live registered routes.
    #[inline]
    #[must_use]
    pub fn route_count(&self) -> usize {
        self.live_route_count
    }

    /// Reports whether the generational `RouteId` is still live in this registry.
    #[inline]
    #[must_use]
    pub fn is_route_alive(&self, route_id: RouteId) -> bool {
        route_id.is_defined()
            && self
                .routes
                .get(route_id.index() as usize)
                .is_some_and(|slot| {
                    !slot.permanently_retired
                        && slot.active.is_some()
                        && slot.generation == route_id.generation()
                })
    }

    /// Returns the number of registered component drivers.
    #[inline]
    #[must_use]
    pub fn component_count(&self) -> usize {
        self.components.len()
    }
}

#[cfg(test)]
mod tests;
