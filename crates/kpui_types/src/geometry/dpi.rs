// @author kongweiguang

//! Fractional DPI `ScaleFactor`, deterministic `floor(v + 0.5)` edge snapping, and the shared physical edge partitioning protocol.

use super::{DevicePx, Point, Px, Rect, Size};
use core::fmt;

/// Error returned by geometry conversion and DPI pixel snapping.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GeometryError {
    /// DPI scale factor is non-finite or outside the valid physical range `(0.0, 16.0]`.
    InvalidScaleFactor(f64),
    /// Input logical coordinates contain `NaN`, `Inf`, or a negative dimension.
    NonFiniteCoordinate,
    /// Scaled physical pixel coordinate overflowed the `i32` range.
    CoordinateOverflow,
}

impl fmt::Display for GeometryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidScaleFactor(s) => {
                write!(f, "scale factor {s} must be finite within (0.0, 16.0]")
            }
            Self::NonFiniteCoordinate => write!(f, "geometry contains non-finite or negative size"),
            Self::CoordinateOverflow => write!(f, "device pixel coordinate overflowed i32 range"),
        }
    }
}

impl core::error::Error for GeometryError {}

/// Validated display DPI scale factor constrained to the finite interval `(0.0, 16.0]`.
///
/// Rationale: on fractional scales (`125%`, `150%`, `175%`), rounding sibling `origin` and `width` independently
/// creates `1px` seam cracks or overlapping blends; always snap accumulated `f64` logical edges via `snap_partition_edges` / `snap_edge`
/// and derive physical widths as `right - left`.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct ScaleFactor(f64);

impl Default for ScaleFactor {
    fn default() -> Self {
        Self::STANDARD_1X
    }
}

impl ScaleFactor {
    /// Standard `100%` (96 DPI) scale factor.
    pub const STANDARD_1X: Self = Self(1.0);
    /// Maximum permitted physical scale factor.
    pub const MAX: f64 = 16.0;

    /// Validates and constructs a `ScaleFactor`, rejecting non-finite values and values outside `(0.0, 16.0]`.
    pub fn new(factor: f64) -> Result<Self, GeometryError> {
        if !factor.is_finite() || factor <= 0.0 || factor > Self::MAX {
            return Err(GeometryError::InvalidScaleFactor(factor));
        }
        Ok(Self(factor))
    }

    /// Returns the underlying `f64` scale multiplier.
    #[inline]
    #[must_use]
    pub const fn value(self) -> f64 {
        self.0
    }

    /// Alias for `value` retained for existing callers.
    #[inline]
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }

    /// Deterministically snaps a single logical edge to the physical pixel grid using `floor(v + 0.5)` (`-0.5` rounds toward `+inf` to `0`).
    pub fn snap_edge(self, logical_edge: f64) -> Result<DevicePx, GeometryError> {
        if !logical_edge.is_finite() {
            return Err(GeometryError::NonFiniteCoordinate);
        }
        let scaled = (logical_edge * self.0 + 0.5).floor();
        if !scaled.is_finite() || scaled < f64::from(i32::MIN) || scaled > f64::from(i32::MAX) {
            return Err(GeometryError::CoordinateOverflow);
        }
        Ok(DevicePx(scaled as i32))
    }

    /// Accumulates logical spans in `f64` along one axis and snaps all shared physical edges at once (emitting `spans.len() + 1` non-decreasing edges).
    ///
    /// Rationale (fixes `P1-02` decimal seam cracks): if child `i` computes its right edge as `f64::from(0.7f32) + f64::from(0.5f32)` (`< 1.2`)
    /// while child `i + 1` uses the `f32`-rounded sum `1.2f32` (`> 1.2`), a `1.25x` scale straddles the `1.5` rounding midpoint and opens a `1px` gap.
    /// Partitioning at the parent ensures child `i`'s right edge and child `i + 1`'s left edge share the exact integer `out_edges[i + 1]`.
    pub fn snap_partition_edges(
        self,
        start_origin: Px,
        spans: &[Px],
        out_edges: &mut Vec<DevicePx>,
    ) -> Result<(), GeometryError> {
        out_edges.clear();
        if !start_origin.0.is_finite() {
            return Err(GeometryError::NonFiniteCoordinate);
        }
        out_edges.reserve(spans.len().saturating_add(1));
        let mut acc = f64::from(start_origin.0);
        out_edges.push(self.snap_edge(acc)?);
        for span in spans {
            if !span.0.is_finite() || span.0 < 0.0 {
                out_edges.clear();
                return Err(GeometryError::NonFiniteCoordinate);
            }
            acc += f64::from(span.0);
            match self.snap_edge(acc) {
                Ok(edge) => out_edges.push(edge),
                Err(err) => {
                    out_edges.clear();
                    return Err(err);
                }
            }
        }
        Ok(())
    }

    /// Converts a logical rectangle to device pixels using shared edges (`width = snap(right) - snap(left)`),
    /// mathematically guaranteeing `0px` cracks and `0px` overlap between adjacent siblings at any fractional DPI.
    pub fn snap_rect_to_device(self, rect: Rect<Px>) -> Result<Rect<DevicePx>, GeometryError> {
        if !rect.is_valid_finite() {
            return Err(GeometryError::NonFiniteCoordinate);
        }
        let left = self.snap_edge(f64::from(rect.origin.x.0))?;
        let top = self.snap_edge(f64::from(rect.origin.y.0))?;
        let right = self.snap_edge(f64::from(rect.origin.x.0) + f64::from(rect.size.width.0))?;
        let bottom = self.snap_edge(f64::from(rect.origin.y.0) + f64::from(rect.size.height.0))?;
        let width = right
            .0
            .checked_sub(left.0)
            .ok_or(GeometryError::CoordinateOverflow)?
            .max(0);
        let height = bottom
            .0
            .checked_sub(top.0)
            .ok_or(GeometryError::CoordinateOverflow)?
            .max(0);
        Ok(Rect {
            origin: Point::new(left, top),
            size: Size::new(DevicePx(width), DevicePx(height)),
        })
    }

    /// Quantizes thin divider or border stroke widths to device pixels: non-zero strokes keep at least `1` physical pixel so they do not vanish at low scales.
    pub fn snap_stroke_px(self, logical_stroke: Px) -> Result<DevicePx, GeometryError> {
        if !logical_stroke.0.is_finite() || logical_stroke.0 < 0.0 {
            return Err(GeometryError::NonFiniteCoordinate);
        }
        if logical_stroke.0 == 0.0 {
            return Ok(DevicePx(0));
        }
        let raw = (f64::from(logical_stroke.0) * self.0 + 0.5).floor();
        if !raw.is_finite() || raw > f64::from(i32::MAX) {
            return Err(GeometryError::CoordinateOverflow);
        }
        Ok(DevicePx((raw as i32).max(1)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks scale-factor rejection and acceptance at both bounds.
    #[test]
    fn scale_factor_validates_the_open_lower_and_closed_upper_bounds() {
        for invalid in [0.0, -1.0, 16.001, f64::NAN, f64::INFINITY] {
            assert!(ScaleFactor::new(invalid).is_err());
        }
        for valid in [1e-6, 1.0, 16.0] {
            let scale = ScaleFactor::new(valid).unwrap();
            assert_eq!(scale.value(), valid);
            assert_eq!(scale.value(), scale.get());
        }
    }
}
