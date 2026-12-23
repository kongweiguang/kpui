// @author kongweiguang

//! End-to-end coverage for tree editing, scope transfer, layout, and persistence.

use crate::{
    DockEdge, DockError, DockNode, DockNodeId, DockTab, DockTree, PanelDescriptor, PanelId,
    SplitAxis, decode_snapshot, encode_snapshot, restore_from_snapshot,
};
use kpui_kernel::context::{ComponentError, MountCtx, ReadCtx, Tx, UnmountCtx};
use kpui_kernel::{
    ComponentDriver, Kernel, ReconcileError, ReconcileHooks, Registry, Slot, SlotWriter, ValueState,
};
use kpui_types::{LocalNodeKey, NodeId, NodeKey, Px, Rect, ScaleFactor, ScopeId};

struct MountProbe;

impl ComponentDriver for MountProbe {
    type Props = u32;
    type State = ValueState<u32>;
    type Msg = ();

    /// Builds retained probe state for the lifecycle-count integration test.
    fn mount(props: &Self::Props, _cx: &mut MountCtx) -> Result<Self::State, ComponentError> {
        Ok(ValueState(*props))
    }

    /// Keeps the test component update contract valid without introducing messages.
    fn update(
        _state: &mut Self::State,
        _props: &Self::Props,
        _msg: Self::Msg,
        _tx: &mut Tx,
    ) -> Result<(), ComponentError> {
        Ok(())
    }

    /// Emits one stable leaf so reconciliation owns a real component mount.
    fn emit(state: &Self::State, _props: &Self::Props, _cx: &ReadCtx, ui: &mut SlotWriter) {
        ui.text(NodeKey::from_str("dock/test/probe"), &state.0.to_string());
    }

    /// Releases the test component state when its containing scope is unmounted.
    fn unmount(_state: Self::State, _cx: &mut UnmountCtx) {}
}

#[derive(Default)]
struct CountingHooks {
    watched: Option<ScopeId>,
    mounts: usize,
    unmounts: usize,
}

impl ReconcileHooks for CountingHooks {
    /// Counts a typed component mount in the watched transferred scope.
    fn on_component_mount(
        &mut self,
        scope: ScopeId,
        _node: NodeId,
        _slot: Slot,
        _mount: Option<kpui_kernel::MountDescriptor>,
        _props: Option<&kpui_kernel::ComponentProps>,
    ) -> Result<(), ReconcileError> {
        if self.watched == Some(scope) {
            self.mounts += 1;
        }
        Ok(())
    }

    /// Counts component node removals in the watched transferred scope.
    fn on_unmount(&mut self, scope: ScopeId, _node: NodeId, _old_slot: Slot) {
        if self.watched == Some(scope) {
            self.unmounts += 1;
        }
    }
}

/// Builds a five-pane tree while keeping the original tab in the first leaf.
fn five_pane_tree(scopes: &[ScopeId]) -> (DockTree, DockNodeId, DockNodeId) {
    let mut tree = DockTree::new();
    let mut source = tree.set_root_tabs(vec![
        DockTab::new(scopes[0], 0).with_panel_id(PanelId::new(101).unwrap()),
    ]);
    let mut destination = source;
    for (index, scope) in scopes.iter().enumerate().take(5).skip(1) {
        let tab = DockTab::new(*scope, index as u32)
            .with_panel_id(PanelId::new(101 + index as u64).unwrap());
        let (first, second) = tree
            .split_node(source, SplitAxis::Horizontal, 0.5, tab, false)
            .unwrap();
        source = first;
        destination = second;
    }
    (tree, source, destination)
}

/// Confirms a five-pane drag moves a live scope without lifecycle remount or unmount.
#[test]
fn five_pane_transfer_preserves_live_scope_and_component_mount_count() {
    let mut kernel = Kernel::new();
    let mut registry = Registry::new();
    let driver = registry.component::<MountProbe>().unwrap();
    let panel_scope = kernel
        .create_scope_for_registry(Some(registry.registry_id()))
        .unwrap();
    let mut pane_hosts = Vec::new();
    for _ in 0..5 {
        let host = kernel.create_scope().unwrap();
        pane_hosts.push(kernel.scope(host).unwrap().scope_root());
    }
    let original_key = LocalNodeKey::semantic(NodeKey::from_str("dock/pane/original"));
    kernel
        .transfer_scope(panel_scope, pane_hosts[0], original_key)
        .unwrap();
    let mut writer = SlotWriter::for_registry(registry.registry_id());
    writer.component(NodeKey::from_str("dock/component"), driver, 7);
    let mut hooks = CountingHooks {
        watched: Some(panel_scope),
        ..CountingHooks::default()
    };
    kernel
        .reconcile_with_hooks(panel_scope, writer.finish().unwrap(), &mut hooks)
        .unwrap();
    let other_scopes = (0..4)
        .map(|_| kernel.create_scope().unwrap())
        .collect::<Vec<_>>();
    let mut all_scopes = vec![panel_scope];
    all_scopes.extend(other_scopes);
    let (mut tree, source, destination) = five_pane_tree(&all_scopes);
    let next_key = LocalNodeKey::semantic(NodeKey::from_str("dock/pane/moved"));

    tree.move_tab_to_pane(&mut kernel, source, 0, destination, pane_hosts[4], next_key)
        .unwrap();

    assert_eq!(hooks.mounts, 1);
    assert_eq!(hooks.unmounts, 0);
    assert_eq!(
        kernel.scope(panel_scope).unwrap().parent_mount(),
        pane_hosts[4]
    );
    assert!(tree.pane_tabs(source).unwrap().is_empty());
    assert_eq!(tree.pane_tabs(destination).unwrap().len(), 2);
}

/// Confirms kernel transfer failures leave all dock nodes and selections unchanged.
#[test]
fn duplicate_mount_and_ancestor_cycle_rejections_are_atomic() {
    let mut kernel = Kernel::new();
    let source_host = kernel.create_scope().unwrap();
    let target_host = kernel.create_scope().unwrap();
    let moving = kernel.create_scope().unwrap();
    let resident = kernel.create_scope().unwrap();
    let source_root = kernel.scope(source_host).unwrap().scope_root();
    let target_root = kernel.scope(target_host).unwrap().scope_root();
    let same_key = LocalNodeKey::semantic(NodeKey::from_str("dock/shared"));
    kernel
        .transfer_scope(moving, source_root, same_key)
        .unwrap();
    kernel
        .transfer_scope(resident, target_root, same_key)
        .unwrap();
    let mut tree = DockTree::new();
    let root = tree.set_root_tabs(vec![
        DockTab::new(moving, 1).with_panel_id(PanelId::new(1).unwrap()),
    ]);
    let (source, destination) = tree
        .split_node(
            root,
            SplitAxis::Horizontal,
            0.5,
            DockTab::new(resident, 2).with_panel_id(PanelId::new(2).unwrap()),
            false,
        )
        .unwrap();
    let before_duplicate = tree.clone();
    assert_eq!(
        tree.move_tab_to_pane(&mut kernel, source, 0, destination, target_root, same_key),
        Err(DockError::Transfer(ReconcileError::DuplicateMount))
    );
    assert_eq!(tree, before_duplicate);

    let cycle_parent = kernel.scope(moving).unwrap().scope_root();
    let before_cycle = tree.clone();
    assert_eq!(
        tree.move_tab_to_pane(
            &mut kernel,
            source,
            0,
            destination,
            cycle_parent,
            LocalNodeKey::semantic(NodeKey::from_str("dock/cycle")),
        ),
        Err(DockError::Transfer(ReconcileError::AncestorCycle))
    );
    assert_eq!(tree, before_cycle);
}

/// Confirms independent edge memories and exact maximize restoration.
#[test]
fn edge_memory_and_maximize_restore_exact_state() {
    let mut tree = DockTree::new();
    let root = tree.set_root_tabs(vec![DockTab::new(ScopeId::from_raw(1_u64 << 32), 1)]);
    let (left, right) = tree
        .split_node(
            root,
            SplitAxis::Horizontal,
            0.5,
            DockTab::new(ScopeId::from_raw((1_u64 << 32) | 1), 2),
            false,
        )
        .unwrap();
    tree.collapse_edge(DockEdge::Left, left, Px(240.5)).unwrap();
    tree.collapse_edge(DockEdge::Right, right, Px(317.25))
        .unwrap();
    tree.collapse_edge(DockEdge::Bottom, root, Px(92.0))
        .unwrap();
    assert_eq!(tree.restore_edge(DockEdge::Left), Some((left, Px(240.5))));
    assert_eq!(
        tree.restore_edge(DockEdge::Right),
        Some((right, Px(317.25)))
    );
    assert_eq!(tree.restore_edge(DockEdge::Bottom), Some((root, Px(92.0))));
    assert!(!tree.is_edge_collapsed(DockEdge::Left));

    tree.maximize_panel(right, 0).unwrap();
    assert_eq!(tree.maximized(), Some((right, 0)));
    let bounds = Rect::from_xywh(3.0, 5.0, 701.0, 409.0);
    let panes = tree
        .compute_layout(bounds, ScaleFactor::STANDARD_1X)
        .unwrap();
    assert_eq!(panes.len(), 1);
    assert_eq!(panes[0].node(), right);
    assert_eq!(panes[0].logical(), bounds);
    assert_eq!(tree.restore_maximize(), Some((right, 0)));
    assert_eq!(tree.maximized(), None);
}

/// Confirms recursively split panes share snapped edges at all required DPI scales.
#[test]
fn fractional_dpi_layout_has_shared_edges_and_anchored_terminals() {
    let mut tree = DockTree::new();
    let root = tree.set_root_tabs(vec![DockTab::new(ScopeId::from_raw(1_u64 << 32), 1)]);
    let (_, right) = tree
        .split_node(
            root,
            SplitAxis::Horizontal,
            0.37,
            DockTab::new(ScopeId::from_raw((1_u64 << 32) | 1), 2),
            false,
        )
        .unwrap();
    tree.split_node(
        right,
        SplitAxis::Vertical,
        0.41,
        DockTab::new(ScopeId::from_raw((1_u64 << 32) | 2), 3),
        false,
    )
    .unwrap();
    let bounds = Rect::from_xywh(0.7, -3.2, 101.3, 73.1);
    for dpi in [1.0, 1.25, 1.5, 1.75, 2.0, 2.25] {
        let scale = ScaleFactor::new(dpi).unwrap();
        let panes = tree.compute_layout(bounds, scale).unwrap();
        assert_eq!(panes.len(), 3);
        let left = panes[0].physical();
        let upper = panes[1].physical();
        let lower = panes[2].physical();
        let left_right = left.origin.x.0 + left.size.width.0;
        let upper_right = upper.origin.x.0 + upper.size.width.0;
        let upper_bottom = upper.origin.y.0 + upper.size.height.0;
        assert_eq!(left_right, upper.origin.x.0);
        assert_eq!(left_right, lower.origin.x.0);
        assert_eq!(upper_bottom, lower.origin.y.0);
        assert_eq!(left.origin.y.0, upper.origin.y.0);
        assert_eq!(
            left.origin.y.0 + left.size.height.0,
            lower.origin.y.0 + lower.size.height.0
        );
        assert_eq!(
            upper_right,
            scale.snap_edge(f64::from(bounds.max_x())).unwrap().0
        );
        assert_eq!(
            lower.origin.y.0 + lower.size.height.0,
            scale.snap_edge(f64::from(bounds.max_y())).unwrap().0
        );
    }
}

/// Builds a special-character snapshot fixture with fresh source scopes.
fn snapshot_fixture(kernel: &mut Kernel) -> (DockTree, Vec<ScopeId>) {
    let scopes = (0..3)
        .map(|_| kernel.create_scope().unwrap())
        .collect::<Vec<_>>();
    let mut tree = DockTree::new();
    let root = tree.set_root_tabs(vec![
        DockTab::new(scopes[0], 11).with_panel_id(PanelId::new(11).unwrap()),
        DockTab::new(scopes[1], 22).with_panel_id(PanelId::new(22).unwrap()),
    ]);
    tree.set_active_tab(root, 1).unwrap();
    let (_, right) = tree
        .split_node(
            root,
            SplitAxis::Horizontal,
            0.43,
            DockTab::new(scopes[2], 33).with_panel_id(PanelId::new(33).unwrap()),
            false,
        )
        .unwrap();
    tree.collapse_edge(DockEdge::Right, right, Px(333.75))
        .unwrap();
    (tree, scopes)
}

/// Confirms escaped text round-trips and restoration supplies fresh runtime scopes.
#[test]
fn snapshot_round_trip_escapes_text_and_restores_fresh_scopes() {
    let mut kernel = Kernel::new();
    let (tree, source_scopes) = snapshot_fixture(&mut kernel);
    let snapshot = tree
        .to_snapshot(|tab| {
            let panel_id = tab.panel_id().ok_or(DockError::MissingPanelId)?;
            Ok(PanelDescriptor::new(panel_id, "kind|line\n\t\\")
                .with_title("Title | next\nrow\t\\")
                .with_state("state\n\t|\\tail"))
        })
        .unwrap();
    let encoded = encode_snapshot(&snapshot);
    let decoded = decode_snapshot(&encoded).unwrap();
    assert_eq!(decoded, snapshot);
    assert!(!encoded.contains("ScopeId"));
    for scope in &source_scopes {
        assert!(!encoded.contains(&scope.raw().to_string()));
    }
    assert_eq!(decoded.panels()[0].kind(), "kind|line\n\t\\");
    assert_eq!(decoded.panels()[0].title(), "Title | next\nrow\t\\");
    assert_eq!(decoded.panels()[0].state(), "state\n\t|\\tail");

    let restored = restore_from_snapshot(&decoded, |_| {
        kernel.create_scope().map_err(DockError::Transfer)
    })
    .unwrap();
    for record in decoded.nodes() {
        if let Some(DockNode::Tabs { tabs, active }) = restored.node(record.id()) {
            assert!(
                tabs.iter()
                    .all(|tab| !source_scopes.contains(&tab.panel_scope()))
            );
            assert!(*active < tabs.len());
        }
    }
    assert!(restored.is_edge_collapsed(DockEdge::Right));
}

/// Confirms malformed headers, cyclic references, dangling references, and zero IDs fail closed.
#[test]
fn snapshot_rejects_malformed_cyclic_dangling_and_zero_id_records() {
    let mut kernel = Kernel::new();
    let (tree, _) = snapshot_fixture(&mut kernel);
    let snapshot = tree
        .to_snapshot(|tab| {
            Ok(PanelDescriptor::new(
                tab.panel_id().ok_or(DockError::MissingPanelId)?,
                "panel",
            ))
        })
        .unwrap();
    let encoded = encode_snapshot(&snapshot);
    assert!(decode_snapshot(&encoded.replace("DOCKTREE|1", "DOCKTREE|2")).is_err());
    assert!(decode_snapshot(&(encoded.clone() + "GARBAGE|tail\n")).is_err());
    assert!(
        decode_snapshot(&encoded.replace("NODE|0|S|H|0.43|1|2", "NODE|0|S|H|0.43|0|2")).is_err()
    );
    assert!(
        decode_snapshot(&encoded.replace("NODE|0|S|H|0.43|1|2", "NODE|0|S|H|0.43|1|99")).is_err()
    );
    assert!(decode_snapshot(&encoded.replace("PANEL|11|", "PANEL|0|",)).is_err());
}

/// Confirms same-pane moves reorder tabs and retain the selected tab identity.
#[test]
fn same_pane_transfer_reorders_without_losing_active_selection() {
    let mut kernel = Kernel::new();
    let host = kernel.create_scope().unwrap();
    let host_root = kernel.scope(host).unwrap().scope_root();
    let first = kernel.create_scope().unwrap();
    let second = kernel.create_scope().unwrap();
    kernel
        .transfer_scope(
            first,
            host_root,
            LocalNodeKey::semantic(NodeKey::from_str("dock/first")),
        )
        .unwrap();
    kernel
        .transfer_scope(
            second,
            host_root,
            LocalNodeKey::semantic(NodeKey::from_str("dock/second")),
        )
        .unwrap();
    let mut tree = DockTree::new();
    let pane = tree.set_root_tabs(vec![
        DockTab::new(first, 1).with_panel_id(PanelId::new(1).unwrap()),
        DockTab::new(second, 2).with_panel_id(PanelId::new(2).unwrap()),
    ]);
    tree.set_active_tab(pane, 0).unwrap();
    tree.move_tab_to_pane(
        &mut kernel,
        pane,
        0,
        pane,
        host_root,
        LocalNodeKey::semantic(NodeKey::from_str("dock/first/moved")),
    )
    .unwrap();
    let tabs = tree.pane_tabs(pane).unwrap();
    assert_eq!(tabs[0].panel_scope(), second);
    assert_eq!(tabs[1].panel_scope(), first);
    assert_eq!(tree.active_tab(pane), Some(1));
}

/// Confirms split ratios clamp finite inputs and reject non-finite values.
#[test]
fn split_ratio_clamps_finite_values_and_rejects_non_finite_values() {
    let mut tree = DockTree::new();
    let root = tree.set_root_tabs(Vec::new());
    let (first, _) = tree
        .split_node(
            root,
            SplitAxis::Horizontal,
            5.0,
            DockTab::new(ScopeId::from_raw(1_u64 << 32), 1),
            false,
        )
        .unwrap();
    assert_eq!(tree.set_split_ratio(root, -2.0), Ok(()));
    assert!(matches!(
        tree.node(root),
        Some(DockNode::Split { ratio, .. }) if *ratio == 0.05
    ));
    assert_eq!(
        tree.set_split_ratio(root, f32::INFINITY),
        Err(DockError::InvalidRatio)
    );
    assert!(tree.node(first).is_some());
}
