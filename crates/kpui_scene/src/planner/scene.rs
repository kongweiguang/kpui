// @author kongweiguang

//! Atomic retained-scene updates and compatibility planning entry points.

use super::error::SceneError;
use super::frame_plan::FramePlan;
use super::stream_assembly::{assemble_streams, clip_rects};
use super::targets::{PresentationTargetId, PrimitiveSpan};
use super::types::ClipRecord as ExecutableClipRecord;
use super::types::{CommitDelta, DamageKind, SceneDelta, SceneInput, SceneItem};
use super::validation::validate_input;
use crate::damage::{DamageRect, add_damage_rect, compute_damage_rects};
use crate::gpu_abi::QuadInstance;
use crate::retained::{ClipTable, TransformTable};
use kpui_types::{Color, DevicePx, Rect, Revision, Size, SurfaceId};

/// Retained logical scene store and compatibility `FramePlan` entry point.
#[derive(Clone, Debug)]
pub struct SceneStore {
    clear_color: Color,
    quads: Vec<QuadInstance>,
    items: Vec<SceneItem>,
    transforms: TransformTable,
    clips: ClipTable,
    barriers: Vec<super::types::SceneBarrier>,
    surface: Option<SurfaceId>,
    revision: Revision,
    damage: Vec<DamageRect>,
    damage_kind: DamageKind,
    presentation_targets: Vec<PresentationTargetId>,
    primitive_spans: Vec<PrimitiveSpan>,
    committed_viewport: Option<Size<DevicePx>>,
}

impl Default for SceneStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SceneStore {
    /// Creates an empty store with an opaque black clear color.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            clear_color: Color::BLACK,
            quads: Vec::new(),
            items: Vec::new(),
            transforms: TransformTable::new(),
            clips: ClipTable::new(),
            barriers: Vec::new(),
            surface: None,
            revision: Revision::INITIAL,
            damage: Vec::new(),
            damage_kind: DamageKind::Full,
            presentation_targets: Vec::new(),
            primitive_spans: Vec::new(),
            committed_viewport: None,
        }
    }

    /// Sets the target surface clear color.
    pub fn set_clear_color(&mut self, color: Color) {
        self.clear_color = color;
        self.damage_kind = DamageKind::Full;
        self.revision = self.revision.next();
    }

    /// Appends a compatibility quad in painter declaration order.
    pub fn push_quad(&mut self, quad: QuadInstance) {
        self.quads.push(quad);
        self.damage_kind = DamageKind::Full;
        self.revision = self.revision.next();
    }

    /// Atomically replaces retained records and accumulates expanded old/new ink damage.
    pub fn update(
        &mut self,
        input: &SceneInput<'_>,
        changes: &CommitDelta,
    ) -> Result<SceneDelta, SceneError> {
        validate_input(input)?;
        let width = input.viewport.size.width.0;
        let height = input.viewport.size.height.0;
        let viewport_changed = self
            .committed_viewport
            .is_some_and(|size| size != input.viewport.size);
        let mut damage = Vec::new();
        if changes.full_damage || viewport_changed || self.committed_viewport.is_none() {
            damage.push(DamageRect::new(0, 0, width, height));
        } else {
            for change in &changes.ink_changes {
                let old = change.old_ink.into_iter().collect::<Vec<_>>();
                let new = change.new_ink.into_iter().collect::<Vec<_>>();
                for rect in compute_damage_rects(&old, &new, 1, width, height) {
                    add_damage_rect(&mut damage, rect);
                }
            }
        }
        let revision = changes.revision.unwrap_or_else(|| self.revision.next());
        let damage_kind =
            if changes.full_damage || viewport_changed || self.committed_viewport.is_none() {
                DamageKind::Full
            } else if damage.is_empty() {
                DamageKind::NoDamage
            } else if damage.len() == 1 && damage[0] == DamageRect::new(0, 0, width, height) {
                DamageKind::Full
            } else {
                DamageKind::Partial
            };
        self.items = input.items.to_vec();
        self.transforms = input.transforms.clone();
        self.clips = input.clips.clone();
        self.barriers = input.barriers.to_vec();
        self.presentation_targets = input.targets.to_vec();
        self.primitive_spans = input.spans.to_vec();
        self.surface = Some(input.surface);
        self.committed_viewport = Some(input.viewport.size);
        self.revision = revision;
        self.damage = damage.clone();
        self.damage_kind = damage_kind;
        Ok(SceneDelta {
            revision,
            damage,
            retained_item_count: self.items.len(),
            damage_kind,
        })
    }

    /// Returns the target records owned by the current scene generation.
    #[must_use]
    pub fn presentation_targets(&self) -> &[PresentationTargetId] {
        &self.presentation_targets
    }

    /// Returns the primitive span table referenced by presentation targets.
    #[must_use]
    pub fn primitive_spans(&self) -> &[PrimitiveSpan] {
        &self.primitive_spans
    }

    /// Resolves a node target only when its scope and scene generation are current.
    #[must_use]
    pub fn presentation_target(&self, owner: kpui_types::NodeId) -> Option<PresentationTargetId> {
        self.presentation_targets.iter().copied().find(|target| {
            target.owner() == owner && target.scene_generation() == self.revision.get()
        })
    }

    /// Returns the damage classification from the most recent atomic scene update.
    #[must_use]
    pub const fn damage_kind(&self) -> DamageKind {
        self.damage_kind
    }

    /// Builds a frame plan while preserving legacy quad range indexing.
    pub fn plan(
        &self,
        surface: SurfaceId,
        viewport: Rect<DevicePx>,
    ) -> Result<FramePlan, SceneError> {
        if viewport.size.width.0 <= 0 || viewport.size.height.0 <= 0 {
            return Err(SceneError::InvalidViewport);
        }
        if let Some(expected) = self.surface
            && expected != surface
        {
            return Err(SceneError::UnknownSurface(surface));
        }
        let streams = assemble_streams(
            &self.quads,
            &self.items,
            surface,
            &self.transforms,
            &self.clips,
            &self.barriers,
        )?;
        let mapped_spans = self
            .primitive_spans
            .iter()
            .map(|span| {
                if span.count() != 1 {
                    return Err(SceneError::InvalidHitIndex);
                }
                let source =
                    usize::try_from(span.first()).map_err(|_| SceneError::InvalidHitIndex)?;
                let mapped = streams
                    .source_spans
                    .get(source)
                    .and_then(|entry| *entry)
                    .ok_or(SceneError::InvalidHitIndex)?;
                Ok(PrimitiveSpan::new(
                    mapped.first(),
                    mapped.count(),
                    mapped.segment(),
                    mapped.kind(),
                    span.role(),
                ))
            })
            .collect::<Result<Vec<_>, SceneError>>()?;
        let transform_records = self.transforms.records()?;
        let executable_clips = self
            .clips
            .records()
            .iter()
            .copied()
            .map(ExecutableClipRecord::from_retained)
            .collect::<Result<Vec<_>, _>>()?;
        let full_damage = DamageRect::new(0, 0, viewport.size.width.0, viewport.size.height.0);
        let damage = if self.committed_viewport.is_none()
            || self
                .committed_viewport
                .is_some_and(|size| size != viewport.size)
            || self.damage_kind == DamageKind::Full
        {
            vec![full_damage]
        } else if self.damage_kind == DamageKind::NoDamage {
            Vec::new()
        } else {
            self.damage
                .iter()
                .map(|rect| rect.clip_to_viewport(viewport.size.width.0, viewport.size.height.0))
                .filter(|rect| !rect.is_empty())
                .collect()
        };
        Ok(
            FramePlan::new(viewport.size, self.clear_color, self.revision)
                .with_quads(streams.quads)
                .with_retained_glyphs(streams.glyphs)
                .with_retained_sprites(streams.sprites)
                .with_clips(clip_rects(&self.clips))
                .with_transform_records(transform_records)
                .with_executable_clips(executable_clips)
                .with_ops(streams.ops)
                .with_draw_streams(streams.draw_streams, streams.segments)
                .with_presentation_targets(self.presentation_targets.clone(), mapped_spans)
                .with_damage(damage),
        )
    }
}
