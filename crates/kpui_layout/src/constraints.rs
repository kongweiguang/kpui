// @author kongweiguang

//! Validated constraints, measured outputs, and structured layout failures.

use core::fmt;
use kpui_text::TextError;
use kpui_types::{MAX_LAYOUT_EXTENT_PX, Px, ScopeId, Size};

/// Layout failures with distinct KUI002 input and KUI011 convergence causes.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutError {
    /// A numeric input is non-finite, negative, over the shared extent domain, or inconsistent.
    ConstraintViolation,
    /// Legacy validation classification retained for callers of older constructors.
    InvalidConstraints,
    /// Virtual row estimate is non-finite or negative.
    InvalidEstimatedHeight,
    /// Child index exceeds the current direct-child count.
    ChildOutOfBounds(usize),
    /// Text shaping or measurement failed.
    TextFailure(TextError),
    /// A custom algorithm identifier is already registered.
    DuplicateLayoutAlgorithm(u16),
    /// Custom measurement re-entered an ancestor and formed a cycle (KUI011).
    CyclicMeasureDependency,
    /// Custom scrollbar visibility did not settle within the two-round bound (KUI011).
    ScrollbarFeedbackExhausted,
    /// A custom algorithm returned incomplete, duplicate, or out-of-contract output (KUI011).
    InvalidCustomOutput,
    /// Compatibility classification for an older generic convergence failure.
    ConvergenceFailure,
    /// A flattened node and mount path exceeded the hard forest depth limit.
    MountForestDepthExceeded { limit: usize },
    /// A referenced mounted scope has no supplied layout tree.
    MissingMountScope(ScopeId),
    /// A mounted scope occurs more than once in the committed forest.
    DuplicateMountScope(ScopeId),
}

impl fmt::Display for LayoutError {
    /// Keeps failure text aligned with the diagnostic category at the API boundary.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ConstraintViolation | Self::InvalidConstraints => {
                write!(f, "layout constraints or measured size are invalid")
            }
            Self::InvalidEstimatedHeight => {
                write!(f, "estimated virtual row height must be finite and >= 0.0")
            }
            Self::ChildOutOfBounds(index) => write!(f, "child index {index} out of bounds"),
            Self::TextFailure(error) => write!(f, "text measurement failed: {error}"),
            Self::DuplicateLayoutAlgorithm(id) => {
                write!(f, "layout algorithm {id} is already registered")
            }
            Self::CyclicMeasureDependency => write!(f, "cyclic layout measurement dependency"),
            Self::ScrollbarFeedbackExhausted => {
                write!(f, "custom scrollbar feedback exceeded two rounds")
            }
            Self::InvalidCustomOutput => write!(f, "custom layout algorithm output is invalid"),
            Self::ConvergenceFailure => write!(f, "layout solver failed to converge"),
            Self::MountForestDepthExceeded { limit } => {
                write!(f, "mount forest depth exceeds {limit}")
            }
            Self::MissingMountScope(scope) => {
                write!(
                    f,
                    "layout tree for mounted scope {} is unavailable",
                    scope.raw()
                )
            }
            Self::DuplicateMountScope(scope) => {
                write!(f, "mounted scope {} occurs more than once", scope.raw())
            }
        }
    }
}

impl core::error::Error for LayoutError {}

/// Two-dimensional lower and upper bounds for a layout measurement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Constraints {
    min: Size<Px>,
    max: Size<Px>,
}

impl Constraints {
    /// Validates finite minima, finite in-domain maxima, and optional positive-infinite maxima.
    pub fn new(min: Size<Px>, max: Size<Px>) -> Result<Self, LayoutError> {
        let valid_min = valid_extent(min.width.0) && valid_extent(min.height.0);
        let valid_max = valid_max_extent(max.width.0) && valid_max_extent(max.height.0);
        if !valid_min || !valid_max || max.width.0 < min.width.0 || max.height.0 < min.height.0 {
            return Err(LayoutError::ConstraintViolation);
        }
        Ok(Self { min, max })
    }

    /// Creates finite tight constraints after checking the shared single-box domain.
    pub fn tight(size: Size<Px>) -> Result<Self, LayoutError> {
        if !valid_extent(size.width.0) || !valid_extent(size.height.0) {
            return Err(LayoutError::ConstraintViolation);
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

/// A validated size and optional first-line baseline returned by a measurer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeasuredSize {
    size: Size<Px>,
    first_baseline: Option<Px>,
}

impl MeasuredSize {
    /// Rejects outputs outside the shared finite layout domain.
    pub fn new(size: Size<Px>, first_baseline: Option<Px>) -> Result<Self, LayoutError> {
        if !valid_extent(size.width.0) || !valid_extent(size.height.0) {
            return Err(LayoutError::ConstraintViolation);
        }
        if first_baseline.is_some_and(|baseline| !valid_extent(baseline.0)) {
            return Err(LayoutError::ConstraintViolation);
        }
        Ok(Self {
            size,
            first_baseline,
        })
    }

    /// Returns the measured size.
    #[must_use]
    pub const fn size(&self) -> Size<Px> {
        self.size
    }

    /// Returns the first-line baseline when provided by the measurer.
    #[must_use]
    pub const fn first_baseline(&self) -> Option<Px> {
        self.first_baseline
    }
}

/// Checks the finite non-negative single-box extent domain.
#[inline]
pub(crate) fn valid_extent(value: f32) -> bool {
    value.is_finite() && (0.0..=MAX_LAYOUT_EXTENT_PX).contains(&value)
}

/// Checks an upper bound, where only positive infinity means unbounded.
#[inline]
pub(crate) fn valid_max_extent(value: f32) -> bool {
    value == f32::INFINITY || valid_extent(value)
}
