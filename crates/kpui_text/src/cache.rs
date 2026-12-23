// @author kongweiguang

//! Paragraph geometry cache and the shared byte-accounted builder contract.

mod builder;
mod controller;

pub use builder::{AllocationReservation, ReservationBackedBuilder};
pub use controller::{
    FontLookupResult, IntoFontRevision, MAX_LIVE_TEXT_ENTRIES, MAX_NEGATIVE_FONT_ENTRIES,
    MAX_SINGLE_PARAGRAPH_BYTES, MissingFontGuard, TEXT_CACHE_BUDGET_BYTES,
    TRANSIENT_TEXT_BUDGET_BYTES, TextMemoryController, TextMemorySnapshot,
};

use crate::paragraph::{ParagraphLayout, ParagraphLayoutParts};
use crate::{ParagraphRequest, ParagraphShapeKey, TextError};
use kpui_types::Revision;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct VersionedCacheKey {
    shape: ParagraphShapeKey,
    font_revision: Revision,
}

#[derive(Debug)]
struct CacheEntry {
    geometry: Arc<ShapedParagraphGeometry>,
    shape_revision: Revision,
}

#[derive(Debug, Default)]
struct CacheState {
    entries: HashMap<VersionedCacheKey, CacheEntry>,
    lru: VecDeque<VersionedCacheKey>,
}

/// Thread-safe LRU of immutable paragraph geometry with source revision kept per caller.
#[derive(Debug)]
pub struct TextLayoutCache {
    controller: TextMemoryController,
    state: Mutex<CacheState>,
}

impl Default for TextLayoutCache {
    /// Creates an empty cache with a fresh compact UI memory controller.
    fn default() -> Self {
        Self::new(TextMemoryController::new())
    }
}

impl TextLayoutCache {
    /// Creates an empty geometry cache using the supplied shared memory controller.
    #[must_use]
    pub fn new(controller: TextMemoryController) -> Self {
        Self {
            controller,
            state: Mutex::new(CacheState::default()),
        }
    }

    /// Returns the controller shared with in-flight builders and payload leases.
    #[must_use]
    pub const fn controller(&self) -> &TextMemoryController {
        &self.controller
    }

    /// Looks up current-generation geometry and binds the caller's source revision.
    #[must_use]
    pub fn get(
        &self,
        key: &ParagraphShapeKey,
        source_revision: Revision,
    ) -> Option<Arc<ParagraphLayout>> {
        let font_revision = self.controller.font_revision();
        self.get_at_font_revision(key, source_revision, font_revision)
            .ok()
            .flatten()
            .map(Arc::new)
    }

    /// Reserves before shaping, then publishes through the monotonic font-generation path.
    pub fn get_or_shape(
        &self,
        request: &ParagraphRequest,
        shape: impl FnOnce() -> Result<ParagraphLayoutParts, TextError>,
    ) -> Result<Arc<ParagraphLayout>, TextError> {
        let mut shape = Some(shape);
        self.get_or_shape_with_font_rev(request, self.controller.font_revision(), |_| {
            let shape = shape.take().ok_or(TextError::StaleFontRevision)?;
            shape()
        })
    }

    /// Shapes outside shared locks and permits one retry when the font collection advances.
    pub fn get_or_shape_with_font_rev(
        &self,
        request: &ParagraphRequest,
        font_revision: Revision,
        mut shape: impl FnMut(Revision) -> Result<ParagraphLayoutParts, TextError>,
    ) -> Result<Arc<ParagraphLayout>, TextError> {
        self.get_or_shape_with_reservation(request, font_revision, |revision, _builder| {
            shape(revision)
        })
    }

    /// Shapes with a shared reservation scope for output and all intermediate buffers.
    pub fn get_or_shape_with_reservation(
        &self,
        request: &ParagraphRequest,
        font_revision: Revision,
        mut shape: impl FnMut(
            Revision,
            &ReservationBackedBuilder,
        ) -> Result<ParagraphLayoutParts, TextError>,
    ) -> Result<Arc<ParagraphLayout>, TextError> {
        let key = ParagraphShapeKey::from_request(request)?;
        self.controller.observe_font_revision(font_revision);
        for _ in 0..=1 {
            let current = self.controller.font_revision();
            if let Ok(Some(layout)) = self.get_at_font_revision(&key, request.revision(), current) {
                return Ok(Arc::new(layout.with_request_colors(request)));
            }
            match self.shape_and_publish(request, key.clone(), current, &mut shape)? {
                ShapeAttempt::Published(layout) => return Ok(layout),
                ShapeAttempt::Stale => {}
            }
        }
        Err(TextError::StaleFontRevision)
    }

    /// Inserts completed geometry under the current generation and returns a duplicate winner.
    pub fn insert(
        &self,
        key: ParagraphShapeKey,
        layout: Arc<ParagraphLayout>,
    ) -> Result<Arc<ParagraphLayout>, TextError> {
        let font_revision = self.controller.font_revision();
        let versioned = VersionedCacheKey {
            shape: key,
            font_revision,
        };
        let resident = layout.shared_geometry().is_resident();
        let mut state = self.lock_state();
        let publication = self
            .controller
            .with_current_font_revision(font_revision, || {
                publish_locked(&mut state, versioned, &layout, resident)
            });
        drop(state);
        match publication {
            None => Err(TextError::StaleFontRevision),
            Some(LayoutPublication::Existing(winner)) => {
                drop(layout);
                Ok(winner)
            }
            Some(LayoutPublication::Cached | LayoutPublication::Transient) => Ok(layout),
        }
    }

    /// Acquires exact payload capacity for an output assembly whose buffers are built by the shaper.
    pub fn prepare_builder(&self, capacity: usize) -> Result<ReservationBackedBuilder, TextError> {
        if capacity > MAX_SINGLE_PARAGRAPH_BYTES {
            return Err(TextError::BudgetExhausted);
        }
        loop {
            let snapshot = self.controller.snapshot();
            let used = snapshot
                .resident_bytes()
                .saturating_add(snapshot.externally_pinned_bytes())
                .saturating_add(snapshot.cache_reserved_in_flight_bytes());
            if used.saturating_add(capacity) <= TEXT_CACHE_BUDGET_BYTES {
                break;
            }
            if !self.evict_one() {
                break;
            }
        }
        self.make_room_for_entry()?;
        ReservationBackedBuilder::new_for_output(self.controller.clone(), capacity)
    }

    /// Creates a builder using only shared transient capacity.
    pub fn transient_builder(
        &self,
        capacity: usize,
    ) -> Result<ReservationBackedBuilder, TextError> {
        ReservationBackedBuilder::new_transient(self.controller.clone(), capacity)
    }

    /// Removes all resident geometry; surviving external strong references move to pinned accounting.
    pub fn clear(&self) {
        let mut state = self.lock_state();
        let entries = std::mem::take(&mut state.entries);
        state.lru.clear();
        for (_, entry) in entries {
            let externally_pinned = Arc::strong_count(&entry.geometry) > 1;
            entry.geometry.mark_evicted(externally_pinned);
            drop(entry);
        }
    }

    /// Shapes one generation and holds the revision gate across the short publication step.
    fn shape_and_publish(
        &self,
        request: &ParagraphRequest,
        key: ParagraphShapeKey,
        font_revision: Revision,
        shape: &mut impl FnMut(
            Revision,
            &ReservationBackedBuilder,
        ) -> Result<ParagraphLayoutParts, TextError>,
    ) -> Result<ShapeAttempt, TextError> {
        let capacity = ParagraphLayout::estimated_payload_capacity(request.text());
        let builder = self.prepare_builder(capacity)?;
        let parts = shape(font_revision, &builder)?;
        let reservation = builder.into_reservation();
        let layout = Arc::new(ParagraphLayout::build_checked_with_token(
            parts,
            reservation,
        )?);
        let versioned = VersionedCacheKey {
            shape: key,
            font_revision,
        };
        let resident = layout.shared_geometry().is_resident();
        let mut state = self.lock_state();
        let publication = self
            .controller
            .with_current_font_revision(font_revision, || {
                publish_locked(&mut state, versioned, &layout, resident)
            });
        drop(state);
        match publication {
            None => {
                drop(layout);
                Ok(ShapeAttempt::Stale)
            }
            Some(LayoutPublication::Existing(winner)) => {
                drop(layout);
                Ok(ShapeAttempt::Published(winner))
            }
            Some(LayoutPublication::Cached | LayoutPublication::Transient) => {
                Ok(ShapeAttempt::Published(layout))
            }
        }
    }

    /// Looks up a key only while the corresponding font generation remains current.
    fn get_at_font_revision(
        &self,
        key: &ParagraphShapeKey,
        source_revision: Revision,
        font_revision: Revision,
    ) -> Result<Option<ParagraphLayout>, ()> {
        let versioned = VersionedCacheKey {
            shape: key.clone(),
            font_revision,
        };
        let mut state = self.lock_state();
        let mut result = None;
        let accepted = self
            .controller
            .with_current_font_revision(font_revision, || {
                if let Some(entry) = state.entries.get(&versioned) {
                    result = Some(ParagraphLayout::from_geometry(
                        Arc::clone(&entry.geometry),
                        source_revision,
                        entry.shape_revision,
                    ));
                    touch_lru(&mut state.lru, &versioned);
                }
            });
        accepted.map(|()| result).ok_or(())
    }

    /// Removes the oldest LRU entry and transfers surviving payload bytes to pinned accounting.
    fn evict_one(&self) -> bool {
        let mut state = self.lock_state();
        let Some(key) = state.lru.pop_front() else {
            return false;
        };
        let Some(entry) = state.entries.remove(&key) else {
            return true;
        };
        let externally_pinned = Arc::strong_count(&entry.geometry) > 1;
        entry.geometry.mark_evicted(externally_pinned);
        drop(entry);
        true
    }

    /// Frees resident LRU entries until one live geometry slot is available.
    fn make_room_for_entry(&self) -> Result<(), TextError> {
        while self.controller.snapshot().live_entries() >= MAX_LIVE_TEXT_ENTRIES {
            if !self.evict_one() {
                return Err(TextError::BudgetExhausted);
            }
        }
        Ok(())
    }

    /// Locks cache state and clears inconsistent entries after poisoning.
    fn lock_state(&self) -> MutexGuard<'_, CacheState> {
        match self.state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => {
                let mut guard = poisoned.into_inner();
                let old = std::mem::take(&mut guard.entries);
                guard.lru.clear();
                for (_, entry) in old {
                    let pinned = Arc::strong_count(&entry.geometry) > 1;
                    entry.geometry.mark_evicted(pinned);
                    drop(entry);
                }
                guard
            }
        }
    }
}

#[derive(Debug)]
enum ShapeAttempt {
    Published(Arc<ParagraphLayout>),
    Stale,
}

#[derive(Debug)]
enum LayoutPublication {
    Existing(Arc<ParagraphLayout>),
    Cached,
    Transient,
}

/// Resolves a duplicate winner or inserts a resident layout while the revision gate is held.
fn publish_locked(
    state: &mut CacheState,
    key: VersionedCacheKey,
    layout: &Arc<ParagraphLayout>,
    resident: bool,
) -> LayoutPublication {
    if let Some(entry) = state.entries.get(&key) {
        let winner = ParagraphLayout::from_geometry(
            Arc::clone(&entry.geometry),
            layout.source_revision(),
            entry.shape_revision,
        )
        .with_run_colors_from(layout);
        return LayoutPublication::Existing(Arc::new(winner));
    }
    if !resident {
        return LayoutPublication::Transient;
    }
    let shape_revision = layout.shape_revision();
    let geometry = Arc::clone(layout.shared_geometry());
    state.entries.insert(
        key.clone(),
        CacheEntry {
            geometry,
            shape_revision,
        },
    );
    state.lru.push_back(key);
    LayoutPublication::Cached
}

/// Moves a touched key to the MRU end without changing geometry ownership.
fn touch_lru(lru: &mut VecDeque<VersionedCacheKey>, key: &VersionedCacheKey) {
    if let Some(index) = lru.iter().position(|candidate| candidate == key) {
        lru.remove(index);
    }
    lru.push_back(key.clone());
}

/// Public wrapper that exposes only its geometry payload and revisions to downstream code.
pub(crate) use controller::PayloadReservationToken;

pub use crate::paragraph::ShapedParagraphGeometry;

#[cfg(test)]
#[path = "cache/tests.rs"]
mod tests;
