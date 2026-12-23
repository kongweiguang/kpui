// @author kongweiguang

//! Shared fixtures for WARP fast-path tests.

#[path = "tests/culling.rs"]
mod culling;
#[path = "tests/scroll.rs"]
mod scroll;
#[path = "tests/tile_ledger.rs"]
mod tile_ledger;

use kpui_scene::{FramePlan, PrimitiveRange, QuadInstance, RenderOp};
use kpui_types::{Color, DevicePx, Revision, Size};

/// Builds one opaque premultiplied color for scene fixtures.
fn opaque(red: u8, green: u8, blue: u8) -> Color {
    Color::from_rgba8_premul(red, green, blue, 255)
}

/// Constructs a frame with explicit viewport dimensions, quad storage, and operations.
fn frame_plan(width: u32, height: u32, quads: Vec<QuadInstance>, ops: Vec<RenderOp>) -> FramePlan {
    FramePlan::new(
        Size::new(
            DevicePx(i32::try_from(width).expect("test width fits DevicePx")),
            DevicePx(i32::try_from(height).expect("test height fits DevicePx")),
        ),
        Color::TRANSPARENT,
        Revision(1),
    )
    .with_quads(quads)
    .with_ops(ops)
}

/// Constructs a frame whose quads share one contiguous draw operation.
fn one_range_plan(width: u32, height: u32, quads: Vec<QuadInstance>) -> FramePlan {
    let count = u32::try_from(quads.len()).expect("test quad count fits u32");
    frame_plan(
        width,
        height,
        quads,
        vec![RenderOp::Draw(PrimitiveRange { start: 0, count })],
    )
}

/// Counts pixels whose four RGBA8 channels differ between two readbacks.
fn pixel_difference_count(left: &[u8], right: &[u8]) -> usize {
    left.chunks_exact(4)
        .zip(right.chunks_exact(4))
        .filter(|(left_pixel, right_pixel)| left_pixel != right_pixel)
        .count()
}
