// @author kongweiguang

//! Synthetic input records and reproducible seeded event logs.

use crate::TimerId;
use core::fmt;
use kpui::platform::PlatformEvent;
use kpui_types::{NodeKey, Point, Px, SignalId, Size};
use std::num::NonZeroU32;

/// Default deterministic event seed shared by the acceptance fuzz suite.
pub(crate) const DEFAULT_EVENT_SEED: u64 = 0x4b50_5549_0000_0001;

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
    /// Changes pointer capture to a canonical logical path or clears capture.
    CaptureChanged(Option<String>),
    /// Changes an explicit active owner independently of pointer capture.
    ActiveChanged { path: String, active: bool },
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
    /// Advances virtual time; timers due at the endpoint are dispatched in deadline order.
    ClockAdvanced { millis: u64 },
    /// Applies one domain message to the selected deterministic domain.
    MultiDomainUpdate { domain: u8, amount: u64 },
    /// Applies a local message to one mounted instance of the test component driver.
    ComponentMutation { instance: u8, amount: u64 },
    /// Inserts a stable row identity at a clamped position.
    KeyedInsert { key: u64, index: u32 },
    /// Removes a stable row identity when it is present.
    KeyedRemove { key: u64 },
    /// Moves one keyed row to another clamped position.
    KeyedReorder { from: u32, to: u32 },
    /// Replaces the dynamic text payload used by the test app.
    DynamicTextUpdate(String),
    /// Changes the logical viewport dimensions.
    ViewportChanged(Size<Px>),
    /// Changes display density while retaining the same logical viewport.
    ScaleFactorChanged(f32),
    /// Updates one retained presentation signal value.
    SignalTick { signal: SignalId, value: f32 },
    /// Replaces the active IME session and optional local caret offset.
    ImeSessionChanged {
        session_id: Option<u64>,
        caret_offset: Option<Point<Px>>,
    },
    /// Queues a deterministic deferred effect.
    QueueEffect { tag: u32, payload: u64 },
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

    /// Generates one deterministic event spanning state, identity, input, display, and effect paths.
    pub fn generate_next(&mut self) -> TestEvent {
        let value = self.next_random();
        let amount = value.rotate_left(17) % 19 + 1;
        let target = stable_interaction_path();
        let signal_index = ((value >> 9) & 1) as u32;
        let signal = SignalId::new(signal_index, NonZeroU32::MIN);
        let event = match value % 17 {
            0 => TestEvent::MultiDomainUpdate {
                domain: ((value >> 4) & 1) as u8,
                amount,
            },
            1 => TestEvent::ComponentMutation {
                instance: ((value >> 6) & 1) as u8,
                amount,
            },
            2 => TestEvent::KeyedInsert {
                key: 20 + ((value >> 8) % 13),
                index: ((value >> 16) % 8) as u32,
            },
            3 => TestEvent::KeyedRemove {
                key: 20 + ((value >> 8) % 13),
            },
            4 => TestEvent::KeyedReorder {
                from: ((value >> 12) % 8) as u32,
                to: ((value >> 19) % 8) as u32,
            },
            5 => TestEvent::DynamicTextUpdate(format!("text-{:08x}", value as u32)),
            6 => TestEvent::PointerMoved { path: Some(target) },
            7 => TestEvent::PointerButton {
                path: target,
                button: (value & 1) as u16,
                pressed: value & 2 == 0,
            },
            8 => TestEvent::FocusChanged(Some(target)),
            9 => TestEvent::CaptureChanged((value & 1 == 0).then_some(target)),
            10 => TestEvent::ViewportChanged(Size::new(
                Px(96.0 + ((value >> 8) % 65) as f32),
                Px(72.0 + ((value >> 16) % 49) as f32),
            )),
            11 => {
                let factors = [0.75, 1.0, 1.25, 1.5, 2.0];
                TestEvent::ScaleFactorChanged(factors[((value >> 10) % 5) as usize])
            }
            12 => TestEvent::SignalTick {
                signal,
                value: ((value >> 12) % 1000) as f32 / 1000.0,
            },
            13 => TestEvent::ClockAdvanced {
                millis: (value >> 20) % 23 + 1,
            },
            14 => TestEvent::QueueEffect {
                tag: ((value >> 24) & 7) as u32,
                payload: value.rotate_right(11),
            },
            15 => TestEvent::ImeSessionChanged {
                session_id: Some((value >> 8) % 7 + 1),
                caret_offset: Some(Point::new(
                    Px(((value >> 16) % 8) as f32),
                    Px(((value >> 20) % 4) as f32),
                )),
            },
            _ => TestEvent::User {
                kind: ((value >> 8) & 3) as u32,
                value: value.rotate_left(31),
            },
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

/// Returns a stable node path that remains present throughout keyed-list mutations.
fn stable_interaction_path() -> String {
    let root = NodeKey::from_str("test/root");
    format!("root/key:{:016x}/key:{:016x}", root.0, NodeKey(7).0)
}
