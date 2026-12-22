// @author kongweiguang

//! Canonical committed node paths that retain the row and semantic namespaces.

use kpui_kernel::{Slot, SlotFlags};
use kpui_types::LocalNodeKey;

/// Builds stable logical paths from a committed preorder slot chunk.
pub(crate) fn canonical_slot_paths(slots: &[Slot], scope_path: &str) -> Vec<Option<String>> {
    let mut paths = vec![None; slots.len()];
    let mut visited = vec![false; slots.len()];
    if !slots.is_empty() {
        let mut root = 0usize;
        let mut steps = 0usize;
        while root < slots.len() && steps < slots.len() {
            let Some(slot) = slots.get(root) else {
                break;
            };
            visit_slot_path(slots, root, scope_path, 0, &mut paths, &mut visited);
            if slot.next_sibling == Slot::NONE_INDEX {
                break;
            }
            root = slot.next_sibling as usize;
            steps += 1;
        }
    }
    paths
}

/// Visits linked children with depth and cycle bounds for defensive inspection.
fn visit_slot_path(
    slots: &[Slot],
    index: usize,
    parent_path: &str,
    depth: usize,
    paths: &mut [Option<String>],
    visited: &mut [bool],
) {
    if depth > 128 || index >= slots.len() || visited[index] {
        return;
    }
    visited[index] = true;
    let Some(slot) = slots.get(index) else {
        return;
    };
    let local = LocalNodeKey {
        key: slot.key,
        is_row_keyed: slot.flags & SlotFlags::ROW_KEYED != 0,
    };
    let namespace = if local.is_row_keyed { "row" } else { "key" };
    let path = format!("{parent_path}/{namespace}:{:016x}", local.key.0);
    paths[index] = Some(path.clone());
    let mut child = slot.first_child;
    let mut steps = 0usize;
    while child != Slot::NONE_INDEX && steps < slots.len() {
        let child_index = child as usize;
        let Some(child_slot) = slots.get(child_index) else {
            break;
        };
        visit_slot_path(slots, child_index, &path, depth + 1, paths, visited);
        child = child_slot.next_sibling;
        steps += 1;
    }
}
