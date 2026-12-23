// @author kongweiguang

//! Oracle 2 recomputes geometry, interaction, IME, and frame plans from committed state.

use super::report::{self, ReportContext};
use super::{DivergenceKind, DivergenceReport, OracleLabel};
use crate::runtime::{TestApplication, TestRuntime};
use kpui::layout::LayoutBox;
use kpui::runtime::{DerivedFrameSnapshot, FramePipeline};
use kpui_types::{DevicePx, ImeTargetSnapshot, NodeId, Point, Px, Rect, Size};
use std::collections::{BTreeMap, BTreeSet};

const LAYOUT_EPSILON_PX: f32 = 1.0e-3;

/// Builds one cold projection from the exact committed kernel, nodes, and presentation inputs.
pub(super) fn cold_snapshot<A: TestApplication>(
    runtime: &TestRuntime<A>,
    context: &ReportContext,
) -> Result<DerivedFrameSnapshot, DivergenceReport> {
    let scopes = runtime.kernel().committed_scopes().collect::<Vec<_>>();
    let input = runtime
        .committed_frame_input(&scopes, runtime.text_backend())
        .map_err(|error| {
            report::divergence(
                OracleLabel::DerivedState,
                DivergenceKind::Layout,
                "root",
                context,
                "valid cold committed-frame input",
                format!("{error:?}"),
            )
        })?;
    FramePipeline::default()
        .project_snapshot(&input)
        .map_err(|error| {
            report::divergence(
                OracleLabel::DerivedState,
                DivergenceKind::Layout,
                "root",
                context,
                "successful cold committed-frame projection",
                format!("{error:?}"),
            )
        })
}

/// Compares all retained derived channels against a fresh default pipeline.
pub(super) fn compare<A: TestApplication>(
    runtime: &TestRuntime<A>,
    context: &ReportContext,
) -> Result<(), DivergenceReport> {
    let cold = cold_snapshot(runtime, context)?;
    let retained = runtime.derived_snapshot().ok_or_else(|| {
        report::divergence(
            OracleLabel::DerivedState,
            DivergenceKind::Layout,
            "root",
            context,
            "retained derived snapshot",
            "no committed snapshot",
        )
    })?;
    compare_layouts(
        runtime,
        cold.layout_boxes(),
        retained.layout_boxes(),
        context,
    )?;
    compare_snapped_bounds(
        runtime,
        cold.snapped_bounds(),
        retained.snapped_bounds(),
        context,
    )?;
    compare_hit_tests(runtime, &cold, retained, context)?;
    compare_ime(runtime, cold.ime_target(), retained.ime_target(), context)?;
    compare_plan(
        "frame_plan",
        cold.frame_plan(),
        retained.frame_plan(),
        context,
    )?;
    compare_plan(
        "painter_plan",
        cold.painter_plan(),
        retained.painter_plan(),
        context,
    )
}

/// Compares logical layout records by canonical node path with finite `1e-3 Px` tolerance.
fn compare_layouts(
    runtime: &TestRuntime<impl TestApplication>,
    expected: &[(NodeId, LayoutBox)],
    actual: &[(NodeId, LayoutBox)],
    context: &ReportContext,
) -> Result<(), DivergenceReport> {
    let expected = layout_map(runtime, expected);
    let actual = layout_map(runtime, actual);
    for path in merged_paths(&expected, &actual) {
        match (expected.get(&path), actual.get(&path)) {
            (Some((expected_node, expected_box)), Some((actual_node, actual_box)))
                if expected_node == actual_node && layout_equal(expected_box, actual_box) => {}
            (expected_box, actual_box) => {
                return Err(report::divergence(
                    OracleLabel::DerivedState,
                    DivergenceKind::Layout,
                    path,
                    context,
                    format!("{expected_box:?}"),
                    format!("{actual_box:?}"),
                ));
            }
        }
    }
    Ok(())
}

/// Indexes layout output by stable paths so the first error does not depend on hash order.
fn layout_map(
    runtime: &TestRuntime<impl TestApplication>,
    boxes: &[(NodeId, LayoutBox)],
) -> BTreeMap<String, (NodeId, LayoutBox)> {
    boxes
        .iter()
        .map(|(node, layout)| (node_path(runtime, *node), (*node, *layout)))
        .collect()
}

/// Checks every floating layout channel for finiteness and the frozen logical tolerance.
fn layout_equal(expected: &LayoutBox, actual: &LayoutBox) -> bool {
    let floats_match = [
        (expected.x, actual.x),
        (expected.y, actual.y),
        (expected.width, actual.width),
        (expected.height, actual.height),
        (expected.baseline, actual.baseline),
    ]
    .into_iter()
    .all(|(left, right)| {
        left.is_finite() && right.is_finite() && (left - right).abs() <= LAYOUT_EPSILON_PX
    });
    floats_match
        && expected.clip == actual.clip
        && expected.transform == actual.transform
        && expected.dependencies == actual.dependencies
        && expected.flags == actual.flags
}

/// Requires exact shared-edge-snapped bounds and live node identities.
fn compare_snapped_bounds(
    runtime: &TestRuntime<impl TestApplication>,
    expected: &[(NodeId, Rect<DevicePx>)],
    actual: &[(NodeId, Rect<DevicePx>)],
    context: &ReportContext,
) -> Result<(), DivergenceReport> {
    let expected = expected
        .iter()
        .map(|(node, bounds)| (node_path(runtime, *node), (*node, *bounds)))
        .collect::<BTreeMap<_, _>>();
    let actual = actual
        .iter()
        .map(|(node, bounds)| (node_path(runtime, *node), (*node, *bounds)))
        .collect::<BTreeMap<_, _>>();
    for path in merged_paths(&expected, &actual) {
        if expected.get(&path) != actual.get(&path) {
            return Err(report::divergence(
                OracleLabel::DerivedState,
                DivergenceKind::SnappedBounds,
                path.clone(),
                context,
                format!("{:?}", expected.get(&path)),
                format!("{:?}", actual.get(&path)),
            ));
        }
    }
    Ok(())
}

/// Samples viewport landmarks, grid cells, all snapped node centers, and any injected stale point.
fn compare_hit_tests<A: TestApplication>(
    runtime: &TestRuntime<A>,
    cold: &DerivedFrameSnapshot,
    retained: &DerivedFrameSnapshot,
    context: &ReportContext,
) -> Result<(), DivergenceReport> {
    let samples = hit_test_samples(
        runtime.config().viewport(),
        runtime.config().scale_factor(),
        cold.snapped_bounds(),
        retained.snapped_bounds(),
    );
    #[cfg(test)]
    let samples = {
        let mut points = samples;
        if let Some(point) = runtime.stale_hit_test_point()
            && !points.contains(&point)
        {
            points.push(point);
        }
        points
    };
    for point in samples {
        let expected = cold.hit_test(point);
        let actual = runtime.retained_hit_test(point);
        if expected != actual {
            let path = expected.or(actual).map_or_else(
                || format!("hit-test:{:.3},{:.3}", point.x.0, point.y.0),
                |node| node_path(runtime, node),
            );
            return Err(report::divergence(
                OracleLabel::DerivedState,
                DivergenceKind::HitTest,
                path,
                context,
                format!("{expected:?}"),
                format!("{actual:?}"),
            ));
        }
    }
    Ok(())
}

/// Returns viewport landmarks, a deterministic grid, and logical centers for every snapped node.
pub(crate) fn hit_test_samples(
    viewport: Size<Px>,
    scale_factor: f32,
    cold_bounds: &[(NodeId, Rect<DevicePx>)],
    retained_bounds: &[(NodeId, Rect<DevicePx>)],
) -> Vec<Point<Px>> {
    const COLUMNS: u32 = 13;
    const ROWS: u32 = 9;
    let mut points = Vec::with_capacity(
        (COLUMNS * ROWS) as usize + 5 + cold_bounds.len() + retained_bounds.len(),
    );
    let center = Point::new(Px(viewport.width.0 * 0.5), Px(viewport.height.0 * 0.5));
    for point in [
        Point::new(Px(0.0), Px(0.0)),
        Point::new(Px(viewport.width.0), Px(0.0)),
        Point::new(Px(0.0), Px(viewport.height.0)),
        Point::new(Px(viewport.width.0), Px(viewport.height.0)),
        center,
    ] {
        push_hit_test_sample(&mut points, point);
    }
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let x = (column as f32 + 0.5) * viewport.width.0 / COLUMNS as f32;
            let y = (row as f32 + 0.5) * viewport.height.0 / ROWS as f32;
            push_hit_test_sample(&mut points, Point::new(Px(x), Px(y)));
        }
    }
    for (_, bounds) in cold_bounds.iter().chain(retained_bounds) {
        let x = (bounds.origin.x.0 as f32 + bounds.size.width.0 as f32 * 0.5) / scale_factor;
        let y = (bounds.origin.y.0 as f32 + bounds.size.height.0 as f32 * 0.5) / scale_factor;
        push_hit_test_sample(&mut points, Point::new(Px(x), Px(y)));
    }
    points
}

/// Adds a sample once so overlapping node centers remain deterministic and inexpensive to compare.
fn push_hit_test_sample(points: &mut Vec<Point<Px>>, point: Point<Px>) {
    if !points.contains(&point) {
        points.push(point);
    }
}

/// Compares target presence, session, revision, and both logical rectangles.
fn compare_ime(
    runtime: &TestRuntime<impl TestApplication>,
    expected: Option<&ImeTargetSnapshot>,
    actual: Option<&ImeTargetSnapshot>,
    context: &ReportContext,
) -> Result<(), DivergenceReport> {
    let path = runtime
        .interaction()
        .focus()
        .unwrap_or("ime_target")
        .to_owned();
    let equal = match (expected, actual) {
        (None, None) => true,
        (Some(expected), Some(actual)) => {
            expected.ime_session_id() == actual.ime_session_id()
                && expected.revision() == actual.revision()
                && rect_close(expected.composition_rect(), actual.composition_rect())
                && rect_close(expected.caret_rect(), actual.caret_rect())
        }
        _ => false,
    };
    if equal {
        return Ok(());
    }
    Err(report::divergence(
        OracleLabel::DerivedState,
        DivergenceKind::ImeTarget,
        path,
        context,
        format!("{expected:?}"),
        format!("{actual:?}"),
    ))
}

/// Compares all rectangle coordinates with finite logical tolerance.
fn rect_close(expected: Rect<Px>, actual: Rect<Px>) -> bool {
    [
        (expected.origin.x.0, actual.origin.x.0),
        (expected.origin.y.0, actual.origin.y.0),
        (expected.size.width.0, actual.size.width.0),
        (expected.size.height.0, actual.size.height.0),
    ]
    .into_iter()
    .all(|(left, right)| {
        left.is_finite() && right.is_finite() && (left - right).abs() <= LAYOUT_EPSILON_PX
    })
}

/// Requires complete plan equality, including primitive tables, clips, layers, and operation order.
fn compare_plan(
    path: &str,
    expected: &kpui::scene::FramePlan,
    actual: &kpui::scene::FramePlan,
    context: &ReportContext,
) -> Result<(), DivergenceReport> {
    if expected == actual {
        return Ok(());
    }
    Err(report::divergence(
        OracleLabel::DerivedState,
        DivergenceKind::FramePlan,
        path,
        context,
        format!("{expected:?}"),
        format!("{actual:?}"),
    ))
}

/// Forms the lexical union of canonical node paths from both snapshots.
fn merged_paths<T, U>(
    expected: &BTreeMap<String, T>,
    actual: &BTreeMap<String, U>,
) -> BTreeSet<String> {
    expected.keys().chain(actual.keys()).cloned().collect()
}

/// Resolves a live node to its dual-namespace canonical path.
fn node_path(runtime: &TestRuntime<impl TestApplication>, node: NodeId) -> String {
    runtime
        .path_for_node(node)
        .map_or_else(|| format!("node:{:016x}", node.raw()), str::to_owned)
}
