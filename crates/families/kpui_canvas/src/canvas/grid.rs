// @author kongweiguang

//! Bounded grid planning and rectangle-based line recording for the canvas.

use kpui_render::{CanvasCtx, CanvasError};
use kpui_types::{Point, Px, Rect, Size};

use crate::{CanvasCamera, GridSpec};

/// Precomputed inclusive integer ranges for grid commands.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GridPlan {
    pub(crate) x_lines: GridLineRange,
    pub(crate) y_lines: GridLineRange,
}

/// One axis's first grid index and command count.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GridLineRange {
    pub(crate) first_index: f64,
    pub(crate) count: usize,
}

impl GridPlan {
    /// Creates a no-line plan for an empty viewport.
    fn empty() -> Self {
        Self {
            x_lines: GridLineRange {
                first_index: 0.0,
                count: 0,
            },
            y_lines: GridLineRange {
                first_index: 0.0,
                count: 0,
            },
        }
    }
}

/// Calculates visible grid ranges before any `CanvasCtx` command is appended.
pub(crate) fn plan(
    grid: Option<GridSpec>,
    viewport: Option<Size<Px>>,
    visible: Option<Rect<Px>>,
) -> Result<Option<GridPlan>, CanvasError> {
    let (Some(grid), Some(viewport), Some(visible)) = (grid, viewport, visible) else {
        return Ok(None);
    };
    if viewport.width.0 == 0.0 || viewport.height.0 == 0.0 {
        return Ok(Some(GridPlan::empty()));
    }
    if grid.major_interval().is_some() && !(grid.stroke_width().0 * 2.0).is_finite() {
        return Err(CanvasError::InvalidStrokeWidth);
    }
    let x_lines = line_range(visible.origin.x.0, visible.max_x(), grid.spacing().0)?;
    let y_lines = line_range(visible.origin.y.0, visible.max_y(), grid.spacing().0)?;
    Ok(Some(GridPlan { x_lines, y_lines }))
}

/// Records planned grid lines as thin stroked rectangles in screen coordinates.
pub(crate) fn paint(
    grid: Option<GridSpec>,
    viewport: Option<Size<Px>>,
    camera: CanvasCamera,
    cx: &mut CanvasCtx,
    plan: GridPlan,
) -> Result<(), CanvasError> {
    let (Some(grid), Some(viewport)) = (grid, viewport) else {
        return Ok(());
    };
    paint_vertical(grid, viewport, camera, cx, plan.x_lines)?;
    paint_horizontal(grid, viewport, camera, cx, plan.y_lines)
}

/// Records all vertical grid lines crossing the visible world range.
fn paint_vertical(
    grid: GridSpec,
    viewport: Size<Px>,
    camera: CanvasCamera,
    cx: &mut CanvasCtx,
    lines: GridLineRange,
) -> Result<(), CanvasError> {
    for offset in 0..lines.count {
        let index = lines.first_index + offset as f64;
        let world_x = (index * f64::from(grid.spacing().0)) as f32;
        let screen_x = camera.world_to_screen(Point::new(Px(world_x), Px(0.0))).x;
        let width = line_width(grid, index)?;
        let rect = Rect::from_xywh(screen_x.0, 0.0, 0.0, viewport.height.0);
        cx.stroke_rect(rect, width, grid.color())?;
    }
    Ok(())
}

/// Records all horizontal grid lines crossing the visible world range.
fn paint_horizontal(
    grid: GridSpec,
    viewport: Size<Px>,
    camera: CanvasCamera,
    cx: &mut CanvasCtx,
    lines: GridLineRange,
) -> Result<(), CanvasError> {
    for offset in 0..lines.count {
        let index = lines.first_index + offset as f64;
        let world_y = (index * f64::from(grid.spacing().0)) as f32;
        let screen_y = camera.world_to_screen(Point::new(Px(0.0), Px(world_y))).y;
        let width = line_width(grid, index)?;
        let rect = Rect::from_xywh(0.0, screen_y.0, viewport.width.0, 0.0);
        cx.stroke_rect(rect, width, grid.color())?;
    }
    Ok(())
}

/// Computes the number of whole grid multiples inside one visible axis.
fn line_range(minimum: f32, maximum: f32, spacing: f32) -> Result<GridLineRange, CanvasError> {
    let first = (f64::from(minimum) / f64::from(spacing)).ceil();
    let last = (f64::from(maximum) / f64::from(spacing)).floor();
    if !first.is_finite() || !last.is_finite() {
        return Err(CanvasError::NonFiniteGeometry);
    }
    if last < first {
        return Ok(GridLineRange {
            first_index: first,
            count: 0,
        });
    }
    let count = last - first + 1.0;
    if count > usize::MAX as f64 {
        return Err(CanvasError::CommandLimitExceeded);
    }
    Ok(GridLineRange {
        first_index: first,
        count: count as usize,
    })
}

/// Doubles stroke width for major multiples and checks the derived value.
fn line_width(grid: GridSpec, index: f64) -> Result<Px, CanvasError> {
    let major = grid
        .major_interval()
        .is_some_and(|interval| index.rem_euclid(f64::from(interval)) == 0.0);
    let width = if major {
        grid.stroke_width().0 * 2.0
    } else {
        grid.stroke_width().0
    };
    width
        .is_finite()
        .then_some(Px(width))
        .ok_or(CanvasError::InvalidStrokeWidth)
}
