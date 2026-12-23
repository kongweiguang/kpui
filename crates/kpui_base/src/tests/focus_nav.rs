// @author kongweiguang

use kpui_types::{LocalNodeKey, NodeId, NodeKey, ScopeId};

use crate::{
    FocusDirection, FocusGroup, FocusGroupKind, FocusNavigator, FocusPath, FocusPolicy,
    FocusTarget, FocusTrap,
};

/// Creates a stable test path from dual-namespace key steps.
fn path(scope: ScopeId, steps: &[LocalNodeKey]) -> FocusPath {
    FocusPath::new(scope, steps.to_vec().into_boxed_slice())
}

/// Builds a generational node target at one canonical path.
fn target(raw: u64, canonical_path: FocusPath) -> FocusTarget {
    FocusTarget {
        live_node: NodeId::from_raw(raw),
        canonical_path,
    }
}

/// Checks Tab cycling, trap boundaries, and roving group navigation.
#[test]
fn tab_trap_and_roving_navigation_follow_focus_policies() {
    let scope = ScopeId::from_raw((1_u64 << 32) | 2);
    let outside_key = LocalNodeKey::semantic(NodeKey::from_str("outside"));
    let modal = LocalNodeKey::semantic(NodeKey::from_str("modal"));
    let one = LocalNodeKey::semantic(NodeKey::from_str("one"));
    let two = LocalNodeKey::semantic(NodeKey::from_str("two"));
    let regular_key = LocalNodeKey::semantic(NodeKey::from_str("regular"));
    let root = path(scope, &[modal]);
    let group = FocusGroup {
        root: root.clone(),
        kind: FocusGroupKind::Tabs,
    };
    let outside = target((1_u64 << 32) | 1, path(scope, &[outside_key]));
    let first = target((1_u64 << 32) | 2, path(scope, &[modal, one]));
    let second = target((1_u64 << 32) | 3, path(scope, &[modal, two]));
    let regular = target((1_u64 << 32) | 6, path(scope, &[modal, regular_key]));
    let mut navigator = FocusNavigator::new();
    navigator.register(outside.clone(), FocusPolicy::TabStop, None);
    navigator.register(first.clone(), FocusPolicy::Roving, Some(group.clone()));
    navigator.register(second.clone(), FocusPolicy::Roving, Some(group.clone()));
    navigator.register(regular.clone(), FocusPolicy::TabStop, None);

    assert_eq!(
        navigator.tab(FocusDirection::Forward, None),
        Some(outside.clone())
    );
    assert_eq!(
        navigator.tab(FocusDirection::Forward, None),
        Some(first.clone())
    );
    assert_eq!(
        navigator.tab(FocusDirection::Forward, None),
        Some(regular.clone())
    );
    assert_eq!(navigator.tab(FocusDirection::Forward, None), Some(outside));
    assert_eq!(
        navigator.tab(FocusDirection::Backward, None),
        Some(regular.clone())
    );

    let trap = FocusTrap::new(root);
    assert_eq!(
        navigator.tab(FocusDirection::Forward, Some(&trap)),
        Some(first.clone())
    );
    assert_eq!(
        navigator.tab(FocusDirection::Backward, Some(&trap)),
        Some(regular)
    );
    assert_eq!(
        navigator.move_roving(&group, FocusDirection::Forward),
        Some(first)
    );
    assert_eq!(
        navigator.move_roving(&group, FocusDirection::Forward),
        Some(second)
    );
}

/// Restores to the nearest enabled ancestor when a saved focus target is removed.
#[test]
fn focus_restore_falls_back_to_nearest_registered_ancestor() {
    let scope = ScopeId::from_raw((1_u64 << 32) | 2);
    let ancestor = target(
        (1_u64 << 32) | 4,
        path(scope, &[LocalNodeKey::semantic(NodeKey::from_str("panel"))]),
    );
    let removed = target(
        (1_u64 << 32) | 5,
        path(
            scope,
            &[
                LocalNodeKey::semantic(NodeKey::from_str("panel")),
                LocalNodeKey::semantic(NodeKey::from_str("removed")),
            ],
        ),
    );
    let mut navigator = FocusNavigator::new();
    navigator.register(ancestor.clone(), FocusPolicy::TabStop, None);
    navigator.register(removed.clone(), FocusPolicy::ProgrammaticOnly, None);
    assert!(navigator.unregister(removed.live_node));
    assert_eq!(navigator.restore(&removed), Some(ancestor));
}

/// Replacing one live handle's canonical path removes its stale reverse index.
#[test]
fn remapping_live_focus_node_drops_old_path_lookup() {
    let scope = ScopeId::from_raw((1_u64 << 32) | 4);
    let old = target(
        (1_u64 << 32) | 8,
        path(scope, &[LocalNodeKey::semantic(NodeKey::from_str("old"))]),
    );
    let moved = target(
        old.live_node.raw(),
        path(scope, &[LocalNodeKey::semantic(NodeKey::from_str("new"))]),
    );
    let mut navigator = FocusNavigator::new();
    navigator.register(old.clone(), FocusPolicy::TabStop, None);
    navigator.register(moved.clone(), FocusPolicy::TabStop, None);
    assert_eq!(navigator.restore(&old), Some(moved));
    assert!(navigator.unregister(old.live_node));
    assert!(navigator.restore(&old).is_none());
}

/// Keeps equal numeric key and row steps distinct during remount restoration.
#[test]
fn focus_paths_preserve_key_and_row_namespaces() {
    let scope = ScopeId::from_raw((1_u64 << 32) | 3);
    let key_step = LocalNodeKey {
        key: NodeKey(41),
        is_row_keyed: false,
    };
    let row_step = LocalNodeKey {
        key: NodeKey(41),
        is_row_keyed: true,
    };
    let key_path = path(scope, &[key_step]);
    let row_path = path(scope, &[row_step]);
    assert_ne!(key_path, row_path);
    assert!(key_path.steps[0].key == row_path.steps[0].key);
    assert!(!key_path.steps[0].is_row_keyed);
    assert!(row_path.steps[0].is_row_keyed);
}
