// @author kongweiguang

use kpui_types::{Px, Rect, Size};

use crate::{AnchorCollisionPolicy, AnchoredPositioner, Placement};

/// Flips bottom and right anchors, then slides an overflowing result into bounds.
#[test]
fn anchored_positioner_flips_and_slides_inside_viewport() {
    let viewport = Rect::from_xywh(0.0, 0.0, 100.0, 100.0);
    let solver = AnchoredPositioner::new(AnchorCollisionPolicy::Flip);
    let bottom = solver.position(
        Rect::from_xywh(20.0, 85.0, 10.0, 10.0),
        Size::new(Px(30.0), Px(20.0)),
        viewport,
        Placement::Bottom,
    );
    assert!(bottom.flipped);
    assert_eq!(bottom.placement, Placement::Top);
    assert!(bottom.rect.origin.y.0 >= viewport.origin.y.0);

    let right = solver.position(
        Rect::from_xywh(85.0, 20.0, 10.0, 10.0),
        Size::new(Px(30.0), Px(20.0)),
        viewport,
        Placement::Right,
    );
    assert!(right.flipped);
    assert_eq!(right.placement, Placement::Left);
    assert!(right.rect.max_x() <= viewport.max_x());

    let slider = AnchoredPositioner::new(AnchorCollisionPolicy::Slide);
    let slid = slider.position(
        Rect::from_xywh(95.0, 95.0, 10.0, 10.0),
        Size::new(Px(30.0), Px(20.0)),
        viewport,
        Placement::Bottom,
    );
    assert!(slid.slid);
    assert!(slid.rect.origin.x.0 >= viewport.origin.x.0);
    assert!(slid.rect.origin.y.0 >= viewport.origin.y.0);
    assert!(slid.rect.max_x() <= viewport.max_x());
    assert!(slid.rect.max_y() <= viewport.max_y());
}
