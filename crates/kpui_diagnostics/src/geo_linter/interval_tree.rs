// @author kongweiguang

//! AVL interval tree augmented with maximum subtree end for output-sensitive Y queries.

/// One reusable AVL node keyed by `(minimum_y, item_index)`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct IntervalNode {
    active: bool,
    item: usize,
    min_y: f32,
    max_y: f32,
    subtree_max_y: f32,
    left: Option<usize>,
    right: Option<usize>,
    height: u16,
}

/// Dynamic interval tree over a scratch-owned node array.
pub(super) struct IntervalTree<'a> {
    nodes: &'a mut [IntervalNode],
    root: Option<usize>,
}

impl<'a> IntervalTree<'a> {
    /// Starts an empty plane-specific tree over shared scratch storage.
    pub(super) fn new(nodes: &'a mut [IntervalNode], root: Option<usize>) -> Self {
        Self { nodes, root }
    }

    /// Returns the root handle after updates.
    pub(super) const fn root(&self) -> Option<usize> {
        self.root
    }

    /// Inserts an interval in logarithmic time and restores AVL balance.
    pub(super) fn insert(&mut self, item: usize, min_y: f32, max_y: f32) {
        self.nodes[item] = IntervalNode {
            active: true,
            item,
            min_y,
            max_y,
            subtree_max_y: max_y,
            left: None,
            right: None,
            height: 1,
        };
        self.root = insert_rec(self.nodes, self.root, item);
    }

    /// Removes an interval in logarithmic time and restores AVL balance.
    pub(super) fn remove(&mut self, item: usize) {
        if !self.nodes[item].active {
            return;
        }
        let key = (self.nodes[item].min_y, item);
        self.root = remove_rec(self.nodes, self.root, key);
        self.nodes[item] = IntervalNode::default();
    }

    /// Visits intersecting intervals in output-sensitive order until the visitor stops.
    pub(super) fn query(&self, min_y: f32, max_y: f32, mut visit: impl FnMut(usize) -> bool) {
        query_rec(self.nodes, self.root, min_y, max_y, &mut visit);
    }
}

fn key_cmp(nodes: &[IntervalNode], left: usize, right: usize) -> core::cmp::Ordering {
    nodes[left]
        .min_y
        .total_cmp(&nodes[right].min_y)
        .then_with(|| nodes[left].item.cmp(&nodes[right].item))
}

fn height(nodes: &[IntervalNode], root: Option<usize>) -> u16 {
    root.map_or(0, |index| nodes[index].height)
}
fn max_end(nodes: &[IntervalNode], root: Option<usize>) -> f32 {
    root.map_or(f32::NEG_INFINITY, |index| nodes[index].subtree_max_y)
}

fn update(nodes: &mut [IntervalNode], root: usize) {
    let node = nodes[root];
    nodes[root].height = 1 + height(nodes, node.left).max(height(nodes, node.right));
    nodes[root].subtree_max_y = node
        .max_y
        .max(max_end(nodes, node.left))
        .max(max_end(nodes, node.right));
}

fn rotate_right(nodes: &mut [IntervalNode], root: usize) -> usize {
    let Some(pivot) = nodes[root].left else {
        return root;
    };
    let middle = nodes[pivot].right;
    nodes[pivot].right = Some(root);
    nodes[root].left = middle;
    update(nodes, root);
    update(nodes, pivot);
    pivot
}

fn rotate_left(nodes: &mut [IntervalNode], root: usize) -> usize {
    let Some(pivot) = nodes[root].right else {
        return root;
    };
    let middle = nodes[pivot].left;
    nodes[pivot].left = Some(root);
    nodes[root].right = middle;
    update(nodes, root);
    update(nodes, pivot);
    pivot
}

fn balance(nodes: &mut [IntervalNode], root: usize) -> usize {
    update(nodes, root);
    let factor =
        i32::from(height(nodes, nodes[root].left)) - i32::from(height(nodes, nodes[root].right));
    if factor > 1 {
        if let Some(left) = nodes[root].left
            && height(nodes, nodes[left].right) > height(nodes, nodes[left].left)
        {
            nodes[root].left = Some(rotate_left(nodes, left));
        }
        return rotate_right(nodes, root);
    }
    if factor < -1 {
        if let Some(right) = nodes[root].right
            && height(nodes, nodes[right].left) > height(nodes, nodes[right].right)
        {
            nodes[root].right = Some(rotate_right(nodes, right));
        }
        return rotate_left(nodes, root);
    }
    root
}

fn insert_rec(nodes: &mut [IntervalNode], root: Option<usize>, inserted: usize) -> Option<usize> {
    let Some(root) = root else {
        return Some(inserted);
    };
    if key_cmp(nodes, inserted, root).is_lt() {
        nodes[root].left = insert_rec(nodes, nodes[root].left, inserted);
    } else {
        nodes[root].right = insert_rec(nodes, nodes[root].right, inserted);
    }
    Some(balance(nodes, root))
}

fn detach_min(nodes: &mut [IntervalNode], root: usize) -> (Option<usize>, usize) {
    let Some(left) = nodes[root].left else {
        let right = nodes[root].right;
        nodes[root].right = None;
        return (right, root);
    };
    let (new_left, minimum) = detach_min(nodes, left);
    nodes[root].left = new_left;
    (Some(balance(nodes, root)), minimum)
}

fn remove_rec(
    nodes: &mut [IntervalNode],
    root: Option<usize>,
    target_key: (f32, usize),
) -> Option<usize> {
    let root = root?;
    let ordering = nodes[root]
        .min_y
        .total_cmp(&target_key.0)
        .then_with(|| nodes[root].item.cmp(&target_key.1));
    if ordering.is_lt() {
        nodes[root].right = remove_rec(nodes, nodes[root].right, target_key);
        return Some(balance(nodes, root));
    }
    if ordering.is_gt() {
        nodes[root].left = remove_rec(nodes, nodes[root].left, target_key);
        return Some(balance(nodes, root));
    }
    match (nodes[root].left, nodes[root].right) {
        (None, right) => right,
        (left, None) => left,
        (left, Some(right)) => {
            let (new_right, successor) = detach_min(nodes, right);
            nodes[successor].left = left;
            nodes[successor].right = new_right;
            Some(balance(nodes, successor))
        }
    }
}

fn query_rec(
    nodes: &[IntervalNode],
    root: Option<usize>,
    min_y: f32,
    max_y: f32,
    visit: &mut impl FnMut(usize) -> bool,
) -> bool {
    let Some(root) = root else {
        return true;
    };
    let node = nodes[root];
    if let Some(left) = node.left
        && nodes[left].subtree_max_y > min_y
        && !query_rec(nodes, Some(left), min_y, max_y, visit)
    {
        return false;
    }
    if node.min_y < max_y && node.max_y > min_y && !visit(node.item) {
        return false;
    }
    if node.min_y < max_y {
        return query_rec(nodes, node.right, min_y, max_y, visit);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::{IntervalNode, IntervalTree};

    /// Checks AVL insertion, augmentation, overlap query, and deletion after rotations.
    #[test]
    fn augmented_interval_queries_remain_correct_after_updates() {
        let mut storage = vec![IntervalNode::default(); 12];
        let mut tree = IntervalTree::new(&mut storage, None);
        for index in 0..12 {
            tree.insert(index, index as f32 * 4.0, index as f32 * 4.0 + 2.0);
        }
        let mut found = Vec::new();
        tree.query(9.0, 22.0, |item| {
            found.push(item);
            true
        });
        found.sort_unstable();
        assert_eq!(found, [2, 3, 4, 5]);
        for index in [2, 3, 4, 5] {
            tree.remove(index);
        }
        let mut remaining = Vec::new();
        tree.query(9.0, 22.0, |item| {
            remaining.push(item);
            true
        });
        assert!(remaining.is_empty());
    }
}
