// @author kongweiguang

//! Fixed-capacity FIFO fact sink for allocation-free diagnostic capture.

use crate::DiagnosticFact;

/// Fixed-size overwrite-oldest ring buffer for copy-only facts.
#[derive(Clone, Debug)]
pub struct DiagnosticSink<const N: usize = 256> {
    entries: [DiagnosticFact; N],
    head: usize,
    len: usize,
    dropped: u64,
}

impl<const N: usize> Default for DiagnosticSink<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> DiagnosticSink<N> {
    /// Creates an empty ring with no heap allocation.
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: [DiagnosticFact::default(); N],
            head: 0,
            len: 0,
            dropped: 0,
        }
    }

    /// Inserts a fact, overwriting the oldest fact when the fixed ring is full.
    pub fn push(&mut self, fact: DiagnosticFact) {
        if N == 0 {
            self.dropped = self.dropped.saturating_add(1);
            return;
        }
        if self.len < N {
            let index = (self.head + self.len) % N;
            self.entries[index] = fact;
            self.len += 1;
        } else {
            self.entries[self.head] = fact;
            self.head = (self.head + 1) % N;
            self.dropped = self.dropped.saturating_add(1);
        }
    }

    /// Iterates over facts from oldest to newest without changing the ring.
    pub fn iter(&self) -> DiagnosticSinkIter<'_, N> {
        DiagnosticSinkIter {
            sink: self,
            offset: 0,
        }
    }

    /// Removes and yields every retained fact in FIFO order.
    pub fn drain(&mut self) -> DiagnosticSinkDrain<'_, N> {
        let remaining = self.len;
        DiagnosticSinkDrain {
            sink: self,
            remaining,
        }
    }

    /// Returns the number of currently retained facts.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns whether the ring currently has no facts.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Returns the cumulative number of overwritten or zero-capacity facts.
    #[must_use]
    pub const fn dropped_count(&self) -> u64 {
        self.dropped
    }

    /// Removes all entries and resets the ring counters.
    pub fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
        self.dropped = 0;
    }

    fn pop_oldest(&mut self) -> Option<DiagnosticFact> {
        if self.len == 0 || N == 0 {
            return None;
        }
        let fact = self.entries[self.head];
        self.head = (self.head + 1) % N;
        self.len -= 1;
        if self.len == 0 {
            self.head = 0;
        }
        Some(fact)
    }
}

/// Borrowed FIFO iterator over a diagnostic sink.
#[derive(Debug)]
pub struct DiagnosticSinkIter<'a, const N: usize> {
    sink: &'a DiagnosticSink<N>,
    offset: usize,
}

impl<const N: usize> Iterator for DiagnosticSinkIter<'_, N> {
    type Item = DiagnosticFact;

    fn next(&mut self) -> Option<Self::Item> {
        if self.offset >= self.sink.len {
            return None;
        }
        let index = (self.sink.head + self.offset) % N;
        self.offset += 1;
        Some(self.sink.entries[index])
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.sink.len.saturating_sub(self.offset);
        (remaining, Some(remaining))
    }
}

impl<const N: usize> ExactSizeIterator for DiagnosticSinkIter<'_, N> {}

/// Mutable FIFO drain iterator; each `next` releases one ring slot.
#[derive(Debug)]
pub struct DiagnosticSinkDrain<'a, const N: usize> {
    sink: &'a mut DiagnosticSink<N>,
    remaining: usize,
}

impl<const N: usize> Iterator for DiagnosticSinkDrain<'_, N> {
    type Item = DiagnosticFact;

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        self.remaining -= 1;
        self.sink.pop_oldest()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl<const N: usize> ExactSizeIterator for DiagnosticSinkDrain<'_, N> {}

impl<const N: usize> Drop for DiagnosticSinkDrain<'_, N> {
    fn drop(&mut self) {
        while self.remaining > 0 {
            self.remaining -= 1;
            let _ = self.sink.pop_oldest();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DiagnosticSink;
    use crate::{DiagCode, DiagnosticFact, FactDetail};
    use kpui_types::{NodeId, Revision, ScopeId, SourceSite};

    fn fact(frame: u64) -> DiagnosticFact {
        DiagnosticFact::new(
            DiagCode::IdleWakeupLeak,
            frame,
            Revision(frame),
            ScopeId::INVALID,
            NodeId::INVALID,
            SourceSite::synthetic("sink.rs", frame as u32, 1),
            FactDetail::None,
        )
    }

    /// Checks wraparound order, overwrite accounting, draining, and clearing.
    #[test]
    fn ring_wraparound_drop_drain_and_clear() {
        let mut sink = DiagnosticSink::<3>::new();
        sink.push(fact(1));
        sink.push(fact(2));
        sink.push(fact(3));
        sink.push(fact(4));
        assert_eq!(sink.dropped_count(), 1);
        assert_eq!(
            sink.iter().map(|item| item.frame).collect::<Vec<_>>(),
            [2, 3, 4]
        );
        assert_eq!(
            sink.drain().map(|item| item.frame).collect::<Vec<_>>(),
            [2, 3, 4]
        );
        assert!(sink.is_empty());
        sink.push(fact(9));
        sink.clear();
        assert_eq!(sink.len(), 0);
        assert_eq!(sink.dropped_count(), 0);
        assert_eq!(DiagnosticSink::<0>::new().dropped_count(), 0);
    }

    /// Dropping a partially consumed drain discards its remaining snapshot.
    #[test]
    fn partial_drain_drop_removes_remaining_entries() {
        let mut sink = DiagnosticSink::<4>::new();
        sink.push(fact(1));
        sink.push(fact(2));
        {
            let mut drain = sink.drain();
            assert_eq!(drain.next().map(|item| item.frame), Some(1));
        }
        assert!(sink.is_empty());
    }
}
