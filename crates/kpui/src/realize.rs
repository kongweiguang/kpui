// @author kongweiguang

//! Anchor-outward row realization with measured viewport coverage and an O(W) slot table.

#[cfg(test)]
mod tests;

use core::fmt;
use kpui_layout::{RowSource, ScrollAnchor, VirtualIndex, VirtualIndexError};
use kpui_types::{DocPx, RowKey};

/// The lower bound used to compute an uncapped visible-row realization budget.
pub const MIN_ROW_HEIGHT_PX: f32 = 1.0;
/// Maximum supported nested virtual-list depth.
pub const MAX_VIRTUAL_NESTING: u8 = 2;

/// Supplies the actual row height after the scheduler realizes one source row.
pub trait RowMeasurer {
    /// Realizes and measures a row; `None` indicates a source failure before its declared boundary.
    fn realize_and_measure(&mut self, row_index: u64, row_key: Option<RowKey>) -> Option<f32>;
}

/// Bounded viewport realization request anchored to one logical row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RealizeRequest {
    anchor: ScrollAnchor,
    viewport_height: f32,
    overscan_rows: usize,
    nesting_depth: u8,
}

impl RealizeRequest {
    /// Creates a request with viewport height and explicit virtual nesting depth.
    pub const fn new(
        anchor: ScrollAnchor,
        viewport_height: f32,
        overscan_rows: usize,
        nesting_depth: u8,
    ) -> Self {
        Self {
            anchor,
            viewport_height,
            overscan_rows,
            nesting_depth,
        }
    }
}

/// One realized row and its viewport-local logical geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RealizedRow {
    row_index: u64,
    row_key: Option<RowKey>,
    viewport_y: f32,
    height: f32,
}

impl RealizedRow {
    /// Returns the source row index.
    pub const fn row_index(self) -> u64 {
        self.row_index
    }
    /// Returns the persistent key when one is available.
    pub const fn row_key(self) -> Option<RowKey> {
        self.row_key
    }
    /// Returns the row's viewport-local top coordinate.
    pub const fn viewport_y(self) -> f32 {
        self.viewport_y
    }
    /// Returns the positive measured row height.
    pub const fn height(self) -> f32 {
        self.height
    }
}

/// Realization counters used by the `KUI014` row-budget diagnostic.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RealizationStats {
    realized_rows: usize,
    measured_rows: usize,
    row_source_probes: usize,
    slot_capacity: usize,
}

impl RealizationStats {
    /// Returns the number of row slots emitted for the viewport.
    pub const fn realized_rows(self) -> usize {
        self.realized_rows
    }
    /// Returns the number of rows measured during this pass.
    pub const fn measured_rows(self) -> usize {
        self.measured_rows
    }
    /// Returns `key_at` and measurement source probes.
    pub const fn row_source_probes(self) -> usize {
        self.row_source_probes
    }
    /// Returns the O(W) preallocated row-slot capacity.
    pub const fn slot_capacity(self) -> usize {
        self.slot_capacity
    }
}

/// Completed row coverage, including explicit source-boundary termination.
#[derive(Clone, Debug, PartialEq)]
pub struct RealizationResult {
    rows: Vec<RealizedRow>,
    anchor: Option<ScrollAnchor>,
    stats: RealizationStats,
    coverage_complete: bool,
    source_boundary_reached: bool,
}

impl RealizationResult {
    /// Returns rows in ascending source order.
    pub fn rows(&self) -> &[RealizedRow] {
        &self.rows
    }
    /// Returns the updated anchor after height and prefix compensation.
    pub const fn anchor(&self) -> Option<ScrollAnchor> {
        self.anchor
    }
    /// Returns `KUI014` budget counters for this pass.
    pub const fn stats(&self) -> RealizationStats {
        self.stats
    }
    /// Reports complete viewport coverage or termination at a source boundary.
    pub const fn coverage_complete(&self) -> bool {
        self.coverage_complete
    }
    /// Reports that the top or bottom of the data source ended the pass.
    pub const fn source_boundary_reached(&self) -> bool {
        self.source_boundary_reached
    }
}

/// Invalid request, source failure, or measured-height failure during row realization.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum RealizeError {
    InvalidViewport,
    InvalidAnchor,
    VirtualNestingExceeded { depth: u8 },
    SourceProbeFailed { row_index: u64 },
    InvalidMeasuredHeight { row_index: u64 },
    IndexUpdate(VirtualIndexError),
    BudgetExceeded,
}

impl fmt::Display for RealizeError {
    /// Keeps realization failures actionable at the runtime scheduling boundary.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidViewport => write!(f, "viewport height must be finite and non-negative"),
            Self::InvalidAnchor => write!(f, "scroll anchor is outside the source row range"),
            Self::VirtualNestingExceeded { depth } => write!(
                f,
                "virtual nesting depth {depth} exceeds {MAX_VIRTUAL_NESTING}"
            ),
            Self::SourceProbeFailed { row_index } => {
                write!(f, "row source failed while realizing row {row_index}")
            }
            Self::InvalidMeasuredHeight { row_index } => {
                write!(f, "row {row_index} returned an invalid height")
            }
            Self::IndexUpdate(error) => write!(f, "virtual index update failed: {error}"),
            Self::BudgetExceeded => write!(f, "realization exceeded its O(W) row-slot budget"),
        }
    }
}

impl core::error::Error for RealizeError {}

/// Realizes and measures outward from the anchor until the viewport and overscan are covered.
pub fn realize_viewport(
    index: &mut VirtualIndex,
    source: &impl RowSource,
    measurer: &mut impl RowMeasurer,
    request: RealizeRequest,
) -> Result<RealizationResult, RealizeError> {
    validate_request(index, request)?;
    if index.row_count() == 0 || request.viewport_height == 0.0 {
        return Ok(empty_result());
    }
    let visible_bound = (request.viewport_height / MIN_ROW_HEIGHT_PX).ceil() as usize;
    let slot_capacity = visible_bound
        .saturating_add(request.overscan_rows.saturating_mul(2))
        .saturating_add(2);
    let mut anchor = request.anchor;
    let anchor_row = anchor.row_index();
    let anchor_y = -(anchor.offset_in_row().0 as f32);
    let reserve = slot_capacity.min(index.row_count() as usize);
    let mut rows = Vec::with_capacity(reserve);
    let first_pin = anchor_row.saturating_sub(visible_bound as u64 + request.overscan_rows as u64);
    let last_pin = anchor_row
        .saturating_add(visible_bound as u64 + request.overscan_rows as u64 + 1)
        .min(index.row_count());
    let _ = index.pin_visible_leaves(first_pin..last_pin);
    let mut counts = ProbeCounts::default();
    let anchor_row_result = realize_one(
        index,
        source,
        measurer,
        anchor_row,
        anchor_y,
        &mut anchor,
        &mut counts,
    )?;
    rows.push(anchor_row_result);
    let mut bottom = anchor_row_result.viewport_y + anchor_row_result.height;
    let mut trailing_overscan = 0usize;
    let mut cursor = anchor_row.saturating_add(1);
    while bottom < request.viewport_height || trailing_overscan < request.overscan_rows {
        if cursor >= index.row_count() {
            counts.boundary = true;
            break;
        }
        if bottom >= request.viewport_height {
            trailing_overscan += 1;
        }
        let row = realize_one(
            index,
            source,
            measurer,
            cursor,
            bottom,
            &mut anchor,
            &mut counts,
        )?;
        bottom += row.height;
        rows.push(row);
        cursor += 1;
        if rows.len() > slot_capacity {
            return Err(RealizeError::BudgetExceeded);
        }
    }
    realize_upward(
        index,
        source,
        measurer,
        UpwardPass {
            anchor_row,
            anchor_y,
            overscan_rows: request.overscan_rows,
            slot_capacity,
        },
        &mut anchor,
        &mut counts,
        &mut rows,
    )?;
    rows.sort_by_key(|row| row.row_index);
    finish_result(rows, counts, slot_capacity, request.viewport_height, anchor)
}

#[derive(Clone, Copy, Debug, Default)]
struct ProbeCounts {
    measured: usize,
    probes: usize,
    boundary: bool,
}

/// Validates viewport geometry, anchor range, and the nesting limit before allocating slots.
fn validate_request(index: &VirtualIndex, request: RealizeRequest) -> Result<(), RealizeError> {
    if !request.viewport_height.is_finite() || request.viewport_height < 0.0 {
        return Err(RealizeError::InvalidViewport);
    }
    if request.nesting_depth > MAX_VIRTUAL_NESTING {
        return Err(RealizeError::VirtualNestingExceeded {
            depth: request.nesting_depth,
        });
    }
    if request.anchor.row_index() >= index.row_count() && index.row_count() != 0 {
        return Err(RealizeError::InvalidAnchor);
    }
    if !request.anchor.offset_in_row().0.is_finite() || request.anchor.offset_in_row().0 < 0.0 {
        return Err(RealizeError::InvalidAnchor);
    }
    Ok(())
}

/// Realizes one row, clamps its measured height, and synchronizes the height index.
fn realize_one(
    index: &mut VirtualIndex,
    source: &impl RowSource,
    measurer: &mut impl RowMeasurer,
    row_index: u64,
    viewport_y: f32,
    anchor: &mut ScrollAnchor,
    counts: &mut ProbeCounts,
) -> Result<RealizedRow, RealizeError> {
    let row_key = source.key_at(row_index);
    counts.probes += 1;
    let measured = measurer
        .realize_and_measure(row_index, row_key)
        .ok_or(RealizeError::SourceProbeFailed { row_index })?;
    counts.probes += 1;
    if !measured.is_finite() || measured < 0.0 {
        return Err(RealizeError::InvalidMeasuredHeight { row_index });
    }
    let height = measured.max(MIN_ROW_HEIGHT_PX);
    index
        .set_measured_height_with_anchor(row_index, DocPx(f64::from(height)), anchor)
        .map_err(RealizeError::IndexUpdate)?;
    counts.measured += 1;
    Ok(RealizedRow {
        row_index,
        row_key,
        viewport_y,
        height,
    })
}

/// Row boundary and O(W) limits shared by one upward realization pass.
#[derive(Clone, Copy, Debug)]
struct UpwardPass {
    anchor_row: u64,
    anchor_y: f32,
    overscan_rows: usize,
    slot_capacity: usize,
}

/// Walks preceding rows until the viewport top and requested leading overscan are covered.
fn realize_upward(
    index: &mut VirtualIndex,
    source: &impl RowSource,
    measurer: &mut impl RowMeasurer,
    pass: UpwardPass,
    anchor: &mut ScrollAnchor,
    counts: &mut ProbeCounts,
    rows: &mut Vec<RealizedRow>,
) -> Result<(), RealizeError> {
    let UpwardPass {
        anchor_row,
        anchor_y,
        overscan_rows,
        slot_capacity,
    } = pass;
    let mut top = anchor_y;
    let mut cursor = anchor_row;
    let mut leading_overscan = 0usize;
    while top > 0.0 || leading_overscan < overscan_rows {
        if cursor == 0 {
            counts.boundary = true;
            break;
        }
        if top <= 0.0 {
            leading_overscan += 1;
        }
        cursor -= 1;
        let mut row = realize_one(index, source, measurer, cursor, top, anchor, counts)?;
        row.viewport_y = top - row.height;
        top = row.viewport_y;
        rows.push(row);
        if rows.len() > slot_capacity {
            return Err(RealizeError::BudgetExceeded);
        }
    }
    Ok(())
}

/// Sorts results and verifies the promised viewport coverage and O(W) counter limits.
fn finish_result(
    rows: Vec<RealizedRow>,
    counts: ProbeCounts,
    slot_capacity: usize,
    viewport_height: f32,
    anchor: ScrollAnchor,
) -> Result<RealizationResult, RealizeError> {
    let top = rows.first().map_or(0.0, |row| row.viewport_y);
    let bottom = rows.last().map_or(0.0, |row| row.viewport_y + row.height);
    let covered = (top <= 0.0 && bottom >= viewport_height) || counts.boundary;
    if rows.len() > slot_capacity
        || counts.measured > slot_capacity * 2
        || counts.probes > slot_capacity * 4 + 64
    {
        return Err(RealizeError::BudgetExceeded);
    }
    Ok(RealizationResult {
        anchor: Some(anchor),
        stats: RealizationStats {
            realized_rows: rows.len(),
            measured_rows: counts.measured,
            row_source_probes: counts.probes,
            slot_capacity,
        },
        rows,
        coverage_complete: covered,
        source_boundary_reached: counts.boundary,
    })
}

/// Creates the empty-list result without allocating a row table.
fn empty_result() -> RealizationResult {
    RealizationResult {
        rows: Vec::new(),
        anchor: None,
        stats: RealizationStats::default(),
        coverage_complete: true,
        source_boundary_reached: true,
    }
}
