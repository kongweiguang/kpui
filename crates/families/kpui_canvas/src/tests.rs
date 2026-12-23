// @author kongweiguang

//! Deterministic regression coverage for the retained canvas contract.

use kpui_render::{CanvasCtx, CanvasError, CanvasPainter};
use kpui_types::{Color, Point, Px, Size};

use crate::{
    CanvasCamera, CanvasLimits, CanvasPath, GridSpec, PathSegment, RetainedCanvas, RetainedPathId,
};

/// Builds a short two-vertex path for arena and revision tests.
fn line_path(offset: f32) -> CanvasPath {
    CanvasPath::new()
        .move_to(point(offset, offset))
        .and_then(|path| path.line_to(point(offset + 1.0, offset + 1.0)))
        .unwrap()
        .with_stroke(Color::BLACK, Px(1.0))
        .unwrap()
}

/// Builds a point in logical pixels without repeating wrapper construction.
fn point(x: f32, y: f32) -> Point<Px> {
    Point::new(Px(x), Px(y))
}

/// Confirms local path replacement changes only the selected fifty revisions.
#[test]
fn ten_thousand_path_updates_are_revision_local() {
    let mut canvas = RetainedCanvas::new();
    let ids: Vec<_> = (0..10_000)
        .map(|index| canvas.insert_path(line_path(index as f32)))
        .collect::<Result<_, _>>()
        .unwrap();
    let before: Vec<_> = ids
        .iter()
        .map(|id| canvas.path_revision(*id).unwrap())
        .collect();
    let canvas_revision = canvas.canvas_revision();
    for (index, id) in ids.iter().take(50).enumerate() {
        canvas
            .update_path(*id, line_path(20_000.0 + index as f32))
            .unwrap();
    }
    assert_eq!(canvas.canvas_revision(), canvas_revision + 50);
    for (index, id) in ids.iter().enumerate() {
        let after = canvas.path_revision(*id).unwrap();
        assert_eq!(after, before[index] + u64::from(index < 50));
    }
}

/// Checks cursor anchoring and exact path selection across common zoom factors.
#[test]
fn camera_pan_zoom_and_inverse_picking_precision() {
    let anchor = point(320.0, 180.0);
    for zoom in [0.1, 1.0, 5.0] {
        let mut camera = CanvasCamera::new();
        camera.pan(73.0, -41.0).unwrap();
        let world_anchor = camera.screen_to_world(anchor).unwrap();
        camera.zoom_at(anchor, zoom).unwrap();
        let mapped = camera.world_to_screen(world_anchor);
        assert!((mapped.x.0 - anchor.x.0).abs() < 1e-3);
        assert!((mapped.y.0 - anchor.y.0).abs() < 1e-3);
        let mut canvas = RetainedCanvas::new();
        let id = canvas
            .insert_path(
                CanvasPath::new()
                    .dot(world_anchor, Px(0.25))
                    .unwrap()
                    .with_fill(Color::BLACK),
            )
            .unwrap();
        canvas.set_camera(camera);
        assert_eq!(canvas.hit_test(anchor, 0.5).map(|hit| hit.id()), Some(id));
    }
}

/// Validates line, closed fill, cubic, dot, and painter-order hit behavior.
#[test]
fn picking_handles_polylines_closed_shapes_curves_and_dots() {
    let mut lines = RetainedCanvas::new();
    let line_id = lines.insert_path(line_path(0.0)).unwrap();
    assert_eq!(lines.hit_test(point(0.5, 0.25), 0.5).unwrap().id(), line_id);
    assert!(lines.hit_test(point(0.5, 3.0), 0.5).is_none());

    let polygon = CanvasPath::new()
        .move_to(point(20.0, 20.0))
        .and_then(|path| path.line_to(point(30.0, 20.0)))
        .and_then(|path| path.line_to(point(30.0, 30.0)))
        .and_then(|path| path.line_to(point(20.0, 30.0)))
        .and_then(CanvasPath::close)
        .unwrap()
        .with_fill(Color::BLACK);
    let mut polygons = RetainedCanvas::new();
    let polygon_id = polygons.insert_path(polygon).unwrap();
    assert_eq!(
        polygons.hit_test(point(25.0, 25.0), 0.0).unwrap().id(),
        polygon_id
    );
    assert!(polygons.hit_test(point(35.0, 25.0), 0.5).is_none());

    let curve = CanvasPath::new()
        .move_to(point(0.0, 0.0))
        .and_then(|path| path.cubic_to(point(0.0, 10.0), point(10.0, 10.0), point(10.0, 0.0)))
        .unwrap()
        .with_stroke(Color::BLACK, Px(0.0))
        .unwrap();
    let mut curves = RetainedCanvas::new();
    let curve_id = curves.insert_path(curve).unwrap();
    assert_eq!(
        curves.hit_test(point(5.0, 7.5), 0.05).unwrap().id(),
        curve_id
    );
    assert!(curves.hit_test(point(5.0, 9.0), 0.1).is_none());

    let mut dots = RetainedCanvas::new();
    let dot_id = dots
        .insert_path(CanvasPath::new().dot(point(40.0, 40.0), Px(2.0)).unwrap())
        .unwrap();
    assert_eq!(dots.hit_test(point(41.5, 40.0), 0.0).unwrap().id(), dot_id);
    assert!(dots.hit_test(point(43.0, 40.0), 0.5).is_none());

    let lower = CanvasPath::new()
        .dot(point(50.0, 50.0), Px(2.0))
        .unwrap()
        .with_layer(3);
    let lower_old = lower.clone();
    let upper_old = lower.clone().with_layer(7);
    let upper_new = lower.with_layer(7);
    let mut layers = RetainedCanvas::new();
    layers.insert_path(lower_old).unwrap();
    layers.insert_path(upper_old).unwrap();
    layers.insert_path(upper_new).unwrap();
    let hits = layers.hit_test_all(point(50.0, 50.0), 0.0);
    assert_eq!(hits.len(), 3);
    assert_eq!(hits[0].id().index(), 2);
}

/// Ensures removal reclaims all vertices and stale generations cannot mutate storage.
#[test]
fn remove_reclaims_vertices_and_rejects_stale_ids() {
    let mut canvas = RetainedCanvas::new();
    let first = canvas.insert_path(line_path(0.0)).unwrap();
    let second = canvas.insert_path(line_path(10.0)).unwrap();
    canvas.remove_path(first).unwrap();
    canvas.remove_path(second).unwrap();
    assert_eq!(canvas.live_path_count(), 0);
    assert_eq!(canvas.total_vertices(), 0);
    assert!(matches!(
        canvas.update_path(first, line_path(20.0)),
        Err(CanvasError::PainterRejected(_))
    ));
    assert!(matches!(
        canvas.remove_path(first),
        Err(CanvasError::PainterRejected(_))
    ));
    assert!(canvas.hit_test(point(0.0, 0.0), 10.0).is_none());
    let replacement = canvas.insert_path(line_path(30.0)).unwrap();
    assert_ne!(replacement, first);
    assert_ne!(replacement, second);
}

/// Covers invalid geometry and all three configured resource caps.
#[test]
fn validation_and_limits_reject_invalid_or_excess_work() {
    assert!(matches!(
        CanvasPath::new().move_to(point(f32::NAN, 0.0)),
        Err(CanvasError::NonFiniteGeometry)
    ));
    assert!(matches!(
        CanvasPath::new().dot(point(0.0, f32::INFINITY), Px(1.0)),
        Err(CanvasError::NonFiniteGeometry)
    ));
    assert!(matches!(
        line_path(0.0).with_stroke(Color::BLACK, Px(-1.0)),
        Err(CanvasError::InvalidStrokeWidth)
    ));
    assert!(matches!(
        line_path(0.0).with_stroke(Color::BLACK, Px(f32::INFINITY)),
        Err(CanvasError::InvalidStrokeWidth)
    ));
    assert!(matches!(
        CanvasPath::new().dot(point(0.0, 0.0), Px(-1.0)),
        Err(CanvasError::NonFiniteGeometry)
    ));
    assert!(matches!(
        GridSpec::new(Px(0.0), Color::BLACK, Px(1.0)),
        Err(CanvasError::NonFiniteGeometry)
    ));

    let mut path_limited = RetainedCanvas::with_limits(CanvasLimits::new().with_max_paths(1));
    path_limited.insert_path(line_path(0.0)).unwrap();
    assert!(matches!(
        path_limited.insert_path(line_path(2.0)),
        Err(CanvasError::CommandLimitExceeded)
    ));

    let mut vertex_limited =
        RetainedCanvas::with_limits(CanvasLimits::new().with_max_total_vertices(1));
    assert!(matches!(
        vertex_limited.insert_path(line_path(0.0)),
        Err(CanvasError::CommandLimitExceeded)
    ));

    let mut update_limited =
        RetainedCanvas::with_limits(CanvasLimits::new().with_max_total_vertices(2));
    let update_id = update_limited.insert_path(line_path(0.0)).unwrap();
    let update_revision = update_limited.path_revision(update_id).unwrap();
    let larger_path = CanvasPath::new()
        .move_to(point(0.0, 0.0))
        .and_then(|path| path.cubic_to(point(1.0, 1.0), point(2.0, 2.0), point(3.0, 3.0)))
        .unwrap();
    assert!(matches!(
        update_limited.update_path(update_id, larger_path),
        Err(CanvasError::CommandLimitExceeded)
    ));
    assert_eq!(update_limited.total_vertices(), 2);
    assert_eq!(
        update_limited.path_revision(update_id),
        Some(update_revision)
    );

    let mut command_limited =
        RetainedCanvas::with_limits(CanvasLimits::new().with_max_commands_per_frame(1));
    command_limited.insert_path(line_path(0.0)).unwrap();
    let mut context = CanvasCtx::new();
    assert!(matches!(
        command_limited.paint(&mut context),
        Err(CanvasError::CommandLimitExceeded)
    ));
    assert_eq!(context.command_count(), 0);
}

/// Verifies clear, grid, path command recording, and conservative path bounds.
#[test]
fn painter_records_clear_grid_paths_and_union_bounds() {
    let mut canvas = RetainedCanvas::new();
    canvas
        .set_viewport(Some(Size::new(Px(10.0), Px(10.0))))
        .unwrap();
    canvas.set_background(Color::BLACK);
    canvas.set_grid(Some(GridSpec::new(Px(5.0), Color::WHITE, Px(1.0)).unwrap()));
    let path = CanvasPath::new()
        .move_to(point(2.0, 3.0))
        .and_then(|path| path.line_to(point(8.0, 9.0)))
        .unwrap()
        .with_stroke(Color::WHITE, Px(2.0))
        .unwrap()
        .with_fill(Color::BLACK);
    let expected_bounds = path.bounds().unwrap();
    canvas.insert_path(path).unwrap();
    let mut context = CanvasCtx::new();
    canvas.paint(&mut context).unwrap();
    assert_eq!(context.clear_color(), Some(Color::BLACK));
    assert_eq!(context.command_count(), 9);
    assert_eq!(canvas.paint_bounds(), expected_bounds);

    let empty = RetainedCanvas::new().paint_bounds();
    assert_eq!(empty.size.width, Px(0.0));
    assert_eq!(empty.size.height, Px(0.0));
}

/// Confirms handle packing reserves generation zero and preserves the tuple ABI.
#[test]
fn retained_path_id_packs_twenty_bit_index_and_twelve_bit_generation() {
    let id = RetainedPathId((4095_u32 << 20) | 1_048_575);
    assert!(id.is_valid());
    assert_eq!(id.index(), 1_048_575);
    assert_eq!(id.generation(), 4095);
    assert!(!RetainedPathId::INVALID.is_valid());
}

/// Checks a grid alone is rejected before it can append beyond the frame command cap.
#[test]
fn grid_command_budget_is_checked_before_recording() {
    let limits = CanvasLimits::new().with_max_commands_per_frame(6);
    let mut canvas = RetainedCanvas::with_limits(limits);
    canvas
        .set_viewport(Some(Size::new(Px(10.0), Px(10.0))))
        .unwrap();
    canvas.set_grid(Some(GridSpec::new(Px(5.0), Color::BLACK, Px(1.0)).unwrap()));
    let mut context = CanvasCtx::new();
    assert!(matches!(
        canvas.paint(&mut context),
        Err(CanvasError::CommandLimitExceeded)
    ));
    assert_eq!(context.command_count(), 0);
}

/// Confirms the stored path segment model remains directly inspectable.
#[test]
fn path_segments_and_exact_vertex_count_are_exposed() {
    let path = CanvasPath::new()
        .move_to(point(0.0, 0.0))
        .and_then(|path| path.cubic_to(point(1.0, 2.0), point(3.0, 4.0), point(5.0, 6.0)))
        .and_then(|path| path.close())
        .unwrap();
    assert_eq!(path.vertex_count(), 4);
    assert!(matches!(path.segments()[1], PathSegment::CubicTo { .. }));
}
