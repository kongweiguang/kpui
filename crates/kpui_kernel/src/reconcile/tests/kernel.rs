// @author kongweiguang

//! Kernel reconciliation identity preservation, provenance, and rollback coverage.

use crate::context::{ComponentError, MountCtx, ReadCtx, Tx, UnmountCtx};
use crate::driver::ComponentDriver;
use crate::payload::{EmitError, ScopePayloadBank};
use crate::reconcile::{Kernel, ReconcileError, ReconcileHooks, SlotWriter, StagedChunk};
use crate::registry::Registry;
use crate::slot::{BoundAction, Slot, SlotKind};
use crate::store::ValueState;
use core::num::{NonZeroU32, NonZeroU64};
use kpui_types::{LocalNodeKey, NodeId, NodeKey, RouteId, RowKey, ScopeId, SourceSite, StyleId};

struct MountProbe;

impl ComponentDriver for MountProbe {
    type Props = u32;
    type State = ValueState<u32>;
    type Msg = ();

    fn mount(props: &Self::Props, _cx: &mut MountCtx) -> Result<Self::State, ComponentError> {
        Ok(ValueState(*props))
    }

    fn update(
        state: &mut Self::State,
        _props: &Self::Props,
        _msg: Self::Msg,
        tx: &mut Tx,
    ) -> Result<(), ComponentError> {
        state.0 += 1;
        tx.changed(kpui_types::TopicId(1));
        Ok(())
    }

    fn emit(state: &Self::State, _props: &Self::Props, _cx: &ReadCtx, ui: &mut SlotWriter) {
        ui.text(NodeKey::from_str("mount/probe"), &state.0.to_string());
    }

    fn unmount(_state: Self::State, _cx: &mut UnmountCtx) {}
}

fn find_node(kernel: &Kernel, scope: ScopeId, parent: NodeId, key: LocalNodeKey) -> NodeId {
    let record = kernel.scope(scope).unwrap();
    record
        .node_map
        .as_slice()
        .iter()
        .copied()
        .find(|node| {
            kernel
                .node(*node)
                .is_some_and(|meta| meta.parent() == parent && meta.local_key() == key)
        })
        .unwrap()
}

#[test]
fn reconciliation_preserves_reordered_identity_and_parent_namespaces() {
    let mut kernel = Kernel::new();
    let scope = kernel.create_scope().unwrap();
    let root = kernel.scope(scope).unwrap().scope_root();
    let key_a = NodeKey::from_str("panel/a");
    let key_b = NodeKey::from_str("panel/b");
    let label = LocalNodeKey::semantic(NodeKey::from_str("label"));
    let row = RowKey::new(41).unwrap();
    let row_as_semantic = NodeKey::from_row(row);

    let mut first = SlotWriter::new();
    first.container(key_a, StyleId::DEFAULT, |ui| {
        ui.row(row, StyleId::DEFAULT, |_| {});
        ui.text(row_as_semantic, "same value, semantic namespace");
        ui.text(label.key, "A label");
    });
    first.container(key_b, StyleId::DEFAULT, |ui| ui.text(label.key, "B label"));
    kernel.reconcile(scope, first.finish().unwrap()).unwrap();

    let panel_a = find_node(&kernel, scope, root, LocalNodeKey::semantic(key_a));
    let panel_b = find_node(&kernel, scope, root, LocalNodeKey::semantic(key_b));
    let label_a = find_node(&kernel, scope, panel_a, label);
    let label_b = find_node(&kernel, scope, panel_b, label);
    let row_node = find_node(&kernel, scope, panel_a, LocalNodeKey::row(row));
    let semantic_same_value = find_node(
        &kernel,
        scope,
        panel_a,
        LocalNodeKey::semantic(row_as_semantic),
    );
    assert_ne!(row_node, semantic_same_value);

    let mut reordered = SlotWriter::new();
    reordered.container(key_b, StyleId::DEFAULT, |ui| ui.text(label.key, "B label"));
    reordered.container(key_a, StyleId::DEFAULT, |ui| {
        ui.row(row, StyleId::DEFAULT, |_| {});
        ui.text(row_as_semantic, "same value, semantic namespace");
        ui.text(label.key, "A label");
    });
    kernel
        .reconcile(scope, reordered.finish().unwrap())
        .unwrap();

    assert_eq!(
        find_node(&kernel, scope, root, LocalNodeKey::semantic(key_a)),
        panel_a
    );
    assert_eq!(
        find_node(&kernel, scope, root, LocalNodeKey::semantic(key_b)),
        panel_b
    );
    assert_eq!(find_node(&kernel, scope, panel_a, label), label_a);
    assert_eq!(find_node(&kernel, scope, panel_b, label), label_b);
    assert_eq!(
        find_node(&kernel, scope, panel_a, LocalNodeKey::row(row)),
        row_node
    );
    assert_eq!(
        find_node(
            &kernel,
            scope,
            panel_a,
            LocalNodeKey::semantic(row_as_semantic)
        ),
        semantic_same_value
    );
}

/// Verifies payload-only commits preserve node identities and recycle candidate buffers.
#[test]
fn reusable_reconciliation_recycles_payload_buffers_without_growing_pages() {
    let mut kernel = Kernel::new();
    let scope = kernel.create_scope().unwrap();
    let mut writer = SlotWriter::with_capacity(8, 128);
    let mut candidate = StagedChunk::with_capacity(8, 128);
    let (slot_capacity, site_capacity) = candidate.buffer_capacities();
    let mut persistent_nodes = Vec::new();
    let mut page_count = 0;

    for frame in 0..8 {
        writer.clear_keep_capacity();
        writer.container(NodeKey::from_str("reuse/root"), StyleId::DEFAULT, |ui| {
            for (row_id, key) in [(1, "reuse/first"), (2, "reuse/second")] {
                if let Some(row) = RowKey::new(row_id) {
                    ui.row(row, StyleId::DEFAULT, |row_ui| {
                        row_ui.text_fmt(NodeKey::from_str(key), format_args!("Frame {frame:010}"));
                    });
                }
            }
        });
        writer.finish_into(&mut candidate).unwrap();
        let previous_text_pointer = (frame > 0).then(|| {
            kernel
                .scope(scope)
                .unwrap()
                .committed()
                .payloads()
                .get_text(0)
                .unwrap()
                .as_ptr()
        });
        let delta = kernel.reconcile_reusing(scope, &mut candidate).unwrap();
        assert!(delta.diff().payload_changed());
        assert_eq!(
            candidate.buffer_capacities(),
            (slot_capacity, site_capacity)
        );

        let current_nodes = kernel.scope(scope).unwrap().node_map.as_slice();
        if frame == 0 {
            persistent_nodes.extend_from_slice(current_nodes);
            page_count = kernel.regular_page_count();
        } else {
            assert_eq!(current_nodes, persistent_nodes);
        }
        assert_eq!(kernel.regular_page_count(), page_count);

        if let Some(previous_text_pointer) = previous_text_pointer {
            candidate
                .payloads_mut()
                .push_str("recycled probe", SourceSite::synthetic("reuse", 1, 1))
                .unwrap();
            assert_eq!(
                candidate.payloads().get_text(0).unwrap().as_ptr(),
                previous_text_pointer
            );
            candidate.clear_keep_capacity();
        }
    }
}

#[test]
fn malformed_duplicate_candidate_preserves_committed_chunk_and_both_source_sites() {
    let mut kernel = Kernel::new();
    let scope = kernel.create_scope().unwrap();
    let mut good = SlotWriter::new();
    good.text(NodeKey::from_str("stable"), "old");
    kernel.reconcile(scope, good.finish().unwrap()).unwrap();
    let old_handle = kernel.scope(scope).unwrap().active;
    let old_generation = kernel.scope(scope).unwrap().committed.generation();

    let duplicate_key = NodeKey::from_str("duplicate");
    let mut first = Slot::new(duplicate_key, SlotKind::Text, StyleId::DEFAULT);
    first.next_sibling = 1;
    let second = Slot::new(duplicate_key, SlotKind::Text, StyleId::DEFAULT);
    let first_site = SourceSite::synthetic("candidate.rs", 10, 3);
    let duplicate_site = SourceSite::synthetic("candidate.rs", 11, 3);
    let bad = StagedChunk::from_parts_for_test(
        vec![first, second],
        vec![first_site, duplicate_site],
        ScopePayloadBank::new(),
        None,
    );
    assert!(matches!(
        kernel.reconcile(scope, bad),
        Err(ReconcileError::Emit(EmitError::DuplicateSiblingKey {
            first_site: first,
            duplicate_site: duplicate,
            ..
        })) if first == first_site && duplicate == duplicate_site
    ));
    assert_eq!(kernel.scope(scope).unwrap().active, old_handle);
    assert_eq!(
        kernel.scope(scope).unwrap().committed.generation(),
        old_generation
    );
    assert_eq!(kernel.live_slot_count(), 1);
}

#[test]
fn foreign_bound_action_fails_in_writer_and_kernel_with_same_route_id() {
    let registry_a = NonZeroU64::new(101).unwrap();
    let registry_b = NonZeroU64::new(202).unwrap();
    let route = RouteId::new(0, NonZeroU32::MIN);
    let action_a = BoundAction::new(registry_a, route, 7);
    let action_b = BoundAction::new(registry_b, route, 7);
    assert_eq!(action_a.route(), action_b.route());

    let mut foreign_writer = SlotWriter::for_registry(registry_b);
    foreign_writer.text(NodeKey::from_str("button"), "button");
    foreign_writer.on_click(action_a);
    assert!(matches!(
        foreign_writer.finish(),
        Err(EmitError::ForeignRegistryRoute {
            expected: Some(expected),
            actual,
            ..
        }) if expected == registry_b && actual == registry_a
    ));

    let mut valid_writer = SlotWriter::for_registry(registry_a);
    valid_writer.text(NodeKey::from_str("button"), "button");
    valid_writer.on_click(action_a);
    let candidate = valid_writer.finish().unwrap();
    let mut kernel = Kernel::new();
    let scope = kernel.create_scope_for_registry(Some(registry_b)).unwrap();
    assert!(matches!(
        kernel.reconcile(scope, candidate),
        Err(ReconcileError::ForeignRegistryRoute {
            expected: Some(expected),
            actual: Some(actual),
        }) if expected == registry_b && actual == registry_a
    ));
    assert_eq!(kernel.live_slot_count(), 0);
}

#[derive(Default)]
struct FailingMount {
    mount_calls: usize,
    rollback_calls: usize,
}

impl ReconcileHooks for FailingMount {
    fn on_mount(
        &mut self,
        _scope: ScopeId,
        _node: NodeId,
        _slot: Slot,
        _mount: Option<crate::payload::MountDescriptor>,
    ) -> Result<(), ReconcileError> {
        self.mount_calls += 1;
        Err(ReconcileError::HookRejected)
    }

    fn on_rollback(&mut self, _scope: ScopeId, _node: NodeId) {
        self.rollback_calls += 1;
    }
}

#[test]
fn mount_failure_rolls_back_nodes_and_pool_allocation_without_replacing_commit() {
    let mut kernel = Kernel::new();
    let mut registry = Registry::new();
    let driver = registry.component::<MountProbe>().unwrap();
    let scope = kernel
        .create_scope_for_registry(Some(registry.registry_id()))
        .unwrap();
    let mut initial = SlotWriter::for_registry(registry.registry_id());
    initial.text(NodeKey::from_str("stable"), "previous");
    kernel.reconcile(scope, initial.finish().unwrap()).unwrap();
    let old_handle = kernel.scope(scope).unwrap().active;
    let old_generation = kernel.scope(scope).unwrap().committed.generation();
    let old_nodes = kernel.live_node_count();
    let old_live_slots = kernel.live_slot_count();

    let mut candidate = SlotWriter::for_registry(registry.registry_id());
    candidate.component(NodeKey::from_str("component"), driver, 4);
    let mut hooks = FailingMount::default();
    assert_eq!(
        kernel.reconcile_with_hooks(scope, candidate.finish().unwrap(), &mut hooks),
        Err(ReconcileError::HookRejected)
    );
    assert_eq!(hooks.mount_calls, 1);
    assert_eq!(hooks.rollback_calls, 1);
    assert_eq!(kernel.live_node_count(), old_nodes);
    assert_eq!(kernel.live_slot_count(), old_live_slots);
    assert_eq!(kernel.scope(scope).unwrap().active, old_handle);
    assert_eq!(
        kernel.scope(scope).unwrap().committed.generation(),
        old_generation
    );
}

#[test]
fn mounted_scope_transfer_preserves_identity_and_rejects_duplicates_and_cycles() {
    let mut kernel = Kernel::new();
    let host = kernel.create_scope().unwrap();
    let host_root = kernel.scope(host).unwrap().scope_root();
    let child = kernel.create_scope().unwrap();
    let mount_key = LocalNodeKey::semantic(NodeKey::from_str("child/mount"));

    kernel.transfer_scope(child, host_root, mount_key).unwrap();
    assert!(kernel.is_scope_alive(child));
    assert_eq!(kernel.scope(child).unwrap().parent_mount(), host_root);
    let child_root = kernel.scope(child).unwrap().scope_root();

    let duplicate = kernel.create_scope().unwrap();
    assert_eq!(
        kernel.transfer_scope(duplicate, host_root, mount_key),
        Err(ReconcileError::DuplicateMount)
    );
    assert!(kernel.is_scope_alive(duplicate));
    assert_eq!(
        kernel.transfer_scope(
            host,
            child_root,
            LocalNodeKey::semantic(NodeKey::from_str("cycle")),
        ),
        Err(ReconcileError::AncestorCycle)
    );
}
