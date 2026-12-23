// @author kongweiguang

use kpui_platform::PointerButton;
use kpui_types::{NodeId, WindowId};

use crate::{ButtonBase, CheckboxBase, CheckboxState, PointerOutcome};

/// Returns live generational handles used by one pointer test.
fn handles() -> (WindowId, NodeId) {
    (
        WindowId::from_raw((1_u64 << 32) | 1),
        NodeId::from_raw((1_u64 << 32) | 7),
    )
}

/// Counts only pointer outcomes that should dispatch `on_click`.
fn add_click(count: &mut usize, outcome: PointerOutcome) {
    if outcome.clicked {
        *count += 1;
    }
}

/// Cancels active capture on loss, modal occlusion, disablement, and unmount.
#[test]
fn pointer_capture_lost_and_unmount_auto_cancel() {
    let (window, owner) = handles();
    let mut clicks = 0;

    let mut lost = ButtonBase::new();
    assert!(
        lost.pointer_down(window, owner, PointerButton::Primary, true)
            .is_some()
    );
    assert!(lost.is_active());
    let lost_result = lost.pointer_capture_lost(window);
    add_click(&mut clicks, lost_result);
    assert!(lost_result.cancelled);
    assert!(!lost.is_active());

    let mut occluded = ButtonBase::new();
    assert!(
        occluded
            .pointer_down(window, owner, PointerButton::Primary, true)
            .is_some()
    );
    let occlusion_result = occluded.set_modal_occluded(true);
    add_click(&mut clicks, occlusion_result);
    assert!(occlusion_result.cancelled);
    assert!(!occluded.is_active());
    assert!(
        !occluded
            .accessible_meta("occluded")
            .states
            .contains(crate::AccessibleStates::ACTIVE)
    );

    let mut disabled = ButtonBase::new();
    assert!(
        disabled
            .pointer_down(window, owner, PointerButton::Primary, true)
            .is_some()
    );
    let disabled_result = disabled.set_disabled(true);
    add_click(&mut clicks, disabled_result);
    assert!(disabled_result.cancelled);
    assert!(!disabled.is_active());

    let mut unmounted = ButtonBase::new();
    assert!(
        unmounted
            .pointer_down(window, owner, PointerButton::Primary, true)
            .is_some()
    );
    let unmount_result = unmounted.unmount(owner);
    add_click(&mut clicks, unmount_result);
    assert!(unmount_result.cancelled);
    assert!(!unmounted.is_active());
    assert_eq!(clicks, 0);
}

/// Keeps checkbox states mutually exclusive across all supported values.
#[test]
fn checkbox_state_updates_checked_and_mixed_semantics() {
    let mut checkbox = CheckboxBase::new();
    for (state, checked, mixed) in [
        (CheckboxState::Unchecked, false, false),
        (CheckboxState::Checked, true, false),
        (CheckboxState::Mixed, false, true),
    ] {
        checkbox.set_state(state);
        assert_eq!(checkbox.is_checked(), checked);
        assert_eq!(checkbox.is_mixed(), mixed);
    }
}

/// Moving out before release clears active state without dispatching a click.
#[test]
fn move_out_then_release_cancels_without_click() {
    let (window, owner) = handles();
    let mut button = ButtonBase::new();
    let mut clicks = 0;
    assert!(
        button
            .pointer_down(window, owner, PointerButton::Primary, true)
            .is_some()
    );
    button.pointer_move(false);
    let outcome = button.pointer_up(PointerButton::Primary, false);
    add_click(&mut clicks, outcome);
    assert!(outcome.released);
    assert!(outcome.cancelled);
    assert!(!button.is_active());
    assert_eq!(clicks, 0);
}

/// Disabled controls keep hover semantics available for descriptive feedback.
#[test]
fn disabled_button_preserves_hover_without_capture() {
    let (window, owner) = handles();
    let mut button = ButtonBase::new();
    let _ = button.set_disabled(true);
    button.pointer_move(true);
    assert!(button.is_hovered());
    assert!(
        button
            .pointer_down(window, owner, PointerButton::Primary, true)
            .is_none()
    );
}
