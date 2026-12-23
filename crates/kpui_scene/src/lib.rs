// @author kongweiguang

//! Compatibility facade and public exports for retained scene planning.

#![deny(unsafe_code)]

pub mod damage;
pub mod gpu_abi;
pub mod ops;
pub mod plan;
pub mod planner;
pub mod retained;
pub mod scroll_plan;
pub mod tile_policy;

#[cfg(test)]
mod tests;

pub use damage::{
    BUFFER_AGE_RING_LEN, BufferAgeRing, DamageRect, DamageSet, MAX_DAMAGE_RECTS, add_damage_rect,
    compute_damage_rects,
};
pub use gpu_abi::{
    DrawSegment, FrameRemapper, GlyphInstance, QuadInstance, RemappedIds, SpriteInstance,
};
pub use kpui_layout::ScrollStrategy;
pub use kpui_types::SurfaceId;
pub use ops::{
    DrawStream, GroupOpacityPlan, LayerId, PassId, PrimitiveKind, PrimitiveRange, RenderOp,
    plan_group_opacity,
};
pub use planner::ClipRecord as ExecutableClipRecord;
pub use planner::{
    BatchKey, BatchPlan, BatchPrimitive, Bounds, BoundsHit, BoundsTree, CommitDelta, DamageKind,
    FramePlan, GLYPH_FLAG_CLEARTYPE, HIT_BLOCK_CAPACITY, HitBlock, HitEntry, HitIndex, InkChange,
    PaintRole, PlannedBatch, PresentationTargetId, PrimitiveSpan, SceneBarrier, SceneDelta,
    SceneError, SceneInput, SceneItem, ScenePrimitive, SceneStore, barrier_free_regions,
    plan_batches, plan_batches_reference,
};
pub use retained::{
    BlendMode, ClipRecord, ClipTable, OpaqueCore, RetainedGlyph, RetainedQuad, RetainedSprite,
    TransformClass, TransformRecord, TransformTable,
};
pub use tile_policy::{
    MAX_RASTER_TILE_BUDGET_BYTES, RASTER_TILE_BYTES, RASTER_TILE_DIM_PX, TILE_IDLE_RECLAIM_FRAMES,
    TILE_PROMOTE_MIN_SCROLL_FRAMES, TILE_PROMOTE_MIN_VECTOR_PATHS, TileAction, TileKey, TilePolicy,
    TilePolicyInput,
};
