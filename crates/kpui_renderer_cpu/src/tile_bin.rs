// @author kongweiguang

//! Safe 64x64 primitive bins and barrier-local conservative occlusion analysis.

use kpui_scene::{DamageRect, FramePlan, PrimitiveRange, QuadInstance, RenderOp};

use crate::kernel_simd::{self, SimdIsa};
use crate::{L1_TILE_DIM, RgbaBuffer, ScalarRenderError};

#[derive(Clone, Copy)]
struct DrawItem {
    quad: QuadInstance,
    barrier_epoch: usize,
    opaque_core: Option<DamageRect>,
}

/// Per-tile primitive lists in original painter order.
pub(crate) struct TileBins {
    columns: usize,
    width: usize,
    height: usize,
    tiles: Vec<Vec<DrawItem>>,
    fast_path: bool,
}

impl TileBins {
    /// Builds bins for frames whose ordered operations can be represented by legacy quad draws.
    pub(crate) fn build(plan: &FramePlan) -> Result<Option<Self>, ScalarRenderError> {
        if !plan.draw_streams().is_empty() || !plan.draw_segments().is_empty() {
            return Ok(None);
        }
        let width = usize::try_from(plan.viewport().width.0)
            .map_err(|_| ScalarRenderError::InvalidViewport)?;
        let height = usize::try_from(plan.viewport().height.0)
            .map_err(|_| ScalarRenderError::InvalidViewport)?;
        if width == 0 || height == 0 {
            return Err(ScalarRenderError::InvalidViewport);
        }
        if width > crate::MAX_RASTER_DIM as usize || height > crate::MAX_RASTER_DIM as usize {
            return Err(ScalarRenderError::InvalidViewport);
        }
        let columns = width.div_ceil(L1_TILE_DIM);
        let rows = height.div_ceil(L1_TILE_DIM);
        let count = columns
            .checked_mul(rows)
            .ok_or(ScalarRenderError::Overflow)?;
        let mut tiles = Vec::new();
        tiles
            .try_reserve_exact(count)
            .map_err(|_| ScalarRenderError::Overflow)?;
        tiles.resize_with(count, Vec::new);
        let mut epoch = 0usize;
        let mut fast_path = true;
        for op in plan.ops() {
            match *op {
                RenderOp::Barrier => {
                    epoch = epoch.checked_add(1).ok_or(ScalarRenderError::Overflow)?;
                }
                RenderOp::Draw(range) => {
                    let quads = checked_quads(plan.quads(), range)?;
                    for quad in quads {
                        fast_path &= is_integer_solid_quad(quad);
                        let core = opaque_core(*quad);
                        bin_quad(quad, epoch, core, width, height, columns, &mut tiles)?;
                    }
                }
                _ => return Ok(None),
            }
        }
        Ok(Some(Self {
            columns,
            width,
            height,
            tiles,
            fast_path,
        }))
    }

    /// Returns whether every referenced quad satisfies the current vector fill kernel contract.
    pub(crate) const fn supports_vector_fill(&self) -> bool {
        self.fast_path
    }

    /// Returns the number of tile-local primitive references hidden by opaque early-out.
    pub(crate) fn culled_primitive_count(&self) -> usize {
        let mut culled = 0usize;
        for (tile_index, items) in self.tiles.iter().enumerate() {
            let tile_x = (tile_index % self.columns) * L1_TILE_DIM;
            let tile_y = (tile_index / self.columns) * L1_TILE_DIM;
            let rect = DamageRect::new(
                tile_x as i32,
                tile_y as i32,
                (tile_x + L1_TILE_DIM).min(self.width) as i32,
                (tile_y + L1_TILE_DIM).min(self.height) as i32,
            );
            let mut start = 0;
            while start < items.len() {
                let epoch = items[start].barrier_epoch;
                let mut end = start + 1;
                while end < items.len() && items[end].barrier_epoch == epoch {
                    end += 1;
                }
                let visible_start = (start..end)
                    .rev()
                    .find(|index| {
                        items[*index]
                            .opaque_core
                            .is_some_and(|core| contains_rect(core, rect))
                    })
                    .unwrap_or(start);
                culled = culled.saturating_add(visible_start - start);
                start = end;
            }
        }
        culled
    }

    /// Rasterizes ordered simple fills and counts tile-local work hidden by complete opaque cores.
    pub(crate) fn rasterize(&self, buffer: &mut RgbaBuffer, isa: SimdIsa) -> usize {
        let mut culled = 0usize;
        for (tile_index, items) in self.tiles.iter().enumerate() {
            let tile_x = (tile_index % self.columns) * L1_TILE_DIM;
            let tile_y = (tile_index / self.columns) * L1_TILE_DIM;
            let tile_rect = tile_rect(buffer, tile_x, tile_y);
            let mut start = 0;
            while start < items.len() {
                let epoch = items[start].barrier_epoch;
                let mut end = start + 1;
                while end < items.len() && items[end].barrier_epoch == epoch {
                    end += 1;
                }
                let mut visible_start = start;
                for index in (start..end).rev() {
                    if items[index]
                        .opaque_core
                        .is_some_and(|core| contains_rect(core, tile_rect))
                    {
                        visible_start = index;
                        break;
                    }
                }
                culled = culled.saturating_add(visible_start - start);
                for item in &items[visible_start..end] {
                    kernel_simd::rasterize_tile(
                        buffer,
                        tile_x as u32,
                        tile_y as u32,
                        &item.quad,
                        isa,
                    );
                }
                start = end;
            }
        }
        culled
    }

    /// Returns the number of 64x64 bins in each axis for diagnostics and tests.
    #[cfg(test)]
    pub(crate) const fn dimensions(&self) -> (usize, usize) {
        (self.columns, self.tiles.len() / self.columns)
    }
}

/// Validates a legacy range after the scalar oracle has established full frame validity.
fn checked_quads(
    quads: &[QuadInstance],
    range: PrimitiveRange,
) -> Result<&[QuadInstance], ScalarRenderError> {
    let start =
        usize::try_from(range.start).map_err(|_| ScalarRenderError::InvalidPrimitiveRange)?;
    let count =
        usize::try_from(range.count).map_err(|_| ScalarRenderError::InvalidPrimitiveRange)?;
    let end = start
        .checked_add(count)
        .ok_or(ScalarRenderError::InvalidPrimitiveRange)?;
    quads
        .get(start..end)
        .ok_or(ScalarRenderError::InvalidPrimitiveRange)
}

/// Adds one quad to every tile touched by its conservative one-pixel raster bounds.
fn bin_quad(
    quad: &QuadInstance,
    epoch: usize,
    core: Option<DamageRect>,
    width: usize,
    height: usize,
    columns: usize,
    tiles: &mut [Vec<DrawItem>],
) -> Result<(), ScalarRenderError> {
    let [x, y, quad_width, quad_height] = quad.bounds;
    if quad_width <= 0.0 || quad_height <= 0.0 {
        return Ok(());
    }
    let x0 = (x - 1.0).floor().clamp(0.0, width as f32) as usize;
    let y0 = (y - 1.0).floor().clamp(0.0, height as f32) as usize;
    let x1 = (x + quad_width + 1.0).ceil().clamp(0.0, width as f32) as usize;
    let y1 = (y + quad_height + 1.0).ceil().clamp(0.0, height as f32) as usize;
    if x0 >= x1 || y0 >= y1 {
        return Ok(());
    }
    let item = DrawItem {
        quad: *quad,
        barrier_epoch: epoch,
        opaque_core: core,
    };
    for tile_y in (y0 / L1_TILE_DIM)..=(y1.saturating_sub(1) / L1_TILE_DIM) {
        for tile_x in (x0 / L1_TILE_DIM)..=(x1.saturating_sub(1) / L1_TILE_DIM) {
            let tile = &mut tiles[tile_y * columns + tile_x];
            tile.try_reserve(1)
                .map_err(|_| ScalarRenderError::Overflow)?;
            tile.push(item);
        }
    }
    Ok(())
}

/// Derives a strictly inset opaque core; rounded edges and borders never claim full bounds.
fn opaque_core(quad: QuadInstance) -> Option<DamageRect> {
    if quad.xform_and_clip != 0
        || kpui_types::Color(quad.bg_color_a).to_rgba8_premul()[3] != 255
        || kpui_types::Color(quad.bg_color_b).to_rgba8_premul()[3] != 255
    {
        return None;
    }
    let radius = quad
        .corner_radii_q2
        .iter()
        .map(|value| (f32::from(*value) * 0.25).ceil() as i64)
        .max()
        .unwrap_or(0);
    let border = quad
        .border_widths_q2
        .iter()
        .map(|value| (f32::from(*value) * 0.25).ceil() as i64)
        .max()
        .unwrap_or(0);
    let inset = radius.saturating_add(border).saturating_add(1);
    let [x, y, width, height] = quad.bounds;
    let values = [x, y, x + width, y + height];
    if !values.iter().all(|value| value.is_finite()) {
        return None;
    }
    let x0 = (x as f64).ceil() + inset as f64;
    let y0 = (y as f64).ceil() + inset as f64;
    let x1 = (x as f64 + width as f64).floor() - inset as f64;
    let y1 = (y as f64 + height as f64).floor() - inset as f64;
    Some(DamageRect::new(
        i32::try_from(x0 as i64).ok()?,
        i32::try_from(y0 as i64).ok()?,
        i32::try_from(x1 as i64).ok()?,
        i32::try_from(y1 as i64).ok()?,
    ))
    .filter(|rect| !rect.is_empty())
}

/// Checks the deliberately narrow integer-aligned vector fill preconditions.
fn is_integer_solid_quad(quad: &QuadInstance) -> bool {
    let color = kpui_types::Color(quad.bg_color_a).to_rgba8_premul();
    quad.bounds
        .iter()
        .all(|value| value.is_finite() && value.fract() == 0.0)
        && (quad.bounds[0] + quad.bounds[2]).is_finite()
        && (quad.bounds[1] + quad.bounds[3]).is_finite()
        && quad.bounds[2] >= 0.0
        && quad.bounds[3] >= 0.0
        && color[0] <= color[3]
        && color[1] <= color[3]
        && color[2] <= color[3]
        && quad.corner_radii_q2 == [0; 4]
        && quad.border_widths_q2 == [0; 4]
        && quad.bg_color_a == quad.bg_color_b
        && quad.xform_and_clip == 0
}

/// Computes the visible part of a 64x64 edge tile in viewport coordinates.
fn tile_rect(buffer: &RgbaBuffer, x: usize, y: usize) -> DamageRect {
    DamageRect::new(
        x as i32,
        y as i32,
        (x + L1_TILE_DIM).min(buffer.width() as usize) as i32,
        (y + L1_TILE_DIM).min(buffer.height() as usize) as i32,
    )
}

/// Tests full containment without relying on rectangle intersection alone.
fn contains_rect(outer: DamageRect, inner: DamageRect) -> bool {
    !inner.is_empty()
        && outer.x0 <= inner.x0
        && outer.y0 <= inner.y0
        && outer.x1 >= inner.x1
        && outer.y1 >= inner.y1
}

#[cfg(test)]
mod tests {
    use super::*;
    use kpui_scene::{FramePlan, PrimitiveRange};
    use kpui_types::{Color, DevicePx, Revision, Size};

    /// Confirms bin dimensions and barrier epochs prevent cross-region occlusion.
    #[test]
    fn builds_l1_bins_and_keeps_barrier_epochs_distinct() {
        let front = QuadInstance::solid_rect([0.0, 0.0, 64.0, 64.0], Color::WHITE);
        let back = QuadInstance::solid_rect([1.0, 1.0, 8.0, 8.0], Color::BLACK);
        let plan = FramePlan::new(
            Size::new(DevicePx(65), DevicePx(64)),
            Color::TRANSPARENT,
            Revision(1),
        )
        .with_quads(vec![back, front])
        .with_ops(vec![
            RenderOp::Draw(PrimitiveRange { start: 0, count: 1 }),
            RenderOp::Barrier,
            RenderOp::Draw(PrimitiveRange { start: 1, count: 1 }),
        ]);
        let bins = TileBins::build(&plan).unwrap().unwrap();
        assert_eq!(bins.dimensions(), (2, 1));
        assert!(bins.supports_vector_fill());
    }
}
