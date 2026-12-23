// @author kongweiguang

//! Compact block-partitioned hit testing in reverse declaration paint order.

use super::SceneError;
use kpui_types::{DevicePx, NodeId, Point, Rect, Size};

/// Maximum number of consecutive interactive targets in one broad-phase block.
pub const HIT_BLOCK_CAPACITY: usize = 32;

/// Compact interactive node reference into the current layout-bound array.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HitEntry {
    /// Persistent node identity validated again before action dispatch.
    pub node: NodeId,
    /// Index into the layout geometry supplied to `HitIndex` queries.
    pub layout_index: u32,
    /// Declaration-order paint sequence used to select the topmost overlap.
    pub paint_order: u32,
}

/// Broad-phase bounds for a consecutive group of hit entries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HitBlock {
    bounds: Rect<DevicePx>,
    first: u32,
    count: u16,
}

impl HitBlock {
    /// Returns conservative physical bounds covering the block's hit entries.
    #[must_use]
    pub const fn bounds(self) -> Rect<DevicePx> {
        self.bounds
    }

    /// Returns the first entry index in the hit index.
    #[must_use]
    pub const fn first(self) -> u32 {
        self.first
    }

    /// Returns the number of entries covered by this block.
    #[must_use]
    pub const fn count(self) -> u16 {
        self.count
    }
}

/// Packed broad-phase blocks with a stable declaration-order node table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HitIndex {
    entries: Vec<HitEntry>,
    blocks: Vec<HitBlock>,
}

impl HitIndex {
    /// Builds blocks for sorted interactive entries and their clipped physical layout bounds.
    pub fn new(
        entries: Vec<HitEntry>,
        layout_bounds: &[Rect<DevicePx>],
    ) -> Result<Self, SceneError> {
        let mut previous = None;
        for entry in &entries {
            if usize::try_from(entry.layout_index)
                .ok()
                .and_then(|index| layout_bounds.get(index))
                .is_none()
                || previous.is_some_and(|order| order > entry.paint_order)
            {
                return Err(SceneError::InvalidHitIndex);
            }
            previous = Some(entry.paint_order);
        }
        let block_count = entries.len().saturating_add(HIT_BLOCK_CAPACITY - 1) / HIT_BLOCK_CAPACITY;
        let mut blocks = Vec::with_capacity(block_count);
        for first in (0..entries.len()).step_by(HIT_BLOCK_CAPACITY) {
            let end = first.saturating_add(HIT_BLOCK_CAPACITY).min(entries.len());
            let mut bounds = Rect::default();
            for entry in entries.get(first..end).ok_or(SceneError::InvalidHitIndex)? {
                let index =
                    usize::try_from(entry.layout_index).map_err(|_| SceneError::InvalidHitIndex)?;
                let rect = *layout_bounds
                    .get(index)
                    .ok_or(SceneError::InvalidHitIndex)?;
                bounds = union(bounds, rect);
            }
            blocks.push(HitBlock {
                bounds,
                first: u32::try_from(first).map_err(|_| SceneError::PrimitiveCountOverflow)?,
                count: u16::try_from(end - first)
                    .map_err(|_| SceneError::PrimitiveCountOverflow)?,
            });
        }
        Ok(Self { entries, blocks })
    }

    /// Returns entries in declaration paint order.
    #[must_use]
    pub fn entries(&self) -> &[HitEntry] {
        &self.entries
    }

    /// Returns conservative broad-phase blocks in declaration paint order.
    #[must_use]
    pub fn blocks(&self) -> &[HitBlock] {
        &self.blocks
    }

    /// Finds the last painted node whose clipped layout bounds contain the physical point.
    #[must_use]
    pub fn hit_test(
        &self,
        point: Point<DevicePx>,
        layout_bounds: &[Rect<DevicePx>],
    ) -> Option<NodeId> {
        for block in self.blocks.iter().rev() {
            if !contains(block.bounds, point) {
                continue;
            }
            let first = usize::try_from(block.first).ok()?;
            let end = first.checked_add(usize::from(block.count))?;
            for entry in self.entries.get(first..end)?.iter().rev() {
                let index = usize::try_from(entry.layout_index).ok()?;
                if layout_bounds
                    .get(index)
                    .is_some_and(|bounds| contains(*bounds, point))
                {
                    return Some(entry.node);
                }
            }
        }
        None
    }
}

/// Unions two half-open rectangles with widened edge arithmetic.
fn union(left: Rect<DevicePx>, right: Rect<DevicePx>) -> Rect<DevicePx> {
    if left.size.width.0 <= 0 || left.size.height.0 <= 0 {
        return right;
    }
    if right.size.width.0 <= 0 || right.size.height.0 <= 0 {
        return left;
    }
    let x0 = i64::from(left.origin.x.0).min(i64::from(right.origin.x.0));
    let y0 = i64::from(left.origin.y.0).min(i64::from(right.origin.y.0));
    let x1 = (i64::from(left.origin.x.0) + i64::from(left.size.width.0))
        .max(i64::from(right.origin.x.0) + i64::from(right.size.width.0));
    let y1 = (i64::from(left.origin.y.0) + i64::from(left.size.height.0))
        .max(i64::from(right.origin.y.0) + i64::from(right.size.height.0));
    Rect {
        origin: Point::new(
            DevicePx(x0.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32),
            DevicePx(y0.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32),
        ),
        size: Size::new(
            DevicePx((x1 - x0).clamp(0, i64::from(i32::MAX)) as i32),
            DevicePx((y1 - y0).clamp(0, i64::from(i32::MAX)) as i32),
        ),
    }
}

/// Tests one half-open physical rectangle without overflowing its far edge.
fn contains(bounds: Rect<DevicePx>, point: Point<DevicePx>) -> bool {
    if bounds.size.width.0 <= 0 || bounds.size.height.0 <= 0 {
        return false;
    }
    let x = i64::from(point.x.0);
    let y = i64::from(point.y.0);
    x >= i64::from(bounds.origin.x.0)
        && y >= i64::from(bounds.origin.y.0)
        && x < i64::from(bounds.origin.x.0) + i64::from(bounds.size.width.0)
        && y < i64::from(bounds.origin.y.0) + i64::from(bounds.size.height.0)
}

#[cfg(test)]
mod tests {
    use super::{HitEntry, HitIndex};
    use kpui_types::{DevicePx, NodeId, Point, Rect, Size};

    /// Picks the highest declaration paint order inside a shared hit block.
    #[test]
    fn reverse_paint_order_selects_topmost_overlapping_node() {
        let bottom = NodeId::from_raw((1_u64 << 32) | 7);
        let top = NodeId::from_raw((1_u64 << 32) | 9);
        let bounds = Rect {
            origin: Point::new(DevicePx(2), DevicePx(3)),
            size: Size::new(DevicePx(20), DevicePx(18)),
        };
        let entries = vec![
            HitEntry {
                node: bottom,
                layout_index: 0,
                paint_order: 4,
            },
            HitEntry {
                node: top,
                layout_index: 1,
                paint_order: 8,
            },
        ];
        let index = HitIndex::new(entries, &[bounds, bounds]).expect("valid ordered hit entries");

        assert_eq!(
            index.hit_test(Point::new(DevicePx(5), DevicePx(6)), &[bounds, bounds]),
            Some(top)
        );
        assert_eq!(index.blocks()[0].count(), 2);
    }
}
