// @author kongweiguang

//! Integer-pixel overlap copying and exact exposed-edge planning for scrolling.

use kpui_scene::DamageRect;

/// Exposes the exact source, destination, and newly uncovered regions for one scroll.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WarpScrollCopyPlan {
    copy_src: Option<DamageRect>,
    copy_dst: Option<DamageRect>,
    exposed_strips: Vec<DamageRect>,
    full_redraw: bool,
}

impl WarpScrollCopyPlan {
    /// Returns the source rectangle copied from the previous frame.
    #[must_use]
    pub const fn copy_src(&self) -> Option<DamageRect> {
        self.copy_src
    }

    /// Returns the destination rectangle receiving the copied pixels.
    #[must_use]
    pub const fn copy_dst(&self) -> Option<DamageRect> {
        self.copy_dst
    }

    /// Returns disjoint strips that became visible after the scroll.
    #[must_use]
    pub fn exposed_strips(&self) -> &[DamageRect] {
        &self.exposed_strips
    }

    /// Returns whether the overlap is empty or its geometry is not representable.
    #[must_use]
    pub const fn full_redraw(&self) -> bool {
        self.full_redraw
    }
}

/// Computes overlapping copy rectangles and up to two disjoint exposed strips.
#[must_use]
pub fn plan_scroll_copy(width: u32, height: u32, dx: i32, dy: i32) -> WarpScrollCopyPlan {
    if dx == 0 && dy == 0 {
        return empty_copy();
    }
    if i32::try_from(width).is_err()
        || i32::try_from(height).is_err()
        || dx.unsigned_abs() >= width
        || dy.unsigned_abs() >= height
    {
        return full_redraw(width, height);
    }

    let width = i64::from(width);
    let height = i64::from(height);
    let dx = i64::from(dx);
    let dy = i64::from(dy);
    let source = DamageRect::new(
        i32::try_from((-dx).max(0)).unwrap_or(i32::MAX),
        i32::try_from((-dy).max(0)).unwrap_or(i32::MAX),
        i32::try_from((width - dx).min(width)).unwrap_or(i32::MAX),
        i32::try_from((height - dy).min(height)).unwrap_or(i32::MAX),
    );
    let destination = DamageRect::new(
        i32::try_from(dx.max(0)).unwrap_or(i32::MAX),
        i32::try_from(dy.max(0)).unwrap_or(i32::MAX),
        i32::try_from((width + dx).min(width)).unwrap_or(i32::MAX),
        i32::try_from((height + dy).min(height)).unwrap_or(i32::MAX),
    );
    if source.is_empty() || destination.is_empty() {
        return full_redraw(width as u32, height as u32);
    }

    let mut exposed = Vec::with_capacity(2);
    if dx > 0 {
        exposed.push(DamageRect::new(0, 0, dx as i32, height as i32));
    } else if dx < 0 {
        exposed.push(DamageRect::new(
            (width + dx) as i32,
            0,
            width as i32,
            height as i32,
        ));
    }
    let copy_x0 = destination.x0;
    let copy_x1 = destination.x1;
    if dy > 0 {
        exposed.push(DamageRect::new(copy_x0, 0, copy_x1, dy as i32));
    } else if dy < 0 {
        exposed.push(DamageRect::new(
            copy_x0,
            (height + dy) as i32,
            copy_x1,
            height as i32,
        ));
    }
    WarpScrollCopyPlan {
        copy_src: Some(source),
        copy_dst: Some(destination),
        exposed_strips: exposed,
        full_redraw: false,
    }
}

/// Shifts a tightly packed RGBA8 surface in place and returns the matching copy plan.
///
/// A length mismatch leaves the buffer untouched and requests a complete redraw because this
/// API has no separate error channel for malformed storage.
pub fn apply_scroll_copy_rgba8(
    surface: &mut [u8],
    width: u32,
    height: u32,
    dx: i32,
    dy: i32,
) -> WarpScrollCopyPlan {
    if !surface_length_matches(surface, width, height) {
        return full_redraw(width, height);
    }
    let plan = plan_scroll_copy(width, height, dx, dy);
    let (Some(source), Some(destination)) = (plan.copy_src, plan.copy_dst) else {
        return plan;
    };
    let Ok(width) = usize::try_from(width) else {
        return full_redraw(u32::MAX, u32::MAX);
    };
    let rows = usize::try_from(i64::from(source.y1) - i64::from(source.y0)).unwrap_or(0);
    let columns = usize::try_from(i64::from(source.x1) - i64::from(source.x0)).unwrap_or(0);
    let Some(row_bytes) = columns.checked_mul(4) else {
        return full_redraw(u32::MAX, u32::MAX);
    };
    let shift_down = dy > 0;
    for row_offset in 0..rows {
        let row = if shift_down {
            rows - 1 - row_offset
        } else {
            row_offset
        };
        let source_row = usize::try_from(source.y0).unwrap_or(0) + row;
        let destination_row = usize::try_from(destination.y0).unwrap_or(0) + row;
        let source_start = (source_row * width + usize::try_from(source.x0).unwrap_or(0)) * 4;
        let destination_start =
            (destination_row * width + usize::try_from(destination.x0).unwrap_or(0)) * 4;
        surface.copy_within(source_start..source_start + row_bytes, destination_start);
    }
    plan
}

/// Returns an empty plan for a zero displacement.
fn empty_copy() -> WarpScrollCopyPlan {
    WarpScrollCopyPlan {
        copy_src: None,
        copy_dst: None,
        exposed_strips: Vec::new(),
        full_redraw: false,
    }
}

/// Returns a full-redraw plan for dimensions representable by physical damage coordinates.
fn full_redraw(width: u32, height: u32) -> WarpScrollCopyPlan {
    let right = i32::try_from(width).unwrap_or(i32::MAX);
    let bottom = i32::try_from(height).unwrap_or(i32::MAX);
    WarpScrollCopyPlan {
        copy_src: None,
        copy_dst: None,
        exposed_strips: vec![DamageRect::new(0, 0, right, bottom)],
        full_redraw: true,
    }
}

/// Checks the exact packed RGBA8 byte length without overflowing either integer domain.
fn surface_length_matches(surface: &[u8], width: u32, height: u32) -> bool {
    u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(4))
        .and_then(|bytes| usize::try_from(bytes).ok())
        == Some(surface.len())
}
