// @author kongweiguang

//! Bounded Tier-3 raster tile promotion and reclamation policy.

/// Raster tile width and height in physical pixels.
pub const RASTER_TILE_DIM_PX: u32 = 512;
/// RGBA8 storage required by one raster tile.
pub const RASTER_TILE_BYTES: u64 = 512 * 512 * 4;
/// Hard process-wide budget for active raster tiles.
pub const MAX_RASTER_TILE_BUDGET_BYTES: u64 = 16 * 1024 * 1024;
/// Number of unused frames before a tile is reclaimed.
pub const TILE_IDLE_RECLAIM_FRAMES: u32 = 120;
/// Minimum stable vector path count required for raster promotion.
pub const TILE_PROMOTE_MIN_VECTOR_PATHS: u32 = 2_000;
/// Minimum consecutive scroll frames required for raster promotion.
pub const TILE_PROMOTE_MIN_SCROLL_FRAMES: u8 = 2;

/// Stable identity for one container tile at one normalized scale factor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TileKey {
    container_id: u64,
    tile_x: i32,
    tile_y: i32,
    scale_bits: u32,
}

impl TileKey {
    /// Creates a tile identity and canonicalizes both signed zero representations.
    #[must_use]
    pub const fn new(container_id: u64, tile_x: i32, tile_y: i32, scale_factor: f32) -> Self {
        let scale_bits = if scale_factor == 0.0 {
            0.0_f32.to_bits()
        } else {
            scale_factor.to_bits()
        };
        Self {
            container_id,
            tile_x,
            tile_y,
            scale_bits,
        }
    }

    /// Returns the owning container identity.
    #[must_use]
    pub const fn container_id(self) -> u64 {
        self.container_id
    }

    /// Returns the horizontal tile coordinate.
    #[must_use]
    pub const fn tile_x(self) -> i32 {
        self.tile_x
    }

    /// Returns the vertical tile coordinate.
    #[must_use]
    pub const fn tile_y(self) -> i32 {
        self.tile_y
    }

    /// Returns the canonical scale factor bits used by equality and hashing.
    #[must_use]
    pub const fn scale_bits(self) -> u32 {
        self.scale_bits
    }

    /// Returns the scale factor represented by this key.
    #[must_use]
    pub const fn scale_factor(self) -> f32 {
        f32::from_bits(self.scale_bits)
    }
}

/// Immutable facts used to decide tile promotion, retention, and reclamation.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TilePolicyInput<'a> {
    container_id: u64,
    scale_bits: u32,
    frame_index: u64,
    stable_vector_paths: u32,
    external_surface: bool,
    consecutive_scroll_frames: u8,
    visible_tiles: &'a [TileKey],
    scrolling: bool,
}

impl<'a> TilePolicyInput<'a> {
    /// Creates an input for one container and canonicalizes signed zero in the scale.
    #[must_use]
    pub const fn new(container_id: u64, scale_factor: f32, frame_index: u64) -> Self {
        let scale_bits = if scale_factor == 0.0 {
            0.0_f32.to_bits()
        } else {
            scale_factor.to_bits()
        };
        Self {
            container_id,
            scale_bits,
            frame_index,
            stable_vector_paths: 0,
            external_surface: false,
            consecutive_scroll_frames: 0,
            visible_tiles: &[],
            scrolling: false,
        }
    }

    /// Supplies the stable expensive vector path count.
    #[must_use]
    pub const fn with_stable_vector_paths(mut self, count: u32) -> Self {
        self.stable_vector_paths = count;
        self
    }

    /// Declares whether the container contains content that cannot be captured in a tile.
    #[must_use]
    pub const fn with_external_surface(mut self, value: bool) -> Self {
        self.external_surface = value;
        self
    }

    /// Supplies the current consecutive scroll frame count.
    #[must_use]
    pub const fn with_consecutive_scroll_frames(mut self, count: u8) -> Self {
        self.consecutive_scroll_frames = count;
        self
    }

    /// Supplies the tile keys currently intersecting the container viewport.
    #[must_use]
    pub const fn with_visible_tiles(mut self, tiles: &'a [TileKey]) -> Self {
        self.visible_tiles = tiles;
        self
    }

    /// Declares whether this frame is still actively scrolling.
    #[must_use]
    pub const fn with_scrolling(mut self, value: bool) -> Self {
        self.scrolling = value;
        self
    }

    /// Returns the container identity.
    #[must_use]
    pub const fn container_id(self) -> u64 {
        self.container_id
    }

    /// Returns the canonical scale factor.
    #[must_use]
    pub const fn scale_factor(self) -> f32 {
        f32::from_bits(self.scale_bits)
    }

    /// Returns the frame number used for age calculations.
    #[must_use]
    pub const fn frame_index(self) -> u64 {
        self.frame_index
    }

    /// Returns the stable vector path count.
    #[must_use]
    pub const fn stable_vector_paths(self) -> u32 {
        self.stable_vector_paths
    }

    /// Returns whether an external surface is present.
    #[must_use]
    pub const fn has_external_surface(self) -> bool {
        self.external_surface
    }

    /// Returns the consecutive scroll frame count.
    #[must_use]
    pub const fn consecutive_scroll_frames(self) -> u8 {
        self.consecutive_scroll_frames
    }

    /// Returns the visible tile slice.
    #[must_use]
    pub const fn visible_tiles(self) -> &'a [TileKey] {
        self.visible_tiles
    }

    /// Returns whether scrolling is active in this frame.
    #[must_use]
    pub const fn is_scrolling(self) -> bool {
        self.scrolling
    }
}

/// One resource lifecycle change requested by the tile policy.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileAction {
    /// Allocate one 512 by 512 RGBA8 raster tile.
    Acquire { key: TileKey, bytes: u64 },
    /// Keep an existing visible tile resident.
    Retain { key: TileKey },
    /// Release an existing tile before its storage is reused.
    Evict { key: TileKey, bytes: u64 },
}

#[derive(Clone, Copy, Debug)]
struct ActiveTile {
    key: TileKey,
    last_used_frame: u64,
    use_order: u64,
}

/// Stateful 16 MiB tile budget with deterministic least-recently-used eviction.
#[derive(Clone, Debug, Default)]
pub struct TilePolicy {
    active: Vec<ActiveTile>,
    active_bytes: u64,
    scale_bits: Option<u32>,
    next_use_order: u64,
}

mod policy;

#[cfg(test)]
#[path = "tile_policy/tests.rs"]
mod tests;
