// @author kongweiguang

//! Revision-checked explicit mount transfer regression coverage.

use super::*;
use crate::reconcile::SlotWriter;
use kpui_types::{LocalNodeKey, NodeKey, StyleId};

/// Commits explicit child mounts and returns their persistent host node identities.
fn commit_mounts(kernel: &mut Kernel, host_scope: ScopeId, children: &[ScopeId]) -> Vec<NodeId> {
    let mut writer = SlotWriter::new();
    for (index, child) in children.iter().copied().enumerate() {
        writer.sub_scope(NodeKey::from_str(&format!("mount/{index}")), child);
    }
    kernel
        .reconcile(host_scope, writer.finish().unwrap())
        .unwrap();
    (0..children.len())
        .map(|index| kernel.committed_scope_node_id(host_scope, index).unwrap())
        .collect()
}

/// Commits ordinary container slots that can receive explicit mount declarations.
fn commit_targets(kernel: &mut Kernel, host_scope: ScopeId, count: usize) -> Vec<NodeId> {
    let mut writer = SlotWriter::new();
    for index in 0..count {
        writer.container(
            NodeKey::from_str(&format!("target/{index}")),
            StyleId::DEFAULT,
            |_| {},
        );
    }
    kernel
        .reconcile(host_scope, writer.finish().unwrap())
        .unwrap();
    (0..count)
        .map(|index| kernel.committed_scope_node_id(host_scope, index).unwrap())
        .collect()
}

/// Creates an optimistic request from the kernel's current revision.
fn request(
    kernel: &Kernel,
    child: ScopeId,
    source: NodeId,
    destination: NodeId,
) -> TransferRequest {
    TransferRequest::new(child, source, destination, kernel.mount_revision())
}

#[test]
fn same_pane_reorder_keeps_mount_identity_and_advances_revision() {
    let mut kernel = Kernel::new();
    let host = kernel.create_scope().unwrap();
    let child = kernel.create_scope().unwrap();
    let source = commit_mounts(&mut kernel, host, &[child])[0];
    let revision = kernel.mount_revision();

    let reorder = request(&kernel, child, source, source);
    kernel.transfer_mounted_scope(reorder).unwrap();

    assert_eq!(kernel.parent_mount(child), Some(source));
    assert_eq!(kernel.mount_revision(), revision + 1);
    assert_eq!(
        kernel.mounted_child(kernel.committed_mounts(host).unwrap()[0]),
        Some(child)
    );
}

#[test]
fn transfer_accepts_a_target_slot_created_in_the_same_emission_turn() {
    let mut kernel = Kernel::new();
    let source_scope = kernel.create_scope().unwrap();
    let destination_scope = kernel.create_scope().unwrap();
    let child = kernel.create_scope().unwrap();
    let source = commit_mounts(&mut kernel, source_scope, &[child])[0];
    let destination = commit_targets(&mut kernel, destination_scope, 1)[0];
    let transfer = request(&kernel, child, source, destination);

    kernel.transfer_mounted_scope(transfer).unwrap();

    assert_eq!(
        kernel.node(source).and_then(|view| view.mounted_scope()),
        None
    );
    assert_eq!(
        kernel
            .node(destination)
            .and_then(|view| view.mounted_scope()),
        Some(child)
    );
    assert_eq!(kernel.parent_mount(child), Some(destination));
    assert_eq!(kernel.committed_mounts(source_scope).unwrap().len(), 0);
    let target_mounts = kernel.committed_mounts(destination_scope).unwrap();
    assert_eq!(target_mounts.len(), 1);
    assert_eq!(kernel.mounted_child(target_mounts[0]), Some(child));
}

#[test]
fn two_panel_swap_commits_both_declarations_and_parent_links_atomically() {
    let mut kernel = Kernel::new();
    let host = kernel.create_scope().unwrap();
    let first = kernel.create_scope().unwrap();
    let second = kernel.create_scope().unwrap();
    let hosts = commit_mounts(&mut kernel, host, &[first, second]);
    let revision = kernel.mount_revision();
    let requests = [
        TransferRequest::new(first, hosts[0], hosts[1], revision),
        TransferRequest::new(second, hosts[1], hosts[0], revision),
    ];

    kernel.transfer_mounted_scopes(&requests).unwrap();

    assert_eq!(kernel.parent_mount(first), Some(hosts[1]));
    assert_eq!(kernel.parent_mount(second), Some(hosts[0]));
    assert_eq!(
        kernel.node(hosts[0]).and_then(|view| view.mounted_scope()),
        Some(second)
    );
    assert_eq!(
        kernel.node(hosts[1]).and_then(|view| view.mounted_scope()),
        Some(first)
    );
    let mounts = kernel.committed_mounts(host).unwrap();
    assert_eq!(mounts.len(), 2);
    assert_eq!(kernel.mounted_child(mounts[0]), Some(second));
    assert_eq!(kernel.mounted_child(mounts[1]), Some(first));
}

#[test]
fn stale_mount_revision_is_rejected_without_any_state_change() {
    let mut kernel = Kernel::new();
    let source_scope = kernel.create_scope().unwrap();
    let destination_scope = kernel.create_scope().unwrap();
    let child = kernel.create_scope().unwrap();
    let source = commit_mounts(&mut kernel, source_scope, &[child])[0];
    let destination = commit_targets(&mut kernel, destination_scope, 1)[0];
    let stale = request(&kernel, child, source, destination);
    let reorder = request(&kernel, child, source, source);
    kernel.transfer_mounted_scope(reorder).unwrap();
    let revision = kernel.mount_revision();
    let source_mounts = kernel.committed_mounts(source_scope).unwrap();
    let destination_mounts = kernel.committed_mounts(destination_scope).unwrap();
    let child_parent = kernel.parent_mount(child);
    let source_child = kernel.node(source).and_then(|view| view.mounted_scope());
    let destination_child = kernel
        .node(destination)
        .and_then(|view| view.mounted_scope());

    assert_eq!(
        kernel.transfer_mounted_scope(stale),
        Err(ReconcileError::StaleMountRevision {
            expected: stale.expected_mount_revision(),
            current: revision,
        })
    );
    assert_eq!(kernel.mount_revision(), revision);
    assert_eq!(
        kernel.committed_mounts(source_scope).unwrap(),
        source_mounts
    );
    assert_eq!(
        kernel.committed_mounts(destination_scope).unwrap(),
        destination_mounts
    );
    assert_eq!(kernel.parent_mount(child), child_parent);
    assert_eq!(
        kernel.node(source).and_then(|view| view.mounted_scope()),
        source_child
    );
    assert_eq!(
        kernel
            .node(destination)
            .and_then(|view| view.mounted_scope()),
        destination_child
    );
}

#[test]
fn request_constructors_preserve_all_authoritative_fields() {
    let child = ScopeId::from_raw(1_u64 << 32);
    let source = NodeId::from_raw(1_u64 << 32);
    let destination = NodeId::from_raw((1_u64 << 32) | 1);
    let request = TransferRequest::new(child, source, destination, 17);
    assert_eq!(request.child(), child);
    assert_eq!(request.expected_source(), source);
    assert_eq!(request.destination(), destination);
    assert_eq!(request.expected_mount_revision(), 17);
}

#[test]
fn legacy_parent_key_transfer_remains_available() {
    let mut kernel = Kernel::new();
    let host = kernel.create_scope().unwrap();
    let child = kernel.create_scope().unwrap();
    let host_root = kernel.scope(host).unwrap().scope_root();
    kernel
        .transfer_scope(
            child,
            host_root,
            LocalNodeKey::semantic(NodeKey::from_str("legacy/mount")),
        )
        .unwrap();
    assert_eq!(kernel.parent_mount(child), Some(host_root));
}
