// @author kongweiguang

//! Concurrency and allocation-boundary regression tests for the text memory ledger.

use super::*;
use crate::cache::controller::PayloadReservationToken;
use crate::paragraph::{LineMetrics, TextRange};
use crate::{ParagraphMetrics, TextSpanStyle};
use kpui_types::{Px, Rect, Revision, Size};
use std::sync::{Arc, Barrier};
use std::thread;

/// Builds a valid one-line layout whose text is scalar-aligned ASCII.
fn simple_parts(text: &str, revision: u64) -> ParagraphLayoutParts {
    let width = text.len() as f32 * 8.0;
    let line = LineMetrics {
        line_index: 0,
        range: TextRange::new(0, text.len()),
        top_y: Px(0.0),
        height: Px(20.0),
        baseline_y: Px(15.0),
        advance_width: Px(width),
        ink_bounds: Rect::from_xywh(0.0, 0.0, width, 20.0),
    };
    let metrics = ParagraphMetrics::new_checked(
        Size::new(Px(width), Px(20.0)),
        Rect::from_xywh(0.0, 0.0, width, 20.0),
        Px(15.0),
        Px(15.0),
        1,
        false,
    )
    .unwrap();
    ParagraphLayoutParts::new(text, metrics, vec![line], Vec::new())
        .with_source_revision(Revision(revision))
        .with_grapheme_boundaries((0..=text.len() as u32).collect::<Vec<_>>())
        .with_bidi_levels(vec![0; text.len()])
}

/// Confirms pinned cache misses share one 256 KiB transient window and reject later misses.
#[test]
fn four_pinned_cross_frame_misses_never_oversell_transient_bytes() {
    let controller = TextMemoryController::new();
    let mut pinned = Vec::new();
    for _ in 0..3 {
        let token = controller.try_reserve(MAX_SINGLE_PARAGRAPH_BYTES).unwrap();
        assert!(token.handoff().unwrap());
        token.mark_evicted(true);
        pinned.push(token);
    }
    assert_eq!(
        controller.snapshot().externally_pinned_bytes(),
        TEXT_CACHE_BUDGET_BYTES
    );
    let mut completed = Vec::new();
    for index in 0..4 {
        let attempt =
            ReservationBackedBuilder::new_transient(controller.clone(), MAX_SINGLE_PARAGRAPH_BYTES);
        if index == 0 {
            let token = attempt.unwrap().into_reservation();
            assert!(!token.handoff().unwrap());
            completed.push(token);
        } else {
            assert_eq!(attempt.err(), Some(TextError::BudgetExhausted));
        }
    }
    let snapshot = controller.snapshot();
    assert_eq!(
        snapshot.transient_uncached_bytes(),
        TRANSIENT_TEXT_BUDGET_BYTES
    );
    assert!(snapshot.cache_budget_is_valid() && snapshot.transient_budget_is_valid());
    drop(completed);
    drop(pinned);
    assert_eq!(controller.snapshot(), TextMemorySnapshot::default());
}

/// Confirms full-buffer overlap is reserved before a 128 KiB to 192 KiB growth attempt.
#[test]
fn two_builder_growth_contention_reserves_replacement_before_releasing_old_storage() {
    let controller = TextMemoryController::new();
    let mut builder =
        ReservationBackedBuilder::new_transient(controller.clone(), 128 * 1024).unwrap();
    let second = ReservationBackedBuilder::new_transient(controller.clone(), 128 * 1024).unwrap();
    assert_eq!(
        controller.snapshot().transient_reserved_in_flight_bytes(),
        TRANSIENT_TEXT_BUDGET_BYTES
    );
    builder.try_grow_capacity(64 * 1024).unwrap();
    let snapshot = controller.snapshot();
    assert_eq!(snapshot.cache_reserved_in_flight_bytes(), 192 * 1024);
    assert_eq!(snapshot.transient_reserved_in_flight_bytes(), 128 * 1024);
    assert!(snapshot.cache_budget_is_valid() && snapshot.transient_budget_is_valid());
    drop(builder);
    drop(second);
    assert_eq!(controller.snapshot(), TextMemorySnapshot::default());
}

/// Confirms an over-budget external allocation is rejected before any ledger reservation.
#[test]
fn builder_rejects_excess_capacity_before_reserving_or_allocating() {
    let controller = TextMemoryController::new();
    let result =
        ReservationBackedBuilder::new_transient(controller.clone(), MAX_SINGLE_PARAGRAPH_BYTES + 1);
    assert_eq!(result.err(), Some(TextError::BudgetExhausted));
    assert_eq!(controller.snapshot(), TextMemorySnapshot::default());
}

/// Confirms duplicate concurrent builders converge on one cached geometry allocation.
#[test]
fn duplicate_same_key_completions_return_the_winning_geometry() {
    let cache = Arc::new(TextLayoutCache::default());
    let request = ParagraphRequest::new("concurrent", TextSpanStyle::new(Px(14.0)))
        .with_revision(Revision(9));
    let gate = Arc::new(Barrier::new(2));
    let mut workers = Vec::new();
    for worker_id in 0..2 {
        let cache = Arc::clone(&cache);
        let request = request.clone();
        let gate = Arc::clone(&gate);
        workers.push(
            thread::Builder::new()
                .name(format!("kpui-text-duplicate-{worker_id}"))
                .spawn(move || {
                    cache.get_or_shape(&request, || {
                        gate.wait();
                        Ok(simple_parts(request.text(), request.revision().0))
                    })
                })
                .unwrap(),
        );
    }
    let first = workers.remove(0).join().unwrap().unwrap();
    let second = workers.remove(0).join().unwrap().unwrap();
    assert!(Arc::ptr_eq(
        first.shared_geometry(),
        second.shared_geometry()
    ));
    assert_eq!(cache.controller().snapshot().live_entries(), 1);
    cache.clear();
    drop(first);
    drop(second);
    assert_eq!(cache.controller().snapshot(), TextMemorySnapshot::default());
}

/// Confirms Step 7 counts other cache reservations before accepting transient completion.
#[test]
fn mixed_funding_handoff_accounts_for_other_builder_reservation() {
    let controller = TextMemoryController::new();
    let pinned = [256 * 1024, 256 * 1024, 128 * 1024]
        .into_iter()
        .map(|bytes| {
            let token = controller.try_reserve(bytes).unwrap();
            assert!(token.handoff().unwrap());
            token.mark_evicted(true);
            token
        })
        .collect::<Vec<_>>();
    assert_eq!(controller.snapshot().externally_pinned_bytes(), 640 * 1024);
    let other_cache = controller.try_reserve(128 * 1024).unwrap();
    let current_transient = controller.try_reserve_transient(128 * 1024).unwrap();
    assert!(!current_transient.handoff().unwrap());
    let snapshot = controller.snapshot();
    assert_eq!(snapshot.externally_pinned_bytes(), 640 * 1024);
    assert_eq!(snapshot.cache_reserved_in_flight_bytes(), 128 * 1024);
    assert_eq!(snapshot.transient_uncached_bytes(), 128 * 1024);
    assert!(snapshot.cache_budget_is_valid() && snapshot.transient_budget_is_valid());
    drop(current_transient);
    drop(other_cache);
    drop(pinned);
    assert_eq!(controller.snapshot(), TextMemorySnapshot::default());
}

/// Confirms final strong geometry destruction refunds bytes while an external Weak shell survives.
#[test]
fn weak_geometry_shell_does_not_keep_payload_accounted() {
    let cache = TextLayoutCache::default();
    let request =
        ParagraphRequest::new("weak", TextSpanStyle::new(Px(14.0))).with_revision(Revision(1));
    let layout = cache
        .get_or_shape(&request, || Ok(simple_parts(request.text(), 1)))
        .unwrap();
    let weak = Arc::downgrade(layout.shared_geometry());
    assert!(cache.controller().snapshot().resident_bytes() > 0);
    cache.clear();
    assert!(cache.controller().snapshot().externally_pinned_bytes() > 0);
    drop(layout);
    let snapshot = cache.controller().snapshot();
    assert_eq!(
        snapshot.resident_bytes() + snapshot.externally_pinned_bytes(),
        0
    );
    assert!(weak.upgrade().is_none());
    drop(weak);
    assert_eq!(cache.controller().snapshot(), TextMemorySnapshot::default());
}

/// Runs concurrent negative font lookups and verifies revision changes clear stale keys.
#[test]
fn eight_thread_negative_cache_is_bounded_and_invalidated_by_revision() {
    let controller = TextMemoryController::new();
    let mut workers = Vec::new();
    for thread_id in 0..8u32 {
        let controller = controller.clone();
        workers.push(
            thread::Builder::new()
                .name(format!("kpui-text-negative-{thread_id}"))
                .spawn(move || {
                    for iteration in 0..400u32 {
                        let codepoint = 0x10000 + thread_id * 400 + iteration;
                        controller.record_missing_font(codepoint, u64::from(thread_id), 4u32);
                        assert!(controller.is_missing_font(codepoint, u64::from(thread_id), 4u32,));
                    }
                })
                .unwrap(),
        );
    }
    for worker in workers {
        worker.join().unwrap();
    }
    assert_eq!(controller.snapshot().negative_font_entries(), 3_200);
    for codepoint in 0x20000..(0x20000 + MAX_NEGATIVE_FONT_ENTRIES as u32 + 256) {
        controller.record_missing_font(codepoint, 99, 4u32);
    }
    assert!(controller.snapshot().negative_font_entries() <= MAX_NEGATIVE_FONT_ENTRIES);
    controller.set_font_collection_revision(5);
    assert_eq!(controller.snapshot().negative_font_entries(), 0);
}

#[test]
fn glyph_registry_resolves_historical_size_weight_xor_collision() {
    let registry = crate::GlyphKeyRegistry::default();
    let key_a = crate::GlyphRasterKey::new(1, 65, 896).with_weight(400);
    let key_b = crate::GlyphRasterKey::new(1, 64, 896).with_weight(402);
    assert_ne!(registry.intern(&key_a), registry.intern(&key_b));
    assert_eq!(registry.intern(&key_a), registry.intern(&key_a));
    assert_ne!(
        registry.intern(&key_a),
        registry.intern(&key_a.with_variation_hash(9))
    );
    assert_ne!(
        registry.intern(&key_a),
        registry.intern(&key_a.with_font_resource_revision(2))
    );
}

/// Ensures stale font workers neither rewind the generation nor clear current negatives.
#[test]
fn stale_font_workers_cannot_regress_or_evict_newer_negative_entries() {
    let controller = TextMemoryController::new();
    let stale = controller.advance_font_revision();
    controller.record_missing_font(0x41, 7, stale);
    let current = controller.advance_font_revision();
    controller.record_missing_font(0x42, 8, current);
    let entries_before_stale_worker = controller.snapshot().negative_font_entries();

    assert!(!controller.is_missing_font(0x41, 7, stale));
    controller.record_missing_font(0x43, 9, stale);

    let snapshot = controller.snapshot();
    assert_eq!(controller.font_revision(), current);
    assert_eq!(snapshot.font_collection_revision(), current);
    assert!(controller.is_missing_font(0x42, 8, current));
    assert_eq!(
        snapshot.negative_font_entries(),
        entries_before_stale_worker
    );
}

/// Coalesces concurrent identical lookups and retains the fixed negative-cache ceiling.
#[test]
fn concurrent_missing_font_lookups_coalesce_and_stay_bounded() {
    let controller = TextMemoryController::new();
    let revision = controller.advance_font_revision();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let leader_controller = controller.clone();
    let leader = thread::Builder::new()
        .name("kpui-text-missing-font-leader".into())
        .spawn(move || {
            let FontLookupResult::Leader(guard) =
                leader_controller.begin_missing_font_lookup(0x1f680, 77, revision)
            else {
                return false;
            };
            started_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            guard.finish(true);
            true
        })
        .unwrap();
    started_rx.recv().unwrap();

    let waiter_controller = controller.clone();
    let waiter = thread::Builder::new()
        .name("kpui-text-missing-font-waiter".into())
        .spawn(move || waiter_controller.begin_missing_font_lookup(0x1f680, 77, revision))
        .unwrap();
    thread::yield_now();
    release_tx.send(()).unwrap();

    assert!(leader.join().unwrap());
    assert!(matches!(
        waiter.join().unwrap(),
        FontLookupResult::KnownMissing
    ));
    assert!(controller.is_missing_font(0x1f680, 77, revision));
    for codepoint in 0x20000..(0x20000 + MAX_NEGATIVE_FONT_ENTRIES as u32) {
        controller.record_missing_font(codepoint, 78, revision);
    }
    assert!(controller.snapshot().negative_font_entries() <= MAX_NEGATIVE_FONT_ENTRIES);
}

/// Retries once after a font bump and never publishes the first generation's geometry.
#[test]
fn font_revision_bump_during_shaping_retries_once_before_publication() {
    let controller = TextMemoryController::new();
    let cache = TextLayoutCache::new(controller.clone());
    let request = ParagraphRequest::new("font race", TextSpanStyle::new(Px(14.0)))
        .with_revision(Revision(31));
    let initial = controller.font_revision();
    let mut calls = 0;
    let layout =
        cache
            .get_or_shape_with_font_rev(&request, initial, |revision| {
                calls += 1;
                if calls == 1 {
                    controller.advance_font_revision();
                }
                Ok(simple_parts(request.text(), request.revision().get())
                    .with_shape_revision(revision))
            })
            .unwrap();

    assert_eq!(calls, 2);
    assert_eq!(layout.shape_revision(), controller.font_revision());
    assert_eq!(cache.controller().snapshot().live_entries(), 1);
    let in_flight = cache.controller().snapshot();
    assert!(in_flight.cache_budget_is_valid());
    assert!(in_flight.transient_budget_is_valid());
    cache.clear();
    drop(layout);
    let released = cache.controller().snapshot();
    assert_eq!(released.resident_bytes(), 0);
    assert_eq!(released.externally_pinned_bytes(), 0);
    assert_eq!(released.cache_reserved_in_flight_bytes(), 0);
    assert_eq!(released.transient_reserved_in_flight_bytes(), 0);
    assert_eq!(released.transient_uncached_bytes(), 0);
}

/// Rejects publication after the single retry also becomes stale and refunds all leases.
#[test]
fn repeated_font_revision_bumps_discard_both_stale_shape_attempts() {
    let controller = TextMemoryController::new();
    let cache = TextLayoutCache::new(controller.clone());
    let request = ParagraphRequest::new("stale twice", TextSpanStyle::new(Px(14.0)));
    let mut calls = 0;
    let result =
        cache.get_or_shape_with_font_rev(&request, controller.font_revision(), |revision| {
            calls += 1;
            controller.advance_font_revision();
            Ok(simple_parts(request.text(), 0).with_shape_revision(revision))
        });

    assert_eq!(calls, 2);
    assert_eq!(result.err(), Some(TextError::StaleFontRevision));
    let snapshot = controller.snapshot();
    assert_eq!(snapshot.live_entries(), 0);
    assert_eq!(snapshot.resident_bytes(), 0);
    assert_eq!(snapshot.externally_pinned_bytes(), 0);
    assert_eq!(snapshot.cache_reserved_in_flight_bytes(), 0);
    assert_eq!(snapshot.transient_reserved_in_flight_bytes(), 0);
    assert_eq!(snapshot.transient_uncached_bytes(), 0);
    assert!(snapshot.cache_budget_is_valid());
    assert!(snapshot.transient_budget_is_valid());
}

/// Confirms an unchecked token can be dropped without affecting controller counts.
#[test]
fn untracked_layout_token_has_no_accounting_side_effect() {
    drop(PayloadReservationToken::untracked());
    assert_eq!(
        TextMemoryController::new().snapshot(),
        TextMemorySnapshot::default()
    );
}
