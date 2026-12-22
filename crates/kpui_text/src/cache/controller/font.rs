// @author kongweiguang

//! Monotonic font generations and coalesced missing-font lookups.

use super::{MAX_NEGATIVE_FONT_ENTRIES, TextMemoryController};
use kpui_types::Revision;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct NegativeFontKey {
    codepoint: u32,
    family_hash: u64,
    revision: Revision,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LookupCompletion {
    Missing,
    Found,
    Stale,
}

#[derive(Debug, Default)]
struct LookupSignal {
    result: Mutex<Option<LookupCompletion>>,
    ready: Condvar,
}

impl LookupSignal {
    /// Publishes one lookup result and wakes all workers sharing this key.
    fn complete(&self, completion: LookupCompletion) {
        let mut result = self
            .result
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if result.is_none() {
            *result = Some(completion);
            self.ready.notify_all();
        }
    }

    /// Waits without holding the controller font-state lock.
    fn wait(&self) -> LookupCompletion {
        let mut result = self
            .result
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while result.is_none() {
            result = self
                .ready
                .wait(result)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        result.unwrap_or(LookupCompletion::Stale)
    }
}

#[derive(Debug)]
struct FontState {
    revision: Revision,
    negative: HashSet<NegativeFontKey>,
    in_flight: HashMap<NegativeFontKey, Arc<LookupSignal>>,
}

impl Default for FontState {
    fn default() -> Self {
        Self {
            revision: Revision::ZERO,
            negative: HashSet::new(),
            in_flight: HashMap::new(),
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct FontCache {
    state: Mutex<FontState>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct FontSnapshot {
    pub(super) revision: Revision,
    pub(super) negative_entries: usize,
}

impl FontCache {
    /// Returns a consistent snapshot of revision and bounded negative entries.
    pub(super) fn snapshot(&self) -> FontSnapshot {
        let state = self.lock_state();
        FontSnapshot {
            revision: state.revision,
            negative_entries: state.negative.len(),
        }
    }

    /// Locks font-cache state and recovers the inner state after poisoning.
    fn lock_state(&self) -> MutexGuard<'_, FontState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Converts supported worker revision representations to the controller's full-width stamp.
pub trait IntoFontRevision {
    /// Returns the full-width font collection generation.
    fn into_font_revision(self) -> Revision;
}

impl IntoFontRevision for Revision {
    fn into_font_revision(self) -> Revision {
        self
    }
}

impl IntoFontRevision for u32 {
    fn into_font_revision(self) -> Revision {
        Revision(u64::from(self))
    }
}

/// Result of starting or joining a missing-font lookup for one font generation.
#[non_exhaustive]
#[derive(Debug)]
pub enum FontLookupResult {
    /// A negative entry already exists for this codepoint and family.
    KnownMissing,
    /// A coalesced lookup completed and found a usable font.
    Found,
    /// The supplied generation is older than the controller's current generation.
    Stale,
    /// This caller owns the lookup and must finish the guard after querying fonts.
    Leader(MissingFontGuard),
}

/// RAII owner for a coalesced lookup; dropping it wakes waiters with a stale result.
#[derive(Debug)]
pub struct MissingFontGuard {
    inner: Arc<super::ControllerInner>,
    key: NegativeFontKey,
    signal: Arc<LookupSignal>,
    completed: bool,
}

impl MissingFontGuard {
    /// Completes the shared lookup and records a negative entry when the font is missing.
    pub fn finish(mut self, is_missing: bool) {
        self.complete(if is_missing {
            LookupCompletion::Missing
        } else {
            LookupCompletion::Found
        });
        self.completed = true;
    }

    /// Applies a result only while the lookup's generation and ownership remain current.
    fn complete(&self, requested: LookupCompletion) {
        let font = &self.inner.font;
        let mut state = font.lock_state();
        let owns_key = state
            .in_flight
            .get(&self.key)
            .is_some_and(|known| Arc::ptr_eq(known, &self.signal));
        let completion = if state.revision == self.key.revision && owns_key {
            if requested == LookupCompletion::Missing {
                insert_negative(&mut state, self.key);
            }
            state.in_flight.remove(&self.key);
            requested
        } else {
            LookupCompletion::Stale
        };
        self.signal.complete(completion);
    }
}

impl Drop for MissingFontGuard {
    /// Releases abandoned lookups so waiters can observe a stale result and retry.
    fn drop(&mut self) {
        if !self.completed {
            self.complete(LookupCompletion::Stale);
        }
    }
}

impl TextMemoryController {
    /// Returns the current monotonic font-collection revision.
    #[must_use]
    pub fn font_revision(&self) -> Revision {
        self.inner.font.lock_state().revision
    }

    /// Advances the font generation and invalidates negative entries and in-flight lookups.
    pub fn advance_font_revision(&self) -> Revision {
        let mut state = self.inner.font.lock_state();
        let next = state.revision.next();
        advance_to(&mut state, next);
        state.revision
    }

    /// Adopts a newer observed generation and ignores older workers without regression.
    pub(crate) fn observe_font_revision(&self, revision: Revision) -> Revision {
        let mut state = self.inner.font.lock_state();
        advance_to(&mut state, revision);
        state.revision
    }

    /// Runs a short publication step while the expected generation cannot advance.
    pub(crate) fn with_current_font_revision<T>(
        &self,
        expected: Revision,
        publish: impl FnOnce() -> T,
    ) -> Option<T> {
        let state = self.inner.font.lock_state();
        (state.revision == expected).then(publish)
    }

    /// Records a missing font without allowing stale workers to mutate current entries.
    pub fn record_missing_font(
        &self,
        codepoint: u32,
        family_hash: u64,
        revision: impl IntoFontRevision,
    ) {
        let revision = revision.into_font_revision();
        let mut state = self.inner.font.lock_state();
        if revision < state.revision {
            return;
        }
        advance_to(&mut state, revision);
        insert_negative(
            &mut state,
            NegativeFontKey {
                codepoint,
                family_hash,
                revision,
            },
        );
    }

    /// Checks the bounded negative cache and leaves it unchanged for stale workers.
    #[must_use]
    pub fn is_missing_font(
        &self,
        codepoint: u32,
        family_hash: u64,
        revision: impl IntoFontRevision,
    ) -> bool {
        let revision = revision.into_font_revision();
        let mut state = self.inner.font.lock_state();
        if revision < state.revision {
            return false;
        }
        advance_to(&mut state, revision);
        state.negative.contains(&NegativeFontKey {
            codepoint,
            family_hash,
            revision,
        })
    }

    /// Preserves the earlier `u32` setter while applying only forward generation changes.
    pub fn set_font_collection_revision(&self, revision: u32) {
        self.observe_font_revision(Revision(u64::from(revision)));
    }

    /// Joins an identical in-flight lookup or creates the single worker allowed to query fonts.
    pub fn begin_missing_font_lookup(
        &self,
        codepoint: u32,
        family_hash: u64,
        revision: impl IntoFontRevision,
    ) -> FontLookupResult {
        let revision = revision.into_font_revision();
        let key = NegativeFontKey {
            codepoint,
            family_hash,
            revision,
        };
        let signal = {
            let mut state = self.inner.font.lock_state();
            if revision < state.revision {
                return FontLookupResult::Stale;
            }
            advance_to(&mut state, revision);
            if state.negative.contains(&key) {
                return FontLookupResult::KnownMissing;
            }
            if let Some(signal) = state.in_flight.get(&key) {
                Arc::clone(signal)
            } else {
                let signal = Arc::new(LookupSignal::default());
                state.in_flight.insert(key, Arc::clone(&signal));
                return FontLookupResult::Leader(MissingFontGuard {
                    inner: Arc::clone(&self.inner),
                    key,
                    signal,
                    completed: false,
                });
            }
        };
        match signal.wait() {
            LookupCompletion::Missing => FontLookupResult::KnownMissing,
            LookupCompletion::Found => FontLookupResult::Found,
            LookupCompletion::Stale => FontLookupResult::Stale,
        }
    }
}

/// Moves the generation forward and expires all work bound to older font collections.
fn advance_to(state: &mut FontState, revision: Revision) {
    if revision <= state.revision {
        return;
    }
    state.revision = revision;
    state.negative.clear();
    for signal in state.in_flight.drain().map(|(_, signal)| signal) {
        signal.complete(LookupCompletion::Stale);
    }
}

/// Inserts a negative result while retaining the fixed entry ceiling.
fn insert_negative(state: &mut FontState, key: NegativeFontKey) {
    if state.negative.contains(&key) {
        return;
    }
    if state.negative.len() >= MAX_NEGATIVE_FONT_ENTRIES
        && let Some(oldest) = state.negative.iter().next().copied()
    {
        state.negative.remove(&oldest);
    }
    state.negative.insert(key);
}
