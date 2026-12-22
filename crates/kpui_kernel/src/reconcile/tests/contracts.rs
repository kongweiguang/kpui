// @author kongweiguang

//! ABI, depth, payload-diff, binding-range, and no-ABA arena contracts.

use crate::diff::ChunkDiff;
use crate::node_arena::{NodeArena, NodeMeta, ScopeArena, ScopeRecord};
use crate::payload::{MAX_TREE_DEPTH, ScopePayloadBank};
use crate::reconcile::SlotWriter;
use crate::slot::{BoundAction, Slot, SlotFlags, SlotKind};
use core::num::{NonZeroU32, NonZeroU64};
use kpui_types::{
    LocalNodeKey, NodeId, NodeKey, Revision, RouteId, RowKey, ScopeId, SourceSite, StyleId,
};

#[test]
fn maximum_depth_is_accepted_and_the_next_level_is_rejected() {
    let mut accepted = SlotWriter::with_capacity(MAX_TREE_DEPTH, 0);
    for index in 0..MAX_TREE_DEPTH {
        accepted.begin_container(NodeKey(index as u64 + 1), StyleId::DEFAULT);
    }
    for _ in 0..MAX_TREE_DEPTH {
        accepted.end();
    }
    assert_eq!(accepted.finish().unwrap().slots().len(), MAX_TREE_DEPTH);

    let mut rejected = SlotWriter::with_capacity(MAX_TREE_DEPTH + 1, 0);
    for index in 0..=MAX_TREE_DEPTH {
        rejected.begin_container(NodeKey(index as u64 + 1), StyleId::DEFAULT);
    }
    assert!(matches!(
        rejected.finish(),
        Err(crate::payload::EmitError::MaxDepthExceeded { limit, .. }) if limit == MAX_TREE_DEPTH
    ));
}

#[test]
fn action_bindings_append_into_one_packed_slot_range() {
    let registry = NonZeroU64::new(77).unwrap();
    let first_route = RouteId::new(2, NonZeroU32::new(3).unwrap());
    let second_route = RouteId::new(4, NonZeroU32::new(5).unwrap());
    let mut writer = SlotWriter::for_registry(registry);
    writer.text(NodeKey::from_str("button"), "press");
    writer.on_click(BoundAction::new(registry, first_route, 10));
    writer.on_click(BoundAction::new(registry, second_route, 20));
    let chunk = writer.finish().unwrap();
    assert_eq!(chunk.action_count(), 2);
    assert_eq!(chunk.slots()[0].binding, 2 << 16);
    assert_eq!(chunk.actions()[0].route, first_route);
    assert_eq!(chunk.actions()[1].route, second_route);
}

#[test]
fn chunk_diff_detects_dynamic_payload_and_resource_revision_changes() {
    let key = NodeKey::from_str("cursor");
    let old_slot = Slot::new(key, SlotKind::Text, StyleId::DEFAULT);
    let mut old_payloads = ScopePayloadBank::new();
    old_payloads
        .push_str("Ln 128", SourceSite::synthetic("test", 1, 1))
        .unwrap();
    let mut new_payloads = ScopePayloadBank::new();
    new_payloads
        .push_str("Ln 129", SourceSite::synthetic("test", 2, 1))
        .unwrap();
    let text_diff = ChunkDiff::between(&[old_slot], &old_payloads, &[old_slot], &new_payloads);
    assert!(!text_diff.slots_changed());
    assert!(text_diff.payload_changed());
    assert!(!text_diff.is_identical());

    let mut old_resource = ScopePayloadBank::new();
    let mut new_resource = ScopePayloadBank::new();
    old_resource
        .push_str("same", SourceSite::synthetic("test", 3, 1))
        .unwrap();
    new_resource
        .push_str("same", SourceSite::synthetic("test", 4, 1))
        .unwrap();
    old_resource.push_resource_revision(9, Revision(1));
    new_resource.push_resource_revision(9, Revision(2));
    let resource_diff = ChunkDiff::between(&[old_slot], &old_resource, &[old_slot], &new_resource);
    assert!(resource_diff.resources_changed());
    assert!(!resource_diff.is_identical());
}

#[test]
fn no_aba_arenas_permanently_retire_slots_at_u32_max() {
    let scope = ScopeId::new(8, NonZeroU32::MIN);
    let mut nodes = NodeArena::new();
    let node = nodes
        .allocate(NodeMeta {
            scope,
            parent: NodeId::INVALID,
            local_key: LocalNodeKey::semantic(NodeKey::from_str("first")),
            slot_index: 0,
            kind: SlotKind::Container,
            mounted_scope: None,
        })
        .unwrap();
    nodes.force_generation(node, u32::MAX);
    let max_node = NodeId::new(node.index(), NonZeroU32::MAX);
    assert!(nodes.free(max_node));
    let replacement = nodes
        .allocate(NodeMeta {
            scope,
            parent: NodeId::INVALID,
            local_key: LocalNodeKey::semantic(NodeKey::from_str("second")),
            slot_index: 0,
            kind: SlotKind::Container,
            mounted_scope: None,
        })
        .unwrap();
    assert_ne!(replacement.index(), node.index());

    let mut scopes = ScopeArena::new();
    let first_scope = scopes.allocate(ScopeRecord::empty(None)).unwrap();
    scopes.force_generation(first_scope, u32::MAX);
    let max_scope = ScopeId::new(first_scope.index(), NonZeroU32::MAX);
    assert!(scopes.free(max_scope).is_some());
    let replacement_scope = scopes.allocate(ScopeRecord::empty(None)).unwrap();
    assert_ne!(replacement_scope.index(), first_scope.index());
}

#[test]
fn slot_abi_discriminants_and_flag_bits_remain_frozen() {
    assert_eq!(SlotKind::Container as u16, 0);
    assert_eq!(SlotKind::Text as u16, 1);
    assert_eq!(SlotKind::Icon as u16, 2);
    assert_eq!(SlotKind::Image as u16, 3);
    assert_eq!(SlotKind::Canvas as u16, 4);
    assert_eq!(SlotKind::CustomPass as u16, 5);
    assert_eq!(SlotKind::ExternalSurface as u16, 6);
    assert_eq!(SlotKind::Component as u16, 7);
    assert_eq!(SlotFlags::ROW_KEYED, 1);
    assert_eq!(SlotFlags::HAS_PROP_BINDING, 2);
    assert_eq!(SlotFlags::FOCUSABLE, 4);
    assert_eq!(SlotFlags::OVERSCAN, 8);
}

#[test]
fn writer_accepts_65535_slots_rejects_65536_and_keeps_large_dedup_linear() {
    let mut maximum = SlotWriter::with_capacity(65_535, 0);
    maximum.container(NodeKey(1), StyleId::DEFAULT, |ui| {
        for value in 1..=65_534 {
            ui.row(RowKey::new(value).unwrap(), StyleId::DEFAULT, |_| {});
        }
    });
    assert_eq!(maximum.finish().unwrap().slots().len(), 65_535);

    let mut duplicate = SlotWriter::with_capacity(65_535, 0);
    duplicate.container(NodeKey(1), StyleId::DEFAULT, |ui| {
        for value in 1..=65_533 {
            ui.row(RowKey::new(value).unwrap(), StyleId::DEFAULT, |_| {});
        }
        ui.row(RowKey::new(1).unwrap(), StyleId::DEFAULT, |_| {});
    });
    assert!(matches!(
        duplicate.finish(),
        Err(crate::payload::EmitError::DuplicateSiblingKey { .. })
    ));

    let mut overflow = SlotWriter::with_capacity(65_535, 0);
    for value in 1..=65_536 {
        overflow.text(NodeKey(value), "");
    }
    assert!(matches!(
        overflow.finish(),
        Err(crate::payload::EmitError::SlotCapacityExceeded { limit: 65_535, .. })
    ));
}
