// @author kongweiguang

//! Open custom layout registry and engine-backed measurement/arrangement capabilities.

mod conformance;

use crate::{Constraints, LayoutDeps, LayoutError, MeasuredSize};
use kpui_style::LayoutAlgoId;
use kpui_text::{ParagraphLayout, ParagraphRequest, TextBackend, TextError};
use kpui_types::{Point, Px, Rect, ScaleFactor, Size};
use std::collections::HashMap;
use std::sync::Arc;

pub use conformance::{LayoutConformanceCase, run_layout_algorithm_conformance};

/// Open custom 2D constraint solver contract.
pub trait LayoutAlgorithm: core::fmt::Debug + Send + Sync + 'static {
    /// Measures a container under its parent-provided bounds.
    fn measure(
        &self,
        cx: &mut MeasureCtx<'_>,
        constraints: Constraints,
    ) -> Result<MeasuredSize, LayoutError>;

    /// Places all direct children inside the assigned content rectangle.
    fn arrange(&self, cx: &mut ArrangeCtx, assigned: Size<Px>) -> Result<(), LayoutError>;
}

/// Measurement capabilities with private child snapshots and optional engine text access.
#[derive(Debug)]
pub struct MeasureCtx<'a> {
    child_intrinsic_sizes: &'a [Size<Px>],
    scale_factor: ScaleFactor,
    text_backend: Option<&'a dyn TextBackend>,
    recorded_deps: LayoutDeps,
    custom_dependencies: Vec<u64>,
}

impl<'a> MeasureCtx<'a> {
    /// Preserves the external extension constructor and starts with a custom-output dependency.
    #[must_use]
    pub fn new(child_intrinsic_sizes: &'a [Size<Px>], scale_factor: ScaleFactor) -> Self {
        Self {
            child_intrinsic_sizes,
            scale_factor,
            text_backend: None,
            recorded_deps: LayoutDeps::CUSTOM_ALGO_OUTPUT,
            custom_dependencies: Vec::new(),
        }
    }

    /// Builds a context used by the engine so custom algorithms can shape text directly.
    pub(crate) fn engine_backed(
        child_intrinsic_sizes: &'a [Size<Px>],
        scale_factor: ScaleFactor,
        text_backend: &'a dyn TextBackend,
    ) -> Self {
        let mut context = Self::new(child_intrinsic_sizes, scale_factor);
        context.text_backend = Some(text_backend);
        context
    }

    /// Returns the direct-child count.
    #[inline]
    #[must_use]
    pub const fn child_count(&self) -> usize {
        self.child_intrinsic_sizes.len()
    }

    /// Reads the current scale and records the corresponding input dependency.
    #[must_use]
    pub fn scale_factor(&mut self) -> ScaleFactor {
        self.recorded_deps = self.recorded_deps.union(LayoutDeps::SCALE_FACTOR);
        self.scale_factor
    }

    /// Returns all geometry and custom output dependencies recorded by this context.
    #[inline]
    #[must_use]
    pub const fn recorded_deps(&self) -> LayoutDeps {
        self.recorded_deps
    }

    /// Measures a child snapshot and records both resolved geometry channels.
    pub fn measure_child(
        &mut self,
        child: usize,
        constraints: Constraints,
    ) -> Result<MeasuredSize, LayoutError> {
        let Some(&intrinsic) = self.child_intrinsic_sizes.get(child) else {
            return Err(LayoutError::ChildOutOfBounds(child));
        };
        self.recorded_deps = self
            .recorded_deps
            .union(LayoutDeps::RESOLVED_WIDTH)
            .union(LayoutDeps::RESOLVED_HEIGHT);
        let width = intrinsic
            .width
            .0
            .clamp(constraints.min().width.0, constraints.max().width.0);
        let height = intrinsic
            .height
            .0
            .clamp(constraints.min().height.0, constraints.max().height.0);
        MeasuredSize::new(Size::new(Px(width), Px(height)), None)
    }

    /// Shapes text with the engine-owned backend and records font metric dependence.
    pub fn measure_text(
        &mut self,
        request: &ParagraphRequest,
    ) -> Result<Arc<ParagraphLayout>, LayoutError> {
        let backend = self
            .text_backend
            .ok_or(LayoutError::TextFailure(TextError::BackendUnavailable))?;
        self.measure_text_with_backend(backend, request)
    }

    /// Supports callers that supply a backend explicitly instead of using an engine context.
    pub fn measure_text_with_backend(
        &mut self,
        backend: &dyn TextBackend,
        request: &ParagraphRequest,
    ) -> Result<Arc<ParagraphLayout>, LayoutError> {
        self.recorded_deps = self.recorded_deps.union(LayoutDeps::FONT_METRICS);
        backend
            .layout_paragraph(request)
            .map_err(LayoutError::TextFailure)
    }

    /// Records an opaque custom dependency token for exact memo invalidation.
    pub fn record_custom_dep(&mut self, dependency: u64) {
        self.recorded_deps = self.recorded_deps.union(LayoutDeps::CUSTOM_ALGO_OUTPUT);
        self.custom_dependencies.push(dependency);
    }

    /// Returns custom dependency tokens in the order supplied by the algorithm.
    #[must_use]
    pub fn custom_dependencies(&self) -> &[u64] {
        &self.custom_dependencies
    }
}

/// Arrangement capabilities reject missing, duplicate, invalid, and out-of-domain placements.
#[derive(Debug)]
pub struct ArrangeCtx {
    scale_factor: ScaleFactor,
    placements: Vec<Option<Rect<Px>>>,
}

impl ArrangeCtx {
    /// Constructs a context for the requested number of direct children.
    #[must_use]
    pub fn new(child_count: usize, scale_factor: ScaleFactor) -> Self {
        Self {
            scale_factor,
            placements: vec![None; child_count],
        }
    }

    /// Returns the direct-child count.
    #[inline]
    #[must_use]
    pub fn child_count(&self) -> usize {
        self.placements.len()
    }

    /// Returns the physical scale factor.
    #[inline]
    #[must_use]
    pub const fn scale_factor(&self) -> ScaleFactor {
        self.scale_factor
    }

    /// Assigns one finite parent-local rectangle exactly once.
    pub fn place_child(&mut self, child: usize, rect: Rect<Px>) -> Result<(), LayoutError> {
        if !rect.is_within_layout_extent() {
            return Err(LayoutError::InvalidCustomOutput);
        }
        let slot = self
            .placements
            .get_mut(child)
            .ok_or(LayoutError::ChildOutOfBounds(child))?;
        if slot.is_some() {
            return Err(LayoutError::InvalidCustomOutput);
        }
        *slot = Some(rect);
        Ok(())
    }

    /// Assigns a child rectangle from an origin and size while preserving the legacy helper.
    pub fn place_child_at(
        &mut self,
        child: usize,
        origin: Point<Px>,
        size: Size<Px>,
    ) -> Result<(), LayoutError> {
        self.place_child(child, Rect { origin, size })
    }

    /// Returns each assigned child rectangle; `None` indicates incomplete custom output.
    #[inline]
    #[must_use]
    pub fn placements(&self) -> &[Option<Rect<Px>>] {
        &self.placements
    }
}

/// Registry keyed by the stable style-layer algorithm identifier.
#[derive(Default)]
pub struct LayoutAlgorithmRegistry {
    algorithms: HashMap<LayoutAlgoId, Arc<dyn LayoutAlgorithm>>,
    revision: u64,
}

impl core::fmt::Debug for LayoutAlgorithmRegistry {
    /// Avoids exposing trait object internals while retaining useful registry diagnostics.
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("LayoutAlgorithmRegistry")
            .field("registered_count", &self.algorithms.len())
            .field("revision", &self.revision)
            .finish()
    }
}

impl LayoutAlgorithmRegistry {
    /// Registers one algorithm id and advances the custom algorithm revision.
    pub fn register(
        &mut self,
        id: LayoutAlgoId,
        algorithm: Arc<dyn LayoutAlgorithm>,
    ) -> Result<(), LayoutError> {
        if self.algorithms.contains_key(&id) {
            return Err(LayoutError::DuplicateLayoutAlgorithm(id.0));
        }
        self.algorithms.insert(id, algorithm);
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    /// Removes a registered id and advances the custom algorithm revision when present.
    pub fn remove(&mut self, id: LayoutAlgoId) -> bool {
        let removed = self.algorithms.remove(&id).is_some();
        if removed {
            self.revision = self.revision.saturating_add(1);
        }
        removed
    }

    /// Looks up an algorithm without transferring registry ownership.
    #[must_use]
    pub fn get(&self, id: LayoutAlgoId) -> Option<&Arc<dyn LayoutAlgorithm>> {
        self.algorithms.get(&id)
    }

    /// Returns the revision used by layout memo input fingerprints.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }
}
