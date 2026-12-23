// @author kongweiguang

//! Bounded world-space path picking for retained canvas content.

use kpui_types::{Point, Px};

use crate::{CanvasPath, PathSegment, RetainedCanvas, RetainedPathId};

const MAX_CUBIC_SUBDIVISION_DEPTH: u8 = 10;
const MIN_FLATTEN_ERROR_PX: f64 = 0.001;

/// A path selected within the requested screen-space tolerance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitResult {
    id: RetainedPathId,
    distance_px: f32,
    world_point: Point<Px>,
}

impl HitResult {
    /// Returns the live retained path handle.
    #[must_use]
    pub const fn id(&self) -> RetainedPathId {
        self.id
    }

    /// Returns the non-negative distance from the cursor to painted path geometry.
    #[must_use]
    pub const fn distance_px(&self) -> f32 {
        self.distance_px
    }

    /// Returns the cursor position mapped into content coordinates.
    #[must_use]
    pub const fn world_point(&self) -> Point<Px> {
        self.world_point
    }
}

impl RetainedCanvas {
    /// Returns the best hit, ordered by distance, painter layer, then insertion recency.
    #[must_use]
    pub fn hit_test(&self, screen_point: Point<Px>, tolerance_px: f32) -> Option<HitResult> {
        self.hit_test_all(screen_point, tolerance_px)
            .into_iter()
            .next()
    }

    /// Returns all hits in deterministic frontmost order within screen-space tolerance.
    #[must_use]
    pub fn hit_test_all(&self, screen_point: Point<Px>, tolerance_px: f32) -> Vec<HitResult> {
        if !point_is_finite(screen_point) || !tolerance_px.is_finite() || tolerance_px < 0.0 {
            return Vec::new();
        }
        let Some(world_point) = self.camera.screen_to_world(screen_point) else {
            return Vec::new();
        };
        let zoom = self.camera.zoom();
        let tolerance_world = f64::from(tolerance_px) / f64::from(zoom);
        if !tolerance_world.is_finite() {
            return Vec::new();
        }
        let mut candidates = Vec::new();
        for (index, slot) in self.slots.iter().enumerate() {
            let Some(path) = slot.path.as_ref() else {
                continue;
            };
            if !path_bounds_near(path, world_point, tolerance_world) {
                continue;
            }
            let Some(distance_world) = path_distance(path, world_point, tolerance_world) else {
                continue;
            };
            let distance_px = (distance_world * f64::from(zoom)) as f32;
            if distance_px.is_finite() && distance_px <= tolerance_px {
                candidates.push(HitCandidate {
                    hit: HitResult {
                        id: RetainedPathId::from_parts(index as u32, slot.generation),
                        distance_px,
                        world_point,
                    },
                    z_order: path.z_order(),
                    insertion_order: slot.insertion_order,
                });
            }
        }
        candidates.sort_by(HitCandidate::compare);
        candidates
            .into_iter()
            .map(|candidate| candidate.hit)
            .collect()
    }
}

/// Internal sorting key keeps public hit results free of arena bookkeeping.
struct HitCandidate {
    hit: HitResult,
    z_order: i32,
    insertion_order: u64,
}

impl HitCandidate {
    /// Orders shortest distance first and resolves equal distances front to back.
    fn compare(left: &Self, right: &Self) -> core::cmp::Ordering {
        left.hit
            .distance_px
            .total_cmp(&right.hit.distance_px)
            .then_with(|| right.z_order.cmp(&left.z_order))
            .then_with(|| right.insertion_order.cmp(&left.insertion_order))
    }
}

/// Rejects candidates whose padded AABB cannot reach the cursor tolerance region.
fn path_bounds_near(path: &CanvasPath, point: Point<Px>, tolerance: f64) -> bool {
    let Some(bounds) = path.bounds() else {
        return false;
    };
    let x = f64::from(point.x.0);
    let y = f64::from(point.y.0);
    x >= f64::from(bounds.origin.x.0) - tolerance
        && x <= f64::from(bounds.max_x()) + tolerance
        && y >= f64::from(bounds.origin.y.0) - tolerance
        && y <= f64::from(bounds.max_y()) + tolerance
}

/// Computes minimum distance to all path segments, including closed edges and dots.
fn path_distance(path: &CanvasPath, point: Point<Px>, tolerance: f64) -> Option<f64> {
    let mut best = f64::INFINITY;
    let mut current = None;
    let mut subpath_start = None;
    let mut subpath_points = Vec::new();
    for segment in path.segments() {
        match *segment {
            PathSegment::MoveTo(next) => {
                current = Some(next);
                subpath_start = Some(next);
                subpath_points.clear();
                subpath_points.push(next);
                best = best.min(point_distance(point, next));
            }
            PathSegment::LineTo(next) => {
                if let Some(start) = current {
                    best = best.min(point_segment_distance(point, start, next));
                } else {
                    best = best.min(point_distance(point, next));
                }
                current = Some(next);
                subpath_points.push(next);
            }
            PathSegment::CubicTo { c1, c2, to } => {
                best = cubic_distance(point, current, c1, c2, to, tolerance).min(best);
                if let Some(start) = current {
                    append_flattened_cubic(start, c1, c2, to, tolerance, 0, &mut subpath_points);
                } else {
                    subpath_points.push(to);
                }
                current = Some(to);
            }
            PathSegment::Dot { center, radius } => {
                let edge_distance = point_distance(point, center) - f64::from(radius.0);
                best = best.min(edge_distance.max(0.0));
            }
            PathSegment::Close => {
                if let (Some(start), Some(first)) = (current, subpath_start) {
                    best = best.min(point_segment_distance(point, start, first));
                    if path.fill().is_some() && point_in_polygon(point, &subpath_points) {
                        best = 0.0;
                    }
                    current = Some(first);
                }
            }
        }
    }
    let stroke_padding = path
        .stroke()
        .map_or(0.0, |(_, width)| f64::from(width.0) * 0.5);
    let distance = (best - stroke_padding).max(0.0);
    distance.is_finite().then_some(distance)
}

/// Computes a cubic's flattened boundary distance using a finite recursion budget.
fn cubic_distance(
    point: Point<Px>,
    start: Option<Point<Px>>,
    c1: Point<Px>,
    c2: Point<Px>,
    end: Point<Px>,
    tolerance: f64,
) -> f64 {
    let Some(start) = start else {
        return point_distance(point, end);
    };
    let mut points = vec![start];
    append_flattened_cubic(start, c1, c2, end, tolerance, 0, &mut points);
    let mut distance = f64::INFINITY;
    for pair in points.windows(2) {
        if let [from, to] = pair {
            distance = distance.min(point_segment_distance(point, *from, *to));
        }
    }
    distance
}

/// Flattens one cubic with adaptive de Casteljau subdivision and a hard depth cap.
fn append_flattened_cubic(
    start: Point<Px>,
    c1: Point<Px>,
    c2: Point<Px>,
    end: Point<Px>,
    tolerance: f64,
    depth: u8,
    output: &mut Vec<Point<Px>>,
) {
    let chord = point_segment_distance(c1, start, end).max(point_segment_distance(c2, start, end));
    let error_limit = (tolerance * 0.125).max(MIN_FLATTEN_ERROR_PX);
    if chord <= error_limit || depth >= MAX_CUBIC_SUBDIVISION_DEPTH {
        output.push(end);
        return;
    }
    let p01 = midpoint(start, c1);
    let p12 = midpoint(c1, c2);
    let p23 = midpoint(c2, end);
    let p012 = midpoint(p01, p12);
    let p123 = midpoint(p12, p23);
    let center = midpoint(p012, p123);
    append_flattened_cubic(start, p01, p012, center, tolerance, depth + 1, output);
    append_flattened_cubic(center, p123, p23, end, tolerance, depth + 1, output);
}

/// Returns the point halfway between two finite points.
fn midpoint(left: Point<Px>, right: Point<Px>) -> Point<Px> {
    Point::new(
        Px(((f64::from(left.x.0) + f64::from(right.x.0)) * 0.5) as f32),
        Px(((f64::from(left.y.0) + f64::from(right.y.0)) * 0.5) as f32),
    )
}

/// Computes exact Euclidean distance between two logical points in wide arithmetic.
fn point_distance(point: Point<Px>, other: Point<Px>) -> f64 {
    let dx = f64::from(point.x.0) - f64::from(other.x.0);
    let dy = f64::from(point.y.0) - f64::from(other.y.0);
    dx.hypot(dy)
}

/// Computes exact clamped point-to-segment distance in wide arithmetic.
fn point_segment_distance(point: Point<Px>, start: Point<Px>, end: Point<Px>) -> f64 {
    let ax = f64::from(start.x.0);
    let ay = f64::from(start.y.0);
    let dx = f64::from(end.x.0) - ax;
    let dy = f64::from(end.y.0) - ay;
    let length_squared = dx * dx + dy * dy;
    if length_squared == 0.0 {
        return point_distance(point, start);
    }
    let projection =
        ((f64::from(point.x.0) - ax) * dx + (f64::from(point.y.0) - ay) * dy) / length_squared;
    let t = projection.clamp(0.0, 1.0);
    let closest = Point::new(Px((ax + t * dx) as f32), Px((ay + t * dy) as f32));
    point_distance(point, closest)
}

/// Tests whether a point lies inside a closed flattened polygon by even-odd parity.
fn point_in_polygon(point: Point<Px>, polygon: &[Point<Px>]) -> bool {
    if polygon.len() < 3 {
        return false;
    }
    let x = f64::from(point.x.0);
    let y = f64::from(point.y.0);
    let mut inside = false;
    for index in 0..polygon.len() {
        let next = (index + 1) % polygon.len();
        let left = polygon[index];
        let right = polygon[next];
        let left_y = f64::from(left.y.0);
        let right_y = f64::from(right.y.0);
        if (left_y > y) != (right_y > y) {
            let crossing_x = f64::from(left.x.0)
                + (y - left_y) * (f64::from(right.x.0) - f64::from(left.x.0))
                    / (f64::from(right.y.0) - f64::from(left.y.0));
            if x < crossing_x {
                inside = !inside;
            }
        }
    }
    inside
}

/// Checks both coordinates before inverse camera mapping.
fn point_is_finite(point: Point<Px>) -> bool {
    point.x.0.is_finite() && point.y.0.is_finite()
}
