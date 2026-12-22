// @author kongweiguang

//! Binary slope and value sum tree with addition-only ancestor rebuilds.

use super::NormalizedItem;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct SumNode {
    weight: f64,
    value: f64,
    anchor: f64,
}

impl SumNode {
    /// Evaluates a node from its local anchor without changing stored aggregate state.
    #[inline]
    fn value_at(self, lambda: f64) -> f64 {
        self.value + (lambda - self.anchor) * self.weight
    }
}

/// Binary tree borrowing stack or reusable storage supplied by the event scanner.
pub(super) struct SegmentTree<'a> {
    nodes: &'a mut [SumNode],
    leaf_base: usize,
}

impl<'a> SegmentTree<'a> {
    /// Builds leaves from effective lower bounds into caller-owned node storage.
    pub(super) fn new(items: &[NormalizedItem], anchor: f64, nodes: &'a mut [SumNode]) -> Self {
        let leaf_base = items.len().next_power_of_two();
        nodes.fill(SumNode::default());
        let mut tree = Self { nodes, leaf_base };
        for (index, item) in items.iter().enumerate() {
            tree.nodes[leaf_base + index] = SumNode {
                value: item.eff_min,
                anchor,
                ..SumNode::default()
            };
        }
        for index in (1..leaf_base).rev() {
            tree.rebuild(index, anchor);
        }
        tree
    }

    /// Returns the active non-negative total slope.
    pub(super) fn weight(&self) -> f64 {
        self.nodes[1].weight
    }

    /// Returns the root's last local lambda anchor.
    pub(super) fn anchor(&self) -> f64 {
        self.nodes[1].anchor
    }

    /// Evaluates the root from its local sum and active slope.
    pub(super) fn sum_at(&self, lambda: f64) -> f64 {
        self.nodes[1].value_at(lambda)
    }

    /// Replaces one leaf and rebuilds each ancestor strictly by child addition.
    pub(super) fn replace_leaf(&mut self, item: usize, weight: f64, value: f64, lambda: f64) {
        let mut index = self.leaf_base + item;
        self.nodes[index] = SumNode {
            weight,
            value,
            anchor: lambda,
        };
        index /= 2;
        while index > 0 {
            self.rebuild(index, lambda);
            index /= 2;
        }
    }

    /// Recomputes an ancestor from local child values without subtracting an old slope.
    fn rebuild(&mut self, index: usize, lambda: f64) {
        let left = self.nodes[index * 2];
        let right = self.nodes[index * 2 + 1];
        self.nodes[index] = SumNode {
            weight: left.weight + right.weight,
            value: left.value_at(lambda) + right.value_at(lambda),
            anchor: lambda,
        };
    }
}
