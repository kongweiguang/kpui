// @author kongweiguang

//! Allocation-bounded normalization of Win32 input payloads into platform events.

use super::WndProcContext;
use kpui_platform::{PlatformEvent, PointerButton};
use kpui_types::{Point, Px, ScaleFactor, WindowId};

/// Converts packed signed client coordinates to logical points at one display pixel per unit.
pub(super) fn point_from_lparam(lparam: isize) -> Point<Px> {
    point_from_lparam_at_scale(lparam, ScaleFactor::STANDARD_1X)
}

/// Converts packed physical client coordinates to logical points using the active window scale.
fn point_from_lparam_at_scale(lparam: isize, scale: ScaleFactor) -> Point<Px> {
    let packed = lparam as u32;
    let inverse_scale = (1.0 / scale.value()) as f32;
    Point::new(
        Px((packed as u16 as i16) as f32 * inverse_scale),
        Px(((packed >> 16) as u16 as i16) as f32 * inverse_scale),
    )
}

/// Reads the active DPI from the generation-checked native binding when it is available.
fn scale_factor_for_window(context: &WndProcContext, window: WindowId) -> ScaleFactor {
    let handle = context
        .arena
        .try_lock()
        .ok()
        .and_then(|arena| arena.native_handle(window).ok().flatten());
    handle.map_or(ScaleFactor::STANDARD_1X, |hwnd| {
        crate::modal_pump::scale_factor_for_window(hwnd as _)
    })
}

/// The four Win32 modifiers read from `GetKeyState` for one callback.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ModifierKeys {
    shift: bool,
    control: bool,
    alt: bool,
    meta: bool,
}

/// Builds real Win32 modifier bits from the current UI-thread key state.
fn modifier_flags(keys: ModifierKeys) -> u16 {
    u16::from(keys.shift)
        | (u16::from(keys.control) << 1)
        | (u16::from(keys.alt) << 2)
        | (u16::from(keys.meta) << 3)
}

/// Reads whether one virtual key is currently down on the callback thread.
fn key_is_down(virtual_key: i32) -> bool {
    // SAFETY: GetKeyState accepts a virtual-key code and reads the current UI-thread key state.
    unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(virtual_key) < 0 }
}

/// Reads Shift, Ctrl, Alt, and either Windows key from Win32's current keyboard state.
fn current_modifiers() -> u16 {
    modifier_flags(ModifierKeys {
        shift: key_is_down(0x10),
        control: key_is_down(0x11),
        alt: key_is_down(0x12),
        meta: key_is_down(0x5b) || key_is_down(0x5c),
    })
}

/// Queues pointer movement after converting physical client pixels to logical pixels.
pub(super) fn queue_pointer(context: &WndProcContext, window: WindowId, lparam: isize) {
    context.queue_event(PlatformEvent::PointerMoved {
        window,
        position: point_from_lparam_at_scale(lparam, scale_factor_for_window(context, window)),
    });
}

/// Queues one normalized pointer-button edge with DPI-adjusted signed client coordinates.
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
        position: point_from_lparam_at_scale(lparam, scale_factor_for_window(context, window)),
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

/// Queues a virtual-key state with real Shift, Ctrl, Alt, and Meta modifiers.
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
        modifiers: current_modifiers(),
    });
}

/// Queues a wheel delta, mapping Shift+wheel to the horizontal axis.
#[allow(
    dead_code,
    reason = "The Win32 message-table call site is explicitly outside this work package."
)]
pub(super) fn queue_wheel(context: &WndProcContext, window: WindowId, wparam: usize) {
    context.queue_event(PlatformEvent::PointerWheel {
        window,
        delta: wheel_delta_from_wparam(wparam, current_modifiers()),
    });
}

/// Normalizes the signed Win32 wheel delta and applies the Shift horizontal-scroll convention.
fn wheel_delta_from_wparam(wparam: usize, modifiers: u16) -> Point<Px> {
    let delta = ((wparam >> 16) as u16 as i16) as f32;
    if modifiers & 1 != 0 {
        Point::new(Px(delta), Px(0.0))
    } else {
        Point::new(Px(0.0), Px(delta))
    }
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
    use kpui_types::ScaleFactor;
    use std::num::NonZeroU32;

    /// Verifies signed coordinates, fractional DPI, modifier bits, wheel axes, and UTF-16 pairing.
    #[test]
    fn input_helpers_normalize_dpi_modifiers_wheel_and_non_bmp_text() {
        let physical = (150_u32 | (75_u32 << 16)) as isize;
        let scale = ScaleFactor::new(1.5).unwrap();
        assert_eq!(
            point_from_lparam_at_scale(physical, scale),
            Point::new(Px(100.0), Px(50.0))
        );
        let signed = (0xfffe_u32 | (0x0003_u32 << 16)) as isize;
        assert_eq!(point_from_lparam(signed), Point::new(Px(-2.0), Px(3.0)));
        assert_eq!(
            modifier_flags(ModifierKeys {
                shift: true,
                control: true,
                alt: true,
                meta: true,
            }),
            0b1111
        );
        assert_eq!(
            modifier_flags(ModifierKeys {
                shift: false,
                control: true,
                alt: false,
                meta: true,
            }),
            0b1010
        );
        assert_eq!(
            wheel_delta_from_wparam((120_u32 << 16) as usize, 0),
            Point::new(Px(0.0), Px(120.0))
        );
        assert_eq!(
            wheel_delta_from_wparam((120_u32 << 16) as usize, 1),
            Point::new(Px(120.0), Px(0.0))
        );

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
