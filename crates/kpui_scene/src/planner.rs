// @author kongweiguang

//! Retained logical scenes, exact spatial batching, and typed frame planning.

mod batching;
mod bounds_tree;
mod error;
mod frame_plan;
mod scene;
mod stream_assembly;
mod types;
mod validation;

pub use batching::{barrier_free_regions, plan_batches, plan_batches_reference};
pub use bounds_tree::{BoundsHit, BoundsTree};
pub use error::SceneError;
pub use frame_plan::FramePlan;
pub use scene::SceneStore;
pub use types::{
    BatchKey, BatchPlan, BatchPrimitive, Bounds, ClipRecord, CommitDelta, GLYPH_FLAG_CLEARTYPE,
    InkChange, PlannedBatch, SceneBarrier, SceneDelta, SceneInput, SceneItem, ScenePrimitive,
};
