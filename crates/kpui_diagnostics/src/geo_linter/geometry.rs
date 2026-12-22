// @author kongweiguang

//! Geometry projection, clipping, overflow, and text-bound lint rules.

use kpui_types::{Px, Rect};

use super::model::{LintFrame, LintNode, LintScratch};
use crate::{DiagCode, DiagnosticFact, DiagnosticReport, FactDetail, GeometryIssue, Phase};

pub(crate) fn emit(
    frame: &LintFrame<'_>,
    report: &mut DiagnosticReport,
    code: DiagCode,
    node: &LintNode<'_>,
    detail: FactDetail,
    message: &'static str,
) {
    let fact = DiagnosticFact::new(
        code,
        frame.frame,
        frame.revision,
        frame.scope,
        node.id,
        node.site,
        detail,
    );
    report.push(
        crate::Diagnostic::from_fact(fact, format!("node:{:x}", node.id.raw()), message)
            .with_phase(Phase::Layout),
    );
}

pub(crate) fn world_rect(node: &LintNode<'_>, rect: Rect<Px>) -> Option<Rect<Px>> {
    if !node.transform.is_finite() || !rect.is_valid_finite() {
        return None;
    }
    let points = [
        node.transform.transform_point(rect.origin),
        node.transform
            .transform_point(kpui_types::Point::new(Px(rect.max_x()), rect.origin.y)),
        node.transform
            .transform_point(kpui_types::Point::new(rect.origin.x, Px(rect.max_y()))),
        node.transform
            .transform_point(kpui_types::Point::new(Px(rect.max_x()), Px(rect.max_y()))),
    ];
    if points
        .iter()
        .any(|point| !point.x.0.is_finite() || !point.y.0.is_finite())
    {
        return None;
    }
    let min_x = points
        .iter()
        .map(|point| point.x.0)
        .fold(f32::INFINITY, f32::min);
    let min_y = points
        .iter()
        .map(|point| point.y.0)
        .fold(f32::INFINITY, f32::min);
    let max_x = points
        .iter()
        .map(|point| point.x.0)
        .fold(f32::NEG_INFINITY, f32::max);
    let max_y = points
        .iter()
        .map(|point| point.y.0)
        .fold(f32::NEG_INFINITY, f32::max);
    let transformed = Rect::from_xywh(min_x, min_y, max_x - min_x, max_y - min_y);
    transformed.is_valid_finite().then_some(transformed)
}

pub(crate) fn node_world_rect(node: &LintNode<'_>) -> Option<Rect<Px>> {
    world_rect(node, node.rect)
}

pub(crate) fn ancestor_clip(
    frame: &LintFrame<'_>,
    scratch: &LintScratch,
    index: usize,
) -> Option<Rect<Px>> {
    let node = &frame.nodes[index];
    let mut result = node.clip.and_then(|clip| world_rect(node, clip));
    let mut parent = node.parent;
    let mut steps = 0;
    while parent.is_defined() && steps < frame.nodes.len() {
        let Some(&parent_index) = scratch.node_indices.get(&parent) else {
            break;
        };
        let ancestor = &frame.nodes[parent_index];
        if let Some(clip) = ancestor.clip.and_then(|rect| world_rect(ancestor, rect)) {
            result = Some(result.map_or(clip, |current| current.intersect(clip)));
        }
        parent = ancestor.parent;
        steps += 1;
    }
    result
}

pub(crate) fn clipped_rect(
    frame: &LintFrame<'_>,
    scratch: &LintScratch,
    index: usize,
    rect: Rect<Px>,
) -> Rect<Px> {
    ancestor_clip(frame, scratch, index).map_or(rect, |clip| rect.intersect(clip))
}

pub(crate) fn exceeds(rect: Rect<Px>, clip: Rect<Px>) -> (f32, f32) {
    let x = (clip.origin.x.0 - rect.origin.x.0)
        .max(0.0)
        .max(rect.max_x() - clip.max_x());
    let y = (clip.origin.y.0 - rect.origin.y.0)
        .max(0.0)
        .max(rect.max_y() - clip.max_y());
    (x, y)
}

pub(crate) fn lint_geometry(
    frame: &LintFrame<'_>,
    _scratch: &LintScratch,
    report: &mut DiagnosticReport,
) {
    for node in frame.nodes {
        let rect = node.rect;
        let reason = if !node.transform.is_finite() {
            Some(GeometryIssue::InvalidTransform)
        } else if rect.size.width.0 < 0.0 || rect.size.height.0 < 0.0 {
            Some(GeometryIssue::NegativeSize)
        } else if !rect.origin.x.0.is_finite()
            || !rect.origin.y.0.is_finite()
            || !rect.size.width.0.is_finite()
            || !rect.size.height.0.is_finite()
        {
            Some(GeometryIssue::NonFinite)
        } else if !rect.max_x().is_finite() || !rect.max_y().is_finite() {
            Some(GeometryIssue::DerivedEdgeOverflow)
        } else if !rect.is_within_layout_extent() {
            Some(GeometryIssue::OutsideLayoutDomain)
        } else if node_world_rect(node).is_none() {
            Some(GeometryIssue::DerivedEdgeOverflow)
        } else if node_world_rect(node).is_some_and(|world| !world.is_within_layout_extent()) {
            Some(GeometryIssue::OutsideLayoutDomain)
        } else {
            None
        };
        if let Some(reason) = reason {
            emit(
                frame,
                report,
                DiagCode::NonFiniteGeometry,
                node,
                FactDetail::Geometry { reason },
                "invalid or out-of-domain geometry",
            );
        }
    }
}
