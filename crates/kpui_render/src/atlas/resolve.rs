// @author kongweiguang

//! Glyph resolution, cached-chunk pinning, and device-generation invalidation.

use super::types::{
    ATLAS_PAGE_SIDE, AtlasError, AtlasPageFormat, CacheEntry, GlyphLocation, GlyphMode, Page,
    PageKind,
};
use super::{GlyphAtlas, MAX_ATLAS_STAGING_BYTES, packing::collapse_cleartype};
use crate::FrameResources;
use kpui_text::{GlyphBitmap, GlyphPixelFormat};
use kpui_types::GlyphCacheId;

struct GlyphUpload<'a> {
    glyph: GlyphCacheId,
    kind: PageKind,
    mode: GlyphMode,
    logical_width: u16,
    height: u16,
    storage_width: u16,
    pixels: &'a [u8],
}

impl<'a> GlyphAtlas<'a> {
    /// Resolves a grayscale or ClearType glyph and pins its page before returning.
    pub fn resolve_glyph(
        &mut self,
        glyph: GlyphCacheId,
        bitmap: &GlyphBitmap,
        opaque_untransformed_target: bool,
        resources: &mut FrameResources<'_>,
    ) -> Result<GlyphLocation, AtlasError> {
        if bitmap.pixel_format() == GlyphPixelFormat::ClearTypeRgb8 && !opaque_untransformed_target
        {
            let pixels = collapse_cleartype(bitmap.coverage())?;
            return self.resolve_bytes(
                GlyphUpload {
                    glyph,
                    kind: PageKind::Coverage,
                    mode: GlyphMode::MonoGlyph,
                    logical_width: bitmap.width_px(),
                    height: bitmap.height_px(),
                    storage_width: bitmap.width_px(),
                    pixels: &pixels,
                },
                resources,
            );
        }
        let (mode, storage_width) = match bitmap.pixel_format() {
            GlyphPixelFormat::Grayscale8 => (GlyphMode::MonoGlyph, bitmap.width_px()),
            GlyphPixelFormat::ClearTypeRgb8 => (
                GlyphMode::ClearTypeGlyph,
                bitmap
                    .width_px()
                    .checked_mul(3)
                    .ok_or(AtlasError::GlyphTooLarge)?,
            ),
            _ => return Err(AtlasError::InvalidBitmap),
        };
        self.resolve_bytes(
            GlyphUpload {
                glyph,
                kind: PageKind::Coverage,
                mode,
                logical_width: bitmap.width_px(),
                height: bitmap.height_px(),
                storage_width,
                pixels: bitmap.coverage(),
            },
            resources,
        )
    }

    /// Resolves premultiplied sRGB RGBA8 color data and lazily allocates the first color page.
    pub fn resolve_color_glyph(
        &mut self,
        glyph: GlyphCacheId,
        width: u16,
        height: u16,
        rgba_premultiplied_srgb: &[u8],
        resources: &mut FrameResources<'_>,
    ) -> Result<GlyphLocation, AtlasError> {
        let expected = usize::from(width)
            .checked_mul(usize::from(height))
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(AtlasError::InvalidBitmap)?;
        let invalid_premultiplication = rgba_premultiplied_srgb
            .chunks_exact(4)
            .any(|pixel| pixel[0] > pixel[3] || pixel[1] > pixel[3] || pixel[2] > pixel[3]);
        if width == 0
            || height == 0
            || expected != rgba_premultiplied_srgb.len()
            || invalid_premultiplication
        {
            return Err(AtlasError::InvalidBitmap);
        }
        self.resolve_bytes(
            GlyphUpload {
                glyph,
                kind: PageKind::Color,
                mode: GlyphMode::ColorSprite,
                logical_width: width,
                height,
                storage_width: width,
                pixels: rgba_premultiplied_srgb,
            },
            resources,
        )
    }

    /// Validates cached page generations and pins each unique referenced page on a cache hit.
    pub fn validate_cached_chunk(
        &mut self,
        locations: &[GlyphLocation],
        resources: &mut FrameResources<'_>,
    ) -> Result<bool, AtlasError> {
        self.refresh_device_pages()?;
        let current_device = self.ledger.device_generation();
        if locations.iter().any(|location| {
            !self.location_is_current(*location) || location.device_generation != current_device
        }) {
            return Ok(false);
        }
        self.tick = self
            .tick
            .checked_add(1)
            .ok_or(AtlasError::IdentifierExhausted)?;
        self.seen_pages.clear();
        for location in locations {
            if self.seen_pages.contains(&location.page_id) {
                continue;
            }
            let page = self
                .page(location.page_id)
                .ok_or(AtlasError::InvalidBitmap)?;
            resources.pin_lease(&page.lease)?;
            if let Some(page) = self.pages[location.page_id.0 as usize].page.as_mut() {
                page.last_used = self.tick;
            }
            self.seen_pages.push(location.page_id);
        }
        self.seen_pages.clear();
        Ok(true)
    }

    /// Clears all atlas mappings after the owner advances the ledger's device generation.
    pub fn clear_after_device_loss(&mut self) {
        self.glyphs.clear();
        for slot in &mut self.pages {
            if let Some(page) = slot.page.take() {
                if let Some(next_generation) = slot.generation.checked_add(1) {
                    slot.generation = next_generation;
                    slot.retired = next_generation == u64::MAX;
                } else {
                    slot.retired = true;
                }
                let _ = self.ledger.retire_orphaned(page.lease);
            }
        }
        self.allocated_bytes = 0;
        self.coverage_bytes = 0;
        self.color_bytes = 0;
    }

    /// Resolves and pins a validated upload descriptor before another glyph miss can trigger eviction.
    fn resolve_bytes(
        &mut self,
        upload: GlyphUpload<'_>,
        resources: &mut FrameResources<'_>,
    ) -> Result<GlyphLocation, AtlasError> {
        self.refresh_device_pages()?;
        if !upload.glyph.is_defined()
            || upload.logical_width == 0
            || upload.height == 0
            || upload.storage_width == 0
            || upload.storage_width > ATLAS_PAGE_SIDE
            || upload.height > ATLAS_PAGE_SIDE
        {
            return Err(AtlasError::GlyphTooLarge);
        }
        let channels = if upload.kind == PageKind::Color {
            4usize
        } else {
            1usize
        };
        let expected = usize::from(upload.storage_width)
            .checked_mul(usize::from(upload.height))
            .and_then(|area| area.checked_mul(channels))
            .ok_or(AtlasError::InvalidBitmap)?;
        if expected != upload.pixels.len() {
            return Err(AtlasError::InvalidBitmap);
        }
        self.tick = self
            .tick
            .checked_add(1)
            .ok_or(AtlasError::IdentifierExhausted)?;
        if let Some(cached) = self.glyphs.get(&upload.glyph).copied() {
            if cached.location.mode == upload.mode && self.location_is_current(cached.location) {
                self.pin_location(cached.location, resources)?;
                return Ok(cached.location);
            }
            self.glyphs.remove(&upload.glyph);
        }
        let (page_id, x, y) =
            self.find_or_create_page(upload.kind, upload.storage_width, upload.height)?;
        let page = self.page_mut(page_id).ok_or(AtlasError::InvalidBitmap)?;
        stage_glyph_pixels(
            page,
            x,
            y,
            upload.storage_width,
            upload.height,
            upload.pixels,
        )?;
        let location = GlyphLocation {
            page_id,
            page_generation: self.pages[page_id.0 as usize].generation,
            device_generation: self.ledger.device_generation(),
            x_texel: x,
            y_px: y,
            logical_width_px: upload.logical_width,
            height_px: upload.height,
            storage_width_texels: upload.storage_width,
            format: if upload.kind == PageKind::Color {
                AtlasPageFormat::Rgba8UnormPremultipliedSrgb
            } else {
                AtlasPageFormat::R8Unorm
            },
            mode: upload.mode,
        };
        self.pin_location(location, resources)?;
        self.glyphs.insert(upload.glyph, CacheEntry { location });
        Ok(location)
    }

    /// Pins one location and refreshes its LRU time before returning the resolved instance.
    fn pin_location(
        &mut self,
        location: GlyphLocation,
        resources: &mut FrameResources<'_>,
    ) -> Result<(), AtlasError> {
        let page = self
            .page(location.page_id)
            .ok_or(AtlasError::InvalidBitmap)?;
        resources.pin_lease(&page.lease)?;
        if let Some(page) = self.pages[location.page_id.0 as usize].page.as_mut() {
            page.last_used = self.tick;
        }
        Ok(())
    }

    /// Removes stale device-generation pages and updates all per-format byte counters.
    fn refresh_device_pages(&mut self) -> Result<(), AtlasError> {
        let current = self.ledger.device_generation();
        if !self.pages.iter().any(|slot| {
            slot.page
                .as_ref()
                .is_some_and(|page| page.lease.device_generation() != current)
        }) {
            return Ok(());
        }
        self.glyphs.clear();
        for slot in &mut self.pages {
            let stale = slot
                .page
                .as_ref()
                .is_some_and(|page| page.lease.device_generation() != current);
            if stale && slot.page.is_some() {
                let Some(next_generation) = slot.generation.checked_add(1) else {
                    return Err(AtlasError::IdentifierExhausted);
                };
                if let Some(page) = slot.page.take() {
                    let bytes = page.bytes;
                    self.allocated_bytes = self
                        .allocated_bytes
                        .checked_sub(bytes)
                        .ok_or(AtlasError::InvalidBitmap)?;
                    if page.kind == PageKind::Coverage {
                        self.coverage_bytes = self
                            .coverage_bytes
                            .checked_sub(bytes)
                            .ok_or(AtlasError::InvalidBitmap)?;
                    } else {
                        self.color_bytes = self
                            .color_bytes
                            .checked_sub(bytes)
                            .ok_or(AtlasError::InvalidBitmap)?;
                    }
                    let _ = self.ledger.retire_orphaned(page.lease);
                    slot.generation = next_generation;
                    slot.retired = next_generation == u64::MAX;
                }
            }
        }
        Ok(())
    }
}

fn stage_glyph_pixels(
    page: &mut Page,
    x: u16,
    y: u16,
    width: u16,
    height: u16,
    pixels: &[u8],
) -> Result<(), AtlasError> {
    let format = if page.kind == PageKind::Color {
        AtlasPageFormat::Rgba8UnormPremultipliedSrgb
    } else {
        AtlasPageFormat::R8Unorm
    };
    if page.state.dirty_regions().requires_full_page() {
        page.state
            .require_rebuild()
            .ok_or(AtlasError::IdentifierExhausted)?;
        page.staging.clear();
        return Ok(());
    }
    let Some(next_len) = page.staging.len().checked_add(pixels.len()) else {
        page.state
            .require_rebuild()
            .ok_or(AtlasError::IdentifierExhausted)?;
        page.staging.clear();
        return Ok(());
    };
    if next_len > MAX_ATLAS_STAGING_BYTES {
        page.state
            .require_rebuild()
            .ok_or(AtlasError::IdentifierExhausted)?;
        page.staging.clear();
        return Ok(());
    }
    if page.staging.try_reserve(pixels.len()).is_err() {
        page.state
            .require_rebuild()
            .ok_or(AtlasError::IdentifierExhausted)?;
        page.staging.clear();
        return Ok(());
    }
    let source_offset = page.staging.len();
    page.staging.extend_from_slice(pixels);
    page.state
        .append_glyph(x, y, width, height, source_offset, format)
        .ok_or(AtlasError::IdentifierExhausted)?;
    if page.state.dirty_regions().requires_full_page() {
        page.staging.clear();
    }
    Ok(())
}
