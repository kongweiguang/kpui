// @author kongweiguang

//! Explicit painter operations and isolated group-opacity planning.

use crate::planner::SceneError;
use kpui_types::{ClipId, SurfaceId};

/// Contiguous primitive range eligible for batched submission within a homogeneous safe region.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PrimitiveRange {
    pub start: u32,
    pub count: u32,
}

/// Offscreen composite group layer identifier.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct LayerId(pub u32);

/// Slot identifier for a registered custom render pass pipeline.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PassId(pub u32);

/// Pipeline kind for a typed draw stream.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PrimitiveKind {
    /// Analytic solid or rounded rectangle primitive.
    #[default]
    Quad,
    /// Grayscale glyph atlas primitive.
    MonoGlyph,
    /// RGB subpixel glyph atlas primitive.
    ClearTypeGlyph,
    /// Color sprite or color glyph primitive.
    ColorSprite,
}

/// Identifies the backing stream for a range, so non-quad ranges never alias `FramePlan::quads`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct DrawStream {
    /// Primitive pipeline represented by this range.
    pub kind: PrimitiveKind,
    /// Index range in the corresponding typed stream.
    pub range: PrimitiveRange,
    /// Frame-local constant segment owning the remapped IDs.
    pub segment: u32,
    /// Number of preceding `RenderOp` values at which this stream is executed.
    pub op_index: u32,
    /// Stable order among typed streams in the frame.
    pub sequence: u32,
}

/// Scene rendering operation stream with explicit compositing and ordering barriers.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderOp {
    /// Draws a range from `FramePlan::quads`; this legacy meaning is frozen for CPU consumers.
    Draw(PrimitiveRange),
    /// Pushes a clip boundary.
    PushClip(ClipId),
    /// Pops the innermost clip boundary.
    PopClip,
    /// Opens an isolated offscreen composite layer.
    BeginLayer(LayerId),
    /// Ends recording for the active offscreen composite layer.
    EndLayer(LayerId),
    /// Composites the offscreen layer back onto its parent target.
    Composite(LayerId),
    /// Executes a custom render pass.
    CustomPass(PassId),
    /// Composites an external texture, video frame, or child surface.
    ExternalSurface(SurfaceId),
    /// Explicit hard ordering barrier.
    Barrier,
}

impl RenderOp {
    /// Returns whether this operation ends the current reorderable region.
    #[must_use]
    pub const fn is_hard_barrier(self) -> bool {
        matches!(
            self,
            Self::PushClip(_)
                | Self::PopClip
                | Self::BeginLayer(_)
                | Self::EndLayer(_)
                | Self::Composite(_)
                | Self::CustomPass(_)
                | Self::ExternalSurface(_)
                | Self::Barrier
        )
    }
}

/// Result of applying the group-opacity isolation rule to a child operation sequence.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupOpacityPlan {
    /// Operations in painter order, wrapped in a layer when isolation is required.
    pub ops: Vec<RenderOp>,
    /// Opacity applied once when the isolated layer is composited.
    pub opacity: f32,
    /// Whether a `BeginLayer` / `EndLayer` / `Composite` sequence was emitted.
    pub isolated: bool,
}

/// Wraps groups with fractional opacity when multiple or potentially overlapping children exist.
///
/// The offscreen layer keeps child alpha compositing at its original opacity; the parent opacity is
/// then applied once, preventing overlapping opaque children from accumulating to 0.75 at opacity 0.5.
pub fn plan_group_opacity(
    layer: LayerId,
    opacity: f32,
    child_ops: &[RenderOp],
    has_potential_overlap: bool,
) -> Result<GroupOpacityPlan, SceneError> {
    if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
        return Err(SceneError::InvalidOpacity);
    }
    let isolated = opacity > 0.0 && opacity < 1.0 && (child_ops.len() > 1 || has_potential_overlap);
    let mut ops = Vec::with_capacity(child_ops.len() + usize::from(isolated) * 3);
    if isolated {
        ops.push(RenderOp::BeginLayer(layer));
    }
    ops.extend_from_slice(child_ops);
    if isolated {
        ops.push(RenderOp::EndLayer(layer));
        ops.push(RenderOp::Composite(layer));
    }
    Ok(GroupOpacityPlan {
        ops,
        opacity,
        isolated,
    })
}
