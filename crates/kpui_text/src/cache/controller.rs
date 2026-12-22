// @author kongweiguang

//! One-lock text memory ledger, bounded negative font cache, and payload lease lifecycle.

use crate::TextError;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

/// Cache and transient payload budgets used by the default compact UI profile.
pub const TEXT_CACHE_BUDGET_BYTES: usize = 786_432;
/// Shared transient reservation budget.
pub const TRANSIENT_TEXT_BUDGET_BYTES: usize = 262_144;
/// Maximum accounted payload capacity for one paragraph.
pub const MAX_SINGLE_PARAGRAPH_BYTES: usize = 262_144;
/// Maximum live paragraph geometry entries.
pub const MAX_LIVE_TEXT_ENTRIES: usize = 2_048;
/// Maximum negative font lookup entries.
pub const MAX_NEGATIVE_FONT_ENTRIES: usize = 4_096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct NegativeFontKey {
    codepoint: u32,
    family_hash: u64,
    revision: u32,
}

#[derive(Debug)]
struct MemoryState {
    resident: usize,
    pinned: usize,
    cache_in_flight: usize,
    transient_in_flight: usize,
    transient_uncached: usize,
    live_entries: usize,
    font_collection_revision: u32,
    negative_fonts: HashMap<NegativeFontKey, ()>,
}

impl Default for MemoryState {
    /// Starts a zeroed ledger with an empty current-revision negative cache.
    fn default() -> Self {
        Self {
            resident: 0,
            pinned: 0,
            cache_in_flight: 0,
            transient_in_flight: 0,
            transient_uncached: 0,
            live_entries: 0,
            font_collection_revision: 0,
            negative_fonts: HashMap::new(),
        }
    }
}

#[derive(Debug)]
struct ControllerInner {
    state: Mutex<MemoryState>,
}

/// Safe accounting snapshot suitable for assertions and allocator probes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextMemorySnapshot {
    resident_bytes: usize,
    externally_pinned_bytes: usize,
    cache_reserved_in_flight_bytes: usize,
    transient_reserved_in_flight_bytes: usize,
    transient_uncached_bytes: usize,
    live_entries: usize,
    negative_font_entries: usize,
    font_collection_revision: u32,
}

impl TextMemorySnapshot {
    /// Returns resident LRU payload bytes.
    #[must_use]
    pub const fn resident_bytes(self) -> usize {
        self.resident_bytes
    }
    /// Returns payload bytes evicted from the LRU but held by external strong references.
    #[must_use]
    pub const fn externally_pinned_bytes(self) -> usize {
        self.externally_pinned_bytes
    }
    /// Returns cache-funded in-flight reservations.
    #[must_use]
    pub const fn cache_reserved_in_flight_bytes(self) -> usize {
        self.cache_reserved_in_flight_bytes
    }
    /// Returns transient-funded in-flight reservations.
    #[must_use]
    pub const fn transient_reserved_in_flight_bytes(self) -> usize {
        self.transient_reserved_in_flight_bytes
    }
    /// Returns completed uncached transient payload bytes.
    #[must_use]
    pub const fn transient_uncached_bytes(self) -> usize {
        self.transient_uncached_bytes
    }
    /// Returns current live geometry entry count.
    #[must_use]
    pub const fn live_entries(self) -> usize {
        self.live_entries
    }
    /// Returns bounded negative font entries.
    #[must_use]
    pub const fn negative_font_entries(self) -> usize {
        self.negative_font_entries
    }
    /// Returns the current font collection generation.
    #[must_use]
    pub const fn font_collection_revision(self) -> u32 {
        self.font_collection_revision
    }
    /// Returns whether cache funded bytes satisfy the 768 KiB invariant.
    #[must_use]
    pub const fn cache_budget_is_valid(self) -> bool {
        self.resident_bytes + self.externally_pinned_bytes + self.cache_reserved_in_flight_bytes
            <= TEXT_CACHE_BUDGET_BYTES
    }
    /// Returns whether transient bytes satisfy the 256 KiB invariant.
    #[must_use]
    pub const fn transient_budget_is_valid(self) -> bool {
        self.transient_reserved_in_flight_bytes + self.transient_uncached_bytes
            <= TRANSIENT_TEXT_BUDGET_BYTES
    }
}

/// Cloneable handle to the single linearizable payload accounting state.
#[derive(Clone, Debug)]
pub struct TextMemoryController {
    inner: Arc<ControllerInner>,
}

impl Default for TextMemoryController {
    /// Creates the compact UI memory ledger.
    fn default() -> Self {
        Self::new()
    }
}

impl TextMemoryController {
    /// Creates a controller with 768 KiB cache and 256 KiB transient ceilings.
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Arc::new(ControllerInner {
                state: Mutex::new(MemoryState::default()),
            }),
        }
    }

    /// Returns an atomic snapshot of all capacity and font-cache counters.
    #[must_use]
    pub fn snapshot(&self) -> TextMemorySnapshot {
        let state = self.lock_state();
        TextMemorySnapshot {
            resident_bytes: state.resident,
            externally_pinned_bytes: state.pinned,
            cache_reserved_in_flight_bytes: state.cache_in_flight,
            transient_reserved_in_flight_bytes: state.transient_in_flight,
            transient_uncached_bytes: state.transient_uncached,
            live_entries: state.live_entries,
            negative_font_entries: state.negative_fonts.len(),
            font_collection_revision: state.font_collection_revision,
        }
    }

    /// Records that a font lookup failed, evicting one old key at the fixed capacity.
    pub fn record_missing_font(&self, codepoint: u32, family_hash: u64, revision: u32) {
        let mut state = self.lock_state();
        if state.font_collection_revision != revision {
            state.font_collection_revision = revision;
            state.negative_fonts.clear();
        }
        let key = NegativeFontKey {
            codepoint,
            family_hash,
            revision,
        };
        if state.negative_fonts.len() >= MAX_NEGATIVE_FONT_ENTRIES
            && !state.negative_fonts.contains_key(&key)
            && let Some(oldest) = state.negative_fonts.keys().next().copied()
        {
            state.negative_fonts.remove(&oldest);
        }
        state.negative_fonts.insert(key, ());
    }

    /// Checks the bounded negative font cache and invalidates it on revision changes.
    #[must_use]
    pub fn is_missing_font(&self, codepoint: u32, family_hash: u64, revision: u32) -> bool {
        let mut state = self.lock_state();
        if state.font_collection_revision != revision {
            state.font_collection_revision = revision;
            state.negative_fonts.clear();
        }
        state.negative_fonts.contains_key(&NegativeFontKey {
            codepoint,
            family_hash,
            revision,
        })
    }

    /// Advances the font collection generation and discards all stale negative entries.
    pub fn set_font_collection_revision(&self, revision: u32) {
        let mut state = self.lock_state();
        if state.font_collection_revision != revision {
            state.font_collection_revision = revision;
            state.negative_fonts.clear();
        }
    }

    /// Reserves cache-first bytes before a builder allocates its backing buffer.
    pub(crate) fn try_reserve(&self, bytes: usize) -> Result<PayloadReservationToken, TextError> {
        let mut state = self.lock_state();
        if state.live_entries >= MAX_LIVE_TEXT_ENTRIES || bytes > MAX_SINGLE_PARAGRAPH_BYTES {
            return Err(TextError::BudgetExhausted);
        }
        let cache_used = state
            .resident
            .saturating_add(state.pinned)
            .saturating_add(state.cache_in_flight);
        let cache_room = TEXT_CACHE_BUDGET_BYTES.saturating_sub(cache_used);
        let cache_bytes = bytes.min(cache_room);
        let transient_bytes = bytes - cache_bytes;
        let transient_used = state
            .transient_in_flight
            .saturating_add(state.transient_uncached);
        if transient_used.saturating_add(transient_bytes) > TRANSIENT_TEXT_BUDGET_BYTES {
            return Err(TextError::BudgetExhausted);
        }
        state.live_entries += 1;
        state.cache_in_flight += cache_bytes;
        state.transient_in_flight += transient_bytes;
        Ok(PayloadReservationToken::in_flight(
            Arc::clone(&self.inner),
            cache_bytes,
            transient_bytes,
        ))
    }

    /// Reserves exclusively from the transient ledger before a builder allocates its backing buffer.
    pub(crate) fn try_reserve_transient(
        &self,
        bytes: usize,
    ) -> Result<PayloadReservationToken, TextError> {
        let mut state = self.lock_state();
        if state.live_entries >= MAX_LIVE_TEXT_ENTRIES
            || bytes > MAX_SINGLE_PARAGRAPH_BYTES
            || state
                .transient_in_flight
                .saturating_add(state.transient_uncached)
                .saturating_add(bytes)
                > TRANSIENT_TEXT_BUDGET_BYTES
        {
            return Err(TextError::BudgetExhausted);
        }
        state.live_entries += 1;
        state.transient_in_flight += bytes;
        Ok(PayloadReservationToken::in_flight(
            Arc::clone(&self.inner),
            0,
            bytes,
        ))
    }

    /// Locks the ledger while recovering a poisoned but structurally sound state.
    fn lock_state(&self) -> MutexGuard<'_, MemoryState> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[derive(Debug)]
enum Funding {
    InFlight { cache: usize, transient: usize },
    Resident(usize),
    Pinned(usize),
    Uncached(usize),
    Untracked,
}

/// RAII payload lease; it is stored after the payload so deallocation happens first.
#[derive(Debug)]
pub(crate) struct PayloadReservationToken {
    inner: Option<Arc<ControllerInner>>,
    funding: Mutex<Funding>,
}

impl PayloadReservationToken {
    /// Creates a test and public-layout token that does not change controller counters.
    pub(crate) const fn untracked() -> Self {
        Self {
            inner: None,
            funding: Mutex::new(Funding::Untracked),
        }
    }

    /// Creates a lease from counters already reserved by the controller.
    fn in_flight(inner: Arc<ControllerInner>, cache: usize, transient: usize) -> Self {
        Self {
            inner: Some(inner),
            funding: Mutex::new(Funding::InFlight { cache, transient }),
        }
    }

    /// Returns whether the token funds a resident cache entry.
    pub(crate) fn is_resident(&self) -> bool {
        matches!(*self.lock_funding(), Funding::Resident(_))
    }

    /// Shrinks an upper-bound reservation after the exact final allocation capacity is known.
    pub(crate) fn shrink_to(&self, bytes: usize) -> Result<(), TextError> {
        let mut funding = self.lock_funding();
        let Funding::InFlight {
            mut cache,
            mut transient,
        } = *funding
        else {
            return if matches!(*funding, Funding::Untracked) || bytes == 0 {
                Ok(())
            } else {
                Err(TextError::BudgetExhausted)
            };
        };
        let reserved = cache.saturating_add(transient);
        if bytes > reserved {
            return Err(TextError::BudgetExhausted);
        }
        let refund = reserved - bytes;
        let refund_transient = refund.min(transient);
        transient -= refund_transient;
        let refund_cache = refund - refund_transient;
        cache -= refund_cache;
        if let Some(inner) = self.inner.as_ref() {
            let mut state = inner
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.transient_in_flight = state.transient_in_flight.saturating_sub(refund_transient);
            state.cache_in_flight = state.cache_in_flight.saturating_sub(refund_cache);
        }
        *funding = Funding::InFlight { cache, transient };
        Ok(())
    }

    /// Atomically moves the completed reservation into resident or transient payload accounting.
    pub(crate) fn handoff(&self) -> Result<bool, TextError> {
        let mut funding = self.lock_funding();
        let Funding::InFlight { cache, transient } = *funding else {
            return Ok(false);
        };
        let Some(inner) = self.inner.as_ref() else {
            return Ok(false);
        };
        let exact = cache.saturating_add(transient);
        let mut state = inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let other_cache = state.cache_in_flight.saturating_sub(cache);
        let other_transient = state.transient_in_flight.saturating_sub(transient);
        let can_admit = state
            .resident
            .saturating_add(state.pinned)
            .saturating_add(other_cache)
            .saturating_add(exact)
            <= TEXT_CACHE_BUDGET_BYTES;
        let can_keep_transient = other_transient
            .saturating_add(state.transient_uncached)
            .saturating_add(exact)
            <= TRANSIENT_TEXT_BUDGET_BYTES;
        if !can_admit && !can_keep_transient {
            return Err(TextError::BudgetExhausted);
        }
        state.cache_in_flight = other_cache;
        state.transient_in_flight = other_transient;
        if can_admit {
            state.resident += exact;
            *funding = Funding::Resident(exact);
            return Ok(true);
        }
        state.transient_uncached += exact;
        *funding = Funding::Uncached(exact);
        Ok(false)
    }

    /// Moves an evicted cache lease to pinned accounting if external strong references survive.
    pub(crate) fn mark_evicted(&self, externally_pinned: bool) {
        if !externally_pinned {
            return;
        }
        let mut funding = self.lock_funding();
        let Funding::Resident(bytes) = *funding else {
            return;
        };
        let Some(inner) = self.inner.as_ref() else {
            return;
        };
        let mut state = inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.resident = state.resident.saturating_sub(bytes);
        state.pinned = state.pinned.saturating_add(bytes);
        *funding = Funding::Pinned(bytes);
    }

    /// Locks token state before the controller to preserve the cache-to-controller lock order.
    fn lock_funding(&self) -> MutexGuard<'_, Funding> {
        self.funding
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Drop for PayloadReservationToken {
    /// Refunds capacity only after the preceding payload field has been destroyed.
    fn drop(&mut self) {
        let Some(inner) = self.inner.as_ref() else {
            return;
        };
        let funding = self
            .funding
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let counted = matches!(
            *funding,
            Funding::InFlight { .. }
                | Funding::Resident(_)
                | Funding::Pinned(_)
                | Funding::Uncached(_)
        );
        let mut state = inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match *funding {
            Funding::InFlight { cache, transient } => {
                state.cache_in_flight = state.cache_in_flight.saturating_sub(cache);
                state.transient_in_flight = state.transient_in_flight.saturating_sub(transient);
            }
            Funding::Resident(bytes) => state.resident = state.resident.saturating_sub(bytes),
            Funding::Pinned(bytes) => state.pinned = state.pinned.saturating_sub(bytes),
            Funding::Uncached(bytes) => {
                state.transient_uncached = state.transient_uncached.saturating_sub(bytes);
            }
            Funding::Untracked => {}
        }
        if counted {
            state.live_entries = state.live_entries.saturating_sub(1);
        }
        *funding = Funding::Untracked;
    }
}
