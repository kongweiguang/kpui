// @author kongweiguang

//! HWND-scoped IMM32 session state used only by the synchronous Win32 callback path.

use super::native;
use super::{Win32ImeBridge, project_to_screen};
use kpui_platform::PlatformEvent;
use kpui_types::{ImeTargetSnapshot, ScaleFactor, WindowId};
use std::cell::RefCell;
use std::collections::HashMap;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION,
};

thread_local! {
    static NATIVE_SESSIONS: RefCell<HashMap<isize, Win32ImeBridge>> = RefCell::new(HashMap::new());
}

/// Publishes the latest committed target and immediately positions an active native session.
pub(super) fn publish_target(hwnd: HWND, snapshot: ImeTargetSnapshot) -> bool {
    let replacing = NATIVE_SESSIONS.with_borrow(|sessions| {
        sessions
            .get(&(hwnd as isize))
            .and_then(Win32ImeBridge::target)
            .is_some_and(|previous| previous.ime_session_id() != snapshot.ime_session_id())
    });
    if replacing {
        let _ = cancel_session(hwnd);
    }
    let key = hwnd as isize;
    let accepted = NATIVE_SESSIONS.with_borrow_mut(|sessions| {
        let bridge = sessions.entry(key).or_default();
        if !bridge.accepts_message(snapshot.ime_session_id()) {
            bridge.activate(snapshot.ime_session_id());
        }
        bridge.set_target(snapshot)
    });
    if accepted {
        reposition(hwnd, crate::modal_pump::scale_factor_for_window(hwnd));
    }
    accepted
}

/// Applies the current target at the HWND's latest screen origin and scale factor.
pub(super) fn reposition(hwnd: HWND, scale: ScaleFactor) {
    let snapshot = NATIVE_SESSIONS.with_borrow(|sessions| {
        sessions
            .get(&(hwnd as isize))
            .and_then(Win32ImeBridge::target)
    });
    let (Some(snapshot), Some(client_origin)) = (snapshot, native::client_screen_origin(hwnd))
    else {
        return;
    };
    let target = project_to_screen(snapshot, client_origin, scale);
    let _ = native::set_target(hwnd, target, client_origin);
}

/// Handles start, update, and end notifications without running application code in `WndProc`.
pub(super) fn route_message(
    hwnd: HWND,
    window: WindowId,
    message: u32,
    flags: u32,
    scale: ScaleFactor,
) -> Option<Vec<PlatformEvent>> {
    match message {
        WM_IME_STARTCOMPOSITION => start_composition(hwnd, scale),
        WM_IME_COMPOSITION => update_composition(hwnd, window, flags, scale),
        WM_IME_ENDCOMPOSITION => end_composition(hwnd, window),
        _ => None,
    }
}

/// Resets duplicate-result state and repositions both native IME windows before preedit begins.
fn start_composition(hwnd: HWND, scale: ScaleFactor) -> Option<Vec<PlatformEvent>> {
    let started = with_bridge(hwnd, |bridge| {
        bridge
            .target()
            .map(|snapshot| bridge.begin_composition(snapshot.ime_session_id()))
            .unwrap_or(false)
    });
    if started != Some(true) {
        return None;
    }
    reposition(hwnd, scale);
    Some(Vec::new())
}

/// Copies preedit, UTF-16 caret position, and result text from the active HIMC.
fn update_composition(
    hwnd: HWND,
    window: WindowId,
    flags: u32,
    scale: ScaleFactor,
) -> Option<Vec<PlatformEvent>> {
    let snapshot = with_bridge(hwnd, |bridge| bridge.target())??;
    let update = native::read_composition(hwnd, flags).ok()?;
    reposition(hwnd, scale);
    let events = with_bridge(hwnd, |bridge| {
        events_for_update(bridge, window, snapshot, update)
    })?;
    Some(events)
}

/// Converts one validated IMM32 snapshot into one preedit event and at most one result event.
fn events_for_update(
    bridge: &mut Win32ImeBridge,
    window: WindowId,
    snapshot: ImeTargetSnapshot,
    update: native::NativeCompositionUpdate,
) -> Vec<PlatformEvent> {
    if let Some(cursor) = update.cursor_utf16 {
        let _ = bridge.set_composition_cursor(snapshot.ime_session_id(), cursor);
    }
    let mut events = Vec::with_capacity(2);
    if let Some(result) = update.result.filter(|text| !text.is_empty())
        && bridge.accept_commit(snapshot.ime_session_id(), snapshot.revision(), &result)
    {
        events.push(PlatformEvent::TextInput {
            window,
            text: result,
        });
    }
    if let Some(preedit) = update.preedit {
        events.push(PlatformEvent::ImeComposition {
            window,
            composition: preedit,
        });
    }
    events
}

/// Clears the preedit marker while retaining the target for the next composition burst.
fn end_composition(hwnd: HWND, window: WindowId) -> Option<Vec<PlatformEvent>> {
    let snapshot = with_bridge(hwnd, |bridge| bridge.target())??;
    with_bridge(hwnd, |bridge| {
        bridge.end_composition(snapshot.ime_session_id())
    })?;
    Some(vec![PlatformEvent::ImeComposition {
        window,
        composition: String::new(),
    }])
}

/// Cancels and removes the HWND session on focus loss or native destruction.
pub(super) fn cancel_session(hwnd: HWND) -> bool {
    let removed = NATIVE_SESSIONS.with_borrow_mut(|sessions| sessions.remove(&(hwnd as isize)));
    let Some(mut bridge) = removed else {
        return false;
    };
    let Some(snapshot) = bridge.target() else {
        return false;
    };
    let session_id = snapshot.ime_session_id();
    if !bridge.accepts_message(session_id) {
        return false;
    }
    let _ = bridge.focus_lost_native(hwnd, session_id);
    true
}

/// Borrows one HWND bridge only for an in-memory state transition.
fn with_bridge<T>(hwnd: HWND, operation: impl FnOnce(&mut Win32ImeBridge) -> T) -> Option<T> {
    NATIVE_SESSIONS.with_borrow_mut(|sessions| sessions.get_mut(&(hwnd as isize)).map(operation))
}

#[cfg(test)]
mod tests {
    use super::events_for_update;
    use crate::ime_win32::{Win32ImeBridge, native::NativeCompositionUpdate};
    use kpui_platform::PlatformEvent;
    use kpui_types::{ImeTargetSnapshot, Rect, Revision, WindowId};

    /// Preserves a pinyin preedit and deduplicates the committed Chinese result notification.
    #[test]
    fn pinyin_preedit_emits_one_result_for_duplicate_imm_notifications() {
        let window = WindowId::from_raw((1_u64 << 32) | 2);
        let snapshot = ImeTargetSnapshot::new(
            91,
            Rect::from_xywh(0.0, 0.0, 30.0, 20.0),
            Rect::from_xywh(4.0, 2.0, 1.0, 16.0),
            Revision::INITIAL,
        );
        let mut bridge = Win32ImeBridge::default();
        bridge.activate(91);
        assert!(bridge.set_target(snapshot));
        assert!(bridge.begin_composition(91));

        let preedit = events_for_update(
            &mut bridge,
            window,
            snapshot,
            NativeCompositionUpdate {
                preedit: Some("nihao".to_owned()),
                result: None,
                cursor_utf16: Some(5),
            },
        );
        assert_eq!(
            preedit,
            vec![PlatformEvent::ImeComposition {
                window,
                composition: "nihao".to_owned(),
            }]
        );
        let result = NativeCompositionUpdate {
            preedit: Some(String::new()),
            result: Some("你好".to_owned()),
            cursor_utf16: Some(0),
        };
        let first = events_for_update(&mut bridge, window, snapshot, result.clone());
        let duplicate = events_for_update(&mut bridge, window, snapshot, result);
        assert_eq!(
            first,
            vec![
                PlatformEvent::TextInput {
                    window,
                    text: "你好".to_owned(),
                },
                PlatformEvent::ImeComposition {
                    window,
                    composition: String::new(),
                },
            ]
        );
        assert_eq!(
            duplicate,
            vec![PlatformEvent::ImeComposition {
                window,
                composition: String::new(),
            }]
        );
    }
}
