// @author kongweiguang

//! Synthetic input records and reproducible seeded event logs.

use crate::TimerId;
use core::fmt;
use kpui::platform::PlatformEvent;

/// Normalized synthetic event accepted by `TestHost::dispatch`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum TestEvent {
    /// Moves the pointer over a canonical logical path.
    PointerMoved { path: Option<String> },
    /// Presses or releases a pointer button at a canonical logical path.
    PointerButton {
        path: String,
        button: u16,
        pressed: bool,
    },
    /// Changes keyboard focus to a canonical logical path or clears focus.
    FocusChanged(Option<String>),
    /// Injects a normalized keyboard transition.
    KeyInput {
        virtual_key: u32,
        pressed: bool,
        modifiers: u16,
    },
    /// Injects committed text.
    TextInput(String),
    /// Wraps an existing platform event for the mock host.
    Platform(PlatformEvent),
    /// Delivers one timer fired by `ManualClock`.
    TimerFired(TimerId),
    /// Application-defined deterministic message.
    User { kind: u32, value: u64 },
}

impl TestEvent {
    /// Creates a primary-button click pair addressed by one canonical node path.
    #[must_use]
    pub fn click(path: impl Into<String>) -> [Self; 2] {
        let path = path.into();
        [
            Self::PointerButton {
                path: path.clone(),
                button: 0,
                pressed: true,
            },
            Self::PointerButton {
                path,
                button: 0,
                pressed: false,
            },
        ]
    }
}

impl fmt::Display for TestEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

/// Seeded replay log with a local, stable xorshift generator.
#[derive(Clone, Debug, PartialEq)]
pub struct EventLog {
    seed: u64,
    random_state: u64,
    events: Vec<TestEvent>,
}

impl EventLog {
    /// Creates an empty event log whose next generated event is determined by `seed`.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        let random_state = if seed == 0 {
            0x9e37_79b9_7f4a_7c15
        } else {
            seed
        };
        Self {
            seed,
            random_state,
            events: Vec::new(),
        }
    }

    /// Returns the replay seed.
    #[must_use]
    pub const fn seed(&self) -> u64 {
        self.seed
    }

    /// Returns the ordered events recorded so far.
    #[must_use]
    pub fn events(&self) -> &[TestEvent] {
        &self.events
    }

    /// Appends one explicit synthetic event.
    pub fn record(&mut self, event: TestEvent) {
        self.events.push(event);
    }

    /// Generates and records one reproducible application event.
    pub fn generate_next(&mut self) -> TestEvent {
        let value = self.next_random();
        let event = TestEvent::User {
            kind: (value & 3) as u32,
            value: value.rotate_left(17),
        };
        self.events.push(event.clone());
        event
    }

    /// Replays every event in order through a caller-provided dispatcher.
    pub fn replay_with<E>(
        &self,
        mut dispatch: impl FnMut(&TestEvent) -> Result<(), E>,
    ) -> Result<(), E> {
        for event in &self.events {
            dispatch(event)?;
        }
        Ok(())
    }

    /// Advances the fixed xorshift generator and returns its next 64-bit word.
    fn next_random(&mut self) -> u64 {
        let mut value = self.random_state;
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        self.random_state = value;
        value
    }
}
