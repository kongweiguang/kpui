// @author kongweiguang

//! Three-tier structure-of-arrays spatial index with exact AABB filtering.

use super::types::Bounds;
use std::collections::{HashMap, HashSet};

const SMALL_CELL: f64 = 64.0;
const MEDIUM_CELL: f64 = 512.0;
const MAX_GRID_CELLS: i128 = 4_096;

#[derive(Clone, Copy, Debug)]
struct TreeRecord {
    bounds: Bounds,
    batch_index: usize,
}

/// One spatial query result with its original item and planned batch indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoundsHit {
    /// Source-order primitive index.
    pub source_index: usize,
    /// Batch containing this prior primitive.
    pub batch_index: usize,
}

/// Three-tier `SoA` accelerator for small, medium, and large spatial bounds.
#[derive(Clone, Debug)]
pub struct BoundsTree {
    small: BoundsTier,
    medium: BoundsTier,
    large: BoundsTier,
    records: Vec<TreeRecord>,
}

impl Default for BoundsTree {
    fn default() -> Self {
        Self::new()
    }
}

impl BoundsTree {
    /// Creates an empty spatial index.
    #[must_use]
    pub fn new() -> Self {
        Self {
            small: BoundsTier::new(SMALL_CELL),
            medium: BoundsTier::new(MEDIUM_CELL),
            large: BoundsTier::new(MEDIUM_CELL),
            records: Vec::new(),
        }
    }

    /// Inserts an item and its current dependency batch into the appropriate size tier.
    pub fn insert(&mut self, bounds: Bounds, batch_index: usize) -> usize {
        let source_index = self.records.len();
        self.records.push(TreeRecord {
            bounds,
            batch_index,
        });
        let area = bounds.area();
        if area < SMALL_CELL * SMALL_CELL {
            self.small.insert(bounds, source_index);
        } else if area < MEDIUM_CELL * MEDIUM_CELL {
            self.medium.insert(bounds, source_index);
        } else {
            self.large.insert(bounds, source_index);
        }
        source_index
    }

    /// Queries all prior items with positive-area intersection, without false negatives.
    #[must_use]
    pub fn query(&self, bounds: Bounds) -> Vec<BoundsHit> {
        if !bounds.is_valid() {
            return Vec::new();
        }
        let mut candidate_indices = HashSet::new();
        self.small.collect_hits(bounds, &mut candidate_indices);
        self.medium.collect_hits(bounds, &mut candidate_indices);
        self.large.collect_hits(bounds, &mut candidate_indices);
        let mut hits: Vec<_> = candidate_indices
            .into_iter()
            .filter_map(|source_index| {
                let record = self.records.get(source_index)?;
                record.bounds.intersects(bounds).then_some(BoundsHit {
                    source_index,
                    batch_index: record.batch_index,
                })
            })
            .collect();
        hits.sort_unstable_by_key(|hit| hit.source_index);
        hits
    }

    /// Returns the number of indexed bounds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Returns whether no bounds have been inserted.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }
}

#[derive(Clone, Debug, Default)]
struct BoundsTier {
    cell_size: f64,
    x0: Vec<f32>,
    y0: Vec<f32>,
    x1: Vec<f32>,
    y1: Vec<f32>,
    source_indices: Vec<usize>,
    cells: HashMap<(i64, i64), Vec<usize>>,
    overflow: Vec<usize>,
}

impl BoundsTier {
    fn new(cell_size: f64) -> Self {
        Self {
            cell_size,
            ..Self::default()
        }
    }

    fn insert(&mut self, bounds: Bounds, source_index: usize) {
        let local_index = self.source_indices.len();
        self.x0.push(bounds.x0);
        self.y0.push(bounds.y0);
        self.x1.push(bounds.x1);
        self.y1.push(bounds.y1);
        self.source_indices.push(source_index);
        let Some(range) = cell_range(bounds, self.cell_size) else {
            self.overflow.push(local_index);
            return;
        };
        if cell_count(range) > MAX_GRID_CELLS {
            self.overflow.push(local_index);
            return;
        }
        for y in range.1..=range.3 {
            for x in range.0..=range.2 {
                self.cells.entry((x, y)).or_default().push(local_index);
            }
        }
    }

    fn collect_hits(&self, bounds: Bounds, output: &mut HashSet<usize>) {
        let Some(range) = cell_range(bounds, self.cell_size) else {
            return;
        };
        let mut local_candidates = HashSet::new();
        if cell_count(range) > MAX_GRID_CELLS {
            local_candidates.extend(0..self.source_indices.len());
        } else {
            local_candidates.extend(self.overflow.iter().copied());
            for y in range.1..=range.3 {
                for x in range.0..=range.2 {
                    if let Some(indices) = self.cells.get(&(x, y)) {
                        local_candidates.extend(indices.iter().copied());
                    }
                }
            }
        }
        for local_index in local_candidates {
            if self.intersects(local_index, bounds)
                && let Some(source_index) = self.source_indices.get(local_index)
            {
                output.insert(*source_index);
            }
        }
    }

    fn intersects(&self, index: usize, bounds: Bounds) -> bool {
        self.x0.get(index).is_some_and(|x0| *x0 < bounds.x1)
            && self.x1.get(index).is_some_and(|x1| *x1 > bounds.x0)
            && self.y0.get(index).is_some_and(|y0| *y0 < bounds.y1)
            && self.y1.get(index).is_some_and(|y1| *y1 > bounds.y0)
    }
}

fn cell_range(bounds: Bounds, cell_size: f64) -> Option<(i64, i64, i64, i64)> {
    if !bounds.is_valid() || !cell_size.is_finite() || cell_size <= 0.0 {
        return None;
    }
    let cell = |coordinate: f32| (f64::from(coordinate) / cell_size).floor() as i64;
    Some((
        cell(bounds.x0),
        cell(bounds.y0),
        cell(bounds.x1),
        cell(bounds.y1),
    ))
}

fn cell_count(range: (i64, i64, i64, i64)) -> i128 {
    let width = i128::from(range.2) - i128::from(range.0) + 1;
    let height = i128::from(range.3) - i128::from(range.1) + 1;
    width.saturating_mul(height)
}
