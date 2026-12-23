// @author kongweiguang

//! Checked per-scope layout execution and retained frame-plan construction.

use kpui_kernel::SlotKind;
use kpui_layout::{Constraints, LayoutEngine, LayoutNode, LayoutTree};
use kpui_scene::{DamageRect, FramePlan, PrimitiveRange, QuadInstance, RenderOp};
use kpui_style::ThemeTokenId;
use kpui_text::ParagraphRequest;
use kpui_types::{Color, DevicePx, DirtyFlags, Px, Size, StateMask};

use super::{AppRuntime, FrameMetrics, RuntimeError};
use crate::{Application, host::RuntimeHost};

#[derive(Debug, Default)]
pub(super) struct LayoutEngineState {
    engine: LayoutEngine,
}

/// Emits all scopes and completes the checked scheduler path for one regular frame.
pub(super) fn rebuild_frame<A: Application, H: RuntimeHost>(
    runtime: &mut AppRuntime<A, H>,
) -> Result<&FramePlan, RuntimeError> {
    let result = (|| {
        runtime.phases.begin_dispatch()?;
        runtime.phases.advance_to(kpui_kernel::Phase::Emit)?;
        runtime.emit_all_scopes()?;
        runtime.phases.advance_to(kpui_kernel::Phase::Layout)?;
        runtime.recompute_frame_plan()?;
        runtime
            .phases
            .advance_to(kpui_kernel::Phase::PaintAndSemantics)?;
        runtime.host.present(&runtime.frame_plan)?;
        runtime.phases.advance_to(kpui_kernel::Phase::Effects)?;
        runtime.phases.advance_to(kpui_kernel::Phase::Idle)?;
        runtime.frame_index = runtime.frame_index.saturating_add(1);
        runtime.metrics.frame_index = runtime.frame_index;
        Ok(())
    })();
    if result.is_err() {
        runtime.restore_idle_phase();
    }
    result.map(|()| &runtime.frame_plan)
}

impl<A: Application, H: RuntimeHost> AppRuntime<A, H> {
    /// Lays out each committed scope independently and retains one combined painter-ordered frame.
    pub(super) fn recompute_frame_plan(&mut self) -> Result<(), RuntimeError> {
        let viewport = self.host.viewport();
        let scale = self.host.scale_factor();
        let columns = 25_usize;
        let mut quads = Vec::with_capacity(self.kernel.live_slot_count());
        for scope_index in 0..self.scopes.len() {
            let scope = self.scopes[scope_index];
            let tile = tile_geometry(viewport, scale, scope_index, columns)?;
            let first_quad = quads.len();
            let scope_quads = build_scope_quads(self, scope, tile)?;
            quads.extend(scope_quads);
            bind_scope_quads(&mut self.bindings, scope, first_quad, &quads);
        }
        self.frame_plan = make_frame_plan(self, quads, viewport, scale)?;
        self.metrics = FrameMetrics {
            scopes: self.scopes.len(),
            slots: self.kernel.live_slot_count(),
            quads: self.frame_plan.quads().len(),
            presentation_updates: 0,
            last_dirty_flags: DirtyFlags::MEASURE
                | DirtyFlags::PLACE
                | DirtyFlags::PAINT
                | DirtyFlags::DAMAGE,
            frame_index: self.frame_index,
        };
        self.bindings.set_derived_valid(true);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
struct TileGeometry {
    origin_x: i32,
    origin_y: i32,
    width: i32,
    height: i32,
}

/// Creates shared-edge-snapped viewport tiles so each scope lays out in its real display region.
fn tile_geometry(
    viewport: Size<Px>,
    scale: kpui_types::ScaleFactor,
    scope_index: usize,
    columns: usize,
) -> Result<TileGeometry, RuntimeError> {
    let rows = 10_usize;
    let column = scope_index % columns;
    let row = scope_index / columns;
    let left = viewport.width.0 as f64 * column as f64 / columns as f64;
    let right = viewport.width.0 as f64 * (column + 1) as f64 / columns as f64;
    let top = viewport.height.0 as f64 * row as f64 / rows as f64;
    let bottom = viewport.height.0 as f64 * (row + 1) as f64 / rows as f64;
    let x0 = scale
        .snap_edge(left)
        .map_err(|_| RuntimeError::InvalidBinding)?
        .0;
    let x1 = scale
        .snap_edge(right)
        .map_err(|_| RuntimeError::InvalidBinding)?
        .0;
    let y0 = scale
        .snap_edge(top)
        .map_err(|_| RuntimeError::InvalidBinding)?
        .0;
    let y1 = scale
        .snap_edge(bottom)
        .map_err(|_| RuntimeError::InvalidBinding)?
        .0;
    Ok(TileGeometry {
        origin_x: x0,
        origin_y: y0,
        width: x1.saturating_sub(x0),
        height: y1.saturating_sub(y0),
    })
}

/// Builds and lays out one scope with a bounded scratch tree, then projects its snapped boxes.
fn build_scope_quads<A: Application, H: RuntimeHost>(
    runtime: &mut AppRuntime<A, H>,
    scope: kpui_types::ScopeId,
    tile: TileGeometry,
) -> Result<Vec<QuadInstance>, RuntimeError> {
    let slots = runtime
        .kernel
        .committed_scope_slots(scope)
        .ok_or(RuntimeError::Reconcile(
            kpui_kernel::ReconcileError::StaleScope,
        ))?;
    let mut nodes = Vec::with_capacity(slots.len().saturating_add(1));
    nodes.push(LayoutNode::new(Size::new(
        Px(tile.width as f32),
        Px(tile.height as f32),
    )));
    let roots = scope_root_indices(slots)?;
    nodes[0] = nodes[0]
        .clone()
        .with_children(roots.iter().map(|index| index + 1).collect());
    let mut paints = Vec::with_capacity(slots.len());
    for (slot_index, slot) in slots.iter().enumerate() {
        let resolved = runtime
            .styles
            .resolve(slot.style, StateMask::NONE, &runtime.palette)
            .map_err(RuntimeError::Style)?;
        let children = linked_children(slots, slot.first_child, 1)?;
        let intrinsic = intrinsic_size(runtime, scope, slot, resolved.font_size());
        let mut node = LayoutNode::new(intrinsic)
            .with_style(*resolved.layout(), runtime.styles.revision().get())
            .with_children(children);
        if SlotKind::from_raw(slot.kind) == Some(SlotKind::Text)
            && runtime.host.text_backend().is_some()
            && let Some(text) = runtime.kernel.committed_text(scope, slot)
        {
            let request = ParagraphRequest::with_default_style(text, resolved.font_size());
            node = node.with_text(
                request,
                runtime
                    .kernel
                    .committed_scope_revision(scope)
                    .map_or(0, |revision| revision.get()),
            );
        }
        nodes.push(node);
        paints.push(scene_color(
            resolved.background(),
            slot.kind,
            slot_index,
            &runtime.palette,
        ));
    }
    let tree = LayoutTree::new(nodes, 0).map_err(RuntimeError::Layout)?;
    let constraints = Constraints::tight(Size::new(Px(tile.width as f32), Px(tile.height as f32)))
        .map_err(RuntimeError::Layout)?;
    let layout = runtime
        .layout
        .engine
        .layout(
            &tree,
            constraints,
            runtime.host.scale_factor(),
            runtime.host.text_backend(),
        )
        .map_err(RuntimeError::Layout)?;
    project_scope_quads(layout.physical_bounds(), &paints, tile)
}

/// Supplies a compact intrinsic fallback when a headless host has no shaping backend.
fn intrinsic_size<A: Application, H: RuntimeHost>(
    runtime: &AppRuntime<A, H>,
    scope: kpui_types::ScopeId,
    slot: &kpui_kernel::Slot,
    font_size: Px,
) -> Size<Px> {
    if SlotKind::from_raw(slot.kind) == Some(SlotKind::Text) {
        let width = runtime
            .kernel
            .committed_text(scope, slot)
            .map_or(font_size.0, |text| {
                text.chars().count() as f32 * font_size.0 * 0.55
            });
        Size::new(Px(width.max(1.0)), Px(font_size.0.max(1.0) * 1.25))
    } else {
        Size::new(Px(1.0), Px(1.0))
    }
}

/// Converts snapped local boxes into viewport-space quads without allocating per node.
fn project_scope_quads(
    physical_bounds: &[kpui_types::Rect<DevicePx>],
    paints: &[Color],
    tile: TileGeometry,
) -> Result<Vec<QuadInstance>, RuntimeError> {
    let mut quads = Vec::with_capacity(paints.len());
    for (index, bounds) in physical_bounds.iter().copied().enumerate().skip(1) {
        let paint = paints.get(index - 1).copied().unwrap_or(Color::WHITE);
        let x = tile.origin_x.saturating_add(bounds.origin.x.0) as f32;
        let y = tile.origin_y.saturating_add(bounds.origin.y.0) as f32;
        let width = (bounds.size.width.0 as f32).max(1.0);
        let height = (bounds.size.height.0 as f32).max(1.0);
        quads.push(QuadInstance::solid_rect([x, y, width, height], paint));
    }
    if quads.len() != paints.len() {
        return Err(RuntimeError::InvalidBinding);
    }
    Ok(quads)
}

/// Maps one scope's signal edges to the newly appended quads and records immutable base geometry.
fn bind_scope_quads(
    bindings: &mut super::BindingIndex,
    scope: kpui_types::ScopeId,
    first_quad: usize,
    quads: &[QuadInstance],
) {
    for entry in bindings.entries_mut_for_scope(scope) {
        entry.quad_index = first_quad.saturating_add(entry.binding.target_slot as usize);
        if let Some(quad) = quads.get(entry.quad_index) {
            entry.base_bounds = quad.bounds;
        }
    }
}

/// Finds all nodes not linked as children, preserving multiple scope roots.
fn scope_root_indices(slots: &[kpui_kernel::Slot]) -> Result<Vec<usize>, RuntimeError> {
    let mut is_child = vec![false; slots.len()];
    for slot in slots {
        let mut current = slot.first_child;
        while current != kpui_kernel::Slot::NONE_INDEX {
            let index = usize::try_from(current).map_err(|_| RuntimeError::InvalidBinding)?;
            let child = slots.get(index).ok_or(RuntimeError::InvalidBinding)?;
            let Some(marker) = is_child.get_mut(index) else {
                return Err(RuntimeError::InvalidBinding);
            };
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
    slots: &[kpui_kernel::Slot],
    first_child: u32,
    base: usize,
) -> Result<Vec<usize>, RuntimeError> {
    let mut current = first_child;
    let mut result = Vec::new();
    while current != kpui_kernel::Slot::NONE_INDEX {
        let index = usize::try_from(current).map_err(|_| RuntimeError::InvalidBinding)?;
        let slot = slots.get(index).ok_or(RuntimeError::InvalidBinding)?;
        result.push(base.saturating_add(index));
        current = slot.next_sibling;
    }
    Ok(result)
}

/// Assembles the immutable frame snapshot from the physical host viewport.
fn make_frame_plan<A: Application, H: RuntimeHost>(
    runtime: &AppRuntime<A, H>,
    quads: Vec<QuadInstance>,
    viewport: Size<Px>,
    scale: kpui_types::ScaleFactor,
) -> Result<FramePlan, RuntimeError> {
    let width = scale
        .snap_edge(viewport.width.0 as f64)
        .map_err(|_| RuntimeError::InvalidBinding)?
        .0;
    let height = scale
        .snap_edge(viewport.height.0 as f64)
        .map_err(|_| RuntimeError::InvalidBinding)?
        .0;
    let mut ops = Vec::with_capacity(1);
    if !quads.is_empty() {
        let count = u32::try_from(quads.len()).map_err(|_| RuntimeError::InvalidBinding)?;
        ops.push(RenderOp::Draw(PrimitiveRange { start: 0, count }));
    }
    let damage = vec![DamageRect::new(0, 0, width, height)];
    let clear_color = runtime
        .palette
        .get(ThemeTokenId::BACKGROUND)
        .unwrap_or(Color::BLACK);
    Ok(FramePlan::new(
        Size::new(DevicePx(width), DevicePx(height)),
        clear_color,
        runtime.frame_plan.revision().next(),
    )
    .with_quads(quads)
    .with_ops(ops)
    .with_damage(damage))
}

/// Chooses an explicit style color first, then semantic defaults for transparent styles.
fn scene_color(
    style_color: Color,
    raw_kind: u16,
    index: usize,
    palette: &kpui_style::Palette,
) -> Color {
    if style_color != Color::TRANSPARENT {
        return style_color;
    }
    let token = match SlotKind::from_raw(raw_kind) {
        Some(SlotKind::Text) => ThemeTokenId::FOREGROUND,
        Some(SlotKind::Component) => ThemeTokenId::ACCENT,
        _ if index.is_multiple_of(5) => ThemeTokenId::PRIMARY,
        _ => ThemeTokenId::SURFACE,
    };
    palette.get(token).unwrap_or(Color::WHITE)
}

/// Builds one half-open integer rectangle around two physical quad bounds.
pub(super) fn bounds_damage(old: [f32; 4], new: [f32; 4]) -> DamageRect {
    let left = old[0].min(new[0]).floor() as i32;
    let top = old[1].min(new[1]).floor() as i32;
    let right = (old[0] + old[2]).max(new[0] + new[2]).ceil() as i32;
    let bottom = (old[1] + old[3]).max(new[1] + new[3]).ceil() as i32;
    DamageRect::new(left, top, right.max(left), bottom.max(top))
}

/// Converts one normalized animation scalar into a deterministic visible theme accent.
pub(super) fn animated_color(value: f32) -> Color {
    let phase = value.rem_euclid(1.0);
    let channel = (phase * 255.0).round() as u8;
    Color::from_rgba8_unpremultiplied(72, channel, 224_u8.saturating_sub(channel / 2), 255)
}
