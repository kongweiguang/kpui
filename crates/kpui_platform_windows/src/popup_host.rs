// @author kongweiguang

//! Popup host entry points and deterministic lifecycle model for non-Windows builds.

#[cfg(any(test, not(windows)))]
use kpui_platform::WindowId;
use kpui_platform::{PlatformError, PlatformPopupHost, PopupFrame, PopupId, PopupPlacementMode};
use kpui_types::{Point, Px, Rect};
#[cfg(any(test, not(windows)))]
use std::collections::HashMap;

/// Win32's no-activation mouse response returned by popup HWNDs.
pub(crate) const MA_NOACTIVATE_RESULT: isize = 3;

#[cfg(windows)]
#[path = "popup_host/win32.rs"]
mod win32;

#[cfg(windows)]
pub(crate) use win32::WindowsPopupHost;

/// Allocates monotonically unique popup IDs without reusing stale generations.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PopupIdAllocator {
    next_index: u32,
}

impl PopupIdAllocator {
    /// Issues a generation-one popup handle or reports exhausted 32-bit slots.
    pub(crate) fn allocate(&mut self) -> Result<PopupId, PlatformError> {
        let index = self.next_index;
        self.next_index = self
            .next_index
            .checked_add(1)
            .ok_or(PlatformError::BackendFailure("popup ID space exhausted"))?;
        Ok(PopupId::from_raw((1_u64 << 32) | u64::from(index)))
    }
}

/// Deterministic no-window popup implementation used by headless hosts and lifecycle tests.
#[cfg(any(test, not(windows)))]
#[derive(Debug, Default)]
pub(crate) struct HeadlessPopupHost {
    ids: PopupIdAllocator,
    frames: HashMap<PopupId, PopupFrame>,
}

#[cfg(any(test, not(windows)))]
impl HeadlessPopupHost {
    /// Removes every logical popup anchored to the closing parent window.
    #[cfg(not(windows))]
    pub(crate) fn hide_all_for_parent(&mut self, parent: WindowId) {
        self.frames.retain(|_, frame| frame.parent() != parent);
    }

    /// Returns the number of active logical popup frames.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.frames.len()
    }
}

#[cfg(any(test, not(windows)))]
impl PlatformPopupHost for HeadlessPopupHost {
    /// Returns the in-window fallback because no native monitor-bound surface exists.
    fn placement_mode(&self) -> PopupPlacementMode {
        PopupPlacementMode::InWindowOverlay
    }

    /// Returns no screen bounds when the host has no native desktop coordinate space.
    fn available_screen_room(&self, _anchor_in_window: Point<Px>) -> Option<Rect<Px>> {
        None
    }

    /// Opens a logical popup and returns its unique generated ID.
    fn show_popup(&mut self, frame: PopupFrame) -> Result<PopupId, PlatformError> {
        let id = self.ids.allocate()?;
        self.frames.insert(id, frame);
        Ok(id)
    }

    /// Replaces an active logical popup frame.
    fn update_popup(&mut self, id: PopupId, frame: PopupFrame) -> Result<(), PlatformError> {
        let popup = self
            .frames
            .get_mut(&id)
            .ok_or(PlatformError::UnknownPopup(id))?;
        *popup = frame;
        Ok(())
    }

    /// Removes one active popup frame and reports stale IDs.
    fn hide_popup(&mut self, id: PopupId) -> Result<(), PlatformError> {
        self.frames
            .remove(&id)
            .map(|_| ())
            .ok_or(PlatformError::UnknownPopup(id))
    }
}

impl PlatformPopupHost for crate::Win32PlatformHost {
    /// Returns beyond-window surfaces when native popup class registration succeeded.
    fn placement_mode(&self) -> PopupPlacementMode {
        #[cfg(windows)]
        {
            if self.popup_host.is_ok() {
                PopupPlacementMode::BeyondWindowSurface
            } else {
                PopupPlacementMode::InWindowOverlay
            }
        }
        #[cfg(not(windows))]
        {
            self.popup_host.placement_mode()
        }
    }

    /// Queries the monitor work area around the active parent-client anchor.
    fn available_screen_room(&self, anchor_in_window: Point<Px>) -> Option<Rect<Px>> {
        #[cfg(windows)]
        {
            self.popup_host
                .as_ref()
                .ok()?
                .available_screen_room(anchor_in_window)
        }
        #[cfg(not(windows))]
        {
            self.popup_host.available_screen_room(anchor_in_window)
        }
    }

    /// Creates and displays one native or headless popup through the five-method contract.
    fn show_popup(&mut self, frame: PopupFrame) -> Result<PopupId, PlatformError> {
        #[cfg(windows)]
        {
            self.popup_host
                .as_mut()
                .map_err(|error| *error)?
                .show_popup(frame)
        }
        #[cfg(not(windows))]
        {
            self.popup_host.show_popup(frame)
        }
    }

    /// Updates one native or headless popup while preserving its owning parent.
    fn update_popup(&mut self, id: PopupId, frame: PopupFrame) -> Result<(), PlatformError> {
        #[cfg(windows)]
        {
            self.popup_host
                .as_mut()
                .map_err(|error| *error)?
                .update_popup(id, frame)
        }
        #[cfg(not(windows))]
        {
            self.popup_host.update_popup(id, frame)
        }
    }

    /// Hides and reclaims one native or headless popup generation.
    fn hide_popup(&mut self, id: PopupId) -> Result<(), PlatformError> {
        #[cfg(windows)]
        {
            self.popup_host
                .as_mut()
                .map_err(|error| *error)?
                .hide_popup(id)
        }
        #[cfg(not(windows))]
        {
            self.popup_host.hide_popup(id)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kpui_types::{Point, Size};
    use std::num::NonZeroU32;

    /// Exercises all five popup methods and validates stale popup generations are rejected.
    #[test]
    fn headless_popup_host_has_complete_lifecycle_and_unbounded_room() {
        let mut host = HeadlessPopupHost::default();
        assert_eq!(host.placement_mode(), PopupPlacementMode::InWindowOverlay);
        assert_eq!(MA_NOACTIVATE_RESULT, 3);
        assert_eq!(
            host.available_screen_room(Point::new(Px(0.0), Px(0.0))),
            None
        );
        let parent = WindowId::new(7, NonZeroU32::new(3).unwrap());
        let first = PopupFrame::new(
            parent,
            Rect::from_xywh(10.0, 20.0, 30.0, 15.0),
            Size::new(Px(240.0), Px(160.0)),
        );
        let id = host.show_popup(first).unwrap();
        assert_eq!(host.len(), 1);
        let updated = PopupFrame::new(
            parent,
            Rect::from_xywh(40.0, 50.0, 32.0, 16.0),
            Size::new(Px(320.0), Px(180.0)),
        );
        host.update_popup(id, updated).unwrap();
        host.hide_popup(id).unwrap();
        assert_eq!(host.len(), 0);
        assert_eq!(host.hide_popup(id), Err(PlatformError::UnknownPopup(id)));
    }
}
