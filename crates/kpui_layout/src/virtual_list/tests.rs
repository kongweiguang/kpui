// @author kongweiguang

//! Structural, edit-parity, precision, and cache-eviction tests for virtual lists.

use super::{ScrollAnchor, VirtualIndex};
use crate::virtual_list::storage::SlabPool;
use crate::{BlockSummary, RowChange, RowSource};
use kpui_types::{DocPx, Revision, RowKey};
use std::mem::size_of;

const ESTIMATE: f64 = 24.0;

#[derive(Clone, Copy, Debug)]
struct TestSource {
    revision: Revision,
    row_count: u64,
    estimate: DocPx,
}

impl TestSource {
    /// Creates a source snapshot used by revision-checked splice tests.
    fn new(row_count: u64, revision: Revision) -> Self {
        Self {
            revision,
            row_count,
            estimate: DocPx(ESTIMATE),
        }
    }
}

impl RowSource for TestSource {
    /// Returns the current test snapshot revision.
    fn revision(&self) -> Revision {
        self.revision
    }

    /// Returns the number of rows in the current source snapshot.
    fn row_count(&self) -> u64 {
        self.row_count
    }

    /// Leaves persistent identities absent because parity is positional.
    fn key_at(&self, _index: u64) -> Option<RowKey> {
        None
    }

    /// Leaves reverse identity lookup absent in this positional fixture.
    fn index_of(&self, _key: RowKey) -> Option<u64> {
        None
    }

    /// Returns the fixture's unmeasured row height.
    fn estimated_height(&self) -> DocPx {
        self.estimate
    }
}

/// Returns a value or fails the current invariant test with the supplied message.
fn require_some<T>(value: Option<T>, message: &str) -> T {
    match value {
        Some(value) => value,
        None => panic!("{message}"),
    }
}

/// Returns a successful operation result or reports its structured error.
fn require_ok<T, E: core::fmt::Debug>(value: Result<T, E>) -> T {
    match value {
        Ok(value) => value,
        Err(error) => panic!("unexpected error: {error:?}"),
    }
}

/// Locks the 257-row rebalance and exact one-million-row tree allocation contract.
#[test]
fn initial_shapes_and_million_row_bytes_are_exact() {
    let blocks = require_ok(BlockSummary::initial_for_rows(257, ESTIMATE));
    assert_eq!(
        blocks
            .iter()
            .map(|block| block.row_count)
            .collect::<Vec<_>>(),
        vec![129, 128]
    );
    assert_eq!(blocks.len() * size_of::<BlockSummary>(), 32);

    let index = require_ok(VirtualIndex::new(1_000_000, DocPx(ESTIMATE)));
    let stats = index.stats();
    assert_eq!(stats.block_count(), 3_907);
    assert_eq!(stats.leaf_summary_bytes(), 62_512);
    assert_eq!(stats.occupied_summary_bytes(), 64_544);
    assert_eq!(stats.allocated_heap_bytes(), 66_568);
}

/// Exercises both 4,128-byte slab and 64-chunk directory boundaries while compacting the tail.
#[test]
fn slab_pool_crosses_directory_boundary_and_compacts_back() {
    let mut pool = SlabPool::default();
    for _ in 0..520 {
        assert!(pool.alloc_node().is_some());
    }
    assert_eq!(pool.chunk_count(), 65);
    assert_eq!(pool.dir_page_count(), 2);
    assert_eq!(pool.allocated_bytes(), 269_360);
    assert!(pool.allocated_bytes() <= 270_336);

    for _ in 0..8 {
        let last = (pool.len() - 1) as u32;
        assert!(pool.set_root(last, false));
        assert!(pool.swap_compact(0));
        assert_eq!(pool.root(), Some((0, false)));
    }
    assert_eq!(pool.len(), 512);
    assert_eq!(pool.chunk_count(), 64);
    assert_eq!(pool.dir_page_count(), 1);
}

/// Keeps measured and estimated heights plus sampled prefixes equal to a naive row vector.
#[test]
fn randomized_insert_remove_and_post_removal_move_match_reference() {
    let mut index = require_ok(VirtualIndex::new(100_000, DocPx(ESTIMATE)));
    assert!(index.stats().slab_chunk_count() > 1);
    let mut reference = vec![ESTIMATE; 100_000];
    let mut row_start = 0usize;
    let mut measured_leaves = 0usize;
    for count in index.block_row_counts() {
        if row_start.is_multiple_of(5) && measured_leaves < 64 {
            let height = f64::from(30 + measured_leaves as u32 % 11);
            require_ok(index.set_measured_height(row_start as u64, DocPx(height)));
            reference[row_start] = height;
            measured_leaves += 1;
        }
        row_start += usize::from(count);
    }
    assert_eq!(measured_leaves, 64);

    let mut changes = Vec::new();
    let mut seed = 0xD1CE_BA5E_2400_0017;
    for step in 0..ninety() {
        apply_random_change(&mut reference, &mut changes, &mut seed, step);
    }
    let mut source = TestSource::new(reference.len() as u64, Revision(1));
    source.estimate = DocPx(ESTIMATE);
    require_ok(index.apply_changes(Revision(0), Revision(1), &changes, &source));
    assert_reference_parity(&index, &reference);
}

/// Keeps anchor screen position and all prefix totals stable through forced LRU eviction.
#[test]
fn forced_lru_eviction_preserves_prefixes_and_scroll_anchor() {
    let mut index = require_ok(VirtualIndex::new(1_000_000, DocPx(ESTIMATE)));
    let block_counts = index.block_row_counts();
    let mut measured_starts = Vec::with_capacity(241);
    let mut row_start = 0u64;
    for count in block_counts.iter().copied().take(241) {
        measured_starts.push(row_start);
        row_start += u64::from(count);
    }
    assert_eq!(measured_starts.len(), 241);

    let anchor_row = 800_000;
    let anchor_top = require_some(index.doc_y_of_row(anchor_row), "anchor row must exist");
    let mut anchor = ScrollAnchor::new(anchor_row, None, DocPx(0.0), anchor_top);
    for row in measured_starts.iter().copied() {
        require_ok(index.set_measured_height_with_anchor(row, DocPx(25.0), &mut anchor));
    }

    assert_eq!(index.stats().override_page_count(), 240);
    assert_eq!(index.row_height(measured_starts[0]), Some(DocPx(ESTIMATE)));
    assert_eq!(index.row_height(measured_starts[240]), Some(DocPx(25.0)));
    assert_eq!(index.total_height().0, 24_000_240.0);
    let prefix_end = require_some(index.doc_y_of_row(row_start), "prefix boundary must exist");
    assert_eq!(prefix_end.0, row_start as f64 * ESTIMATE + 240.0);
    let anchor_y = require_some(
        index.doc_y_of_row(anchor_row),
        "anchor row must remain indexed",
    );
    assert_eq!(anchor_y.0 - anchor.viewport_scroll_top().0, 0.0);
    assert_eq!(anchor.viewport_scroll_top().0 - anchor_top.0, 240.0);
}

/// Preserves sub-pixel row offsets near the 28,000,000-pixel document boundary.
#[test]
fn deep_scroll_offset_keeps_local_precision() {
    let index = require_ok(VirtualIndex::new(1_000_000, DocPx(28.0)));
    let offset = 27_999_999.875;
    let (row, local) = require_some(index.row_at_offset(DocPx(offset)), "deep offset must map");
    assert_eq!(row, 999_999);
    assert!((local.0 - 27.875).abs() < 1e-4);
}

/// Rejects revision gaps and invalid post-removal move coordinates with KUI023.
#[test]
fn invalid_revision_and_move_coordinates_return_kui023() {
    let mut index = require_ok(VirtualIndex::new(32, DocPx(ESTIMATE)));
    let mut source = TestSource::new(32, Revision(2));
    let revision_error = index
        .apply_changes(Revision(0), Revision(2), &[], &source)
        .err();
    let revision_error = require_some(revision_error, "non-contiguous revision must fail");
    assert_eq!(revision_error.diagnostic_code(), "KUI023");
    assert_eq!(index.synced_revision(), Revision(0));

    source.revision = Revision(1);
    let move_error = index
        .apply_changes(
            Revision(0),
            Revision(1),
            &[RowChange::Move {
                from: 31,
                to: 31,
                count: 2,
            }],
            &source,
        )
        .err();
    let move_error = require_some(move_error, "out-of-bounds move must fail");
    assert_eq!(move_error.diagnostic_code(), "KUI023");
    assert_eq!(index.row_count(), 32);
    assert_eq!(index.synced_revision(), Revision(0));
}

/// Applies a deterministic sequence of random positions and rotating edit kinds.
fn apply_random_change(
    rows: &mut Vec<f64>,
    changes: &mut Vec<RowChange>,
    seed: &mut u64,
    step: usize,
) {
    match step % 3 {
        0 => {
            let at = choose_index(seed, rows.len());
            let count = 1 + choose_index(seed, 3);
            rows.splice(at..at, vec![ESTIMATE; count]);
            changes.push(RowChange::Insert {
                at: at as u64,
                count: count as u64,
            });
        }
        1 => {
            let at = choose_index(seed, rows.len() - 1);
            let count = 1 + choose_index(seed, 3.min(rows.len() - at - 1));
            rows.drain(at..at + count);
            changes.push(RowChange::Remove {
                at: at as u64,
                count: count as u64,
            });
        }
        _ => {
            let from = choose_index(seed, rows.len() - 1);
            let count = 1 + choose_index(seed, 3.min(rows.len() - from - 1));
            let to = choose_index(seed, rows.len() - count);
            let moved: Vec<_> = rows.drain(from..from + count).collect();
            rows.splice(to..to, moved);
            changes.push(RowChange::Move {
                from: from as u64,
                to: to as u64,
                count: count as u64,
            });
        }
    }
}

/// Advances a fixed linear-congruential generator and chooses within an inclusive bound.
fn choose_index(seed: &mut u64, inclusive_max: usize) -> usize {
    *seed = seed
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    ((*seed >> 32) as usize) % (inclusive_max + 1)
}

/// Verifies every row height and sampled prefix against the naive reference vector.
fn assert_reference_parity(index: &VirtualIndex, reference: &[f64]) {
    assert_eq!(index.row_count(), reference.len() as u64);
    let mut prefix = 0.0;
    for (row, expected) in reference.iter().copied().enumerate() {
        let actual = require_some(index.row_height(row as u64), "reference row must exist");
        assert_eq!(actual.0, expected, "height mismatch at row {row}");
        if row % 257 == 0 {
            let actual_prefix =
                require_some(index.doc_y_of_row(row as u64), "prefix row must exist");
            assert!(
                (actual_prefix.0 - prefix).abs() < 1e-4,
                "prefix mismatch at row {row}"
            );
        }
        prefix += expected;
    }
    let actual_end = require_some(
        index.doc_y_of_row(reference.len() as u64),
        "terminal prefix must exist",
    );
    assert!((actual_end.0 - prefix).abs() < 1e-4);
}

/// Fixes a bounded operation count without keeping an unexplained literal in the test loop.
const fn ninety() -> usize {
    90
}
