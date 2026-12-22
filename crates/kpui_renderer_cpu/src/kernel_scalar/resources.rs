// @author kongweiguang

//! Borrowed glyph, sprite, and rounded-clip inputs for scalar frame rendering.

use std::collections::HashMap;

use kpui_scene::ClipRecord;
use kpui_text::{GlyphBitmap, GlyphPixelFormat};
use kpui_types::{AssetId, ClipId, GlyphCacheId};

use super::ScalarRenderError;

/// Validated view of a premultiplied row-major `RGBA8` sprite image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScalarSpriteRgba8<'a> {
    width: u32,
    height: u32,
    pixels: &'a [u8],
}

impl<'a> ScalarSpriteRgba8<'a> {
    /// Creates a sprite view after checking nonzero dimensions and the exact byte length.
    pub fn new(
        width: u32,
        height: u32,
        premultiplied_rgba8: &'a [u8],
    ) -> Result<Self, ScalarRenderError> {
        let expected = usize::try_from(width)
            .ok()
            .and_then(|w| usize::try_from(height).ok().and_then(|h| w.checked_mul(h)))
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(ScalarRenderError::Overflow)?;
        if width == 0 || height == 0 || premultiplied_rgba8.len() != expected {
            return Err(ScalarRenderError::Overflow);
        }
        Ok(Self {
            width,
            height,
            pixels: premultiplied_rgba8,
        })
    }

    /// Returns the source image width in physical pixels.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Returns the source image height in physical pixels.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Returns premultiplied row-major `RGBA8` image bytes.
    #[must_use]
    pub const fn pixels(&self) -> &'a [u8] {
        self.pixels
    }

    /// Reads one source pixel and restores the premultiplication invariant at the boundary.
    pub(super) fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let index = (y as usize * self.width as usize + x as usize) * 4;
        let rgba = self.pixels.get(index..index + 4)?;
        let alpha = rgba[3];
        Some([
            rgba[0].min(alpha),
            rgba[1].min(alpha),
            rgba[2].min(alpha),
            alpha,
        ])
    }
}

/// Optional lookup tables consumed by `render_scalar_reference_detailed`.
#[derive(Clone, Copy, Debug, Default)]
pub struct ScalarReferenceResources<'a> {
    clip_records: Option<&'a [ClipRecord]>,
    glyphs: Option<&'a HashMap<GlyphCacheId, GlyphBitmap>>,
    sprites: Option<&'a HashMap<AssetId, ScalarSpriteRgba8<'a>>>,
}

impl<'a> ScalarReferenceResources<'a> {
    /// Creates an empty resource set; missing typed resources fail when referenced by a draw.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            clip_records: None,
            glyphs: None,
            sprites: None,
        }
    }

    /// Adds rounded clip records using the same `ClipId(1) -> records[0]` indexing as `ClipTable`.
    #[must_use]
    pub const fn with_clip_records(mut self, records: &'a [ClipRecord]) -> Self {
        self.clip_records = Some(records);
        self
    }

    /// Adds glyph bitmaps indexed by `GlyphCacheId`; their format identifies grayscale or RGB coverage.
    #[must_use]
    pub const fn with_glyphs(mut self, glyphs: &'a HashMap<GlyphCacheId, GlyphBitmap>) -> Self {
        self.glyphs = Some(glyphs);
        self
    }

    /// Adds validated premultiplied `RGBA8` sprites indexed by `AssetId`.
    #[must_use]
    pub const fn with_sprites(
        mut self,
        sprites: &'a HashMap<AssetId, ScalarSpriteRgba8<'a>>,
    ) -> Self {
        self.sprites = Some(sprites);
        self
    }

    /// Looks up an optional rounded clip record for a nonzero `ClipId`.
    #[must_use]
    pub fn clip_record(&self, id: ClipId) -> Option<ClipRecord> {
        id.0.checked_sub(1)
            .and_then(|index| self.clip_records?.get(index as usize))
            .copied()
    }

    /// Looks up a glyph bitmap and preserves its `Grayscale8` or linear `ClearTypeRgb8` layout.
    #[must_use]
    pub fn glyph_bitmap(&self, id: GlyphCacheId) -> Option<&GlyphBitmap> {
        self.glyphs?.get(&id)
    }

    /// Returns glyph format, dimensions, and packed coverage bytes for an existing cache ID.
    #[must_use]
    pub fn glyph_coverage(&self, id: GlyphCacheId) -> Option<(GlyphPixelFormat, u16, u16, &[u8])> {
        let bitmap = self.glyph_bitmap(id)?;
        Some((
            bitmap.pixel_format(),
            bitmap.width_px(),
            bitmap.height_px(),
            bitmap.coverage(),
        ))
    }

    /// Looks up the validated premultiplied sprite image for an asset ID.
    #[must_use]
    pub fn sprite(&self, id: AssetId) -> Option<&ScalarSpriteRgba8<'a>> {
        self.sprites?.get(&id)
    }
}
