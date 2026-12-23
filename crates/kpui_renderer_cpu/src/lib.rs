// @author kongweiguang

//! Pure software reference framebuffer and the public CPU renderer facade.

#![deny(unsafe_code)]

mod kernel_scalar;

pub use kernel_scalar::{
    ScalarReferenceResources, ScalarRenderError, ScalarSpriteRgba8, render_scalar_reference,
    render_scalar_reference_detailed,
};

use kpui_render::RenderError;
use kpui_types::Color;

/// Tile edge length in physical pixels for the future optimized CPU backend.
pub const L1_TILE_DIM: usize = 64;

/// Working-set size of one `64x64` premultiplied `RGBA8` tile.
pub const L1_TILE_BYTES: usize = L1_TILE_DIM * L1_TILE_DIM * 4;

pub(crate) const MAX_RASTER_DIM: u32 = 16_384;

const _: () = assert!(L1_TILE_BYTES == 16 * 1024);

/// Premultiplied `sRGB` `RGBA8` offscreen software framebuffer snapshot.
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

    /// Returns row-major premultiplied `RGBA8` bytes.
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

    /// Exposes mutable pixels to the safe scalar kernels inside this crate.
    pub(crate) fn bytes_mut(&mut self) -> &mut [u8] {
        &mut self.bytes
    }
}
