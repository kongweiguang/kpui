// @author kongweiguang

//! Allocation-bounded normalization of Win32 input payloads into platform events.

use super::WndProcContext;
use kpui_platform::{PlatformEvent, PointerButton};
use kpui_types::{Point, Px, WindowId};

/// Converts packed signed client coordinates to logical points at one display pixel per unit.
pub(super) fn point_from_lparam(lparam: isize) -> Point<Px> {
    let packed = lparam as u32;
    Point::new(
        Px((packed as u16 as i16) as f32),
        Px(((packed >> 16) as u16 as i16) as f32),
    )
}

/// Queues pointer movement for coalescing until the outer loop drains the event queue.
pub(super) fn queue_pointer(context: &WndProcContext, window: WindowId, lparam: isize) {
    context.queue_event(PlatformEvent::PointerMoved {
        window,
        position: point_from_lparam(lparam),
    });
}

/// Queues one normalized pointer-button edge with signed client coordinates.
pub(super) fn queue_pointer_button(
    context: &WndProcContext,
    window: WindowId,
    button: PointerButton,
    pressed: bool,
    lparam: isize,
) {
    context.queue_event(PlatformEvent::PointerButton {
        window,
        button,
        pressed,
        position: point_from_lparam(lparam),
    });
}

/// Queues pointer departure without dispatching application code in the callback.
pub(super) fn queue_pointer_left(context: &WndProcContext, window: WindowId) {
    context.queue_event(PlatformEvent::PointerLeft { window });
}

/// Queues native capture loss as a normalized lifecycle event.
pub(super) fn queue_capture_lost(context: &WndProcContext, window: WindowId) {
    context.queue_event(PlatformEvent::PointerCaptureLost { window });
}

/// Queues focus state for processing after the native callback returns.
pub(super) fn queue_focus(context: &WndProcContext, window: WindowId, focused: bool) {
    context.queue_event(PlatformEvent::Focused { window, focused });
}

/// Queues a virtual-key state without running bindings or reducers in the callback.
pub(super) fn queue_key(
    context: &WndProcContext,
    window: WindowId,
    virtual_key: usize,
    pressed: bool,
) {
    context.queue_event(PlatformEvent::KeyInput {
        window,
        virtual_key: virtual_key as u32,
        pressed,
        modifiers: 0,
    });
}

/// Reassembles UTF-16 surrogate pairs and queues exactly one valid scalar value.
pub(super) fn queue_char(context: &WndProcContext, window: WindowId, wparam: usize) {
    let unit = wparam as u16;
    if (0xd800..=0xdbff).contains(&unit) {
        context.set_pending_high_surrogate(window, unit);
        return;
    }
    let codepoint = if (0xdc00..=0xdfff).contains(&unit) {
        let Some((owner, high)) = context.take_pending_high_surrogate() else {
            return;
        };
        if owner != window {
            return;
        }
        0x1_0000 + (u32::from(high - 0xd800) << 10) + u32::from(unit - 0xdc00)
    } else {
        context.clear_pending_high_surrogate();
        u32::from(unit)
    };
    if let Some(character) = char::from_u32(codepoint) {
        context.queue_event(PlatformEvent::TextInput {
            window,
            text: character.to_string(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kpui_types::WindowId;
    use std::num::NonZeroU32;

    /// Verifies signed 16-bit coordinates and UTF-16 surrogate-pair reconstruction.
    #[test]
    fn input_helpers_keep_signed_positions_and_join_non_bmp_text() {
        let position = point_from_lparam((0xfffe_u32 | (0x0003_u32 << 16)) as isize);
        assert_eq!(position, Point::new(Px(-2.0), Px(3.0)));
        let context = WndProcContext::new();
        let window = WindowId::new(0, NonZeroU32::new(1).unwrap());
        queue_char(&context, window, 0xd83d);
        queue_char(&context, window, 0xde00);
        assert_eq!(
            context.pop_event(),
            Some(PlatformEvent::TextInput {
                window,
                text: "😀".to_owned()
            })
        );
    }
}
