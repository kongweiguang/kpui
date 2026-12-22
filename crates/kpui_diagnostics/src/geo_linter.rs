// @author kongweiguang

//! Full geometry, interaction, overlap, and focus lint pass.

mod focus;
mod geometry;
mod interaction;
mod interval_tree;
mod model;
mod overflow;
mod overlap;

pub use model::{
    FocusBehavior, LintFrame, LintNode, LintPolicy, LintScratch, ScrollAxes, SemanticRole,
    TextBounds, TextOverflow, Visibility,
};
pub use overlap::MAX_REPORTED_OVERLAPS;

use crate::DiagnosticReport;

/// Runs all geometry and accessibility checks into a caller-owned report.
pub fn lint_frame(
    frame: &LintFrame<'_>,
    policy: &LintPolicy,
    scratch: &mut LintScratch,
    report: &mut DiagnosticReport,
) {
    scratch.prepare(frame.nodes());
    interaction::lint_duplicate_siblings(frame, scratch, report);
    geometry::lint_geometry(frame, scratch, report);
    overflow::lint_child_overflow(frame, scratch, report);
    overflow::lint_text_clipping(frame, scratch, report);
    interaction::lint_interaction(frame, policy, scratch, report);
    overlap::lint_overlaps(frame, scratch, report);
    focus::lint_focus(frame, scratch, report);
}

#[cfg(test)]
mod tests;
