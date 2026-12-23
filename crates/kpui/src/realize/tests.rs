// @author kongweiguang

//! Viewport coverage, tall-viewport capacity, and virtual nesting regression tests.

use super::{MAX_VIRTUAL_NESTING, RealizeError, RealizeRequest, RowMeasurer, realize_viewport};
use kpui_layout::{RowSource, ScrollAnchor, VirtualIndex};
use kpui_types::{DocPx, Revision, RowKey};

#[derive(Clone, Copy, Debug)]
struct TestSource {
    row_count: u64,
    estimate: DocPx,
}

impl RowSource for TestSource {
    /// Returns the stable revision for this static test source.
    fn revision(&self) -> Revision {
        Revision(0)
    }

    /// Returns the number of available rows.
    fn row_count(&self) -> u64 {
        self.row_count
    }

    /// Does not assign persistent identities in viewport geometry tests.
    fn key_at(&self, _index: u64) -> Option<RowKey> {
        None
    }

    /// Does not reverse-map absent persistent identities.
    fn index_of(&self, _key: RowKey) -> Option<u64> {
        None
    }

    /// Returns the estimated height used to initialize the index.
    fn estimated_height(&self) -> DocPx {
        self.estimate
    }
}

#[derive(Clone, Copy, Debug)]
struct FixedMeasurer {
    height: f32,
}

impl RowMeasurer for FixedMeasurer {
    /// Returns one deterministic measured height for each requested source row.
    fn realize_and_measure(&mut self, _row_index: u64, _row_key: Option<RowKey>) -> Option<f32> {
        Some(self.height)
    }
}

/// Returns a realized result or fails with the structured realization error.
fn require_result<T>(result: Result<T, RealizeError>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("unexpected realization error: {error:?}"),
    }
}

/// Returns the first row's anchor at the top edge of the viewport.
fn top_anchor() -> ScrollAnchor {
    ScrollAnchor::new(0, None, DocPx(0.0), DocPx(0.0))
}

/// Measures underestimated actual rows until an over-estimated viewport has no visible gap.
#[test]
fn overestimated_row_height_still_covers_the_viewport_without_gaps() {
    let source = TestSource {
        row_count: 20,
        estimate: DocPx(100.0),
    };
    let mut index = VirtualIndex::new(source.row_count, source.estimate)
        .unwrap_or_else(|error| panic!("index construction failed: {error:?}"));
    let mut measurer = FixedMeasurer { height: 20.0 };
    let result = require_result(realize_viewport(
        &mut index,
        &source,
        &mut measurer,
        RealizeRequest::new(top_anchor(), 100.0, 0, 0),
    ));

    assert!(result.coverage_complete());
    assert!(!result.source_boundary_reached());
    assert_eq!(result.rows().first().map(|row| row.viewport_y()), Some(0.0));
    assert_eq!(
        result
            .rows()
            .last()
            .map(|row| row.viewport_y() + row.height()),
        Some(100.0)
    );
    for pair in result.rows().windows(2) {
        assert_eq!(
            pair[0].viewport_y() + pair[0].height(),
            pair[1].viewport_y()
        );
    }
}

/// Realizes all 135 visible rows in a 2,160-pixel viewport without a fixed 128-row cap.
#[test]
fn tall_4k_viewport_realizes_every_visible_row() {
    let source = TestSource {
        row_count: 500,
        estimate: DocPx(16.0),
    };
    let mut index = VirtualIndex::new(source.row_count, source.estimate)
        .unwrap_or_else(|error| panic!("index construction failed: {error:?}"));
    let mut measurer = FixedMeasurer { height: 16.0 };
    let result = require_result(realize_viewport(
        &mut index,
        &source,
        &mut measurer,
        RealizeRequest::new(top_anchor(), 2_160.0, 0, 0),
    ));

    assert!(result.coverage_complete());
    assert_eq!(result.stats().realized_rows(), 135);
    assert!(result.stats().realized_rows() >= 135);
    assert_eq!(
        result
            .rows()
            .last()
            .map(|row| row.viewport_y() + row.height()),
        Some(2_160.0)
    );
}

/// Rejects virtual nesting beyond the fixed two-level compositional limit.
#[test]
fn excessive_virtual_nesting_fails_before_realization() {
    let source = TestSource {
        row_count: 1,
        estimate: DocPx(16.0),
    };
    let mut index = VirtualIndex::new(source.row_count, source.estimate)
        .unwrap_or_else(|error| panic!("index construction failed: {error:?}"));
    let mut measurer = FixedMeasurer { height: 16.0 };
    let result = realize_viewport(
        &mut index,
        &source,
        &mut measurer,
        RealizeRequest::new(top_anchor(), 100.0, 0, MAX_VIRTUAL_NESTING + 1),
    );

    assert!(matches!(
        result,
        Err(RealizeError::VirtualNestingExceeded { depth }) if depth == MAX_VIRTUAL_NESTING + 1
    ));
}
