// @author kongweiguang

//! Regression tests for `SlotWriter` sibling dedup, row namespace isolation, linear `4,096`-node scaling, and bounded `text_fmt`.

use super::*;
use crate::payload::MAX_SCOPE_PAYLOAD_BYTES;
use crate::slot::SlotFlags;
use core::fmt;
use kpui_types::{NodeKey, RowKey, StyleId};

mod committed_state;
mod contracts;
mod kernel;
mod page_pool;
mod transaction_batch;

#[track_caller]
fn helper_emit_label(ui: &mut SlotWriter, key: NodeKey, label: &str) {
    ui.text(key, label);
}

#[test]
fn duplicate_sibling_keys_are_rejected_while_distinct_parents_and_row_namespaces_coexist() {
    const KEY_A: NodeKey = NodeKey::from_str("panel_a");
    const KEY_B: NodeKey = NodeKey::from_str("panel_b");
    const KEY_LABEL: NodeKey = NodeKey::from_str("label");

    let mut ok_ui = SlotWriter::new();
    ok_ui.container(KEY_A, StyleId::DEFAULT, |ui| {
        ui.text(KEY_LABEL, "Left");
        // Same raw 64-bit NodeKey integer in ROW_KEYED vs non-row namespace must NOT collide!
        let rk = RowKey::new(7).unwrap();
        let raw_same = NodeKey::from_row(rk);
        ui.row(rk, StyleId::DEFAULT, |row_ui| {
            row_ui.text(KEY_LABEL, "Row 7");
        });
        ui.text(raw_same, "Static key sharing same u64 as row 7");
    });
    ok_ui.container(KEY_B, StyleId::DEFAULT, |ui| {
        ui.text(KEY_LABEL, "Right");
    });
    let chunk = ok_ui.finish().unwrap();
    assert_eq!(chunk.slots().len(), 7);
    assert_eq!(
        chunk.slots()[2].flags & SlotFlags::ROW_KEYED,
        SlotFlags::ROW_KEYED
    );

    let mut bad_ui = SlotWriter::new();
    let expected_line = line!() + 2;
    bad_ui.begin_container(KEY_A, StyleId::DEFAULT);
    helper_emit_label(&mut bad_ui, KEY_LABEL, "First");
    helper_emit_label(&mut bad_ui, KEY_LABEL, "Duplicate");
    bad_ui.end();
    match bad_ui.finish().unwrap_err() {
        EmitError::DuplicateSiblingKey {
            key,
            first_site,
            duplicate_site,
            ..
        } => {
            assert_eq!(key, KEY_LABEL);
            assert_eq!(first_site.line, expected_line);
            assert_eq!(duplicate_site.line, expected_line + 1);
        }
        other => panic!("expected DuplicateSiblingKey, got {other:?}"),
    }
}

#[test]
fn large_4096_sibling_scope_runs_in_linear_time_and_detects_tail_duplicate() {
    const ROOT: NodeKey = NodeKey::from_str("virtual/list");
    let mut ui = SlotWriter::with_capacity(4_100, 0);
    ui.container(ROOT, StyleId::DEFAULT, |ui| {
        for i in 1u64..=4_096 {
            ui.row(RowKey::new(i).unwrap(), StyleId::DEFAULT, |_| {});
        }
    });
    let chunk = ui.finish().unwrap();
    assert_eq!(chunk.slots().len(), 4_097);
    assert!(chunk.is_oversize_block());

    let mut dup_ui = SlotWriter::with_capacity(4_100, 0);
    dup_ui.container(ROOT, StyleId::DEFAULT, |ui| {
        for i in 1u64..=4_095 {
            ui.row(RowKey::new(i).unwrap(), StyleId::DEFAULT, |_| {});
        }
        ui.row(RowKey::new(2_048).unwrap(), StyleId::DEFAULT, |_| {});
    });
    assert!(matches!(
        dup_ui.finish(),
        Err(EmitError::DuplicateSiblingKey { .. })
    ));
}

#[test]
fn text_fmt_enforces_hard_cap_before_allocation_and_propagates_fmt_error() {
    struct AdversarialBomb;
    impl fmt::Display for AdversarialBomb {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            let chunk = "X".repeat(4096);
            for _ in 0..2_048 {
                f.write_str(&chunk)?;
            }
            Ok(())
        }
    }

    struct BrokenDisplay;
    impl fmt::Display for BrokenDisplay {
        fn fmt(&self, _f: &mut fmt::Formatter<'_>) -> fmt::Result {
            Err(fmt::Error)
        }
    }

    let mut bomb_ui = SlotWriter::new();
    bomb_ui.text_fmt(NodeKey::from_str("bomb"), format_args!("{AdversarialBomb}"));
    assert!(matches!(
        bomb_ui.finish(),
        Err(EmitError::PayloadLimitExceeded {
            limit: MAX_SCOPE_PAYLOAD_BYTES,
            ..
        })
    ));

    let mut broken_ui = SlotWriter::new();
    broken_ui.text_fmt(NodeKey::from_str("broken"), format_args!("{BrokenDisplay}"));
    assert!(matches!(
        broken_ui.finish(),
        Err(EmitError::FormattingFailed { .. })
    ));
}

#[test]
fn changing_dynamic_strings_and_unbalanced_containers_preserve_chunk_invariants() {
    const KEY_STATUS: NodeKey = NodeKey::from_str("status/cursor");
    let emit_cursor = |line_no: u32| {
        let mut ui = SlotWriter::new();
        ui.text_fmt(KEY_STATUS, format_args!("Ln {line_no}, Col 19"));
        ui.finish().unwrap()
    };
    let c1 = emit_cursor(128);
    let c2 = emit_cursor(129);
    let c3 = emit_cursor(129);
    assert_eq!(c1.slots(), c2.slots());
    assert!(!c2.is_identical_to(&c1));
    assert!(c3.is_identical_to(&c2));

    let mut unclosed = SlotWriter::new();
    unclosed.begin_container(KEY_STATUS, StyleId::DEFAULT);
    assert!(matches!(
        unclosed.finish(),
        Err(EmitError::UnclosedContainers { open_count: 1, .. })
    ));
    let mut extra_end = SlotWriter::new();
    extra_end.end();
    assert!(matches!(
        extra_end.finish(),
        Err(EmitError::UnbalancedContainerClose { .. })
    ));
}
