// @author kongweiguang

use kpui_types::{LocalNodeKey, NodeId, NodeKey, ScopeId, WindowId};

use crate::{
    ContextMenuBase, DialogBase, EscapeOutcome, FocusPath, FocusTarget, FocusTrap, OverlayKind,
    OverlayStack,
};

/// Creates a stable owning window for overlay fixtures.
fn window() -> WindowId {
    WindowId::from_raw((1_u64 << 32) | 1)
}

/// Creates a one-step canonical test path.
fn path(scope: ScopeId, name: &str) -> FocusPath {
    FocusPath::new(
        scope,
        vec![LocalNodeKey::semantic(NodeKey::from_str(name))].into_boxed_slice(),
    )
}

/// Returns one stable focus target for an overlay return path.
fn target(raw: u64, canonical_path: FocusPath) -> FocusTarget {
    FocusTarget {
        window: window(),
        live_node: NodeId::from_raw(raw),
        canonical_path,
    }
}

/// Protects IME Escape and restores a remounted key-namespace focus target.
#[test]
fn ime_composing_blocks_modal_esc_and_local_node_key_focus_restore() {
    let scope = ScopeId::from_raw((1_u64 << 32) | 9);
    let container = LocalNodeKey::semantic(NodeKey::from_str("background"));
    let key_step = LocalNodeKey {
        key: NodeKey(73),
        is_row_keyed: false,
    };
    let row_step = LocalNodeKey {
        key: NodeKey(73),
        is_row_keyed: true,
    };
    let key_path = FocusPath::new(scope, vec![container, key_step].into_boxed_slice());
    let row_path = FocusPath::new(scope, vec![container, row_step].into_boxed_slice());
    let old_target = target((1_u64 << 32) | 11, key_path.clone());
    let row_target = target((1_u64 << 32) | 12, row_path);
    let remounted = target((2_u64 << 32) | 11, key_path);
    let modal_path = path(scope, "modal");
    let modal_trap = FocusTrap::new(modal_path);
    let mut navigator = crate::FocusNavigator::new();
    navigator.register(old_target.clone(), crate::FocusPolicy::TabStop, None);
    navigator.register(row_target, crate::FocusPolicy::TabStop, None);
    assert_eq!(
        navigator.focus(old_target.live_node),
        Some(old_target.clone())
    );

    let mut overlays = OverlayStack::new();
    DialogBase::new(modal_trap, Some(old_target.clone())).open(&mut overlays);
    assert!(overlays.blocks_background_hit_testing());
    assert_eq!(
        overlays.handle_escape(
            crate::KeyContextFlags::MODAL_TRAPPED.union(crate::KeyContextFlags::IME_COMPOSING)
        ),
        EscapeOutcome::CancelIme
    );
    assert_eq!(overlays.len(), 1);

    assert!(navigator.unregister(old_target.live_node));
    navigator.register(remounted.clone(), crate::FocusPolicy::TabStop, None);
    let closed = overlays.handle_escape(crate::KeyContextFlags::MODAL_TRAPPED);
    let EscapeOutcome::Dismissed {
        kind: OverlayKind::ModalDialog,
        restore_focus: Some(saved),
    } = closed
    else {
        panic!("Escape should dismiss the modal and return its saved target");
    };
    assert_eq!(
        navigator.restore(&saved, window(), &overlays),
        Some(remounted)
    );
}

/// Skips passive tooltip entries while popping menu then modal overlays.
#[test]
fn nested_escape_pops_menu_then_modal_around_passive_tooltip() {
    let scope = ScopeId::from_raw((1_u64 << 32) | 10);
    let saved = target((1_u64 << 32) | 21, path(scope, "background"));
    let modal = DialogBase::new(FocusTrap::new(path(scope, "dialog")), Some(saved.clone()));
    let mut stack = OverlayStack::new();
    modal.open(&mut stack);
    assert!(ContextMenuBase::new().open(&mut stack, None));
    assert!(stack.push(OverlayKind::PassiveTooltip, None));
    assert_eq!(stack.len(), 3);

    let first = stack.handle_escape(crate::KeyContextFlags::OVERLAY_OPEN);
    assert!(matches!(
        first,
        EscapeOutcome::Dismissed {
            kind: OverlayKind::ContextMenu,
            ..
        }
    ));
    let second = stack.handle_escape(crate::KeyContextFlags::MODAL_TRAPPED);
    assert_eq!(
        second,
        EscapeOutcome::Dismissed {
            kind: OverlayKind::ModalDialog,
            restore_focus: Some(saved)
        }
    );
    assert_eq!(stack.len(), 1);
    assert!(stack.focus_trap().is_none());
}

/// Outside presses dismiss menus and preserve modal background blocking.
#[test]
fn outside_press_dismisses_menu_but_modal_blocks_background() {
    let scope = ScopeId::from_raw((1_u64 << 32) | 11);
    let mut stack = OverlayStack::new();
    let modal = DialogBase::new(FocusTrap::new(path(scope, "dialog")), None);
    modal.open(&mut stack);
    assert!(ContextMenuBase::new().open(&mut stack, None));
    assert_eq!(
        stack.outside_press(),
        crate::OutsidePressOutcome::Dismissed(OverlayKind::ContextMenu)
    );
    assert_eq!(
        stack.outside_press(),
        crate::OutsidePressOutcome::BlockedByModal
    );
}
