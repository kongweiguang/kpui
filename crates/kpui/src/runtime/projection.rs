// @author kongweiguang

//! Shared committed-scope layout and compact quad projection used by both runtime paths.

use kpui_kernel::{Kernel, Slot, SlotFlags, SlotKind};
use kpui_layout::{Constraints, LayoutEngine, LayoutNode, LayoutResult, LayoutTree};
use kpui_style::{DisplayMode, Palette, StyleTable};
use kpui_text::{ParagraphRequest, TextBackend};
use kpui_types::{Color, DevicePx, NodeId, Point, Px, Rect, ScaleFactor, Size};

use super::{InteractionProjection, RuntimeError};

#[derive(Clone, Copy, Debug)]
pub(super) struct TileGeometry {
    pub(super) logical_width: Px,
    pub(super) logical_height: Px,
    pub(super) origin_x: i32,
    pub(super) origin_y: i32,
    pub(super) width: i32,
    pub(super) height: i32,
}

/// Per-node projection metadata needed by the owned frame snapshot and scene pass.
#[derive(Clone, Copy, Debug)]
pub(super) struct ProjectedSlot {
    pub(super) node_id: NodeId,
    pub(super) bounds: Rect<DevicePx>,
    pub(super) parent_index: Option<usize>,
    pub(super) first_child: u32,
    pub(super) next_sibling: u32,
    pub(super) is_visible: bool,
    pub(super) is_interactive: bool,
    pub(super) is_scroll: bool,
    pub(super) opacity: f32,
    pub(super) clipped_bounds: Rect<DevicePx>,
    pub(super) clip_bounds: Rect<DevicePx>,
}

/// Immutable inputs shared by the per-scope layout and geometry passes.
pub(super) struct ProjectionContext<'a> {
    pub(super) kernel: &'a Kernel,
    pub(super) styles: &'a StyleTable,
    pub(super) palette: &'a Palette,
    pub(super) viewport: Size<Px>,
    pub(super) scale: ScaleFactor,
    pub(super) text_backend: Option<&'a dyn TextBackend>,
    pub(super) interaction: &'a InteractionProjection,
}

/// Optional collection targets keep the app runtime's hot path free of oracle-only arrays.
pub(super) struct ProjectionCapture<'a> {
    pub(super) layout_boxes: &'a mut Vec<(NodeId, kpui_layout::LayoutBox)>,
    pub(super) snapped_bounds: &'a mut Vec<(NodeId, Rect<DevicePx>)>,
    pub(super) hit_regions: &'a mut Vec<super::pipeline::HitRegion>,
    pub(super) slot_scratch: &'a mut Vec<ProjectedSlot>,
    pub(super) clip_scratch: &'a mut Vec<Rect<DevicePx>>,
}

/// Snaps one logical edge with the shared physical-pixel rounding rule.
fn snap_edge(scale: ScaleFactor, value: f64) -> Result<i32, RuntimeError> {
    scale
        .snap_edge(value)
        .map(|edge| edge.0)
        .map_err(|_| RuntimeError::InvalidBinding)
}

/// Creates shared-edge-snapped viewport tiles, keeping one-scope apps on a full-height row.
pub(super) fn tile_geometry(
    viewport: Size<Px>,
    scale: ScaleFactor,
    scope_index: usize,
    columns: usize,
) -> Result<TileGeometry, RuntimeError> {
    if columns == 0 {
        return Err(RuntimeError::InvalidBinding);
    }
    let column = scope_index % columns;
    let row = scope_index / columns;
    let rows = if columns == 1 { 1.0 } else { 10.0 };
    let left = f64::from(viewport.width.0) * column as f64 / columns as f64;
    let right = f64::from(viewport.width.0) * (column + 1) as f64 / columns as f64;
    let top = f64::from(viewport.height.0) * row as f64 / rows;
    let bottom = f64::from(viewport.height.0) * (row + 1) as f64 / rows;
    let x0 = snap_edge(scale, left)?;
    let x1 = snap_edge(scale, right)?;
    let y0 = snap_edge(scale, top)?;
    let y1 = snap_edge(scale, bottom)?;
    Ok(TileGeometry {
        logical_width: Px((right - left) as f32),
        logical_height: Px((bottom - top) as f32),
        origin_x: x0,
        origin_y: y0,
        width: x1.saturating_sub(x0),
        height: y1.saturating_sub(y0),
    })
}

/// Lays out one committed scope and appends its quads in slot declaration order.
pub(super) fn append_scope_projection(
    engine: &mut LayoutEngine,
    scope: kpui_types::ScopeId,
    context: &ProjectionContext<'_>,
    tile: TileGeometry,
    quads: &mut Vec<kpui_scene::QuadInstance>,
    mut capture: Option<&mut ProjectionCapture<'_>>,
) -> Result<(), RuntimeError> {
    let slots = context
        .kernel
        .committed_scope_slots(scope)
        .ok_or(RuntimeError::Reconcile(
            kpui_kernel::ReconcileError::StaleScope,
        ))?;
    let tree = build_scope_tree(context, scope, slots)?;
    let constraints = Constraints::tight(Size::new(tile.logical_width, tile.logical_height))
        .map_err(RuntimeError::Layout)?;
    let layout = engine
        .layout(&tree, constraints, context.scale, context.text_backend)
        .map_err(RuntimeError::Layout)?;
    if let Some(output) = capture.as_deref_mut() {
        populate_projected_slots(context, scope, slots, output)?;
    }
    append_layout_result(
        context,
        scope,
        slots,
        &layout,
        tile,
        quads,
        capture.as_deref_mut(),
    )?;
    if let Some(output) = capture {
        populate_hit_regions(output, context.viewport, context.scale, tile)?;
    }
    Ok(())
}

/// Builds one scope's flat layout tree and paint colors from committed slots.
fn build_scope_tree(
    context: &ProjectionContext<'_>,
    scope: kpui_types::ScopeId,
    slots: &[Slot],
) -> Result<LayoutTree, RuntimeError> {
    let mut nodes = Vec::with_capacity(slots.len().saturating_add(1));
    let roots = scope_root_indices(slots)?;
    nodes.push(
        LayoutNode::new(Size::new(Px(1.0), Px(1.0)))
            .with_children(roots.iter().map(|index| index + 1).collect()),
    );
    for (slot_index, slot) in slots.iter().enumerate() {
        append_layout_node(context, scope, slot_index, slot, &mut nodes)?;
    }
    LayoutTree::new(nodes, 0).map_err(RuntimeError::Layout)
}

/// Resolves one slot's interaction-aware style and appends its layout node.
fn append_layout_node(
    context: &ProjectionContext<'_>,
    scope: kpui_types::ScopeId,
    slot_index: usize,
    slot: &Slot,
    nodes: &mut Vec<LayoutNode>,
) -> Result<(), RuntimeError> {
    let node_id = context
        .kernel
        .committed_scope_node_id(scope, slot_index)
        .ok_or(RuntimeError::InvalidBinding)?;
    let resolved = context
        .styles
        .resolve(
            slot.style,
            context.interaction.state_mask(node_id),
            context.palette,
        )
        .map_err(RuntimeError::Style)?;
    let children = linked_children(
        context
            .kernel
            .committed_scope_slots(scope)
            .ok_or(RuntimeError::InvalidBinding)?,
        slot.first_child,
        1,
    )?;
    let intrinsic = intrinsic_size(context.kernel, scope, slot, resolved.font_size());
    let mut node = LayoutNode::new(intrinsic)
        .with_style(*resolved.layout(), context.styles.revision().get())
        .with_children(children);
    if SlotKind::from_raw(slot.kind) == Some(SlotKind::Text)
        && context.text_backend.is_some()
        && let Some(text) = context.kernel.committed_text(scope, slot)
    {
        node = node.with_text(
            ParagraphRequest::with_default_style(text, resolved.font_size()),
            context
                .kernel
                .committed_scope_revision(scope)
                .map_or(0, |revision| revision.get()),
        );
    }
    nodes.push(node);
    Ok(())
}

/// Appends snapped geometry and optional immutable output records from one layout result.
fn append_layout_result(
    context: &ProjectionContext<'_>,
    scope: kpui_types::ScopeId,
    slots: &[Slot],
    layout: &LayoutResult,
    tile: TileGeometry,
    quads: &mut Vec<kpui_scene::QuadInstance>,
    capture: Option<&mut ProjectionCapture<'_>>,
) -> Result<(), RuntimeError> {
    let mut capture = capture;
    for slot_index in 0..layout.physical_bounds().len().saturating_sub(1) {
        let layout_index = slot_index.saturating_add(1);
        let bounds = *layout
            .physical_bounds()
            .get(layout_index)
            .ok_or(RuntimeError::InvalidBinding)?;
        let node_id = context
            .kernel
            .committed_scope_node_id(scope, slot_index)
            .ok_or(RuntimeError::InvalidBinding)?;
        let slot = slots.get(slot_index).ok_or(RuntimeError::InvalidBinding)?;
        let resolved = context
            .styles
            .resolve(
                slot.style,
                context.interaction.state_mask(node_id),
                context.palette,
            )
            .map_err(RuntimeError::Style)?;
        let snapped = translate_bounds(bounds, tile);
        let style_color = if SlotKind::from_raw(slot.kind) == Some(SlotKind::Text) {
            resolved.foreground()
        } else {
            resolved.background()
        };
        quads.push(project_quad(snapped, style_color));
        if let Some(output) = capture.as_deref_mut() {
            let projected = output
                .slot_scratch
                .get_mut(slot_index)
                .ok_or(RuntimeError::InvalidBinding)?;
            projected.bounds = snapped;
            let layout_box = *layout
                .boxes()
                .get(layout_index)
                .ok_or(RuntimeError::InvalidBinding)?;
            output.layout_boxes.push((node_id, layout_box));
            output.snapped_bounds.push((node_id, snapped));
        }
    }
    Ok(())
}

/// Collects interaction and clipping metadata without retaining style snapshots.
fn populate_projected_slots(
    context: &ProjectionContext<'_>,
    scope: kpui_types::ScopeId,
    slots: &[Slot],
    output: &mut ProjectionCapture<'_>,
) -> Result<(), RuntimeError> {
    let scope_root = context
        .kernel
        .scope(scope)
        .ok_or(RuntimeError::Reconcile(
            kpui_kernel::ReconcileError::StaleScope,
        ))?
        .scope_root();
    output.slot_scratch.clear();
    for (slot_index, slot) in slots.iter().enumerate() {
        let node_id = context
            .kernel
            .committed_scope_node_id(scope, slot_index)
            .ok_or(RuntimeError::InvalidBinding)?;
        let meta = context
            .kernel
            .node(node_id)
            .ok_or(RuntimeError::InvalidBinding)?;
        let parent = meta.parent();
        let parent_index = parent_index(context.kernel, parent, scope_root, slot_index)?;
        let resolved = context
            .styles
            .resolve(
                slot.style,
                context.interaction.state_mask(node_id),
                context.palette,
            )
            .map_err(RuntimeError::Style)?;
        output.slot_scratch.push(ProjectedSlot {
            node_id,
            bounds: Rect::default(),
            parent_index,
            first_child: slot.first_child,
            next_sibling: slot.next_sibling,
            is_visible: resolved.opacity() > 0.0 && slot.flags & SlotFlags::OVERSCAN == 0,
            is_interactive: slot.binding != Slot::NONE_INDEX
                || slot.flags & SlotFlags::FOCUSABLE != 0,
            is_scroll: resolved.layout().display() == DisplayMode::Scroll,
            opacity: resolved.opacity(),
            clipped_bounds: Rect::default(),
            clip_bounds: Rect::default(),
        });
    }
    Ok(())
}

/// Resolves a committed node's parent slot index and rejects malformed preorder links.
fn parent_index(
    kernel: &Kernel,
    parent: NodeId,
    scope_root: NodeId,
    slot_index: usize,
) -> Result<Option<usize>, RuntimeError> {
    if parent == scope_root {
        return Ok(None);
    }
    let parent_meta = kernel.node(parent).ok_or(RuntimeError::InvalidBinding)?;
    let index = usize::from(parent_meta.slot_index());
    if index >= slot_index {
        return Err(RuntimeError::InvalidBinding);
    }
    Ok(Some(index))
}

/// Supplies a compact intrinsic fallback when no shaping backend is installed.
fn intrinsic_size(
    kernel: &Kernel,
    scope: kpui_types::ScopeId,
    slot: &Slot,
    font_size: Px,
) -> Size<Px> {
    if SlotKind::from_raw(slot.kind) == Some(SlotKind::Text) {
        let width = kernel
            .committed_text(scope, slot)
            .map_or(font_size.0, |text| {
                text.chars().count() as f32 * font_size.0 * 0.55
            });
        Size::new(Px(width.max(1.0)), Px(font_size.0.max(1.0) * 1.25))
    } else {
        Size::new(Px(1.0), Px(1.0))
    }
}

/// Projects one snapped device rectangle without fabricating area for empty geometry.
fn project_quad(bounds: Rect<DevicePx>, color: Color) -> kpui_scene::QuadInstance {
    let x = bounds.origin.x.0 as f32;
    let y = bounds.origin.y.0 as f32;
    let width = bounds.size.width.0.max(0) as f32;
    let height = bounds.size.height.0.max(0) as f32;
    kpui_scene::QuadInstance::solid_rect([x, y, width, height], color)
}

/// Adds the scope tile origin to one local snapped rectangle.
fn translate_bounds(bounds: Rect<DevicePx>, tile: TileGeometry) -> Rect<DevicePx> {
    Rect {
        origin: Point::new(
            DevicePx(tile.origin_x.saturating_add(bounds.origin.x.0)),
            DevicePx(tile.origin_y.saturating_add(bounds.origin.y.0)),
        ),
        size: bounds.size,
    }
}

/// Computes visible, clipped hit regions while preserving each slot's declaration identity.
fn populate_hit_regions(
    output: &mut ProjectionCapture<'_>,
    viewport: Size<Px>,
    scale: ScaleFactor,
    tile: TileGeometry,
) -> Result<(), RuntimeError> {
    let viewport_rect = physical_viewport(viewport, scale)?;
    let tile_rect = Rect {
        origin: Point::new(DevicePx(tile.origin_x), DevicePx(tile.origin_y)),
        size: Size::new(DevicePx(tile.width), DevicePx(tile.height)),
    };
    let base_clip = intersect_rect(viewport_rect, tile_rect);
    output.clip_scratch.clear();
    for index in 0..output.slot_scratch.len() {
        let parent = output.slot_scratch[index].parent_index;
        let inherited_clip =
            parent.map_or(base_clip, |parent_index| output.clip_scratch[parent_index]);
        let inherited_visible =
            parent.is_none_or(|parent_index| output.slot_scratch[parent_index].is_visible);
        let mut clip = inherited_clip;
        if let Some(parent_index) =
            parent.filter(|parent_index| output.slot_scratch[*parent_index].is_scroll)
        {
            clip = intersect_rect(clip, output.slot_scratch[parent_index].bounds);
        }
        let slot = &mut output.slot_scratch[index];
        slot.is_visible &= inherited_visible && !is_empty(clip);
        slot.clip_bounds = clip;
        slot.clipped_bounds = intersect_rect(slot.bounds, clip);
        output.clip_scratch.push(clip);
        output.hit_regions.push(super::pipeline::HitRegion {
            node_id: slot.node_id,
            bounds: slot.clipped_bounds,
            is_visible: slot.is_visible && !is_empty(slot.clipped_bounds),
            is_interactive: slot.is_interactive,
        });
    }
    Ok(())
}

/// Snaps the full logical viewport to its shared physical extent.
fn physical_viewport(
    viewport: Size<Px>,
    scale: ScaleFactor,
) -> Result<Rect<DevicePx>, RuntimeError> {
    let width = scale
        .snap_edge(f64::from(viewport.width.0))
        .map_err(|_| RuntimeError::InvalidBinding)?
        .0;
    let height = scale
        .snap_edge(f64::from(viewport.height.0))
        .map_err(|_| RuntimeError::InvalidBinding)?
        .0;
    Ok(Rect {
        origin: Point::new(DevicePx(0), DevicePx(0)),
        size: Size::new(DevicePx(width), DevicePx(height)),
    })
}

/// Intersects two physical rectangles using widened edge arithmetic.
fn intersect_rect(left: Rect<DevicePx>, right: Rect<DevicePx>) -> Rect<DevicePx> {
    let x0 = i64::from(left.origin.x.0).max(i64::from(right.origin.x.0));
    let y0 = i64::from(left.origin.y.0).max(i64::from(right.origin.y.0));
    let x1 = (i64::from(left.origin.x.0) + i64::from(left.size.width.0))
        .min(i64::from(right.origin.x.0) + i64::from(right.size.width.0));
    let y1 = (i64::from(left.origin.y.0) + i64::from(left.size.height.0))
        .min(i64::from(right.origin.y.0) + i64::from(right.size.height.0));
    if x1 <= x0 || y1 <= y0 {
        return Rect {
            origin: Point::new(
                DevicePx(x0.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32),
                DevicePx(y0.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32),
            ),
            size: Size::new(DevicePx(0), DevicePx(0)),
        };
    }
    Rect {
        origin: Point::new(DevicePx(x0 as i32), DevicePx(y0 as i32)),
        size: Size::new(DevicePx((x1 - x0) as i32), DevicePx((y1 - y0) as i32)),
    }
}

/// Reports whether a physical rectangle has no positive area.
fn is_empty(rect: Rect<DevicePx>) -> bool {
    rect.size.width.0 <= 0 || rect.size.height.0 <= 0
}

/// Finds root slots without allocating any persistent parent metadata.
fn scope_root_indices(slots: &[Slot]) -> Result<Vec<usize>, RuntimeError> {
    let mut is_child = vec![false; slots.len()];
    for slot in slots {
        let mut current = slot.first_child;
        while current != Slot::NONE_INDEX {
            let index = usize::try_from(current).map_err(|_| RuntimeError::InvalidBinding)?;
            let child = slots.get(index).ok_or(RuntimeError::InvalidBinding)?;
            let marker = is_child
                .get_mut(index)
                .ok_or(RuntimeError::InvalidBinding)?;
            *marker = true;
            current = child.next_sibling;
        }
    }
    Ok(is_child
        .iter()
        .enumerate()
        .filter_map(|(index, child)| (!child).then_some(index))
        .collect())
}

/// Follows one child/sibling chain and maps local slot indices into flat layout indices.
fn linked_children(
    slots: &[Slot],
    first_child: u32,
    base: usize,
) -> Result<Vec<usize>, RuntimeError> {
    let mut current = first_child;
    let mut result = Vec::new();
    while current != Slot::NONE_INDEX {
        let index = usize::try_from(current).map_err(|_| RuntimeError::InvalidBinding)?;
        let slot = slots.get(index).ok_or(RuntimeError::InvalidBinding)?;
        result.push(base.saturating_add(index));
        current = slot.next_sibling;
    }
    Ok(result)
}
