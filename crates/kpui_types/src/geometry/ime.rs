// @author kongweiguang

//! Platform-neutral input method target geometry and the finite single-layout-box extent bound.

use super::{Px, Rect};
use crate::id::Revision;

/// Maximum coordinate, dimension, margin, or edge extent for one layout box (`2^24` logical pixels).
pub const MAX_LAYOUT_EXTENT_PX: f32 = 16_777_216.0;

/// Immutable platform-neutral geometry snapshot for one active input method target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImeTargetSnapshot {
    ime_session_id: u64,
    composition_rect: Rect<Px>,
    caret_rect: Rect<Px>,
    revision: Revision,
}

impl ImeTargetSnapshot {
    /// Constructs a snapshot without performing text shaping or platform work.
    #[must_use]
    pub const fn new(
        ime_session_id: u64,
        composition_rect: Rect<Px>,
        caret_rect: Rect<Px>,
        revision: Revision,
    ) -> Self {
        Self {
            ime_session_id,
            composition_rect,
            caret_rect,
            revision,
        }
    }

    /// Returns the input method session identifier.
    #[must_use]
    pub const fn ime_session_id(&self) -> u64 {
        self.ime_session_id
    }

    /// Returns the composition candidate rectangle.
    #[must_use]
    pub const fn composition_rect(&self) -> Rect<Px> {
        self.composition_rect
    }

    /// Returns the caret rectangle.
    #[must_use]
    pub const fn caret_rect(&self) -> Rect<Px> {
        self.caret_rect
    }

    /// Returns the revision associated with this geometry snapshot.
    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.revision
    }

    /// Checks both target rectangles for finite coordinates and non-negative dimensions.
    #[must_use]
    pub fn is_valid_finite(&self) -> bool {
        self.composition_rect.is_valid_finite() && self.caret_rect.is_valid_finite()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks snapshot getters and rejection of invalid rectangle geometry.
    #[test]
    fn ime_target_snapshot_getters_and_geometry_validation_are_consistent() {
        let composition = Rect::from_xywh(10.0, 20.0, 80.0, 24.0);
        let caret = Rect::from_xywh(18.0, 21.0, 1.0, 22.0);
        let snapshot = ImeTargetSnapshot::new(73, composition, caret, Revision::INITIAL);
        assert_eq!(snapshot.ime_session_id(), 73);
        assert_eq!(snapshot.composition_rect(), composition);
        assert_eq!(snapshot.caret_rect(), caret);
        assert_eq!(snapshot.revision(), Revision::INITIAL);
        assert!(snapshot.is_valid_finite());

        let nan_rect = Rect::from_xywh(f32::NAN, 0.0, 1.0, 1.0);
        let invalid_nan = ImeTargetSnapshot::new(73, nan_rect, caret, Revision::INITIAL);
        let negative_size = Rect::from_xywh(0.0, 0.0, -1.0, 1.0);
        let invalid_size =
            ImeTargetSnapshot::new(73, composition, negative_size, Revision::INITIAL);
        assert!(!invalid_nan.is_valid_finite());
        assert!(!invalid_size.is_valid_finite());
    }
}
