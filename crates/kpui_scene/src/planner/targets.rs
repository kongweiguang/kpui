// @author kongweiguang

//! Stable node-owned presentation targets and typed primitive spans.

use crate::ops::PrimitiveKind;
use kpui_types::{NodeId, ScopeId, TransformId};

/// Semantic role of one primitive inside a node-owned presentation target.
#[repr(u8)]
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PaintRole {
    /// Node fill or background primitive.
    #[default]
    Fill,
    /// Node border primitive.
    Border,
    /// Text or glyph primitive.
    Text,
    /// Shadow or elevation primitive.
    Shadow,
    /// Reserved slot updated from a presentation signal.
    Dynamic,
}

/// A typed range in a frame's primitive stream.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PrimitiveSpan {
    first: u32,
    count: u32,
    segment: u32,
    kind: PrimitiveKind,
    role: PaintRole,
}

impl PrimitiveSpan {
    /// Creates a range with a frame-local segment and semantic paint role.
    #[must_use]
    pub const fn new(
        first: u32,
        count: u32,
        segment: u32,
        kind: PrimitiveKind,
        role: PaintRole,
    ) -> Self {
        Self {
            first,
            count,
            segment,
            kind,
            role,
        }
    }

    /// Returns the first primitive index in its typed stream.
    #[must_use]
    pub const fn first(self) -> u32 {
        self.first
    }

    /// Returns the number of consecutive primitives in this span.
    #[must_use]
    pub const fn count(self) -> u32 {
        self.count
    }

    /// Returns the frame-local transform and clip segment.
    #[must_use]
    pub const fn segment(self) -> u32 {
        self.segment
    }

    /// Returns the primitive pipeline for this span.
    #[must_use]
    pub const fn kind(self) -> PrimitiveKind {
        self.kind
    }

    /// Returns the semantic paint role for this span.
    #[must_use]
    pub const fn role(self) -> PaintRole {
        self.role
    }
}

/// Scene-generation checked owner identity for one or more primitive spans.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PresentationTargetId {
    scope: ScopeId,
    owner: NodeId,
    scene_generation: u64,
    first_span: u32,
    span_count: u16,
    base_transform: TransformId,
}

impl PresentationTargetId {
    /// Creates an owner-stable target descriptor for one derived scene generation.
    #[must_use]
    pub const fn new(
        scope: ScopeId,
        owner: NodeId,
        scene_generation: u64,
        first_span: u32,
        span_count: u16,
        base_transform: TransformId,
    ) -> Self {
        Self {
            scope,
            owner,
            scene_generation,
            first_span,
            span_count,
            base_transform,
        }
    }

    /// Returns the owning scope identity.
    #[must_use]
    pub const fn scope(self) -> ScopeId {
        self.scope
    }

    /// Returns the persistent node identity that survives sibling reorder.
    #[must_use]
    pub const fn owner(self) -> NodeId {
        self.owner
    }

    /// Returns the scene generation that guards span reuse.
    #[must_use]
    pub const fn scene_generation(self) -> u64 {
        self.scene_generation
    }

    /// Returns the first entry in the primitive span table.
    #[must_use]
    pub const fn first_span(self) -> u32 {
        self.first_span
    }

    /// Returns the number of primitive spans owned by this target.
    #[must_use]
    pub const fn span_count(self) -> u16 {
        self.span_count
    }

    /// Returns the transform captured when this target was projected.
    #[must_use]
    pub const fn base_transform(self) -> TransformId {
        self.base_transform
    }
}
