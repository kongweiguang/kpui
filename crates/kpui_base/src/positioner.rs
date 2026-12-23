// @author kongweiguang

//! Anchor-relative placement with deterministic flip and viewport slide collision handling.

use kpui_types::{Px, Rect, Size};

/// Side of the anchor where an overlay should be placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// Place above the anchor.
    Top,
    /// Place below the anchor.
    Bottom,
    /// Place to the left of the anchor.
    Left,
    /// Place to the right of the anchor.
    Right,
}

/// Collision correction permitted after computing the preferred placement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AnchorCollisionPolicy {
    /// Preserve the preferred position even when it overflows.
    None,
    /// Flip to the opposite side when it reduces overflow.
    Flip,
    /// Clamp the result to viewport edges.
    Slide,
    /// Flip first, then clamp to viewport edges.
    #[default]
    FlipAndSlide,
}

/// Final rectangle and applied collision corrections.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PositionResult {
    /// Positioned overlay rectangle in logical pixels.
    pub rect: Rect<Px>,
    /// Side selected after any flip.
    pub placement: Placement,
    /// Whether the side changed from the preferred side.
    pub flipped: bool,
    /// Whether either coordinate was clamped.
    pub slid: bool,
}

/// Stateless anchor-relative geometry solver.
#[derive(Clone, Copy, Debug, Default)]
pub struct AnchoredPositioner {
    /// Collision handling policy.
    pub collision_policy: AnchorCollisionPolicy,
}

impl AnchoredPositioner {
    /// Creates a positioner with the requested collision policy.
    #[must_use]
    pub const fn new(collision_policy: AnchorCollisionPolicy) -> Self {
        Self { collision_policy }
    }

    /// Positions a content rectangle relative to an anchor and viewport.
    pub fn position(
        self,
        anchor: Rect<Px>,
        content: Size<Px>,
        viewport: Rect<Px>,
        preferred: Placement,
    ) -> PositionResult {
        let mut placement = preferred;
        let mut rect = candidate(anchor, content, placement);
        let mut flipped = false;
        if matches!(
            self.collision_policy,
            AnchorCollisionPolicy::Flip | AnchorCollisionPolicy::FlipAndSlide
        ) && overflows(rect, viewport)
        {
            let alternative = candidate(anchor, content, opposite(placement));
            if overflow_amount(alternative, viewport) < overflow_amount(rect, viewport) {
                placement = opposite(placement);
                rect = alternative;
                flipped = true;
            }
        }
        let (rect, slid) = if matches!(
            self.collision_policy,
            AnchorCollisionPolicy::Slide | AnchorCollisionPolicy::FlipAndSlide
        ) {
            slide(rect, viewport)
        } else {
            (rect, false)
        };
        PositionResult {
            rect,
            placement,
            flipped,
            slid,
        }
    }
}

/// Computes the centered overlay rectangle for one side of the anchor.
fn candidate(anchor: Rect<Px>, content: Size<Px>, placement: Placement) -> Rect<Px> {
    let centered_x = anchor.origin.x.0 + (anchor.size.width.0 - content.width.0) * 0.5;
    let centered_y = anchor.origin.y.0 + (anchor.size.height.0 - content.height.0) * 0.5;
    let (x, y) = match placement {
        Placement::Top => (centered_x, anchor.origin.y.0 - content.height.0),
        Placement::Bottom => (centered_x, anchor.max_y()),
        Placement::Left => (anchor.origin.x.0 - content.width.0, centered_y),
        Placement::Right => (anchor.max_x(), centered_y),
    };
    Rect::from_xywh(x, y, content.width.0, content.height.0)
}

/// Returns the opposite anchor side.
fn opposite(placement: Placement) -> Placement {
    match placement {
        Placement::Top => Placement::Bottom,
        Placement::Bottom => Placement::Top,
        Placement::Left => Placement::Right,
        Placement::Right => Placement::Left,
    }
}

/// Returns whether any overlay edge lies outside the viewport.
fn overflows(rect: Rect<Px>, viewport: Rect<Px>) -> bool {
    rect.origin.x.0 < viewport.origin.x.0
        || rect.origin.y.0 < viewport.origin.y.0
        || rect.max_x() > viewport.max_x()
        || rect.max_y() > viewport.max_y()
}

/// Sums the four positive overflow distances to compare flip candidates.
fn overflow_amount(rect: Rect<Px>, viewport: Rect<Px>) -> f32 {
    (viewport.origin.x.0 - rect.origin.x.0).max(0.0)
        + (viewport.origin.y.0 - rect.origin.y.0).max(0.0)
        + (rect.max_x() - viewport.max_x()).max(0.0)
        + (rect.max_y() - viewport.max_y()).max(0.0)
}

/// Clamps both axes inside the viewport when the content can fit on that axis.
fn slide(rect: Rect<Px>, viewport: Rect<Px>) -> (Rect<Px>, bool) {
    let max_x = (viewport.max_x() - rect.size.width.0).max(viewport.origin.x.0);
    let max_y = (viewport.max_y() - rect.size.height.0).max(viewport.origin.y.0);
    let x = rect.origin.x.0.clamp(viewport.origin.x.0, max_x);
    let y = rect.origin.y.0.clamp(viewport.origin.y.0, max_y);
    let slid = x != rect.origin.x.0 || y != rect.origin.y.0;
    (
        Rect::from_xywh(x, y, rect.size.width.0, rect.size.height.0),
        slid,
    )
}
