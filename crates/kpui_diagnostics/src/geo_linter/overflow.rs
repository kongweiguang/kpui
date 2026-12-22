// @author kongweiguang

//! Parent overflow and shaped text clipping diagnostics.

use super::geometry::{ancestor_clip, emit, exceeds, node_world_rect, world_rect};
use super::model::{LintFrame, LintScratch, TextOverflow};
use crate::{Axis, DiagCode, DiagnosticReport, FactDetail, TextClipKind};

pub(super) fn lint_child_overflow(
    frame: &LintFrame<'_>,
    scratch: &LintScratch,
    report: &mut DiagnosticReport,
) {
    for node in frame.nodes() {
        let Some(&parent_index) = scratch.node_indices.get(&node.parent) else {
            continue;
        };
        let parent = &frame.nodes()[parent_index];
        if node.overlay || parent.intentional_clip {
            continue;
        }
        let Some(child_rect) = node_world_rect(node) else {
            continue;
        };
        let parent_rect = parent
            .clip
            .and_then(|clip| world_rect(parent, clip))
            .or_else(|| node_world_rect(parent));
        let Some(parent_rect) = parent_rect else {
            continue;
        };
        let (mut x, mut y) = exceeds(child_rect, parent_rect);
        if parent.scroll_x {
            x = 0.0;
        }
        if parent.scroll_y {
            y = 0.0;
        }
        if x > 0.5 || y > 0.5 {
            let axis = match (x > 0.5, y > 0.5) {
                (true, true) => Axis::Both,
                (true, false) => Axis::X,
                _ => Axis::Y,
            };
            emit(
                frame,
                report,
                DiagCode::UnexpectedOverflow,
                node,
                FactDetail::Overflow {
                    axis,
                    overflow_px: x.max(y),
                },
                "child exceeds its non-scrollable parent bounds",
            );
        }
    }
}

pub(super) fn lint_text_clipping(
    frame: &LintFrame<'_>,
    scratch: &LintScratch,
    report: &mut DiagnosticReport,
) {
    for (index, node) in frame.nodes().iter().enumerate() {
        let Some(text) = node.text_bounds else {
            continue;
        };
        if node.intentional_clip
            || matches!(
                node.text_overflow,
                TextOverflow::Ellipsis | TextOverflow::Scroll
            )
        {
            continue;
        }
        let Some(clip) = ancestor_clip(frame, scratch, index) else {
            continue;
        };
        let Some(advance) = world_rect(node, text.advance) else {
            continue;
        };
        let Some(ink) = world_rect(node, text.ink) else {
            continue;
        };
        let (advance_x, advance_y) = exceeds(advance, clip);
        let advance_overflow = advance_x.max(advance_y);
        let (ink_x, ink_y) = exceeds(ink, clip);
        let ink_overflow = ink_x.max(ink_y);
        if advance_overflow > 0.5 {
            emit(
                frame,
                report,
                DiagCode::UnintentionalTextClip,
                node,
                FactDetail::TextClip {
                    kind: TextClipKind::AdvanceOverflow,
                    overflow_px: advance_overflow,
                },
                "text advance exceeds its clip",
            );
        } else if ink_overflow > 0.5 {
            emit(
                frame,
                report,
                DiagCode::UnintentionalTextClip,
                node,
                FactDetail::TextClip {
                    kind: TextClipKind::UnexpectedInkClip,
                    overflow_px: ink_overflow,
                },
                "text ink exceeds its clip",
            );
        }
    }
}
