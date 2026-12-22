// @author kongweiguang

//! KUI006 same-plane overlap and sweep complexity fixtures.

use super::{has, id, node, run};
use crate::geo_linter::{
    FocusBehavior, LintFrame, LintPolicy, LintScratch, SemanticRole, lint_frame,
};
use crate::{DiagCode, DiagnosticReport, FactDetail};
use kpui_types::{Edges, Px, Rect, Revision, ScopeId};

/// Checks KUI006 overlap area, plane, ancestry, priority, and cap behavior.
#[test]
fn kui006_reports_only_ambiguous_same_plane_overlap_above_one_square_pixel() {
    let first = node(1, 0, 1, Rect::from_xywh(0.0, 0.0, 20.0, 20.0))
        .actionable(true)
        .with_accessibility(Some("first"), None, None);
    let overlapping = node(2, 0, 2, Rect::from_xywh(10.0, 0.0, 20.0, 20.0))
        .actionable(true)
        .with_accessibility(Some("second"), None, None);
    assert!(has(
        &run(&[first, overlapping]),
        DiagCode::OverlappingHitboxes
    ));
    let tiny = node(3, 0, 3, Rect::from_xywh(19.99, 0.0, 20.0, 20.0))
        .actionable(true)
        .with_accessibility(Some("tiny"), None, None);
    assert!(!has(&run(&[first, tiny]), DiagCode::OverlappingHitboxes));
    let other_plane = overlapping.with_hit_routing(1, 0);
    assert!(!has(
        &run(&[first, other_plane]),
        DiagCode::OverlappingHitboxes
    ));
    let priority = overlapping.with_hit_routing(0, 2);
    assert!(!has(
        &run(&[first, priority]),
        DiagCode::OverlappingHitboxes
    ));
    let parent = node(10, 0, 10, Rect::from_xywh(0.0, 0.0, 60.0, 60.0))
        .actionable(true)
        .with_accessibility(Some("parent"), None, None);
    let child = node(11, 10, 11, Rect::from_xywh(0.0, 0.0, 40.0, 40.0))
        .actionable(true)
        .with_accessibility(Some("child"), None, None);
    assert!(!has(&run(&[parent, child]), DiagCode::OverlappingHitboxes));

    let stacked: Vec<_> = (0..12)
        .map(|index| {
            node(
                index + 20,
                0,
                u64::from(index + 20),
                Rect::from_xywh(0.0, 0.0, 30.0, 30.0),
            )
            .actionable(true)
            .with_accessibility(Some("stacked"), None, None)
        })
        .collect();
    let capped = run(&stacked);
    let overlaps: Vec<_> = capped
        .diagnostics()
        .iter()
        .filter(|item| item.code() == DiagCode::OverlappingHitboxes)
        .collect();
    assert_eq!(overlaps.len(), 64);
    assert!(overlaps.last().is_some_and(|item| matches!(
        item.fact().map(|fact| fact.detail),
        Some(FactDetail::Overlap { capped: true, .. })
    )));
}

/// Checks minimum hit target policy after slop, clipping, and inline-link exemption.
#[test]
fn kui007_flags_small_target_and_accepts_slop_inline_links_and_policy_limit() {
    let small = node(1, 0, 1, Rect::from_xywh(0.0, 0.0, 12.0, 15.0))
        .actionable(true)
        .with_accessibility(Some("small"), None, None);
    assert!(has(&run(&[small]), DiagCode::UndersizedHitTarget));
    let expanded = small.with_hit_slop(Edges::all(Px(5.0)));
    assert!(!has(&run(&[expanded]), DiagCode::UndersizedHitTarget));
    assert!(!has(
        &run(&[small.inline_link(true)]),
        DiagCode::UndersizedHitTarget
    ));
    let twenty_two = node(2, 0, 2, Rect::from_xywh(0.0, 0.0, 22.0, 22.0))
        .actionable(true)
        .with_accessibility(Some("target"), None, None);
    let twenty_two_nodes = [twenty_two];
    let frame = LintFrame::new(ScopeId::INVALID, 1, Revision::INITIAL, &twenty_two_nodes);
    let mut report = DiagnosticReport::new();
    lint_frame(
        &frame,
        &LintPolicy::new().with_min_hit_target_px(24.0),
        &mut LintScratch::new(),
        &mut report,
    );
    assert!(has(&report, DiagCode::UndersizedHitTarget));
}

/// Checks explicit labels, readable descendants, references, decoration, and missing names.
#[test]
fn kui008_resolves_accessible_names_from_all_supported_sources() {
    let missing = node(1, 0, 1, Rect::from_xywh(0.0, 0.0, 30.0, 30.0)).actionable(true);
    assert!(has(&run(&[missing]), DiagCode::MissingAccessibleName));
    let explicit = missing.with_accessibility(Some("Save"), None, None);
    assert!(!has(&run(&[explicit]), DiagCode::MissingAccessibleName));
    let parent = node(2, 0, 2, Rect::from_xywh(0.0, 0.0, 40.0, 40.0)).actionable(true);
    let child = node(3, 2, 3, Rect::from_xywh(0.0, 0.0, 20.0, 20.0)).with_accessibility(
        None,
        Some("Save"),
        None,
    );
    assert!(!has(
        &run(&[parent, child]),
        DiagCode::MissingAccessibleName
    ));
    let label = node(4, 0, 4, Rect::from_xywh(0.0, 0.0, 10.0, 10.0)).with_accessibility(
        None,
        Some("Name"),
        None,
    );
    let referenced = node(5, 0, 5, Rect::from_xywh(0.0, 0.0, 30.0, 30.0))
        .actionable(true)
        .with_accessibility(None, None, Some(id(4)));
    assert!(!has(
        &run(&[label, referenced]),
        DiagCode::MissingAccessibleName
    ));
    let decoration =
        node(6, 0, 6, Rect::from_xywh(0.0, 0.0, 1.0, 1.0)).with_role(SemanticRole::Decoration);
    assert!(!has(&run(&[decoration]), DiagCode::MissingAccessibleName));
}

/// Checks focus traps, roving groups, programmatic-only targets, and unreachable targets.
#[test]
fn kui009_checks_keyboard_reachability_inside_active_focus_trap() {
    let unreachable = node(1, 0, 1, Rect::from_xywh(0.0, 0.0, 30.0, 30.0))
        .with_focus(FocusBehavior::Unreachable)
        .with_accessibility(Some("focus"), None, None);
    assert!(has(&run(&[unreachable]), DiagCode::UnreachableFocusTarget));
    let programmatic = unreachable.with_focus(FocusBehavior::ProgrammaticOnly);
    let roving = unreachable.with_focus(FocusBehavior::Roving {
        reachable_by_arrow: true,
    });
    let tab = unreachable.with_focus(FocusBehavior::TabStop);
    assert!(!has(
        &run(&[programmatic]),
        DiagCode::UnreachableFocusTarget
    ));
    assert!(!has(&run(&[roving]), DiagCode::UnreachableFocusTarget));
    assert!(!has(&run(&[tab]), DiagCode::UnreachableFocusTarget));
    let background = unreachable;
    let trap = node(10, 0, 10, Rect::from_xywh(0.0, 0.0, 100.0, 100.0));
    let inside = node(11, 10, 11, Rect::from_xywh(0.0, 0.0, 30.0, 30.0))
        .with_focus(FocusBehavior::TabStop)
        .with_accessibility(Some("inside"), None, None);
    let trap_nodes = [background, trap, inside];
    let frame =
        LintFrame::new(ScopeId::INVALID, 1, Revision::INITIAL, &trap_nodes).with_focus_trap(id(10));
    let mut report = DiagnosticReport::new();
    lint_frame(
        &frame,
        &LintPolicy::default(),
        &mut LintScratch::new(),
        &mut report,
    );
    assert!(!has(&report, DiagCode::UnreachableFocusTarget));
}

/// Measures large disjoint and dense fixtures without flaky debug timing assertions.
#[test]
fn overlap_sweep_completes_large_disjoint_and_stacked_fixtures() {
    let disjoint: Vec<_> = (0..2_000)
        .map(|index| {
            node(
                index + 1,
                0,
                u64::from(index + 1),
                Rect::from_xywh(index as f32 * 24.0, 0.0, 20.0, 20.0),
            )
            .actionable(true)
            .with_accessibility(Some("control"), None, None)
        })
        .collect();
    let report = run(&disjoint);
    assert!(!has(&report, DiagCode::OverlappingHitboxes));

    let mut mixed: Vec<_> = (0..2_500)
        .map(|index| {
            node(
                index + 3_000,
                0,
                u64::from(index + 3_000),
                Rect::from_xywh(index as f32 * 24.0, 0.0, 20.0, 20.0),
            )
            .actionable(true)
            .with_accessibility(Some("control"), None, None)
        })
        .collect();
    mixed.extend((0..200).map(|index| {
        node(
            index + 6_000,
            0,
            u64::from(index + 6_000),
            Rect::from_xywh(0.0, 100.0, 30.0, 30.0),
        )
        .actionable(true)
        .with_accessibility(Some("stacked"), None, None)
    }));
    let dense = run(&mixed);
    assert_eq!(
        dense
            .diagnostics()
            .iter()
            .filter(|item| item.code() == DiagCode::OverlappingHitboxes)
            .count(),
        64
    );
}
