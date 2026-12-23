// @author kongweiguang

//! Committed kernel accessors for the first logical reconstruction oracle.

use super::super::{Kernel, SlotWriter};
use crate::context::{ReduceError, Tx};
use crate::registry::Registry;
use crate::slot::SlotKind;
use crate::store::ValueState;
use kpui_types::{NodeKey, Revision, RowKey, ScopeId};

/// Accepts a decoded action without mutating the test domain.
fn reduce_noop(_: &mut ValueState<()>, _: (), _: &mut Tx) -> Result<(), ReduceError> {
    Ok(())
}

/// Reads text, revision, and action ownership from the committed kernel chunk.
#[test]
fn committed_scope_accessors_read_published_slots_payloads_and_bindings() {
    let mut registry = Registry::new();
    let domain = registry.domain(ValueState(()), reduce_noop).unwrap();
    let route = registry.route(domain.mailbox(), |_: RowKey| ()).unwrap();
    let mut kernel = Kernel::new();
    let scope = kernel
        .create_scope_for_registry(Some(registry.registry_id()))
        .unwrap();
    let text = "committed λ";
    let row = RowKey::new(4).unwrap();
    let bound = route.bind(row);
    let expected_action = Some((Some(registry.registry_id()), route.id(), bound.payload()));
    let mut writer = SlotWriter::for_registry(registry.registry_id());
    writer.text(NodeKey::from_str("oracle/text"), text);
    writer.on_click(bound);
    kernel.reconcile(scope, writer.finish().unwrap()).unwrap();

    let slots = kernel.committed_scope_slots(scope).unwrap();
    assert_eq!(slots.len(), 1);
    let slot = slots[0];
    assert_eq!(slot.kind, SlotKind::Text as u16);
    assert_eq!(
        kernel.committed_payload_slice(scope, &slot),
        Some(text.as_bytes())
    );
    assert_eq!(kernel.committed_text(scope, &slot), Some(text));
    assert_eq!(kernel.committed_scope_revision(scope), Some(Revision(1)));
    assert_eq!(
        kernel.committed_action_binding(scope, 0, 0),
        expected_action
    );
    assert_eq!(kernel.committed_action_binding(scope, 0, 1), None);
    assert_eq!(kernel.committed_action_binding(scope, 1, 0), None);
    assert!(kernel.committed_scope_node_id(scope, 0).is_some());
    assert_eq!(kernel.committed_scope_node_id(scope, 1), None);
    assert_eq!(
        kernel
            .committed_binding_routes(scope, &slot)
            .map(|routes| routes.collect::<Vec<_>>()),
        Some(vec![(route.id(), registry.registry_id())])
    );
    assert!(
        kernel
            .committed_scopes()
            .any(|committed| committed == scope)
    );

    let unknown = ScopeId::INVALID;
    assert!(kernel.committed_scope_slots(unknown).is_none());
    assert!(kernel.committed_payload_slice(unknown, &slot).is_none());
    assert!(kernel.committed_text(unknown, &slot).is_none());
    assert!(kernel.committed_scope_revision(unknown).is_none());
    assert!(kernel.committed_binding_routes(unknown, &slot).is_none());

    kernel.unmount_scope(scope).unwrap();
    assert!(kernel.committed_scope_slots(scope).is_none());
    assert!(kernel.committed_payload_slice(scope, &slot).is_none());
    assert!(kernel.committed_text(scope, &slot).is_none());
    assert!(kernel.committed_scope_revision(scope).is_none());
    assert!(kernel.committed_binding_routes(scope, &slot).is_none());
    assert!(
        !kernel
            .committed_scopes()
            .any(|committed| committed == scope)
    );
}

/// Returns an empty committed route iterator for a slot with no bindings.
#[test]
fn committed_binding_accessor_distinguishes_an_unbound_slot_from_an_invalid_scope() {
    let mut kernel = Kernel::new();
    let scope = kernel.create_scope().unwrap();
    let mut writer = SlotWriter::new();
    writer.text(NodeKey::from_str("oracle/unbound"), "text");
    kernel.reconcile(scope, writer.finish().unwrap()).unwrap();

    let slot = kernel.committed_scope_slots(scope).unwrap()[0];
    assert_eq!(
        kernel
            .committed_binding_routes(scope, &slot)
            .map(|routes| routes.collect::<Vec<_>>()),
        Some(Vec::new())
    );
    assert_eq!(kernel.committed_action_binding(scope, 0, 0), None);
    assert_eq!(kernel.committed_action_binding(scope, 1, 0), None);
}
