// @author kongweiguang

//! Safe software-adapter occlusion and integer scroll-copy fast paths.

mod culling;
mod scroll;

#[cfg(test)]
#[path = "warp_fast/tests.rs"]
mod tests;

pub use culling::{WarpCullStats, WarpCulledPlan, cull_frame_plan_for_warp};
pub use scroll::{WarpScrollCopyPlan, apply_scroll_copy_rgba8, plan_scroll_copy};

/// Maximum number of verified opaque cores retained for one barrier-free draw region.
pub const MAX_WARP_OCCLUDERS: usize = 16;
