// @author kongweiguang

//! Cross-platform popup contracts and deterministic mixed-DPI placement.

use crate::{PlatformError, WindowId};
use core::fmt;
use kpui_types::{DevicePx, Point, Px, Rect, ScaleFactor, Size};

/// Physical backing mode for popup surfaces.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PopupPlacementMode {
    /// Independent transparent operating-system surface.
    #[default]
    BeyondWindowSurface,
    /// In-window overlay fallback for constrained or headless environments.
    InWindowOverlay,
}

/// Popup layout request anchored to a parent client area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupFrame {
    parent: WindowId,
    anchor_in_window: Rect<Px>,
    content_size: Size<Px>,
    dismiss_on_outside_press: bool,
}

impl PopupFrame {
    /// Constructs a popup layout request anchored to the parent client area.
    #[must_use]
    pub const fn new(parent: WindowId, anchor_in_window: Rect<Px>, content_size: Size<Px>) -> Self {
        Self {
            parent,
            anchor_in_window,
            content_size,
            dismiss_on_outside_press: true,
        }
    }

    /// Controls whether outside presses dispatch `PlatformEvent::OutsidePress`.
    #[must_use]
    pub const fn with_dismiss_on_outside_press(mut self, dismiss: bool) -> Self {
        self.dismiss_on_outside_press = dismiss;
        self
    }

    /// Returns the owning parent window.
    #[must_use]
    pub const fn parent(&self) -> WindowId {
        self.parent
    }

    /// Returns the popup anchor in parent client coordinates.
    #[must_use]
    pub const fn anchor_in_window(&self) -> Rect<Px> {
        self.anchor_in_window
    }

    /// Returns the requested popup content size.
    #[must_use]
    pub const fn content_size(&self) -> Size<Px> {
        self.content_size
    }

    /// Returns whether outside presses should dismiss the popup.
    #[must_use]
    pub const fn dismiss_on_outside_press(&self) -> bool {
        self.dismiss_on_outside_press
    }
}

/// A display work area expressed in virtual-desktop physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonitorWorkArea {
    rect: Rect<DevicePx>,
    scale_factor: ScaleFactor,
}

impl MonitorWorkArea {
    /// Validates a monitor work area, retaining negative virtual-desktop origins.
    #[must_use]
    pub fn new(rect: Rect<DevicePx>, scale_factor: ScaleFactor) -> Option<Self> {
        if rect.size.width.0 <= 0 || rect.size.height.0 <= 0 {
            return None;
        }
        let right = i64::from(rect.origin.x.0) + i64::from(rect.size.width.0);
        let bottom = i64::from(rect.origin.y.0) + i64::from(rect.size.height.0);
        if right > i64::from(i32::MAX) || bottom > i64::from(i32::MAX) {
            return None;
        }
        Some(Self { rect, scale_factor })
    }

    /// Returns the virtual-desktop work rectangle in physical pixels.
    #[must_use]
    pub const fn rect(self) -> Rect<DevicePx> {
        self.rect
    }

    /// Returns the monitor's effective DPI scale.
    #[must_use]
    pub const fn scale_factor(self) -> ScaleFactor {
        self.scale_factor
    }
}

/// The chosen collision direction and alignment for a popup.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupPlacementSide {
    BelowStart,
    AboveStart,
    BelowEnd,
    AboveEnd,
}

/// Screen-physical popup bounds after collision flipping and work-area clamping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupPlacementSolution {
    screen_rect: Rect<DevicePx>,
    side: PopupPlacementSide,
    scale_factor: ScaleFactor,
}

impl PopupPlacementSolution {
    /// Returns the resolved screen-physical popup rectangle.
    #[must_use]
    pub const fn screen_rect(self) -> Rect<DevicePx> {
        self.screen_rect
    }

    /// Returns the preferred collision direction selected before clamping.
    #[must_use]
    pub const fn side(self) -> PopupPlacementSide {
        self.side
    }

    /// Returns the DPI scale used to convert logical content dimensions.
    #[must_use]
    pub const fn scale_factor(self) -> ScaleFactor {
        self.scale_factor
    }
}

/// Client-side operating-system popup contract for a logical overlay tree.
pub trait PlatformPopupHost: fmt::Debug {
    /// Returns the popup backing mode supported by this host.
    fn placement_mode(&self) -> PopupPlacementMode;

    /// Queries the usable screen area containing a parent-relative anchor.
    fn available_screen_room(&self, anchor_in_window: Point<Px>) -> Option<Rect<Px>>;

    /// Creates and displays a popup without taking keyboard focus from its parent.
    fn show_popup(&mut self, frame: PopupFrame) -> Result<kpui_types::PopupId, PlatformError>;

    /// Updates an open popup position or size.
    fn update_popup(
        &mut self,
        id: kpui_types::PopupId,
        frame: PopupFrame,
    ) -> Result<(), PlatformError>;

    /// Hides and reclaims an open popup.
    fn hide_popup(&mut self, id: kpui_types::PopupId) -> Result<(), PlatformError>;
}

/// Flips a popup through four anchor quadrants, then clamps it to one monitor work area.
///
/// Physical edges are kept as signed `i64` until the final checked conversion so secondary
/// displays left or above the primary monitor retain their negative virtual-desktop coordinates.
#[must_use]
pub fn solve_popup_placement(
    anchor: Rect<DevicePx>,
    content_size: Size<Px>,
    monitor: MonitorWorkArea,
) -> Option<PopupPlacementSolution> {
    if !valid_anchor(anchor)
        || !content_size.width.0.is_finite()
        || !content_size.height.0.is_finite()
        || content_size.width.0 <= 0.0
        || content_size.height.0 <= 0.0
    {
        return None;
    }
    let scale = monitor.scale_factor.value();
    let width = (f64::from(content_size.width.0) * scale).ceil();
    let height = (f64::from(content_size.height.0) * scale).ceil();
    if !width.is_finite()
        || !height.is_finite()
        || width > i32::MAX as f64
        || height > i32::MAX as f64
    {
        return None;
    }
    let work = monitor.rect;
    let left = i64::from(work.origin.x.0);
    let top = i64::from(work.origin.y.0);
    let right = left + i64::from(work.size.width.0);
    let bottom = top + i64::from(work.size.height.0);
    let popup_width = (width as i64).min(i64::from(work.size.width.0));
    let popup_height = (height as i64).min(i64::from(work.size.height.0));
    let anchor_left = i64::from(anchor.origin.x.0);
    let anchor_top = i64::from(anchor.origin.y.0);
    let anchor_right = anchor_left + i64::from(anchor.size.width.0);
    let anchor_bottom = anchor_top + i64::from(anchor.size.height.0);
    let candidates = [
        (PopupPlacementSide::BelowStart, anchor_left, anchor_bottom),
        (
            PopupPlacementSide::AboveStart,
            anchor_left,
            anchor_top - popup_height,
        ),
        (
            PopupPlacementSide::BelowEnd,
            anchor_right - popup_width,
            anchor_bottom,
        ),
        (
            PopupPlacementSide::AboveEnd,
            anchor_right - popup_width,
            anchor_top - popup_height,
        ),
    ];
    let bounds = WorkBounds {
        left,
        top,
        right,
        bottom,
    };
    let chosen = candidates
        .iter()
        .copied()
        .find(|(_, x, y)| fits((*x, *y), (popup_width, popup_height), bounds))
        .or_else(|| {
            best_visible_candidate(
                &candidates,
                popup_width,
                popup_height,
                left,
                top,
                right,
                bottom,
            )
        })?;
    let x = chosen.1.clamp(left, right - popup_width);
    let y = chosen.2.clamp(top, bottom - popup_height);
    let x = i32::try_from(x).ok()?;
    let y = i32::try_from(y).ok()?;
    Some(PopupPlacementSolution {
        screen_rect: Rect {
            origin: Point::new(DevicePx(x), DevicePx(y)),
            size: Size::new(DevicePx(popup_width as i32), DevicePx(popup_height as i32)),
        },
        side: chosen.0,
        scale_factor: monitor.scale_factor,
    })
}

/// Rejects inverted or overflowing anchor rectangles before candidate arithmetic.
fn valid_anchor(anchor: Rect<DevicePx>) -> bool {
    if anchor.size.width.0 < 0 || anchor.size.height.0 < 0 {
        return false;
    }
    let right = i64::from(anchor.origin.x.0) + i64::from(anchor.size.width.0);
    let bottom = i64::from(anchor.origin.y.0) + i64::from(anchor.size.height.0);
    right <= i64::from(i32::MAX) && bottom <= i64::from(i32::MAX)
}

#[derive(Clone, Copy)]
struct WorkBounds {
    left: i64,
    top: i64,
    right: i64,
    bottom: i64,
}

/// Checks whether a candidate remains entirely inside the selected work area.
fn fits(position: (i64, i64), size: (i64, i64), bounds: WorkBounds) -> bool {
    position.0 >= bounds.left
        && position.1 >= bounds.top
        && position.0 + size.0 <= bounds.right
        && position.1 + size.1 <= bounds.bottom
}

/// Selects the first candidate with maximum visible area, preserving candidate order on ties.
fn best_visible_candidate(
    candidates: &[(PopupPlacementSide, i64, i64); 4],
    width: i64,
    height: i64,
    left: i64,
    top: i64,
    right: i64,
    bottom: i64,
) -> Option<(PopupPlacementSide, i64, i64)> {
    candidates
        .iter()
        .copied()
        .enumerate()
        .max_by_key(|(index, (_, x, y))| {
            let visible_width = (x + width).min(right) - (*x).max(left);
            let visible_height = (y + height).min(bottom) - (*y).max(top);
            (visible_width.max(0) * visible_height.max(0), 3 - index)
        })
        .map(|(_, candidate)| candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms negative secondary-monitor coordinates and independent monitor DPI are preserved.
    #[test]
    fn mixed_dpi_secondary_and_primary_monitors_flip_and_clamp() {
        let left = MonitorWorkArea::new(
            Rect {
                origin: Point::new(DevicePx(-1_920), DevicePx(0)),
                size: Size::new(DevicePx(1_920), DevicePx(1_040)),
            },
            ScaleFactor::new(1.25).unwrap(),
        )
        .unwrap();
        let secondary_anchor = Rect {
            origin: Point::new(DevicePx(-90), DevicePx(970)),
            size: Size::new(DevicePx(40), DevicePx(30)),
        };
        let secondary =
            solve_popup_placement(secondary_anchor, Size::new(Px(240.0), Px(120.0)), left).unwrap();
        assert_eq!(secondary.side(), PopupPlacementSide::AboveEnd);
        assert!(secondary.screen_rect().origin.x.0 < 0);
        assert_eq!(secondary.scale_factor(), ScaleFactor::new(1.25).unwrap());

        let primary = MonitorWorkArea::new(
            Rect {
                origin: Point::new(DevicePx(0), DevicePx(0)),
                size: Size::new(DevicePx(2_560), DevicePx(1_400)),
            },
            ScaleFactor::new(1.5).unwrap(),
        )
        .unwrap();
        let primary_solution = solve_popup_placement(
            Rect {
                origin: Point::new(DevicePx(2_500), DevicePx(20)),
                size: Size::new(DevicePx(20), DevicePx(20)),
            },
            Size::new(Px(400.0), Px(700.0)),
            primary,
        )
        .unwrap();
        assert_eq!(primary_solution.screen_rect().origin.x.0, 1_920);
        assert_eq!(primary_solution.screen_rect().origin.y.0, 40);
        assert_eq!(
            primary_solution.scale_factor(),
            ScaleFactor::new(1.5).unwrap()
        );
    }

    /// Confirms missing or empty screen bounds cannot produce a constrained placement.
    #[test]
    fn unbounded_screen_has_no_work_area_or_solution() {
        assert!(
            MonitorWorkArea::new(
                Rect {
                    origin: Point::new(DevicePx(0), DevicePx(0)),
                    size: Size::new(DevicePx(0), DevicePx(0)),
                },
                ScaleFactor::STANDARD_1X,
            )
            .is_none()
        );
    }
}
