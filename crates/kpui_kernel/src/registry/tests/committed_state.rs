// @author kongweiguang

//! Registry snapshot access and side-effect-free component state reconstruction tests.

use super::*;
use crate::store::StoreState;
use core::num::NonZeroU32;
use kpui_types::TopicId;

/// Returns the exact subscriptions and mounted owner scopes in stable order.
#[test]
fn registry_inspects_scope_subscriptions_and_mounted_component_scopes() {
    let mut registry = Registry::new();
    let driver = registry.component::<DummyEditor>().unwrap();
    let mut kernel = Kernel::new();
    let scope = kernel
        .create_scope_for_registry(Some(registry.registry_id()))
        .unwrap();
    let mut writer = SlotWriter::for_registry(registry.registry_id());
    writer.component(NodeKey::from_str("oracle/editor"), driver, 12);
    registry
        .reconcile_components(&mut kernel, scope, writer.finish().unwrap())
        .unwrap();

    let subscriptions = [
        SubscriptionKey::new(2, NonZeroU32::MIN, TopicId(7)),
        SubscriptionKey::new(2, NonZeroU32::MIN, TopicId(9)),
    ];
    registry.replace_scope_subscriptions(scope, &subscriptions);
    assert_eq!(
        registry.scope_subscriptions(scope).collect::<Vec<_>>(),
        subscriptions
    );
    assert_eq!(registry.mounted_component_scopes(), vec![scope]);
}

/// Restores a checkpoint without rerunning mount hooks or queuing effects.
#[test]
fn component_state_restore_and_reconstruct_are_side_effect_free() {
    let mut registry = Registry::new();
    let editor = registry.component::<DummyEditor>().unwrap();
    let alternate = registry.component::<AlternateEditor>().unwrap();
    let mut kernel = Kernel::new();
    let scope = kernel
        .create_scope_for_registry(Some(registry.registry_id()))
        .unwrap();
    let key = NodeKey::from_str("oracle/editor");
    let mut writer = SlotWriter::for_registry(registry.registry_id());
    writer.component(key, editor, 3);
    let mounted = registry
        .reconcile_components(&mut kernel, scope, writer.finish().unwrap())
        .unwrap();
    assert!(mounted.effects().iter().any(|effect| effect.tag() == 10));
    let node = kernel.scope(scope).unwrap().node_map.as_slice()[0];
    let checkpoint = registry.component_state(editor, node).unwrap().checkpoint();

    registry
        .restore_component_state::<DummyEditor>(scope, ValueState(String::from("temporary")))
        .unwrap();
    assert_eq!(
        registry.component_state(editor, node).unwrap().0,
        "temporary"
    );
    registry
        .reconstruct_component::<DummyEditor>(scope, &checkpoint)
        .unwrap();
    assert_eq!(registry.component_state(editor, node).unwrap().0, "doc-3");

    let other_scope = kernel
        .create_scope_for_registry(Some(registry.registry_id()))
        .unwrap();
    let mut other = SlotWriter::for_registry(registry.registry_id());
    other.component(NodeKey::from_str("oracle/alternate"), alternate, 4);
    registry
        .reconcile_components(&mut kernel, other_scope, other.finish().unwrap())
        .unwrap();
    assert_eq!(
        registry.restore_component_state::<DummyEditor>(
            other_scope,
            ValueState(String::from("wrong driver"))
        ),
        Err(ComponentError::TypeMismatch)
    );
    assert_eq!(
        registry.reconstruct_component::<DummyEditor>(ScopeId::INVALID, &checkpoint),
        Err(ComponentError::MissingScope)
    );

    let mut unchanged = SlotWriter::for_registry(registry.registry_id());
    unchanged.component(key, editor, 3);
    let no_op = registry
        .reconcile_components(&mut kernel, scope, unchanged.finish().unwrap())
        .unwrap();
    assert!(no_op.effects().is_empty());
    assert_eq!(
        registry.mounted_component_scopes(),
        vec![scope, other_scope]
    );
}
