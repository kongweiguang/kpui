// @author kongweiguang
#![deny(unsafe_code)]

//! Million-row splice and bounded measured-height eviction budget scenario.

use super::{ScenarioError, ScenarioReport, internal_error, verify_budget};
use kpui_layout::{RowChange, RowSource, VirtualIndex, VirtualIndexStats};
use kpui_types::{DocPx, Revision, RowKey};

const INITIAL_ROWS: u64 = 1_000_000;
const FINAL_ROWS: u64 = 1_000_006;
const EVICTION_LEAVES: usize = 241;
const MAX_HALF_FULL_SUMMARY_BYTES: usize = 139_264;
const MAX_HALF_FULL_TREE_BYTES: usize = 270_336;
const MAX_OVERRIDE_POOL_BYTES: usize = 262_144;

#[derive(Clone, Copy, Debug)]
struct ScenarioSource {
    revision: Revision,
    rows: u64,
}

impl RowSource for ScenarioSource {
    /// Returns the revision paired with this scenario's final row count.
    fn revision(&self) -> Revision {
        self.revision
    }

    /// Returns the final count after the deterministic splice batch.
    fn row_count(&self) -> u64 {
        self.rows
    }

    /// Leaves row identities absent because this scenario validates positional edits.
    fn key_at(&self, _index: u64) -> Option<RowKey> {
        None
    }

    /// Leaves reverse identity lookup absent in this positional fixture.
    fn index_of(&self, _key: RowKey) -> Option<u64> {
        None
    }

    /// Returns the fixed baseline estimate used throughout the workload.
    fn estimated_height(&self) -> DocPx {
        DocPx(24.0)
    }
}

/// Builds a million-row tree, applies deterministic splices, then forces one-page LRU eviction.
pub(crate) fn run() -> Result<ScenarioReport, ScenarioError> {
    let mut index = VirtualIndex::new(INITIAL_ROWS, DocPx(24.0)).map_err(|error| {
        internal_error(format!("virtual_1m_splice construction failed: {error}"))
    })?;
    let initial = index.stats();
    verify_initial_stats(initial)?;
    apply_splice_batch(&mut index)?;
    let measured_starts = measure_eviction_window(&mut index)?;
    let final_stats = index.stats();
    verify_final_stats(final_stats, &index, &measured_starts)?;

    let committed_heap_bytes = final_stats
        .allocated_heap_bytes()
        .saturating_add(final_stats.override_cache_bytes());
    Ok(ScenarioReport {
        name: "virtual_1m_splice".to_owned(),
        iterations: 6 + EVICTION_LEAVES,
        warmup_frames: 0,
        sample_count: 0,
        alloc_count: 0,
        steady_alloc_bytes: 0,
        committed_heap_bytes: committed_heap_bytes as u64,
        peak_staging_bytes: 0,
        committed_pool_bytes: None,
        text_heap_bytes: None,
        peak_live_bytes: None,
        measurement_notes: None,
        percentiles_us: None,
        measurement_boundary: format!(
            "1,000,000-row VirtualIndex; initial leaf summaries={} B, occupied summaries={} B, tree heap={} B; after six splices leaf summaries={} B, occupied summaries={} B, tree heap={} B; 241 measured leaves leave {} active pages in a {} B override pool; half-full caps are {} B summaries and {} B tree heap",
            initial.leaf_summary_bytes(),
            initial.occupied_summary_bytes(),
            initial.allocated_heap_bytes(),
            final_stats.leaf_summary_bytes(),
            final_stats.occupied_summary_bytes(),
            final_stats.allocated_heap_bytes(),
            final_stats.override_page_count(),
            final_stats.override_cache_bytes(),
            MAX_HALF_FULL_SUMMARY_BYTES,
            MAX_HALF_FULL_TREE_BYTES,
        ),
    })
}

/// Checks exact initial shape and byte counts before any edits are applied.
fn verify_initial_stats(stats: VirtualIndexStats) -> Result<(), ScenarioError> {
    for (label, actual, expected) in [
        ("initial leaf summaries", stats.leaf_summary_bytes(), 62_512),
        (
            "initial occupied summaries",
            stats.occupied_summary_bytes(),
            64_544,
        ),
        ("initial tree heap", stats.allocated_heap_bytes(), 66_568),
        ("override pool", stats.override_cache_bytes(), 257_280),
    ] {
        if actual != expected {
            return Err(internal_error(format!(
                "virtual_1m_splice [{label}]: expected {expected}B, measured {actual}B"
            )));
        }
    }
    Ok(())
}

/// Applies head, middle, and tail insertion/removal edits plus a post-removal move.
fn apply_splice_batch(index: &mut VirtualIndex) -> Result<(), ScenarioError> {
    let changes = [
        RowChange::Insert { at: 0, count: 4 },
        RowChange::Insert {
            at: 500_002,
            count: 3,
        },
        RowChange::Insert {
            at: 1_000_007,
            count: 2,
        },
        RowChange::Remove { at: 0, count: 1 },
        RowChange::Remove {
            at: 499_999,
            count: 2,
        },
        RowChange::Move {
            from: 100_000,
            to: 800_000,
            count: 4,
        },
    ];
    let source = ScenarioSource {
        revision: Revision(1),
        rows: FINAL_ROWS,
    };
    index
        .apply_changes(Revision(0), Revision(1), &changes, &source)
        .map_err(|error| internal_error(format!("virtual_1m_splice edit batch failed: {error}")))
}

/// Measures the first 241 leaves so the fixed 240-page LRU must evict its oldest owner.
fn measure_eviction_window(index: &mut VirtualIndex) -> Result<Vec<u64>, ScenarioError> {
    let mut starts = Vec::with_capacity(EVICTION_LEAVES);
    let mut row_start = 0u64;
    for count in index.block_row_counts() {
        if starts.len() == EVICTION_LEAVES {
            break;
        }
        starts.push(row_start);
        row_start += u64::from(count);
    }
    if starts.len() != EVICTION_LEAVES {
        return Err(internal_error(format!(
            "virtual_1m_splice found only {} leaves for forced eviction",
            starts.len()
        )));
    }
    for row in starts.iter().copied() {
        index
            .set_measured_height(row, DocPx(25.0))
            .map_err(|error| {
                internal_error(format!("virtual_1m_splice measurement failed: {error}"))
            })?;
    }
    Ok(starts)
}

/// Verifies the post-edit structure, LRU capacity, and dynamic half-full memory ceilings.
fn verify_final_stats(
    stats: VirtualIndexStats,
    index: &VirtualIndex,
    measured_starts: &[u64],
) -> Result<(), ScenarioError> {
    if index.row_count() != FINAL_ROWS || stats.override_page_count() != 240 {
        return Err(internal_error(format!(
            "virtual_1m_splice state mismatch: rows={}, active override pages={}",
            index.row_count(),
            stats.override_page_count()
        )));
    }
    verify_budget(
        "virtual_1m_dynamic_occupied_summaries",
        stats.occupied_summary_bytes(),
        MAX_HALF_FULL_SUMMARY_BYTES,
    )?;
    verify_budget(
        "virtual_1m_dynamic_tree_heap",
        stats.allocated_heap_bytes(),
        MAX_HALF_FULL_TREE_BYTES,
    )?;
    verify_budget(
        "virtual_1m_override_pool",
        stats.override_cache_bytes(),
        MAX_OVERRIDE_POOL_BYTES,
    )?;
    if index.row_height(measured_starts[0]) != Some(DocPx(24.0))
        || index.row_height(measured_starts[EVICTION_LEAVES - 1]) != Some(DocPx(25.0))
        || index.total_height() != DocPx(FINAL_ROWS as f64 * 24.0 + 240.0)
    {
        return Err(internal_error(
            "virtual_1m_splice prefix totals or eviction owners drifted",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms exact initial bytes, splice results, eviction capacity, and report accounting.
    #[test]
    fn million_row_splice_report_contains_exact_memory_metrics() {
        let report = match run() {
            Ok(report) => report,
            Err(error) => panic!("scenario failed: {}", error.message),
        };
        assert_eq!(report.name, "virtual_1m_splice");
        assert_eq!(report.committed_heap_bytes, 323_848);
        assert_eq!(report.peak_staging_bytes, 0);
        assert_eq!(report.iterations, 247);
        assert!(
            report
                .measurement_boundary
                .contains("leaf summaries=62512 B")
        );
        assert!(
            report
                .measurement_boundary
                .contains("occupied summaries=64544 B")
        );
        assert!(report.measurement_boundary.contains("tree heap=66568 B"));
        assert!(
            report
                .measurement_boundary
                .contains("241 measured leaves leave 240 active pages")
        );
        assert!(
            report
                .measurement_boundary
                .contains("in a 257280 B override pool")
        );
        assert!(
            report
                .measurement_boundary
                .contains("half-full caps are 139264 B summaries and 270336 B tree heap")
        );
    }
}
