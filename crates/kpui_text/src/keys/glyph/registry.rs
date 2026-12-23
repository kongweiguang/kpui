// @author kongweiguang

//! Reference-aware glyph key registry and namespace owners.

use super::{GlyphRasterKey, RasterMode};
use crate::TextError;
use core::hash::{Hash, Hasher};
use core::num::NonZeroU64;
use kpui_types::GlyphCacheId;
use std::collections::HashMap;
use std::hash::DefaultHasher;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

static NEXT_REGISTRY_ID: AtomicU64 = AtomicU64::new(1);

/// Explicit namespace for logical glyph cache identifiers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct RegistryId(u64);

impl RegistryId {
    /// Returns the raw registry namespace value.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Namespaced glyph identity suitable for shared atlas and retained-scene records.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NamespacedGlyphId {
    registry: RegistryId,
    glyph: GlyphCacheId,
}

impl NamespacedGlyphId {
    /// Returns the registry namespace.
    #[must_use]
    pub const fn registry(self) -> RegistryId {
        self.registry
    }

    /// Returns the registry-local glyph ID.
    #[must_use]
    pub const fn glyph(self) -> GlyphCacheId {
        self.glyph
    }
}

#[derive(Clone, Debug)]
struct RegistryEntry {
    key: GlyphRasterKey,
    id: GlyphCacheId,
    leases: usize,
    persistent: bool,
}

#[derive(Debug)]
struct RegistryState {
    buckets: HashMap<u64, Vec<RegistryEntry>>,
    by_id: HashMap<GlyphCacheId, u64>,
    next_id: Option<NonZeroU64>,
}

#[derive(Debug)]
struct RegistryInner {
    id: RegistryId,
    state: Mutex<RegistryState>,
}

/// Reference-counted handle to one exact raster key in a namespaced registry.
#[derive(Clone, Debug)]
pub struct GlyphKeyLease {
    owner: Arc<GlyphKeyLeaseOwner>,
}

#[derive(Debug)]
struct GlyphKeyLeaseOwner {
    registry: Arc<RegistryInner>,
    id: GlyphCacheId,
}

impl GlyphKeyLease {
    /// Returns the registry-local logical glyph identifier.
    #[must_use]
    pub fn glyph_id(&self) -> GlyphCacheId {
        self.owner.id
    }

    /// Returns the namespace required to disambiguate this glyph identifier.
    #[must_use]
    pub fn registry_id(&self) -> RegistryId {
        self.owner.registry.id
    }

    /// Returns the explicitly namespaced glyph identity.
    #[must_use]
    pub fn namespaced_id(&self) -> NamespacedGlyphId {
        NamespacedGlyphId {
            registry: self.owner.registry.id,
            glyph: self.owner.id,
        }
    }

    /// Returns the exact key retained by this lease while it remains registered.
    #[must_use]
    pub fn key(&self) -> Option<GlyphRasterKey> {
        let state = self
            .owner
            .registry
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let hash = state.by_id.get(&self.owner.id)?;
        state
            .buckets
            .get(hash)?
            .iter()
            .find(|entry| entry.id == self.owner.id)
            .map(|entry| entry.key)
    }
}

impl PartialEq for GlyphKeyLease {
    fn eq(&self, other: &Self) -> bool {
        self.namespaced_id() == other.namespaced_id()
    }
}

impl Eq for GlyphKeyLease {}

impl Drop for GlyphKeyLeaseOwner {
    fn drop(&mut self) {
        release_lease(&self.registry, self.id);
    }
}

/// Thread-safe exact interning table with monotonic IDs and lease-aware retirement.
#[derive(Clone, Debug)]
pub struct GlyphKeyRegistry {
    inner: Arc<RegistryInner>,
}

impl Default for GlyphKeyRegistry {
    /// Creates an empty registry with a unique namespace and first nonzero ID available.
    fn default() -> Self {
        let raw = NEXT_REGISTRY_ID.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
            value.checked_add(1)
        });
        let id = RegistryId(raw.unwrap_or(u64::MAX));
        Self {
            inner: Arc::new(RegistryInner {
                id,
                state: Mutex::new(RegistryState {
                    buckets: HashMap::new(),
                    by_id: HashMap::new(),
                    next_id: NonZeroU64::new(1),
                }),
            }),
        }
    }
}

impl GlyphKeyRegistry {
    /// Returns this registry's namespace identity.
    #[must_use]
    pub fn registry_id(&self) -> RegistryId {
        self.inner.id
    }

    /// Interns a key as a compatibility-persistent entry using full field equality.
    #[must_use]
    pub fn intern(&self, key: &GlyphRasterKey) -> GlyphCacheId {
        let mut state = self.lock_state();
        let hash = key_hash(key);
        if let Some(entry) = state
            .buckets
            .get_mut(&hash)
            .and_then(|bucket| bucket.iter_mut().find(|entry| entry.key == *key))
        {
            entry.persistent = true;
            return entry.id;
        }
        self.insert_entry(&mut state, hash, *key, true)
            .unwrap_or(GlyphCacheId::INVALID)
    }

    /// Interns a key and retires it when its last owning lease is dropped.
    pub fn intern_lease(&self, key: &GlyphRasterKey) -> Result<GlyphKeyLease, TextError> {
        let mut state = self.lock_state();
        let hash = key_hash(key);
        let id = if let Some(entry) = state
            .buckets
            .get_mut(&hash)
            .and_then(|bucket| bucket.iter_mut().find(|entry| entry.key == *key))
        {
            entry.leases = entry.leases.saturating_add(1);
            entry.id
        } else {
            self.insert_entry(&mut state, hash, *key, false)?
        };
        Ok(GlyphKeyLease {
            owner: Arc::new(GlyphKeyLeaseOwner {
                registry: Arc::clone(&self.inner),
                id,
            }),
        })
    }

    /// Resolves a ClearType/subpixel source key to an independently interned grayscale key.
    pub fn resolve_grayscale(&self, source: &GlyphRasterKey) -> Result<GlyphKeyLease, TextError> {
        self.intern_lease(&source.with_raster_mode(RasterMode::Grayscale))
    }

    /// Looks up a key while its registry entry is retained.
    #[must_use]
    pub fn lookup(&self, id: GlyphCacheId) -> Option<GlyphRasterKey> {
        let state = self.lock_state();
        let hash = state.by_id.get(&id)?;
        state
            .buckets
            .get(hash)?
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| entry.key)
    }

    fn insert_entry(
        &self,
        state: &mut RegistryState,
        hash: u64,
        key: GlyphRasterKey,
        persistent: bool,
    ) -> Result<GlyphCacheId, TextError> {
        let raw = state.next_id.ok_or(TextError::BudgetExhausted)?;
        let id = GlyphCacheId::from_nonzero(raw);
        state.next_id = raw.get().checked_add(1).and_then(NonZeroU64::new);
        state.buckets.entry(hash).or_default().push(RegistryEntry {
            key,
            id,
            leases: usize::from(!persistent),
            persistent,
        });
        state.by_id.insert(id, hash);
        Ok(id)
    }

    fn lock_state(&self) -> MutexGuard<'_, RegistryState> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

fn release_lease(registry: &RegistryInner, id: GlyphCacheId) {
    let mut state = registry
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(hash) = state.by_id.get(&id).copied() else {
        return;
    };
    let (remove_entry, remove_bucket) = {
        let Some(bucket) = state.buckets.get_mut(&hash) else {
            return;
        };
        let Some(index) = bucket.iter().position(|entry| entry.id == id) else {
            return;
        };
        let entry = &mut bucket[index];
        entry.leases = entry.leases.saturating_sub(1);
        if entry.leases == 0 && !entry.persistent {
            bucket.remove(index);
            (true, bucket.is_empty())
        } else {
            (false, false)
        }
    };
    if remove_entry {
        state.by_id.remove(&id);
    }
    if remove_bucket {
        state.buckets.remove(&hash);
    }
}

fn key_hash(key: &GlyphRasterKey) -> u64 {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}
