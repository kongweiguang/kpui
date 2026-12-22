// @author kongweiguang

//! Monotonic virtual milliseconds and ordered deterministic timer delivery.

use core::fmt;
use std::collections::{BTreeMap, HashMap};

/// Opaque identity for one scheduled virtual timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TimerId(u64);

impl TimerId {
    /// Returns the stable timer sequence number.
    #[must_use]
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// Failure returned when virtual time or the timer identity space is exhausted.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockError {
    /// Adding milliseconds exceeded the `u64` time domain.
    TimeOverflow,
    /// No unused timer identity remains.
    TimerIdExhausted,
    /// The requested target precedes the current virtual time.
    TimeWentBackwards,
}

impl fmt::Display for ClockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "manual clock error: {self:?}")
    }
}

impl core::error::Error for ClockError {}

/// Result of one monotonic clock step, including timers due at its endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClockAdvance {
    from_ms: u64,
    to_ms: u64,
    fired: Vec<TimerId>,
}

impl ClockAdvance {
    /// Returns the time before this step.
    #[must_use]
    pub const fn from_ms(&self) -> u64 {
        self.from_ms
    }

    /// Returns the time after this step.
    #[must_use]
    pub const fn to_ms(&self) -> u64 {
        self.to_ms
    }

    /// Returns timers in deadline order and then insertion order.
    #[must_use]
    pub fn fired(&self) -> &[TimerId] {
        &self.fired
    }
}

/// Deterministic monotonic clock with no operating-system waits.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ManualClock {
    now_ms: u64,
    next_timer_id: u64,
    deadlines: BTreeMap<(u64, u64), TimerId>,
    live_timers: HashMap<TimerId, u64>,
}

impl ManualClock {
    /// Creates a clock at virtual time zero with no pending timers.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the current virtual time in milliseconds.
    #[must_use]
    pub const fn now_ms(&self) -> u64 {
        self.now_ms
    }

    /// Schedules a timer relative to the current virtual time.
    pub fn schedule_after_ms(&mut self, delay_ms: u64) -> Result<TimerId, ClockError> {
        let deadline = self
            .now_ms
            .checked_add(delay_ms)
            .ok_or(ClockError::TimeOverflow)?;
        self.next_timer_id = self
            .next_timer_id
            .checked_add(1)
            .ok_or(ClockError::TimerIdExhausted)?;
        let id = TimerId(self.next_timer_id);
        self.deadlines.insert((deadline, id.0), id);
        self.live_timers.insert(id, deadline);
        Ok(id)
    }

    /// Cancels an exact live timer without changing virtual time.
    pub fn cancel(&mut self, id: TimerId) -> bool {
        let Some(deadline) = self.live_timers.remove(&id) else {
            return false;
        };
        self.deadlines.remove(&(deadline, id.0));
        true
    }

    /// Advances time by an exact number of milliseconds and fires every due timer once.
    pub fn advance_ms(&mut self, millis: u64) -> Result<ClockAdvance, ClockError> {
        let target = self
            .now_ms
            .checked_add(millis)
            .ok_or(ClockError::TimeOverflow)?;
        self.advance_to_ms(target)
    }

    /// Advances to a nondecreasing timestamp and returns due timers in stable order.
    pub fn advance_to_ms(&mut self, target_ms: u64) -> Result<ClockAdvance, ClockError> {
        if target_ms < self.now_ms {
            return Err(ClockError::TimeWentBackwards);
        }
        let from_ms = self.now_ms;
        self.now_ms = target_ms;
        let due_keys = self
            .deadlines
            .range(..=(target_ms, u64::MAX))
            .map(|(key, _)| *key)
            .collect::<Vec<_>>();
        let mut fired = Vec::with_capacity(due_keys.len());
        for key in due_keys {
            if let Some(id) = self.deadlines.remove(&key) {
                self.live_timers.remove(&id);
                fired.push(id);
            }
        }
        Ok(ClockAdvance {
            from_ms,
            to_ms: target_ms,
            fired,
        })
    }

    /// Returns the number of timers waiting for a future virtual time.
    #[must_use]
    pub fn pending_timer_count(&self) -> usize {
        self.live_timers.len()
    }
}
