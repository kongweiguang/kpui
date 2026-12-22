// @author kongweiguang

//! Exact piecewise-linear monotonic-breakpoint main-axis flex water-filling solver `solve_flex_water_filling` (fixes `P1-03` mixed `min`/`max` freeze distortion).

use crate::LayoutError;

/// Per-item specification for main-axis flex space distribution.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlexItemSpec {
    /// Requested base span (finite and `>= 0.0`).
    pub base: f32,
    /// Flex weight (finite and `>= 0.0`; `0.0` marks a fixed, non-flexible item).
    pub weight: f32,
    /// Minimum allowed span (finite and `>= 0.0`).
    pub min: f32,
    /// Maximum allowed span (`>= min`; `f32::INFINITY` denotes unbounded).
    pub max: f32,
}

impl FlexItemSpec {
    /// Constructs a single-item flex water-filling specification.
    #[inline]
    #[must_use]
    pub const fn new(base: f32, weight: f32, min: f32, max: f32) -> Self {
        Self {
            base,
            weight,
            min,
            max,
        }
    }
}

fn validate_flex_inputs(available: f32, items: &[FlexItemSpec]) -> Result<(), LayoutError> {
    if !available.is_finite() || available < 0.0 {
        return Err(LayoutError::InvalidConstraints);
    }
    for item in items {
        let valid = item.base.is_finite()
            && item.base >= 0.0
            && item.weight.is_finite()
            && item.weight >= 0.0
            && item.min.is_finite()
            && item.min >= 0.0
            && !item.max.is_nan()
            && item.max >= item.min;
        if !valid {
            return Err(LayoutError::InvalidConstraints);
        }
    }
    Ok(())
}

#[inline]
fn eval_clamped_sum(items: &[FlexItemSpec], lambda: f64) -> f64 {
    let mut sum = 0.0f64;
    for item in items {
        if item.weight == 0.0 || item.min == item.max {
            sum += f64::from(item.base.clamp(item.min, item.max));
        } else {
            let raw = f64::from(item.base) + lambda * f64::from(item.weight);
            let lo = f64::from(item.min);
            let hi = if item.max.is_finite() {
                f64::from(item.max)
            } else {
                f64::INFINITY
            };
            sum += raw.clamp(lo, hi);
        }
    }
    sum
}

/// Exactly solves the mixed-bound main-axis water-filling equation:
/// `x_i = clamp(base_i + lambda * weight_i, min_i, max_i)` such that `sum(x_i) == available`
/// whenever `available` lies in the feasible interval `[sum(min), sum(max)]`.
///
/// Design rationale (fixes `P1-03`): a naive active-set solver that permanently freezes a first item
/// with `min = 40` causes it to miss extra slack released when a second item saturates at
/// `max = 10`, stopping at `[40, 10, 50]` instead of the symmetric optimum `[45, 10, 45]`.
/// Because `F(lambda) = sum_i clamp(b_i + lambda * w_i, min_i, max_i)` is continuous,
/// monotonically non-decreasing, and piecewise linear in `lambda`, sorting at most `2N` finite
/// breakpoints yields the exact `lambda*` in one closed-form step over the bracketed linear
/// segment (or the trailing unbounded ray).
pub fn solve_flex_water_filling(
    available: f32,
    items: &[FlexItemSpec],
    out_sizes: &mut Vec<f32>,
) -> Result<(), LayoutError> {
    validate_flex_inputs(available, items)?;
    out_sizes.clear();
    if items.is_empty() {
        return Ok(());
    }
    out_sizes.reserve(items.len());

    let mut min_total = 0.0f64;
    let mut max_total = 0.0f64;
    let mut unbounded_weight = 0.0f64;
    let mut breakpoints = Vec::with_capacity(items.len() * 2);

    for item in items {
        if item.weight == 0.0 || item.min == item.max {
            let fixed = f64::from(item.base.clamp(item.min, item.max));
            min_total += fixed;
            max_total += fixed;
        } else {
            let b = f64::from(item.base);
            let w = f64::from(item.weight);
            let lo = f64::from(item.min);
            min_total += lo;
            breakpoints.push((lo - b) / w);
            if item.max.is_finite() {
                let hi = f64::from(item.max);
                max_total += hi;
                breakpoints.push((hi - b) / w);
            } else {
                max_total = f64::INFINITY;
                unbounded_weight += w;
            }
        }
    }

    let target = f64::from(available);
    if breakpoints.is_empty() || target <= min_total {
        for item in items {
            let v = if item.weight == 0.0 || item.min == item.max {
                item.base.clamp(item.min, item.max)
            } else {
                item.min
            };
            out_sizes.push(v);
        }
        return Ok(());
    }
    if max_total.is_finite() && target >= max_total {
        for item in items {
            let v = if item.weight == 0.0 || item.min == item.max {
                item.base.clamp(item.min, item.max)
            } else {
                item.max
            };
            out_sizes.push(v);
        }
        return Ok(());
    }

    breakpoints.sort_by(f64::total_cmp);
    breakpoints.dedup_by(|a, b| (*a - *b).abs() <= 1e-12);

    let lambda = find_exact_lambda(items, &breakpoints, target, unbounded_weight);
    for item in items {
        if item.weight == 0.0 || item.min == item.max {
            out_sizes.push(item.base.clamp(item.min, item.max));
        } else {
            let raw = f64::from(item.base) + lambda * f64::from(item.weight);
            let lo = f64::from(item.min);
            let hi = if item.max.is_finite() {
                f64::from(item.max)
            } else {
                f64::INFINITY
            };
            out_sizes.push(raw.clamp(lo, hi) as f32);
        }
    }
    Ok(())
}

fn find_exact_lambda(
    items: &[FlexItemSpec],
    breakpoints: &[f64],
    target: f64,
    unbounded_weight: f64,
) -> f64 {
    let mut prev_l = breakpoints[0];
    let mut prev_sum = eval_clamped_sum(items, prev_l);
    if target <= prev_sum {
        return prev_l;
    }
    for &next_l in &breakpoints[1..] {
        let next_sum = eval_clamped_sum(items, next_l);
        if target <= next_sum {
            let span_sum = next_sum - prev_sum;
            if span_sum <= 1e-15 {
                return prev_l;
            }
            let frac = (target - prev_sum) / span_sum;
            return prev_l + frac * (next_l - prev_l);
        }
        prev_l = next_l;
        prev_sum = next_sum;
    }
    if unbounded_weight > 0.0 {
        prev_l + (target - prev_sum) / unbounded_weight
    } else {
        prev_l
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_min_and_max_bounds_converge_to_45_10_45_instead_of_premature_40_10_50() {
        let items = [
            FlexItemSpec::new(0.0, 1.0, 40.0, f32::INFINITY),
            FlexItemSpec::new(0.0, 1.0, 0.0, 10.0),
            FlexItemSpec::new(0.0, 1.0, 0.0, f32::INFINITY),
        ];
        let mut out = Vec::new();
        solve_flex_water_filling(100.0, &items, &mut out).unwrap();
        assert_eq!(out, vec![45.0, 10.0, 45.0]);
    }

    #[test]
    fn four_item_cascading_upper_bounds_and_constrained_shrinkage_solve_exactly() {
        let cascading = [
            FlexItemSpec::new(0.0, 1.0, 0.0, 10.0),
            FlexItemSpec::new(0.0, 1.0, 0.0, 28.0),
            FlexItemSpec::new(0.0, 1.0, 0.0, 30.0),
            FlexItemSpec::new(0.0, 1.0, 0.0, f32::INFINITY),
        ];
        let mut out = Vec::new();
        solve_flex_water_filling(100.0, &cascading, &mut out).unwrap();
        assert_eq!(out, vec![10.0, 28.0, 30.0, 32.0]);

        // Constrained shrinkage when available (50) < sum(base) (80).
        let shrinking = [
            FlexItemSpec::new(40.0, 1.0, 30.0, 100.0),
            FlexItemSpec::new(40.0, 1.0, 0.0, 100.0),
        ];
        solve_flex_water_filling(50.0, &shrinking, &mut out).unwrap();
        assert_eq!(out, vec![30.0, 20.0]);

        assert_eq!(
            solve_flex_water_filling(f32::NAN, &shrinking, &mut out),
            Err(LayoutError::InvalidConstraints)
        );
    }
}
