// @author kongweiguang

//! Dock-tree and committed mount transfer consistency tests.

use super::*;
use crate::{DockNode, DockNodeId, DockTab, SplitAxis};
use kpui_kernel::{Kernel, SlotWriter};
use kpui_types::{LocalNodeKey, NodeKey, StyleId};

/// Commits each panel scope as a direct explicit mount under one host scope.
fn commit_panel_mounts(
    kernel: &mut Kernel,
    host: kpui_types::ScopeId,
    panels: &[kpui_types::ScopeId],
) -> Vec<NodeId> {
    let mut writer = SlotWriter::new();
    for (index, panel) in panels.iter().copied().enumerate() {
        writer.sub_scope(NodeKey::from_str(&format!("dock/panel/{index}")), panel);
    }
    kernel.reconcile(host, writer.finish().unwrap()).unwrap();
    (0..panels.len())
        .map(|index| kernel.committed_scope_node_id(host, index).unwrap())
        .collect()
}

/// Confirms same-pane reorder rotates committed mount declarations with the dock tabs.
#[test]
fn same_pane_reorder_updates_mount_order_without_duplicates() {
    let mut kernel = Kernel::new();
    let host = kernel.create_scope().unwrap();
    let first = kernel.create_scope().unwrap();
    let second = kernel.create_scope().unwrap();
    let host_root = kernel.scope(host).unwrap().scope_root();
    let _ = commit_panel_mounts(&mut kernel, host, &[first, second]);
    let mut dock = DockTree::new();
    let pane = dock.set_root_tabs(vec![DockTab::new(first, 1), DockTab::new(second, 2)]);

    dock.move_tab_to_pane(
        &mut kernel,
        pane,
        0,
        pane,
        host_root,
        LocalNodeKey::semantic(NodeKey::from_str("dock/reorder")),
    )
    .unwrap();

    assert_eq!(dock.pane_tabs(pane).unwrap()[0].panel_scope(), second);
    assert_eq!(dock.pane_tabs(pane).unwrap()[1].panel_scope(), first);
    let mounts = kernel.committed_mounts(host).unwrap();
    assert_eq!(mounts.len(), 2);
    assert_eq!(kernel.mounted_child(mounts[0]), Some(second));
    assert_eq!(kernel.mounted_child(mounts[1]), Some(first));
    assert_eq!(
        kernel.parent_mount(first),
        Some(kernel.committed_scope_node_id(host, 1).unwrap())
    );
    assert_eq!(
        kernel.parent_mount(second),
        Some(kernel.committed_scope_node_id(host, 0).unwrap())
    );
}

/// Confirms an atomic dock swap updates both host declarations and scope parent links.
#[test]
fn two_pane_swap_keeps_dock_and_kernel_mounts_consistent() {
    let mut kernel = Kernel::new();
    let first_host = kernel.create_scope().unwrap();
    let second_host = kernel.create_scope().unwrap();
    let first = kernel.create_scope().unwrap();
    let second = kernel.create_scope().unwrap();
    let first_mount = commit_panel_mounts(&mut kernel, first_host, &[first])[0];
    let second_mount = commit_panel_mounts(&mut kernel, second_host, &[second])[0];
    let mut dock = DockTree::new();
    let root = dock.set_root_tabs(vec![DockTab::new(first, 1)]);
    let (first_pane, second_pane) = dock
        .split_node(
            root,
            SplitAxis::Horizontal,
            0.5,
            DockTab::new(second, 2),
            false,
        )
        .unwrap();

    dock.swap_tabs(&mut kernel, first_pane, 0, second_pane, 0)
        .unwrap();

    assert_eq!(dock.pane_tabs(first_pane).unwrap()[0].panel_scope(), second);
    assert_eq!(dock.pane_tabs(second_pane).unwrap()[0].panel_scope(), first);
    assert_eq!(kernel.parent_mount(first), Some(second_mount));
    assert_eq!(kernel.parent_mount(second), Some(first_mount));
    assert_eq!(
        kernel.mounted_child(kernel.committed_mounts(first_host).unwrap()[0]),
        Some(second)
    );
    assert_eq!(
        kernel.mounted_child(kernel.committed_mounts(second_host).unwrap()[0]),
        Some(first)
    );
}

/// Confirms a freshly committed target slot can receive a moved tab by its live node identity.
#[test]
fn move_uses_newly_committed_target_slot_reference() {
    let mut kernel = Kernel::new();
    let source_host = kernel.create_scope().unwrap();
    let target_host = kernel.create_scope().unwrap();
    let child = kernel.create_scope().unwrap();
    let source = commit_panel_mounts(&mut kernel, source_host, &[child])[0];
    assert_eq!(kernel.parent_mount(child), Some(source));
    let mut target_writer = SlotWriter::new();
    target_writer.container(
        NodeKey::from_str("dock/new-target"),
        StyleId::DEFAULT,
        |_| {},
    );
    kernel
        .reconcile(target_host, target_writer.finish().unwrap())
        .unwrap();
    let new_target = kernel.committed_scope_node_id(target_host, 0).unwrap();
    let mut dock = DockTree::new();
    let from = dock.set_root_tabs(vec![DockTab::new(child, 1)]);
    let to = DockNodeId::from_index(1);
    dock.nodes.push(DockNode::Empty);

    dock.move_tab_to_pane(
        &mut kernel,
        from,
        0,
        to,
        new_target,
        LocalNodeKey::semantic(NodeKey::from_str("dock/new-target")),
    )
    .unwrap();

    assert_eq!(dock.pane_tabs(to).unwrap()[0].panel_scope(), child);
    assert_eq!(kernel.parent_mount(child), Some(new_target));
    assert_eq!(kernel.committed_mounts(source_host).unwrap().len(), 0);
    assert_eq!(kernel.committed_mounts(target_host).unwrap().len(), 1);
}
