// @author kongweiguang

//! Scalar reference raster fixtures and focused regression module declarations.

pub(super) use std::collections::HashMap;

pub(super) use kpui_render::RenderError;
pub(super) use kpui_scene::{
    ClipRecord, DamageRect, DrawStream, FramePlan, LayerId, PassId, PrimitiveKind, PrimitiveRange,
    QuadInstance, RenderOp, RetainedGlyph, RetainedSprite,
};
pub(super) use kpui_text::GlyphBitmap;
pub(super) use kpui_types::{
    AssetId, ClipId, Color, DevicePx, GlyphCacheId, Revision, Size, SurfaceId,
};

pub(super) use super::super::{
    ScalarReferenceResources, ScalarRenderError, ScalarSpriteRgba8, render_scalar_reference,
    render_scalar_reference_detailed,
};

/// Builds a small deterministic frame with caller-provided operation order.
pub(super) fn frame(ops: Vec<RenderOp>) -> FramePlan {
    FramePlan::new(
        Size::new(DevicePx(24), DevicePx(12)),
        Color::TRANSPARENT,
        Revision(1),
    )
    .with_ops(ops)
}

/// Builds one typed stream descriptor at a specific operation boundary.
pub(super) fn stream(kind: PrimitiveKind, op_index: u32) -> DrawStream {
    DrawStream {
        kind,
        range: PrimitiveRange { start: 0, count: 1 },
        segment: 0,
        op_index,
        sequence: 0,
    }
}

mod errors;
mod geometry;
mod glyphs;
mod painter;
mod sprite;
