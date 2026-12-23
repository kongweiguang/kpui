// @author kongweiguang

//! Cross-scope logical commit rollback checks for bounded journal transactions.

use crate::context::{Effect, ReduceError, Tx};
use crate::driver::{DomainHandle, Reducer};
use crate::payload::{EmitError, ScopePayloadBank};
use crate::reconcile::{Kernel, ReconcileError, SlotWriter, StagedChunk};
use crate::registry::{Registry, TxBatch};
use crate::store::ValueState;
use crate::subscription::SubscriptionKey;
use kpui_types::{NodeKey, SourceSite, StyleId, TopicId};

const TOPIC: TopicId = TopicId(41);

/// Mutates domain state and stages both a topic invalidation and an external effect.
fn reduce_counter(state: &mut ValueState<u32>, _: (), tx: &mut Tx) -> Result<(), ReduceError> {
    state.0 += 1;
    tx.changed(TOPIC);
    tx.effect(Effect::new(8, 99));
    Ok(())
}

/// Emits one reusable committed text slot under the registry's ownership.
fn text_candidate(registry_id: core::num::NonZeroU64, text: &str) -> StagedChunk {
    let mut writer = SlotWriter::for_registry(registry_id);
    writer.text(NodeKey::from_str("stable/text"), text);
    writer.finish().expect("valid text candidate")
}

/// Constructs a duplicate-key candidate that reaches kernel validation with KUI001 data intact.
fn duplicate_candidate() -> StagedChunk {
    let key = NodeKey::from_str("duplicate/key");
    let mut first = crate::slot::Slot::new(key, crate::slot::SlotKind::Text, StyleId::DEFAULT);
    first.next_sibling = 1;
    let second = crate::slot::Slot::new(key, crate::slot::SlotKind::Text, StyleId::DEFAULT);
    StagedChunk::from_parts_for_test(
        vec![first, second],
        vec![
            SourceSite::synthetic("second_scope.rs", 8, 1),
            SourceSite::synthetic("second_scope.rs", 9, 1),
        ],
        ScopePayloadBank::new(),
        None,
    )
}

/// Registers the state domain used by rollback and subscription assertions.
fn counter_registry() -> (Registry, DomainHandle<ValueState<u32>, ()>) {
    let mut registry = Registry::new();
    let domain = registry
        .domain(
            ValueState(0),
            reduce_counter as Reducer<ValueState<u32>, ()>,
        )
        .expect("register counter domain");
    (registry, domain)
}

/// Rejects a second-scope KUI001 candidate without publishing the first scope or domain state.
#[test]
fn second_scope_duplicate_rolls_back_candidates_checkpoints_subscriptions_and_effects() {
    let (mut registry, domain) = counter_registry();
    let mut kernel = Kernel::new();
    let first_scope = kernel
        .create_scope_for_registry(Some(registry.registry_id()))
        .expect("create first scope");
    let second_scope = kernel
        .create_scope_for_registry(Some(registry.registry_id()))
        .expect("create second scope");
    let original = text_candidate(registry.registry_id(), "committed");
    kernel
        .reconcile(first_scope, original)
        .expect("seed first scope");
    kernel
        .reconcile(
            second_scope,
            SlotWriter::new().finish().expect("empty chunk"),
        )
        .expect("seed second scope");

    let subscription = SubscriptionKey::new(domain.index(), domain.generation(), TOPIC);
    registry.replace_scope_subscriptions(first_scope, &[subscription]);
    let subscriptions_before = registry
        .scope_subscriptions(first_scope)
        .collect::<Vec<_>>();

    let mut batch = TxBatch::new();
    batch.push(domain, ());
    let mut pending = registry
        .prepare_transaction(batch)
        .expect("prepare reducer state and effect");
    let first_node = kernel.committed_scope_node_id(first_scope, 0);
    let first_generation = kernel
        .committed_scope_revision(first_scope)
        .expect("first scope revision");
    let mut candidates = vec![
        (
            first_scope,
            text_candidate(registry.registry_id(), "candidate"),
        ),
        (second_scope, duplicate_candidate()),
    ];
    let error = kernel
        .reconcile_batch_reusing_with_journal(&mut candidates, pending.journal_mut())
        .expect_err("the second scope contains a duplicate sibling key");
    assert!(matches!(
        error,
        ReconcileError::Emit(EmitError::DuplicateSiblingKey { .. })
    ));
    registry.rollback_transaction(pending);

    assert_eq!(
        registry
            .read_domain(domain)
            .expect("counter remains live")
            .0,
        0
    );
    assert_eq!(
        kernel.committed_text(
            first_scope,
            &kernel
                .committed_scope_slots(first_scope)
                .expect("committed slots")[0]
        ),
        Some("committed")
    );
    assert_eq!(kernel.committed_scope_node_id(first_scope, 0), first_node);
    assert_eq!(
        kernel.committed_scope_revision(first_scope),
        Some(first_generation)
    );
    assert_eq!(
        registry
            .scope_subscriptions(first_scope)
            .collect::<Vec<_>>(),
        subscriptions_before
    );
    assert!(registry.dirty_scopes().is_empty());
}
