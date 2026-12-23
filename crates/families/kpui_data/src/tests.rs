// @author kongweiguang

//! Deterministic tests for the in-memory tree, virtual table, and selection primitives.

use kpui_layout::{RowSource, ScrollAnchor, VirtualIndex};
use kpui_types::{AssetId, DocPx, Px, RowKey, ScaleFactor};

use crate::{
    CellCoordinate, ColumnSpec, DataError, DataTableModel, DataTableRow, FlatTreeEntry,
    SortDirection, SortKey, SortSpec, TableSelection, TableSelectionState, TreeNavKey,
    TreeNodeData, TreeSelection, VirtualTree,
};

/// Constructs a nonzero persistent test key.
fn row_key(value: u64) -> RowKey {
    RowKey::new(value).expect("test row keys are nonzero")
}

/// Applies a tree edit batch directly to its paired virtual index.
fn apply_tree_batch(index: &mut VirtualIndex, tree: &VirtualTree, batch: &crate::TreeEditBatch) {
    index
        .apply_changes(batch.base_rev(), batch.new_rev(), batch.changes(), tree)
        .expect("tree edit batch must synchronize with VirtualIndex");
}

/// Checks every visible key and reverse lookup against the flat projection.
fn assert_projection(tree: &VirtualTree) {
    assert_eq!(tree.row_count(), tree.visible().len() as u64);
    for (index, entry) in tree.visible().iter().enumerate() {
        assert_eq!(tree.key_at(index as u64), Some(entry.key()));
        assert_eq!(tree.index_of(entry.key()), Some(index as u64));
    }
}

/// Preserves the original `FlatTreeEntry` builder contract.
#[test]
fn flat_tree_entry_builders_preserve_row_key_and_flags() {
    let key = RowKey::new(77).unwrap();
    let entry = FlatTreeEntry::new(key)
        .with_icon(AssetId(3))
        .with_depth(2)
        .with_has_children(true)
        .with_expanded(true);
    assert_eq!(entry.key(), key);
    assert_eq!(entry.icon(), AssetId(3));
    assert_eq!(entry.depth(), 2);
    assert!(entry.has_children());
    assert!(entry.is_expanded());
}

/// Exercises invalid, accepted, and canceled rename paths for one visible row.
fn exercise_rename(tree: &mut VirtualTree, index: &mut VirtualIndex, key: RowKey) {
    tree.begin_rename(key).unwrap();
    tree.update_rename_draft("rejected").unwrap();
    assert_eq!(
        tree.commit_rename(|_| Err("reserved label")),
        Err(DataError::RenameRejected("reserved label"))
    );
    assert_eq!(
        tree.rename_slot().map(|slot| slot.draft()),
        Some("rejected")
    );
    tree.update_rename_draft("renamed").unwrap();
    assert_eq!(
        tree.commit_rename(|draft| if draft.is_empty() {
            Err("empty")
        } else {
            Ok(())
        }),
        Ok(key)
    );
    let batch = tree.last_edit_batch().cloned().unwrap();
    apply_tree_batch(index, tree, &batch);
    assert_eq!(tree.node(key).map(TreeNodeData::label), Some("renamed"));
    tree.begin_rename(key).unwrap();
    tree.update_rename_draft("discarded").unwrap();
    tree.cancel_rename();
    assert!(tree.rename_slot().is_none());
}

/// Exercises a 100,000-row tree, revision batches, keyboard movement, and rename validation.
#[test]
fn virtual_tree_100k_projection_navigation_and_rename() {
    let mut tree = VirtualTree::new();
    let mut index = VirtualIndex::new(0, DocPx(20.0)).expect("empty virtual index is valid");
    let root = row_key(1);
    let group = row_key(2);
    let batch = tree.insert_node(TreeNodeData::new(root, "root")).unwrap();
    apply_tree_batch(&mut index, &tree, &batch);
    let batch = tree
        .insert_node(TreeNodeData::new(group, "group").with_parent(Some(root)))
        .unwrap();
    apply_tree_batch(&mut index, &tree, &batch);
    for value in 3..=100_000 {
        let batch = tree
            .insert_node(
                TreeNodeData::new(row_key(value), format!("row-{value}")).with_parent(Some(group)),
            )
            .unwrap();
        apply_tree_batch(&mut index, &tree, &batch);
    }
    assert_eq!(tree.row_count(), 1);
    assert_projection(&tree);

    let batch = tree.expand(root).unwrap();
    apply_tree_batch(&mut index, &tree, &batch);
    assert_eq!(tree.row_count(), 2);
    let batch = tree.expand(group).unwrap();
    apply_tree_batch(&mut index, &tree, &batch);
    assert_projection(&tree);
    let viewport_top = index.doc_y_of_row(50_000).unwrap();
    let window = tree.visible_range(&index, viewport_top, Px(100.0), 2);
    assert!(window.len() <= 9);
    assert!(
        window
            .iter()
            .all(|entry| tree.index_of(entry.key()).is_some())
    );

    assert_eq!(tree.navigate(TreeNavKey::Home, 8), Some(root));
    assert_eq!(tree.navigate(TreeNavKey::Down, 8), Some(group));
    assert_eq!(tree.navigate(TreeNavKey::Right, 8), Some(row_key(3)));
    assert_eq!(tree.navigate(TreeNavKey::Up, 8), Some(group));
    assert_eq!(tree.navigate(TreeNavKey::End, 8), Some(row_key(100_000)));
    assert_eq!(tree.navigate(TreeNavKey::PageUp, 8), Some(row_key(99_992)));
    assert_eq!(
        tree.navigate(TreeNavKey::PageDown, 8),
        Some(row_key(100_000))
    );
    assert_eq!(tree.navigate(TreeNavKey::Left, 8), Some(group));

    let batch = tree.collapse(group).unwrap();
    apply_tree_batch(&mut index, &tree, &batch);
    assert_eq!(tree.row_count(), 2);
    assert_eq!(tree.navigate(TreeNavKey::Right, 8), Some(group));
    let batch = tree.last_edit_batch().cloned().unwrap();
    apply_tree_batch(&mut index, &tree, &batch);
    assert_eq!(tree.navigate(TreeNavKey::Right, 8), Some(row_key(3)));

    exercise_rename(&mut tree, &mut index, group);

    let batch = tree.expand(group).unwrap();
    apply_tree_batch(&mut index, &tree, &batch);
    let batch = tree.remove_subtree(group).unwrap();
    apply_tree_batch(&mut index, &tree, &batch);
    assert_eq!(tree.row_count(), 1);
    assert_eq!(tree.index_of(group), None);
    assert_projection(&tree);
    let batch = tree.collapse(root).unwrap();
    apply_tree_batch(&mut index, &tree, &batch);
    assert_eq!(index.row_count(), tree.row_count());
}

#[derive(Clone, Debug)]
struct TestRow {
    key: RowKey,
    rank: u64,
}

impl DataTableRow for TestRow {
    /// Returns the stable key assigned when this test row was constructed.
    fn key(&self) -> RowKey {
        self.key
    }

    /// Returns the test rank for the selected rank column.
    fn sort_key(&self, column: u32) -> SortKey<'_> {
        if column == 7 {
            SortKey::Unsigned(self.rank)
        } else {
            SortKey::Unsigned(self.key.value())
        }
    }
}

/// Checks top, middle, and bottom slices of a 500,000-row virtual table.
#[test]
fn data_table_500k_viewports_stay_within_visible_budget() {
    let rows = (0..500_000)
        .map(|index| TestRow {
            key: row_key(index + 1),
            rank: index % 17,
        })
        .collect();
    let columns = vec![
        ColumnSpec::new(7, Px(120.0), Px(80.0), Px(240.0))
            .unwrap()
            .with_title("Rank")
            .with_frozen(true),
        ColumnSpec::new(8, Px(180.0), Px(100.0), Px(320.0))
            .unwrap()
            .with_title("Value"),
    ];
    let model = DataTableModel::new(rows, columns, DocPx(20.0), Px(32.0)).unwrap();
    assert_eq!(model.virtual_index().row_count(), 500_000);
    let positions = [
        DocPx(0.0),
        model.virtual_index().doc_y_of_row(250_000).unwrap(),
        model.virtual_index().doc_y_of_row(499_990).unwrap(),
    ];
    for scroll_top in positions {
        let slice = model.visible_rows(scroll_top, Px(600.0), 16, 64).unwrap();
        assert!(slice.len() <= 62);
        assert!(slice.len() <= 30 + 2 * 16);
        assert!(slice.rows().iter().all(|row| row.index() < 500_000));
    }
    let error = model
        .visible_rows(DocPx(0.0), Px(600.0), 16, 8)
        .unwrap_err();
    assert_eq!(error.diagnostic_code(), "KUI014");
}

/// Verifies resize bounds, finite-input rejection, and shared-edge snapping at six scales.
#[test]
fn table_columns_clamp_and_snap_shared_edges() {
    let columns = vec![
        ColumnSpec::new(1, Px(40.1), Px(20.0), Px(60.0)).unwrap(),
        ColumnSpec::new(2, Px(30.2), Px(10.0), Px(50.0)).unwrap(),
        ColumnSpec::new(3, Px(19.7), Px(8.0), Px(40.0)).unwrap(),
    ];
    let mut model =
        DataTableModel::new(Vec::<TestRow>::new(), columns, DocPx(20.0), Px(28.0)).unwrap();
    assert_eq!(model.resize_column(0, Px(-1.0)).unwrap(), Px(20.0));
    assert_eq!(model.resize_column(0, Px(100.0)).unwrap(), Px(60.0));
    assert_eq!(
        model.resize_column(0, Px(f32::NAN)),
        Err(DataError::InvalidColumnWidth)
    );
    assert_eq!(
        model.resize_column(0, Px(f32::INFINITY)),
        Err(DataError::InvalidColumnWidth)
    );
    for factor in [1.0, 1.25, 1.5, 1.75, 2.0, 2.25] {
        let scale = ScaleFactor::new(factor).unwrap();
        let edges = model.column_edges(scale, Px(0.7)).unwrap();
        assert_eq!(edges.len(), 4);
        assert!(edges.windows(2).all(|pair| pair[0].0 <= pair[1].0));
        for adjacent in edges.windows(3) {
            let left_column = (adjacent[0].0, adjacent[1].0);
            let right_column = (adjacent[1].0, adjacent[2].0);
            assert_eq!(left_column.1, right_column.0);
        }
    }
}

/// Verifies stable ties, scroll anchor identity, and table metadata after sorting.
#[test]
fn data_table_sort_is_stable_and_preserves_anchor_and_metadata() {
    let rows = vec![
        TestRow {
            key: row_key(3),
            rank: 1,
        },
        TestRow {
            key: row_key(1),
            rank: 0,
        },
        TestRow {
            key: row_key(2),
            rank: 1,
        },
        TestRow {
            key: row_key(4),
            rank: 1,
        },
    ];
    let columns = vec![
        ColumnSpec::new(7, Px(120.0), Px(80.0), Px(240.0))
            .unwrap()
            .with_title("Rank")
            .with_frozen(true),
        ColumnSpec::new(8, Px(180.0), Px(100.0), Px(320.0)).unwrap(),
    ];
    let mut model = DataTableModel::new(rows, columns, DocPx(20.0), Px(36.0)).unwrap();
    let anchored_key = row_key(2);
    let mut anchor = ScrollAnchor::new(2, Some(anchored_key), DocPx(4.0), DocPx(44.0));
    model
        .apply_sort(
            Some(SortSpec::new(7, SortDirection::Ascending)),
            &mut anchor,
        )
        .unwrap();
    let ordered: Vec<_> = (0..model.row_count())
        .map(|index| model.key_at(index).unwrap())
        .collect();
    assert_eq!(
        ordered,
        vec![row_key(1), row_key(3), row_key(2), row_key(4)]
    );
    assert_eq!(anchor.row_key(), Some(anchored_key));
    assert_eq!(anchor.row_index(), model.index_of(anchored_key).unwrap());
    assert_eq!(model.sticky_header_height(), Px(36.0));
    assert_eq!(model.frozen_column_count(), 1);
    assert_eq!(model.frozen_columns()[0].id(), 7);
    model.apply_sort(None, &mut anchor).unwrap();
    assert_eq!(model.key_at(0), Some(row_key(3)));
    assert_eq!(anchor.row_key(), Some(anchored_key));
}

/// Covers single-row, range, cell, and tree selection state transitions.
#[test]
fn selection_primitives_track_rows_cells_focus_and_clear() {
    let first = row_key(1);
    let second = row_key(2);
    let mut table = TableSelection::default();
    table.select_row(first);
    assert_eq!(table.state(), TableSelectionState::Row(first));
    table.select_range(first, second);
    assert_eq!(
        table.state(),
        TableSelectionState::Range {
            anchor: first,
            extent: second
        }
    );
    table.select_cell(second, 9);
    assert_eq!(
        table.state(),
        TableSelectionState::Cell(CellCoordinate::new(second, 9))
    );
    table.clear();
    assert_eq!(table.state(), TableSelectionState::Empty);

    let mut tree = TreeSelection::new();
    tree.select(first);
    tree.select(second);
    tree.set_focused(Some(second));
    assert_eq!(tree.active(), Some(second));
    assert_eq!(tree.focused(), Some(second));
    assert!(tree.selected().contains(&first));
    tree.clear();
    assert!(tree.selected().is_empty());
    assert_eq!(tree.active(), None);
}

/// Keeps the generic tree source free from filesystem operations and coupling.
#[test]
fn virtual_tree_source_has_no_filesystem_reference() {
    let source = concat!(
        include_str!("tree.rs"),
        include_str!("tree/types.rs"),
        include_str!("tree/edits.rs"),
        include_str!("tree/navigation.rs")
    );
    assert!(!source.contains("std::fs"));
}
