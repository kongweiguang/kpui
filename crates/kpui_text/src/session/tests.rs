// @author kongweiguang

//! Regression coverage for reversible composition and UTF encoding boundaries.

use super::{ImeCancelPolicy, Selection, TextSession, clamp_utf16_offset, utf16_range_to_utf8};
use crate::{TextError, TextRange};
use kpui_types::{Point, Px, Rect, Revision};

/// Confirms cancellation and one-step undo restore the exact selected bytes and direction.
#[test]
fn ime_replace_selection_cancel_and_undo_atomicity() {
    let mut session = TextSession::new("old_value");
    let original = Selection::new(9, 0);
    assert!(original.is_reversed());
    session.set_selection(original).expect("selection is valid");
    let id = session.session_id();

    session.begin_composition(id).expect("composition begins");
    session
        .update_composition(id, Some(Revision::INITIAL), "x", None)
        .expect("first preedit applies");
    session
        .update_composition(id, Some(Revision::INITIAL), "xin", Some(3))
        .expect("second preedit applies");
    session.cancel_composition(id).expect("composition cancels");
    assert_eq!(session.text(), "old_value");
    assert_eq!(session.selection(), original);

    session.begin_composition(id).expect("composition restarts");
    session
        .update_composition(id, Some(Revision::INITIAL), "xin", None)
        .expect("preedit applies");
    session
        .commit_composition(id, "新值")
        .expect("composition commits");
    assert_eq!(session.text(), "新值");
    assert!(session.undo());
    assert_eq!(session.text(), "old_value");
    assert_eq!(session.selection(), original);
    assert!(!session.undo());
}

/// Rejects old session/revision messages and checks translation-only IME snapshots.
#[test]
fn stale_ime_session_rejection_and_scroll_reposition() {
    let mut session = TextSession::new("中文");
    let old_id = session.session_id();
    session
        .begin_composition(old_id)
        .expect("composition begins");
    session
        .update_composition(old_id, None, "拼音", None)
        .expect("preedit applies");
    let (cancelled, next) = session.on_focus_lost(ImeCancelPolicy::CancelActive);
    assert_eq!(cancelled, old_id);
    assert!(next.raw() > old_id.raw());
    assert_eq!(session.text(), "中文");
    assert!(matches!(
        session.update_composition(old_id, None, "迟到", None),
        Err(TextError::StaleImeSession { .. })
    ));
    assert!(matches!(
        session
            .begin_composition(next)
            .and_then(|()| { session.update_composition(next, Some(Revision::ZERO), "x", None) }),
        Err(TextError::StaleDocumentRevision { .. })
    ));

    let composition = Rect::from_xywh(10.0, 20.0, 80.0, 24.0);
    let caret = Rect::from_xywh(18.0, 21.0, 1.0, 22.0);
    let scrolled = session.ime_target_snapshot(composition, caret, Point::new(Px(-4.0), Px(-12.0)));
    assert_eq!(
        scrolled.composition_rect(),
        Rect::from_xywh(6.0, 8.0, 80.0, 24.0)
    );
    assert_eq!(scrolled.caret_rect(), Rect::from_xywh(14.0, 9.0, 1.0, 22.0));
}

/// Distinguishes strict surrogate-midpoint rejection from external offset clamping.
#[test]
fn malformed_surrogate_midpoint_is_clamped_or_rejected_by_boundary_policy() {
    let text = "A😀B";
    assert_eq!(utf16_range_to_utf8(text, 0, 1), Ok(TextRange::new(0, 1)));
    assert_eq!(
        utf16_range_to_utf8(text, 1, 2),
        Err(TextError::SurrogateMidpointUtf16(2))
    );
    assert_eq!(clamp_utf16_offset(text, 2), (1, true));
    assert_eq!(clamp_utf16_offset(text, 3), (5, false));
    assert_eq!(clamp_utf16_offset(text, 99), (6, true));
}

/// Rejects inverted and out-of-bounds UTF-16 ranges with explicit encoding errors.
#[test]
fn utf16_range_rejects_inverted_and_out_of_bounds_offsets() {
    let text = "abc";
    assert!(matches!(
        utf16_range_to_utf8(text, 2, 1),
        Err(TextError::InvalidUtf16Range { .. })
    ));
    assert!(matches!(
        utf16_range_to_utf8(text, 0, 4),
        Err(TextError::InvalidUtf16Range { .. })
    ));
}
