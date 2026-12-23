// @author kongweiguang

//! Immutable logical frame snapshot and compatibility builders/getters.

use crate::damage::DamageRect;
use crate::gpu_abi::{DrawSegment, GlyphInstance, QuadInstance, SpriteInstance};
use crate::ops::{DrawStream, LayerId, RenderOp};
use crate::planner::targets::{PresentationTargetId, PrimitiveSpan};
use crate::planner::types::ClipRecord as ExecutableClipRecord;
use crate::retained::{RetainedGlyph, RetainedSprite, TransformRecord};
use kpui_types::{ClipId, Color, DevicePx, Revision, Size, TransformId};

/// Backend-agnostic frame snapshot consumed one-way by render backends.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FramePlan {
    viewport: Size<DevicePx>,
    clear_color: Color,
    quads: Vec<QuadInstance>,
    glyph_instances: Vec<GlyphInstance>,
    sprite_instances: Vec<SpriteInstance>,
    retained_glyphs: Vec<RetainedGlyph>,
    retained_sprites: Vec<RetainedSprite>,
    clips: Vec<DamageRect>,
    transform_records: Vec<TransformRecord>,
    executable_clips: Vec<ExecutableClipRecord>,
    layer_opacities: Vec<(LayerId, f32)>,
    ops: Vec<RenderOp>,
    draw_streams: Vec<DrawStream>,
    segments: Vec<DrawSegment>,
    damage: Vec<DamageRect>,
    presentation_targets: Vec<PresentationTargetId>,
    primitive_spans: Vec<PrimitiveSpan>,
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
            glyph_instances: Vec::new(),
            sprite_instances: Vec::new(),
            retained_glyphs: Vec::new(),
            retained_sprites: Vec::new(),
            clips: Vec::new(),
            transform_records: Vec::new(),
            executable_clips: Vec::new(),
            layer_opacities: Vec::new(),
            ops: Vec::new(),
            draw_streams: Vec::new(),
            segments: Vec::new(),
            damage: Vec::new(),
            presentation_targets: Vec::new(),
            primitive_spans: Vec::new(),
            revision,
        }
    }

    /// Attaches the 48-byte quad table indexed by legacy `RenderOp::Draw` ranges.
    #[must_use]
    pub fn with_quads(mut self, quads: Vec<QuadInstance>) -> Self {
        self.quads = quads;
        self
    }

    /// Attaches frame-prepared glyph upload instances.
    #[must_use]
    pub fn with_glyph_instances(mut self, glyphs: Vec<GlyphInstance>) -> Self {
        self.glyph_instances = glyphs;
        self
    }

    /// Attaches frame-prepared color sprite upload instances.
    #[must_use]
    pub fn with_sprite_instances(mut self, sprites: Vec<SpriteInstance>) -> Self {
        self.sprite_instances = sprites;
        self
    }

    /// Attaches logical glyph records awaiting atlas resolution by the render backend.
    #[must_use]
    pub fn with_retained_glyphs(mut self, glyphs: Vec<RetainedGlyph>) -> Self {
        self.retained_glyphs = glyphs;
        self
    }

    /// Attaches logical sprite records awaiting frame-local resource resolution.
    #[must_use]
    pub fn with_retained_sprites(mut self, sprites: Vec<RetainedSprite>) -> Self {
        self.retained_sprites = sprites;
        self
    }

    /// Attaches the physical-pixel clip table; index zero remains the no-clip sentinel.
    #[must_use]
    pub fn with_clips(mut self, clips: Vec<DamageRect>) -> Self {
        self.clips = clips;
        self
    }

    /// Attaches executable transforms in full-width `TransformId` order, with identity at zero.
    #[must_use]
    pub fn with_transform_records(mut self, records: Vec<TransformRecord>) -> Self {
        self.transform_records = records;
        self
    }

    /// Attaches executable clips in full-width `ClipId` order, with ID one at index zero.
    #[must_use]
    pub fn with_executable_clips(mut self, records: Vec<ExecutableClipRecord>) -> Self {
        self.executable_clips = records;
        self
    }

    /// Registers composite opacity for one isolated group layer.
    #[must_use]
    pub fn with_layer_opacity(mut self, layer: LayerId, opacity: f32) -> Self {
        let value = if opacity.is_finite() {
            opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        if let Some(slot) = self.layer_opacities.iter_mut().find(|(id, _)| *id == layer) {
            slot.1 = value;
        } else {
            self.layer_opacities.push((layer, value));
        }
        self
    }

    /// Attaches the render operation sequence.
    #[must_use]
    pub fn with_ops(mut self, ops: Vec<RenderOp>) -> Self {
        self.ops = ops;
        self
    }

    /// Attaches typed streams and their checked frame-local remapping tables.
    #[must_use]
    pub fn with_draw_streams(
        mut self,
        streams: Vec<DrawStream>,
        segments: Vec<DrawSegment>,
    ) -> Self {
        self.draw_streams = streams;
        self.segments = segments;
        self
    }

    /// Attaches disjoint physical damage rectangles.
    #[must_use]
    pub fn with_damage(mut self, damage: Vec<DamageRect>) -> Self {
        self.damage = damage;
        self
    }

    /// Attaches stable node targets and their final typed stream spans.
    #[must_use]
    pub fn with_presentation_targets(
        mut self,
        targets: Vec<PresentationTargetId>,
        spans: Vec<PrimitiveSpan>,
    ) -> Self {
        self.presentation_targets = targets;
        self.primitive_spans = spans;
        self
    }

    /// Replaces one quad without reallocating or changing the stable table layout.
    pub fn update_quad_in_place(&mut self, index: usize, quad: QuadInstance) -> bool {
        let Some(current) = self.quads.get_mut(index) else {
            return false;
        };
        *current = quad;
        true
    }

    /// Returns mutable access to the existing quad table for warmed frame updates.
    pub fn quads_mut(&mut self) -> &mut [QuadInstance] {
        &mut self.quads
    }

    /// Replaces damage with one valid rectangle while reusing the warmed vector capacity.
    pub fn set_damage_in_place(&mut self, rect: DamageRect) {
        self.damage.clear();
        if !rect.is_empty() {
            self.damage.push(rect);
        }
    }

    /// Advances the scene revision without replacing the frame plan or its backing buffers.
    pub fn advance_revision_in_place(&mut self) {
        self.revision = self.revision.next();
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

    /// Returns the quad table used by legacy `RenderOp::Draw` ranges.
    #[must_use]
    pub fn quads(&self) -> &[QuadInstance] {
        &self.quads
    }

    /// Returns frame-prepared glyph instances.
    #[must_use]
    pub fn glyph_instances(&self) -> &[GlyphInstance] {
        &self.glyph_instances
    }

    /// Returns frame-prepared sprite instances.
    #[must_use]
    pub fn sprite_instances(&self) -> &[SpriteInstance] {
        &self.sprite_instances
    }

    /// Returns logical retained glyph records in their typed stream.
    #[must_use]
    pub fn retained_glyphs(&self) -> &[RetainedGlyph] {
        &self.retained_glyphs
    }

    /// Returns logical retained sprite records in their typed stream.
    #[must_use]
    pub fn retained_sprites(&self) -> &[RetainedSprite] {
        &self.retained_sprites
    }

    /// Looks up a physical-pixel clip rectangle by raw `ClipId` index.
    #[must_use]
    pub fn clip_rect(&self, clip_raw: u32) -> Option<DamageRect> {
        (clip_raw != 0)
            .then(|| self.clips.get((clip_raw - 1) as usize).copied())
            .flatten()
    }

    /// Looks up an executable transform, preserving identity for legacy plans without a table.
    #[must_use]
    pub fn transform_record(&self, id: TransformId) -> Option<TransformRecord> {
        if id == TransformId::IDENTITY && self.transform_records.is_empty() {
            return Some(TransformRecord::default());
        }
        self.transform_records.get(id.0 as usize).copied()
    }

    /// Looks up an executable clip by its full-width nonzero `ClipId`.
    #[must_use]
    pub fn executable_clip(&self, id: ClipId) -> Option<ExecutableClipRecord> {
        id.0.checked_sub(1)
            .and_then(|index| self.executable_clips.get(index as usize))
            .copied()
    }

    /// Returns executable transforms in full-width ID order.
    #[must_use]
    pub fn transform_records(&self) -> &[TransformRecord] {
        &self.transform_records
    }

    /// Returns executable clips in full-width ID order, starting at ID one.
    #[must_use]
    pub fn executable_clips(&self) -> &[ExecutableClipRecord] {
        &self.executable_clips
    }

    /// Returns the composite opacity for a layer, defaulting to one.
    #[must_use]
    pub fn layer_opacity(&self, layer: LayerId) -> f32 {
        self.layer_opacities
            .iter()
            .find(|(id, _)| *id == layer)
            .map_or(1.0, |&(_, value)| value)
    }

    /// Returns the legacy operation sequence; every `Draw` range indexes `quads()`.
    #[must_use]
    pub fn ops(&self) -> &[RenderOp] {
        &self.ops
    }

    /// Returns typed draw metadata for quad, glyph, and sprite logical streams.
    #[must_use]
    pub fn draw_streams(&self) -> &[DrawStream] {
        &self.draw_streams
    }

    /// Returns frame-local ID tables in draw segment order.
    #[must_use]
    pub fn draw_segments(&self) -> &[DrawSegment] {
        &self.segments
    }

    /// Returns presentation targets for the current frame scene generation.
    #[must_use]
    pub fn presentation_targets(&self) -> &[PresentationTargetId] {
        &self.presentation_targets
    }

    /// Returns final typed stream spans referenced by presentation targets.
    #[must_use]
    pub fn primitive_spans(&self) -> &[PrimitiveSpan] {
        &self.primitive_spans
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
