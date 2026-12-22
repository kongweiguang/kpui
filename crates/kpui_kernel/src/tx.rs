// @author kongweiguang

//! Transaction snapshots, effects, and per-invocation topic invalidation tracking.

use crate::context::{Effect, ReduceError};
use crate::driver::DomainHandle;
use crate::store::StoreState;
use core::any::{Any, TypeId};
use core::num::{NonZeroU32, NonZeroU64};
use kpui_types::TopicId;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub(crate) struct CommittedDomainSnapshot {
    pub(crate) generation: NonZeroU32,
    pub(crate) msg_type: TypeId,
    pub(crate) snapshot: Arc<dyn Any>,
}

#[derive(Clone, Debug, Default)]
struct DomainTopicDelta {
    domain_index: u32,
    mutated: bool,
    has_unannotated_mutation: bool,
    explicit_topics: Vec<TopicId>,
}

const FALLBACK_TOPIC_ALL: [TopicId; 1] = [TopicId::ALL];

/// Transaction token carrying pre-transaction reads and staged commit effects.
#[derive(Debug, Default)]
pub struct Tx {
    registry_id: Option<NonZeroU64>,
    active_domain: u32,
    changed_this_call: bool,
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

    /// Creates a compatibility transaction for a mutable default domain.
    #[must_use]
    pub fn begin_mutable() -> Self {
        Self::begin_for_domain(0)
    }

    /// Starts a single-domain mutable transaction context.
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

    /// Begins one independently annotated reducer or component mutation call.
    pub(crate) fn begin_invocation(&mut self, domain_index: u32) {
        self.enter_domain_mutable(domain_index);
        self.changed_this_call = false;
    }

    /// Makes an unannotated successful invocation sticky for whole-domain invalidation.
    pub(crate) fn finish_invocation(&mut self) {
        if self.changed_this_call {
            return;
        }
        if let Some(entry) = self
            .domain_changes
            .iter_mut()
            .find(|entry| entry.domain_index == self.active_domain)
        {
            entry.has_unannotated_mutation = true;
        }
    }

    pub(crate) fn enter_domain_mutable(&mut self, domain_index: u32) {
        self.active_domain = domain_index;
        self.mutated = true;
        if let Some(entry) = self
            .domain_changes
            .iter_mut()
            .find(|entry| entry.domain_index == domain_index)
        {
            entry.mutated = true;
        } else {
            self.domain_changes.push(DomainTopicDelta {
                domain_index,
                mutated: true,
                has_unannotated_mutation: false,
                explicit_topics: Vec::new(),
            });
        }
    }

    /// Marks the currently active domain as having mutated state.
    #[inline]
    pub fn mark_mutated(&mut self) {
        self.enter_domain_mutable(self.active_domain);
    }

    /// Declares a fine-grained topic changed during the current invocation.
    pub fn changed(&mut self, topic: TopicId) {
        self.changed_this_call = true;
        self.enter_domain_mutable(self.active_domain);
        if !self.explicit_topics.contains(&topic) {
            self.explicit_topics.push(topic);
        }
        if let Some(entry) = self
            .domain_changes
            .iter_mut()
            .find(|entry| entry.domain_index == self.active_domain)
            && !entry.explicit_topics.contains(&topic)
        {
            entry.explicit_topics.push(topic);
        }
    }

    /// Stages an effect to be drained FIFO after the complete transaction commits.
    pub fn effect(&mut self, effect: Effect) {
        self.effects.push(effect);
    }

    /// Compatibility alias for `effect`.
    #[inline]
    pub fn enqueue_effect(&mut self, effect: Effect) {
        self.effect(effect);
    }

    /// Reads a registered domain's immutable snapshot captured before this transaction began.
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
        slot.snapshot
            .downcast_ref::<S>()
            .ok_or(ReduceError::TypeMismatch)
    }

    /// Reports whether this transaction invalidates a subscriber of one domain topic.
    #[must_use]
    pub fn invalidates_subscription(&self, domain_index: u32, sub_topic: TopicId) -> bool {
        let Some(entry) = self
            .domain_changes
            .iter()
            .find(|entry| entry.domain_index == domain_index)
        else {
            return false;
        };
        if !entry.mutated {
            return false;
        }
        if entry.has_unannotated_mutation || entry.explicit_topics.is_empty() {
            return true;
        }
        sub_topic == TopicId::ALL
            || entry.explicit_topics.contains(&TopicId::ALL)
            || entry.explicit_topics.contains(&sub_topic)
    }

    /// Reports whether any explicit fine-grained topic was declared.
    #[inline]
    #[must_use]
    pub fn has_explicit_topics(&self) -> bool {
        !self.explicit_topics.is_empty()
    }

    /// Computes the effective topic slice for a single-domain transaction.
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

    /// Reports whether a domain had at least one unannotated successful invocation.
    #[must_use]
    pub fn has_unannotated_mutation(&self, domain_index: u32) -> bool {
        self.domain_changes
            .iter()
            .find(|entry| entry.domain_index == domain_index)
            .is_some_and(|entry| entry.has_unannotated_mutation)
    }

    /// Returns the transaction's explicit topics for one domain.
    #[must_use]
    pub fn topics_for_domain(&self, domain_index: u32) -> &[TopicId] {
        self.domain_changes
            .iter()
            .find(|entry| entry.domain_index == domain_index)
            .map_or(&[], |entry| entry.explicit_topics.as_slice())
    }

    /// Returns staged effects.
    #[inline]
    #[must_use]
    pub fn effects(&self) -> &[Effect] {
        &self.effects
    }

    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        core::mem::take(&mut self.effects)
    }
}
