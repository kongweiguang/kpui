// @author kongweiguang

//! Strict 100% safe scalar reference execution in original painter order.

mod execution;
mod geometry;
mod resources;
mod typed;

#[cfg(test)]
mod tests;

pub use resources::{ScalarReferenceResources, ScalarSpriteRgba8};

use super::RgbaBuffer;
use core::fmt;
use kpui_render::RenderError;
use kpui_scene::{DamageRect, FramePlan};

pub(super) use execution::RenderState;

/// Failure returned when a frame cannot be rendered faithfully by the scalar reference path.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScalarRenderError {
    /// The viewport is empty, non-positive, or larger than the scalar reference limit.
    InvalidViewport,
    /// A render operation has no scalar implementation.
    UnsupportedRenderOp,
    /// A clip pop has no matching clip push.
    ClipStackUnderflow,
    /// The frame ended with one or more active clips.
    UnclosedClipStack,
    /// A clip identifier cannot be resolved from the frame or supplied resources.
    UnknownClipId,
    /// An end-layer operation does not match the innermost active layer.
    LayerStackMismatch,
    /// The frame ended with an active offscreen layer.
    UnclosedLayer,
    /// A layer composite has no corresponding finished layer.
    MissingFinishedLayer,
    /// A primitive range or typed stream segment is outside its backing table.
    InvalidPrimitiveRange,
    /// A glyph or sprite asset required by a typed draw stream is absent.
    MissingAtlasResource,
    /// A dimension, range, or allocation size overflowed its supported representation.
    Overflow,
}

impl fmt::Display for ScalarRenderError {
    /// Writes a stable explanation for the rejected scalar render request.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::InvalidViewport => "scalar reference viewport is invalid",
            Self::UnsupportedRenderOp => "render operation is unsupported by the scalar reference",
            Self::ClipStackUnderflow => "clip stack was popped while empty",
            Self::UnclosedClipStack => "clip stack was not closed at the end of the frame",
            Self::UnknownClipId => "clip identifier is missing from the frame resources",
            Self::LayerStackMismatch => "layer end does not match the active layer",
            Self::UnclosedLayer => "an offscreen layer was not ended before frame completion",
            Self::MissingFinishedLayer => "composite has no finished layer to consume",
            Self::InvalidPrimitiveRange => "primitive range is outside its backing stream",
            Self::MissingAtlasResource => "glyph or sprite data is missing from scalar resources",
            Self::Overflow => "scalar reference dimensions or allocation size overflowed",
        };
        formatter.write_str(message)
    }
}

impl core::error::Error for ScalarRenderError {}

impl From<ScalarRenderError> for RenderError {
    /// Adapts strict scalar failures to the existing renderer error contract.
    fn from(error: ScalarRenderError) -> Self {
        match error {
            ScalarRenderError::Overflow => Self::LedgerOverflow,
            ScalarRenderError::InvalidViewport => {
                Self::ExtensionFailed("scalar reference viewport is invalid")
            }
            ScalarRenderError::UnsupportedRenderOp => {
                Self::ExtensionFailed("scalar reference does not support this render operation")
            }
            ScalarRenderError::ClipStackUnderflow => {
                Self::ExtensionFailed("scalar reference clip stack underflow")
            }
            ScalarRenderError::UnclosedClipStack => {
                Self::ExtensionFailed("scalar reference clip stack was left open")
            }
            ScalarRenderError::UnknownClipId => {
                Self::ExtensionFailed("scalar reference clip identifier is unknown")
            }
            ScalarRenderError::LayerStackMismatch => {
                Self::ExtensionFailed("scalar reference layer stack mismatch")
            }
            ScalarRenderError::UnclosedLayer => {
                Self::ExtensionFailed("scalar reference layer stack was left open")
            }
            ScalarRenderError::MissingFinishedLayer => {
                Self::ExtensionFailed("scalar reference composite has no finished layer")
            }
            ScalarRenderError::InvalidPrimitiveRange => {
                Self::ExtensionFailed("scalar reference primitive range is invalid")
            }
            ScalarRenderError::MissingAtlasResource => {
                Self::ExtensionFailed("scalar reference atlas resource is missing")
            }
        }
    }
}

/// Renders a frame with empty external resource tables and the strict scalar implementation.
pub fn render_scalar_reference(plan: &FramePlan) -> Result<RgbaBuffer, RenderError> {
    render_scalar_reference_detailed(plan, &ScalarReferenceResources::default())
        .map_err(RenderError::from)
}

/// Renders typed and legacy frame streams in strict painter order using caller-supplied resources.
pub fn render_scalar_reference_detailed(
    plan: &FramePlan,
    resources: &ScalarReferenceResources<'_>,
) -> Result<RgbaBuffer, ScalarRenderError> {
    execution::render(plan, resources)
}

/// Renders into reusable caller-owned CPU storage and touches only the supplied damage strips.
pub(crate) fn render_into(
    plan: &FramePlan,
    resources: &ScalarReferenceResources<'_>,
    buffer: &mut RgbaBuffer,
    state: &mut RenderState,
    damage: &[DamageRect],
) -> Result<(), ScalarRenderError> {
    execution::render_into(plan, resources, buffer, state, damage)
}
