// @author kongweiguang

//! Canonical premultiplied `sRGB` `RGBA8` color representation and shared GPU/CPU blend vector encoding.
//!
//! ## Normative Premultiplied `sRGB` Pipeline
//! 1. **Input encoding**: straight input `(r, g, b, a)` uses `sRGB` gamma-space `0..=255` byte channels.
//! 2. **Premultiplication**: exact integer rounding `c_premul = (c * a + 127) / 255` on construction, enforcing the invariant `c_premul <= a`.
//! 3. **Memory layout**: `Color(u32)` encodes `[R, G, B, A]` from least-significant to most-significant byte.
//! 4. **Compositing & output**: `Direct3D` (`ONE, INV_SRC_ALPHA`) and the `64x64` SIMD CPU `DIBSection` backend share the same premultiplied
//!    `Source-Over` equation `out = src + dst * (1 - src_a)`; `BGRA8` targets convert losslessly via `to_bgra8_premul_u32`.

/// Compact premultiplied `sRGB` `RGBA8` color (4 bytes, encoding R, G, B, A from LSB to MSB).
///
/// Design constraint: premultiply and clamp channels at construction so GPU shaders and CPU SIMD tile blending share one branchless formula.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Color(pub u32);

impl Color {
    /// Fully transparent zero color constant.
    pub const TRANSPARENT: Self = Self(0);
    /// Opaque pure black constant.
    pub const BLACK: Self = Self::from_rgba8_unpremultiplied(0, 0, 0, 255);
    /// Opaque pure white constant.
    pub const WHITE: Self = Self::from_rgba8_unpremultiplied(255, 255, 255, 255);

    /// Constructs a premultiplied color from straight (unpremultiplied) `sRGB` `RGBA8` using integer rounding to avoid float overhead.
    #[inline]
    #[must_use]
    pub const fn from_rgba8_unpremultiplied(r: u8, g: u8, b: u8, a: u8) -> Self {
        let a16 = a as u16;
        let pr = ((r as u16 * a16 + 127) / 255) as u32;
        let pg = ((g as u16 * a16 + 127) / 255) as u32;
        let pb = ((b as u16 * a16 + 127) / 255) as u32;
        Self(pr | (pg << 8) | (pb << 16) | ((a as u32) << 24))
    }

    /// Constructs a color from already premultiplied `sRGB` `RGBA8` channels, clamping RGB to `<= a` to maintain the premultiplication invariant.
    #[inline]
    #[must_use]
    pub const fn from_rgba8_premul(pr: u8, pg: u8, pb: u8, a: u8) -> Self {
        let cr = if pr > a { a } else { pr } as u32;
        let cg = if pg > a { a } else { pg } as u32;
        let cb = if pb > a { a } else { pb } as u32;
        Self(cr | (cg << 8) | (cb << 16) | ((a as u32) << 24))
    }

    /// Unpacks into premultiplied bytes `[pr, pg, pb, a]`.
    #[inline]
    #[must_use]
    pub const fn to_rgba8_premul(self) -> [u8; 4] {
        [
            (self.0 & 0xFF) as u8,
            ((self.0 >> 8) & 0xFF) as u8,
            ((self.0 >> 16) & 0xFF) as u8,
            ((self.0 >> 24) & 0xFF) as u8,
        ]
    }

    /// Converts to a little-endian premultiplied `BGRA8` `u32` (`B, G, R, A` from LSB to MSB)
    /// for direct alignment with `Win32` `DIBSection` buffers and `DXGI_FORMAT_B8G8R8A8_UNORM` reference vectors.
    #[inline]
    #[must_use]
    pub const fn to_bgra8_premul_u32(self) -> u32 {
        let [r, g, b, a] = self.to_rgba8_premul();
        (b as u32) | ((g as u32) << 8) | ((r as u32) << 16) | ((a as u32) << 24)
    }

    /// Extracts the premultiplied alpha byte.
    #[inline]
    #[must_use]
    pub const fn alpha(self) -> u8 {
        (self.0 >> 24) as u8
    }

    /// Returns whether the pixel is fully opaque (`alpha == 255`), enabling occlusion culling and skipping background reads.
    #[inline]
    #[must_use]
    pub const fn is_opaque(self) -> bool {
        self.alpha() == 255
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn premultiplied_rgba_and_bgra_reference_vectors_match() {
        let half_red = Color::from_rgba8_unpremultiplied(200, 100, 50, 128);
        assert_eq!(half_red.to_rgba8_premul(), [100, 50, 25, 128]);
        assert!(!half_red.is_opaque());

        let bgra = half_red.to_bgra8_premul_u32();
        assert_eq!(bgra.to_le_bytes(), [25, 50, 100, 128]);

        // Clamping preserves premultiplied channel <= alpha invariant
        let clamped = Color::from_rgba8_premul(250, 10, 0, 100);
        assert_eq!(clamped.to_rgba8_premul(), [100, 10, 0, 100]);
    }
}
