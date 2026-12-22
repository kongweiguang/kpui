// @author kongweiguang

//! KUI001 and KUI005-KUI008 interaction identity, hit-area, and accessible-name checks.

use kpui_types::{NodeId, Px, Rect};

use crate::{
    DiagCode, DiagnosticCause, DiagnosticFact, DiagnosticReport, DuplicateSibling, FactDetail,
    Phase, RollbackOutcome,
};

use super::geometry::{clipped_rect, emit, world_rect};
use super::model::{LintFrame, LintNode, LintPolicy, LintScratch, SemanticRole};

/// Reports duplicate siblings only when parent and explicit local namespace both match.
pub(super) fn lint_duplicate_siblings(
    frame: &LintFrame<'_>,
    scratch: &mut LintScratch,
    report: &mut DiagnosticReport,
) {
    for (index, node) in frame.nodes().iter().enumerate() {
        if !node.local_key.is_defined() {
            continue;
        }
        let key = (node.parent, node.local_key);
        if let Some(&first_index) = scratch.duplicate_keys.get(&key) {
            let first = &frame.nodes()[first_index];
            let duplicate = DuplicateSibling {
                parent: node.parent,
                local_key: node.local_key,
                first_site: first.site,
                duplicate_site: node.site,
                rollback: RollbackOutcome::RolledBackToCommitted,
            };
            let fact = DiagnosticFact::new(
                DiagCode::DuplicateSiblingKey,
                frame.frame_number(),
                frame.revision(),
                frame.scope(),
                node.id,
                node.site,
                FactDetail::DuplicateSibling {
                    parent: node.parent,
                    local_key: node.local_key,
                    first_site: first.site,
                    duplicate_site: node.site,
                },
            );
            report.push(
                crate::Diagnostic::from_fact(
                    fact,
                    format!("node:{:x}", node.id.raw()),
                    "duplicate namespaced sibling key",
                )
                .with_phase(Phase::Emit)
                .with_cause(DiagnosticCause::DuplicateSibling(duplicate)),
            );
        } else {
            scratch.duplicate_keys.insert(key, index);
        }
    }
}

pub(super) fn lint_interaction(
    frame: &LintFrame<'_>,
    policy: &LintPolicy,
    scratch: &mut LintScratch,
    report: &mut DiagnosticReport,
) {
    for (index, node) in frame.nodes().iter().enumerate() {
        if !node.actionable || !node.visible || node.disabled || node.overscan || node.modal_blocked
        {
            continue;
        }
        let hit = effective_hit_rect(frame, scratch, index, true);
        if hit.size.width.0 <= 0.0 || hit.size.height.0 <= 0.0 {
            emit(
                frame,
                report,
                DiagCode::EmptyInteractiveHitbox,
                node,
                FactDetail::HitArea {
                    width_px: hit.size.width.0,
                    height_px: hit.size.height.0,
                },
                "interactive control has no effective hit area",
            );
            continue;
        }
        let minimum = policy.min_hit_target_px();
        if !node.inline_link && (hit.size.width.0 < minimum || hit.size.height.0 < minimum) {
            emit(
                frame,
                report,
                DiagCode::UndersizedHitTarget,
                node,
                FactDetail::HitTarget {
                    width_px: hit.size.width.0,
                    height_px: hit.size.height.0,
                    minimum_px: minimum,
                },
                "effective interactive target is below the configured minimum",
            );
        }
    }
    lint_accessible_names(frame, scratch, report);
}

fn effective_hit_rect(
    frame: &LintFrame<'_>,
    scratch: &LintScratch,
    index: usize,
    include_slop: bool,
) -> Rect<Px> {
    let node = &frame.nodes()[index];
    if node.transform.inverse().is_none() {
        return Rect::from_xywh(0.0, 0.0, 0.0, 0.0);
    }
    let local = if include_slop {
        Rect::from_xywh(
            node.rect.origin.x.0 - node.hit_slop.left.0,
            node.rect.origin.y.0 - node.hit_slop.top.0,
            node.rect.size.width.0 + node.hit_slop.left.0 + node.hit_slop.right.0,
            node.rect.size.height.0 + node.hit_slop.top.0 + node.hit_slop.bottom.0,
        )
    } else {
        node.rect
    };
    let Some(world) = world_rect(node, local) else {
        return Rect::from_xywh(0.0, 0.0, 0.0, 0.0);
    };
    clipped_rect(frame, scratch, index, world)
}

fn lint_accessible_names(
    frame: &LintFrame<'_>,
    scratch: &LintScratch,
    report: &mut DiagnosticReport,
) {
    for (index, node) in frame.nodes().iter().enumerate() {
        if !(node.actionable || node.focus.is_focusable()) {
            continue;
        }
        if node.role == SemanticRole::Decoration && !node.actionable {
            continue;
        }
        let explicit = node
            .accessible_label
            .is_some_and(|value| !value.trim().is_empty());
        let own_text = node
            .text_content
            .is_some_and(|value| !value.trim().is_empty());
        let descendant_text =
            frame
                .nodes()
                .iter()
                .enumerate()
                .any(|(candidate_index, candidate)| {
                    candidate_index != index
                        && candidate
                            .text_content
                            .is_some_and(|value| !value.trim().is_empty())
                        && is_descendant(frame, scratch, candidate_index, node.id)
                });
        let referenced = node
            .labelled_by
            .and_then(|id| scratch.node_indices.get(&id).copied())
            .is_some_and(|target| {
                let label = &frame.nodes()[target];
                label
                    .accessible_label
                    .is_some_and(|value| !value.trim().is_empty())
                    || label
                        .text_content
                        .is_some_and(|value| !value.trim().is_empty())
            });
        if !(explicit || own_text || descendant_text || referenced) {
            emit(
                frame,
                report,
                DiagCode::MissingAccessibleName,
                node,
                FactDetail::None,
                "interactive or focusable node has no accessible name",
            );
        }
    }
}

pub(crate) fn is_descendant(
    frame: &LintFrame<'_>,
    scratch: &LintScratch,
    candidate: usize,
    ancestor: NodeId,
) -> bool {
    is_descendant_with_ranges(frame.nodes(), &scratch.node_ranges, candidate, ancestor)
}

pub(crate) fn is_descendant_with_ranges(
    nodes: &[LintNode<'_>],
    ranges: &std::collections::HashMap<NodeId, (usize, usize)>,
    candidate: usize,
    ancestor: NodeId,
) -> bool {
    let Some(&(ancestor_start, ancestor_end)) = ranges.get(&ancestor) else {
        return false;
    };
    let Some(&(candidate_start, candidate_end)) = ranges.get(&nodes[candidate].id) else {
        return false;
    };
    ancestor_start <= candidate_start && candidate_end <= ancestor_end
}

pub(crate) fn actionable_hit_rect(
    frame: &LintFrame<'_>,
    scratch: &LintScratch,
    index: usize,
) -> Option<Rect<Px>> {
    let node = &frame.nodes()[index];
    if !node.actionable || !node.visible || node.disabled || node.overscan || node.modal_blocked {
        return None;
    }
    let rect = effective_hit_rect(frame, scratch, index, true);
    (rect.size.width.0 > 0.0 && rect.size.height.0 > 0.0).then_some(rect)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo_linter::{LintNode, SemanticRole};
    use kpui_types::{LocalNodeKey, NodeKey, SourceSite};

    fn node(id: u32, parent: u32, key: u64, rect: Rect<Px>) -> LintNode<'static> {
        LintNode::new(
            NodeId::from_raw((1_u64 << 32) | u64::from(id)),
            if parent == 0 {
                NodeId::INVALID
            } else {
                NodeId::from_raw((1_u64 << 32) | u64::from(parent))
            },
            LocalNodeKey::semantic(NodeKey(key)),
            rect,
            SourceSite::synthetic("interaction.rs", id, 1),
        )
    }

    /// Checks duplicate identity includes both parent and row namespace bits.
    #[test]
    fn namespaced_sibling_duplicate_has_both_sites_and_stable_display() {
        let parent = NodeId::from_raw((1_u64 << 32) | 9);
        let key = NodeKey(0xabc);
        let nodes = [
            node(1, 9, key.0, Rect::from_xywh(0.0, 0.0, 1.0, 1.0)),
            node(2, 9, key.0, Rect::from_xywh(2.0, 0.0, 1.0, 1.0)),
            node(3, 9, key.0, Rect::from_xywh(4.0, 0.0, 1.0, 1.0)).with_role(SemanticRole::Text),
        ];
        let mut scratch = LintScratch::new();
        let mut report = DiagnosticReport::new();
        let frame = LintFrame::new(
            kpui_types::ScopeId::INVALID,
            1,
            kpui_types::Revision::INITIAL,
            &nodes,
        );
        scratch.prepare(&nodes);
        lint_duplicate_siblings(&frame, &mut scratch, &mut report);
        assert_eq!(report.len(), 2);
        let cause = match &report.diagnostics()[0].causes()[0] {
            DiagnosticCause::DuplicateSibling(value) => value,
            other => panic!("{other:?}"),
        };
        assert_eq!(cause.parent, parent);
        assert_eq!(cause.first_site.line, 1);
        assert_eq!(cause.duplicate_site.line, 2);
        assert_eq!(cause.to_string(), "key:abc");
        let row = DuplicateSibling {
            local_key: LocalNodeKey {
                key,
                is_row_keyed: true,
            },
            ..*cause
        };
        assert_eq!(row.to_string(), "row:abc");
    }
}
