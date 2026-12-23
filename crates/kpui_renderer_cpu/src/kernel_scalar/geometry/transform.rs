// @author kongweiguang

//! Safe axis-aligned transform sampling with a world-pixel antialias derivative.

use kpui_scene::{TransformClass, TransformRecord};

use super::super::ScalarRenderError;

/// Rejects transforms whose rotated or sheared edge derivatives are not implemented.
pub(in crate::kernel_scalar) fn validate_transform(
    record: TransformRecord,
) -> Result<(), ScalarRenderError> {
    if record.classification() == TransformClass::GeneralAffine {
        Err(ScalarRenderError::UnsupportedRenderOp)
    } else {
        Ok(())
    }
}

/// Computes the conservative world-space rectangle of local axis-aligned bounds.
pub(in crate::kernel_scalar) fn world_bounds(
    bounds: [f32; 4],
    record: TransformRecord,
) -> Result<[f32; 4], ScalarRenderError> {
    validate_transform(record)?;
    let [x, y, width, height] = bounds;
    let [a, b, c, d, tx, ty] = record.world_from_local().coeffs();
    let corners = [
        [x, y],
        [x + width, y],
        [x, y + height],
        [x + width, y + height],
    ];
    let mut x0 = f32::INFINITY;
    let mut y0 = f32::INFINITY;
    let mut x1 = f32::NEG_INFINITY;
    let mut y1 = f32::NEG_INFINITY;
    for [local_x, local_y] in corners {
        let world_x = a * local_x + c * local_y + tx;
        let world_y = b * local_x + d * local_y + ty;
        if !world_x.is_finite() || !world_y.is_finite() {
            return Err(ScalarRenderError::Overflow);
        }
        x0 = x0.min(world_x);
        y0 = y0.min(world_y);
        x1 = x1.max(world_x);
        y1 = y1.max(world_y);
    }
    Ok([x0, y0, x1 - x0, y1 - y0])
}

/// Maps a world pixel center into the primitive's local coordinate system.
pub(in crate::kernel_scalar) fn local_point(
    world_x: f32,
    world_y: f32,
    record: TransformRecord,
) -> [f32; 2] {
    let [a, b, c, d, tx, ty] = record.local_from_world().coeffs();
    [
        a * world_x + c * world_y + tx,
        b * world_x + d * world_y + ty,
    ]
}

/// Evaluates a local rounded rectangle with one-pixel coverage measured in world space.
pub(in crate::kernel_scalar) fn transformed_sdf_coverage(
    bounds: [f32; 4],
    radii: [f32; 4],
    record: TransformRecord,
    world_x: f32,
    world_y: f32,
) -> Result<f32, ScalarRenderError> {
    validate_transform(record)?;
    if bounds[2] <= 0.0 || bounds[3] <= 0.0 {
        return Ok(0.0);
    }
    let [local_x, local_y] = local_point(world_x, world_y, record);
    if !local_x.is_finite() || !local_y.is_finite() {
        return Err(ScalarRenderError::Overflow);
    }
    let (distance, gradient_x, gradient_y) = signed_distance(bounds, radii, local_x, local_y);
    let [ia, ib, ic, id, _, _] = record.local_from_world().coeffs();
    let world_gradient_x = ia * gradient_x + ib * gradient_y;
    let world_gradient_y = ic * gradient_x + id * gradient_y;
    let derivative = world_gradient_x.hypot(world_gradient_y);
    if !distance.is_finite() || !derivative.is_finite() || derivative <= 0.0 {
        return Err(ScalarRenderError::Overflow);
    }
    Ok((0.5 - distance / derivative).clamp(0.0, 1.0))
}

fn signed_distance(bounds: [f32; 4], radii: [f32; 4], x: f32, y: f32) -> (f32, f32, f32) {
    let [left, top, width, height] = bounds;
    if width <= 0.0 || height <= 0.0 {
        return (f32::INFINITY, 1.0, 0.0);
    }
    let center_x = left + width * 0.5;
    let center_y = top + height * 0.5;
    let corner = if y < center_y {
        if x < center_x { 0 } else { 1 }
    } else if x < center_x {
        3
    } else {
        2
    };
    let radius = radii[corner].clamp(0.0, width.min(height) * 0.5);
    let qx = (x - center_x).abs() - (width * 0.5 - radius);
    let qy = (y - center_y).abs() - (height * 0.5 - radius);
    let outside_x = qx.max(0.0);
    let outside_y = qy.max(0.0);
    let outside = outside_x.hypot(outside_y);
    let inside = qx.max(qy).min(0.0);
    let distance = outside + inside - radius;
    let sign_x = if x < center_x { -1.0 } else { 1.0 };
    let sign_y = if y < center_y { -1.0 } else { 1.0 };
    let (gradient_x, gradient_y) = if outside > 0.0 {
        (sign_x * outside_x / outside, sign_y * outside_y / outside)
    } else if qx > qy {
        (sign_x, 0.0)
    } else {
        (0.0, sign_y)
    };
    (distance, gradient_x, gradient_y)
}
