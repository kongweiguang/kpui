// @author kongweiguang

//! KPUI five-phase constraint layout contract, `LayoutDeps` geometry firewall, `LayoutAlgorithm` open extension trait, and `61 KiB` million-row virtualization summary foundation.

pub mod solver;
pub mod virtualization;

use core::fmt;
use kpui_text::{ParagraphLayout, ParagraphRequest, TextBackend, TextError};
use kpui_types::{Point, Px, Rect, ScaleFactor, Size};
use std::sync::Arc;

pub use kpui_style::{DisplayMode, LayoutAlgoId, LayoutStyle, ScrollGutterPolicy, Sizing};
pub use solver::{FlexItemSpec, solve_flex_water_filling};
pub use virtualization::{BlockSummary, RowChange, RowSource};

/// Three-tier adaptive scroll strategy (text lists default to zero-tile-VRAM `RetainedCommandReplay`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ScrollStrategy {
    /// Pure viewport translation transform (zero primitive re-recording).
    TransformOnly,
    /// Clipped replay of retained command streams (default; zero extra offscreen texture VRAM).
    #[default]
    RetainedCommandReplay,
    /// Offscreen raster tile cache auto-promoted for heavy vector canvases.
    RasterTiles,
}

/// Per-node geometry dependency firewall mask (2 bytes).
///
/// Design constraint: records which child geometry quantities a parent actually reads during
/// layout solving; after a local child relayout, upward dirty propagation stops in place as long
/// as every subscribed external geometry channel remains unchanged.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct LayoutDeps(pub u16);

impl LayoutDeps {
    pub const NONE: Self = Self(0);
    pub const CHILD_WIDTH: Self = Self(1 << 0);
    pub const CHILD_HEIGHT: Self = Self(1 << 1);
    pub const CHILD_BASELINE: Self = Self(1 << 2);
    pub const CHILD_INTRINSIC_MIN: Self = Self(1 << 3);
    pub const PARENT_AVAIL_WIDTH: Self = Self(1 << 4);
    pub const PARENT_AVAIL_HEIGHT: Self = Self(1 << 5);
    pub const FONT_METRICS: Self = Self(1 << 6);
    pub const SCROLL_EXTENT: Self = Self(1 << 7);
    pub const CHILD_INTRINSIC_MAX: Self = Self(1 << 8);
    pub const SCALE_FACTOR: Self = Self(1 << 9);
    pub const SCROLLBAR_VISIBILITY: Self = Self(1 << 10);
    pub const CUSTOM_ALGO: Self = Self(1 << 11);

    /// Returns `true` if the mask contains the given dependency flag.
    #[inline]
    #[must_use]
    pub const fn contains(self, flag: Self) -> bool {
        (self.0 & flag.0) == flag.0
    }

    /// Returns the union of two dependency masks.
    #[inline]
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// Persistent per-node layout result record (strictly 32 bytes, half-cache-line aligned).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LayoutBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub baseline: f32,
    pub clip: u32,
    pub transform: u32,
    pub dependencies: LayoutDeps,
    pub flags: u16,
}

/// Per-node constraint measurement fingerprint and parent-observed channel memo (strictly 16 bytes; 1:1 with spec `02` §3.1).
///
/// Design rationale: pairing an integer 64-bit input fingerprint, a 32-bit output fingerprint, and
/// a 16-bit `parent_observed` firewall mask avoids `f32` `NaN`/`-0.0` comparison ambiguity. After a
/// dirty descendant recomputes, upward dirty propagation terminates in place whenever all output
/// channels covered by `parent_observed` stay unchanged.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayoutMemo {
    pub input_fingerprint: u64,
    pub output_fingerprint: u32,
    pub parent_observed: LayoutDeps,
    pub flags: u16,
}

/// Layout solving and virtualization index error type (corresponds to `KUI002`, `KUI011`, and `KUI023`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutError {
    /// Input constraints or measured output contain `NaN`, `Inf`, negative sizes, or `min > max`.
    InvalidConstraints,
    /// Virtual list estimated row height is non-finite or `< 0.0`.
    InvalidEstimatedHeight,
    /// Child index exceeds the container's current child count.
    ChildOutOfBounds(usize),
    /// Text shaping/measurement callback returned an error.
    TextFailure(TextError),
    /// Layout constraints contain a cycle or failed to converge within bounded steps (`KUI011`).
    ConvergenceFailure,
}

impl fmt::Display for LayoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConstraints => {
                write!(f, "layout constraints or measured size are invalid")
            }
            Self::InvalidEstimatedHeight => {
                write!(f, "estimated virtual row height must be finite and >= 0.0")
            }
            Self::ChildOutOfBounds(idx) => write!(f, "child index {idx} out of bounds"),
            Self::TextFailure(err) => write!(f, "text measurement failed: {err}"),
            Self::ConvergenceFailure => write!(f, "layout solver failed to converge"),
        }
    }
}

impl core::error::Error for LayoutError {}

/// Two-dimensional lower/upper bound constraints passed to `LayoutAlgorithm::measure`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Constraints {
    min: Size<Px>,
    max: Size<Px>,
}

impl Constraints {
    /// Constructs and validates bounds (`0 <= min <= max`; `max` may be `f32::INFINITY` for unbounded measurement).
    pub fn new(min: Size<Px>, max: Size<Px>) -> Result<Self, LayoutError> {
        let valid_min = min.width.0.is_finite()
            && min.height.0.is_finite()
            && min.width.0 >= 0.0
            && min.height.0 >= 0.0;
        let valid_max = !max.width.0.is_nan()
            && !max.height.0.is_nan()
            && max.width.0 >= min.width.0
            && max.height.0 >= min.height.0;
        if !valid_min || !valid_max {
            return Err(LayoutError::InvalidConstraints);
        }
        Ok(Self { min, max })
    }

    /// Constructs tight fixed-size constraints (`min == max`).
    pub fn tight(size: Size<Px>) -> Result<Self, LayoutError> {
        if !size.width.0.is_finite()
            || !size.height.0.is_finite()
            || size.width.0 < 0.0
            || size.height.0 < 0.0
        {
            return Err(LayoutError::InvalidConstraints);
        }
        Ok(Self {
            min: size,
            max: size,
        })
    }

    /// Returns the minimum size bound.
    #[must_use]
    pub const fn min(&self) -> Size<Px> {
        self.min
    }

    /// Returns the maximum size bound.
    #[must_use]
    pub const fn max(&self) -> Size<Px> {
        self.max
    }
}

/// Measured node size and optional first-line baseline (private fields guarantee finite, non-negative output).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeasuredSize {
    size: Size<Px>,
    first_baseline: Option<Px>,
}

impl MeasuredSize {
    /// Constructs a finiteness-validated measurement result.
    pub fn new(size: Size<Px>, first_baseline: Option<Px>) -> Result<Self, LayoutError> {
        if !size.width.0.is_finite()
            || !size.height.0.is_finite()
            || size.width.0 < 0.0
            || size.height.0 < 0.0
        {
            return Err(LayoutError::InvalidConstraints);
        }
        if let Some(b) = first_baseline
            && !b.0.is_finite()
        {
            return Err(LayoutError::InvalidConstraints);
        }
        Ok(Self {
            size,
            first_baseline,
        })
    }

    /// Returns the measured width and height.
    #[must_use]
    pub const fn size(&self) -> Size<Px> {
        self.size
    }

    /// Returns the optional first-line alignment baseline.
    #[must_use]
    pub const fn first_baseline(&self) -> Option<Px> {
        self.first_baseline
    }
}

/// Open layout measurement context (Pattern 1: no public fields; bounds-checked and tracks `LayoutDeps` automatically).
#[derive(Debug)]
pub struct MeasureCtx<'a> {
    child_intrinsic_sizes: &'a [Size<Px>],
    scale_factor: ScaleFactor,
    recorded_deps: LayoutDeps,
}

impl<'a> MeasureCtx<'a> {
    /// Constructs a measurement context for the current parent container.
    #[must_use]
    pub const fn new(child_intrinsic_sizes: &'a [Size<Px>], scale_factor: ScaleFactor) -> Self {
        Self {
            child_intrinsic_sizes,
            scale_factor,
            recorded_deps: LayoutDeps::CUSTOM_ALGO,
        }
    }

    /// Number of direct children.
    #[inline]
    #[must_use]
    pub const fn child_count(&self) -> usize {
        self.child_intrinsic_sizes.len()
    }

    /// Current window physical scale factor (automatically records `LayoutDeps::SCALE_FACTOR` on read).
    #[must_use]
    pub fn scale_factor(&mut self) -> ScaleFactor {
        self.recorded_deps = self.recorded_deps.union(LayoutDeps::SCALE_FACTOR);
        self.scale_factor
    }

    /// Returns the automatically collected geometry dependency mask.
    #[inline]
    #[must_use]
    pub const fn recorded_deps(&self) -> LayoutDeps {
        self.recorded_deps
    }

    /// Measures child `child` under `constraints` and automatically records width/height geometry dependencies.
    pub fn measure_child(
        &mut self,
        child: usize,
        constraints: Constraints,
    ) -> Result<MeasuredSize, LayoutError> {
        let Some(&intrinsic) = self.child_intrinsic_sizes.get(child) else {
            return Err(LayoutError::ChildOutOfBounds(child));
        };
        self.recorded_deps = self
            .recorded_deps
            .union(LayoutDeps::CHILD_WIDTH)
            .union(LayoutDeps::CHILD_HEIGHT);
        let w = intrinsic
            .width
            .0
            .clamp(constraints.min().width.0, constraints.max().width.0);
        let h = intrinsic
            .height
            .0
            .clamp(constraints.min().height.0, constraints.max().height.0);
        MeasuredSize::new(Size::new(Px(w), Px(h)), None)
    }

    /// Measures a text paragraph via `TextBackend` and records `LayoutDeps::FONT_METRICS`.
    pub fn measure_text(
        &mut self,
        backend: &dyn TextBackend,
        request: &ParagraphRequest,
    ) -> Result<Arc<ParagraphLayout>, LayoutError> {
        self.recorded_deps = self.recorded_deps.union(LayoutDeps::FONT_METRICS);
        backend
            .layout_paragraph(request)
            .map_err(LayoutError::TextFailure)
    }
}

/// Open layout arrangement context (private fields prevent arbitrary reverse UI emission during arrange).
#[derive(Debug)]
pub struct ArrangeCtx {
    scale_factor: ScaleFactor,
    placements: Vec<Option<Rect<Px>>>,
}

impl ArrangeCtx {
    /// Constructs an arrangement context for a parent container with `child_count` direct children.
    #[must_use]
    pub fn new(child_count: usize, scale_factor: ScaleFactor) -> Self {
        Self {
            scale_factor,
            placements: vec![None; child_count],
        }
    }

    /// Number of direct children.
    #[inline]
    #[must_use]
    pub fn child_count(&self) -> usize {
        self.placements.len()
    }

    /// Current physical scale factor.
    #[inline]
    #[must_use]
    pub const fn scale_factor(&self) -> ScaleFactor {
        self.scale_factor
    }

    /// Assigns the parent-local rectangle for child `child` (rejects `NaN`, `Inf`, and overflowing bounds).
    pub fn place_child(&mut self, child: usize, rect: Rect<Px>) -> Result<(), LayoutError> {
        if !rect.is_valid_finite() {
            return Err(LayoutError::InvalidConstraints);
        }
        let slot = self
            .placements
            .get_mut(child)
            .ok_or(LayoutError::ChildOutOfBounds(child))?;
        *slot = Some(rect);
        Ok(())
    }

    /// Assigns the parent-local rectangle for child `child` from `(origin, size)`.
    pub fn place_child_at(
        &mut self,
        child: usize,
        origin: Point<Px>,
        size: Size<Px>,
    ) -> Result<(), LayoutError> {
        self.place_child(child, Rect { origin, size })
    }

    /// Returns the slice of assigned child-local rectangles.
    #[inline]
    #[must_use]
    pub fn placements(&self) -> &[Option<Rect<Px>>] {
        &self.placements
    }
}

/// One of the eight open extension points: custom 2D constraint layout solver (e.g., CSS Grid, masonry, node graph).
///
/// Behavioral contract (Liskov substitution invariant): `measure` must be pure and idempotent,
/// returning a size within `constraints`; `arrange` only computes child-local coordinates and
/// must not hold global mutable state.
pub trait LayoutAlgorithm: fmt::Debug + Send + Sync + 'static {
    /// Measures the container's desired size under the parent constraints.
    fn measure(
        &self,
        cx: &mut MeasureCtx<'_>,
        constraints: Constraints,
    ) -> Result<MeasuredSize, LayoutError>;

    /// Places all direct children within the parent-assigned `assigned` size.
    fn arrange(&self, cx: &mut ArrangeCtx, assigned: Size<Px>) -> Result<(), LayoutError>;
}

const _: () = {
    assert!(size_of::<LayoutBox>() == 32);
    assert!(size_of::<LayoutMemo>() == 16);
    assert!(size_of::<BlockSummary>() == 16);
};
