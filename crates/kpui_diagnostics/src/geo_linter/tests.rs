// @author kongweiguang

//! Positive and exemption fixtures for KUI001-KUI009 and overlap complexity.

use kpui_types::{
    Affine2D, LocalNodeKey, NodeId, NodeKey, Px, Rect, Revision, RowKey, ScopeId, SourceSite,
};

use super::{
    LintFrame, LintNode, LintPolicy, LintScratch, ScrollAxes, TextBounds, TextOverflow, Visibility,
    lint_frame,
};
use crate::{DiagCode, DiagnosticReport, FactDetail, TextClipKind};

fn id(value: u32) -> NodeId {
    NodeId::from_raw((1_u64 << 32) | u64::from(value))
}

fn node(value: u32, parent: u32, key: u64, rect: Rect<Px>) -> LintNode<'static> {
    LintNode::new(
        id(value),
        if parent == 0 {
            NodeId::INVALID
        } else {
            id(parent)
        },
        LocalNodeKey::semantic(NodeKey(key)),
        rect,
        SourceSite::synthetic("lint_fixture.rs", value, 1),
    )
}

fn run(nodes: &[LintNode<'_>]) -> DiagnosticReport {
    let frame = LintFrame::new(ScopeId::INVALID, 12, Revision(4), nodes);
    let mut scratch = LintScratch::new();
    let mut report = DiagnosticReport::new();
    lint_frame(&frame, &LintPolicy::default(), &mut scratch, &mut report);
    report
}

fn has(report: &DiagnosticReport, code: DiagCode) -> bool {
    report
        .diagnostics()
        .iter()
        .any(|diagnostic| diagnostic.code() == code)
}

/// Checks KUI001 duplicate detection and namespace separation.
#[test]
fn kui001_reports_namespaced_duplicates_and_ignores_cross_namespace_numeric_match() {
    let report = run(&duplicate_key_fixture());
    assert_duplicate_evidence(&report);
    assert!(!has(
        &run(&namespace_separation_fixture()),
        DiagCode::DuplicateSiblingKey
    ));
}

fn duplicate_key_fixture() -> Vec<LintNode<'static>> {
    let parent = node(1, 0, 1, Rect::from_xywh(0.0, 0.0, 100.0, 100.0));
    let key = NodeKey(0xabc);
    let row = RowKey::new(0xabc).unwrap();
    vec![
        parent,
        LintNode::new(
            id(2),
            id(1),
            LocalNodeKey::semantic(key),
            Rect::from_xywh(0.0, 0.0, 20.0, 20.0),
            SourceSite::synthetic("first.rs", 10, 2),
        ),
        LintNode::new(
            id(3),
            id(1),
            LocalNodeKey::semantic(key),
            Rect::from_xywh(22.0, 0.0, 20.0, 20.0),
            SourceSite::synthetic("second.rs", 20, 3),
        ),
        LintNode::new(
            id(4),
            id(1),
            LocalNodeKey::row(row),
            Rect::from_xywh(44.0, 0.0, 20.0, 20.0),
            SourceSite::synthetic("row.rs", 30, 4),
        ),
        LintNode::new(
            id(5),
            id(1),
            LocalNodeKey::row(row),
            Rect::from_xywh(66.0, 0.0, 20.0, 20.0),
            SourceSite::synthetic("row-duplicate.rs", 40, 5),
        ),
    ]
}

fn assert_duplicate_evidence(report: &DiagnosticReport) {
    let causes: Vec<_> = report
        .diagnostics()
        .iter()
        .filter_map(|item| {
            item.causes().iter().find_map(|cause| {
                if let crate::DiagnosticCause::DuplicateSibling(details) = cause {
                    Some(details)
                } else {
                    None
                }
            })
        })
        .collect();
    assert_eq!(causes.len(), 2);
    assert_eq!(
        (causes[0].first_site.line, causes[0].duplicate_site.line),
        (10, 20)
    );
    assert_eq!(causes[0].to_string(), "key:abc");
    assert_eq!(
        (causes[1].first_site.line, causes[1].duplicate_site.line),
        (30, 40)
    );
    assert!(causes[1].to_string().starts_with("row:"));
}

fn namespace_separation_fixture() -> Vec<LintNode<'static>> {
    let parent = node(1, 0, 1, Rect::from_xywh(0.0, 0.0, 100.0, 100.0));
    vec![
        parent,
        LintNode::new(
            id(5),
            id(1),
            LocalNodeKey::semantic(NodeKey(0x77)),
            Rect::from_xywh(0.0, 0.0, 20.0, 20.0),
            SourceSite::synthetic("a.rs", 1, 1),
        ),
        LintNode::new(
            id(6),
            id(1),
            LocalNodeKey {
                key: NodeKey(0x77),
                is_row_keyed: true,
            },
            Rect::from_xywh(22.0, 0.0, 20.0, 20.0),
            SourceSite::synthetic("b.rs", 2, 1),
        ),
    ]
}

/// Checks KUI002 rejects invalid geometry and accepts a finite in-domain box.
#[test]
fn kui002_flags_invalid_and_accepts_valid_geometry() {
    let invalid = [node(1, 0, 1, Rect::from_xywh(f32::NAN, 0.0, 2.0, 2.0))];
    let valid = [node(1, 0, 1, Rect::from_xywh(-4.0, 1.0, 20.0, 20.0))];
    assert!(has(&run(&invalid), DiagCode::NonFiniteGeometry));
    assert!(!has(&run(&valid), DiagCode::NonFiniteGeometry));
}

/// Checks KUI003 overflow and the scroll, intentional clip, and overlay exemptions.
#[test]
fn kui003_flags_overflow_and_respects_axis_and_layer_exemptions() {
    let parent = node(1, 0, 1, Rect::from_xywh(0.0, 0.0, 50.0, 50.0));
    let child = node(2, 1, 2, Rect::from_xywh(0.0, 0.0, 51.0, 20.0));
    assert!(has(&run(&[parent, child]), DiagCode::UnexpectedOverflow));
    let horizontal_scroll = parent.scrollable(ScrollAxes::Horizontal);
    assert!(!has(
        &run(&[horizontal_scroll, child]),
        DiagCode::UnexpectedOverflow
    ));
    assert!(!has(
        &run(&[parent.intentional_clip(true), child]),
        DiagCode::UnexpectedOverflow
    ));
    assert!(!has(
        &run(&[parent, child.overlay(true)]),
        DiagCode::UnexpectedOverflow
    ));
}

/// Checks advance and ink clipping categories and intentional text overflow policies.
#[test]
fn kui004_distinguishes_advance_from_ink_and_honors_ellipsis_and_scroll() {
    let parent = node(1, 0, 1, Rect::from_xywh(0.0, 0.0, 50.0, 40.0))
        .with_clip(Rect::from_xywh(0.0, 0.0, 50.0, 40.0));
    let advance = node(2, 1, 2, Rect::from_xywh(0.0, 0.0, 40.0, 20.0)).with_text(
        TextBounds {
            advance: Rect::from_xywh(0.0, 0.0, 60.0, 20.0),
            ink: Rect::from_xywh(0.0, 0.0, 62.0, 20.0),
        },
        TextOverflow::Clip,
    );
    let report = run(&[parent, advance]);
    let advance_fact = report
        .diagnostics()
        .iter()
        .find(|item| item.code() == DiagCode::UnintentionalTextClip)
        .and_then(|item| item.fact())
        .expect("text fact expected");
    assert!(matches!(
        advance_fact.detail,
        FactDetail::TextClip {
            kind: TextClipKind::AdvanceOverflow,
            ..
        }
    ));

    let ink_bounds = TextBounds {
        advance: Rect::from_xywh(0.0, 0.0, 40.0, 20.0),
        ink: Rect::from_xywh(0.0, 0.0, 60.0, 20.0),
    };
    let ink = node(2, 1, 2, Rect::from_xywh(0.0, 0.0, 40.0, 20.0))
        .with_text(ink_bounds, TextOverflow::Clip);
    let ink_report = run(&[parent, ink]);
    assert!(
        ink_report
            .diagnostics()
            .iter()
            .any(|item| item.fact().is_some_and(|fact| matches!(
                fact.detail,
                FactDetail::TextClip {
                    kind: TextClipKind::UnexpectedInkClip,
                    ..
                }
            )))
    );
    let ellipsis = ink.with_text(ink_bounds, TextOverflow::Ellipsis);
    let scroll = ink.with_text(ink_bounds, TextOverflow::Scroll);
    assert!(!has(
        &run(&[parent, ellipsis]),
        DiagCode::UnintentionalTextClip
    ));
    assert!(!has(
        &run(&[parent, scroll]),
        DiagCode::UnintentionalTextClip
    ));
}

/// Checks KUI005 effective hit area after clipping and singular transforms.
#[test]
fn kui005_flags_empty_hit_regions_and_respects_inactive_exemptions() {
    let parent = node(1, 0, 1, Rect::from_xywh(0.0, 0.0, 100.0, 100.0))
        .with_clip(Rect::from_xywh(0.0, 0.0, 10.0, 10.0));
    let clipped = node(2, 1, 2, Rect::from_xywh(20.0, 20.0, 30.0, 30.0)).actionable(true);
    assert!(has(
        &run(&[parent, clipped]),
        DiagCode::EmptyInteractiveHitbox
    ));
    let singular = node(3, 0, 3, Rect::from_xywh(0.0, 0.0, 20.0, 20.0))
        .actionable(true)
        .with_transform(Affine2D::scale(0.0, 1.0));
    assert!(has(&run(&[singular]), DiagCode::EmptyInteractiveHitbox));
    for exempt in [
        node(4, 0, 4, Rect::from_xywh(0.0, 0.0, 0.0, 0.0))
            .actionable(true)
            .with_visibility(Visibility::Hidden),
        node(5, 0, 5, Rect::from_xywh(0.0, 0.0, 0.0, 0.0))
            .actionable(true)
            .overscan(true),
        node(6, 0, 6, Rect::from_xywh(0.0, 0.0, 0.0, 0.0))
            .actionable(true)
            .modal_blocked(true),
        node(7, 0, 7, Rect::from_xywh(0.0, 0.0, 0.0, 0.0))
            .actionable(true)
            .disabled(true),
    ] {
        assert!(!has(&run(&[exempt]), DiagCode::EmptyInteractiveHitbox));
    }
}

mod interaction;
