// @author kongweiguang

//! Deterministic residual closure after the primary slope-event solution.

use super::NormalizedItem;

/// Computes the specified absolute and scale-aware conservation tolerance.
pub(super) fn layout_epsilon(target: f64, min_total: f64, base_total: f64) -> f64 {
    let scale = target.max(min_total).max(base_total);
    let ulp = if scale == 0.0 {
        f64::from_bits(1)
    } else {
        f64::from_bits(scale.to_bits() + 1) - scale
    };
    super::LAYOUT_SOLVER_EPS_PX.max(8.0 * ulp)
}

/// Sums non-negative values once in deterministic item order.
pub(super) fn sum_values(values: &[f64]) -> f64 {
    values.iter().copied().sum()
}

/// Applies one index-ordered residual sweep using only the running remainder.
pub(super) fn cleanup_residual(
    items: &[NormalizedItem],
    values: &mut [f64],
    mut residual: f64,
) -> f64 {
    for (item, value) in items.iter().zip(values.iter_mut()) {
        if residual == 0.0 || item.weight == 0.0 || item.eff_min == item.eff_max {
            continue;
        }
        let applied = if residual > 0.0 {
            residual.min(item.eff_max - *value)
        } else {
            residual.max(item.eff_min - *value)
        };
        *value = (*value + applied).clamp(item.eff_min, item.eff_max);
        residual -= applied;
    }
    residual
}

/// Applies a final one-item correction only when summation order exceeds the stated tolerance.
pub(super) fn correct_sum_rounding(
    target: f64,
    items: &[NormalizedItem],
    values: &mut [f64],
    epsilon: f64,
) -> f64 {
    let actual = sum_values(values);
    let residual = target - actual;
    if residual.abs() <= epsilon {
        return actual;
    }
    for (item, value) in items.iter().zip(values.iter_mut()) {
        if item.weight == 0.0 || item.eff_min == item.eff_max {
            continue;
        }
        let adjusted = (*value + residual).clamp(item.eff_min, item.eff_max);
        if adjusted != *value {
            *value = adjusted;
            break;
        }
    }
    sum_values(values)
}
