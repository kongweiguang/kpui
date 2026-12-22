// @author kongweiguang

//! Domain-isolated forward and reverse topic edges with reusable dirty-scope scheduling.

use core::num::NonZeroU32;
use kpui_types::{ScopeId, TopicId};
use std::collections::HashMap;

/// Generational identity of a registered domain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DomainId {
    index: u32,
    generation: NonZeroU32,
}

impl DomainId {
    /// Creates a domain identity from its registry slot and generation.
    #[must_use]
    pub const fn new(index: u32, generation: NonZeroU32) -> Self {
        Self { index, generation }
    }

    /// Returns the registry-local slot index.
    #[must_use]
    pub const fn index(self) -> u32 {
        self.index
    }

    /// Returns the slot generation.
    #[must_use]
    pub const fn generation(self) -> NonZeroU32 {
        self.generation
    }
}

/// Fine-grained topic subscription key including its owning domain generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SubscriptionKey {
    pub domain_index: u32,
    pub domain_generation: NonZeroU32,
    pub topic: TopicId,
}

impl SubscriptionKey {
    /// Constructs a subscription key scoped to one domain generation.
    #[must_use]
    pub const fn new(domain_index: u32, domain_generation: NonZeroU32, topic: TopicId) -> Self {
        Self {
            domain_index,
            domain_generation,
            topic,
        }
    }

    /// Returns the domain identity used to partition forward indexes.
    #[must_use]
    pub const fn domain(self) -> DomainId {
        DomainId::new(self.domain_index, self.domain_generation)
    }
}

#[derive(Clone, Copy, Debug)]
struct ForwardEdge {
    scope: ScopeId,
    reverse_index: usize,
}

#[derive(Clone, Copy, Debug)]
struct ReverseEdge {
    key: SubscriptionKey,
    forward_index: usize,
}

/// Reverse-indexed subscription storage with a preallocated, deduplicated dirty queue.
#[derive(Debug)]
pub struct SubscriptionGraph {
    forward: HashMap<SubscriptionKey, Vec<ForwardEdge>>,
    reverse: HashMap<ScopeId, Vec<ReverseEdge>>,
    domain_keys: HashMap<DomainId, Vec<SubscriptionKey>>,
    dirty_scopes: Vec<ScopeId>,
    dirty_stamps: HashMap<ScopeId, u64>,
    domain_scratch: Vec<SubscriptionKey>,
    scope_scratch: Vec<ScopeId>,
    epoch: u64,
}

impl Default for SubscriptionGraph {
    fn default() -> Self {
        Self {
            forward: HashMap::new(),
            reverse: HashMap::new(),
            domain_keys: HashMap::new(),
            dirty_scopes: Vec::new(),
            dirty_stamps: HashMap::new(),
            domain_scratch: Vec::new(),
            scope_scratch: Vec::new(),
            epoch: 1,
        }
    }
}

impl SubscriptionGraph {
    /// Reserves the common steady-state scope and edge capacity up front.
    #[must_use]
    pub fn with_capacity(scope_capacity: usize, edge_capacity: usize) -> Self {
        Self {
            forward: HashMap::with_capacity(edge_capacity),
            reverse: HashMap::with_capacity(scope_capacity),
            domain_keys: HashMap::with_capacity(edge_capacity),
            dirty_scopes: Vec::with_capacity(scope_capacity),
            dirty_stamps: HashMap::with_capacity(scope_capacity),
            domain_scratch: Vec::with_capacity(edge_capacity),
            scope_scratch: Vec::with_capacity(scope_capacity),
            epoch: 1,
        }
    }

    /// Adds one deduplicated `(domain, topic) -> scope` edge.
    pub fn subscribe(&mut self, scope: ScopeId, key: SubscriptionKey) -> bool {
        if self
            .reverse
            .get(&scope)
            .is_some_and(|edges| edges.iter().any(|edge| edge.key == key))
        {
            return false;
        }

        let reverse_index = self.reverse.entry(scope).or_default().len();
        let forward_edges = self.forward.entry(key).or_default();
        let forward_index = forward_edges.len();
        forward_edges.push(ForwardEdge {
            scope,
            reverse_index,
        });
        self.reverse
            .entry(scope)
            .or_default()
            .push(ReverseEdge { key, forward_index });
        self.dirty_stamps.entry(scope).or_insert(0);
        let keys = self.domain_keys.entry(key.domain()).or_default();
        if !keys.contains(&key) {
            keys.push(key);
        }
        true
    }

    /// Atomically replaces every subscription edge owned by `scope`.
    pub fn replace_scope(&mut self, scope: ScopeId, keys: &[SubscriptionKey]) {
        self.unsubscribe_scope(scope);
        for key in keys.iter().copied() {
            self.subscribe(scope, key);
        }
    }

    /// Removes all edges for a scope by visiting only its reverse adjacency list.
    pub fn unsubscribe_scope(&mut self, scope: ScopeId) -> usize {
        let Some(edges) = self.reverse.remove(&scope) else {
            return 0;
        };
        let count = edges.len();
        for edge in edges {
            self.remove_forward_edge(scope, edge);
        }
        count
    }

    /// Marks subscribers of one exact domain topic and the domain-wide topic.
    pub fn mark_topic(&mut self, domain: DomainId, topic: TopicId) {
        self.mark_key(SubscriptionKey::new(
            domain.index(),
            domain.generation(),
            topic,
        ));
        if topic != TopicId::ALL {
            self.mark_key(SubscriptionKey::new(
                domain.index(),
                domain.generation(),
                TopicId::ALL,
            ));
        }
    }

    /// Marks every narrow and domain-wide subscriber after an unannotated mutation.
    pub fn mark_domain(&mut self, domain: DomainId) {
        self.domain_scratch.clear();
        if let Some(keys) = self.domain_keys.get(&domain) {
            self.domain_scratch.extend_from_slice(keys);
        }
        for index in 0..self.domain_scratch.len() {
            self.mark_key(self.domain_scratch[index]);
        }
    }

    /// Applies transaction topics, promoting any unannotated invocation to whole-domain invalidation.
    pub fn mark_changes(&mut self, domain: DomainId, topics: &[TopicId], unannotated: bool) {
        if unannotated || topics.is_empty() || topics.contains(&TopicId::ALL) {
            self.mark_domain(domain);
            return;
        }
        for topic in topics.iter().copied() {
            self.mark_topic(domain, topic);
        }
    }

    /// Marks a scope once in the current epoch without growing pre-reserved storage.
    pub fn mark_scope_dirty(&mut self, scope: ScopeId) {
        let stamp = self.dirty_stamps.entry(scope).or_insert(0);
        if *stamp == self.epoch {
            return;
        }
        *stamp = self.epoch;
        self.dirty_scopes.push(scope);
    }

    /// Returns scopes marked during the current epoch.
    #[must_use]
    pub fn dirty_scopes(&self) -> &[ScopeId] {
        &self.dirty_scopes
    }

    /// Starts the next dirty epoch while preserving all backing capacities.
    pub fn clear_dirty(&mut self) {
        self.dirty_scopes.clear();
        if let Some(next) = self.epoch.checked_add(1) {
            self.epoch = next;
        } else {
            self.epoch = 1;
            for stamp in self.dirty_stamps.values_mut() {
                *stamp = 0;
            }
        }
    }

    /// Returns the number of subscription edges owned by one scope.
    #[must_use]
    pub fn scope_subscription_count(&self, scope: ScopeId) -> usize {
        self.reverse.get(&scope).map_or(0, Vec::len)
    }

    /// Iterates the exact registered topic keys for one scope without allocating.
    pub(crate) fn scope_subscriptions(
        &self,
        scope: ScopeId,
    ) -> impl Iterator<Item = SubscriptionKey> + '_ {
        self.reverse
            .get(&scope)
            .into_iter()
            .flat_map(|edges| edges.iter().map(|edge| edge.key))
    }

    /// Returns the number of scopes subscribed to a domain topic.
    #[must_use]
    pub fn subscriber_count(&self, key: SubscriptionKey) -> usize {
        self.forward.get(&key).map_or(0, Vec::len)
    }

    /// Reports whether every forward and reverse backlink currently agrees.
    #[must_use]
    pub fn backlinks_are_valid(&self) -> bool {
        self.forward.iter().all(|(key, edges)| {
            edges.iter().enumerate().all(|(index, edge)| {
                self.reverse
                    .get(&edge.scope)
                    .and_then(|reverse| reverse.get(edge.reverse_index))
                    .is_some_and(|back| back.key == *key && back.forward_index == index)
            })
        }) && self.reverse.iter().all(|(scope, edges)| {
            edges.iter().enumerate().all(|(index, edge)| {
                self.forward
                    .get(&edge.key)
                    .and_then(|forward| forward.get(edge.forward_index))
                    .is_some_and(|back| back.scope == *scope && back.reverse_index == index)
            })
        })
    }

    fn mark_key(&mut self, key: SubscriptionKey) {
        self.scope_scratch.clear();
        if let Some(edges) = self.forward.get(&key) {
            self.scope_scratch
                .extend(edges.iter().map(|edge| edge.scope));
        }
        for index in 0..self.scope_scratch.len() {
            self.mark_scope_dirty(self.scope_scratch[index]);
        }
    }

    fn remove_forward_edge(&mut self, scope: ScopeId, edge: ReverseEdge) {
        let (moved, became_empty) = {
            let Some(forward) = self.forward.get_mut(&edge.key) else {
                return;
            };
            if edge.forward_index >= forward.len() || forward[edge.forward_index].scope != scope {
                return;
            }
            forward.swap_remove(edge.forward_index);
            (forward.get(edge.forward_index).copied(), forward.is_empty())
        };

        if let Some(moved) = moved
            && let Some(reverse) = self.reverse.get_mut(&moved.scope)
            && let Some(backlink) = reverse.get_mut(moved.reverse_index)
        {
            backlink.forward_index = edge.forward_index;
        }
        if became_empty {
            self.forward.remove(&edge.key);
            let domain = edge.key.domain();
            let remove_domain = if let Some(keys) = self.domain_keys.get_mut(&domain) {
                if let Some(index) = keys.iter().position(|key| *key == edge.key) {
                    keys.swap_remove(index);
                }
                keys.is_empty()
            } else {
                false
            };
            if remove_domain {
                self.domain_keys.remove(&domain);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(index: u32) -> ScopeId {
        ScopeId::new(index, NonZeroU32::MIN)
    }

    fn key(domain: u32, topic: u32) -> SubscriptionKey {
        SubscriptionKey::new(domain, NonZeroU32::MIN, TopicId(topic))
    }

    #[test]
    fn topic_ids_are_isolated_by_domain_generation() {
        let mut graph = SubscriptionGraph::with_capacity(8, 8);
        let first = scope(1);
        let second = scope(2);
        graph.subscribe(first, key(0, 7));
        graph.subscribe(second, key(1, 7));
        graph.mark_topic(key(0, 7).domain(), TopicId(7));
        assert_eq!(graph.dirty_scopes(), &[first]);
    }

    #[test]
    fn unmount_is_degree_bounded_and_swap_remove_repairs_both_backlinks() {
        let mut graph = SubscriptionGraph::with_capacity(8, 8);
        let domain_a = key(0, 1);
        let domain_b = key(0, 2);
        let first = scope(1);
        let middle = scope(2);
        let last = scope(3);
        graph.subscribe(first, domain_a);
        graph.subscribe(middle, domain_a);
        graph.subscribe(last, domain_a);
        graph.subscribe(middle, domain_b);
        assert_eq!(graph.unsubscribe_scope(middle), 2);
        assert_eq!(graph.subscriber_count(domain_a), 2);
        assert_eq!(graph.scope_subscription_count(first), 1);
        assert_eq!(graph.scope_subscription_count(last), 1);
        assert!(graph.backlinks_are_valid());
    }

    #[test]
    fn one_thousand_preallocated_scopes_mark_without_capacity_growth() {
        let mut graph = SubscriptionGraph::with_capacity(1_000, 1_000);
        let topic = key(0, 7);
        for index in 0..1_000 {
            graph.subscribe(scope(index), topic);
        }
        graph.clear_dirty();
        let queue_capacity = graph.dirty_scopes.capacity();
        let stamp_capacity = graph.dirty_stamps.capacity();
        for _ in 0..2 {
            graph.mark_topic(topic.domain(), topic.topic);
        }
        assert_eq!(graph.dirty_scopes.len(), 1_000);
        assert_eq!(graph.dirty_scopes.capacity(), queue_capacity);
        assert_eq!(graph.dirty_stamps.capacity(), stamp_capacity);
    }
}
