// @author kongweiguang

//! Focus reachability checks respecting traps, roving groups, and programmatic targets.

use super::geometry::emit;
use super::interaction::is_descendant;
use super::model::{FocusBehavior, LintFrame, LintScratch};
use crate::{DiagCode, DiagnosticReport, FactDetail};

/// Reports visible focus targets that no keyboard navigation path can reach.
pub(super) fn lint_focus(
    frame: &LintFrame<'_>,
    scratch: &LintScratch,
    report: &mut DiagnosticReport,
) {
    for (index, node) in frame.nodes().iter().enumerate() {
        if !node.focus.is_focusable() || !node.visible || node.disabled {
            continue;
        }
        if matches!(node.focus, FocusBehavior::ProgrammaticOnly) {
            continue;
        }
        if let Some(root) = frame.focus_trap_root
            && node.id != root
            && !is_descendant(frame, scratch, index, root)
        {
            continue;
        }
        if !node.focus.is_keyboard_reachable() {
            emit(
                frame,
                report,
                DiagCode::UnreachableFocusTarget,
                node,
                FactDetail::None,
                "focusable target is outside keyboard navigation reachability",
            );
        }
    }
}
