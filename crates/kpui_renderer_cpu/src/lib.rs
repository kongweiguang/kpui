// @author kongweiguang

//! Premultiplied software framebuffer, strict scalar oracle, and tiled CPU facade.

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
use kpui_scene::FramePlan;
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
        if width == 0 || height == 0 || width > MAX_RASTER_DIM || height > MAX_RASTER_DIM {
            return Err(ScalarRenderError::InvalidViewport);
        }
        let byte_len = usize::try_from(width)
            .ok()
            .and_then(|w| usize::try_from(height).ok().and_then(|h| w.checked_mul(h)))
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(ScalarRenderError::Overflow)?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(byte_len)
            .map_err(|_| ScalarRenderError::Overflow)?;
        bytes.resize(byte_len, 0);
        let clear = clear.to_rgba8_premul();
        for pixel in bytes.chunks_exact_mut(4) {
            pixel.copy_from_slice(&clear);
        }
        Ok(Self {
            width,
            height,
            bytes,
        })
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

/// Safe renderer facade with the scalar reference as its validation and fallback path.
#[derive(Debug)]
pub struct CpuTileRenderer {
    framebuffer: RgbaBuffer,
    isa: SimdIsa,
    last_culled_primitives: usize,
}

impl CpuTileRenderer {
    /// Creates a checked software framebuffer and selects the best supported SIMD ISA.
    pub fn new(width: u32, height: u32, clear: Color) -> Result<Self, RenderError> {
        Ok(Self {
            framebuffer: RgbaBuffer::new(width, height, clear)?,
            isa: detect_simd_isa(),
            last_culled_primitives: 0,
        })
    }

    /// Renders a complete frame, preserving scalar error semantics for every operation stream.
    pub fn render_frame(
        &mut self,
        plan: &FramePlan,
        resources: &ScalarReferenceResources<'_>,
    ) -> Result<&RgbaBuffer, ScalarRenderError> {
        self.last_culled_primitives = 0;
        if let Some(bins) = tile_bin::TileBins::build(plan)? {
            if bins.supports_vector_fill() {
                let width = u32::try_from(plan.viewport().width.0)
                    .map_err(|_| ScalarRenderError::InvalidViewport)?;
                let height = u32::try_from(plan.viewport().height.0)
                    .map_err(|_| ScalarRenderError::InvalidViewport)?;
                let mut tiled = RgbaBuffer::try_new(width, height, plan.clear_color())?;
                self.last_culled_primitives = bins.rasterize(&mut tiled, self.isa);
                self.framebuffer = tiled;
                return Ok(&self.framebuffer);
            }
            self.last_culled_primitives = bins.culled_primitive_count();
        }
        self.framebuffer = render_scalar_reference_detailed(plan, resources)?;
        Ok(&self.framebuffer)
    }

    /// Reuses shifted pixels before redrawing the requested frame and exposed edge strips.
    pub fn render_with_scroll_delta(
        &mut self,
        plan: &FramePlan,
        resources: &ScalarReferenceResources<'_>,
        dx: i32,
        dy: i32,
    ) -> Result<&RgbaBuffer, ScalarRenderError> {
        let _exposed = scroll_copy_shift(&mut self.framebuffer, dx, dy);
        self.render_frame(plan, resources)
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
            isa: selected,
            last_culled_primitives: 0,
        }
    }
}
