// @author kongweiguang

//! Five-pass constrained layout, custom algorithms, incremental memo firewall, and virtualization foundation.

#![deny(unsafe_code)]

use core::mem::{align_of, size_of};

pub mod algorithm;
pub mod constraints;
pub mod engine;
pub mod memo;
pub mod scrollbar;
pub mod snapping;
pub mod solver;
pub mod virtual_list;
pub mod virtualization;

pub use algorithm::{
    ArrangeCtx, LayoutAlgorithm, LayoutAlgorithmRegistry, LayoutConformanceCase, MeasureCtx,
    run_layout_algorithm_conformance,
};
pub(crate) use constraints::valid_extent;
pub use constraints::{Constraints, LayoutError, MeasuredSize};
pub use engine::{
    ForestLayoutResult, LayoutAddress, LayoutEngine, LayoutForest, LayoutNode, LayoutResult,
    LayoutTree, MAX_MOUNT_FOREST_DEPTH, MountFrame,
};
pub use kpui_style::{DisplayMode, LayoutAlgoId, LayoutStyle, ScrollGutterPolicy, Sizing};
pub use memo::{
    LayoutBox, LayoutDeps, LayoutInput, LayoutMemo, LayoutMemoEntry, LayoutOutputs, LayoutWork,
    MemoDecision, WritingDirection,
};
pub use solver::{
    FlexItemSpec, FlexItemSpec64, FlexSolverScratch, LAYOUT_SOLVER_EPS_PX,
    solve_flex_water_filling, solve_flex_water_filling_f64,
    solve_flex_water_filling_f64_with_scratch,
};
pub use virtual_list::{ScrollAnchor, VirtualIndex, VirtualIndexError, VirtualIndexStats};
pub use virtualization::{BlockSummary, RowChange, RowSource};

/// Three-tier adaptive scroll strategy for retained viewport content.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ScrollStrategy {
    /// Uses only viewport translation and reuses all logical primitives.
    TransformOnly,
    /// Replays retained commands while clipping to the visible viewport.
    #[default]
    RetainedCommandReplay,
    /// Uses an offscreen raster tile cache for expensive vector content.
    RasterTiles,
}

const _: () = {
    assert!(size_of::<LayoutBox>() == 32);
    assert!(align_of::<LayoutBox>() == 4);
    assert!(size_of::<LayoutMemo>() == 16);
    assert!(align_of::<LayoutMemo>() == 8);
    assert!(size_of::<BlockSummary>() == 16);
};
