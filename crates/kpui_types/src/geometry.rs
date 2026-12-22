// @author kongweiguang

//! Three strongly typed pixel coordinate spaces, 2D affine transforms, and fractional-DPI shared-edge geometry primitives.

mod dpi;

pub use dpi::{GeometryError, ScaleFactor};

/// Window logical pixels (layout coordinates before DPI scaling).
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
pub struct Px(pub f32);

/// Integral physical device pixels on screen or framebuffer (for dirty-rect clipping, swapchain dimensions, and whole-pixel scroll blits).
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DevicePx(pub i32);

/// Accumulated coordinate for million-row virtual documents (double-precision `f64`).
///
/// Design constraint: `f32` loses sub-pixel precision beyond `16,777,216 px`; long-document scroll offsets must stay in `DocPx`
/// and subtract the viewport origin in `f64` before narrowing to `Px`.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
pub struct DocPx(pub f64);

impl DocPx {
    /// Projects an absolute document coordinate into viewport-local `f32` logical pixels, avoiding jitter at large offsets.
    #[inline]
    #[must_use]
    pub fn to_viewport_local(self, viewport_origin: Self) -> Px {
        Px((self.0 - viewport_origin.0) as f32)
    }
}

/// 2D point value type.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Point<T = Px> {
    pub x: T,
    pub y: T,
}

impl<T> Point<T> {
    /// Constructs a 2D point from explicit axis components.
    #[inline]
    #[must_use]
    pub const fn new(x: T, y: T) -> Self {
        Self { x, y }
    }
}

/// 2D width/height size value type.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Size<T = Px> {
    pub width: T,
    pub height: T,
}

impl<T> Size<T> {
    /// Constructs a 2D size with the given width and height.
    #[inline]
    #[must_use]
    pub const fn new(width: T, height: T) -> Self {
        Self { width, height }
    }
}

/// Axis-aligned rectangle value type (origin + size).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rect<T = Px> {
    pub origin: Point<T>,
    pub size: Size<T>,
}

impl Rect<Px> {
    /// Constructs a rectangle directly from logical `(x, y, w, h)`.
    #[inline]
    #[must_use]
    pub const fn from_xywh(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self {
            origin: Point::new(Px(x), Px(y)),
            size: Size::new(Px(w), Px(h)),
        }
    }

    /// Computes the right edge `origin.x + size.width`.
    #[inline]
    #[must_use]
    pub fn max_x(self) -> f32 {
        self.origin.x.0 + self.size.width.0
    }

    /// Computes the bottom edge `origin.y + size.height`.
    #[inline]
    #[must_use]
    pub fn max_y(self) -> f32 {
        self.origin.y.0 + self.size.height.0
    }

    /// Checks that all fields and derived right/bottom edges are finite and dimensions are non-negative (supports `KUI002` invalid geometry diagnostics).
    ///
    /// Design constraint: checking individual `f32` fields is insufficient — when `origin.x` and `size.width` are both near `f32::MAX`,
    /// `max_x()` overflows to `+inf`, so the sums must be validated at the boundary as well.
    #[inline]
    #[must_use]
    pub fn is_valid_finite(self) -> bool {
        self.origin.x.0.is_finite()
            && self.origin.y.0.is_finite()
            && self.size.width.0.is_finite()
            && self.size.height.0.is_finite()
            && self.size.width.0 >= 0.0
            && self.size.height.0 >= 0.0
            && self.max_x().is_finite()
            && self.max_y().is_finite()
    }

    /// Returns the intersection with a clip rectangle, used to detect interactive controls clipped out by an ancestor (`KUI005`).
    #[inline]
    #[must_use]
    pub fn intersect(self, other: Self) -> Self {
        let x0 = self.origin.x.0.max(other.origin.x.0);
        let y0 = self.origin.y.0.max(other.origin.y.0);
        let x1 = self.max_x().min(other.max_x());
        let y1 = self.max_y().min(other.max_y());
        Self::from_xywh(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
    }
}

/// Four-edge insets or border widths (top, right, bottom, left).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Edges<T = Px> {
    pub top: T,
    pub right: T,
    pub bottom: T,
    pub left: T,
}

impl<T: Copy> Edges<T> {
    /// Constructs uniform `Edges` with the same value on all four sides.
    #[inline]
    #[must_use]
    pub const fn all(value: T) -> Self {
        Self {
            top: value,
            right: value,
            bottom: value,
            left: value,
        }
    }
}

impl<T> Edges<T> {
    /// Constructs `Edges` explicitly in top, right, bottom, left order.
    #[inline]
    #[must_use]
    pub const fn new(top: T, right: T, bottom: T, left: T) -> Self {
        Self {
            top,
            right,
            bottom,
            left,
        }
    }
}

/// Four-corner radii (top-left, top-right, bottom-right, bottom-left).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Corners<T = Px> {
    pub top_left: T,
    pub top_right: T,
    pub bottom_right: T,
    pub bottom_left: T,
}

impl<T: Copy> Corners<T> {
    /// Constructs uniform `Corners` with the same radius on all four corners.
    #[inline]
    #[must_use]
    pub const fn all(radius: T) -> Self {
        Self {
            top_left: radius,
            top_right: radius,
            bottom_right: radius,
            bottom_left: radius,
        }
    }
}

impl<T> Corners<T> {
    /// Constructs `Corners` explicitly in top-left, top-right, bottom-right, bottom-left order.
    #[inline]
    #[must_use]
    pub const fn new(top_left: T, top_right: T, bottom_right: T, bottom_left: T) -> Self {
        Self {
            top_left,
            top_right,
            bottom_right,
            bottom_left,
        }
    }
}

/// 2D affine transform matrix `[a, b, c, d, tx, ty]` satisfying `x' = a*x + c*y + tx` and `y' = b*x + d*y + ty`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine2D(pub [f32; 6]);

impl Default for Affine2D {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Affine2D {
    /// Identity affine transform.
    pub const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    /// Constructs an affine transform from a 6-element coefficient array.
    #[inline]
    #[must_use]
    pub const fn from_coeffs(coeffs: [f32; 6]) -> Self {
        Self(coeffs)
    }

    /// Constructs a pure translation matrix.
    #[inline]
    #[must_use]
    pub const fn translation(tx: f32, ty: f32) -> Self {
        Self([1.0, 0.0, 0.0, 1.0, tx, ty])
    }

    /// Constructs an axis-aligned scale matrix.
    #[inline]
    #[must_use]
    pub const fn scale(sx: f32, sy: f32) -> Self {
        Self([sx, 0.0, 0.0, sy, 0.0, 0.0])
    }

    /// Returns the underlying 6-element coefficient array.
    #[inline]
    #[must_use]
    pub const fn coeffs(self) -> [f32; 6] {
        self.0
    }

    /// Checks whether all 6 matrix coefficients are finite floats.
    #[inline]
    #[must_use]
    pub fn is_finite(self) -> bool {
        self.0.iter().all(|v| v.is_finite())
    }

    /// Projects a logical point through this affine matrix.
    #[inline]
    #[must_use]
    pub fn transform_point(self, point: Point<Px>) -> Point<Px> {
        let [a, b, c, d, tx, ty] = self.0;
        let x = point.x.0;
        let y = point.y.0;
        Point::new(Px(a * x + c * y + tx), Px(b * x + d * y + ty))
    }

    /// Inverts the matrix for inverse hit testing; returns `None` if non-finite or singular (e.g., zero scale),
    /// letting hit testing safely treat the subtree as non-interactive without divide-by-zero `NaN` propagation.
    #[must_use]
    pub fn inverse(self) -> Option<Self> {
        if !self.is_finite() {
            return None;
        }
        let [a, b, c, d, tx, ty] = self.0;
        let det = f64::from(a) * f64::from(d) - f64::from(b) * f64::from(c);
        if !det.is_finite() || det.abs() <= 1e-12 {
            return None;
        }
        let inv_det = 1.0 / det;
        let ia = (f64::from(d) * inv_det) as f32;
        let ib = (-f64::from(b) * inv_det) as f32;
        let ic = (-f64::from(c) * inv_det) as f32;
        let id = (f64::from(a) * inv_det) as f32;
        let itx = ((f64::from(c) * f64::from(ty) - f64::from(d) * f64::from(tx)) * inv_det) as f32;
        let ity = ((f64::from(b) * f64::from(tx) - f64::from(a) * f64::from(ty)) * inv_det) as f32;
        let candidate = Self([ia, ib, ic, id, itx, ity]);
        candidate.is_finite().then_some(candidate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_px_preserves_subpixel_precision_at_30_million_pixels() {
        let origin = DocPx(30_000_000.0);
        let row_y = DocPx(30_000_028.25);
        let local = row_y.to_viewport_local(origin);
        assert!((local.0 - 28.25).abs() < 1e-5);
    }

    #[test]
    fn rect_is_valid_finite_rejects_sum_overflow_to_infinity() {
        let huge = Rect::from_xywh(f32::MAX, 0.0, f32::MAX, 10.0);
        assert!(!huge.is_valid_finite());
        assert!(Rect::from_xywh(10.0, 20.0, 300.0, 120.0).is_valid_finite());
    }

    #[test]
    fn shared_edge_snapping_eliminates_fractional_dpi_seam_cracks() {
        let widths = [1.0f32, 1.0, 3.0, 7.5, 11.25, 19.75, 42.5];
        for factor in [1.25, 1.5, 1.75] {
            let scale = ScaleFactor::new(factor).unwrap();
            let mut cursor = 0.0f32;
            let mut snapped = Vec::new();
            for w in widths {
                let r = Rect::from_xywh(cursor, 0.0, w, 24.0);
                snapped.push(scale.snap_rect_to_device(r).unwrap());
                cursor += w;
            }
            for pair in snapped.windows(2) {
                let prev_right = pair[0].origin.x.0 + pair[0].size.width.0;
                assert_eq!(prev_right, pair[1].origin.x.0, "seam crack at {factor}x");
            }
            let total_parent = scale
                .snap_rect_to_device(Rect::from_xywh(0.0, 0.0, cursor, 24.0))
                .unwrap();
            let last = snapped.last().unwrap();
            assert_eq!(
                last.origin.x.0 + last.size.width.0,
                total_parent.size.width.0
            );
        }
    }

    #[test]
    fn snap_partition_edges_closes_decimal_125x_seam_and_negative_half_tie() {
        let scale = ScaleFactor::new(1.25).unwrap();
        // Negative half-integer tie: -0.4 * 1.25 = -0.5 -> floor(-0.5 + 0.5) == 0 (never -1).
        assert_eq!(scale.snap_edge(-0.4).unwrap(), DevicePx(0));
        assert_eq!(scale.snap_edge(-1.2).unwrap(), DevicePx(-1));

        // Codex P1-02 decimal seam regression: start = 0.7f32, spans = [0.5f32, 0.8f32] at 1.25x.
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

    #[test]
    fn affine2d_inverse_handles_valid_and_singular_matrices() {
        let m = Affine2D::from_coeffs([2.0, 0.0, 0.0, 4.0, 10.0, -8.0]);
        let p = Point::new(Px(3.0), Px(5.0));
        let tp = m.transform_point(p);
        let inv = m.inverse().unwrap();
        let back = inv.transform_point(tp);
        assert!((back.x.0 - p.x.0).abs() < 1e-5);
        assert!((back.y.0 - p.y.0).abs() < 1e-5);
        assert!(Affine2D::scale(0.0, 1.0).inverse().is_none());
    }
}
