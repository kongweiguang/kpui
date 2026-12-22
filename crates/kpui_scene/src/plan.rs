// @author kongweiguang

//! Backend-agnostic logical `FramePlan` (owned by `kpui_scene` to eliminate the reverse dependency from `kpui_render`, `P0-02`) and `SceneStore` planning entry point.

use crate::{DamageRect, LayerId, PrimitiveRange, QuadInstance, RenderOp, SurfaceId};
use core::fmt;
use kpui_types::{Color, DevicePx, Rect, Revision, Size};

/// Error returned during scene construction and logical frame planning.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneError {
    /// Target physical viewport width or height is non-positive (`<= 0`).
    InvalidViewport,
    /// Requested surface has not been registered.
    UnknownSurface(SurfaceId),
}

impl fmt::Display for SceneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidViewport => write!(f, "scene viewport dimensions must exceed 0 px"),
            Self::UnknownSurface(id) => write!(f, "unknown scene surface {}", id.raw()),
        }
    }
}

impl core::error::Error for SceneError {}

/// Backend-agnostic logical frame draw plan compiled by `kpui_scene` (private fields; consumed one-way by `kpui_render` and `kpui_renderer_cpu`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FramePlan {
    viewport: Size<DevicePx>,
    clear_color: Color,
    quads: Vec<QuadInstance>,
    clips: Vec<DamageRect>,
    layer_opacities: Vec<(LayerId, f32)>,
    ops: Vec<RenderOp>,
    damage: Vec<DamageRect>,
    revision: Revision,
}

impl FramePlan {
    /// Constructs a frame plan for the target physical viewport size and clear color.
    #[must_use]
    pub const fn new(viewport: Size<DevicePx>, clear_color: Color, revision: Revision) -> Self {
        Self {
            viewport,
            clear_color,
            quads: Vec::new(),
            clips: Vec::new(),
            layer_opacities: Vec::new(),
            ops: Vec::new(),
            damage: Vec::new(),
            revision,
        }
    }

    /// Attaches the 48-byte rounded/solid quad table indexed by `RenderOp::Draw` ranges.
    #[must_use]
    pub fn with_quads(mut self, quads: Vec<QuadInstance>) -> Self {
        self.quads = quads;
        self
    }

    /// Attaches the clip-rect table (index `0` means unclipped; entries start at `ClipId(1..)`).
    #[must_use]
    pub fn with_clips(mut self, clips: Vec<DamageRect>) -> Self {
        self.clips = clips;
        self
    }

    /// Registers the group composite opacity (`0.0..=1.0`) applied when `layer` blends onto its parent target.
    #[must_use]
    pub fn with_layer_opacity(mut self, layer: LayerId, opacity: f32) -> Self {
        let clamped = if opacity.is_finite() {
            opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        if let Some(slot) = self.layer_opacities.iter_mut().find(|(id, _)| *id == layer) {
            slot.1 = clamped;
        } else {
            self.layer_opacities.push((layer, clamped));
        }
        self
    }

    /// Attaches the render operation sequence.
    #[must_use]
    pub fn with_ops(mut self, ops: Vec<RenderOp>) -> Self {
        self.ops = ops;
        self
    }

    /// Attaches the disjoint merged physical damage rectangles.
    #[must_use]
    pub fn with_damage(mut self, damage: Vec<DamageRect>) -> Self {
        self.damage = damage;
        self
    }

    /// Returns the target physical viewport size.
    #[must_use]
    pub const fn viewport(&self) -> Size<DevicePx> {
        self.viewport
    }

    /// Returns the premultiplied clear color.
    #[must_use]
    pub const fn clear_color(&self) -> Color {
        self.clear_color
    }

    /// Returns the slice of quad primitives for this frame.
    #[must_use]
    pub fn quads(&self) -> &[QuadInstance] {
        &self.quads
    }

    /// Looks up the physical-pixel clip rectangle by raw `ClipId` index.
    #[must_use]
    pub fn clip_rect(&self, clip_raw: u32) -> Option<DamageRect> {
        if clip_raw == 0 {
            return None;
        }
        self.clips.get((clip_raw - 1) as usize).copied()
    }

    /// Returns the composite opacity for offscreen group layer `layer` (defaults to `1.0` if unregistered).
    #[must_use]
    pub fn layer_opacity(&self, layer: LayerId) -> f32 {
        self.layer_opacities
            .iter()
            .find(|(id, _)| *id == layer)
            .map_or(1.0, |&(_, op)| op)
    }

    /// Returns the barrier-delimited render operation slice.
    #[must_use]
    pub fn ops(&self) -> &[RenderOp] {
        &self.ops
    }

    /// Returns the disjoint damage rectangle slice.
    #[must_use]
    pub fn damage(&self) -> &[DamageRect] {
        &self.damage
    }

    /// Returns the scene plan revision.
    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.revision
    }
}

/// Retained logical scene store and `FramePlan` planner.
#[derive(Clone, Debug)]
pub struct SceneStore {
    clear_color: Color,
    quads: Vec<QuadInstance>,
    revision: Revision,
}

impl Default for SceneStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SceneStore {
    /// Creates an empty retained scene store defaulting to an opaque black clear color.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            clear_color: Color::BLACK,
            quads: Vec::new(),
            revision: Revision::INITIAL,
        }
    }

    /// Sets the target surface clear color.
    pub fn set_clear_color(&mut self, color: Color) {
        self.clear_color = color;
        self.revision = self.revision.next();
    }

    /// Appends a retained quad primitive in painter declaration order.
    pub fn push_quad(&mut self, quad: QuadInstance) {
        self.quads.push(quad);
        self.revision = self.revision.next();
    }

    /// Builds a barrier-delimited logical `FramePlan` for the given surface and viewport (contains no native platform or GPU pointers).
    pub fn plan(
        &self,
        _surface: SurfaceId,
        viewport: Rect<DevicePx>,
    ) -> Result<FramePlan, SceneError> {
        if viewport.size.width.0 <= 0 || viewport.size.height.0 <= 0 {
            return Err(SceneError::InvalidViewport);
        }
        let mut ops = Vec::new();
        if !self.quads.is_empty() {
            ops.push(RenderOp::Draw(PrimitiveRange {
                start: 0,
                count: self.quads.len() as u32,
            }));
        }
        let full_damage = DamageRect::new(0, 0, viewport.size.width.0, viewport.size.height.0);
        Ok(
            FramePlan::new(viewport.size, self.clear_color, self.revision)
                .with_quads(self.quads.clone())
                .with_ops(ops)
                .with_damage(vec![full_damage]),
        )
    }
}
