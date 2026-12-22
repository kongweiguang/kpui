// @author kongweiguang

//! Paragraph geometry cache and the shared byte-accounted builder contract.

mod builder;
mod controller;

pub use builder::ReservationBackedBuilder;
pub use controller::{
    MAX_LIVE_TEXT_ENTRIES, MAX_NEGATIVE_FONT_ENTRIES, MAX_SINGLE_PARAGRAPH_BYTES,
    TEXT_CACHE_BUDGET_BYTES, TRANSIENT_TEXT_BUDGET_BYTES, TextMemoryController, TextMemorySnapshot,
};

use crate::paragraph::{ParagraphLayout, ParagraphLayoutParts};
use crate::{ParagraphRequest, ParagraphShapeKey, TextError};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Debug)]
struct CacheEntry {
    geometry: Arc<ShapedParagraphGeometry>,
    shape_revision: kpui_types::Revision,
}

#[derive(Debug, Default)]
struct CacheState {
    entries: HashMap<ParagraphShapeKey, CacheEntry>,
    lru: VecDeque<ParagraphShapeKey>,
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

    /// Looks up reusable geometry and binds the caller's source revision in a new lightweight wrapper.
    #[must_use]
    pub fn get(
        &self,
        key: &ParagraphShapeKey,
        source_revision: kpui_types::Revision,
    ) -> Option<Arc<ParagraphLayout>> {
        let mut state = self.lock_state();
        let (geometry, shape_revision) = {
            let entry = state.entries.get(key)?;
            (Arc::clone(&entry.geometry), entry.shape_revision)
        };
        touch_lru(&mut state.lru, key);
        Some(Arc::new(ParagraphLayout::from_geometry(
            geometry,
            source_revision,
            shape_revision,
        )))
    }

    /// Reserves before invoking shaping, then publishes or returns uncached transient geometry.
    pub fn get_or_shape(
        &self,
        request: &ParagraphRequest,
        shape: impl FnOnce() -> Result<ParagraphLayoutParts, TextError>,
    ) -> Result<Arc<ParagraphLayout>, TextError> {
        let key = ParagraphShapeKey::from_request(request)?;
        if let Some(layout) = self.get(&key, request.revision()) {
            return Ok(Arc::new(layout.with_request_colors(request)));
        }
        let capacity = ParagraphLayout::estimated_payload_capacity(request.text());
        let builder = self.prepare_builder(capacity)?;
        let parts = shape()?;
        let reservation = builder.into_reservation();
        let layout = Arc::new(ParagraphLayout::build_checked_with_token(
            parts,
            reservation,
        )?);
        self.insert(key, layout)
    }

    /// Inserts already built geometry, returning an existing winner for duplicate concurrent completion.
    pub fn insert(
        &self,
        key: ParagraphShapeKey,
        layout: Arc<ParagraphLayout>,
    ) -> Result<Arc<ParagraphLayout>, TextError> {
        let mut state = self.lock_state();
        if let Some(entry) = state.entries.get(&key) {
            let winner = ParagraphLayout::from_geometry(
                Arc::clone(&entry.geometry),
                layout.source_revision(),
                entry.shape_revision,
            );
            return Ok(Arc::new(winner.with_run_colors_from(&layout)));
        }
        if !layout.shared_geometry().is_resident() {
            return Ok(layout);
        }
        if self.controller.snapshot().live_entries() > MAX_LIVE_TEXT_ENTRIES {
            return Err(TextError::BudgetExhausted);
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
        Ok(layout)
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

    /// Locks cache state and recovers poisoned contents by clearing entries under the accounting lock order.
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

/// Moves a touched key to the MRU end without changing geometry ownership.
fn touch_lru(lru: &mut VecDeque<ParagraphShapeKey>, key: &ParagraphShapeKey) {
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
