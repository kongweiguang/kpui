// @author kongweiguang

//! Slot page allocation boundaries, stale-handle checks, and reclamation stress coverage.

use crate::page_pool::SlotPagePool;
use crate::payload::{CommittedChunk, EmitError};
use crate::reconcile::{SlotWriter, StagedChunk};
use crate::slot::{ChunkHandle, MAX_SLOTS_PER_SCOPE, REGULAR_PAGE_SLOTS, Slot, SlotKind};
use kpui_types::{NodeKey, StyleId};

fn slots(count: usize) -> Vec<Slot> {
    (0..count)
        .map(|index| Slot::new(NodeKey(index as u64 + 1), SlotKind::Text, StyleId::DEFAULT))
        .collect()
}

#[test]
fn page_pool_accepts_regular_oversize_and_scope_maximum_boundaries() {
    let mut pool = SlotPagePool::new();
    let regular = slots(REGULAR_PAGE_SLOTS);
    let regular_handle = pool.allocate(&regular).unwrap();
    assert_eq!(regular_handle.cap_class, 9);
    assert_eq!(pool.get(regular_handle).unwrap().len(), REGULAR_PAGE_SLOTS);
    assert_eq!(pool.regular_page_count(), 1);
    assert!(pool.free(regular_handle));

    let oversize = slots(REGULAR_PAGE_SLOTS + 1);
    let oversize_handle = pool.allocate(&oversize).unwrap();
    assert_eq!(oversize_handle.cap_class, ChunkHandle::CAP_CLASS_OVERSIZE);
    assert_eq!(
        pool.get(oversize_handle).unwrap().len(),
        REGULAR_PAGE_SLOTS + 1
    );
    assert!(pool.free(oversize_handle));

    let maximum = slots(MAX_SLOTS_PER_SCOPE);
    let max_handle = pool.allocate(&maximum).unwrap();
    assert_eq!(max_handle.len as usize, MAX_SLOTS_PER_SCOPE);
    assert_eq!(pool.get(max_handle).unwrap().len(), MAX_SLOTS_PER_SCOPE);
    assert!(pool.free(max_handle));
    assert!(matches!(
        pool.allocate(&slots(MAX_SLOTS_PER_SCOPE + 1)),
        Err(EmitError::SlotCapacityExceeded { limit, .. }) if limit == MAX_SLOTS_PER_SCOPE
    ));
    assert_eq!(pool.live_blocks(), 0);
    assert_eq!(pool.live_slots(), 0);
}

#[test]
fn stale_regular_and_oversize_handles_are_rejected_after_reuse_or_retirement() {
    let mut pool = SlotPagePool::new();
    let regular = pool.allocate(&slots(8)).unwrap();
    assert!(pool.free(regular));
    assert!(pool.get(regular).is_none());
    assert!(!pool.free(regular));
    let replacement = pool.allocate(&slots(8)).unwrap();
    assert_eq!(replacement.pool_index, regular.pool_index);
    assert_eq!(replacement.offset, regular.offset);
    assert_ne!(replacement.pool_generation, regular.pool_generation);

    let oversize = pool.allocate(&slots(2_049)).unwrap();
    pool.force_generation(oversize, u32::MAX);
    let mut max_generation_handle = oversize;
    max_generation_handle.pool_generation = u32::MAX;
    assert!(pool.free(max_generation_handle));
    assert!(pool.get(max_generation_handle).is_none());
    assert!(!pool.free(max_generation_handle));
    let replacement = pool.allocate(&slots(2_049)).unwrap();
    assert_ne!(replacement.pool_index, max_generation_handle.pool_index);
}

#[test]
fn one_million_dynamic_text_emit_commit_and_reclaim_cycles_keep_storage_bounded() {
    let mut pool = SlotPagePool::new();
    let mut writer = SlotWriter::with_capacity(1, 32);
    let mut candidate = StagedChunk::with_capacity(1, 32);
    let mut committed = CommittedChunk::empty(None);
    let key = NodeKey::from_str("cursor");
    for index in 0..1_000_000u32 {
        writer.text_fmt(key, format_args!("position {index}"));
        writer.finish_into(&mut candidate).unwrap();
        let handle = pool.allocate(candidate.slots()).unwrap();
        let old_handle = core::mem::replace(&mut committed.handle, handle);
        committed.generation = committed.generation.saturating_add(1);
        core::mem::swap(&mut committed.payloads, candidate.payloads_mut());
        if index == 999_999 {
            assert_eq!(committed.payloads.get_text(0), Some("position 999999"));
        }
        assert!(pool.free(old_handle));
    }
    assert!(pool.free(committed.handle));
    committed.handle = ChunkHandle::EMPTY;
    committed.payloads.clear_keep_capacity();
    candidate.payloads_mut().clear_keep_capacity();
    assert_eq!(pool.live_blocks(), 0);
    assert_eq!(pool.live_slots(), 0);
    assert_eq!(pool.regular_page_count(), 1);
    assert_eq!(committed.payloads.byte_len(), 0);
    assert_eq!(candidate.payloads().byte_len(), 0);
}
