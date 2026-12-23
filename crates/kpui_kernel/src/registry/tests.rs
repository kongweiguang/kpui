// @author kongweiguang

//! Unit tests for multi-domain rollback, pre-tx snapshot reads, foreign `Registry` isolation, and independent route generation recycling.

mod committed_dispatch;
mod committed_state;

use super::*;
use crate::context::{
    ActionPayload, ComponentError, Effect, MountCtx, ReadCtx, RegisterError, Tx, UnmountCtx,
};
use crate::driver::{ComponentPaintCtx, ImeCursorArea, ImeQueryCtx, PropsChangeOutcome};
use crate::reconcile::{Kernel, ReconcileError, SlotWriter};
use crate::store::ValueState;
use crate::subscription::SubscriptionKey;
use kpui_types::{Color, NodeKey, Rect, Revision, RowKey, ScopeId, TopicId};

#[derive(Clone, Debug, PartialEq, Eq)]
struct BankAccount {
    balance: i64,
}

#[derive(Clone, Debug)]
enum AccountMsg {
    Credit(i64),
    CreditTopic {
        delta: i64,
        topic: TopicId,
    },
    TransferCheck {
        source: DomainHandle<ValueState<BankAccount>, Self>,
        min_pre_tx_balance: i64,
        should_abort: bool,
    },
}

fn reduce_account(
    acc: &mut ValueState<BankAccount>,
    msg: AccountMsg,
    tx: &mut Tx,
) -> Result<(), ReduceError> {
    match msg {
        AccountMsg::Credit(delta) => {
            acc.0.balance += delta;
            tx.effect(Effect::new(1, delta.cast_unsigned()));
            Ok(())
        }
        AccountMsg::CreditTopic { delta, topic } => {
            acc.0.balance += delta;
            tx.changed(topic);
            Ok(())
        }
        AccountMsg::TransferCheck {
            source,
            min_pre_tx_balance,
            should_abort,
        } => {
            // Must observe Domain A's PRE-transaction balance (100), NOT its mid-tx mutated 250!
            let pre_tx_a = tx.read_committed(source)?;
            if pre_tx_a.0.balance != min_pre_tx_balance {
                return Err(ReduceError::InvariantViolation(
                    "read_committed leaked uncommitted mid-tx mutation",
                ));
            }
            acc.0.balance += 50;
            if should_abort {
                return Err(ReduceError::Rejected("domain B failed after mutating A"));
            }
            tx.changed(TopicId(7));
            Ok(())
        }
    }
}

struct DummyEditor;

impl ComponentDriver for DummyEditor {
    type Props = u32;
    type State = ValueState<String>;
    type Msg = &'static str;

    fn mount(props: &Self::Props, cx: &mut MountCtx) -> Result<Self::State, ComponentError> {
        cx.enqueue_effect(Effect::new(10, u64::from(*props)));
        Ok(ValueState(format!("doc-{props}")))
    }

    fn on_props_changed(
        state: &mut Self::State,
        old_props: &Self::Props,
        new_props: &Self::Props,
        tx: &mut Tx,
    ) -> Result<PropsChangeOutcome, ComponentError> {
        if old_props == new_props {
            return Ok(PropsChangeOutcome::KeepCurrentChunk);
        }
        state.0 = format!("doc-{new_props}");
        tx.changed(TopicId(2));
        tx.effect(Effect::new(11, u64::from(*new_props)));
        Ok(PropsChangeOutcome::ReEmit)
    }

    fn update(
        state: &mut Self::State,
        _props: &Self::Props,
        msg: Self::Msg,
        tx: &mut Tx,
    ) -> Result<(), ComponentError> {
        state.0.push_str(msg);
        tx.changed(TopicId(1));
        tx.effect(Effect::new(12, state.0.len() as u64));
        Ok(())
    }

    fn emit(state: &Self::State, _props: &Self::Props, _cx: &ReadCtx, ui: &mut SlotWriter) {
        ui.text(NodeKey::from_str("editor/line"), &state.0);
    }

    fn paint_scene(state: &Self::State, _props: &Self::Props, cx: &mut ComponentPaintCtx) {
        let x = state.0.len() as f32;
        let _ = cx.push_colored_rect(Rect::from_xywh(x, 0.0, 2.0, 18.0), Color::WHITE);
    }

    fn ime_cursor_area(
        state: &Self::State,
        _props: &Self::Props,
        cx: &ImeQueryCtx,
    ) -> Option<ImeCursorArea> {
        let x = state.0.len() as f32;
        Some(ImeCursorArea::new(
            Rect::from_xywh(x, 0.0, 2.0, 18.0),
            cx.revision(),
        ))
    }

    fn unmount(_state: Self::State, cx: &mut UnmountCtx) {
        cx.enqueue_effect(Effect::new(13, 1));
    }
}

struct AlternateEditor;

impl ComponentDriver for AlternateEditor {
    type Props = u32;
    type State = ValueState<u32>;
    type Msg = ();

    fn mount(props: &Self::Props, _cx: &mut MountCtx) -> Result<Self::State, ComponentError> {
        Ok(ValueState(*props))
    }

    fn update(
        state: &mut Self::State,
        _props: &Self::Props,
        _msg: Self::Msg,
        tx: &mut Tx,
    ) -> Result<(), ComponentError> {
        state.0 += 1;
        tx.changed(TopicId(3));
        Ok(())
    }

    fn emit(state: &Self::State, _props: &Self::Props, _cx: &ReadCtx, ui: &mut SlotWriter) {
        ui.text(NodeKey::from_str("alternate/value"), &state.0.to_string());
    }

    fn unmount(_state: Self::State, _cx: &mut UnmountCtx) {}
}

struct FailingEditor;

impl ComponentDriver for FailingEditor {
    type Props = u32;
    type State = ValueState<u32>;
    type Msg = ();

    fn mount(_props: &Self::Props, _cx: &mut MountCtx) -> Result<Self::State, ComponentError> {
        Err(ComponentError::MountFailed("injected mount failure"))
    }

    fn update(
        _state: &mut Self::State,
        _props: &Self::Props,
        _msg: Self::Msg,
        _tx: &mut Tx,
    ) -> Result<(), ComponentError> {
        Ok(())
    }

    fn emit(_state: &Self::State, _props: &Self::Props, _cx: &ReadCtx, _ui: &mut SlotWriter) {}

    fn unmount(_state: Self::State, _cx: &mut UnmountCtx) {}
}

#[test]
fn failed_multi_domain_transaction_rolls_back_domain_a_and_discards_effects() {
    let mut reg = Registry::new();
    let dom_a = reg
        .domain(ValueState(BankAccount { balance: 100 }), reduce_account)
        .unwrap();
    let dom_b = reg
        .domain(ValueState(BankAccount { balance: 20 }), reduce_account)
        .unwrap();

    let mut failing_batch = TxBatch::new();
    failing_batch.push(dom_a, AccountMsg::Credit(150));
    failing_batch.push(
        dom_b,
        AccountMsg::TransferCheck {
            source: dom_a,
            min_pre_tx_balance: 100,
            should_abort: true,
        },
    );
    assert_eq!(
        reg.execute_transaction(failing_batch).unwrap_err(),
        ReduceError::Rejected("domain B failed after mutating A")
    );
    assert_eq!(reg.read_domain(dom_a).unwrap().0.balance, 100);
    assert_eq!(reg.read_domain(dom_b).unwrap().0.balance, 20);

    let mut ok_batch = TxBatch::new();
    ok_batch.push(dom_a, AccountMsg::Credit(150));
    ok_batch.push(
        dom_b,
        AccountMsg::TransferCheck {
            source: dom_a,
            min_pre_tx_balance: 100,
            should_abort: false,
        },
    );
    let outcome = reg.execute_transaction(ok_batch).unwrap();
    assert_eq!(reg.read_domain(dom_a).unwrap().0.balance, 250);
    assert_eq!(reg.read_domain(dom_b).unwrap().0.balance, 70);
    assert_eq!(outcome.effects().len(), 1);

    // Domain A had an unannotated mutation -> MUST invalidate even a narrow TopicId(7) subscriber on Domain A!
    assert!(outcome.invalidates_subscription(dom_a.index(), TopicId(7)));
    assert!(outcome.invalidates_subscription(dom_b.index(), TopicId(7)));
    assert!(outcome.invalidates_subscription(dom_b.index(), TopicId::ALL));
    assert!(!outcome.invalidates_subscription(dom_b.index(), TopicId(8)));

    let narrow_scope = ScopeId::new(20, NonZeroU32::MIN);
    let all_topics_scope = ScopeId::new(21, NonZeroU32::MIN);
    let topic_key = SubscriptionKey::new(dom_a.index(), dom_a.generation(), TopicId(2));
    let all_key = SubscriptionKey::new(dom_a.index(), dom_a.generation(), TopicId::ALL);
    reg.replace_scope_subscriptions(narrow_scope, &[topic_key]);
    reg.replace_scope_subscriptions(all_topics_scope, &[all_key]);

    let mut mixed_annotations = TxBatch::new();
    mixed_annotations.push(
        dom_a,
        AccountMsg::CreditTopic {
            delta: 1,
            topic: TopicId(1),
        },
    );
    mixed_annotations.push(dom_a, AccountMsg::Credit(1));
    let mixed_outcome = reg.execute_transaction(mixed_annotations).unwrap();
    assert!(mixed_outcome.has_unannotated_mutation(dom_a.index()));
    assert!(mixed_outcome.invalidates_subscription(dom_a.index(), TopicId(2)));
    assert!(mixed_outcome.invalidates_subscription(dom_a.index(), TopicId::ALL));
    assert!(reg.dirty_scopes().contains(&narrow_scope));
    assert!(reg.dirty_scopes().contains(&all_topics_scope));

    let rcx = ReadCtx::new(ScopeId::new(1, NonZeroU32::MIN), Revision::INITIAL);
    rcx.record_domain_topic(dom_a, TopicId(7));
    rcx.record_domain_topic(dom_b, TopicId(7));
    let subs = rcx.take_subscriptions();
    assert_eq!(subs.len(), 2);
    assert_ne!(subs[0], subs[1]);
    assert_eq!(RowKey::decode_u64(0), None);
    assert_eq!(RowKey::decode_u64(99), RowKey::new(99));
    assert_eq!(u32::decode_u64(u64::from(u32::MAX) + 1), None);
}

#[test]
fn foreign_registry_mailbox_is_rejected_and_route_generations_recycle_independently() {
    let mut reg_a = Registry::new();
    let mut reg_b = Registry::new();
    assert_ne!(reg_a.id(), reg_b.id());

    let dom_a = reg_a
        .domain(ValueState(BankAccount { balance: 0 }), reduce_account)
        .unwrap();
    let _dom_b = reg_b
        .domain(ValueState(BankAccount { balance: 0 }), reduce_account)
        .unwrap();

    assert_eq!(
        reg_b
            .route(dom_a.mailbox(), |row: RowKey| AccountMsg::Credit(
                row.value() as i64
            ))
            .unwrap_err(),
        RegisterError::ForeignRegistry
    );
    let r1 = reg_a
        .route(dom_a.mailbox(), |row: RowKey| {
            AccountMsg::Credit(row.value() as i64)
        })
        .unwrap();
    assert_eq!(r1.id().index(), 0);
    assert_eq!(r1.id().generation(), 1);
    assert_eq!(reg_b.retire_route(r1), Err(RegisterError::ForeignRegistry));
    reg_a.retire_route(r1).unwrap();
    assert!(!reg_a.is_route_alive(r1.id()));

    let r2 = reg_a
        .route(dom_a.mailbox(), |row: RowKey| {
            AccountMsg::Credit(row.value() as i64)
        })
        .unwrap();
    assert_eq!(r2.id().index(), 0);
    assert_eq!(r2.id().generation(), 2);
    assert_eq!(dom_a.generation().get(), 1);

    reg_a.routes.force_generation(r2.id(), u32::MAX);
    let max_route = Route::<RowKey> {
        id: RouteId::new(0, NonZeroU32::new(u32::MAX).unwrap()),
        registry_id: reg_a.registry_id,
        marker: PhantomData,
    };
    reg_a.retire_route(max_route).unwrap();
    let r3 = reg_a
        .route(dom_a.mailbox(), |row: RowKey| {
            AccountMsg::Credit(row.value() as i64)
        })
        .unwrap();
    assert_eq!(r3.id().index(), 1);
    assert_eq!(r3.id().generation(), 1);

    let c1 = reg_a.component::<DummyEditor>().unwrap();
    let c2 = reg_a.component::<DummyEditor>().unwrap();
    assert_eq!(c1, c2);
    let mut foreign_component_writer = SlotWriter::for_registry(reg_b.registry_id());
    foreign_component_writer.component(NodeKey::from_str("foreign/component"), c1, 5);
    assert!(matches!(
        foreign_component_writer.finish(),
        Err(crate::payload::EmitError::ForeignRegistryComponent { .. })
    ));
}

#[test]
fn component_arena_runs_typed_lifecycle_and_detects_props_only_changes() {
    let mut registry = Registry::new();
    let editor = registry.component::<DummyEditor>().unwrap();
    let alternate = registry.component::<AlternateEditor>().unwrap();
    let mut kernel = Kernel::new();
    let scope = kernel
        .create_scope_for_registry(Some(registry.registry_id()))
        .unwrap();
    let component_key = NodeKey::from_str("lifecycle/editor");
    let mut first = SlotWriter::for_registry(registry.registry_id());
    first.component(component_key, editor, 3);
    let mounted = registry
        .reconcile_components(&mut kernel, scope, first.finish().unwrap())
        .unwrap();
    assert!(mounted.effects().iter().any(|effect| effect.tag() == 10));
    let node = kernel.scope(scope).unwrap().node_map.as_slice()[0];
    assert_eq!(registry.component_state(editor, node).unwrap().0, "doc-3");

    let update_effects = registry.update_component(editor, node, "!").unwrap();
    assert!(update_effects.iter().any(|effect| effect.tag() == 12));
    assert_eq!(registry.component_state(editor, node).unwrap().0, "doc-3!");
    let read = ReadCtx::new(scope, Revision(7));
    let mut emitted = SlotWriter::new();
    registry
        .emit_component(editor, node, &read, &mut emitted)
        .unwrap();
    let emitted = emitted.finish().unwrap();
    assert_eq!(emitted.payloads().get_text(0), Some("doc-3!"));
    let mut paint = ComponentPaintCtx::new(scope);
    registry
        .paint_component_scene(editor, node, &mut paint)
        .unwrap();
    assert_eq!(paint.primitive_count(), 1);
    let ime = registry
        .component_ime_cursor_area(editor, node, &ImeQueryCtx::new(scope, Revision(8)))
        .unwrap()
        .unwrap();
    assert_eq!(ime.revision(), Revision(8));

    let mut changed_props = SlotWriter::for_registry(registry.registry_id());
    changed_props.component(component_key, editor, 8);
    let changed = registry
        .reconcile_components(&mut kernel, scope, changed_props.finish().unwrap())
        .unwrap();
    assert!(changed.delta().diff().component_props_changed());
    assert!(changed.delta().updated().contains(&node));
    assert_eq!(registry.component_state(editor, node).unwrap().0, "doc-8");
    assert!(changed.effects().iter().any(|effect| effect.tag() == 11));

    let mut replacement = SlotWriter::for_registry(registry.registry_id());
    replacement.component(component_key, alternate, 41);
    let replaced = registry
        .reconcile_components(&mut kernel, scope, replacement.finish().unwrap())
        .unwrap();
    let replacement_node = kernel.scope(scope).unwrap().node_map.as_slice()[0];
    assert_ne!(replacement_node, node);
    assert!(replaced.delta().removed().contains(&node));
    assert!(replaced.delta().inserted().contains(&replacement_node));
    assert!(replaced.effects().iter().any(|effect| effect.tag() == 13));
    assert_eq!(
        registry
            .component_state(alternate, replacement_node)
            .unwrap()
            .0,
        41
    );

    let empty = SlotWriter::for_registry(registry.registry_id())
        .finish()
        .unwrap();
    let unmounted = registry
        .reconcile_components(&mut kernel, scope, empty)
        .unwrap();
    assert!(unmounted.delta().removed().contains(&replacement_node));
}

#[test]
fn later_sibling_mount_failure_rolls_back_earlier_component_props_state_and_effects() {
    let mut registry = Registry::new();
    let editor = registry.component::<DummyEditor>().unwrap();
    let failing = registry.component::<FailingEditor>().unwrap();
    let mut kernel = Kernel::new();
    let scope = kernel
        .create_scope_for_registry(Some(registry.registry_id()))
        .unwrap();
    let editor_key = NodeKey::from_str("rollback/editor");
    let mut first = SlotWriter::for_registry(registry.registry_id());
    first.component(editor_key, editor, 1);
    registry
        .reconcile_components(&mut kernel, scope, first.finish().unwrap())
        .unwrap();
    let node = kernel.scope(scope).unwrap().node_map.as_slice()[0];
    let old_generation = kernel.scope(scope).unwrap().committed.generation();
    let old_node_count = kernel.live_node_count();

    let mut candidate = SlotWriter::for_registry(registry.registry_id());
    candidate.component(editor_key, editor, 2);
    candidate.component(NodeKey::from_str("rollback/failing"), failing, 9);
    assert!(matches!(
        registry.reconcile_components(&mut kernel, scope, candidate.finish().unwrap()),
        Err(ReconcileError::HookRejected)
    ));
    assert_eq!(registry.component_state(editor, node).unwrap().0, "doc-1");
    assert_eq!(kernel.live_node_count(), old_node_count);
    assert_eq!(
        kernel.scope(scope).unwrap().committed.generation(),
        old_generation
    );
    assert_eq!(kernel.scope(scope).unwrap().node_map.as_slice(), &[node]);
}
