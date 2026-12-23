// @author kongweiguang

//! Clipped interactive geometry collection for the scene hit index.

use super::{
    ProjectionCapture, RuntimeError, TileGeometry, intersect_rect, is_empty, physical_viewport,
};
use kpui_types::{DevicePx, Px, Rect, ScaleFactor, Size};

/// Computes inherited clip intersections and captures one compact hit row per projected slot.
pub(super) fn populate_hit_regions(
    output: &mut ProjectionCapture<'_>,
    viewport: Size<Px>,
    scale: ScaleFactor,
    tile: TileGeometry,
) -> Result<(), RuntimeError> {
    let viewport_rect = physical_viewport(viewport, scale)?;
    let tile_rect = Rect {
        origin: kpui_types::Point::new(DevicePx(tile.origin_x), DevicePx(tile.origin_y)),
        size: Size::new(DevicePx(tile.width), DevicePx(tile.height)),
    };
    let base_clip = intersect_rect(viewport_rect, tile_rect);
    output.clip_scratch.clear();
    for index in 0..output.slot_scratch.len() {
        let parent = output.slot_scratch[index].parent_index;
        let inherited_clip =
            parent.map_or(base_clip, |parent_index| output.clip_scratch[parent_index]);
        let inherited_visible =
            parent.is_none_or(|parent_index| output.slot_scratch[parent_index].is_visible);
        let mut clip = inherited_clip;
        if let Some(parent_index) =
            parent.filter(|parent_index| output.slot_scratch[*parent_index].is_scroll)
        {
            clip = intersect_rect(clip, output.slot_scratch[parent_index].bounds);
        }
        let slot = &mut output.slot_scratch[index];
        slot.is_visible &= inherited_visible && !is_empty(clip);
        slot.clip_bounds = clip;
        slot.clipped_bounds = intersect_rect(slot.bounds, clip);
        output.clip_scratch.push(clip);
    }
    Ok(())
}
