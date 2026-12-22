// @author kongweiguang

//! Phase-isolated capability tokens (`ReadCtx`, `Tx`, `MountCtx`, `UnmountCtx`) and domain-scoped `SubscriptionKey`.

mod action_payload;

pub use action_payload::{ActionPayload, ComponentError, ReduceError, RegisterError, StoreState};

use crate::driver::DomainHandle;
use core::any::{Any, TypeId};
use core::cell::RefCell;
use core::num::{NonZeroU32, NonZeroU64};
use kpui_types::{Revision, ScopeId, TopicId};
use std::sync::Arc;

/// Pure-data side-effect descriptor executed asynchronously or by the platform layer in `Phase::Effects` after commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Effect {
    tag: u32,
    payload: u64,
}

impl Effect {
    /// Constructs an effect descriptor with subsystem `tag` and 64-bit `payload`.
    #[inline]
    #[must_use]
    pub const fn new(tag: u32, payload: u64) -> Self {
        Self { tag, payload }
    }

    /// Returns the effect category tag.
    #[inline]
    #[must_use]
    pub const fn tag(self) -> u32 {
        self.tag
    }

    /// Returns the effect argument payload.
    #[inline]
    #[must_use]
    pub const fn payload(self) -> u64 {
        self.payload
    }
}

/// Composite fine-grained topic subscription key bound to a domain identity (fixes `P0-03` cross-store `TopicId` collision).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SubscriptionKey {
    pub domain_index: u32,
    pub domain_generation: NonZeroU32,
    pub topic: TopicId,
}

impl SubscriptionKey {
    /// Constructs a subscription key scoped to a specific domain index and generation.
    #[inline]
    #[must_use]
    pub const fn new(domain_index: u32, domain_generation: NonZeroU32, topic: TopicId) -> Self {
        Self {
            domain_index,
            domain_generation,
            topic,
        }
    }
}

/// Read-only capability token for `Phase::Emit` to read committed snapshots and record domain-scoped topic subscriptions.
#[derive(Debug)]
pub struct ReadCtx {
    scope: ScopeId,
    revision: Revision,
    subscriptions: RefCell<Vec<SubscriptionKey>>,
}

impl ReadCtx {
    /// Creates a read-only emit context for the given `ScopeId` and committed revision.
    #[must_use]
    pub const fn new(scope: ScopeId, revision: Revision) -> Self {
        Self {
            scope,
            revision,
            subscriptions: RefCell::new(Vec::new()),
        }
    }

    /// Returns the handle of the scope currently being emitted.
    #[inline]
    #[must_use]
    pub const fn scope(&self) -> ScopeId {
        self.scope
    }

    /// Returns the consistent snapshot revision visible to the current frame.
    #[inline]
    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.revision
    }

    /// Records a deduplicated subscription edge to a fine-grained `topic` on `domain`.
    pub fn record_domain_topic<S: StoreState, M: 'static>(
        &self,
        domain: DomainHandle<S, M>,
        topic: TopicId,
    ) {
        self.record_subscription(SubscriptionKey::new(
            domain.index(),
            domain.generation(),
            topic,
        ));
    }

    /// Records a complete domain-scoped `SubscriptionKey`.
    pub fn record_subscription(&self, key: SubscriptionKey) {
        let mut subs = self.subscriptions.borrow_mut();
        if !subs.contains(&key) {
            subs.push(key);
        }
    }

    /// Records a topic subscription against default domain `0` (generation `1`) for single-domain compatibility.
    pub fn record_topic(&self, topic: TopicId) {
        self.record_subscription(SubscriptionKey::new(0, NonZeroU32::MIN, topic));
    }

    /// Consumes and returns all deduplicated domain-scoped subscription keys recorded during emit.
    #[must_use]
    pub fn take_subscriptions(self) -> Vec<SubscriptionKey> {
        self.subscriptions.into_inner()
    }

    /// Consumes and returns all topics recorded during emit.
    #[must_use]
    pub fn take_recorded_topics(self) -> Vec<TopicId> {
        self.subscriptions
            .into_inner()
            .into_iter()
            .map(|s| s.topic)
            .collect()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct CommittedDomainSnapshot {
    pub(crate) generation: NonZeroU32,
    pub(crate) msg_type: TypeId,
    pub(crate) snapshot: Option<Arc<dyn Any>>,
}

#[derive(Clone, Debug, Default)]
struct DomainTopicDelta {
    domain_index: u32,
    mutated: bool,
    explicit_topics: Vec<TopicId>,
}

const FALLBACK_TOPIC_ALL: [TopicId; 1] = [TopicId::ALL];

/// Transaction mutation, effect staging, and pre-transaction committed snapshot query token exclusive to `Phase::Reduce`.
#[derive(Debug, Default)]
pub struct Tx {
    registry_id: Option<NonZeroU64>,
    active_domain: u32,
    domain_changes: Vec<DomainTopicDelta>,
    explicit_topics: Vec<TopicId>,
    effects: Vec<Effect>,
    mutated: bool,
    committed_domains: Vec<CommittedDomainSnapshot>,
}

impl Tx {
    /// Creates an empty transaction context.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a mutable transaction context for default domain `0` (conservatively invalidates all domain subscribers unless narrow topics are declared).
    #[must_use]
    pub fn begin_mutable() -> Self {
        Self::begin_for_domain(0)
    }

    /// Starts a single-domain mutable transaction context for `domain_index`.
    #[must_use]
    pub fn begin_for_domain(domain_index: u32) -> Self {
        let mut tx = Self {
            active_domain: domain_index,
            mutated: true,
            ..Self::default()
        };
        tx.enter_domain_mutable(domain_index);
        tx
    }

    pub(crate) fn with_committed_snapshots(
        registry_id: NonZeroU64,
        committed_domains: Vec<CommittedDomainSnapshot>,
    ) -> Self {
        Self {
            registry_id: Some(registry_id),
            committed_domains,
            ..Self::default()
        }
    }

    pub(crate) fn enter_domain_mutable(&mut self, domain_index: u32) {
        self.active_domain = domain_index;
        self.mutated = true;
        if let Some(entry) = self
            .domain_changes
            .iter_mut()
            .find(|d| d.domain_index == domain_index)
        {
            entry.mutated = true;
        } else {
            self.domain_changes.push(DomainTopicDelta {
                domain_index,
                mutated: true,
                explicit_topics: Vec::new(),
            });
        }
    }

    /// Marks the currently active domain as having mutated state.
    #[inline]
    pub fn mark_mutated(&mut self) {
        self.enter_domain_mutable(self.active_domain);
    }

    /// Declares a fine-grained topic changed on the active domain, narrowing invalidation from full fallback to subscribers of `topic` or `TopicId::ALL`.
    pub fn changed(&mut self, topic: TopicId) {
        self.enter_domain_mutable(self.active_domain);
        if !self.explicit_topics.contains(&topic) {
            self.explicit_topics.push(topic);
        }
        if let Some(entry) = self
            .domain_changes
            .iter_mut()
            .find(|d| d.domain_index == self.active_domain)
            && !entry.explicit_topics.contains(&topic)
        {
            entry.explicit_topics.push(topic);
        }
    }

    /// Stages an effect to be drained FIFO in `Phase::Effects` after the whole transaction commits.
    pub fn effect(&mut self, effect: Effect) {
        self.effects.push(effect);
    }

    /// Compatibility alias for `effect`.
    #[inline]
    pub fn enqueue_effect(&mut self, effect: Effect) {
        self.effect(effect);
    }

    /// Reads a registered domain's consistent committed snapshot captured **before this transaction began** during `Phase::Reduce` (fixes `A07 / P0-01`).
    pub fn read_committed<S: StoreState, M: 'static>(
        &self,
        domain: DomainHandle<S, M>,
    ) -> Result<&S, ReduceError> {
        if self.registry_id != Some(domain.registry_id()) {
            return Err(ReduceError::ForeignRegistry);
        }
        let slot = self
            .committed_domains
            .get(domain.index() as usize)
            .ok_or(ReduceError::StaleDomain)?;
        if slot.generation != domain.generation() || slot.msg_type != TypeId::of::<M>() {
            return Err(ReduceError::StaleDomain);
        }
        let raw = slot
            .snapshot
            .as_deref()
            .ok_or(ReduceError::UnprojectedMutation)?;
        raw.downcast_ref::<S>().ok_or(ReduceError::TypeMismatch)
    }

    /// Reports whether this transaction should dirty a scope subscribed to `(domain_index, sub_topic)` (fixes `P0-03`).
    #[must_use]
    pub fn invalidates_subscription(&self, domain_index: u32, sub_topic: TopicId) -> bool {
        let Some(entry) = self
            .domain_changes
            .iter()
            .find(|d| d.domain_index == domain_index)
        else {
            return false;
        };
        if !entry.mutated {
            return false;
        }
        if entry.explicit_topics.is_empty() {
            return true;
        }
        sub_topic == TopicId::ALL
            || entry.explicit_topics.contains(&TopicId::ALL)
            || entry.explicit_topics.contains(&sub_topic)
    }

    /// Reports whether the caller declared any explicit fine-grained change topics.
    #[inline]
    #[must_use]
    pub fn has_explicit_topics(&self) -> bool {
        !self.explicit_topics.is_empty()
    }

    /// Computes the effective topic slice to broadcast for a single-domain transaction.
    #[must_use]
    pub fn effective_topics(&self) -> &[TopicId] {
        if !self.explicit_topics.is_empty() {
            &self.explicit_topics
        } else if self.mutated {
            &FALLBACK_TOPIC_ALL
        } else {
            &[]
        }
    }

    /// Returns the slice of staged effects.
    #[inline]
    #[must_use]
    pub fn effects(&self) -> &[Effect] {
        &self.effects
    }

    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        core::mem::take(&mut self.effects)
    }
}

/// Context token exclusive to component mount phase.
#[derive(Debug)]
pub struct MountCtx {
    scope: ScopeId,
    effects: Vec<Effect>,
}

impl MountCtx {
    /// Creates a mount context for a newly allocated `ScopeId`.
    #[must_use]
    pub const fn new(scope: ScopeId) -> Self {
        Self {
            scope,
            effects: Vec::new(),
        }
    }

    /// Returns the persistent `ScopeId` of the mounted component.
    #[inline]
    #[must_use]
    pub const fn scope(&self) -> ScopeId {
        self.scope
    }

    /// Queues an initialization effect to run after the component mounts successfully.
    pub fn enqueue_effect(&mut self, effect: Effect) {
        self.effects.push(effect);
    }

    /// Returns the staged initialization effects.
    #[inline]
    #[must_use]
    pub fn effects(&self) -> &[Effect] {
        &self.effects
    }
}

/// Context token exclusive to component unmount phase for queuing native resource cleanup effects.
#[derive(Debug)]
pub struct UnmountCtx {
    scope: ScopeId,
    effects: Vec<Effect>,
}

impl UnmountCtx {
    /// Creates an unmount context for a `ScopeId` about to be destroyed.
    #[must_use]
    pub const fn new(scope: ScopeId) -> Self {
        Self {
            scope,
            effects: Vec::new(),
        }
    }

    /// Returns the `ScopeId` of the unmounted component.
    #[inline]
    #[must_use]
    pub const fn scope(&self) -> ScopeId {
        self.scope
    }

    /// Queues a resource-release or external-connection-close effect.
    pub fn enqueue_effect(&mut self, effect: Effect) {
        self.effects.push(effect);
    }

    /// Returns the staged cleanup effects.
    #[inline]
    #[must_use]
    pub fn effects(&self) -> &[Effect] {
        &self.effects
    }
}
