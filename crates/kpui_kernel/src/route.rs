// @author kongweiguang

//! Independent generational route and signal arenas with permanent upper-bound retirement.

use core::marker::PhantomData;
use core::num::NonZeroU32;
use kpui_types::{RouteId, SignalId, next_generation};

/// Arena allocation failed because every representable slot index is occupied or retired.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArenaExhausted;

trait ArenaKey: Copy {
    fn from_parts(index: u32, generation: NonZeroU32) -> Self;
    fn index(self) -> u32;
    fn generation(self) -> u32;
}

impl ArenaKey for RouteId {
    fn from_parts(index: u32, generation: NonZeroU32) -> Self {
        Self::new(index, generation)
    }

    fn index(self) -> u32 {
        self.index()
    }

    fn generation(self) -> u32 {
        self.generation()
    }
}

impl ArenaKey for SignalId {
    fn from_parts(index: u32, generation: NonZeroU32) -> Self {
        Self::new(index, generation)
    }

    fn index(self) -> u32 {
        self.index()
    }

    fn generation(self) -> u32 {
        self.generation()
    }
}

#[derive(Debug)]
struct Slot<T> {
    generation: u32,
    retired: bool,
    value: Option<T>,
}

#[derive(Debug)]
struct GenerationalArena<T, K: ArenaKey> {
    slots: Vec<Slot<T>>,
    free: Vec<u32>,
    live: usize,
    marker: PhantomData<fn() -> K>,
}

impl<T, K: ArenaKey> Default for GenerationalArena<T, K> {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            free: Vec::new(),
            live: 0,
            marker: PhantomData,
        }
    }
}

impl<T, K: ArenaKey> GenerationalArena<T, K> {
    fn insert(&mut self, value: T) -> Result<K, ArenaExhausted> {
        if let Some(index) = self.free.pop() {
            let slot = self.slots.get_mut(index as usize).ok_or(ArenaExhausted)?;
            if slot.retired || slot.value.is_some() {
                return Err(ArenaExhausted);
            }
            let generation = NonZeroU32::new(slot.generation).ok_or(ArenaExhausted)?;
            slot.value = Some(value);
            self.live += 1;
            return Ok(K::from_parts(index, generation));
        }

        let index = u32::try_from(self.slots.len()).map_err(|_| ArenaExhausted)?;
        let generation = NonZeroU32::MIN;
        self.slots.push(Slot {
            generation: generation.get(),
            retired: false,
            value: Some(value),
        });
        self.live += 1;
        Ok(K::from_parts(index, generation))
    }

    fn get(&self, id: K) -> Option<&T> {
        self.slot(id).and_then(|slot| slot.value.as_ref())
    }

    fn get_mut(&mut self, id: K) -> Option<&mut T> {
        let slot = self.slots.get_mut(id.index() as usize)?;
        (id.generation() != 0 && !slot.retired && slot.generation == id.generation())
            .then_some(slot)
            .and_then(|slot| slot.value.as_mut())
    }

    fn retire(&mut self, id: K) -> Option<T> {
        let slot = self.slots.get_mut(id.index() as usize)?;
        if id.generation() == 0 || slot.retired || slot.generation != id.generation() {
            return None;
        }
        let value = slot.value.take()?;
        self.live = self.live.saturating_sub(1);
        if let Some(generation) = next_generation(slot.generation) {
            slot.generation = generation;
            self.free.push(id.index());
        } else {
            slot.retired = true;
        }
        Some(value)
    }

    fn slot(&self, id: K) -> Option<&Slot<T>> {
        self.slots.get(id.index() as usize).filter(|slot| {
            id.generation() != 0 && !slot.retired && slot.generation == id.generation()
        })
    }

    fn is_alive(&self, id: K) -> bool {
        self.slot(id).is_some_and(|slot| slot.value.is_some())
    }

    #[cfg(test)]
    fn force_generation(&mut self, index: usize, generation: u32) {
        if let Some(slot) = self.slots.get_mut(index) {
            slot.generation = generation;
        }
    }
}

/// Generational storage for route targets, independent of every target domain or scope generation.
#[derive(Debug)]
pub struct RouteArena<T> {
    inner: GenerationalArena<T, RouteId>,
}

impl<T> Default for RouteArena<T> {
    fn default() -> Self {
        Self {
            inner: GenerationalArena::default(),
        }
    }
}

impl<T> RouteArena<T> {
    /// Allocates a route slot with its own nonzero generation.
    pub fn insert(&mut self, target: T) -> Result<RouteId, ArenaExhausted> {
        self.inner.insert(target)
    }

    /// Returns the live target for an exact route generation.
    #[must_use]
    pub fn get(&self, route: RouteId) -> Option<&T> {
        self.inner.get(route)
    }

    /// Returns mutable access to a live target.
    pub fn get_mut(&mut self, route: RouteId) -> Option<&mut T> {
        self.inner.get_mut(route)
    }

    /// Retires a route, permanently closing the slot when its generation is `u32::MAX`.
    pub fn retire(&mut self, route: RouteId) -> Option<T> {
        self.inner.retire(route)
    }

    /// Reports whether a route generation currently resolves to a target.
    #[must_use]
    pub fn is_alive(&self, route: RouteId) -> bool {
        self.inner.is_alive(route)
    }

    /// Returns the number of live route targets.
    #[must_use]
    pub fn len(&self) -> usize {
        self.inner.live
    }

    /// Reports whether the route arena contains no live targets.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.live == 0
    }

    #[cfg(test)]
    pub(crate) fn force_generation(&mut self, route: RouteId, generation: u32) {
        self.inner
            .force_generation(route.index() as usize, generation);
    }
}

/// Independent generational allocator for presentation signals.
#[derive(Debug, Default)]
pub struct SignalArena {
    inner: GenerationalArena<(), SignalId>,
}

impl SignalArena {
    /// Allocates a live signal identity.
    pub fn insert(&mut self) -> Result<SignalId, ArenaExhausted> {
        self.inner.insert(())
    }

    /// Retires a signal identity and advances its independent generation.
    pub fn retire(&mut self, signal: SignalId) -> bool {
        self.inner.retire(signal).is_some()
    }

    /// Reports whether the exact signal generation is live.
    #[must_use]
    pub fn is_alive(&self, signal: SignalId) -> bool {
        self.inner.is_alive(signal)
    }

    #[cfg(test)]
    fn force_generation(&mut self, signal: SignalId, generation: u32) {
        self.inner
            .force_generation(signal.index() as usize, generation);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_and_signal_generations_are_independent_and_permanently_retire_at_max() {
        let mut routes = RouteArena::default();
        let mut signals = SignalArena::default();
        let route = routes.insert("target").unwrap();
        let signal = signals.insert().unwrap();
        assert_eq!(route.index(), signal.index());
        assert_eq!(route.generation(), signal.generation());

        routes.force_generation(route, u32::MAX);
        signals.force_generation(signal, u32::MAX);
        let max_route = RouteId::new(route.index(), NonZeroU32::new(u32::MAX).unwrap());
        let max_signal = SignalId::new(signal.index(), NonZeroU32::new(u32::MAX).unwrap());
        assert_eq!(routes.retire(max_route), Some("target"));
        assert!(signals.retire(max_signal));

        let next_route = routes.insert("next").unwrap();
        let next_signal = signals.insert().unwrap();
        assert_ne!(next_route.index(), max_route.index());
        assert_ne!(next_signal.index(), max_signal.index());
    }
}
