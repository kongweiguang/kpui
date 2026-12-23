// @author kongweiguang

//! Public committed-frame projection inputs, outputs, and isolated pipeline ownership.

mod project;
mod scene;

use kpui_kernel::Kernel;
use kpui_layout::LayoutBox;
use kpui_scene::{FramePlan, SceneBarrier, SceneItem, SceneStore};
use kpui_style::{Palette, StyleTable};
use kpui_text::TextBackend;
use kpui_types::{
    DevicePx, ImeTargetSnapshot, NodeId, Point, Px, Rect, ScaleFactor, ScopeId, SignalId, Size,
    StateMask,
};

use super::RuntimeError;
use super::presentation::BindingEntry;
use super::projection::ProjectedSlot;

/// Explicit interaction state used while resolving committed style variants.
#[non_exhaustive]
#[derive(Clone, Debug, Default)]
pub struct InteractionProjection {
    focused: Option<NodeId>,
    hovered: Option<NodeId>,
    active: Option<NodeId>,
    captured: Option<NodeId>,
    ime_session_id: Option<u64>,
    ime_caret_offset: Option<Point<Px>>,
}

impl InteractionProjection {
    /// Replaces the focused node used by style and IME projection.
    #[must_use]
    pub const fn with_focused(mut self, focused: Option<NodeId>) -> Self {
        self.focused = focused;
        self
    }

    /// Replaces the hovered node used by style resolution.
    #[must_use]
    pub const fn with_hovered(mut self, hovered: Option<NodeId>) -> Self {
        self.hovered = hovered;
        self
    }

    /// Replaces the active node used by style resolution.
    #[must_use]
    pub const fn with_active(mut self, active: Option<NodeId>) -> Self {
        self.active = active;
        self
    }

    /// Replaces the captured node used by active-state style resolution.
    #[must_use]
    pub const fn with_captured(mut self, captured: Option<NodeId>) -> Self {
        self.captured = captured;
        self
    }

    /// Replaces the active input method session identifier.
    #[must_use]
    pub const fn with_ime_session_id(mut self, session_id: Option<u64>) -> Self {
        self.ime_session_id = session_id;
        self
    }

    /// Replaces the focused-node-local input method caret offset.
    #[must_use]
    pub const fn with_ime_caret_offset(mut self, offset: Option<Point<Px>>) -> Self {
        self.ime_caret_offset = offset;
        self
    }

    /// Returns the focused node identity.
    #[must_use]
    pub const fn focused(&self) -> Option<NodeId> {
        self.focused
    }

    /// Returns the hovered node identity.
    #[must_use]
    pub const fn hovered(&self) -> Option<NodeId> {
        self.hovered
    }

    /// Returns the active node identity.
    #[must_use]
    pub const fn active(&self) -> Option<NodeId> {
        self.active
    }

    /// Returns the captured node identity.
    #[must_use]
    pub const fn captured(&self) -> Option<NodeId> {
        self.captured
    }

    /// Returns the active input method session identifier.
    #[must_use]
    pub const fn ime_session_id(&self) -> Option<u64> {
        self.ime_session_id
    }

    /// Returns the focused-node-local input method caret offset.
    #[must_use]
    pub const fn ime_caret_offset(&self) -> Option<Point<Px>> {
        self.ime_caret_offset
    }

    /// Resolves the interaction pseudo-class mask for one exact persistent node identity.
    pub(super) fn state_mask(&self, node: NodeId) -> StateMask {
        StateMask::NONE
            .with(StateMask::FOCUS_VISIBLE, self.focused == Some(node))
            .with(StateMask::HOVER, self.hovered == Some(node))
            .with(
                StateMask::ACTIVE,
                self.active == Some(node) || self.captured == Some(node),
            )
    }
}

impl PartialEq for InteractionProjection {
    fn eq(&self, other: &Self) -> bool {
        self.focused == other.focused
            && self.hovered == other.hovered
            && self.active == other.active
            && self.captured == other.captured
            && self.ime_session_id == other.ime_session_id
            && point_bits(self.ime_caret_offset) == point_bits(other.ime_caret_offset)
    }
}

impl Eq for InteractionProjection {}

/// Compares optional floating-point points by their exact payload bits.
fn point_bits(point: Option<Point<Px>>) -> Option<(u32, u32)> {
    point.map(|value| (value.x.0.to_bits(), value.y.0.to_bits()))
}

/// Borrowed authoritative state for one independent derived frame projection.
#[non_exhaustive]
#[derive(Debug)]
pub struct CommittedFrameInput<'a> {
    kernel: &'a Kernel,
    scopes: &'a [ScopeId],
    styles: &'a StyleTable,
    palette: &'a Palette,
    viewport: Size<Px>,
    scale_factor: ScaleFactor,
    text_backend: Option<&'a dyn TextBackend>,
    signals: &'a [(SignalId, f32)],
    interaction: InteractionProjection,
    tile_columns: usize,
}

impl<'a> CommittedFrameInput<'a> {
    /// Creates a committed input using the default 25-column scope tile grid.
    #[must_use]
    pub fn new(
        kernel: &'a Kernel,
        scopes: &'a [ScopeId],
        styles: &'a StyleTable,
        palette: &'a Palette,
        viewport: Size<Px>,
        scale_factor: ScaleFactor,
    ) -> Self {
        Self {
            kernel,
            scopes,
            styles,
            palette,
            viewport,
            scale_factor,
            text_backend: None,
            signals: &[],
            interaction: InteractionProjection::default(),
            tile_columns: 25,
        }
    }

    /// Supplies the shaping backend used for committed text slots.
    #[must_use]
    pub const fn with_text_backend(mut self, text_backend: Option<&'a dyn TextBackend>) -> Self {
        self.text_backend = text_backend;
        self
    }

    /// Supplies the current live values for registered presentation signals.
    #[must_use]
    pub const fn with_signals(mut self, signals: &'a [(SignalId, f32)]) -> Self {
        self.signals = signals;
        self
    }

    /// Supplies focused, hovered, active, captured, and IME projection state.
    #[must_use]
    pub fn with_interaction(mut self, interaction: InteractionProjection) -> Self {
        self.interaction = interaction;
        self
    }

    /// Sets the number of scope columns in the fixed ten-row projection grid.
    #[must_use]
    pub const fn with_tile_columns(mut self, columns: usize) -> Self {
        self.tile_columns = columns;
        self
    }

    /// Returns the borrowed kernel snapshot.
    #[must_use]
    pub const fn kernel(&self) -> &'a Kernel {
        self.kernel
    }

    /// Returns the scopes projected in painter order.
    #[must_use]
    pub const fn scopes(&self) -> &'a [ScopeId] {
        self.scopes
    }

    /// Returns the shared style table.
    #[must_use]
    pub const fn styles(&self) -> &'a StyleTable {
        self.styles
    }

    /// Returns the active palette snapshot.
    #[must_use]
    pub const fn palette(&self) -> &'a Palette {
        self.palette
    }

    /// Returns the logical viewport.
    #[must_use]
    pub const fn viewport(&self) -> Size<Px> {
        self.viewport
    }

    /// Returns the shared edge scale factor.
    #[must_use]
    pub const fn scale_factor(&self) -> ScaleFactor {
        self.scale_factor
    }

    /// Returns the optional text shaping backend.
    #[must_use]
    pub const fn text_backend(&self) -> Option<&'a dyn TextBackend> {
        self.text_backend
    }

    /// Returns current signal values in caller-provided order.
    #[must_use]
    pub const fn signals(&self) -> &'a [(SignalId, f32)] {
        self.signals
    }

    /// Returns the projected interaction state.
    #[must_use]
    pub const fn interaction(&self) -> &InteractionProjection {
        &self.interaction
    }

    /// Returns the requested scope tile column count.
    #[must_use]
    pub const fn tile_columns(&self) -> usize {
        self.tile_columns
    }
}

/// Owned immutable geometry, interaction, and render plans from one committed input.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct DerivedFrameSnapshot {
    layout_boxes: Vec<(NodeId, LayoutBox)>,
    snapped_bounds: Vec<(NodeId, Rect<DevicePx>)>,
    hit_regions: Vec<HitRegion>,
    ime_target: Option<ImeTargetSnapshot>,
    painter_plan: FramePlan,
    frame_plan: FramePlan,
    scale_factor: ScaleFactor,
}

impl DerivedFrameSnapshot {
    /// Returns logical layout boxes paired with their exact persistent node identities.
    #[must_use]
    pub fn layout_boxes(&self) -> &[(NodeId, LayoutBox)] {
        &self.layout_boxes
    }

    /// Returns shared-edge-snapped physical bounds paired with exact node identities.
    #[must_use]
    pub fn snapped_bounds(&self) -> &[(NodeId, Rect<DevicePx>)] {
        &self.snapped_bounds
    }

    /// Returns the topmost visible interactive node containing a logical viewport point.
    #[must_use]
    pub fn hit_test(&self, point: Point<Px>) -> Option<NodeId> {
        let x = f64::from(point.x.0) * self.scale_factor.value();
        let y = f64::from(point.y.0) * self.scale_factor.value();
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        self.hit_regions.iter().rev().find_map(|region| {
            let x0 = f64::from(region.bounds.origin.x.0);
            let y0 = f64::from(region.bounds.origin.y.0);
            let x1 = x0 + f64::from(region.bounds.size.width.0);
            let y1 = y0 + f64::from(region.bounds.size.height.0);
            (region.is_visible && region.is_interactive && x >= x0 && y >= y0 && x < x1 && y < y1)
                .then_some(region.node_id)
        })
    }

    /// Returns the projected input method target for the focused node, when a session exists.
    #[must_use]
    pub const fn ime_target(&self) -> Option<&ImeTargetSnapshot> {
        self.ime_target.as_ref()
    }

    /// Returns strict declaration-order drawing operations.
    #[must_use]
    pub const fn painter_plan(&self) -> &FramePlan {
        &self.painter_plan
    }

    /// Returns the scene-planned frame with safe batching and operation barriers.
    #[must_use]
    pub const fn frame_plan(&self) -> &FramePlan {
        &self.frame_plan
    }
}

/// Owned per-instance layout and retained-scene scratch for committed projection.
#[derive(Debug, Default)]
pub struct FramePipeline {
    layout: kpui_layout::LayoutEngine,
    scene: SceneStore,
    transforms: kpui_scene::TransformTable,
    clips: kpui_scene::ClipTable,
    scene_items: Vec<SceneItem>,
    barriers: Vec<SceneBarrier>,
    binding_scratch: Vec<BindingEntry>,
    slot_scratch: Vec<ProjectedSlot>,
    projected_slots: Vec<ProjectedSlot>,
    scope_ranges: Vec<ScopeProjectionRange>,
    clip_scratch: Vec<Rect<DevicePx>>,
    painter_ops: Vec<kpui_scene::RenderOp>,
    layer_opacities: Vec<(kpui_scene::LayerId, f32)>,
}

#[derive(Clone, Copy, Debug)]
struct ScopeProjectionRange {
    scope: ScopeId,
    scope_index: usize,
    first_quad: usize,
    slot_start: usize,
    slot_count: usize,
}

/// One projected hit target; clipped geometry is kept independent from painter batches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct HitRegion {
    pub(super) node_id: NodeId,
    pub(super) bounds: Rect<DevicePx>,
    pub(super) is_visible: bool,
    pub(super) is_interactive: bool,
}

impl FramePipeline {
    /// Projects committed scopes through shared layout, state resolution, signals, and scene planning.
    pub fn project_snapshot(
        &mut self,
        input: &CommittedFrameInput<'_>,
    ) -> Result<DerivedFrameSnapshot, RuntimeError> {
        project::project_snapshot(self, input)
    }
}
