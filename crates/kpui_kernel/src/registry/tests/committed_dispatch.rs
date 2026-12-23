// @author kongweiguang

//! Checked dispatch from committed slot bindings into typed registry reducers.

use super::{AccountMsg, BankAccount, reduce_account};
use crate::{
    ActionDispatchError, BoundAction, Kernel, Registry, RegistryId, SlotWriter, ValueState,
};
use kpui_types::{NodeKey, RowKey, ScopeId};

/// Commits one text slot with a caller-provided ordered action binding slice.
fn commit_actions(
    registry_id: RegistryId,
    kernel: &mut Kernel,
    scope: ScopeId,
    actions: &[BoundAction],
) {
    let mut writer = SlotWriter::for_registry(registry_id);
    writer.text(NodeKey::from_str("dispatch/button"), "dispatch");
    for action in actions {
        writer.on_click(*action);
    }
    kernel
        .reconcile(scope, writer.finish().expect("valid action emit"))
        .expect("valid committed action scope");
}

/// Dispatches the selected committed binding and counts live slots across committed scopes.
#[test]
fn committed_slot_dispatch_decodes_the_selected_binding_transactionally() {
    let mut registry = Registry::new();
    let account = registry
        .domain(ValueState(BankAccount { balance: 0 }), reduce_account)
        .expect("domain registration succeeds");
    let route = registry
        .route(account.mailbox(), |row: RowKey| {
            AccountMsg::Credit(row.value() as i64)
        })
        .expect("route registration succeeds");
    let mut kernel = Kernel::new();
    let action_scope = kernel
        .create_scope_for_registry(Some(registry.registry_id()))
        .expect("scope creation succeeds");
    let other_scope = kernel
        .create_scope_for_registry(Some(registry.registry_id()))
        .expect("scope creation succeeds");
    let first = route.bind(RowKey::new(2).expect("row key is nonzero"));
    let selected = route.bind(RowKey::new(7).expect("row key is nonzero"));
    commit_actions(
        registry.registry_id(),
        &mut kernel,
        action_scope,
        &[first, selected],
    );

    let mut other_writer = SlotWriter::for_registry(registry.registry_id());
    other_writer.text(NodeKey::from_str("dispatch/other/one"), "one");
    other_writer.text(NodeKey::from_str("dispatch/other/two"), "two");
    kernel
        .reconcile(other_scope, other_writer.finish().expect("valid text emit"))
        .expect("second scope commit succeeds");
    assert_eq!(kernel.live_slot_count(), 3);

    let outcome = registry
        .dispatch_committed_slot(&kernel, action_scope, 0, 1)
        .expect("selected action dispatch succeeds");
    assert_eq!(
        registry
            .read_domain(account)
            .expect("domain is live")
            .0
            .balance,
        7
    );
    assert_eq!(outcome.effects().len(), 1);

    kernel
        .unmount_scope(other_scope)
        .expect("second scope unmount succeeds");
    assert_eq!(kernel.live_slot_count(), 1);
}

/// Rejects foreign owners, invalid payloads, missing bindings, and retired route generations.
#[test]
fn committed_slot_dispatch_rejects_invalid_provenance_and_payloads() {
    let mut registry = Registry::new();
    let account = registry
        .domain(ValueState(BankAccount { balance: 0 }), reduce_account)
        .expect("domain registration succeeds");
    let route = registry
        .route(account.mailbox(), |row: RowKey| {
            AccountMsg::Credit(row.value() as i64)
        })
        .expect("route registration succeeds");
    let mut kernel = Kernel::new();
    let scope = kernel
        .create_scope_for_registry(Some(registry.registry_id()))
        .expect("scope creation succeeds");
    let invalid = BoundAction::new(registry.registry_id(), route.id(), 0);
    commit_actions(registry.registry_id(), &mut kernel, scope, &[invalid]);

    let mut foreign = Registry::new();
    assert!(matches!(
        foreign.dispatch_committed_slot(&kernel, scope, 0, 0),
        Err(ActionDispatchError::ForeignRegistry)
    ));
    assert!(matches!(
        registry.dispatch_committed_slot(&kernel, scope, 0, 1),
        Err(ActionDispatchError::MissingBinding)
    ));
    assert!(matches!(
        registry.dispatch_committed_slot(&kernel, scope, 0, 0),
        Err(ActionDispatchError::InvalidPayload)
    ));

    registry
        .retire_route(route)
        .expect("owned route retires successfully");
    assert!(matches!(
        registry.dispatch_committed_slot(&kernel, scope, 0, 0),
        Err(ActionDispatchError::StaleRoute)
    ));
}
