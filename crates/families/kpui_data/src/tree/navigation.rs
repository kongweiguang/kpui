// @author kongweiguang

//! Tree keyboard navigation and bounded visible-window extraction.

use kpui_layout::VirtualIndex;
use kpui_types::{DocPx, Px, RowKey};

use super::VirtualTree;
use super::types::TreeNavKey;

impl VirtualTree {
    /// Moves keyboard selection through visible rows and applies disclosure behavior.
    pub fn navigate(&mut self, key: TreeNavKey, page_rows: usize) -> Option<RowKey> {
        let active = self
            .selection
            .active()
            .or_else(|| self.visible().first().map(crate::FlatTreeEntry::key))?;
        let target = match key {
            TreeNavKey::Left => self.navigate_left(active),
            TreeNavKey::Right => self.navigate_right(active),
            TreeNavKey::Home => self.visible().first().map(crate::FlatTreeEntry::key),
            TreeNavKey::End => self.visible().last().map(crate::FlatTreeEntry::key),
            TreeNavKey::Up => self.move_visible(active, -1),
            TreeNavKey::Down => self.move_visible(active, 1),
            TreeNavKey::PageUp => self.move_visible(active, -Self::page_delta(page_rows)),
            TreeNavKey::PageDown => self.move_visible(active, Self::page_delta(page_rows)),
        }?;
        self.selection.select_only(target);
        self.selection.set_focused(Some(target));
        Some(target)
    }

    /// Returns a bounded projection slice after two logarithmic virtual-index lookups.
    #[must_use]
    pub fn visible_range<'a>(
        &'a self,
        index: &VirtualIndex,
        scroll_top: DocPx,
        viewport_height: Px,
        overscan: usize,
    ) -> &'a [crate::FlatTreeEntry] {
        if !scroll_top.0.is_finite() || scroll_top.0 < 0.0 || !viewport_height.0.is_finite() {
            return &self.projection.visible[0..0];
        }
        if viewport_height.0 <= 0.0 || index.row_count() == 0 {
            return &self.projection.visible[0..0];
        }
        let total_height = index.total_height().0;
        let top = scroll_top.0.min(total_height);
        let Some((first, _)) = index.row_at_offset(DocPx(top)) else {
            return &self.projection.visible[0..0];
        };
        let bottom = (top + f64::from(viewport_height.0)).min(total_height);
        let last_exclusive = Self::visible_end(index, bottom);
        let count = self.projection.visible.len() as u64;
        let start = first.saturating_sub(overscan as u64).min(count);
        let end = last_exclusive
            .saturating_add(overscan as u64)
            .min(count)
            .max(start);
        let start = usize::try_from(start).map_or(count as usize, |value| value);
        let end = usize::try_from(end).map_or(count as usize, |value| value);
        self.projection.visible.get(start..end).unwrap_or(&[])
    }

    /// Finds the first row not covered before a viewport bottom coordinate.
    fn visible_end(index: &VirtualIndex, bottom: f64) -> u64 {
        if bottom >= index.total_height().0 {
            return index.row_count();
        }
        index
            .row_at_offset(DocPx(bottom))
            .map(|(row, local)| row + u64::from(local.0 > 0.0))
            .unwrap_or(index.row_count())
    }

    /// Chooses the left-arrow result for one active row.
    fn navigate_left(&mut self, active: RowKey) -> Option<RowKey> {
        let (expanded, has_children, parent) = {
            let node = self.nodes.get(&active)?;
            (node.data.expanded, node.data.has_children, node.data.parent)
        };
        if expanded && has_children {
            let _ = self.collapse(active);
            Some(active)
        } else {
            parent
        }
    }

    /// Chooses the right-arrow result for one active row.
    fn navigate_right(&mut self, active: RowKey) -> Option<RowKey> {
        let (expanded, has_children, first_child) = {
            let node = self.nodes.get(&active)?;
            (
                node.data.expanded,
                node.data.has_children,
                node.children.first().copied(),
            )
        };
        if !expanded && has_children {
            let _ = self.expand(active);
            Some(active)
        } else {
            first_child
        }
    }

    /// Moves to a clamped visible index using signed page displacement.
    fn move_visible(&self, active: RowKey, delta: isize) -> Option<RowKey> {
        let current = usize::try_from(self.projection.index_of(active)?).ok()?;
        let target = current.saturating_add_signed(delta);
        self.visible().get(target).map(crate::FlatTreeEntry::key)
    }

    /// Converts a page size into a signed displacement without integer wrapping.
    fn page_delta(page_rows: usize) -> isize {
        isize::try_from(page_rows.max(1)).unwrap_or(isize::MAX)
    }
}
