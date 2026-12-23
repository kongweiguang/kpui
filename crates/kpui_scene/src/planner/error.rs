// @author kongweiguang

//! Stable planning error type shared by scene and upload preparation.

use core::fmt;
use kpui_types::{ClipId, SurfaceId, TransformId};

/// Error returned during scene construction, ID remapping, or logical frame planning.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneError {
    /// Target physical viewport width or height is non-positive.
    InvalidViewport,
    /// Requested surface does not match the retained scene surface.
    UnknownSurface(SurfaceId),
    /// A retained primitive references a transform slot that does not exist.
    InvalidTransformId(TransformId),
    /// A retained primitive references a clip slot that does not exist.
    InvalidClipId(ClipId),
    /// A transform matrix contains a non-finite coefficient.
    NonFiniteTransform,
    /// A transform matrix is singular and cannot be used for inverse raster sampling.
    SingularTransform,
    /// Retained geometry, transform, or clip contains invalid finite geometry.
    InvalidBounds,
    /// Group opacity is non-finite or outside the closed unit interval.
    InvalidOpacity,
    /// Scene barriers are unordered, out of range, or not hard barriers.
    InvalidBarrier,
    /// Transform table cannot represent another full-width slot.
    TransformTableFull,
    /// Clip table cannot represent another full-width slot.
    ClipTableFull,
    /// Transform ID zero is permanently reserved for the identity matrix.
    IdentityTransformImmutable,
    /// A frame-local transform segment exceeded its checked capacity.
    TransformSegmentOverflow,
    /// A frame-local clip segment exceeded its checked capacity.
    ClipSegmentOverflow,
    /// Frame-local draw segment count exceeded `u32` indexing.
    TooManyDrawSegments,
    /// Primitive or draw range count exceeded `u32` indexing.
    PrimitiveCountOverflow,
    /// Hit entries, target spans, or paint order do not match their scene geometry.
    InvalidHitIndex,
}

impl fmt::Display for SceneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidViewport => write!(f, "scene viewport dimensions must exceed 0 px"),
            Self::UnknownSurface(id) => write!(f, "unknown scene surface {}", id.raw()),
            Self::InvalidTransformId(id) => write!(f, "invalid transform id {}", id.0),
            Self::InvalidClipId(id) => write!(f, "invalid clip id {}", id.0),
            Self::NonFiniteTransform => write!(f, "transform coefficients must be finite"),
            Self::SingularTransform => write!(f, "transform matrix must be invertible"),
            Self::InvalidBounds => write!(f, "scene geometry must be finite and non-empty"),
            Self::InvalidOpacity => write!(f, "group opacity must be finite and within 0..=1"),
            Self::InvalidBarrier => write!(f, "scene barrier order or operation is invalid"),
            Self::TransformTableFull => write!(f, "transform table exhausted its 32-bit ID space"),
            Self::ClipTableFull => write!(f, "clip table exhausted its 32-bit ID space"),
            Self::IdentityTransformImmutable => {
                write!(f, "transform ID zero is reserved for identity")
            }
            Self::TransformSegmentOverflow => write!(f, "transform segment capacity was exceeded"),
            Self::ClipSegmentOverflow => write!(f, "clip segment capacity was exceeded"),
            Self::TooManyDrawSegments => write!(f, "draw segment count exceeded u32 indexing"),
            Self::PrimitiveCountOverflow => write!(f, "primitive range exceeded u32 indexing"),
            Self::InvalidHitIndex => write!(f, "scene hit or presentation index is invalid"),
        }
    }
}

impl core::error::Error for SceneError {}
