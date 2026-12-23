// @author kongweiguang

//! Stable target remapping across typed streams, text insertion, hiding, and sibling reorder.

use crate::{
    Bounds, ClipTable, CommitDelta, PaintRole, PresentationTargetId, PrimitiveKind, PrimitiveSpan,
    RetainedGlyph, RetainedQuad, SceneInput, SceneItem, SceneStore, TransformTable,
};
use kpui_types::{
    ClipId, Color, DevicePx, GlyphCacheId, NodeId, Point, Rect, Revision, ScopeId, Size, SurfaceId,
    TransformId,
};
use std::num::NonZeroU64;

/// Builds a physical viewport used by target remapping cases.
fn viewport() -> Rect<DevicePx> {
    Rect {
        origin: Point::new(DevicePx(0), DevicePx(0)),
        size: Size::new(DevicePx(400), DevicePx(240)),
    }
}

/// Confirms the dynamic target follows its owner after text batching and sibling reordering.
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "The test verifies two scene generations and their reordered typed spans."
)]
fn presentation_target_tracks_owner_across_text_hidden_and_reordered_items() {
    let scope = ScopeId::from_raw((1_u64 << 32) | 3);
    let other = NodeId::from_raw((1_u64 << 32) | 11);
    let text = NodeId::from_raw((1_u64 << 32) | 12);
    let owner = NodeId::from_raw((1_u64 << 32) | 13);
    let first_target = PresentationTargetId::new(scope, owner, 5, 0, 1, TransformId::IDENTITY);
    let first_span = PrimitiveSpan::new(2, 1, 0, PrimitiveKind::Quad, PaintRole::Dynamic);
    let other_quad = RetainedQuad::solid(
        [150.0, 20.0, 20.0, 20.0],
        Color::from_rgba8_unpremultiplied(180, 10, 20, 255),
    );
    let target_quad = RetainedQuad::solid(
        [20.0, 20.0, 20.0, 20.0],
        Color::from_rgba8_unpremultiplied(10, 30, 190, 255),
    );
    let glyph = RetainedGlyph {
        glyph: GlyphCacheId::from_nonzero(NonZeroU64::new(1).expect("nonzero glyph ID")),
        x: 40.0,
        y: 38.0,
        color: Color::WHITE,
        transform: TransformId::IDENTITY,
        clip: ClipId::NONE,
        flags: 0,
    };
    let items = [
        SceneItem::quad(
            Bounds::from_xywh(150.0, 20.0, 20.0, 20.0).expect("other bounds"),
            other_quad,
        )
        .with_owner(other),
        SceneItem::glyph(
            Bounds::from_xywh(40.0, 20.0, 12.0, 18.0).expect("text bounds"),
            glyph,
        )
        .with_owner(text),
        SceneItem::quad(
            Bounds::from_xywh(20.0, 20.0, 20.0, 20.0).expect("target bounds"),
            target_quad,
        )
        .with_owner(owner),
    ];
    let transforms = TransformTable::new();
    let clips = ClipTable::new();
    let first_targets = [first_target];
    let first_spans = [first_span];
    let input = SceneInput::new(SurfaceId::INVALID, viewport(), &items, &transforms, &clips)
        .with_presentation_targets(&first_targets, &first_spans);
    let mut store = SceneStore::new();
    store
        .update(&input, &CommitDelta::new().with_revision(Revision(5)))
        .expect("initial typed scene");
    let first_plan = store
        .plan(SurfaceId::INVALID, viewport())
        .expect("planned typed scene");
    let target = first_plan.presentation_targets()[0];
    let span = first_plan
        .primitive_spans()
        .get(target.first_span() as usize)
        .copied()
        .expect("mapped target span");
    assert_eq!(target.owner(), owner);
    assert_eq!(target.scene_generation(), 5);
    assert_eq!(
        first_plan.quads()[span.first() as usize].bg_color_a,
        target_quad.bg_color_a.0
    );

    let next_target = PresentationTargetId::new(scope, owner, 6, 0, 1, TransformId::IDENTITY);
    let next_span = PrimitiveSpan::new(0, 1, 0, PrimitiveKind::Quad, PaintRole::Dynamic);
    let reordered = [
        SceneItem::quad(
            Bounds::from_xywh(20.0, 20.0, 20.0, 20.0).expect("target bounds"),
            target_quad,
        )
        .with_owner(owner),
        SceneItem::quad(
            Bounds::from_xywh(150.0, 20.0, 20.0, 20.0).expect("other bounds"),
            other_quad,
        )
        .with_owner(other),
    ];
    let next_targets = [next_target];
    let next_spans = [next_span];
    let next_input = SceneInput::new(
        SurfaceId::INVALID,
        viewport(),
        &reordered,
        &transforms,
        &clips,
    )
    .with_presentation_targets(&next_targets, &next_spans);
    store
        .update(&next_input, &CommitDelta::new().with_revision(Revision(6)))
        .expect("reordered scene without the hidden text item");
    let next_plan = store
        .plan(SurfaceId::INVALID, viewport())
        .expect("replanned sibling order");
    let target = store
        .presentation_target(owner)
        .expect("owner identity remains current");
    let span = next_plan
        .primitive_spans()
        .get(target.first_span() as usize)
        .copied()
        .expect("remapped span after reorder");
    assert_eq!(target.scene_generation(), 6);
    assert_eq!(
        next_plan.quads()[span.first() as usize].bg_color_a,
        target_quad.bg_color_a.0
    );
}
