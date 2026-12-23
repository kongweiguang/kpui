// @author kongweiguang

//! IMM32 state, projection, and deduplication regression tests.

use super::*;

/// Verifies duplicate result text is rejected only inside the same session revision burst.
#[test]
fn duplicate_composition_commit_is_deduplicated() {
    let mut bridge = Win32ImeBridge::default();
    bridge.activate(17);
    assert!(bridge.accept_commit(17, Revision::INITIAL, "新值"));
    assert!(!bridge.accept_commit(17, Revision::INITIAL, "新值"));
    assert!(bridge.accept_commit(17, Revision::INITIAL.next(), "新值"));
    assert!(!bridge.accept_commit(16, Revision::INITIAL, "old"));
}

/// Reprojects unchanged client geometry at moved origins and three fractional DPI scales.
#[test]
fn candidate_window_projection_tracks_move_and_dpi_scale() {
    let snapshot = ImeTargetSnapshot::new(
        9,
        Rect::from_xywh(10.0, 20.0, 8.0, 4.0),
        Rect::from_xywh(12.0, 22.0, 1.0, 2.0),
        Revision::INITIAL,
    );
    let origin = Point::new(DevicePx(100), DevicePx(50));
    let one = project_to_screen(snapshot, origin, ScaleFactor::STANDARD_1X);
    assert_eq!(one.composition_rect(), device_rect(110, 70, 8, 4));

    let one_twenty_five = project_to_screen(
        snapshot,
        origin,
        ScaleFactor::new(1.25).expect("scale is valid"),
    );
    assert_eq!(
        one_twenty_five.composition_rect(),
        device_rect(113, 75, 10, 5)
    );

    let moved = project_to_screen(
        snapshot,
        Point::new(DevicePx(320), DevicePx(-40)),
        ScaleFactor::new(1.5).expect("scale is valid"),
    );
    assert_eq!(moved.composition_rect(), device_rect(335, -10, 12, 6));
}

/// Covers pinyin preedit, DPI and move projection, cancellation, and one committed result.
#[test]
fn pinyin_preedit_move_cancel_and_single_commit() {
    let mut bridge = Win32ImeBridge::default();
    bridge.activate(42);
    let target = ImeTargetSnapshot::new(
        42,
        Rect::from_xywh(10.0, 20.0, 80.0, 24.0),
        Rect::from_xywh(18.0, 22.0, 1.0, 18.0),
        Revision::INITIAL,
    );
    assert!(bridge.set_target(target));
    assert!(bridge.begin_composition(42));
    assert!(bridge.set_composition_cursor(42, "nihao".encode_utf16().count()));
    assert_eq!(bridge.composition_cursor_utf16(), Some(5));

    let first = bridge.projected_target(
        Point::new(DevicePx(100), DevicePx(50)),
        ScaleFactor::new(1.25).expect("scale is valid"),
    );
    let moved = bridge.projected_target(
        Point::new(DevicePx(320), DevicePx(-40)),
        ScaleFactor::new(1.5).expect("scale is valid"),
    );
    assert_eq!(
        first.map(ProjectedImeRects::caret_rect),
        Some(device_rect(123, 78, 1, 22))
    );
    assert_eq!(
        moved.map(ProjectedImeRects::caret_rect),
        Some(device_rect(347, -7, 2, 27))
    );

    assert!(bridge.end_composition(42));
    assert_eq!(bridge.composition_cursor_utf16(), None);
    assert!(bridge.begin_composition(42));
    assert!(bridge.accept_commit(42, Revision::INITIAL, "你好"));
    assert!(!bridge.accept_commit(42, Revision::INITIAL, "你好"));
    assert!(bridge.on_focus_lost(42));
    assert!(!bridge.accepts_message(42));
}

/// Decodes signed vertical and horizontal Win32 deltas without losing their message axis.
#[test]
fn mouse_wheel_messages_preserve_signed_vertical_and_horizontal_axes() {
    let negative = (u16::from_ne_bytes((-120_i16).to_ne_bytes()) as usize) << 16;
    let positive = (240_usize) << 16;
    assert_eq!(
        decode_native_wheel(0x020a, negative),
        Some(Point::new(kpui_types::Px(0.0), kpui_types::Px(-120.0)))
    );
    assert_eq!(
        decode_native_wheel(0x020e, positive),
        Some(Point::new(kpui_types::Px(240.0), kpui_types::Px(0.0)))
    );
    assert_eq!(decode_native_wheel(0x0200, positive), None);
}

/// Rejects stale lifecycle notifications and records the one required `CPS_CANCEL` request.
#[test]
fn focus_loss_tears_down_only_the_current_ime_session() {
    let mut bridge = Win32ImeBridge::default();
    bridge.activate(21);
    assert!(bridge.on_focus_lost(21));
    assert_eq!(bridge.last_cancelled_session_id(), Some(21));
    assert_eq!(bridge.cancel_request_count(), 1);
    assert!(!bridge.accepts_message(21));
    assert!(!bridge.on_focus_lost(21));
    assert_eq!(bridge.cancel_request_count(), 1);
}

/// Keeps a previous committed target for transient queries and clears it on teardown.
#[test]
fn committed_slot_uses_two_copyable_snapshots() {
    let slot = CommittedImeSlot::new();
    let first = ImeTargetSnapshot::new(
        1,
        Rect::from_xywh(0.0, 0.0, 4.0, 4.0),
        Rect::from_xywh(1.0, 1.0, 1.0, 2.0),
        Revision::INITIAL,
    );
    let second = ImeTargetSnapshot::new(
        1,
        Rect::from_xywh(2.0, 0.0, 4.0, 4.0),
        Rect::from_xywh(3.0, 1.0, 1.0, 2.0),
        Revision::INITIAL.next(),
    );
    slot.commit(first);
    slot.commit(second);
    assert_eq!(slot.previous_fallback(), Some(first));
    slot.clear_current();
    assert_eq!(slot.current_or_fallback(), Some(first));
    slot.commit(second);
    assert_eq!(slot.current(), Some(second));
    assert_eq!(slot.previous_fallback(), Some(first));
    slot.clear();
    assert_eq!(slot.current_or_fallback(), None);
}

/// Clears the active bridge on external edits and window destruction, rejecting late messages.
#[test]
fn external_edit_and_window_destruction_end_only_matching_sessions() {
    let mut bridge = Win32ImeBridge::default();
    bridge.activate(31);
    assert!(!bridge.on_external_edit(30));
    assert!(bridge.accepts_message(31));
    assert!(bridge.on_external_edit(31));
    assert!(!bridge.accepts_message(31));

    bridge.activate(32);
    assert!(bridge.on_window_destroyed(32));
    assert!(!bridge.accepts_message(32));
    assert_eq!(bridge.last_cancelled_session_id(), Some(32));
    assert_eq!(bridge.cancel_request_count(), 2);
}

/// Constructs an integral physical rectangle for projection assertions.
fn device_rect(x: i32, y: i32, width: i32, height: i32) -> Rect<DevicePx> {
    Rect {
        origin: Point::new(DevicePx(x), DevicePx(y)),
        size: kpui_types::Size::new(DevicePx(width), DevicePx(height)),
    }
}
