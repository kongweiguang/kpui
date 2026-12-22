// @author kongweiguang

//! Allocation-free diagnostic facts for high-frequency subsystem reporting.

use kpui_types::{LocalNodeKey, NodeId, Revision, ScopeId, SourceSite};

use crate::DiagCode;

/// Axis label used by geometry facts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// Horizontal dimension.
    X,
    /// Vertical dimension.
    Y,
    /// Both dimensions.
    Both,
}

impl Axis {
    /// Returns the stable human-readable axis name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::X => "x",
            Self::Y => "y",
            Self::Both => "both",
        }
    }
}

/// Text clipping category, preserving the distinction between advance and ink bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextClipKind {
    /// Shaped advance bounds exceed the available clip.
    AdvanceOverflow,
    /// Ink exceeds a clip although the advance fits.
    UnexpectedInkClip,
}

/// Compact payload attached to a diagnostic fact.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum FactDetail {
    /// No additional numeric or identity payload.
    #[default]
    None,
    /// Invalid geometry or transform classification.
    Geometry { reason: GeometryIssue },
    /// Overflow distance on one logical axis.
    Overflow { axis: Axis, overflow_px: f32 },
    /// Text bounds clipping classification.
    TextClip {
        kind: TextClipKind,
        overflow_px: f32,
    },
    /// Effective actionable area after transform and clipping.
    HitArea { width_px: f32, height_px: f32 },
    /// Pairwise overlap details and report cap marker.
    Overlap {
        other: NodeId,
        area_px2: f32,
        capped: bool,
    },
    /// Final target dimensions and configured minimum.
    HitTarget {
        width_px: f32,
        height_px: f32,
        minimum_px: f32,
    },
    /// Duplicate sibling evidence with both declaration sites.
    DuplicateSibling {
        parent: NodeId,
        local_key: LocalNodeKey,
        first_site: SourceSite,
        duplicate_site: SourceSite,
    },
}

/// Classification for malformed geometry.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GeometryIssue {
    /// A source coordinate or dimension is not finite.
    #[default]
    NonFinite,
    /// A width or height is negative.
    NegativeSize,
    /// An origin plus size derived edge overflowed.
    DerivedEdgeOverflow,
    /// The affine transform contains a non-finite coefficient.
    InvalidTransform,
    /// The transformed edge exceeded the supported coordinate domain.
    OutsideLayoutDomain,
}

/// Copy-only diagnostic fact suitable for fixed-size ring buffers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DiagnosticFact {
    /// Stable diagnostic category.
    pub code: DiagCode,
    /// Frame that produced the fact.
    pub frame: u64,
    /// State revision that produced the fact.
    pub revision: Revision,
    /// Owning component scope, or the invalid sentinel when unavailable.
    pub scope: ScopeId,
    /// Affected persistent node, or the invalid sentinel when unavailable.
    pub node: NodeId,
    /// Source declaration location.
    pub site: SourceSite,
    /// Compact typed detail.
    pub detail: FactDetail,
}

impl Default for DiagnosticFact {
    fn default() -> Self {
        Self {
            code: DiagCode::PlatformCapabilityFailure,
            frame: 0,
            revision: Revision::ZERO,
            scope: ScopeId::INVALID,
            node: NodeId::INVALID,
            site: SourceSite::synthetic("", 0, 0),
            detail: FactDetail::None,
        }
    }
}

impl DiagnosticFact {
    /// Constructs a fact without allocating or copying owned text.
    #[must_use]
    pub const fn new(
        code: DiagCode,
        frame: u64,
        revision: Revision,
        scope: ScopeId,
        node: NodeId,
        site: SourceSite,
        detail: FactDetail,
    ) -> Self {
        Self {
            code,
            frame,
            revision,
            scope,
            node,
            site,
            detail,
        }
    }
}
