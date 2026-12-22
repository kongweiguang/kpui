// @author kongweiguang

//! Exact scalar spatial dependency batches and barrier-free operation ranges.

use super::bounds_tree::BoundsTree;
use super::types::{BatchPlan, BatchPrimitive, PlannedBatch};
use crate::ops::RenderOp;
use std::ops::Range;

/// Plans exact `b_dep`-constrained batches using the `SoA` `BoundsTree` accelerator.
pub fn plan_batches(items: &[BatchPrimitive]) -> BatchPlan {
    let mut tree = BoundsTree::new();
    let mut plan = BatchPlan::default();
    for (source_index, item) in items.iter().enumerate() {
        let dependency = tree
            .query(item.bounds)
            .iter()
            .map(|hit| hit.batch_index)
            .max();
        let batch_index = place_in_batch(&mut plan, source_index, item.key, dependency);
        tree.insert(item.bounds, batch_index);
    }
    plan
}

/// Scalar reference for the exact painter-order spatial dependency relation.
pub fn plan_batches_reference(items: &[BatchPrimitive]) -> BatchPlan {
    let mut previous: Vec<(super::types::Bounds, usize)> = Vec::with_capacity(items.len());
    let mut plan = BatchPlan::default();
    for (source_index, item) in items.iter().enumerate() {
        let dependency = previous
            .iter()
            .filter(|(bounds, _)| bounds.intersects(item.bounds))
            .map(|(_, batch)| *batch)
            .max();
        let batch_index = place_in_batch(&mut plan, source_index, item.key, dependency);
        previous.push((item.bounds, batch_index));
    }
    plan
}

fn place_in_batch(
    plan: &mut BatchPlan,
    source_index: usize,
    key: crate::planner::BatchKey,
    dependency: Option<usize>,
) -> usize {
    if let Some(dependency) = dependency
        && plan.batches[dependency].key == key
    {
        append_to_batch(plan, dependency, source_index);
        return dependency;
    }
    let first_safe = dependency.map_or(0, |index| index + 1);
    if let Some(index) =
        (first_safe..plan.batches.len()).find(|index| plan.batches[*index].key == key)
    {
        append_to_batch(plan, index, source_index);
        return index;
    }
    let index = plan.batches.len();
    plan.batches.push(PlannedBatch {
        key,
        source_indices: vec![source_index],
    });
    plan.source_to_batch.push(index);
    index
}

fn append_to_batch(plan: &mut BatchPlan, batch_index: usize, source_index: usize) {
    plan.batches[batch_index].source_indices.push(source_index);
    plan.source_to_batch.push(batch_index);
}

/// Splits a render operation slice into maximal reorderable operation-index intervals.
#[must_use]
pub fn barrier_free_regions(ops: &[RenderOp]) -> Vec<Range<usize>> {
    let mut regions = Vec::new();
    let mut start = 0;
    for (index, op) in ops.iter().copied().enumerate() {
        if op.is_hard_barrier() {
            if start < index {
                regions.push(start..index);
            }
            start = index + 1;
        }
    }
    if start < ops.len() {
        regions.push(start..ops.len());
    }
    regions
}
