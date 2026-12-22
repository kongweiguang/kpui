// @author kongweiguang

//! Phase-isolated capability tokens (`ReadCtx`, `Tx`, `MountCtx`, `UnmountCtx`) and domain-scoped `SubscriptionKey`.

mod action_payload;

pub use crate::store::StoreState;
pub use crate::subscription::SubscriptionKey;
pub use crate::tx::Tx;
pub use action_payload::{ActionPayload, ComponentError, ReduceError, RegisterError};

use crate::driver::DomainHandle;
use core::cell::RefCell;
use core::num::NonZeroU32;
use kpui_types::{Revision, ScopeId, TopicId};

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

    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        core::mem::take(&mut self.effects)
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

    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        core::mem::take(&mut self.effects)
    }
}
