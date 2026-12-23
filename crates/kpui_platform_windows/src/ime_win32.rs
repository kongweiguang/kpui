// @author kongweiguang

//! UI-thread IMM32 snapshot cache, coordinate projection, and commit filtering.

#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "This submodule contains the isolated IMM32 FFI calls"
)]
#[path = "ime_win32/native.rs"]
mod native;

#[cfg(windows)]
#[path = "ime_win32/native_session.rs"]
mod native_session;

#[allow(
    unsafe_code,
    reason = "Clipboard FFI is isolated from the safe IME state machine"
)]
#[path = "ime_win32/clipboard.rs"]
mod clipboard;

pub use clipboard::ClipboardError;
#[cfg(windows)]
pub use clipboard::{read_text as read_clipboard_text, write_text as write_clipboard_text};

use core::cell::Cell;
use kpui_types::{DevicePx, ImeTargetSnapshot, Point, Rect, Revision, ScaleFactor};

/// Two-slot UI-thread cache that keeps the last committed target as a query fallback.
#[derive(Debug, Default)]
pub struct CommittedImeSlot {
    current: Cell<Option<ImeTargetSnapshot>>,
    previous_fallback: Cell<Option<ImeTargetSnapshot>>,
}

impl CommittedImeSlot {
    /// Creates empty snapshot slots without heap storage or synchronization primitives.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            current: Cell::new(None),
            previous_fallback: Cell::new(None),
        }
    }

    /// Publishes a new immutable target and retains the preceding one for transient query fallback.
    pub fn commit(&self, snapshot: ImeTargetSnapshot) {
        let previous = self.current.get().or_else(|| self.previous_fallback.get());
        self.previous_fallback.set(previous);
        self.current.set(Some(snapshot));
    }

    /// Returns the latest committed target by value.
    #[must_use]
    pub fn current(&self) -> Option<ImeTargetSnapshot> {
        self.current.get()
    }

    /// Returns the previous target retained for a transient synchronous platform query.
    #[must_use]
    pub fn previous_fallback(&self) -> Option<ImeTargetSnapshot> {
        self.previous_fallback.get()
    }

    /// Returns the latest target or its immediately preceding committed fallback.
    #[must_use]
    pub fn current_or_fallback(&self) -> Option<ImeTargetSnapshot> {
        self.current.get().or_else(|| self.previous_fallback.get())
    }

    /// Retires only the current target while preserving the previous geometry as query fallback.
    pub fn clear_current(&self) {
        self.current.set(None);
    }

    /// Drops both geometry generations when focus ownership or the HWND ends.
    pub fn clear(&self) {
        self.current.set(None);
        self.previous_fallback.set(None);
    }
}

/// Virtual-desktop physical pixel rectangles used by IMM32 candidate placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProjectedImeRects {
    composition_rect: Rect<DevicePx>,
    caret_rect: Rect<DevicePx>,
}

impl ProjectedImeRects {
    /// Returns the composition exclusion rectangle in screen physical pixels.
    #[must_use]
    pub const fn composition_rect(self) -> Rect<DevicePx> {
        self.composition_rect
    }

    /// Returns the active caret rectangle in screen physical pixels.
    #[must_use]
    pub const fn caret_rect(self) -> Rect<DevicePx> {
        self.caret_rect
    }
}

/// Projects client-logical rectangles to the virtual desktop at the current origin and DPI.
#[must_use]
pub fn project_to_screen(
    snapshot: ImeTargetSnapshot,
    client_screen_origin: Point<DevicePx>,
    scale: ScaleFactor,
) -> ProjectedImeRects {
    ProjectedImeRects {
        composition_rect: project_rect(snapshot.composition_rect(), client_screen_origin, scale),
        caret_rect: project_rect(snapshot.caret_rect(), client_screen_origin, scale),
    }
}

/// Deduplicates adjacent duplicate result-string notifications without owning text storage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CommitDeduplicator {
    last: Option<CommitFingerprint>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CommitFingerprint {
    session_id: u64,
    revision: Revision,
    utf8_digest: u64,
    utf8_len: usize,
}

impl CommitDeduplicator {
    /// Accepts a commit unless its session, revision, digest, and byte length match the last one.
    pub fn accept(&mut self, session_id: u64, revision: Revision, text: &str) -> bool {
        let fingerprint = CommitFingerprint {
            session_id,
            revision,
            utf8_digest: digest_utf8(text),
            utf8_len: text.len(),
        };
        if self.last == Some(fingerprint) {
            return false;
        }
        self.last = Some(fingerprint);
        true
    }

    /// Starts a new native notification burst after the message queue has drained.
    pub fn reset_burst(&mut self) {
        self.last = None;
    }
}

/// Platform-independent IME lifecycle and message gate shared by native and headless builds.
#[derive(Debug, Default)]
pub struct Win32ImeBridge {
    active_session_id: Option<u64>,
    last_cancelled_session_id: Option<u64>,
    cancel_request_count: u64,
    composition_active: bool,
    composition_cursor_utf16: Option<usize>,
    target: CommittedImeSlot,
    commits: CommitDeduplicator,
}

impl Win32ImeBridge {
    /// Activates one raw session handle and clears the previous target geometry.
    pub fn activate(&mut self, session_id: u64) {
        if session_id != 0 && self.active_session_id != Some(session_id) {
            self.target.clear();
            self.active_session_id = Some(session_id);
            self.composition_active = false;
            self.composition_cursor_utf16 = None;
            self.commits.reset_burst();
        }
    }

    /// Checks whether a queued native message belongs to the active session.
    #[must_use]
    pub const fn accepts_message(&self, session_id: u64) -> bool {
        matches!(self.active_session_id, Some(current) if current == session_id)
    }

    /// Publishes geometry only when its embedded session still owns this bridge.
    pub fn set_target(&self, snapshot: ImeTargetSnapshot) -> bool {
        if !snapshot.is_valid_finite()
            || snapshot.ime_session_id() == 0
            || !self.accepts_message(snapshot.ime_session_id())
        {
            return false;
        }
        self.target.commit(snapshot);
        true
    }

    /// Returns the current committed geometry or the retained query fallback.
    #[must_use]
    pub fn target(&self) -> Option<ImeTargetSnapshot> {
        self.target.current_or_fallback()
    }

    /// Reprojects committed geometry after a scroll, move, or DPI transition.
    #[must_use]
    pub fn projected_target(
        &self,
        client_screen_origin: Point<DevicePx>,
        scale: ScaleFactor,
    ) -> Option<ProjectedImeRects> {
        self.target()
            .map(|snapshot| project_to_screen(snapshot, client_screen_origin, scale))
    }

    /// Starts a composition burst and resets only its duplicate-result fingerprint.
    pub fn begin_composition(&mut self, session_id: u64) -> bool {
        if !self.accepts_message(session_id) {
            return false;
        }
        self.commits.reset_burst();
        self.composition_active = true;
        self.composition_cursor_utf16 = None;
        true
    }

    /// Stores the IMM32 caret offset as a UTF-16 code-unit index for the active session.
    pub fn set_composition_cursor(&mut self, session_id: u64, cursor_utf16: usize) -> bool {
        if !self.accepts_message(session_id) || !self.composition_active {
            return false;
        }
        self.composition_cursor_utf16 = Some(cursor_utf16);
        true
    }

    /// Clears preedit cursor state after commit, cancellation, or `WM_IME_ENDCOMPOSITION`.
    pub fn end_composition(&mut self, session_id: u64) -> bool {
        if !self.accepts_message(session_id) {
            return false;
        }
        self.composition_active = false;
        self.composition_cursor_utf16 = None;
        true
    }

    /// Returns the current IMM32 preedit caret offset, if one was reported.
    #[must_use]
    pub const fn composition_cursor_utf16(&self) -> Option<usize> {
        self.composition_cursor_utf16
    }

    /// Accepts only current-session commits and rejects duplicate native result notifications.
    pub fn accept_commit(&mut self, session_id: u64, revision: Revision, text: &str) -> bool {
        self.accepts_message(session_id) && self.commits.accept(session_id, revision, text)
    }

    /// Ends a matching session and records one `CPS_CANCEL` request for the native adapter.
    pub fn on_focus_lost(&mut self, session_id: u64) -> bool {
        self.teardown_session(session_id)
    }

    /// Ends a matching session before its native window is destroyed.
    pub fn on_window_destroyed(&mut self, session_id: u64) -> bool {
        self.teardown_session(session_id)
    }

    /// Ends a matching session before an external document edit invalidates its message stream.
    pub fn on_external_edit(&mut self, session_id: u64) -> bool {
        self.teardown_session(session_id)
    }

    /// Returns the last session whose teardown requested IMM32 cancellation.
    #[must_use]
    pub const fn last_cancelled_session_id(&self) -> Option<u64> {
        self.last_cancelled_session_id
    }

    /// Returns how many matching teardown paths requested `CPS_CANCEL`.
    #[must_use]
    pub const fn cancel_request_count(&self) -> u64 {
        self.cancel_request_count
    }

    /// Cancels a matching composition through IMM32 and rejects stale teardown calls first.
    #[cfg(windows)]
    pub fn focus_lost_native(
        &mut self,
        hwnd: windows_sys::Win32::Foundation::HWND,
        id: u64,
    ) -> bool {
        self.on_focus_lost(id) && native::cancel_composition(hwnd)
    }

    /// Cancels a matching composition before native window destruction.
    #[cfg(windows)]
    pub fn window_destroyed_native(
        &mut self,
        hwnd: windows_sys::Win32::Foundation::HWND,
        id: u64,
    ) -> bool {
        self.on_window_destroyed(id) && native::cancel_composition(hwnd)
    }

    /// Cancels a matching composition before an external edit invalidates its message stream.
    #[cfg(windows)]
    pub fn external_edit_native(
        &mut self,
        hwnd: windows_sys::Win32::Foundation::HWND,
        id: u64,
    ) -> bool {
        self.on_external_edit(id) && native::cancel_composition(hwnd)
    }

    /// Positions both IMM32 windows from the latest committed target and current screen transform.
    #[cfg(windows)]
    pub fn set_target_native(
        &self,
        hwnd: windows_sys::Win32::Foundation::HWND,
        session_id: u64,
        client_screen_origin: Point<DevicePx>,
        scale: ScaleFactor,
    ) -> bool {
        if !self.accepts_message(session_id) {
            return false;
        }
        let Some(snapshot) = self.target.current() else {
            return false;
        };
        native::set_target(
            hwnd,
            project_to_screen(snapshot, client_screen_origin, scale),
            client_screen_origin,
        )
    }

    /// Records teardown only for the currently owned session, so delayed messages have no effect.
    fn teardown_session(&mut self, session_id: u64) -> bool {
        if !self.accepts_message(session_id) {
            return false;
        }
        self.active_session_id = None;
        self.composition_active = false;
        self.composition_cursor_utf16 = None;
        self.last_cancelled_session_id = Some(session_id);
        self.cancel_request_count = self.cancel_request_count.saturating_add(1);
        self.target.clear();
        true
    }
}

#[cfg(windows)]
/// Publishes the active immutable target used by native IME messages for one HWND.
pub fn publish_native_target(
    hwnd: windows_sys::Win32::Foundation::HWND,
    snapshot: ImeTargetSnapshot,
) -> bool {
    native_session::publish_target(hwnd, snapshot)
}

#[cfg(windows)]
/// Cancels the native composition and retires its target before external text replacement.
pub fn cancel_native_session(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    native_session::cancel_session(hwnd)
}

#[cfg(windows)]
/// Reprojects candidate and composition windows after a move or DPI transition.
pub(crate) fn reposition_native(hwnd: windows_sys::Win32::Foundation::HWND, scale: ScaleFactor) {
    native_session::reposition(hwnd, scale);
}

#[cfg(windows)]
/// Reprojects candidate and composition windows using the HWND's current DPI.
pub(crate) fn reposition_native_current(hwnd: windows_sys::Win32::Foundation::HWND) {
    reposition_native(hwnd, crate::modal_pump::scale_factor_for_window(hwnd));
}

#[cfg(windows)]
/// Cancels preedit on focus loss and returns the event that clears runtime composition state.
pub(crate) fn cancel_on_focus_loss(
    hwnd: windows_sys::Win32::Foundation::HWND,
    window: kpui_types::WindowId,
) -> Option<kpui_platform::PlatformEvent> {
    cancel_native_session(hwnd).then_some(kpui_platform::PlatformEvent::ImeComposition {
        window,
        composition: String::new(),
    })
}

#[cfg(windows)]
/// Routes IMM32 output synchronously while deferring only normalized events to the outer loop.
pub(crate) fn route_native_message(
    hwnd: windows_sys::Win32::Foundation::HWND,
    window: kpui_types::WindowId,
    message: u32,
    flags: isize,
    mut queue: impl FnMut(kpui_platform::PlatformEvent),
) -> bool {
    let Some(events) = native_session::route_message(
        hwnd,
        window,
        message,
        flags as u32,
        crate::modal_pump::scale_factor_for_window(hwnd),
    ) else {
        return false;
    };
    for event in events {
        queue(event);
    }
    true
}

/// Decodes a signed Win32 wheel delta while preserving the message's physical scroll axis.
#[must_use]
pub(crate) fn decode_native_wheel(message: u32, wparam: usize) -> Option<Point<kpui_types::Px>> {
    let delta = ((wparam >> 16) as u16 as i16) as f32;
    match message {
        0x020a => Some(Point::new(kpui_types::Px(0.0), kpui_types::Px(delta))),
        0x020e => Some(Point::new(kpui_types::Px(delta), kpui_types::Px(0.0))),
        _ => None,
    }
}

/// Projects one logical rectangle by snapping shared edges before deriving physical dimensions.
fn project_rect(
    rect: Rect<kpui_types::Px>,
    origin: Point<DevicePx>,
    scale: ScaleFactor,
) -> Rect<DevicePx> {
    let left = add_origin(origin.x, snap_edge(rect.origin.x.0, scale));
    let top = add_origin(origin.y, snap_edge(rect.origin.y.0, scale));
    let right = add_origin(origin.x, snap_edge(rect.max_x(), scale));
    let bottom = add_origin(origin.y, snap_edge(rect.max_y(), scale));
    Rect {
        origin: Point::new(left, top),
        size: kpui_types::Size::new(
            DevicePx(right.0.saturating_sub(left.0).max(0)),
            DevicePx(bottom.0.saturating_sub(top.0).max(0)),
        ),
    }
}

/// Applies the shared floor-of-edge-plus-half physical pixel rounding rule.
fn snap_edge(logical: f32, scale: ScaleFactor) -> DevicePx {
    let physical = (f64::from(logical) * scale.value() + 0.5).floor();
    if physical.is_nan() {
        DevicePx(0)
    } else if physical <= f64::from(i32::MIN) {
        DevicePx(i32::MIN)
    } else if physical >= f64::from(i32::MAX) {
        DevicePx(i32::MAX)
    } else {
        DevicePx(physical as i32)
    }
}

/// Adds the screen client origin while keeping malformed extreme geometry bounded.
fn add_origin(origin: DevicePx, offset: DevicePx) -> DevicePx {
    DevicePx(origin.0.saturating_add(offset.0))
}

/// Computes a stable no-allocation FNV-1a digest for one UTF-8 commit payload.
fn digest_utf8(text: &str) -> u64 {
    text.as_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
        })
}

#[cfg(test)]
#[path = "ime_win32/tests.rs"]
mod tests;
