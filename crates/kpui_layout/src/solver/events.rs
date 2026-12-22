// @author kongweiguang

//! Deterministic slope events, winner intervals, and collapsed-breakpoint fallback.

use super::NormalizedItem;
use super::tree::{SegmentTree, SumNode};

/// A single activation or saturation transition in lambda order.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Event {
    lambda: f64,
    item: usize,
    regime_rank: u8,
}

impl Event {
    /// Builds an activation event, ordered before saturation at an equal breakpoint.
    pub(super) const fn activation(lambda: f64, item: usize) -> Self {
        Self {
            lambda,
            item,
            regime_rank: 0,
        }
    }

    /// Builds a saturation event, ordered after activation at an equal breakpoint.
    pub(super) const fn saturation(lambda: f64, item: usize) -> Self {
        Self {
            lambda,
            item,
            regime_rank: 1,
        }
    }
}

/// Sorts by the required total order without merging distinct floating breakpoints.
pub(super) fn sort_events(events: &mut [Event]) {
    events.sort_by(|left, right| {
        left.lambda
            .total_cmp(&right.lambda)
            .then_with(|| left.regime_rank.cmp(&right.regime_rank))
            .then_with(|| left.item.cmp(&right.item))
    });
}

/// Appends activation and finite saturation transitions for each flexible item.
pub(super) fn push_events(items: &[NormalizedItem], events: &mut Vec<Event>) {
    for (index, item) in items.iter().enumerate() {
        if item.weight > 0.0 && item.eff_min < item.eff_max {
            events.push(Event::activation(item.lambda_min, index));
            if item.eff_max.is_finite() {
                events.push(Event::saturation(item.lambda_max, index));
            }
        }
    }
}

/// Fills the stack event buffer for at most sixteen items.
pub(super) fn fill_events(items: &[NormalizedItem], events: &mut [Event; 32]) -> usize {
    let mut count = 0;
    for (index, item) in items.iter().enumerate() {
        if item.weight > 0.0 && item.eff_min < item.eff_max {
            events[count] = Event::activation(item.lambda_min, index);
            count += 1;
            if item.eff_max.is_finite() {
                events[count] = Event::saturation(item.lambda_max, index);
                count += 1;
            }
        }
    }
    count
}

/// Uses inline tree storage for small frames and reuses the large frame tree otherwise.
pub(super) fn scan_events(
    target: f64,
    items: &[NormalizedItem],
    events: &[Event],
    output: &mut [f64],
    reusable_tree: &mut Vec<SumNode>,
) {
    let leaf_base = items.len().next_power_of_two();
    let node_count = leaf_base * 2;
    if items.len() <= 16 {
        let mut inline = [SumNode::default(); 64];
        scan_with_tree(target, items, events, output, &mut inline[..node_count]);
    } else {
        reusable_tree.clear();
        reusable_tree.resize(node_count, SumNode::default());
        scan_with_tree(target, items, events, output, reusable_tree);
        reusable_tree.clear();
    }
}

/// Scans event batches while all tree nodes share one caller-provided storage slice.
fn scan_with_tree(
    target: f64,
    items: &[NormalizedItem],
    events: &[Event],
    output: &mut [f64],
    nodes: &mut [SumNode],
) {
    let Some(first) = events.first() else {
        output
            .iter_mut()
            .zip(items)
            .for_each(|(value, item)| *value = item.eff_min);
        return;
    };
    let mut tree = SegmentTree::new(items, first.lambda, nodes);
    let mut cursor = 0;
    while cursor < events.len() {
        let lambda = events[cursor].lambda;
        let before = tree.sum_at(lambda);
        if tree.weight() > 0.0 && target <= before {
            let left = tree.anchor();
            let delta = (target - tree.sum_at(left)) / tree.weight();
            write_interval_candidate(items, left, delta.max(0.0), output);
            return;
        }
        let start = cursor;
        while cursor < events.len() && events[cursor].lambda == lambda {
            let event = events[cursor];
            let item = items[event.item];
            if event.regime_rank == 0 {
                tree.replace_leaf(event.item, item.weight, item.eff_min, lambda);
            } else {
                tree.replace_leaf(event.item, 0.0, item.eff_max, lambda);
            }
            cursor += 1;
        }
        let after = tree.sum_at(lambda);
        if before < target && after >= target {
            write_collapsed_candidate(items, Some(lambda), output);
            return;
        }
        if tree.weight() > 0.0 && target >= after {
            let next = events
                .get(cursor)
                .map_or(f64::INFINITY, |event| event.lambda);
            let delta = (target - after) / tree.weight();
            if delta >= 0.0 && delta <= next - lambda {
                write_interval_candidate(items, lambda, delta, output);
                return;
            }
        }
        if cursor == start {
            break;
        }
    }
    write_collapsed_candidate(items, None, output);
}

/// Reconstructs active values from local unlock-point offsets at an interval's left edge.
fn write_interval_candidate(
    items: &[NormalizedItem],
    lambda_left: f64,
    delta: f64,
    output: &mut [f64],
) {
    for (value, item) in output.iter_mut().zip(items) {
        *value = if item.weight == 0.0 {
            item.eff_min
        } else if item.lambda_max <= lambda_left {
            item.eff_max
        } else if item.lambda_min <= lambda_left {
            let offset = item.eff_min + (lambda_left - item.lambda_min) * item.weight;
            (offset + delta * item.weight).clamp(item.eff_min, item.eff_max)
        } else {
            item.eff_min
        };
    }
}

/// Builds the bounded pre-crossing candidate when an interval collapses in `f64`.
fn write_collapsed_candidate(items: &[NormalizedItem], crossing: Option<f64>, output: &mut [f64]) {
    for (value, item) in output.iter_mut().zip(items) {
        *value = match crossing {
            Some(lambda) if item.weight > 0.0 && item.lambda_max < lambda => item.eff_max,
            Some(lambda)
                if item.weight > 0.0 && item.lambda_min < lambda && lambda < item.lambda_max =>
            {
                (item.eff_min + (lambda - item.lambda_min) * item.weight)
                    .clamp(item.eff_min, item.eff_max)
            }
            _ => item.eff_min,
        };
    }
}
