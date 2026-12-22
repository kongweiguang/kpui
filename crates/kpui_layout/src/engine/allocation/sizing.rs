// @author kongweiguang

//! Definite-axis sizing conversion shared by root constraints and flex children.

use crate::solver::FlexItemSpec64;
use crate::{LayoutError, valid_extent};
use kpui_style::Sizing;

/// Converts each sizing variant into a fixed or weighted water-filling input.
pub(super) fn make_flex_spec(
    sizing: Sizing,
    min_content: f32,
    max_content: f32,
    available: f32,
    cross: f32,
    width_axis: bool,
) -> Result<FlexItemSpec64, LayoutError> {
    let fixed =
        |value: f32| FlexItemSpec64::new(f64::from(value), 0.0, f64::from(value), f64::from(value));
    match sizing {
        Sizing::Fixed(value) if valid_extent(value.0) => Ok(fixed(value.0)),
        Sizing::Percent(percent) if percent.is_finite() && percent >= 0.0 => Ok(fixed(
            (available * percent).clamp(0.0, kpui_types::MAX_LAYOUT_EXTENT_PX),
        )),
        Sizing::FitContent => Ok(fixed(max_content)),
        Sizing::MinMax { min, max } if valid_pair(min.0, max.0) => {
            Ok(fixed(max_content.clamp(min.0, max.0)))
        }
        Sizing::Grow { weight, min, max } if valid_weight(weight) => {
            let lower = min.map_or(min_content, |value| value.0);
            let upper = max.map_or(f32::INFINITY, |value| value.0);
            if lower > upper
                || !valid_extent(lower)
                || !(upper == f32::INFINITY || valid_extent(upper))
            {
                return Err(LayoutError::ConstraintViolation);
            }
            Ok(FlexItemSpec64::new(
                f64::from(max_content),
                f64::from(weight),
                f64::from(lower),
                f64::from(upper),
            ))
        }
        Sizing::AspectRatio(ratio) if ratio.is_finite() && ratio > 0.0 => {
            Ok(fixed(if width_axis {
                cross * ratio
            } else {
                cross / ratio
            }))
        }
        _ => Err(LayoutError::ConstraintViolation),
    }
}

/// Resolves a root axis against external bounds and a known perpendicular axis.
pub(super) fn resolve_root_axis(
    sizing: Sizing,
    min_content: f32,
    max_content: f32,
    minimum: f32,
    maximum: f32,
    cross: Option<f32>,
    width_axis: bool,
) -> Result<f32, LayoutError> {
    let value = match sizing {
        Sizing::Fixed(value) => value.0,
        Sizing::Percent(percent)
            if percent.is_finite() && percent >= 0.0 && maximum.is_finite() =>
        {
            maximum * percent
        }
        Sizing::FitContent | Sizing::Percent(_) => max_content,
        Sizing::MinMax { min, max } if valid_pair(min.0, max.0) => max_content.clamp(min.0, max.0),
        Sizing::Grow { min, max, weight } if valid_weight(weight) => {
            let lower = min.map_or(min_content, |value| value.0);
            let upper = max.map_or(max_content, |value| value.0);
            if !valid_extent(lower) || !valid_extent(upper) || lower > upper {
                return Err(LayoutError::ConstraintViolation);
            }
            max_content.clamp(lower, upper)
        }
        Sizing::AspectRatio(ratio) if ratio.is_finite() && ratio > 0.0 => {
            cross.map_or(max_content, |value| {
                if width_axis {
                    value * ratio
                } else {
                    value / ratio
                }
            })
        }
        _ => return Err(LayoutError::ConstraintViolation),
    };
    let value = value.clamp(minimum, maximum);
    if valid_extent(value) {
        Ok(value)
    } else {
        Err(LayoutError::ConstraintViolation)
    }
}

/// Resolves a child axis after its parent supplies a definite content span.
pub(super) fn resolve_child_axis(
    sizing: Sizing,
    min_content: f32,
    max_content: f32,
    available: f32,
    cross: Option<f32>,
    width_axis: bool,
) -> Result<f32, LayoutError> {
    let value = match sizing {
        Sizing::Fixed(value) => value.0,
        Sizing::Percent(percent) if percent.is_finite() && percent >= 0.0 => available * percent,
        Sizing::FitContent => max_content,
        Sizing::MinMax { min, max } if valid_pair(min.0, max.0) => max_content.clamp(min.0, max.0),
        Sizing::Grow { weight, min, max } if valid_weight(weight) => {
            let lower = min.map_or(min_content, |value| value.0);
            let upper = max.map_or(max_content, |value| value.0);
            if !valid_extent(lower) || !valid_extent(upper) || lower > upper {
                return Err(LayoutError::ConstraintViolation);
            }
            max_content.clamp(lower, upper)
        }
        Sizing::AspectRatio(ratio) if ratio.is_finite() && ratio > 0.0 => {
            cross.map_or(max_content, |value| {
                if width_axis {
                    value * ratio
                } else {
                    value / ratio
                }
            })
        }
        _ => return Err(LayoutError::ConstraintViolation),
    };
    if valid_extent(value) {
        Ok(value)
    } else {
        Err(LayoutError::ConstraintViolation)
    }
}

/// Validates a finite closed pair of extents.
fn valid_pair(minimum: f32, maximum: f32) -> bool {
    valid_extent(minimum) && valid_extent(maximum) && minimum <= maximum
}

/// Validates the style-layer zero-or-bounded-positive weight rule.
fn valid_weight(weight: f32) -> bool {
    weight == 0.0 || (1e-4..=1e6).contains(&weight)
}
