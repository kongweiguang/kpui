// @author kongweiguang

#[path = "tests/atoms.rs"]
mod atoms;
#[path = "tests/drag_drop.rs"]
mod drag_drop;
#[path = "tests/focus_nav.rs"]
mod focus_nav;
#[path = "tests/keymap.rs"]
mod keymap;
#[path = "tests/overlay.rs"]
mod overlay;
#[path = "tests/positioner.rs"]
mod positioner;

use crate::{KeyContextFlags, KeyContextPredicate};

/// Keeps application context bits disjoint and excludes shortcuts during IME composition.
#[test]
fn app_bits_stay_disjoint_from_framework_bits_and_ime_exclusion_blocks_shortcuts() {
    let editor_mode = KeyContextFlags::app_bit(0).unwrap_or_default();
    let diff_mode = KeyContextFlags::app_bit(31).unwrap_or_default();
    assert!(KeyContextFlags::app_bit(32).is_none());
    assert_eq!(editor_mode.0 & KeyContextFlags::FRAMEWORK_MASK.0, 0);
    assert_ne!(editor_mode, diff_mode);

    let pred = KeyContextPredicate::when_not_composing(
        KeyContextFlags::TEXT_INPUT_FOCUSED.union(editor_mode),
    );
    let ready = KeyContextFlags::TEXT_INPUT_FOCUSED.union(editor_mode);
    assert!(pred.matches(ready));

    let composing = ready.union(KeyContextFlags::IME_COMPOSING);
    assert!(!pred.matches(composing));
}
