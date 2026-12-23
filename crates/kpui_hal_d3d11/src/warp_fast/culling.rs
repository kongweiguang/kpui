// @author kongweiguang

//! Barrier-aware conservative occlusion culling for WARP frame plans.

mod geometry;
mod rebuild;

use std::collections::HashSet;

use kpui_scene::{FramePlan, PrimitiveKind, PrimitiveRange, QuadInstance, RenderOp};

use crate::warp_fast::MAX_WARP_OCCLUDERS;
use geometry::{conservative_outer_bounds, contains, opaque_core_bounds};
use rebuild::rebuild_plan;

/// Counts quad references before and after conservative WARP culling.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WarpCullStats {
    original_quads: usize,
    culled_quads: usize,
    kept_quads: usize,
    occluder_count: usize,
}

impl WarpCullStats {
    /// Returns the number of quad references in the input plan.
    #[must_use]
    pub const fn original_quads(self) -> usize {
        self.original_quads
    }

    /// Returns the number of quad references removed from the plan.
    #[must_use]
    pub const fn culled_quads(self) -> usize {
        self.culled_quads
    }

    /// Returns the number of quad references retained in the plan.
    #[must_use]
    pub const fn kept_quads(self) -> usize {
        self.kept_quads
    }

    /// Returns the number of top-ranked verified opaque cores considered.
    #[must_use]
    pub const fn occluder_count(self) -> usize {
        self.occluder_count
    }
}

/// A rebuilt frame plan and its culling counters.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct WarpCulledPlan {
    plan: FramePlan,
    stats: WarpCullStats,
}

impl WarpCulledPlan {
    /// Returns the culling-safe frame plan.
    #[must_use]
    pub const fn plan(&self) -> &FramePlan {
        &self.plan
    }

    /// Returns the input and output quad counts.
    #[must_use]
    pub const fn stats(&self) -> WarpCullStats {
        self.stats
    }
}

#[derive(Clone, Copy)]
struct DrawRef {
    op_index: usize,
    range: PrimitiveRange,
}

#[derive(Clone, Copy)]
struct RegionQuad {
    op_index: usize,
    range_offset: usize,
    order: usize,
    quad: QuadInstance,
}

#[derive(Clone, Copy)]
struct Occluder {
    order: usize,
    bounds: kpui_scene::DamageRect,
    area: i128,
}

/// Removes only earlier quads fully covered by a later verified opaque core.
#[must_use]
pub fn cull_frame_plan_for_warp(plan: &FramePlan) -> WarpCulledPlan {
    let ops = effective_ops(plan);
    if !ops_and_ranges_are_valid(plan, &ops) {
        return unchanged(plan, plan.quads().len(), 0);
    }
    let original_quads = draw_reference_count(&ops);
    if plan.ops().is_empty()
        && plan
            .draw_streams()
            .iter()
            .any(|stream| stream.kind == PrimitiveKind::Quad)
    {
        return unchanged(plan, original_quads, 0);
    }
    let mut culled = HashSet::new();
    let mut occluder_count = 0;
    let mut cursor = 0;
    while cursor < ops.len() {
        if !matches!(ops[cursor], RenderOp::Draw(_)) {
            cursor += 1;
            continue;
        }
        let start = cursor;
        let mut draws = Vec::new();
        while let Some(op) = ops.get(cursor).copied() {
            if op.is_hard_barrier() {
                break;
            }
            let RenderOp::Draw(range) = op else {
                break;
            };
            draws.push(DrawRef {
                op_index: cursor,
                range,
            });
            cursor += 1;
        }
        occluder_count += cull_draw_region(plan, start, cursor, &draws, &mut culled);
    }
    let culled_quads = culled.len();
    if culled_quads == 0 {
        return unchanged(plan, original_quads, occluder_count);
    }
    let Some(rebuilt) = rebuild_plan(plan, &ops, &culled) else {
        return unchanged(plan, original_quads, 0);
    };
    WarpCulledPlan {
        plan: rebuilt,
        stats: WarpCullStats {
            original_quads,
            culled_quads,
            kept_quads: original_quads.saturating_sub(culled_quads),
            occluder_count,
        },
    }
}

/// Uses an implicit one-range draw when a legacy plan has no explicit operation list.
fn effective_ops(plan: &FramePlan) -> Vec<RenderOp> {
    if !plan.ops().is_empty() || plan.quads().is_empty() {
        return plan.ops().to_vec();
    }
    let Ok(count) = u32::try_from(plan.quads().len()) else {
        return Vec::new();
    };
    vec![RenderOp::Draw(PrimitiveRange { start: 0, count })]
}

/// Rejects malformed ranges and typed streams before any index remapping occurs.
fn ops_and_ranges_are_valid(plan: &FramePlan, ops: &[RenderOp]) -> bool {
    if plan
        .draw_streams()
        .iter()
        .any(|stream| usize::try_from(stream.op_index).map_or(true, |index| index > ops.len()))
    {
        return false;
    }
    let mut references = 0_usize;
    for op in ops {
        let RenderOp::Draw(range) = op else {
            continue;
        };
        let Ok(start) = usize::try_from(range.start) else {
            return false;
        };
        let Ok(count) = usize::try_from(range.count) else {
            return false;
        };
        let Some(end) = start.checked_add(count) else {
            return false;
        };
        if end > plan.quads().len() {
            return false;
        }
        let Some(total) = references.checked_add(count) else {
            return false;
        };
        references = total;
        if references > plan.quads().len() {
            return false;
        }
    }
    true
}

/// Returns the number of quad references represented by the operation stream.
fn draw_reference_count(ops: &[RenderOp]) -> usize {
    ops.iter()
        .filter_map(|op| match op {
            RenderOp::Draw(range) => usize::try_from(range.count).ok(),
            _ => None,
        })
        .sum()
}

/// Culls one contiguous draw region without crossing a typed glyph or sprite stream.
fn cull_draw_region(
    plan: &FramePlan,
    region_start: usize,
    region_end: usize,
    draws: &[DrawRef],
    culled: &mut HashSet<(usize, usize)>,
) -> usize {
    if has_interleaved_non_quad_stream(plan, region_start, region_end) {
        return 0;
    }
    let mut items = Vec::new();
    let mut order = 0;
    for draw in draws {
        let Ok(start) = usize::try_from(draw.range.start) else {
            return 0;
        };
        let Ok(count) = usize::try_from(draw.range.count) else {
            return 0;
        };
        for range_offset in 0..count {
            let Some(quad) = start
                .checked_add(range_offset)
                .and_then(|index| plan.quads().get(index))
                .copied()
            else {
                return 0;
            };
            items.push(RegionQuad {
                op_index: draw.op_index,
                range_offset,
                order,
                quad,
            });
            order += 1;
        }
    }
    let mut candidates: Vec<_> = items
        .iter()
        .filter_map(|item| {
            opaque_core_bounds(plan, item.quad).map(|bounds| Occluder {
                order: item.order,
                bounds,
                area: bounds.area(),
            })
        })
        .collect();
    candidates.sort_by(|left, right| {
        right
            .area
            .cmp(&left.area)
            .then_with(|| left.order.cmp(&right.order))
    });
    candidates.truncate(MAX_WARP_OCCLUDERS);
    let candidate_count = candidates.len();
    for item in &items {
        let Some(outer) = conservative_outer_bounds(item.quad) else {
            continue;
        };
        if candidates
            .iter()
            .any(|occluder| occluder.order > item.order && contains(occluder.bounds, outer))
        {
            culled.insert((item.op_index, item.range_offset));
        }
    }
    candidate_count
}

/// Detects typed glyph and sprite work scheduled anywhere inside a draw region.
fn has_interleaved_non_quad_stream(plan: &FramePlan, start: usize, end: usize) -> bool {
    plan.draw_streams().iter().any(|stream| {
        if stream.kind == PrimitiveKind::Quad {
            return false;
        }
        usize::try_from(stream.op_index).is_ok_and(|index| index >= start && index <= end)
    })
}

/// Returns an unchanged plan when geometry, ordering, or rebuilding is uncertain.
fn unchanged(plan: &FramePlan, original_quads: usize, occluder_count: usize) -> WarpCulledPlan {
    WarpCulledPlan {
        plan: plan.clone(),
        stats: WarpCullStats {
            original_quads,
            culled_quads: 0,
            kept_quads: original_quads,
            occluder_count,
        },
    }
}
