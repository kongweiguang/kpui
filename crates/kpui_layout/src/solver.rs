// @author kongweiguang

//! Cancellation-free `O(N log N)` flex water-filling with a compatible `f32` adapter.

mod events;
mod residual;
mod tree;

use crate::LayoutError;
use events::{Event, fill_events, push_events, scan_events, sort_events};
use kpui_types::MAX_LAYOUT_EXTENT_PX;
use residual::{cleanup_residual, correct_sum_rounding, layout_epsilon, sum_values};
use tree::SumNode;

/// Absolute conservation tolerance floor in logical pixels.
pub const LAYOUT_SOLVER_EPS_PX: f64 = 1e-6;

/// Flex item inputs represented at the authoritative `f64` solver boundary.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlexItemSpec64 {
    /// Requested unadjusted base size.
    pub base: f64,
    /// Flex weight; zero fixes the clamped base size.
    pub weight: f64,
    /// Inclusive lower size bound.
    pub min: f64,
    /// Inclusive upper size bound; positive infinity means unbounded.
    pub max: f64,
}

impl FlexItemSpec64 {
    /// Constructs a flex input without hiding validation until solve time.
    #[must_use]
    pub const fn new(base: f64, weight: f64, min: f64, max: f64) -> Self {
        Self {
            base,
            weight,
            min,
            max,
        }
    }
}

/// Legacy `f32` item specification retained for benchmark and downstream compatibility.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlexItemSpec {
    /// Requested unadjusted base size.
    pub base: f32,
    /// Flex weight; zero fixes the clamped base size.
    pub weight: f32,
    /// Inclusive lower size bound.
    pub min: f32,
    /// Inclusive upper size bound; positive infinity means unbounded.
    pub max: f32,
}

impl FlexItemSpec {
    /// Constructs a compatible single-item flex water-filling input.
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

/// Reusable frame scratch for large event lists, trees, and residual subproblems.
#[derive(Debug, Default)]
pub struct FlexSolverScratch {
    events: Vec<Event>,
    tree: Vec<SumNode>,
    normalized: Vec<NormalizedItem>,
    delta_normalized: Vec<NormalizedItem>,
    values: Vec<f64>,
    delta_values: Vec<f64>,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct NormalizedItem {
    weight: f64,
    eff_min: f64,
    eff_max: f64,
    lambda_min: f64,
    lambda_max: f64,
}

/// Solves the bounded monotone water-filling equation using fresh frame scratch.
pub fn solve_flex_water_filling_f64(
    available: f64,
    items: &[FlexItemSpec64],
    out_sizes: &mut Vec<f64>,
) -> Result<(), LayoutError> {
    solve_flex_water_filling_f64_with_scratch(
        available,
        items,
        out_sizes,
        &mut FlexSolverScratch::default(),
    )
}

/// Solves with caller-owned large-input buffers; inputs of at most sixteen use stack scratch.
pub fn solve_flex_water_filling_f64_with_scratch(
    available: f64,
    items: &[FlexItemSpec64],
    out_sizes: &mut Vec<f64>,
    scratch: &mut FlexSolverScratch,
) -> Result<(), LayoutError> {
    if !valid_extent(available) {
        return Err(LayoutError::ConstraintViolation);
    }
    out_sizes.clear();
    if items.len() <= 16 {
        solve_small(available, items, out_sizes, scratch)
    } else {
        solve_large(available, items, out_sizes, scratch)
    }
}

/// Uses fixed arrays for all internal work when the item count fits the stack fast path.
fn solve_small(
    target: f64,
    specs: &[FlexItemSpec64],
    out_sizes: &mut Vec<f64>,
    scratch: &mut FlexSolverScratch,
) -> Result<(), LayoutError> {
    let count = specs.len();
    let mut normalized = [NormalizedItem::default(); 16];
    let (min_total, max_total, base_total) = normalize(specs, &mut normalized[..count])?;
    let mut values = [0.0; 16];
    let mut delta_values = [0.0; 16];
    let mut delta_items = [NormalizedItem::default(); 16];
    let items = &normalized[..count];
    solve_normalized(
        target,
        items,
        &mut values[..count],
        &mut scratch.events,
        &mut scratch.tree,
    );
    let mut buffers = ResidualBuffers {
        delta_items: &mut delta_items[..count],
        delta_values: &mut delta_values[..count],
        events: &mut scratch.events,
        tree: &mut scratch.tree,
    };
    close_residual(
        ResidualInput {
            target,
            items,
            min_total,
            base_total,
            feasible: min_total <= target && target <= max_total,
        },
        &mut values[..count],
        &mut buffers,
    )?;
    out_sizes.extend_from_slice(&values[..count]);
    Ok(())
}

/// Uses reusable frame buffers for event, tree, normalized, and value storage.
fn solve_large(
    target: f64,
    specs: &[FlexItemSpec64],
    out_sizes: &mut Vec<f64>,
    scratch: &mut FlexSolverScratch,
) -> Result<(), LayoutError> {
    let count = specs.len();
    scratch.normalized.resize(count, NormalizedItem::default());
    scratch
        .delta_normalized
        .resize(count, NormalizedItem::default());
    scratch.values.resize(count, 0.0);
    scratch.delta_values.resize(count, 0.0);
    let (min_total, max_total, base_total) = normalize(specs, &mut scratch.normalized)?;
    solve_normalized(
        target,
        &scratch.normalized,
        &mut scratch.values,
        &mut scratch.events,
        &mut scratch.tree,
    );
    let mut buffers = ResidualBuffers {
        delta_items: &mut scratch.delta_normalized,
        delta_values: &mut scratch.delta_values,
        events: &mut scratch.events,
        tree: &mut scratch.tree,
    };
    close_residual(
        ResidualInput {
            target,
            items: &scratch.normalized,
            min_total,
            base_total,
            feasible: min_total <= target && target <= max_total,
        },
        &mut scratch.values,
        &mut buffers,
    )?;
    out_sizes.extend_from_slice(&scratch.values);
    Ok(())
}

/// Adapts existing `f32` callers to the authoritative solver without changing their signatures.
pub fn solve_flex_water_filling(
    available: f32,
    items: &[FlexItemSpec],
    out_sizes: &mut Vec<f32>,
) -> Result<(), LayoutError> {
    let specs: Vec<_> = items
        .iter()
        .map(|item| {
            FlexItemSpec64::new(
                f64::from(item.base),
                f64::from(item.weight),
                f64::from(item.min),
                f64::from(item.max),
            )
        })
        .collect();
    let mut solved = Vec::with_capacity(items.len());
    solve_flex_water_filling_f64(f64::from(available), &specs, &mut solved)?;
    out_sizes.clear();
    out_sizes.extend(solved.into_iter().map(|size| size as f32));
    Ok(())
}

/// Normalizes fixed items once and computes feasible totals from effective bounds only.
fn normalize(
    specs: &[FlexItemSpec64],
    normalized: &mut [NormalizedItem],
) -> Result<(f64, f64, f64), LayoutError> {
    let mut min_total = 0.0;
    let mut max_total = 0.0;
    let mut base_total = 0.0;
    for (source, target) in specs.iter().zip(normalized.iter_mut()) {
        if !valid_item(*source) {
            return Err(LayoutError::ConstraintViolation);
        }
        let fixed = source.min == source.max || source.weight == 0.0;
        let (eff_min, eff_max) = if source.min == source.max {
            (source.min, source.min)
        } else if source.weight == 0.0 {
            let value = source.base.clamp(source.min, source.max);
            (value, value)
        } else {
            (source.min, source.max)
        };
        let weight = if fixed { 0.0 } else { source.weight };
        *target = NormalizedItem {
            weight,
            eff_min,
            eff_max,
            lambda_min: if weight == 0.0 {
                0.0
            } else {
                (eff_min - source.base) / weight
            },
            lambda_max: if weight == 0.0 || eff_max == f64::INFINITY {
                f64::INFINITY
            } else {
                (eff_max - source.base) / weight
            },
        };
        min_total += eff_min;
        max_total += eff_max;
        base_total += source.base;
    }
    Ok((min_total, max_total, base_total))
}

/// Produces a bounded candidate by deterministic events, then applies no hidden tolerance skip.
fn solve_normalized(
    target: f64,
    items: &[NormalizedItem],
    output: &mut [f64],
    reusable_events: &mut Vec<Event>,
    reusable_tree: &mut Vec<SumNode>,
) {
    let min_total = items.iter().map(|item| item.eff_min).sum::<f64>();
    let max_total = items.iter().map(|item| item.eff_max).sum::<f64>();
    if target <= min_total {
        output
            .iter_mut()
            .zip(items)
            .for_each(|(value, item)| *value = item.eff_min);
        return;
    }
    if target >= max_total {
        output
            .iter_mut()
            .zip(items)
            .for_each(|(value, item)| *value = item.eff_max);
        return;
    }
    if items.len() <= 16 {
        let mut events = [Event::default(); 32];
        let count = fill_events(items, &mut events);
        sort_events(&mut events[..count]);
        scan_events(target, items, &events[..count], output, reusable_tree);
    } else {
        reusable_events.clear();
        reusable_events.reserve(items.len() * 2);
        push_events(items, reusable_events);
        sort_events(reusable_events);
        scan_events(target, items, reusable_events, output, reusable_tree);
        reusable_events.clear();
    }
}

struct ResidualInput<'a> {
    target: f64,
    items: &'a [NormalizedItem],
    min_total: f64,
    base_total: f64,
    feasible: bool,
}

struct ResidualBuffers<'a> {
    delta_items: &'a mut [NormalizedItem],
    delta_values: &'a mut [f64],
    events: &'a mut Vec<Event>,
    tree: &'a mut Vec<SumNode>,
}

/// Re-solves every nonzero residue from zero base, then closes sum roundoff in index order.
fn close_residual(
    input: ResidualInput<'_>,
    values: &mut [f64],
    buffers: &mut ResidualBuffers<'_>,
) -> Result<(), LayoutError> {
    if !input.feasible {
        return Ok(());
    }
    let epsilon = layout_epsilon(input.target, input.min_total, input.base_total);
    let first_residual = input.target - sum_values(values);
    if first_residual != 0.0 {
        make_directional_items(first_residual, input.items, values, buffers.delta_items);
        solve_normalized(
            first_residual.abs(),
            buffers.delta_items,
            buffers.delta_values,
            buffers.events,
            buffers.tree,
        );
        for ((value, item), delta) in values
            .iter_mut()
            .zip(input.items)
            .zip(buffers.delta_values.iter().copied())
        {
            *value = if first_residual > 0.0 {
                (*value + delta).min(item.eff_max)
            } else {
                (*value - delta).max(item.eff_min)
            };
        }
    }
    let remainder = input.target - sum_values(values);
    let _ = cleanup_residual(input.items, values, remainder);
    let actual = correct_sum_rounding(input.target, input.items, values, epsilon);
    if (input.target - actual).abs() > epsilon {
        let residual = input.target - actual;
        let _ = cleanup_residual(input.items, values, residual);
        if (input.target - sum_values(values)).abs() > epsilon {
            return Err(LayoutError::ConstraintViolation);
        }
    }
    if values
        .iter()
        .zip(input.items)
        .any(|(value, item)| *value < item.eff_min || *value > item.eff_max)
    {
        return Err(LayoutError::ConstraintViolation);
    }
    Ok(())
}

/// Builds normalized zero-base capacities from effective bounds only.
fn make_directional_items(
    residual: f64,
    items: &[NormalizedItem],
    values: &[f64],
    delta_items: &mut [NormalizedItem],
) {
    for ((directional, item), value) in delta_items.iter_mut().zip(items).zip(values) {
        let capacity = if residual > 0.0 {
            (item.eff_max - *value).max(0.0)
        } else {
            (*value - item.eff_min).max(0.0)
        };
        let weight = if capacity == 0.0 { 0.0 } else { item.weight };
        *directional = NormalizedItem {
            weight,
            eff_min: 0.0,
            eff_max: capacity,
            lambda_min: 0.0,
            lambda_max: if weight == 0.0 || capacity == f64::INFINITY {
                f64::INFINITY
            } else {
                capacity / weight
            },
        };
    }
}

/// Checks all public solver input domain and weight rules before normalization.
fn valid_item(item: FlexItemSpec64) -> bool {
    valid_extent(item.base)
        && valid_extent(item.min)
        && (item.max == f64::INFINITY || valid_extent(item.max))
        && item.max >= item.min
        && (item.weight == 0.0 || (1e-4..=1e6).contains(&item.weight))
}

/// Checks a non-negative finite value against the shared single-box domain.
fn valid_extent(value: f64) -> bool {
    value.is_finite() && (0.0..=f64::from(MAX_LAYOUT_EXTENT_PX)).contains(&value)
}

#[cfg(test)]
mod tests;
