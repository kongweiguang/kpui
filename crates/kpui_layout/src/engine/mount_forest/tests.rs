// @author kongweiguang

//! Virtual mounted-scope traversal and global logical-origin snapping coverage.

use super::*;
use crate::engine::LayoutNode;
use kpui_kernel::{Kernel, SlotWriter};
use kpui_style::{DisplayMode, LayoutStyle, Sizing};
use kpui_types::{NodeKey, Point, Px, ScaleFactor, ScopeId, Size, StyleId};

/// Commits one root slot and optionally an explicit child-scope mount.
fn commit_scope(kernel: &mut Kernel, scope: ScopeId, child: Option<ScopeId>) {
    let mut writer = SlotWriter::new();
    writer.container(NodeKey::from_str("forest/root"), StyleId::DEFAULT, |ui| {
        if let Some(child_scope) = child {
            ui.sub_scope(NodeKey::from_str("forest/child"), child_scope);
        }
    });
    kernel.reconcile(scope, writer.finish().unwrap()).unwrap();
}

/// Creates a tree aligned to a committed root slot and optional child mount slot.
fn scope_layout(has_mount: bool, root_position: f32) -> LayoutTree {
    let root = LayoutNode::new(Size::new(Px(10.0), Px(10.0)))
        .with_style(
            LayoutStyle::new()
                .with_display(DisplayMode::Absolute)
                .with_width(Sizing::Fixed(Px(30.0)))
                .with_height(Sizing::Fixed(Px(30.0))),
            1,
        )
        .with_position(Point::new(Px(root_position), Px(root_position)))
        .with_children(if has_mount { vec![1] } else { Vec::new() });
    if !has_mount {
        return LayoutTree::new(vec![root], 0).unwrap();
    }
    let host = LayoutNode::new(Size::new(Px(10.0), Px(10.0)))
        .with_style(
            LayoutStyle::new()
                .with_display(DisplayMode::Absolute)
                .with_width(Sizing::Fixed(Px(20.0)))
                .with_height(Sizing::Fixed(Px(20.0))),
            2,
        )
        .with_position(Point::new(Px(0.2), Px(0.2)));
    LayoutTree::new(vec![root, host], 0).unwrap()
}

#[test]
fn nested_fractional_mount_origins_snap_once_at_fractional_dpi() {
    let mut kernel = Kernel::new();
    let root = kernel.create_scope().unwrap();
    let middle = kernel.create_scope().unwrap();
    let leaf = kernel.create_scope().unwrap();
    commit_scope(&mut kernel, root, Some(middle));
    commit_scope(&mut kernel, middle, Some(leaf));
    commit_scope(&mut kernel, leaf, None);
    let forest = LayoutForest::new(
        root,
        vec![
            (root, scope_layout(true, 0.2)),
            (middle, scope_layout(true, 0.2)),
            (leaf, scope_layout(false, 0.2)),
        ],
    )
    .unwrap();
    let constraints = Constraints::tight(Size::new(Px(100.0), Px(100.0))).unwrap();
    let mut engine = LayoutEngine::default();

    for dpi in [1.25, 1.5, 1.75] {
        let scale = ScaleFactor::new(dpi).unwrap();
        let result = engine
            .layout_mount_forest(&kernel, &forest, constraints, scale, None)
            .unwrap();
        let address = LayoutAddress::new(leaf, 0);
        let index = result.index_of(address).unwrap();
        let logical = result.layout().logical_origins()[index][0];
        let physical = result.physical_bounds(address).unwrap().origin.x.0;
        assert!((logical - 0.8_f64).abs() < 1e-6);
        assert_eq!(physical, scale.snap_edge(logical).unwrap().0);
        assert_eq!(physical, 1);
        assert_eq!(result.mount_frames().len(), 2);
        assert_eq!(
            result.mount_frames()[0].inherited_transform(),
            [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]
        );
        assert_eq!(result.mount_frames()[0].inherited_clip(), None);
    }
}

#[test]
fn mount_forest_depth_over_128_is_rejected_iteratively() {
    let mut kernel = Kernel::new();
    let scopes: Vec<_> = (0..70).map(|_| kernel.create_scope().unwrap()).collect();
    for index in 0..scopes.len() {
        commit_scope(&mut kernel, scopes[index], scopes.get(index + 1).copied());
    }
    let layouts = scopes
        .iter()
        .enumerate()
        .map(|(index, scope)| (*scope, scope_layout(index + 1 < scopes.len(), 0.0)))
        .collect();
    let forest = LayoutForest::new(scopes[0], layouts).unwrap();
    let constraints = Constraints::tight(Size::new(Px(100.0), Px(100.0))).unwrap();
    let result = LayoutEngine::default().layout_mount_forest(
        &kernel,
        &forest,
        constraints,
        ScaleFactor::STANDARD_1X,
        None,
    );
    assert_eq!(
        result.unwrap_err(),
        LayoutError::MountForestDepthExceeded {
            limit: MAX_MOUNT_FOREST_DEPTH,
        }
    );
}
