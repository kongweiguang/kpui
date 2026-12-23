// @author kongweiguang

//! Generational storage and bounded command recording for retained canvas paths.

use kpui_render::CanvasError;
use kpui_types::{Color, Px, Rect, Size};

use crate::{CanvasCamera, CanvasPath, GridSpec, RetainedPathId};

mod grid;
mod limits;
mod paint;

pub use limits::CanvasLimits;

const PATH_INDEX_BITS: u32 = 20;
const PATH_INDEX_MASK: u32 = (1 << PATH_INDEX_BITS) - 1;
const MAX_PATH_INDEX: u32 = PATH_INDEX_MASK;
const MAX_PATH_GENERATION: u16 = (1 << 12) - 1;

/// A retained canvas implementing the renderer's backend-agnostic painter seam.
#[derive(Debug)]
pub struct RetainedCanvas {
    limits: CanvasLimits,
    pub(crate) slots: Vec<PathSlot>,
    free_slots: Vec<u32>,
    live_path_count: usize,
    total_vertices: usize,
    paint_bounds: Option<Rect<Px>>,
    canvas_revision: u64,
    next_insertion_order: u64,
    pub(crate) camera: CanvasCamera,
    grid: Option<GridSpec>,
    background: Color,
    viewport: Option<Size<Px>>,
}

impl Default for RetainedCanvas {
    /// Creates an empty canvas with default limits and a transparent background.
    fn default() -> Self {
        Self::new()
    }
}

impl RetainedCanvas {
    /// Creates an empty canvas with default storage and frame limits.
    #[must_use]
    pub fn new() -> Self {
        Self::with_limits(CanvasLimits::default())
    }

    /// Creates an empty canvas with caller-selected safety limits.
    #[must_use]
    pub fn with_limits(limits: CanvasLimits) -> Self {
        Self {
            limits,
            slots: Vec::new(),
            free_slots: Vec::new(),
            live_path_count: 0,
            total_vertices: 0,
            paint_bounds: None,
            canvas_revision: 0,
            next_insertion_order: 0,
            camera: CanvasCamera::new(),
            grid: None,
            background: Color::TRANSPARENT,
            viewport: None,
        }
    }

    /// Inserts a path if both live-path and total-vertex budgets permit it.
    pub fn insert_path(&mut self, path: CanvasPath) -> Result<RetainedPathId, CanvasError> {
        path.validate()?;
        let next_vertices = self
            .total_vertices
            .checked_add(path.vertex_count())
            .ok_or(CanvasError::CommandLimitExceeded)?;
        if self.live_path_count >= self.limits.max_paths()
            || next_vertices > self.limits.max_total_vertices()
        {
            return Err(CanvasError::CommandLimitExceeded);
        }
        let next_bounds = combine_bounds(self.paint_bounds, path.bounds())?;
        let (index, generation) = self.allocate_slot()?;
        let Some(slot) = self.slots.get_mut(index as usize) else {
            return Err(CanvasError::PainterRejected(
                "retained path slot is unavailable",
            ));
        };
        slot.path = Some(path);
        slot.revision = 1;
        slot.insertion_order = self.next_insertion_order;
        self.next_insertion_order = self.next_insertion_order.saturating_add(1);
        self.live_path_count += 1;
        self.total_vertices = next_vertices;
        self.paint_bounds = next_bounds;
        self.bump_canvas_revision();
        Ok(RetainedPathId::from_parts(index, generation))
    }

    /// Replaces one live path after validating its generation and net vertex budget.
    pub fn update_path(
        &mut self,
        id: RetainedPathId,
        path: CanvasPath,
    ) -> Result<u64, CanvasError> {
        let index = id.index() as usize;
        let Some(slot) = self.slots.get(index) else {
            return Err(stale_path_error());
        };
        if slot.generation != id.generation() || slot.path.is_none() || !id.is_valid() {
            return Err(stale_path_error());
        }
        path.validate()?;
        let old_vertices = slot.path.as_ref().map_or(0, CanvasPath::vertex_count);
        let next_vertices = self
            .total_vertices
            .checked_sub(old_vertices)
            .and_then(|value| value.checked_add(path.vertex_count()))
            .ok_or(CanvasError::CommandLimitExceeded)?;
        if next_vertices > self.limits.max_total_vertices() {
            return Err(CanvasError::CommandLimitExceeded);
        }
        let next_bounds = combine_bounds(self.bounds_excluding(index)?, path.bounds())?;
        let Some(slot) = self.slots.get_mut(index) else {
            return Err(stale_path_error());
        };
        slot.path = Some(path);
        slot.revision = slot.revision.saturating_add(1);
        let revision = slot.revision;
        self.total_vertices = next_vertices;
        self.paint_bounds = next_bounds;
        self.bump_canvas_revision();
        Ok(revision)
    }

    /// Removes a live path, releases its vertex accounting, and invalidates its handle.
    pub fn remove_path(&mut self, id: RetainedPathId) -> Result<(), CanvasError> {
        let index = id.index() as usize;
        let Some(slot) = self.slots.get(index) else {
            return Err(stale_path_error());
        };
        if slot.generation != id.generation() || slot.path.is_none() || !id.is_valid() {
            return Err(stale_path_error());
        }
        let next_bounds = self.bounds_excluding(index)?;
        let Some(slot) = self.slots.get_mut(index) else {
            return Err(stale_path_error());
        };
        let Some(path) = slot.path.take() else {
            return Err(stale_path_error());
        };
        self.total_vertices -= path.vertex_count();
        self.live_path_count -= 1;
        if slot.generation < MAX_PATH_GENERATION {
            slot.generation += 1;
            self.free_slots.push(index as u32);
        } else {
            slot.retired = true;
        }
        self.paint_bounds = next_bounds;
        self.bump_canvas_revision();
        Ok(())
    }

    /// Returns the number of currently live paths.
    #[must_use]
    pub const fn live_path_count(&self) -> usize {
        self.live_path_count
    }

    /// Returns the exact number of stored path vertices.
    #[must_use]
    pub const fn total_vertices(&self) -> usize {
        self.total_vertices
    }

    /// Returns one path's revision when the handle is live.
    #[must_use]
    pub fn path_revision(&self, id: RetainedPathId) -> Option<u64> {
        let slot = self.slots.get(id.index() as usize)?;
        (id.is_valid() && slot.generation == id.generation() && slot.path.is_some())
            .then_some(slot.revision)
    }

    /// Returns the canvas-wide revision.
    #[must_use]
    pub const fn canvas_revision(&self) -> u64 {
        self.canvas_revision
    }

    /// Replaces the camera and marks the canvas revision dirty.
    pub fn set_camera(&mut self, camera: CanvasCamera) {
        self.camera = camera;
        self.bump_canvas_revision();
    }

    /// Returns the current camera.
    #[must_use]
    pub const fn camera(&self) -> CanvasCamera {
        self.camera
    }

    /// Replaces the optional background grid and marks the canvas revision dirty.
    pub fn set_grid(&mut self, grid: Option<GridSpec>) {
        self.grid = grid;
        self.bump_canvas_revision();
    }

    /// Sets the background color and marks the canvas revision dirty.
    pub fn set_background(&mut self, color: Color) {
        self.background = color;
        self.bump_canvas_revision();
    }

    /// Sets an optional zero-origin viewport used for path culling and grid coverage.
    pub fn set_viewport(&mut self, viewport: Option<Size<Px>>) -> Result<(), CanvasError> {
        if viewport.is_some_and(|size| !size_is_valid(size)) {
            return Err(CanvasError::NonFiniteGeometry);
        }
        self.viewport = viewport;
        self.bump_canvas_revision();
        Ok(())
    }

    /// Allocates a free generational slot or appends a new slot within the packed index range.
    fn allocate_slot(&mut self) -> Result<(u32, u16), CanvasError> {
        while let Some(index) = self.free_slots.pop() {
            let Some(slot) = self.slots.get(index as usize) else {
                continue;
            };
            if slot.path.is_none() && !slot.retired && slot.generation > 0 {
                return Ok((index, slot.generation));
            }
        }
        if self.slots.len() > MAX_PATH_INDEX as usize {
            return Err(CanvasError::CommandLimitExceeded);
        }
        let index = self.slots.len() as u32;
        self.slots.push(PathSlot::new());
        Ok((index, 1))
    }

    /// Rebuilds the path-bounds union while excluding one slot during replacement or removal.
    fn bounds_excluding(&self, excluded: usize) -> Result<Option<Rect<Px>>, CanvasError> {
        let mut bounds = None;
        for (index, slot) in self.slots.iter().enumerate() {
            if index == excluded {
                continue;
            }
            if let Some(path_bounds) = slot.path.as_ref().and_then(CanvasPath::bounds) {
                bounds = combine_bounds(bounds, Some(path_bounds))?;
            }
        }
        Ok(bounds)
    }

    /// Computes the current visible world bounds, rejecting invalid transformed extents.
    fn visible_world_bounds(&self) -> Result<Option<Rect<Px>>, CanvasError> {
        self.viewport
            .map(|viewport| {
                self.camera
                    .visible_world_bounds(viewport)
                    .ok_or(CanvasError::NonFiniteGeometry)
            })
            .transpose()
    }

    /// Selects live paths intersecting the viewport and orders them back to front.
    fn ordered_visible_slots(&self) -> Result<Vec<&PathSlot>, CanvasError> {
        let visible = self.visible_world_bounds()?;
        let mut paths: Vec<&PathSlot> = self
            .slots
            .iter()
            .filter(|slot| {
                slot.path.as_ref().is_some_and(|path| {
                    visible.is_none_or(|bounds| {
                        path.bounds()
                            .is_some_and(|path_bounds| paint::rects_intersect(path_bounds, bounds))
                    })
                })
            })
            .collect();
        paths.sort_by(|left, right| {
            let left_path = left.path.as_ref();
            let right_path = right.path.as_ref();
            let left_z = left_path.map_or(0, CanvasPath::z_order);
            let right_z = right_path.map_or(0, CanvasPath::z_order);
            left_z
                .cmp(&right_z)
                .then_with(|| left.insertion_order.cmp(&right.insertion_order))
        });
        Ok(paths)
    }

    /// Counts visible path commands before any frame command is emitted.
    fn path_command_count(paths: &[&PathSlot]) -> usize {
        paths
            .iter()
            .filter_map(|slot| slot.path.as_ref())
            .map(|path| {
                if path.bounds().is_some() {
                    usize::from(path.fill().is_some()) + usize::from(path.stroke().is_some())
                } else {
                    0
                }
            })
            .sum()
    }

    /// Advances the canvas revision without wrapping its monotonic counter.
    fn bump_canvas_revision(&mut self) {
        self.canvas_revision = self.canvas_revision.saturating_add(1);
    }
}

/// One arena slot; retired slots are never put back on the free list.
#[derive(Debug)]
pub(crate) struct PathSlot {
    pub(crate) generation: u16,
    pub(crate) path: Option<CanvasPath>,
    pub(crate) revision: u64,
    pub(crate) insertion_order: u64,
    retired: bool,
}

impl PathSlot {
    /// Creates a vacant slot at the first valid generation.
    fn new() -> Self {
        Self {
            generation: 1,
            path: None,
            revision: 0,
            insertion_order: 0,
            retired: false,
        }
    }
}

/// Returns the common stale-handle error used by all arena operations.
fn stale_path_error() -> CanvasError {
    CanvasError::PainterRejected("retained path ID is stale or invalid")
}

/// Checks a viewport's finite, non-negative dimensions.
fn size_is_valid(size: Size<Px>) -> bool {
    size.width.0.is_finite()
        && size.height.0.is_finite()
        && size.width.0 >= 0.0
        && size.height.0 >= 0.0
}

/// Combines optional bounds and rejects an unrepresentable union before storage changes.
fn combine_bounds(
    current: Option<Rect<Px>>,
    next: Option<Rect<Px>>,
) -> Result<Option<Rect<Px>>, CanvasError> {
    match (current, next) {
        (Some(left), Some(right)) => union_rects(left, right)
            .map(Some)
            .ok_or(CanvasError::NonFiniteGeometry),
        (Some(bounds), None) | (None, Some(bounds)) => Ok(Some(bounds)),
        (None, None) => Ok(None),
    }
}

/// Combines two valid path rectangles into an outward-conservative union.
fn union_rects(left: Rect<Px>, right: Rect<Px>) -> Option<Rect<Px>> {
    let min_x = left.origin.x.0.min(right.origin.x.0);
    let min_y = left.origin.y.0.min(right.origin.y.0);
    let max_x = left.max_x().max(right.max_x());
    let max_y = left.max_y().max(right.max_y());
    let mut width = (f64::from(max_x) - f64::from(min_x)) as f32;
    let mut height = (f64::from(max_y) - f64::from(min_y)) as f32;
    if !width.is_finite() || !height.is_finite() {
        return None;
    }
    while min_x + width < max_x {
        width = width.next_up();
    }
    while min_y + height < max_y {
        height = height.next_up();
    }
    let union = Rect::from_xywh(min_x, min_y, width, height);
    union.is_valid_finite().then_some(union)
}
