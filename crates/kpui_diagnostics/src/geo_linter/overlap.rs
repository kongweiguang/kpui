// @author kongweiguang

//! Plane-partitioned X sweep and augmented Y-interval overlap reporting.

use kpui_types::Rect;

use super::interaction::{actionable_hit_rect, is_descendant_with_ranges};
use super::interval_tree::IntervalTree;
use super::model::{LintFrame, LintScratch};
use crate::{DiagCode, DiagnosticFact, DiagnosticReport, FactDetail, Phase};

/// Maximum number of overlap pairs emitted by a single frame.
pub const MAX_REPORTED_OVERLAPS: usize = 64;

#[derive(Clone, Copy, Debug)]
pub(crate) struct SweepEvent {
    x: f32,
    entering: bool,
    index: usize,
}

struct OverlapQuery<'borrow, 'nodes, 'tree> {
    frame: &'borrow LintFrame<'nodes>,
    tree: &'borrow mut IntervalTree<'tree>,
    event: SweepEvent,
    rect: Rect<kpui_types::Px>,
    ranges: &'borrow std::collections::HashMap<kpui_types::NodeId, (usize, usize)>,
    hit_bounds: &'borrow [Option<Rect<kpui_types::Px>>],
    report: &'borrow mut DiagnosticReport,
    reported: &'borrow mut usize,
    capped: &'borrow mut bool,
    keep_scanning: &'borrow mut bool,
}

/// Finds same-plane actionable overlaps with output-sensitive interval queries.
pub(super) fn lint_overlaps(
    frame: &LintFrame<'_>,
    scratch: &mut LintScratch,
    report: &mut DiagnosticReport,
) {
    collect_sweep_events(frame, scratch);
    let mut reported = 0;
    let mut capped = false;
    for event_index in 0..scratch.events.len() {
        let event = scratch.events[event_index];
        if process_event(frame, scratch, report, event, &mut reported, &mut capped) {
            break;
        }
    }
}

fn collect_sweep_events(frame: &LintFrame<'_>, scratch: &mut LintScratch) {
    scratch.events.clear();
    for (index, node) in frame.nodes().iter().enumerate() {
        let Some(rect) = actionable_hit_rect(frame, scratch, index) else {
            continue;
        };
        scratch.hit_bounds[index] = Some(rect);
        scratch.events.push(SweepEvent {
            x: rect.origin.x.0,
            entering: true,
            index,
        });
        scratch.events.push(SweepEvent {
            x: rect.max_x(),
            entering: false,
            index,
        });
        scratch.plane_roots.entry(node.plane).or_insert(None);
    }
    scratch.events.sort_by(|left, right| {
        left.x
            .total_cmp(&right.x)
            .then_with(|| left.entering.cmp(&right.entering))
            .then_with(|| left.index.cmp(&right.index))
    });
}

fn process_event(
    frame: &LintFrame<'_>,
    scratch: &mut LintScratch,
    report: &mut DiagnosticReport,
    event: SweepEvent,
    reported: &mut usize,
    capped: &mut bool,
) -> bool {
    let nodes = frame.nodes();
    let plane = nodes[event.index].plane;
    let root = scratch.plane_roots.get(&plane).copied().flatten();
    let rect = scratch.hit_bounds[event.index].unwrap_or_default();
    let ranges = &scratch.node_ranges;
    let hit_bounds = &scratch.hit_bounds;
    let mut tree = IntervalTree::new(&mut scratch.interval_nodes, root);
    let mut keep_scanning = true;
    if event.entering {
        query_entering_event(OverlapQuery {
            frame,
            tree: &mut tree,
            event,
            rect,
            ranges,
            hit_bounds,
            report,
            reported,
            capped,
            keep_scanning: &mut keep_scanning,
        });
        tree.insert(event.index, rect.origin.y.0, rect.max_y());
    } else {
        tree.remove(event.index);
    }
    let next_root = tree.root();
    scratch.plane_roots.insert(plane, next_root);
    if *capped && let Some(last) = report.last_mut() {
        last.mark_overlap_capped();
    }
    !keep_scanning
}

fn query_entering_event(query: OverlapQuery<'_, '_, '_>) {
    let OverlapQuery {
        frame,
        tree,
        event,
        rect,
        ranges,
        hit_bounds,
        report,
        reported,
        capped,
        keep_scanning,
    } = query;
    let nodes = frame.nodes();
    tree.query(rect.origin.y.0, rect.max_y(), |other_index| {
        let current = &nodes[event.index];
        let other = &nodes[other_index];
        if current.hit_priority != other.hit_priority
            || is_descendant_with_ranges(nodes, ranges, event.index, other.id)
            || is_descendant_with_ranges(nodes, ranges, other_index, current.id)
        {
            return true;
        }
        let Some(other_rect) = hit_bounds[other_index] else {
            return true;
        };
        let width = (rect.max_x().min(other_rect.max_x())
            - rect.origin.x.0.max(other_rect.origin.x.0))
        .max(0.0);
        let height = (rect.max_y().min(other_rect.max_y())
            - rect.origin.y.0.max(other_rect.origin.y.0))
        .max(0.0);
        let area = f64::from(width) * f64::from(height);
        if area > 1.0 {
            if *reported >= MAX_REPORTED_OVERLAPS {
                *capped = true;
                *keep_scanning = false;
                return false;
            }
            push_overlap(frame, report, current, other, area);
            *reported += 1;
        }
        true
    });
}

fn push_overlap(
    frame: &LintFrame<'_>,
    report: &mut DiagnosticReport,
    current: &super::model::LintNode<'_>,
    other: &super::model::LintNode<'_>,
    area: f64,
) {
    let fact = DiagnosticFact::new(
        DiagCode::OverlappingHitboxes,
        frame.frame_number(),
        frame.revision(),
        frame.scope(),
        current.id,
        current.site,
        FactDetail::Overlap {
            other: other.id,
            area_px2: area as f32,
            capped: false,
        },
    );
    report.push(
        crate::Diagnostic::from_fact(
            fact,
            format!("node:{:x}", current.id.raw()),
            "same-plane actionable targets overlap",
        )
        .with_phase(Phase::PaintAndSemantics),
    );
}
#[cfg(test)]
mod tests {
    use super::MAX_REPORTED_OVERLAPS;

    /// Locks the per-frame overlap output bound.
    #[test]
    fn overlap_report_cap_is_fixed() {
        assert_eq!(MAX_REPORTED_OVERLAPS, 64);
    }
}
