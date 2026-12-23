// @author kongweiguang

//! Thread-safe bounded LRU admission, pin leases, and exclusive shadow memory accounting.

use super::gaussian::{
    generate_nine_slice, nine_slice_shape, pads, render_tile, tile_scratch_bytes,
};
use super::types::{
    MAX_SHADOW_CACHE_ENTRIES, MAX_SHADOW_MASK_BYTES, MAX_SHADOW_SCRATCH_BYTES, RasterParams,
    ShadowCacheLookup, ShadowError, ShadowGeometry, ShadowMask, ShadowMaskKey,
    ShadowMemoryAccounting, ShadowSpec, ShadowTilePlan, raster_params, validate_geometry,
};
use core::mem::size_of;
use std::sync::{Arc, Mutex, MutexGuard};

const MASK_METADATA_BYTES: usize = size_of::<ShadowMask>() + 2 * size_of::<usize>();

/// Bounded grayscale R8 nine-slice cache with an LRU and explicit pinned-entry protection.
#[derive(Clone, Debug)]
pub struct ShadowMaskCache {
    inner: Arc<Mutex<CacheInner>>,
}

impl Default for ShadowMaskCache {
    fn default() -> Self {
        Self::new()
    }
}

impl ShadowMaskCache {
    /// Creates the default cache with the frozen 256 KiB CPU mask budget.
    #[must_use]
    pub fn new() -> Self {
        Self::build(MAX_SHADOW_MASK_BYTES)
    }

    /// Creates a smaller-budget cache for embedding or deterministic eviction fixtures.
    pub fn with_budget(budget: usize) -> Result<Self, ShadowError> {
        if budget > MAX_SHADOW_MASK_BYTES {
            return Err(ShadowError::InvalidBudget);
        }
        Ok(Self::build(budget))
    }

    /// Returns or generates a pinned nine-slice mask, using a tile plan when admission is unsafe.
    pub fn lookup(
        &self,
        geometry: ShadowGeometry,
        spec: ShadowSpec,
    ) -> Result<ShadowCacheLookup, ShadowError> {
        validate_geometry(geometry)?;
        let (key, params) = raster_params(geometry, spec)?;
        let Some(shape) = nine_slice_shape(geometry, params)? else {
            return Ok(ShadowCacheLookup::Tiled(tile_plan(geometry, spec, params)?));
        };
        let mask_bytes = pixel_bytes(shape.output_width, shape.output_height)?;
        if mask_bytes > MAX_SHADOW_MASK_BYTES || shape.scratch_bytes > MAX_SHADOW_SCRATCH_BYTES {
            return Ok(ShadowCacheLookup::Tiled(tile_plan(geometry, spec, params)?));
        }
        let mut inner = lock_inner(&self.inner);
        if let Some(index) = inner.entries.iter().position(|entry| entry.key == key) {
            return self.pin_existing(&mut inner, index, geometry, spec, params);
        }
        while inner.entries.len() >= MAX_SHADOW_CACHE_ENTRIES
            || inner
                .accounting
                .cpu_resident_bytes()
                .checked_add(mask_bytes)
                .is_none_or(|total| total > inner.budget)
        {
            if !evict_lru_unpinned(&mut inner) {
                return Ok(ShadowCacheLookup::Tiled(tile_plan(geometry, spec, params)?));
            }
        }
        inner.accounting.scratch_bytes = shape.scratch_bytes;
        let generated = generate_nine_slice(params, shape);
        inner.accounting.scratch_bytes = 0;
        let mask = match generated {
            Ok(mask) => Arc::new(mask),
            Err(ShadowError::SizeOverflow) => {
                return Ok(ShadowCacheLookup::Tiled(tile_plan(geometry, spec, params)?));
            }
            Err(error) => return Err(error),
        };
        let Some(next_id) = inner.next_entry_id.checked_add(1) else {
            return Ok(ShadowCacheLookup::Tiled(tile_plan(geometry, spec, params)?));
        };
        let entry_id = inner.next_entry_id;
        inner.next_entry_id = next_id;
        inner.clock = inner.clock.saturating_add(1);
        let last_used = inner.clock;
        let bytes = mask.pixels().len();
        inner.accounting.in_flight_pinned_bytes = inner
            .accounting
            .in_flight_pinned_bytes
            .saturating_add(bytes);
        inner.accounting.metadata_bytes = inner
            .accounting
            .metadata_bytes
            .saturating_add(MASK_METADATA_BYTES);
        inner.entries.push(CacheEntry {
            id: entry_id,
            key,
            mask: Arc::clone(&mask),
            pin_count: 1,
            last_used,
        });
        Ok(ShadowCacheLookup::Cached(ShadowMaskLease {
            owner: Arc::clone(&self.inner),
            entry_id,
            mask,
        }))
    }

    /// Pins an existing entry and transfers its bytes to the exclusive in-flight bucket.
    fn pin_existing(
        &self,
        inner: &mut CacheInner,
        index: usize,
        geometry: ShadowGeometry,
        spec: ShadowSpec,
        params: RasterParams,
    ) -> Result<ShadowCacheLookup, ShadowError> {
        if inner.entries[index].pin_count == u32::MAX {
            return Ok(ShadowCacheLookup::Tiled(tile_plan(geometry, spec, params)?));
        }
        inner.clock = inner.clock.saturating_add(1);
        let now = inner.clock;
        let entry = &inner.entries[index];
        let bytes = entry.mask.pixels().len();
        let entry_id = entry.id;
        let mask = Arc::clone(&entry.mask);
        let was_unpinned = entry.pin_count == 0;
        if was_unpinned {
            inner.accounting.resident_mask_bytes =
                inner.accounting.resident_mask_bytes.saturating_sub(bytes);
            inner.accounting.in_flight_pinned_bytes = inner
                .accounting
                .in_flight_pinned_bytes
                .saturating_add(bytes);
        }
        let entry = &mut inner.entries[index];
        entry.pin_count += 1;
        entry.last_used = now;
        Ok(ShadowCacheLookup::Cached(ShadowMaskLease {
            owner: Arc::clone(&self.inner),
            entry_id,
            mask,
        }))
    }

    /// Renders an uncached tile while reporting its temporary storage in the scratch bucket.
    pub fn render_tile(
        &self,
        plan: ShadowTilePlan,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, ShadowError> {
        let scratch = tile_scratch_bytes(plan, width, height)?;
        if scratch > MAX_SHADOW_SCRATCH_BYTES {
            return Err(ShadowError::SizeOverflow);
        }
        let mut inner = lock_inner(&self.inner);
        inner.accounting.scratch_bytes = scratch;
        let result = render_tile(plan, x, y, width, height);
        inner.accounting.scratch_bytes = 0;
        result
    }

    /// Returns a consistent snapshot of the six mutually exclusive memory buckets.
    #[must_use]
    pub fn accounting(&self) -> ShadowMemoryAccounting {
        lock_inner(&self.inner).accounting
    }

    /// Returns the current number of admitted masks.
    #[must_use]
    pub fn entry_count(&self) -> usize {
        lock_inner(&self.inner).entries.len()
    }

    /// Returns the cumulative number of LRU entries evicted since construction.
    #[must_use]
    pub fn eviction_count(&self) -> u64 {
        lock_inner(&self.inner).evictions
    }

    /// Records externally owned GPU R8 and retained CPU mirror bytes in their separate buckets.
    pub fn set_external_bytes(&self, gpu_r8_bytes: usize, mirror_bytes: usize) {
        let mut inner = lock_inner(&self.inner);
        inner.accounting.gpu_r8_bytes = gpu_r8_bytes;
        inner.accounting.mirror_bytes = mirror_bytes;
    }

    fn build(budget: usize) -> Self {
        let entries = Vec::with_capacity(MAX_SHADOW_CACHE_ENTRIES);
        let metadata_bytes = entries.capacity() * size_of::<CacheEntry>();
        Self {
            inner: Arc::new(Mutex::new(CacheInner {
                entries,
                budget,
                clock: 0,
                next_entry_id: 1,
                evictions: 0,
                accounting: ShadowMemoryAccounting {
                    metadata_bytes,
                    ..ShadowMemoryAccounting::default()
                },
            })),
        }
    }
}

/// Move-only lease keeping a cache entry alive and in the pinned accounting bucket.
#[derive(Debug)]
pub struct ShadowMaskLease {
    owner: Arc<Mutex<CacheInner>>,
    entry_id: u64,
    mask: Arc<ShadowMask>,
}

impl ShadowMaskLease {
    /// Returns the immutable R8 mask protected by this pin.
    #[must_use]
    pub fn mask(&self) -> &ShadowMask {
        &self.mask
    }
}

impl Drop for ShadowMaskLease {
    /// Returns an entry to the evictable resident bucket after its final lease is dropped.
    fn drop(&mut self) {
        let mut inner = lock_inner(&self.owner);
        let Some(index) = inner
            .entries
            .iter()
            .position(|entry| entry.id == self.entry_id)
        else {
            return;
        };
        let entry = &mut inner.entries[index];
        if entry.pin_count == 0 {
            return;
        }
        entry.pin_count -= 1;
        if entry.pin_count == 0 {
            let bytes = entry.mask.pixels().len();
            inner.accounting.in_flight_pinned_bytes = inner
                .accounting
                .in_flight_pinned_bytes
                .saturating_sub(bytes);
            inner.accounting.resident_mask_bytes =
                inner.accounting.resident_mask_bytes.saturating_add(bytes);
        }
    }
}

#[derive(Debug)]
struct CacheInner {
    entries: Vec<CacheEntry>,
    budget: usize,
    clock: u64,
    next_entry_id: u64,
    evictions: u64,
    accounting: ShadowMemoryAccounting,
}

#[derive(Debug)]
struct CacheEntry {
    id: u64,
    key: ShadowMaskKey,
    mask: Arc<ShadowMask>,
    pin_count: u32,
    last_used: u64,
}

/// Creates the finite uncached tile plan for non-repeatable geometry or cache pressure.
fn tile_plan(
    geometry: ShadowGeometry,
    spec: ShadowSpec,
    params: RasterParams,
) -> Result<ShadowTilePlan, ShadowError> {
    let extra = params.spread.abs().ceil() as u32;
    let (left, right, top, bottom) = pads(params, extra);
    let width = geometry
        .width()
        .checked_add(left)
        .and_then(|value| value.checked_add(right))
        .ok_or(ShadowError::SizeOverflow)?;
    let height = geometry
        .height()
        .checked_add(top)
        .and_then(|value| value.checked_add(bottom))
        .ok_or(ShadowError::SizeOverflow)?;
    Ok(ShadowTilePlan {
        geometry,
        spec,
        width,
        height,
        halo: params.kernel_radius.saturating_add(extra),
    })
}

/// Removes the oldest unpinned entry and moves its bytes out of the resident bucket.
fn evict_lru_unpinned(inner: &mut CacheInner) -> bool {
    let index = inner
        .entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.pin_count == 0)
        .min_by_key(|(_, entry)| entry.last_used)
        .map(|(index, _)| index);
    let Some(index) = index else {
        return false;
    };
    let entry = inner.entries.swap_remove(index);
    let bytes = entry.mask.pixels().len();
    inner.accounting.resident_mask_bytes =
        inner.accounting.resident_mask_bytes.saturating_sub(bytes);
    inner.accounting.metadata_bytes = inner
        .accounting
        .metadata_bytes
        .saturating_sub(MASK_METADATA_BYTES);
    inner.evictions = inner.evictions.saturating_add(1);
    true
}

/// Computes exact R8 payload bytes with checked dimensions.
fn pixel_bytes(width: u32, height: u32) -> Result<usize, ShadowError> {
    usize::try_from(width)
        .ok()
        .and_then(|w| usize::try_from(height).ok().and_then(|h| w.checked_mul(h)))
        .ok_or(ShadowError::SizeOverflow)
}

/// Recovers the cache mutex after a panic while preserving bounded cache ownership.
fn lock_inner(inner: &Mutex<CacheInner>) -> MutexGuard<'_, CacheInner> {
    match inner.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}
