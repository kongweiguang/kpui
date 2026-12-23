// @author kongweiguang

//! Shadow geometry values, cache results, and the six exclusive memory buckets.

use kpui_types::Px;

/// Hard resident CPU grayscale mask limit for the shadow cache.
pub const MAX_SHADOW_MASK_BYTES: usize = 256 * 1024;
/// Maximum rendered tile edge used by the bounded fallback path.
pub const SHADOW_TILE_EDGE: u32 = 16;
pub(crate) const SHADOW_AA_MARGIN: u32 = 1;
pub(crate) const MAX_SHADOW_SIGMA_PX: f32 = 128.0;
pub(crate) const MAX_SHADOW_SCRATCH_BYTES: usize = 64 * 1024;
pub(crate) const MAX_SHADOW_CACHE_ENTRIES: usize = 64;

/// Primitive Gaussian shadow parameters consumed by the grayscale cache.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowSpec {
    sigma_px: f32,
    offset_px: [f32; 2],
    spread_px: f32,
    corner_radii_px: [f32; 4],
    opacity: f32,
}

impl Default for ShadowSpec {
    fn default() -> Self {
        Self::new(0.0, [0.0, 0.0], 0.0, [0.0; 4], 1.0)
    }
}

impl ShadowSpec {
    /// Creates a finite-convolution specification; lookup validates values before use.
    #[must_use]
    pub const fn new(
        sigma_px: f32,
        offset_px: [f32; 2],
        spread_px: f32,
        corner_radii_px: [f32; 4],
        opacity: f32,
    ) -> Self {
        Self {
            sigma_px,
            offset_px,
            spread_px,
            corner_radii_px,
            opacity,
        }
    }

    /// Replaces the Gaussian standard deviation in physical pixels.
    #[must_use]
    pub const fn with_sigma_px(mut self, sigma_px: f32) -> Self {
        self.sigma_px = sigma_px;
        self
    }

    /// Replaces the translated shadow offset in physical pixels.
    #[must_use]
    pub const fn with_offset_px(mut self, offset_px: [f32; 2]) -> Self {
        self.offset_px = offset_px;
        self
    }

    /// Replaces the signed shape spread in physical pixels.
    #[must_use]
    pub const fn with_spread_px(mut self, spread_px: f32) -> Self {
        self.spread_px = spread_px;
        self
    }

    /// Replaces top-left, top-right, bottom-right, and bottom-left corner radii.
    #[must_use]
    pub const fn with_corner_radii_px(mut self, corner_radii_px: [f32; 4]) -> Self {
        self.corner_radii_px = corner_radii_px;
        self
    }

    /// Replaces grayscale mask opacity in the closed interval `0.0..=1.0`.
    #[must_use]
    pub const fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    /// Returns Gaussian sigma in physical pixels.
    #[must_use]
    pub const fn sigma_px(self) -> f32 {
        self.sigma_px
    }

    /// Returns the physical X and Y offset.
    #[must_use]
    pub const fn offset_px(self) -> [f32; 2] {
        self.offset_px
    }

    /// Returns signed shape spread in physical pixels.
    #[must_use]
    pub const fn spread_px(self) -> f32 {
        self.spread_px
    }

    /// Returns the four physical corner radii.
    #[must_use]
    pub const fn corner_radii_px(self) -> [f32; 4] {
        self.corner_radii_px
    }

    /// Returns mask opacity.
    #[must_use]
    pub const fn opacity(self) -> f32 {
        self.opacity
    }
}

/// Geometry for one physical rounded rectangle shadow mask.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowGeometry {
    width: u32,
    height: u32,
    corner_radius: Px,
}

impl ShadowGeometry {
    /// Creates a non-empty physical target with a finite non-negative corner radius.
    pub fn new(width: u32, height: u32, corner_radius: Px) -> Result<Self, ShadowError> {
        if width == 0 || height == 0 || !corner_radius.0.is_finite() || corner_radius.0 < 0.0 {
            return Err(ShadowError::InvalidGeometry);
        }
        Ok(Self {
            width,
            height,
            corner_radius: Px(if corner_radius.0 == 0.0 {
                0.0
            } else {
                corner_radius.0
            }),
        })
    }

    /// Returns the target width in physical pixels.
    #[must_use]
    pub const fn width(self) -> u32 {
        self.width
    }

    /// Returns the target height in physical pixels.
    #[must_use]
    pub const fn height(self) -> u32 {
        self.height
    }

    /// Returns the normalized rounded corner radius.
    #[must_use]
    pub const fn corner_radius(self) -> Px {
        self.corner_radius
    }
}

/// Errors from checked shadow geometry, specification, and cache sizing.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShadowError {
    /// Geometry is empty, non-finite, or outside the supported pixel domain.
    InvalidGeometry,
    /// Sigma, spread, or offset cannot be represented by the bounded scalar generator.
    InvalidSpec,
    /// A cache budget exceeds the frozen CPU resident limit.
    InvalidBudget,
    /// A tile is empty, too large, or outside the full fallback mask.
    InvalidTile,
    /// Checked dimensions or byte accounting overflowed.
    SizeOverflow,
}

impl core::fmt::Display for ShadowError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::InvalidGeometry => f.write_str("invalid shadow geometry"),
            Self::InvalidSpec => {
                f.write_str("shadow specification exceeds bounded generator limits")
            }
            Self::InvalidBudget => f.write_str("shadow cache budget exceeds 256 KiB"),
            Self::InvalidTile => f.write_str("shadow tile is empty, oversized, or out of bounds"),
            Self::SizeOverflow => f.write_str("shadow mask dimensions or accounting overflowed"),
        }
    }
}

impl core::error::Error for ShadowError {}

/// Mutually exclusive byte buckets for shadow-owned CPU and GPU storage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShadowMemoryAccounting {
    pub(crate) resident_mask_bytes: usize,
    pub(crate) metadata_bytes: usize,
    pub(crate) scratch_bytes: usize,
    pub(crate) gpu_r8_bytes: usize,
    pub(crate) in_flight_pinned_bytes: usize,
    pub(crate) mirror_bytes: usize,
}

impl ShadowMemoryAccounting {
    /// Returns unpinned cached grayscale payload bytes.
    #[must_use]
    pub const fn resident_mask_bytes(self) -> usize {
        self.resident_mask_bytes
    }

    /// Returns cache entry, mask header, and fixed LRU metadata bytes.
    #[must_use]
    pub const fn metadata_bytes(self) -> usize {
        self.metadata_bytes
    }

    /// Returns temporary scalar convolution storage currently in use.
    #[must_use]
    pub const fn scratch_bytes(self) -> usize {
        self.scratch_bytes
    }

    /// Returns GPU R8 storage reported by the owner of uploaded masks.
    #[must_use]
    pub const fn gpu_r8_bytes(self) -> usize {
        self.gpu_r8_bytes
    }

    /// Returns CPU mask bytes protected by one or more active leases.
    #[must_use]
    pub const fn in_flight_pinned_bytes(self) -> usize {
        self.in_flight_pinned_bytes
    }

    /// Returns explicitly retained CPU mirrors of GPU masks.
    #[must_use]
    pub const fn mirror_bytes(self) -> usize {
        self.mirror_bytes
    }

    /// Returns the CPU resident portion subject to the 256 KiB hard cap.
    #[must_use]
    pub const fn cpu_resident_bytes(self) -> usize {
        self.resident_mask_bytes + self.in_flight_pinned_bytes
    }

    /// Returns all mutually exclusive buckets as one saturating total.
    #[must_use]
    pub fn total_bytes(self) -> usize {
        [
            self.resident_mask_bytes,
            self.metadata_bytes,
            self.scratch_bytes,
            self.gpu_r8_bytes,
            self.in_flight_pinned_bytes,
            self.mirror_bytes,
        ]
        .into_iter()
        .fold(0_usize, usize::saturating_add)
    }
}

/// Cached nine-slice mask lookup or a bounded tile-generation fallback.
#[derive(Debug)]
pub enum ShadowCacheLookup {
    /// A cached mask pinned against LRU eviction until the lease is dropped.
    Cached(super::cache::ShadowMaskLease),
    /// A plan that renders bounded R8 tiles without admitting a full mask.
    Tiled(ShadowTilePlan),
}

/// Bounded tile renderer descriptor for invalid nine-slice geometry or cache pressure.
#[derive(Clone, Copy, Debug)]
pub struct ShadowTilePlan {
    pub(crate) geometry: ShadowGeometry,
    pub(crate) spec: ShadowSpec,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) halo: u32,
}

impl ShadowTilePlan {
    /// Returns full shadow output width including the convolution halo and offset.
    #[must_use]
    pub const fn width(self) -> u32 {
        self.width
    }

    /// Returns full shadow output height including the convolution halo and offset.
    #[must_use]
    pub const fn height(self) -> u32 {
        self.height
    }

    /// Returns the finite convolution support needed around each independently rendered tile.
    #[must_use]
    pub const fn halo(self) -> u32 {
        self.halo
    }

    /// Renders one at-most-16×16 grayscale tile with separable scalar convolution.
    pub fn render_tile(
        self,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, ShadowError> {
        super::gaussian::render_tile(self, x, y, width, height)
    }
}

/// Immutable canonical R8 nine-slice patch set; center strips each use one stretch sample.
#[derive(Debug)]
pub struct ShadowMask {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) slice_widths: [u32; 3],
    pub(crate) slice_heights: [u32; 3],
    pub(crate) pixels: Box<[u8]>,
}

impl ShadowMask {
    /// Returns the canonical patch-set width in pixels.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Returns the canonical patch-set height in pixels.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Returns left, center, and right patch widths.
    #[must_use]
    pub const fn slice_widths(&self) -> [u32; 3] {
        self.slice_widths
    }

    /// Returns top, center, and bottom patch heights.
    #[must_use]
    pub const fn slice_heights(&self) -> [u32; 3] {
        self.slice_heights
    }

    /// Returns the deterministic row-major grayscale R8 bytes.
    #[must_use]
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ShadowMaskKey {
    pub(crate) sigma_q6: u32,
    pub(crate) spread_q6: i32,
    pub(crate) radius_q6: [u32; 4],
    pub(crate) offset_x_px: i32,
    pub(crate) offset_y_px: i32,
    pub(crate) opacity_q8: u8,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct RasterParams {
    pub(crate) sigma: f32,
    pub(crate) spread: f32,
    pub(crate) radii: [f32; 4],
    pub(crate) offset_x: i32,
    pub(crate) offset_y: i32,
    pub(crate) opacity: f64,
    pub(crate) kernel_radius: u32,
}

pub(crate) fn raster_params(
    geometry: ShadowGeometry,
    spec: ShadowSpec,
) -> Result<(ShadowMaskKey, RasterParams), ShadowError> {
    let sigma_q6 = quantize_nonnegative(spec.sigma_px(), MAX_SHADOW_SIGMA_PX)?;
    let spread_q6 = quantize_signed(spec.spread_px(), MAX_SHADOW_SIGMA_PX)?;
    let geometry_radius_q6 = quantize_nonnegative(geometry.corner_radius.0, 16_384.0)?;
    let supplied_radii = spec.corner_radii_px();
    let use_geometry_radius = supplied_radii.iter().all(|radius| *radius == 0.0);
    let mut radius_q6 = [0_u32; 4];
    for (index, radius) in supplied_radii.into_iter().enumerate() {
        radius_q6[index] = if use_geometry_radius {
            geometry_radius_q6
        } else {
            quantize_nonnegative(radius, 16_384.0)?
        };
    }
    let offset = spec.offset_px();
    let offset_x = quantize_offset(offset[0])?;
    let offset_y = quantize_offset(offset[1])?;
    let sigma = sigma_q6 as f32 / 64.0;
    let spread = spread_q6 as f32 / 64.0;
    let radii = radius_q6.map(|radius| radius as f32 / 64.0);
    let opacity = spec.opacity();
    if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
        return Err(ShadowError::InvalidSpec);
    }
    let opacity_q8 = (f64::from(opacity) * 255.0 + 0.5).floor() as u8;
    let gaussian = (3.0 * sigma).ceil() as u32;
    let kernel_radius = gaussian.saturating_add(SHADOW_AA_MARGIN);
    let params = RasterParams {
        sigma,
        spread,
        radii,
        offset_x,
        offset_y,
        opacity: f64::from(opacity_q8) / 255.0,
        kernel_radius,
    };
    let key = ShadowMaskKey {
        sigma_q6,
        spread_q6,
        radius_q6,
        offset_x_px: offset_x,
        offset_y_px: offset_y,
        opacity_q8,
    };
    Ok((key, params))
}

/// Rejects geometry outside integer-safe output dimensions before multiplication.
pub(crate) fn validate_geometry(geometry: ShadowGeometry) -> Result<(), ShadowError> {
    if geometry.width() > 1_000_000 || geometry.height() > 1_000_000 {
        return Err(ShadowError::InvalidGeometry);
    }
    Ok(())
}

fn quantize_nonnegative(value: f32, maximum: f32) -> Result<u32, ShadowError> {
    if !value.is_finite() || value < 0.0 || value > maximum {
        return Err(ShadowError::InvalidSpec);
    }
    Ok((f64::from(value) * 64.0 + 0.5).floor() as u32)
}

fn quantize_signed(value: f32, magnitude: f32) -> Result<i32, ShadowError> {
    if !value.is_finite() || value.abs() > magnitude {
        return Err(ShadowError::InvalidSpec);
    }
    Ok((f64::from(value) * 64.0 + 0.5).floor() as i32)
}

fn quantize_offset(value: f32) -> Result<i32, ShadowError> {
    if !value.is_finite() || value.abs() > 256.0 {
        return Err(ShadowError::InvalidSpec);
    }
    Ok((f64::from(value) + 0.5).floor() as i32)
}
