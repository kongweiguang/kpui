// @author kongweiguang

//! Retained logical scenes, exact spatial batching, and typed frame planning.

mod batching;
mod bounds_tree;
mod error;
mod frame_plan;
mod hit;
mod scene;
mod stream_assembly;
mod targets;
mod types;
mod validation;

#[cfg(test)]
mod target_tests;

pub use batching::{barrier_free_regions, plan_batches, plan_batches_reference};
pub use bounds_tree::{BoundsHit, BoundsTree};
pub use error::SceneError;
pub use frame_plan::FramePlan;
pub use hit::{HIT_BLOCK_CAPACITY, HitBlock, HitEntry, HitIndex};
pub use scene::SceneStore;
pub use targets::{PaintRole, PresentationTargetId, PrimitiveSpan};
pub use types::{
    BatchKey, BatchPlan, BatchPrimitive, Bounds, ClipRecord, CommitDelta, DamageKind,
    GLYPH_FLAG_CLEARTYPE, InkChange, PlannedBatch, SceneBarrier, SceneDelta, SceneInput, SceneItem,
    ScenePrimitive,
};
