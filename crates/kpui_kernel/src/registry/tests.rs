// @author kongweiguang

//! Unit tests for multi-domain rollback, pre-tx snapshot reads, foreign `Registry` isolation, and independent route generation recycling.

use super::*;
use crate::context::{ComponentError, MountCtx, ReadCtx, UnmountCtx};
use crate::reconcile::SlotWriter;
use kpui_types::{NodeKey, RowKey, ScopeId};

#[derive(Clone, Debug, PartialEq, Eq)]
struct BankAccount {
    balance: i64,
}

#[derive(Clone, Debug)]
enum AccountMsg {
    Credit(i64),
    TransferCheck {
        source: DomainHandle<BankAccount, Self>,
        min_pre_tx_balance: i64,
        should_abort: bool,
    },
}

fn reduce_account(acc: &mut BankAccount, msg: AccountMsg, tx: &mut Tx) -> Result<(), ReduceError> {
    match msg {
        AccountMsg::Credit(delta) => {
            acc.balance += delta;
            tx.effect(Effect::new(1, delta.cast_unsigned()));
            Ok(())
        }
        AccountMsg::TransferCheck {
            source,
            min_pre_tx_balance,
            should_abort,
        } => {
            // Must observe Domain A's PRE-transaction balance (100), NOT its mid-tx mutated 250!
            let pre_tx_a = tx.read_committed(source)?;
            if pre_tx_a.balance != min_pre_tx_balance {
                return Err(ReduceError::InvariantViolation(
                    "read_committed leaked uncommitted mid-tx mutation",
                ));
            }
            acc.balance += 50;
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
    type State = String;
    type Msg = &'static str;

    fn mount(props: &Self::Props, _cx: &mut MountCtx) -> Result<Self::State, ComponentError> {
        Ok(format!("doc-{props}"))
    }

    fn update(
        state: &mut Self::State,
        _props: &Self::Props,
        msg: Self::Msg,
        tx: &mut Tx,
    ) -> Result<(), ComponentError> {
        state.push_str(msg);
        tx.changed(TopicId(1));
        Ok(())
    }

    fn emit(state: &Self::State, _props: &Self::Props, _cx: &ReadCtx, ui: &mut SlotWriter) {
        ui.text(NodeKey::from_str("editor/line"), state);
    }

    fn unmount(_state: Self::State, _cx: &mut UnmountCtx) {}
}

#[test]
fn failed_multi_domain_transaction_rolls_back_domain_a_and_discards_effects() {
    let mut reg = Registry::new();
    let dom_a = reg
        .domain(BankAccount { balance: 100 }, reduce_account)
        .unwrap();
    let dom_b = reg
        .domain(BankAccount { balance: 20 }, reduce_account)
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
    assert_eq!(reg.read_domain(dom_a).unwrap().balance, 100);
    assert_eq!(reg.read_domain(dom_b).unwrap().balance, 20);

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
    assert_eq!(reg.read_domain(dom_a).unwrap().balance, 250);
    assert_eq!(reg.read_domain(dom_b).unwrap().balance, 70);
    assert_eq!(outcome.effects().len(), 1);

    // Domain A had an unannotated mutation -> MUST invalidate even a narrow TopicId(7) subscriber on Domain A!
    assert!(outcome.invalidates_subscription(dom_a.index(), TopicId(7)));
    assert!(outcome.invalidates_subscription(dom_b.index(), TopicId(7)));
    assert!(outcome.invalidates_subscription(dom_b.index(), TopicId::ALL));
    assert!(!outcome.invalidates_subscription(dom_b.index(), TopicId(8)));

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
        .domain(BankAccount { balance: 0 }, reduce_account)
        .unwrap();
    let _dom_b = reg_b
        .domain(BankAccount { balance: 0 }, reduce_account)
        .unwrap();

    assert_eq!(
        reg_b
            .route(dom_a.mailbox(), |v: u64| AccountMsg::Credit(v as i64))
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
    assert!(reg_a.retire_route(r1.id()));
    assert!(!reg_a.is_route_alive(r1.id()));

    let r2 = reg_a
        .route(dom_a.mailbox(), |row: RowKey| {
            AccountMsg::Credit(row.value() as i64)
        })
        .unwrap();
    assert_eq!(r2.id().index(), 0);
    assert_eq!(r2.id().generation(), 2);
    assert_eq!(dom_a.generation().get(), 1);

    reg_a.routes[0].generation = u32::MAX;
    let max_id = RouteId::new(0, NonZeroU32::new(u32::MAX).unwrap());
    assert!(reg_a.retire_route(max_id));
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
}
