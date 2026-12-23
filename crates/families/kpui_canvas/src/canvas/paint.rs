// @author kongweiguang

//! `CanvasPainter` implementation and transformed path-bound recording.

use kpui_render::{CanvasCtx, CanvasError, CanvasPainter};
use kpui_types::{Point, Px, Rect};

use super::{RetainedCanvas, grid};
use crate::CanvasPath;

impl RetainedCanvas {
    /// Records a conservative transformed fill and stroke approximation for one path.
    fn paint_path(&self, cx: &mut CanvasCtx, path: &CanvasPath) -> Result<(), CanvasError> {
        let Some(bounds) = path.bounds() else {
            return Ok(());
        };
        let screen_bounds = transform_bounds(self.camera, bounds)?;
        if let Some(color) = path.fill() {
            cx.fill_rect(screen_bounds, color)?;
        }
        if let Some((color, width)) = path.stroke() {
            let screen_width = width.0 * self.camera.zoom();
            if !screen_width.is_finite() {
                return Err(CanvasError::NonFiniteGeometry);
            }
            cx.stroke_rect(screen_bounds, Px(screen_width), color)?;
        }
        Ok(())
    }
}

impl CanvasPainter for RetainedCanvas {
    /// Records a clear, optional grid, and visible path approximations within the command cap.
    fn paint(&self, cx: &mut CanvasCtx) -> Result<(), CanvasError> {
        let visible = self.visible_world_bounds()?;
        let paths = self.ordered_visible_slots()?;
        let grid_plan = grid::plan(self.grid, self.viewport, visible)?;
        let grid_commands = if let Some(plan) = grid_plan {
            plan.x_lines
                .count
                .checked_add(plan.y_lines.count)
                .ok_or(CanvasError::CommandLimitExceeded)?
        } else {
            0
        };
        let required = 1_usize
            .checked_add(grid_commands)
            .and_then(|value| value.checked_add(Self::path_command_count(&paths)))
            .ok_or(CanvasError::CommandLimitExceeded)?;
        if cx
            .command_count()
            .checked_add(required)
            .is_none_or(|total| total > self.limits.max_commands_per_frame())
        {
            return Err(CanvasError::CommandLimitExceeded);
        }
        cx.clear(self.background);
        if let Some(plan) = grid_plan {
            grid::paint(self.grid, self.viewport, self.camera, cx, plan)?;
        }
        for slot in paths {
            if let Some(path) = slot.path.as_ref() {
                self.paint_path(cx, path)?;
            }
        }
        Ok(())
    }

    /// Returns the cached conservative union of live paths, or an empty rectangle.
    fn paint_bounds(&self) -> Rect<Px> {
        self.paint_bounds
            .unwrap_or_else(|| Rect::from_xywh(0.0, 0.0, 0.0, 0.0))
    }
}

/// Checks axis-aligned rectangle overlap using finite logical edges.
pub(super) fn rects_intersect(left: Rect<Px>, right: Rect<Px>) -> bool {
    left.origin.x.0 <= right.max_x()
        && left.max_x() >= right.origin.x.0
        && left.origin.y.0 <= right.max_y()
        && left.max_y() >= right.origin.y.0
}

/// Transforms an axis-aligned world rectangle through the uniform camera.
fn transform_bounds(
    camera: super::CanvasCamera,
    bounds: Rect<Px>,
) -> Result<Rect<Px>, CanvasError> {
    let first = camera.world_to_screen(bounds.origin);
    let second = camera.world_to_screen(Point::new(Px(bounds.max_x()), Px(bounds.max_y())));
    if !first.x.0.is_finite()
        || !first.y.0.is_finite()
        || !second.x.0.is_finite()
        || !second.y.0.is_finite()
    {
        return Err(CanvasError::NonFiniteGeometry);
    }
    let rect = Rect::from_xywh(
        first.x.0.min(second.x.0),
        first.y.0.min(second.y.0),
        (second.x.0 - first.x.0).abs(),
        (second.y.0 - first.y.0).abs(),
    );
    rect.is_valid_finite()
        .then_some(rect)
        .ok_or(CanvasError::NonFiniteGeometry)
}
