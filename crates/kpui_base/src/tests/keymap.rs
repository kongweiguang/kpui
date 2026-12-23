// @author kongweiguang

use kpui_kernel::{ReduceError, Registry, Tx, ValueState};

use crate::{
    CHORD_TIMEOUT_MS, ChordKeymap, ChordMatchResult, KeyBinding, KeyBindingSource, KeyChord,
    KeyContextFlags, KeyContextPredicate, KeyStroke, RouteDisposition,
};

/// Accepts a routed test payload without changing application state.
fn reduce_payload(_: &mut ValueState<()>, _: u64, _: &mut Tx) -> Result<(), ReduceError> {
    Ok(())
}

/// Creates a non-empty chord for routing fixtures.
fn chord(strokes: &[KeyStroke]) -> KeyChord {
    match KeyChord::new(strokes.iter().copied()) {
        Some(value) => value,
        None => panic!("test chords must contain at least one stroke"),
    }
}

/// Routes a multi-key sequence and resolves modal, overlay, text, and global priority.
#[test]
fn chord_matching_context_priority_and_ime_blocking() {
    let save = KeyStroke::new(83, 2);
    let keymap = &mut ChordKeymap::new(500);
    let save_chord = chord(&[save]);
    keymap.bind(KeyBinding::new(
        save_chord.clone(),
        KeyContextPredicate::when_not_composing(KeyContextFlags::GLOBAL),
        0,
        1,
    ));
    keymap.bind(KeyBinding::new(
        save_chord.clone(),
        KeyContextPredicate::when_not_composing(KeyContextFlags::GLOBAL),
        10,
        5,
    ));
    keymap.bind(KeyBinding::new(
        save_chord.clone(),
        KeyContextPredicate::when_not_composing(KeyContextFlags::TEXT_INPUT_FOCUSED),
        0,
        2,
    ));
    keymap.bind(KeyBinding::new(
        save_chord.clone(),
        KeyContextPredicate::when_not_composing(KeyContextFlags::OVERLAY_OPEN),
        0,
        3,
    ));
    keymap.bind(KeyBinding::new(
        save_chord,
        KeyContextPredicate::when_not_composing(KeyContextFlags::MODAL_TRAPPED),
        0,
        4,
    ));
    assert_eq!(
        keymap.process_stroke(save, KeyContextFlags::GLOBAL, 0),
        ChordMatchResult::Matched { action: 5 }
    );
    assert_eq!(
        keymap.process_stroke(save, KeyContextFlags::TEXT_INPUT_FOCUSED, 1),
        ChordMatchResult::Matched { action: 2 }
    );
    assert_eq!(
        keymap.process_stroke(save, KeyContextFlags::OVERLAY_OPEN, 2),
        ChordMatchResult::Matched { action: 3 }
    );
    assert_eq!(
        keymap.process_stroke(save, KeyContextFlags::MODAL_TRAPPED, 3),
        ChordMatchResult::Matched { action: 4 }
    );
    let composing = KeyContextFlags::TEXT_INPUT_FOCUSED.union(KeyContextFlags::IME_COMPOSING);
    assert_eq!(
        keymap.process_stroke(save, composing, 4),
        ChordMatchResult::NoMatch
    );
    assert_eq!(
        keymap.process_stroke(KeyStroke::new(KeyStroke::ESCAPE_KEY, 0), composing, 5),
        ChordMatchResult::CancelIme
    );
}

/// Gives IME composition a terminal consumed disposition and tests default virtual-time expiry.
#[test]
fn route_disposition_consumes_ime_and_expires_at_1500_ms() {
    let first = KeyStroke::new(75, 2);
    let second = KeyStroke::new(83, 2);
    let mut keymap = ChordKeymap::default();
    keymap.bind(KeyBinding::new(
        chord(&[first, second]),
        KeyContextPredicate::when_not_composing(KeyContextFlags::GLOBAL),
        0,
        19,
    ));
    let composing = KeyContextFlags::TEXT_INPUT_FOCUSED.union(KeyContextFlags::IME_COMPOSING);
    assert_eq!(
        keymap.route_stroke(first, composing, 100),
        RouteDisposition::Consumed
    );
    assert_eq!(keymap.pending_len(), 0);

    assert_eq!(CHORD_TIMEOUT_MS, 1500);
    assert_eq!(
        keymap.process_stroke(first, KeyContextFlags::GLOBAL, 300),
        ChordMatchResult::Pending {
            consumed: 1,
            deadline_ms: 1800,
        }
    );
    assert_eq!(keymap.tick_route(1799), RouteDisposition::Pending);
    assert_eq!(keymap.tick_route(1800), RouteDisposition::Continue);
    assert_eq!(keymap.pending_len(), 0);
}

/// Orders matching predicates by specificity and then User, App, Framework source class.
#[test]
fn binding_specificity_precedes_source_and_user_beats_app_and_framework() {
    let stroke = KeyStroke::new(83, 2);
    let broad = KeyContextPredicate::when_not_composing(KeyContextFlags::TEXT_INPUT_FOCUSED);
    let specific = KeyContextPredicate::new(
        KeyContextFlags::TEXT_INPUT_FOCUSED.union(KeyContextFlags::LIST_FOCUSED),
        KeyContextFlags::READ_ONLY,
    );
    let active = KeyContextFlags::TEXT_INPUT_FOCUSED.union(KeyContextFlags::LIST_FOCUSED);
    let mut keymap = ChordKeymap::new(CHORD_TIMEOUT_MS);
    keymap.bind(
        KeyBinding::new(chord(&[stroke]), broad, 1000, 1).with_source(KeyBindingSource::User),
    );
    keymap.bind(KeyBinding::new(chord(&[stroke]), specific, -1000, 2));
    assert_eq!(
        keymap.process_stroke(stroke, active, 0),
        ChordMatchResult::Matched { action: 2 }
    );

    let global = KeyContextPredicate::when_not_composing(KeyContextFlags::GLOBAL);
    let mut keymap = ChordKeymap::new(CHORD_TIMEOUT_MS);
    keymap.bind(
        KeyBinding::new(chord(&[stroke]), global, 1000, 3).with_source(KeyBindingSource::Framework),
    );
    keymap.bind(KeyBinding::new(chord(&[stroke]), global, 0, 4));
    keymap.bind(
        KeyBinding::new(chord(&[stroke]), global, -1000, 5).with_source(KeyBindingSource::User),
    );
    assert_eq!(
        keymap.process_stroke(stroke, KeyContextFlags::GLOBAL, 0),
        ChordMatchResult::Matched { action: 5 }
    );
}

/// Returns an owner-checked action token when a registered chord matches.
#[test]
fn routed_chord_returns_bound_action_disposition() {
    let mut registry = Registry::new();
    let domain = registry.domain(ValueState(()), reduce_payload).unwrap();
    let route = registry
        .route(domain.mailbox(), |payload: u64| payload)
        .unwrap();
    let action = route.bind(42);
    let stroke = KeyStroke::new(83, 2);
    let mut keymap = ChordKeymap::default();
    keymap.bind(KeyBinding::routed(
        chord(&[stroke]),
        KeyContextPredicate::when_not_composing(KeyContextFlags::GLOBAL),
        0,
        KeyBindingSource::App,
        action,
    ));

    assert_eq!(
        keymap.route_stroke(stroke, KeyContextFlags::GLOBAL, 0),
        RouteDisposition::Dispatch(action)
    );
}

/// Matches multiple strokes, resets timeout on progress, and cancels a prefix on Escape.
#[test]
fn chord_prefix_timeout_reset_and_escape_cancel() {
    let first = KeyStroke::new(75, 2);
    let second = KeyStroke::new(67, 2);
    let third = KeyStroke::new(83, 2);
    let mut keymap = ChordKeymap::new(100);
    keymap.bind(KeyBinding::new(
        chord(&[first, second, third]),
        KeyContextPredicate::when_not_composing(KeyContextFlags::GLOBAL),
        0,
        99,
    ));
    assert_eq!(
        keymap.process_stroke(first, KeyContextFlags::GLOBAL, 0),
        ChordMatchResult::Pending {
            consumed: 1,
            deadline_ms: 100
        }
    );
    assert_eq!(
        keymap.process_stroke(second, KeyContextFlags::GLOBAL, 80),
        ChordMatchResult::Pending {
            consumed: 2,
            deadline_ms: 180
        }
    );
    assert_eq!(
        keymap.tick(150),
        ChordMatchResult::Pending {
            consumed: 2,
            deadline_ms: 180
        }
    );
    assert_eq!(keymap.tick(180), ChordMatchResult::TimedOut);
    assert_eq!(keymap.pending_len(), 0);

    assert!(matches!(
        keymap.process_stroke(first, KeyContextFlags::GLOBAL, 200),
        ChordMatchResult::Pending { .. }
    ));
    assert_eq!(
        keymap.process_stroke(
            KeyStroke::new(KeyStroke::ESCAPE_KEY, 0),
            KeyContextFlags::GLOBAL,
            210
        ),
        ChordMatchResult::Cancelled
    );
    assert_eq!(
        keymap.process_stroke(second, KeyContextFlags::GLOBAL, 220),
        ChordMatchResult::NoMatch
    );

    assert!(matches!(
        keymap.process_stroke(first, KeyContextFlags::GLOBAL, 230),
        ChordMatchResult::Pending { .. }
    ));
    assert_eq!(
        keymap.process_stroke(second, KeyContextFlags::GLOBAL, 240),
        ChordMatchResult::Pending {
            consumed: 2,
            deadline_ms: 340
        }
    );
    assert_eq!(
        keymap.process_stroke(third, KeyContextFlags::GLOBAL, 250),
        ChordMatchResult::Matched { action: 99 }
    );
}
