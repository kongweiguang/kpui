// @author kongweiguang

use super::*;

/// Checks document coordinates retain subpixel precision when projected locally.
#[test]
fn doc_px_preserves_subpixel_precision_at_30_million_pixels() {
    let origin = DocPx(30_000_000.0);
    let row_y = DocPx(30_000_028.25);
    let local = row_y.to_viewport_local(origin);
    assert!((local.0 - 28.25).abs() < 1e-5);
}

/// Checks rectangle validation rejects overflowed derived edges.
#[test]
fn rect_is_valid_finite_rejects_sum_overflow_to_infinity() {
    let huge = Rect::from_xywh(f32::MAX, 0.0, f32::MAX, 10.0);
    assert!(!huge.is_valid_finite());
    assert!(Rect::from_xywh(10.0, 20.0, 300.0, 120.0).is_valid_finite());
}

/// Verifies shared-edge closure at supported fractional scale factors.
#[test]
fn shared_edge_snapping_eliminates_fractional_dpi_seam_cracks() {
    let widths = [1.0f32, 1.0, 3.0, 7.5, 11.25, 19.75, 42.5];
    for factor in [1.25, 1.5, 1.75, 2.25] {
        let scale = ScaleFactor::new(factor).unwrap();
        let mut cursor = 0.0f32;
        let mut snapped = Vec::new();
        for width in widths {
            let rect = Rect::from_xywh(cursor, 0.0, width, 24.0);
            snapped.push(scale.snap_rect_to_device(rect).unwrap());
            cursor += width;
        }
        for pair in snapped.windows(2) {
            let previous_right = pair[0].origin.x.0 + pair[0].size.width.0;
            assert_eq!(
                previous_right, pair[1].origin.x.0,
                "seam crack at {factor}x"
            );
        }
        let parent = scale
            .snap_rect_to_device(Rect::from_xywh(0.0, 0.0, cursor, 24.0))
            .unwrap();
        let last = snapped.last().unwrap();
        assert_eq!(last.origin.x.0 + last.size.width.0, parent.size.width.0);
    }
}

/// Checks shared decimal edges and negative half-tie rounding.
#[test]
fn snap_partition_edges_closes_decimal_125x_seam_and_negative_half_tie() {
    let scale = ScaleFactor::new(1.25).unwrap();
    // Negative half-integer tie: -0.4 * 1.25 = -0.5 -> floor(-0.5 + 0.5) == 0 (never -1).
    assert_eq!(scale.snap_edge(-0.4).unwrap(), DevicePx(0));
    assert_eq!(scale.snap_edge(-1.2).unwrap(), DevicePx(-1));

    // Codex P1-02 decimal seam regression uses start = 0.7 and spans 0.5 and 0.8 at 1.25x.
    let mut edges = Vec::new();
    scale
        .snap_partition_edges(Px(0.7), &[Px(0.5), Px(0.8)], &mut edges)
        .unwrap();
    assert_eq!(edges.len(), 3);
    let child0_left = edges[0].0;
    let child0_right = edges[1].0;
    let child1_left = edges[1].0;
    let child1_right = edges[2].0;
    assert_eq!(child0_right, child1_left);
    assert_eq!(
        (child0_right - child0_left) + (child1_right - child1_left),
        child1_right - child0_left
    );
}

/// Checks that valid transforms invert and near-singular transforms are rejected.
#[test]
fn affine2d_inverse_handles_valid_and_singular_matrices() {
    let matrix = Affine2D::from_coeffs([2.0, 0.0, 0.0, 4.0, 10.0, -8.0]);
    let point = Point::new(Px(3.0), Px(5.0));
    let transformed = matrix.transform_point(point);
    let inverse = matrix.inverse().unwrap();
    let restored = inverse.transform_point(transformed);
    assert!((restored.x.0 - point.x.0).abs() < 1e-5);
    assert!((restored.y.0 - point.y.0).abs() < 1e-5);
    assert!(Affine2D::scale(0.0, 1.0).inverse().is_none());
    assert!(Affine2D::scale(1e-7, 1.0).inverse().is_none());
}

/// Checks layout-domain limits on origins, dimensions, and derived edges.
#[test]
fn rect_layout_extent_checks_origin_dimensions_and_derived_edges() {
    let max = MAX_LAYOUT_EXTENT_PX;
    assert!(Rect::from_xywh(0.0, 0.0, max, max).is_within_layout_extent());
    assert!(Rect::from_xywh(-max, -max, 10.0, 10.0).is_within_layout_extent());
    assert!(!Rect::from_xywh(0.0, 0.0, max + 2.0, 1.0).is_within_layout_extent());
    assert!(!Rect::from_xywh(max, 0.0, 2.0, 1.0).is_within_layout_extent());
}
