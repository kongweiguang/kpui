// @author kongweiguang

//! Regression coverage for frozen ABI, spatial ordering, opacity, remapping, and damage history.

use crate::*;
use kpui_types::{
    Affine2D, ClipId, Color, DevicePx, GlyphCacheId, Point, Rect, Revision, Size, SurfaceId,
    TransformId,
};
use std::num::NonZeroU64;

/// Checks in-place quad, damage, and revision updates preserve warmed frame storage.
#[test]
fn frame_plan_in_place_updates_reuse_warmed_buffers() {
    let initial = QuadInstance::solid_rect([0.0, 0.0, 4.0, 4.0], Color::WHITE);
    let updated = QuadInstance::solid_rect([1.0, 2.0, 5.0, 6.0], Color::WHITE);
    let mut plan = FramePlan::new(
        Size::new(DevicePx(100), DevicePx(80)),
        Color::TRANSPARENT,
        Revision(10),
    )
    .with_quads(vec![initial]);

    assert!(plan.update_quad_in_place(0, updated));
    assert!(!plan.update_quad_in_place(1, initial));
    assert_eq!(plan.quads()[0], updated);
    plan.quads_mut()[0] = initial;
    assert_eq!(plan.quads()[0], initial);

    plan.set_damage_in_place(DamageRect::new(1, 2, 9, 10));
    let damage_ptr = plan.damage().as_ptr();
    for offset in 0..100 {
        plan.set_damage_in_place(DamageRect::new(offset, 2, offset + 8, 10));
        assert_eq!(plan.damage().as_ptr(), damage_ptr);
        assert_eq!(plan.damage().len(), 1);
    }
    plan.set_damage_in_place(DamageRect::default());
    assert!(plan.damage().is_empty());
    plan.advance_revision_in_place();
    assert_eq!(plan.revision(), Revision(11));
}

#[test]
fn damage_area_empty_rectangles_and_coverage_are_exact() {
    let extreme = DamageRect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX);
    assert_eq!(extreme.area(), 4_294_967_295_i128.pow(2));
    assert!(extreme.area() > i128::from(i64::MAX));
    let empty = DamageRect::new(8, 8, 8, 12);
    let outer = DamageRect::new(0, 0, 20, 20);
    assert!(!empty.intersects(&outer));
    assert!(!outer.intersects(&empty));

    let inputs = [
        DamageRect::new(1, 1, 7, 7),
        DamageRect::new(5, 5, 10, 10),
        DamageRect::new(14, 2, 18, 6),
        DamageRect::new(22, 2, 26, 6),
        DamageRect::new(30, 20, 35, 25),
        DamageRect::new(31, 21, 37, 26),
        DamageRect::new(40, 40, 44, 44),
    ];
    let mut output = Vec::new();
    for input in inputs {
        add_damage_rect(&mut output, input);
    }
    assert!(output.len() <= MAX_DAMAGE_RECTS);
    for left in 0..output.len() {
        for right in (left + 1)..output.len() {
            assert!(!output[left].intersects(&output[right]));
        }
    }
    for input in inputs {
        for y in input.y0..input.y1 {
            for x in input.x0..input.x1 {
                assert_eq!(
                    output
                        .iter()
                        .filter(|rect| rect.contains_point(x, y))
                        .count(),
                    1
                );
            }
        }
    }
    let old_ink = [DamageRect::new(2, 2, 4, 4)];
    let new_ink = [DamageRect::new(10, 10, 12, 12)];
    let expanded = compute_damage_rects(&old_ink, &new_ink, 1, 20, 20);
    assert!(expanded.contains(&DamageRect::new(1, 1, 5, 5)));
    assert!(expanded.contains(&DamageRect::new(9, 9, 13, 13)));
}

#[test]
fn buffer_age_ring_unions_history_and_resets_to_full_invalid() {
    let mut ring = BufferAgeRing::new();
    let first = DamageRect::new(2, 2, 5, 5);
    let second = DamageRect::new(12, 2, 15, 5);
    let third = DamageRect::new(22, 2, 25, 5);
    ring.record_presented(&[first]);
    ring.record_presented(&[second]);
    ring.record_presented(&[third]);
    let current = [DamageRect::new(32, 2, 35, 5)];
    let DamageSet::Partial(merged) = ring.damage_for_age(4, &current, 100, 100) else {
        panic!("four initialized ages should return partial damage");
    };
    for rect in [first, second, third, current[0]] {
        assert!(
            merged
                .iter()
                .any(|candidate| candidate.contains_point(rect.x0, rect.y0))
        );
    }
    assert!(matches!(
        ring.damage_for_age(0, &current, 100, 100),
        DamageSet::FullInvalid(_)
    ));
    for reset in [0, 1, 2, 3] {
        match reset {
            0 => ring.on_resize(),
            1 => ring.on_expand(),
            2 => ring.on_minimize(),
            _ => ring.on_surface_loss(),
        }
        assert!(matches!(
            ring.damage_for_age(2, &current, 100, 100),
            DamageSet::FullInvalid(_)
        ));
        ring.record_presented(&[first]);
        ring.record_presented(&[second]);
        ring.record_presented(&[third]);
    }
}

#[test]
fn opaque_core_uses_radius_plus_one_and_rejects_unsafe_inputs() {
    let mut quad = RetainedQuad::solid(
        [0.0, 0.0, 20.0, 20.0],
        Color::from_rgba8_unpremultiplied(30, 40, 50, 255),
    );
    quad.corner_radii = [4.0; 4];
    let transform = Affine2D::IDENTITY;
    let core =
        OpaqueCore::from_quad(&quad, transform).expect("opaque axis-aligned quad has a core");
    assert_eq!(core.bounds(), DamageRect::new(5, 5, 15, 15));
    assert!(!core.bounds().contains_point(1, 1));

    quad.bg_color_a = Color::from_rgba8_unpremultiplied(30, 40, 50, 254);
    assert!(OpaqueCore::from_quad(&quad, transform).is_none());
    quad.bg_color_a = Color::WHITE;
    quad.bg_color_b = Color::from_rgba8_unpremultiplied(30, 40, 50, 254);
    assert!(OpaqueCore::from_quad(&quad, transform).is_none());
    quad.bg_color_b = Color::WHITE;
    quad.blend_mode = BlendMode::Multiply;
    assert!(OpaqueCore::from_quad(&quad, transform).is_none());
    quad.blend_mode = BlendMode::SrcOver;
    quad.opacity = 0.5;
    assert!(OpaqueCore::from_quad(&quad, transform).is_none());
    quad.opacity = 1.0;
    assert!(
        OpaqueCore::from_quad(&quad, Affine2D::from_coeffs([1.0, 0.1, 0.0, 1.0, 0.0, 0.0]))
            .is_none()
    );
    assert!(
        OpaqueCore::from_quad(&quad, Affine2D::from_coeffs([1.0, 0.0, 0.2, 1.0, 0.0, 0.0]))
            .is_none()
    );
    assert!(
        OpaqueCore::from_quad(
            &quad,
            Affine2D::from_coeffs([0.0, 1.0, -1.0, 0.0, 0.0, 0.0])
        )
        .is_none()
    );
}

#[test]
fn frame_remapper_splits_before_local_id_truncation() {
    let mut transforms = TransformTable::new();
    for _ in 0..65_536 {
        transforms
            .insert(Affine2D::IDENTITY)
            .expect("transform slot is addressable");
    }
    let clips = ClipTable::new();
    let mut remapper = FrameRemapper::new();
    for raw in 0..65_536_u32 {
        let mapped = remapper
            .map(TransformId(raw), ClipId::NONE, &transforms, &clips)
            .expect("transform ID is valid");
        assert_eq!(mapped.segment, 0);
        assert_eq!(mapped.local_transform, raw as u16);
    }
    let overflow = remapper
        .map(TransformId(65_536), ClipId::NONE, &transforms, &clips)
        .expect("overflow opens a fresh segment");
    assert_eq!(overflow.segment, 1);
    assert_eq!(overflow.local_transform, 0);
    assert_eq!(remapper.segments().len(), 2);

    let clip_transforms = TransformTable::new();
    let mut clip_table = ClipTable::new();
    let record = ClipRecord {
        bounds: [0.0, 0.0, 10.0, 10.0],
        corner_radii: [0.0; 4],
    };
    for _ in 0..16_384 {
        clip_table.insert(record).expect("clip slot is addressable");
    }
    let mut clip_remapper = FrameRemapper::new();
    for raw in 0..16_384_u32 {
        let mapped = clip_remapper
            .map(
                TransformId::IDENTITY,
                ClipId(raw),
                &clip_transforms,
                &clip_table,
            )
            .expect("clip ID is valid");
        assert_eq!(mapped.segment, 0);
        assert_eq!(mapped.local_clip, raw as u16);
    }
    let overflow = clip_remapper
        .map(
            TransformId::IDENTITY,
            ClipId(16_384),
            &clip_transforms,
            &clip_table,
        )
        .expect("overflow opens a fresh segment");
    assert_eq!(overflow.segment, 1);
    assert_eq!(overflow.local_clip, 0);
    assert_eq!(clip_remapper.segments().len(), 2);
    assert_eq!(
        clip_remapper.map(TransformId(2), ClipId::NONE, &clip_transforms, &clip_table),
        Err(SceneError::InvalidTransformId(TransformId(2)))
    );
}

#[test]
fn group_opacity_is_composited_once_after_isolated_children() {
    let children = [
        RenderOp::Draw(PrimitiveRange { start: 0, count: 1 }),
        RenderOp::Draw(PrimitiveRange { start: 1, count: 1 }),
    ];
    let plan = plan_group_opacity(LayerId(9), 0.5, &children, false).expect("valid opacity");
    assert!(plan.isolated);
    assert_eq!(
        plan.ops,
        vec![
            RenderOp::BeginLayer(LayerId(9)),
            children[0],
            children[1],
            RenderOp::EndLayer(LayerId(9)),
            RenderOp::Composite(LayerId(9)),
        ]
    );
    let layer_alpha = 1.0_f32 + 1.0 * (1.0 - 1.0);
    assert_eq!(layer_alpha * plan.opacity, 0.5);
    let direct_child_blending = 0.5 + 0.5 * (1.0 - 0.5);
    assert_eq!(direct_child_blending, 0.75);
}

#[test]
fn one_thousand_non_overlapping_cards_form_two_reference_batches() {
    let surface = SurfaceId::INVALID;
    let quad_key = make_key(PrimitiveKind::Quad, surface, ClipId(1), BlendMode::SrcOver);
    let glyph_key = make_key(
        PrimitiveKind::MonoGlyph,
        surface,
        ClipId(1),
        BlendMode::SrcOver,
    );
    let mut items = Vec::with_capacity(2_000);
    for index in 0..1_000 {
        let x = index as f32 * 100.0;
        let card = Bounds::from_xywh(x, 0.0, 60.0, 40.0).expect("card bounds");
        let label = Bounds::from_xywh(x + 8.0, 10.0, 30.0, 14.0).expect("label bounds");
        items.push(BatchPrimitive {
            bounds: card,
            key: quad_key,
        });
        items.push(BatchPrimitive {
            bounds: label,
            key: glyph_key,
        });
    }
    let optimized = plan_batches(&items);
    let reference = plan_batches_reference(&items);
    assert_eq!(optimized, reference);
    assert_eq!(optimized.draw_call_count(), 2);
    assert_eq!(optimized.batches[0].key.kind, PrimitiveKind::Quad);
    assert_eq!(optimized.batches[1].key.kind, PrimitiveKind::MonoGlyph);
    assert_eq!(optimized.batches[0].source_indices.len(), 1_000);
    assert_eq!(optimized.batches[1].source_indices.len(), 1_000);
    assert_no_occlusion_inversions(&items, &optimized);
}

#[test]
fn randomized_mixed_pipeline_batches_match_scalar_reference_with_barriers() {
    let items = randomized_items(0xA1B2_C3D4, 420);
    let optimized = plan_batches(&items);
    let reference = plan_batches_reference(&items);
    assert_eq!(optimized, reference);
    assert_no_occlusion_inversions(&items, &optimized);

    let mut ops = Vec::new();
    for index in 0..items.len() {
        if index > 0 && index % 53 == 0 {
            ops.push(RenderOp::Barrier);
        }
        ops.push(RenderOp::Draw(PrimitiveRange {
            start: index as u32,
            count: 1,
        }));
    }
    let regions = barrier_free_regions(&ops);
    assert!(regions.len() > 1);
    for region in regions {
        let indices: Vec<_> = ops[region]
            .iter()
            .filter_map(|op| match op {
                RenderOp::Draw(range) => Some(range.start as usize),
                _ => None,
            })
            .collect();
        let local: Vec<_> = indices.iter().map(|index| items[*index]).collect();
        let accelerated = plan_batches(&local);
        assert_eq!(accelerated, plan_batches_reference(&local));
        assert_no_occlusion_inversions(&local, &accelerated);
    }
}

#[test]
fn frame_plan_keeps_draw_ranges_quad_only_and_typed_streams_separate() {
    let mut transforms = TransformTable::new();
    let transform = transforms
        .insert(Affine2D::IDENTITY)
        .expect("transform slot");
    let clips = ClipTable::new();
    let bounds = Bounds::from_xywh(0.0, 0.0, 20.0, 20.0).expect("bounds");
    let quad = RetainedQuad::solid([0.0, 0.0, 20.0, 20.0], Color::WHITE);
    let glyph = RetainedGlyph {
        glyph: GlyphCacheId::from_nonzero(NonZeroU64::new(11).expect("nonzero glyph")),
        x: 3.0,
        y: 4.0,
        color: Color::WHITE,
        transform,
        clip: ClipId::NONE,
        flags: 0,
    };
    let items = [
        SceneItem::quad(bounds, quad),
        SceneItem::glyph(bounds, glyph),
    ];
    let barriers = [
        SceneBarrier {
            before_item: 0,
            op: RenderOp::BeginLayer(LayerId(3)),
        },
        SceneBarrier {
            before_item: 2,
            op: RenderOp::EndLayer(LayerId(3)),
        },
        SceneBarrier {
            before_item: 2,
            op: RenderOp::Composite(LayerId(3)),
        },
    ];
    let input = SceneInput::new(
        SurfaceId::INVALID,
        Rect {
            origin: Point::new(DevicePx(0), DevicePx(0)),
            size: Size::new(DevicePx(100), DevicePx(100)),
        },
        &items,
        &transforms,
        &clips,
    )
    .with_barriers(&barriers);
    let mut store = SceneStore::new();
    store
        .update(&input, &CommitDelta::new())
        .expect("valid scene");
    let plan = store
        .plan(
            SurfaceId::INVALID,
            Rect {
                origin: Point::new(DevicePx(0), DevicePx(0)),
                size: Size::new(DevicePx(100), DevicePx(100)),
            },
        )
        .expect("valid frame plan");
    for op in plan.ops() {
        if let RenderOp::Draw(range) = op {
            assert!(range.start as usize + range.count as usize <= plan.quads().len());
        }
    }
    assert_eq!(
        plan.ops(),
        &[
            RenderOp::BeginLayer(LayerId(3)),
            RenderOp::Draw(PrimitiveRange { start: 0, count: 1 }),
            RenderOp::EndLayer(LayerId(3)),
            RenderOp::Composite(LayerId(3)),
        ]
    );
    assert_eq!(plan.retained_glyphs().len(), 1);
    assert!(
        plan.draw_streams()
            .iter()
            .any(|stream| stream.kind == PrimitiveKind::MonoGlyph)
    );
}

fn make_key(
    kind: PrimitiveKind,
    surface: SurfaceId,
    clip_id: ClipId,
    blend_mode: BlendMode,
) -> BatchKey {
    BatchKey {
        kind,
        render_target: surface,
        atlas_page: 7,
        blend_mode,
        clip_id,
    }
}

fn randomized_items(seed: u32, count: usize) -> Vec<BatchPrimitive> {
    let surface = SurfaceId::INVALID;
    let kinds = [
        PrimitiveKind::Quad,
        PrimitiveKind::MonoGlyph,
        PrimitiveKind::ClearTypeGlyph,
        PrimitiveKind::ColorSprite,
    ];
    let blends = [BlendMode::SrcOver, BlendMode::Add, BlendMode::Multiply];
    let mut state = seed;
    let mut items = Vec::with_capacity(count);
    for index in 0..count {
        let x = (next_random(&mut state) % 120) as f32;
        let y = (next_random(&mut state) % 80) as f32;
        let mut width = 1.0 + (next_random(&mut state) % 24) as f32;
        let mut height = 1.0 + (next_random(&mut state) % 24) as f32;
        if index % 97 == 0 {
            width = 600.0;
            height = 550.0;
        } else if index % 17 == 0 {
            width = 80.0;
            height = 90.0;
        }
        let kind = kinds[next_random(&mut state) as usize % kinds.len()];
        let blend = blends[next_random(&mut state) as usize % blends.len()];
        let clip = ClipId(next_random(&mut state) % 4);
        items.push(BatchPrimitive {
            bounds: Bounds::from_xywh(x, y, width, height).expect("random bounds are finite"),
            key: make_key(kind, surface, clip, blend),
        });
    }
    items
}

fn next_random(state: &mut u32) -> u32 {
    *state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    *state
}

fn assert_no_occlusion_inversions(items: &[BatchPrimitive], plan: &BatchPlan) {
    for batch in &plan.batches {
        assert!(
            batch
                .source_indices
                .windows(2)
                .all(|pair| pair[0] < pair[1])
        );
    }
    for earlier in 0..items.len() {
        for later in (earlier + 1)..items.len() {
            if items[earlier].bounds.intersects(items[later].bounds) {
                assert!(plan.source_to_batch[earlier] <= plan.source_to_batch[later]);
            }
        }
    }
}
