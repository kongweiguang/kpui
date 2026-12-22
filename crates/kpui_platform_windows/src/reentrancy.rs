// @author kongweiguang

//! RAII callback-depth tracking, bounded deferral, and an FFI unwind barrier.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};

/// Callback nesting counter owned by one UI-thread host.
#[derive(Debug, Default)]
pub(crate) struct CallbackDepth {
    depth: AtomicU32,
}

/// Failure to enter a callback because the depth counter is exhausted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CallbackDepthExhausted;

impl CallbackDepth {
    /// Enters one callback level and returns an RAII guard that restores the prior depth.
    pub(crate) fn enter(&self) -> Result<CallbackDepthGuard<'_>, CallbackDepthExhausted> {
        self.depth
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |depth| {
                depth.checked_add(1)
            })
            .map_err(|_| CallbackDepthExhausted)?;
        Ok(CallbackDepthGuard { owner: &self.depth })
    }

    /// Returns the currently active callback depth.
    #[cfg(test)]
    pub(crate) fn get(&self) -> u32 {
        self.depth.load(Ordering::SeqCst)
    }
}

/// Scope guard that restores callback depth on normal return and unwinding.
pub(crate) struct CallbackDepthGuard<'a> {
    owner: &'a AtomicU32,
}

impl Drop for CallbackDepthGuard<'_> {
    fn drop(&mut self) {
        self.owner.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Fixed-capacity FIFO queue that never grows while a native callback is active.
#[derive(Debug)]
pub(crate) struct DeferredPlatformQueue<T> {
    capacity: usize,
    entries: VecDeque<T>,
}

impl<T> DeferredPlatformQueue<T> {
    /// Reserves the bounded queue storage before entering any OS callback.
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            capacity,
            entries: VecDeque::with_capacity(capacity),
        }
    }

    /// Enqueues an item unless the configured capacity is already full.
    pub(crate) fn push(&mut self, item: T) -> Result<(), T> {
        if self.entries.len() >= self.capacity {
            return Err(item);
        }
        self.entries.push_back(item);
        Ok(())
    }

    /// Replaces an equivalent queued item, or appends it when capacity allows.
    pub(crate) fn push_coalesced(
        &mut self,
        item: T,
        equivalent: impl FnMut(&T) -> bool,
    ) -> Result<(), T> {
        if let Some(index) = self.entries.iter().position(equivalent)
            && let Some(existing) = self.entries.get_mut(index)
        {
            *existing = item;
            return Ok(());
        }
        self.push(item)
    }

    /// Removes the oldest deferred item.
    pub(crate) fn pop(&mut self) -> Option<T> {
        self.entries.pop_front()
    }

    /// Returns the number of queued entries.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether the queue contains no entries.
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Aborts if a panic attempts to cross the native callback ABI boundary.
pub(crate) struct CallbackBoundary<'a> {
    _depth: CallbackDepthGuard<'a>,
    panicking_on_entry: bool,
}

impl<'a> CallbackBoundary<'a> {
    /// Enters a callback and arms process abort for a new unwind across the ABI boundary.
    pub(crate) fn enter(depth: &'a CallbackDepth) -> Result<Self, CallbackDepthExhausted> {
        Ok(Self {
            _depth: depth.enter()?,
            panicking_on_entry: std::thread::panicking(),
        })
    }
}

impl Drop for CallbackBoundary<'_> {
    fn drop(&mut self) {
        if !self.panicking_on_entry && std::thread::panicking() {
            std::process::abort();
        }
    }
}
