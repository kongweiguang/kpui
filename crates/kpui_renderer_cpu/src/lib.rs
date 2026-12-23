// @author kongweiguang

//! Premultiplied software framebuffer, strict scalar oracle, and allocation-stable tiled facade.

#![deny(unsafe_code)]

mod kernel_scalar;
mod kernel_simd;
mod scroll_copy;
mod tile_bin;

#[cfg(test)]
mod tests;

pub use kernel_scalar::{
    ScalarReferenceResources, ScalarRenderError, ScalarSpriteRgba8, render_scalar_reference,
    render_scalar_reference_detailed,
};
pub use kernel_simd::{SimdIsa, detect_simd_isa};
pub use scroll_copy::scroll_copy_shift;

use kpui_render::RenderError;
use kpui_scene::{DamageRect, FramePlan};
use kpui_types::Color;

/// Tile edge length in physical pixels for the optimized CPU backend.
pub const L1_TILE_DIM: usize = 64;

/// Working-set size of one 64x64 premultiplied RGBA8 tile.
pub const L1_TILE_BYTES: usize = L1_TILE_DIM * L1_TILE_DIM * 4;

pub(crate) const MAX_RASTER_DIM: u32 = 16_384;

const _: () = assert!(L1_TILE_BYTES == 16 * 1024);

/// Premultiplied sRGB RGBA8 offscreen software framebuffer snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaBuffer {
    width: u32,
    height: u32,
    bytes: Vec<u8>,
}

impl RgbaBuffer {
    /// Allocates a framebuffer filled with the supplied premultiplied clear color.
    pub fn new(width: u32, height: u32, clear: Color) -> Result<Self, RenderError> {
        Self::try_new(width, height, clear).map_err(RenderError::from)
    }

    /// Allocates a checked framebuffer while retaining scalar-specific failure information.
    pub(crate) fn try_new(
        width: u32,
        height: u32,
        clear: Color,
    ) -> Result<Self, ScalarRenderError> {
        let mut buffer = Self::empty();
        buffer.ensure_dimensions(width, height)?;
        buffer.clear_rect(DamageRect::new(0, 0, width as i32, height as i32), clear);
        Ok(buffer)
    }

    /// Creates empty reusable storage for a pooled offscreen layer.
    pub(crate) fn empty() -> Self {
        Self {
            width: 0,
            height: 0,
            bytes: Vec::new(),
        }
    }

    /// Resizes storage only when needed and preserves capacity across same-sized frames.
    pub(crate) fn ensure_dimensions(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<(), ScalarRenderError> {
        if width == 0 || height == 0 || width > MAX_RASTER_DIM || height > MAX_RASTER_DIM {
            return Err(ScalarRenderError::InvalidViewport);
        }
        let byte_len = usize::try_from(width)
            .ok()
            .and_then(|w| usize::try_from(height).ok().and_then(|h| w.checked_mul(h)))
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(ScalarRenderError::Overflow)?;
        if byte_len > self.bytes.len() {
            self.bytes
                .try_reserve_exact(byte_len - self.bytes.len())
                .map_err(|_| ScalarRenderError::Overflow)?;
        }
        self.bytes.resize(byte_len, 0);
        self.width = width;
        self.height = height;
        Ok(())
    }

    /// Clears only the intersection of one damage rectangle and the framebuffer.
    pub(crate) fn clear_rect(&mut self, rect: DamageRect, clear: Color) {
        let x0 = rect.x0.max(0).min(self.width as i32) as usize;
        let y0 = rect.y0.max(0).min(self.height as i32) as usize;
        let x1 = rect.x1.max(0).min(self.width as i32) as usize;
        let y1 = rect.y1.max(0).min(self.height as i32) as usize;
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let rgba = clear.to_rgba8_premul();
        let stride = self.width as usize * 4;
        for y in y0..y1 {
            let start = y * stride + x0 * 4;
            let end = y * stride + x1 * 4;
            for pixel in self.bytes[start..end].chunks_exact_mut(4) {
                pixel.copy_from_slice(&rgba);
            }
        }
    }

    /// Returns the framebuffer width in physical pixels.
    #[inline]
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Returns the framebuffer height in physical pixels.
    #[inline]
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Returns row-major premultiplied RGBA8 bytes.
    #[inline]
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Reads a premultiplied pixel at `(x, y)`, or returns `None` outside the viewport.
    #[must_use]
    pub fn pixel(&self, x: u32, y: u32) -> Option<Color> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let index = (y as usize * self.width as usize + x as usize) * 4;
        let rgba = self.bytes.get(index..index + 4)?;
        Some(Color::from_rgba8_premul(rgba[0], rgba[1], rgba[2], rgba[3]))
    }

    /// Exposes mutable pixels to safe kernels in this crate.
    pub(crate) fn bytes_mut(&mut self) -> &mut [u8] {
        &mut self.bytes
    }
}

/// Safe renderer facade with reusable frame, tile-bin, and scalar layer pools.
#[derive(Debug)]
pub struct CpuTileRenderer {
    framebuffer: RgbaBuffer,
    tile_bins: tile_bin::TileBins,
    scalar_state: kernel_scalar::RenderState,
    isa: SimdIsa,
    last_culled_primitives: usize,
    last_dirty_tile_count: usize,
}

impl CpuTileRenderer {
    /// Creates a checked software framebuffer and selects the best supported SIMD ISA.
    pub fn new(width: u32, height: u32, clear: Color) -> Result<Self, RenderError> {
        Ok(Self {
            framebuffer: RgbaBuffer::new(width, height, clear)?,
            tile_bins: tile_bin::TileBins::default(),
            scalar_state: kernel_scalar::RenderState::default(),
            isa: detect_simd_isa(),
            last_culled_primitives: 0,
            last_dirty_tile_count: 0,
        })
    }

    /// Renders a complete frame while reusing all storage acquired during warmup.
    pub fn render_frame(
        &mut self,
        plan: &FramePlan,
        resources: &ScalarReferenceResources<'_>,
    ) -> Result<&RgbaBuffer, ScalarRenderError> {
        let (width, height) = checked_frame_dimensions(plan)?;
        self.framebuffer.ensure_dimensions(width, height)?;
        let full = DamageRect::new(0, 0, width as i32, height as i32);
        self.render_damage(plan, resources, &[full])?;
        Ok(&self.framebuffer)
    }

    /// Copies overlap-safe pixels and rasterizes only the newly exposed strips.
    pub fn render_with_scroll_delta(
        &mut self,
        plan: &FramePlan,
        resources: &ScalarReferenceResources<'_>,
        dx: i32,
        dy: i32,
    ) -> Result<&RgbaBuffer, ScalarRenderError> {
        let (width, height) = checked_frame_dimensions(plan)?;
        let same_size = self.framebuffer.width() == width && self.framebuffer.height() == height;
        self.framebuffer.ensure_dimensions(width, height)?;
        if !same_size || (dx == 0 && dy == 0) {
            let full = DamageRect::new(0, 0, width as i32, height as i32);
            self.render_damage(plan, resources, &[full])?;
            return Ok(&self.framebuffer);
        }
        let strips: SmallDamage = scroll_copy_shift(&mut self.framebuffer, dx, dy).into();
        if strips.len == 0 {
            return Ok(&self.framebuffer);
        }
        self.render_damage(plan, resources, &strips.rects[..strips.len])?;
        Ok(&self.framebuffer)
    }

    /// Chooses tiled fills when valid and otherwise executes the reusable strict scalar workspace.
    fn render_damage(
        &mut self,
        plan: &FramePlan,
        resources: &ScalarReferenceResources<'_>,
        damage: &[DamageRect],
    ) -> Result<(), ScalarRenderError> {
        self.last_culled_primitives = 0;
        self.last_dirty_tile_count = self.tile_bins.dirty_tile_count(plan, damage)?;
        let represented = self.tile_bins.prepare(plan)?;
        if represented {
            self.last_culled_primitives = self.tile_bins.culled_primitive_count();
            if self.tile_bins.supports_vector_fill() {
                for rect in damage {
                    self.framebuffer.clear_rect(*rect, plan.clear_color());
                }
                self.last_culled_primitives =
                    self.tile_bins
                        .rasterize(&mut self.framebuffer, self.isa, damage);
                return Ok(());
            }
        }
        kernel_scalar::render_into(
            plan,
            resources,
            &mut self.framebuffer,
            &mut self.scalar_state,
            damage,
        )
    }

    /// Returns the runtime-selected vector instruction set.
    #[must_use]
    pub const fn isa(&self) -> SimdIsa {
        self.isa
    }

    /// Returns the most recently rendered framebuffer.
    #[must_use]
    pub const fn framebuffer(&self) -> &RgbaBuffer {
        &self.framebuffer
    }

    /// Returns the number of tile-local primitive references removed by opaque early-out.
    #[must_use]
    pub const fn last_culled_primitives(&self) -> usize {
        self.last_culled_primitives
    }

    /// Returns how many 64x64 tiles intersected the most recent frame damage.
    #[must_use]
    pub const fn last_dirty_tile_count(&self) -> usize {
        self.last_dirty_tile_count
    }

    #[cfg(test)]
    /// Creates a renderer with a requested test ISA; unavailable hardware safely uses scalar.
    pub(crate) fn with_test_isa(width: u32, height: u32, clear: Color, isa: SimdIsa) -> Self {
        let selected = if isa == detect_simd_isa() || isa == SimdIsa::Scalar {
            isa
        } else {
            SimdIsa::Scalar
        };
        Self {
            framebuffer: RgbaBuffer::new(width, height, clear).unwrap(),
            tile_bins: tile_bin::TileBins::default(),
            scalar_state: kernel_scalar::RenderState::default(),
            isa: selected,
            last_culled_primitives: 0,
            last_dirty_tile_count: 0,
        }
    }

    #[cfg(test)]
    /// Captures reusable pointer and capacity identities without allocating test scratch.
    pub(crate) fn storage_snapshot(&self) -> RendererStorageSnapshot {
        RendererStorageSnapshot {
            framebuffer_ptr: self.framebuffer.bytes.as_ptr() as usize,
            framebuffer_capacity: self.framebuffer.bytes.capacity(),
            tile_bins: self.tile_bins.pool_fingerprint(),
            scalar: self.scalar_state.pool_fingerprint(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg(test)]
pub(crate) struct RendererStorageSnapshot {
    framebuffer_ptr: usize,
    framebuffer_capacity: usize,
    tile_bins: u64,
    scalar: u64,
}

/// Stores two non-overlapping exposed rectangles without heap allocation.
struct SmallDamage {
    rects: [DamageRect; 2],
    len: usize,
}

impl From<[Option<DamageRect>; 2]> for SmallDamage {
    /// Packs present damage strips into a fixed-size stack value.
    fn from(damage: [Option<DamageRect>; 2]) -> Self {
        let mut result = Self {
            rects: [DamageRect::new(0, 0, 0, 0); 2],
            len: 0,
        };
        for rect in damage.into_iter().flatten() {
            result.rects[result.len] = rect;
            result.len += 1;
        }
        result
    }
}

/// Converts a frame viewport to checked CPU raster dimensions.
fn checked_frame_dimensions(plan: &FramePlan) -> Result<(u32, u32), ScalarRenderError> {
    let viewport = plan.viewport();
    let width = u32::try_from(viewport.width.0).map_err(|_| ScalarRenderError::InvalidViewport)?;
    let height =
        u32::try_from(viewport.height.0).map_err(|_| ScalarRenderError::InvalidViewport)?;
    if width == 0 || height == 0 || width > MAX_RASTER_DIM || height > MAX_RASTER_DIM {
        return Err(ScalarRenderError::InvalidViewport);
    }
    Ok((width, height))
}
