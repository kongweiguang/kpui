// @author kongweiguang

use crate::{
    ChordKeymap, ChordMatchResult, KeyBinding, KeyChord, KeyContextFlags, KeyContextPredicate,
    KeyStroke,
};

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
