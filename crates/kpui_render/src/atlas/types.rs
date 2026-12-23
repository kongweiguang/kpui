// @author kongweiguang

//! Public atlas value types and private page storage records.

use super::dirty::AtlasPageState;
use crate::{DeviceGeneration, RenderError, ResourceLease};
use kpui_types::GlyphCacheId;

/// Physical edge length shared by R8 and premultiplied color atlas pages.
pub const ATLAS_PAGE_SIDE: u16 = 512;
/// Bytes in one 512×512 linear R8 grayscale/ClearType page.
pub const R8_PAGE_BYTES: u64 = 512 * 512;
/// Bytes in one 512×512 premultiplied RGBA8 color page.
pub const COLOR_PAGE_BYTES: u64 = R8_PAGE_BYTES * 4;

/// Stable slot index of one physical atlas page.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct AtlasPageId(pub(super) u32);

impl AtlasPageId {
    /// Returns the zero-based physical page slot.
    #[must_use]
    pub const fn index(self) -> u32 {
        self.0
    }
}

/// Physical page encoding; ClearType coverage uses linear `R8_UNORM`, never sRGB decode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtlasPageFormat {
    /// Linear single-channel coverage page shared by grayscale and ClearType glyphs.
    R8Unorm,
    /// Premultiplied sRGB color glyph storage in `RGBA8_UNORM`.
    Rgba8UnormPremultipliedSrgb,
}

/// Resolved physical placement for one logical glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlyphLocation {
    pub(super) page_id: AtlasPageId,
    pub(super) page_generation: u64,
    pub(super) device_generation: DeviceGeneration,
    pub(super) x_texel: u16,
    pub(super) y_px: u16,
    pub(super) logical_width_px: u16,
    pub(super) height_px: u16,
    pub(super) storage_width_texels: u16,
    pub(super) format: AtlasPageFormat,
    pub(super) mode: GlyphMode,
}

impl GlyphLocation {
    /// Physical page identity.
    #[must_use]
    pub const fn page_id(self) -> AtlasPageId {
        self.page_id
    }
    /// Generation used to detect physical page reuse.
    #[must_use]
    pub const fn page_generation(self) -> u64 {
        self.page_generation
    }
    /// Device generation used to detect reset-stale instances.
    #[must_use]
    pub const fn device_generation(self) -> DeviceGeneration {
        self.device_generation
    }
    /// Left texture coordinate in texels.
    #[must_use]
    pub const fn x_texel(self) -> u16 {
        self.x_texel
    }
    /// Top texture coordinate in pixels.
    #[must_use]
    pub const fn y_px(self) -> u16 {
        self.y_px
    }
    /// Logical glyph width in pixels.
    #[must_use]
    pub const fn logical_width_px(self) -> u16 {
        self.logical_width_px
    }
    /// Glyph height in pixels.
    #[must_use]
    pub const fn height_px(self) -> u16 {
        self.height_px
    }
    /// Stored width in texels; ClearType is exactly three times logical width.
    #[must_use]
    pub const fn storage_width_texels(self) -> u16 {
        self.storage_width_texels
    }
    /// Page format.
    #[must_use]
    pub const fn format(self) -> AtlasPageFormat {
        self.format
    }
    /// Selected glyph pipeline mode after eligibility checks.
    #[must_use]
    pub const fn mode(self) -> GlyphMode {
        self.mode
    }
}

/// Resolved glyph pipeline; translucent targets always use `MonoGlyph`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlyphMode {
    /// Premultiplied grayscale glyph path.
    MonoGlyph,
    /// RGB linear coverage path with opaque destination alpha lock.
    ClearTypeGlyph,
    /// Premultiplied sRGB color image path.
    ColorSprite,
}

/// Invalid raster data, page capacity, or ledger conditions.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtlasError {
    /// Empty bitmap or a byte count that does not match dimensions and pixel format.
    InvalidBitmap,
    /// A glyph does not fit inside the fixed 512×512 page.
    GlyphTooLarge,
    /// Budget cannot fit a page and no eligible page can be retired.
    BudgetExhausted,
    /// Every page that could satisfy the request is pinned or still in GPU flight.
    AllPagesPinned,
    /// Page, generation, or clock identifier space exhausted.
    IdentifierExhausted,
    /// Ledger rejected a page operation.
    Ledger(RenderError),
}

impl From<RenderError> for AtlasError {
    fn from(error: RenderError) -> Self {
        Self::Ledger(error)
    }
}

impl From<AtlasError> for RenderError {
    fn from(error: AtlasError) -> Self {
        match error {
            AtlasError::Ledger(error) => error,
            AtlasError::InvalidBitmap => Self::AtlasFailure("invalid glyph bitmap"),
            AtlasError::GlyphTooLarge => Self::AtlasFailure("glyph exceeds 512x512 atlas page"),
            AtlasError::BudgetExhausted => Self::AtlasFailure("atlas memory budget exhausted"),
            AtlasError::AllPagesPinned => {
                Self::AtlasFailure("all eligible atlas pages are pinned or in flight")
            }
            AtlasError::IdentifierExhausted => {
                Self::AtlasFailure("atlas page identifier space exhausted")
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PageKind {
    Coverage,
    Color,
}

#[derive(Debug)]
pub(super) struct Page {
    pub(super) kind: PageKind,
    pub(super) lease: ResourceLease,
    pub(super) bytes: u64,
    pub(super) state: AtlasPageState,
    pub(super) staging: Vec<u8>,
    pub(super) cursor_x: u16,
    pub(super) cursor_y: u16,
    pub(super) row_height: u16,
    pub(super) last_used: u64,
}

#[derive(Debug)]
pub(super) struct PageSlot {
    pub(super) generation: u64,
    pub(super) retired: bool,
    pub(super) page: Option<Page>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct CacheEntry {
    pub(super) location: GlyphLocation,
}

/// Logical glyph identity map used by the atlas cache.
pub(super) type GlyphMap = std::collections::HashMap<GlyphCacheId, CacheEntry>;
