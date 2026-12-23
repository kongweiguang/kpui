// @author kongweiguang

//! UI-thread IMM32 snapshot cache, coordinate projection, and commit filtering.

#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "This submodule contains the isolated IMM32 FFI calls"
)]
#[path = "ime_win32/native.rs"]
mod native;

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
    target: CommittedImeSlot,
    commits: CommitDeduplicator,
}

impl Win32ImeBridge {
    /// Activates one raw session handle and clears the previous target geometry.
    pub fn activate(&mut self, session_id: u64) {
        if session_id != 0 && self.active_session_id != Some(session_id) {
            self.target.clear();
            self.active_session_id = Some(session_id);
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
        self.last_cancelled_session_id = Some(session_id);
        self.cancel_request_count = self.cancel_request_count.saturating_add(1);
        self.target.clear();
        true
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
mod tests {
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
}
