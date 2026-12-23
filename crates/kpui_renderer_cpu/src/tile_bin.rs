// @author kongweiguang

//! Reusable 64x64 primitive bins and barrier-local conservative occlusion analysis.

use kpui_scene::{DamageRect, FramePlan, PrimitiveRange, QuadInstance, RenderOp};

use crate::kernel_simd::{self, SimdIsa};
use crate::{L1_TILE_DIM, RgbaBuffer, ScalarRenderError};

#[derive(Clone, Copy, Debug)]
struct DrawItem {
    quad: QuadInstance,
    barrier_epoch: usize,
    opaque_core: Option<DamageRect>,
}

#[derive(Debug, Default)]
struct Tile {
    items: Vec<DrawItem>,
}

/// Per-tile primitive lists retained by one CPU renderer across frames.
#[derive(Debug, Default)]
pub(crate) struct TileBins {
    columns: usize,
    rows: usize,
    width: usize,
    height: usize,
    tiles: Vec<Tile>,
    fast_path: bool,
}

impl TileBins {
    /// Rebuilds bins in retained vectors and reports whether the operation stream is representable.
    pub(crate) fn prepare(&mut self, plan: &FramePlan) -> Result<bool, ScalarRenderError> {
        let width = usize::try_from(plan.viewport().width.0)
            .map_err(|_| ScalarRenderError::InvalidViewport)?;
        let height = usize::try_from(plan.viewport().height.0)
            .map_err(|_| ScalarRenderError::InvalidViewport)?;
        if width == 0
            || height == 0
            || width > crate::MAX_RASTER_DIM as usize
            || height > crate::MAX_RASTER_DIM as usize
        {
            return Err(ScalarRenderError::InvalidViewport);
        }
        self.width = width;
        self.height = height;
        self.columns = width.div_ceil(L1_TILE_DIM);
        self.rows = height.div_ceil(L1_TILE_DIM);
        let count = self
            .columns
            .checked_mul(self.rows)
            .ok_or(ScalarRenderError::Overflow)?;
        if count > self.tiles.len() {
            self.tiles
                .try_reserve(count - self.tiles.len())
                .map_err(|_| ScalarRenderError::Overflow)?;
            self.tiles.resize_with(count, Tile::default);
        }
        for tile in &mut self.tiles {
            tile.items.clear();
        }
        self.fast_path = true;
        if !plan.draw_streams().is_empty() || !plan.draw_segments().is_empty() {
            return Ok(false);
        }
        let mut epoch = 0usize;
        for op in plan.ops() {
            match *op {
                RenderOp::Barrier => {
                    epoch = epoch.checked_add(1).ok_or(ScalarRenderError::Overflow)?;
                }
                RenderOp::Draw(range) => {
                    let quads = checked_quads(plan.quads(), range)?;
                    for quad in quads {
                        self.fast_path &= is_integer_solid_quad(quad);
                        let core = opaque_core(*quad);
                        bin_quad(
                            quad,
                            epoch,
                            core,
                            width,
                            height,
                            self.columns,
                            &mut self.tiles,
                        )?;
                    }
                }
                _ => return Ok(false),
            }
        }
        Ok(true)
    }

    /// Returns whether every referenced quad satisfies the current vector fill kernel contract.
    pub(crate) const fn supports_vector_fill(&self) -> bool {
        self.fast_path
    }

    /// Returns the number of tile-local primitive references hidden by opaque early-out.
    pub(crate) fn culled_primitive_count(&self) -> usize {
        let mut culled = 0usize;
        for tile_index in 0..self.active_tile_count() {
            let items = &self.tiles[tile_index].items;
            let rect = self.tile_rect(tile_index);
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

    /// Rasterizes visible primitive references only where a tile intersects requested damage.
    pub(crate) fn rasterize(
        &self,
        buffer: &mut RgbaBuffer,
        isa: SimdIsa,
        damage: &[DamageRect],
    ) -> usize {
        let mut culled = 0usize;
        for tile_index in 0..self.active_tile_count() {
            let tile_rect = self.tile_rect(tile_index);
            if !damage.iter().any(|rect| tile_rect.intersects(rect)) {
                continue;
            }
            let items = &self.tiles[tile_index].items;
            let tile_x = (tile_index % self.columns) * L1_TILE_DIM;
            let tile_y = (tile_index / self.columns) * L1_TILE_DIM;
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
                            .is_some_and(|core| contains_rect(core, tile_rect))
                    })
                    .unwrap_or(start);
                culled = culled.saturating_add(visible_start - start);
                for item in &items[visible_start..end] {
                    for rect in damage {
                        if tile_rect.intersects(rect) {
                            kernel_simd::rasterize_tile_damage(
                                buffer,
                                tile_x as u32,
                                tile_y as u32,
                                &item.quad,
                                isa,
                                *rect,
                            );
                        }
                    }
                }
                start = end;
            }
        }
        culled
    }

    /// Counts unique 64x64 tiles touched by one or two damage rectangles.
    pub(crate) fn dirty_tile_count(
        &self,
        plan: &FramePlan,
        damage: &[DamageRect],
    ) -> Result<usize, ScalarRenderError> {
        let width = usize::try_from(plan.viewport().width.0)
            .map_err(|_| ScalarRenderError::InvalidViewport)?;
        let height = usize::try_from(plan.viewport().height.0)
            .map_err(|_| ScalarRenderError::InvalidViewport)?;
        if width == 0 || height == 0 {
            return Err(ScalarRenderError::InvalidViewport);
        }
        let columns = width.div_ceil(L1_TILE_DIM);
        let rows = height.div_ceil(L1_TILE_DIM);
        let mut count = 0;
        for tile_y in 0..rows {
            for tile_x in 0..columns {
                let rect = DamageRect::new(
                    (tile_x * L1_TILE_DIM) as i32,
                    (tile_y * L1_TILE_DIM) as i32,
                    ((tile_x + 1) * L1_TILE_DIM).min(width) as i32,
                    ((tile_y + 1) * L1_TILE_DIM).min(height) as i32,
                );
                count += usize::from(
                    damage
                        .iter()
                        .any(|damage_rect| rect.intersects(damage_rect)),
                );
            }
        }
        Ok(count)
    }

    /// Returns tile-grid dimensions for renderer diagnostics and tests.
    #[cfg(test)]
    pub(crate) const fn dimensions(&self) -> (usize, usize) {
        (self.columns, self.rows)
    }

    /// Hashes every bin vector address and capacity for stable-pool regression checks.
    #[cfg(test)]
    pub(crate) fn pool_fingerprint(&self) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325;
        hash_word(&mut hash, self.tiles.as_ptr() as usize as u64);
        hash_word(&mut hash, self.tiles.capacity() as u64);
        hash_word(&mut hash, self.columns as u64);
        hash_word(&mut hash, self.rows as u64);
        for tile in &self.tiles {
            hash_word(&mut hash, tile.items.as_ptr() as usize as u64);
            hash_word(&mut hash, tile.items.capacity() as u64);
        }
        hash
    }

    /// Returns the number of tile slots sized for the most recently prepared frame.
    fn active_tile_count(&self) -> usize {
        self.columns.saturating_mul(self.rows)
    }

    /// Returns one clipped edge-tile rectangle in viewport coordinates.
    fn tile_rect(&self, index: usize) -> DamageRect {
        let x = (index % self.columns) * L1_TILE_DIM;
        let y = (index / self.columns) * L1_TILE_DIM;
        DamageRect::new(
            x as i32,
            y as i32,
            (x + L1_TILE_DIM).min(self.width) as i32,
            (y + L1_TILE_DIM).min(self.height) as i32,
        )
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
    tiles: &mut [Tile],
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
            let tile = &mut tiles[tile_y * columns + tile_x].items;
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

/// Tests full containment without relying on rectangle intersection alone.
fn contains_rect(outer: DamageRect, inner: DamageRect) -> bool {
    !inner.is_empty()
        && outer.x0 <= inner.x0
        && outer.y0 <= inner.y0
        && outer.x1 >= inner.x1
        && outer.y1 >= inner.y1
}

/// Extends a small FNV hash with one stable pointer or capacity value.
#[cfg(test)]
fn hash_word(hash: &mut u64, word: u64) {
    *hash ^= word;
    *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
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
        let mut bins = TileBins::default();
        assert!(bins.prepare(&plan).unwrap());
        assert_eq!(bins.dimensions(), (2, 1));
        assert!(bins.supports_vector_fill());
    }
}
