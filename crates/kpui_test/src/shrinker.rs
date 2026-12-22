// @author kongweiguang

//! Deterministic binary delta debugging for reproducible event failures.

use crate::TestEvent;
use core::fmt::Write as _;

/// Minimal event sequence and its seed-bound replay text.
#[derive(Clone, Debug, PartialEq)]
pub struct ShrinkResult {
    seed: u64,
    events: Vec<TestEvent>,
    failure_preserved: bool,
    attempts: usize,
}

impl ShrinkResult {
    /// Returns the seed used by the original replay.
    #[must_use]
    pub const fn seed(&self) -> u64 {
        self.seed
    }

    /// Returns the reduced event sequence.
    #[must_use]
    pub fn events(&self) -> &[TestEvent] {
        &self.events
    }

    /// Reports whether the reduced sequence still triggers the supplied predicate.
    #[must_use]
    pub const fn failure_preserved(&self) -> bool {
        self.failure_preserved
    }

    /// Returns the number of candidate subsequences tested.
    #[must_use]
    pub const fn attempts(&self) -> usize {
        self.attempts
    }

    /// Returns a stable text block that can be copied into a replay test.
    #[must_use]
    pub fn replay_printout(&self) -> String {
        let mut output = format!("seed={}\n", self.seed);
        for (index, event) in self.events.iter().enumerate() {
            let _ = writeln!(output, "{index}: {event}");
        }
        output
    }
}

/// Shrinks a failing sequence by repeatedly removing deterministic contiguous chunks.
pub fn shrink_event_sequence(
    seed: u64,
    events: &[TestEvent],
    mut still_fails: impl FnMut(&[TestEvent]) -> bool,
) -> ShrinkResult {
    let mut current = events.to_vec();
    let mut attempts = 1usize;
    if !still_fails(&current) {
        return ShrinkResult {
            seed,
            events: current,
            failure_preserved: false,
            attempts,
        };
    }

    let mut granularity = 2usize;
    while current.len() >= 2 {
        let chunk_size = current.len().div_ceil(granularity);
        let mut reduced = false;
        for start in (0..current.len()).step_by(chunk_size) {
            let end = start.saturating_add(chunk_size).min(current.len());
            let candidate = current
                .iter()
                .enumerate()
                .filter(|(index, _)| *index < start || *index >= end)
                .map(|(_, event)| event.clone())
                .collect::<Vec<_>>();
            attempts = attempts.saturating_add(1);
            if still_fails(&candidate) {
                current = candidate;
                granularity = granularity.saturating_sub(1).max(2);
                reduced = true;
                break;
            }
        }
        if reduced {
            continue;
        }
        if granularity >= current.len() {
            break;
        }
        granularity = granularity.saturating_mul(2).min(current.len());
    }

    ShrinkResult {
        seed,
        events: current,
        failure_preserved: true,
        attempts,
    }
}
