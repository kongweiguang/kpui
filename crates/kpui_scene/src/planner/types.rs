// @author kongweiguang

//! Compact public planning records shared by batch, scene, and frame modules.

use super::error::SceneError;
use super::targets::{PresentationTargetId, PrimitiveSpan};
use crate::ops::{PrimitiveKind, RenderOp};
use crate::retained::{
    BlendMode, ClipTable, RetainedGlyph, RetainedQuad, RetainedSprite, TransformTable,
};
use kpui_types::{ClipId, DevicePx, NodeId, Rect, Revision, SurfaceId, TransformId};

/// Executable clip geometry with its local transform and optional parent clip.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipRecord {
    local_bounds: [f32; 4],
    radii: [f32; 4],
    transform: TransformId,
    parent: Option<ClipId>,
}

impl ClipRecord {
    /// Constructs a finite local clip record and canonicalizes signed zero coordinates.
    pub fn new(
        local_bounds: [f32; 4],
        radii: [f32; 4],
        transform: TransformId,
        parent: Option<ClipId>,
    ) -> Result<Self, SceneError> {
        let [x, y, width, height] = local_bounds;
        if ![x, y, width, height, x + width, y + height]
            .iter()
            .all(|value| value.is_finite())
            || width <= 0.0
            || height <= 0.0
            || radii
                .iter()
                .any(|radius| !radius.is_finite() || *radius < 0.0)
            || parent.is_some_and(|id| id == ClipId::NONE)
        {
            return Err(SceneError::InvalidBounds);
        }
        let local_bounds = local_bounds.map(|value| if value == 0.0 { 0.0 } else { value });
        let radii = radii.map(|value| if value == 0.0 { 0.0 } else { value });
        Ok(Self {
            local_bounds,
            radii,
            transform,
            parent,
        })
    }

    /// Returns local physical-pixel bounds as `[x, y, width, height]`.
    #[must_use]
    pub const fn local_bounds(self) -> [f32; 4] {
        self.local_bounds
    }

    /// Returns the per-corner local radii.
    #[must_use]
    pub const fn radii(self) -> [f32; 4] {
        self.radii
    }

    /// Returns the full-width transform identity used by this clip.
    #[must_use]
    pub const fn transform(self) -> TransformId {
        self.transform
    }

    /// Returns the optional parent clip identity.
    #[must_use]
    pub const fn parent(self) -> Option<ClipId> {
        self.parent
    }

    pub(crate) fn from_retained(record: crate::retained::ClipRecord) -> Result<Self, SceneError> {
        Self::new(
            record.bounds,
            record.corner_radii,
            TransformId::IDENTITY,
            None,
        )
    }
}

/// Finite, non-empty axis-aligned bounds used by the spatial dependency planner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Bounds {
    /// Constructs bounds, rejecting non-finite or empty coordinates.
    #[must_use]
    pub fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Option<Self> {
        let bounds = Self { x0, y0, x1, y1 };
        bounds.is_valid().then_some(bounds)
    }

    /// Constructs bounds from `[x, y, width, height]`.
    #[must_use]
    pub fn from_xywh(x: f32, y: f32, width: f32, height: f32) -> Option<Self> {
        Self::new(x, y, x + width, y + height)
    }

    /// Returns whether all coordinates are finite and both extents are positive.
    #[must_use]
    pub fn is_valid(self) -> bool {
        [self.x0, self.y0, self.x1, self.y1]
            .iter()
            .all(|coordinate| coordinate.is_finite())
            && self.x0 < self.x1
            && self.y0 < self.y1
    }

    /// Returns strict positive-area intersection; touching edges do not overlap.
    #[must_use]
    pub fn intersects(self, other: Self) -> bool {
        self.x0 < other.x1 && other.x0 < self.x1 && self.y0 < other.y1 && other.y0 < self.y1
    }

    /// Returns the `f64` product of the finite `f32` extents.
    #[must_use]
    pub fn area(self) -> f64 {
        f64::from(self.x1 - self.x0) * f64::from(self.y1 - self.y0)
    }
}

/// Complete compatibility key for safe spatial batching.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BatchKey {
    pub kind: PrimitiveKind,
    pub render_target: SurfaceId,
    pub atlas_page: u32,
    pub blend_mode: BlendMode,
    pub clip_id: ClipId,
}

/// One primitive in the batch planner's strict source order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BatchPrimitive {
    pub bounds: Bounds,
    pub key: BatchKey,
}

/// One homogeneous batch, with source indices appended in painter declaration order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedBatch {
    pub key: BatchKey,
    pub source_indices: Vec<usize>,
}

/// Spatially reordered batches plus the final batch assignment for each source primitive.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BatchPlan {
    pub batches: Vec<PlannedBatch>,
    pub source_to_batch: Vec<usize>,
}

impl BatchPlan {
    /// Counts emitted typed draw calls.
    #[must_use]
    pub fn draw_call_count(&self) -> usize {
        self.batches.len()
    }
}

/// Logical primitive payload retained by `SceneStore` in painter order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScenePrimitive {
    /// Logical rectangle.
    Quad(RetainedQuad),
    /// Stable logical glyph handle.
    Glyph(RetainedGlyph),
    /// Stable logical sprite handle.
    Sprite(RetainedSprite),
}

/// ClearType marker bit in `RetainedGlyph::flags`.
pub const GLYPH_FLAG_CLEARTYPE: u32 = 1;

/// Primitive record with conservative physical ink bounds for dependency and damage planning.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneItem {
    pub bounds: Bounds,
    pub primitive: ScenePrimitive,
    pub kind: PrimitiveKind,
    pub blend_mode: BlendMode,
    pub owner: Option<NodeId>,
}

impl SceneItem {
    /// Creates a logical quad item using its declared blend mode.
    #[must_use]
    pub fn quad(bounds: Bounds, quad: RetainedQuad) -> Self {
        Self {
            bounds,
            primitive: ScenePrimitive::Quad(quad),
            kind: PrimitiveKind::Quad,
            blend_mode: quad.blend_mode,
            owner: None,
        }
    }

    /// Creates a grayscale or ClearType glyph item from the retained flags.
    #[must_use]
    pub fn glyph(bounds: Bounds, glyph: RetainedGlyph) -> Self {
        let kind = if glyph.flags & GLYPH_FLAG_CLEARTYPE != 0 {
            PrimitiveKind::ClearTypeGlyph
        } else {
            PrimitiveKind::MonoGlyph
        };
        Self {
            bounds,
            primitive: ScenePrimitive::Glyph(glyph),
            kind,
            blend_mode: BlendMode::SrcOver,
            owner: None,
        }
    }

    /// Creates a color sprite item using its declared blend mode.
    #[must_use]
    pub fn sprite(bounds: Bounds, sprite: RetainedSprite) -> Self {
        Self {
            bounds,
            primitive: ScenePrimitive::Sprite(sprite),
            kind: PrimitiveKind::ColorSprite,
            blend_mode: sprite.blend_mode,
            owner: None,
        }
    }

    /// Associates a primitive with its persistent node owner for post-batch target remapping.
    #[must_use]
    pub const fn with_owner(mut self, owner: NodeId) -> Self {
        self.owner = Some(owner);
        self
    }

    /// Returns the persistent node owner, when this item came from a committed UI node.
    #[must_use]
    pub const fn owner(self) -> Option<NodeId> {
        self.owner
    }

    pub(crate) fn transform(self) -> TransformId {
        match self.primitive {
            ScenePrimitive::Quad(quad) => quad.transform,
            ScenePrimitive::Glyph(glyph) => glyph.transform,
            ScenePrimitive::Sprite(sprite) => sprite.transform,
        }
    }

    pub(crate) fn clip(self) -> ClipId {
        match self.primitive {
            ScenePrimitive::Quad(quad) => quad.clip,
            ScenePrimitive::Glyph(glyph) => glyph.clip,
            ScenePrimitive::Sprite(sprite) => sprite.clip,
        }
    }
}

/// Barrier operation placed immediately before one source item index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SceneBarrier {
    pub before_item: usize,
    pub op: RenderOp,
}

/// Borrowed input snapshot for one atomic retained scene commit.
#[derive(Debug)]
pub struct SceneInput<'a> {
    pub(crate) surface: SurfaceId,
    pub(crate) viewport: Rect<DevicePx>,
    pub(crate) items: &'a [SceneItem],
    pub(crate) transforms: &'a TransformTable,
    pub(crate) clips: &'a ClipTable,
    pub(crate) barriers: &'a [SceneBarrier],
    pub(crate) targets: &'a [PresentationTargetId],
    pub(crate) spans: &'a [PrimitiveSpan],
}

impl<'a> SceneInput<'a> {
    /// Constructs a borrowed scene snapshot for the given physical surface and viewport.
    #[must_use]
    pub const fn new(
        surface: SurfaceId,
        viewport: Rect<DevicePx>,
        items: &'a [SceneItem],
        transforms: &'a TransformTable,
        clips: &'a ClipTable,
    ) -> Self {
        Self {
            surface,
            viewport,
            items,
            transforms,
            clips,
            barriers: &[],
            targets: &[],
            spans: &[],
        }
    }

    /// Attaches presentation target identities and the primitive span table they address.
    #[must_use]
    pub const fn with_presentation_targets(
        mut self,
        targets: &'a [PresentationTargetId],
        spans: &'a [PrimitiveSpan],
    ) -> Self {
        self.targets = targets;
        self.spans = spans;
        self
    }

    /// Returns target identities and their referenced span table.
    #[must_use]
    pub const fn presentation_targets(&self) -> &'a [PresentationTargetId] {
        self.targets
    }

    /// Adds hard operations at source positions; positions must be nondecreasing.
    #[must_use]
    pub const fn with_barriers(mut self, barriers: &'a [SceneBarrier]) -> Self {
        self.barriers = barriers;
        self
    }
}

/// Old and new ink bounds for one committed logical change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InkChange {
    pub old_ink: Option<crate::DamageRect>,
    pub new_ink: Option<crate::DamageRect>,
}

/// Commit metadata consumed atomically with a new logical scene snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommitDelta {
    pub ink_changes: Vec<InkChange>,
    pub revision: Option<Revision>,
    pub full_damage: bool,
}

impl CommitDelta {
    /// Creates an empty delta targeting the next store revision.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends old/new ink bounds; `None` represents creation or removal.
    pub fn push_ink_change(
        &mut self,
        old_ink: Option<crate::DamageRect>,
        new_ink: Option<crate::DamageRect>,
    ) {
        self.ink_changes.push(InkChange { old_ink, new_ink });
    }

    /// Sets the committed revision supplied by the upstream commit stage.
    #[must_use]
    pub fn with_revision(mut self, revision: Revision) -> Self {
        self.revision = Some(revision);
        self
    }

    /// Marks the complete surface as damaged for a structural scene rebuild.
    #[must_use]
    pub const fn with_full_damage(mut self) -> Self {
        self.full_damage = true;
        self
    }
}

/// Damage severity after one atomic scene update.
#[repr(u8)]
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DamageKind {
    /// Scene contents and viewport are unchanged.
    #[default]
    NoDamage,
    /// Only recorded old/new ink bounds require redraw.
    Partial,
    /// The viewport or all surface contents require redraw.
    Full,
}

/// Result of committing a scene snapshot and its old/new ink damage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneDelta {
    pub revision: Revision,
    pub damage: Vec<crate::DamageRect>,
    pub retained_item_count: usize,
    pub damage_kind: DamageKind,
}
