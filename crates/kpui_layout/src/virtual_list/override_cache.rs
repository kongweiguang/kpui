// @author kongweiguang

//! Fixed 240-page measured-height cache with an intrusive LRU and visible-page pins.

use core::mem::{align_of, size_of};

pub(crate) const MAX_OVERRIDE_PAGES: usize = 240;
const NIL: u32 = u32::MAX;

/// Exact 1,064-byte per-block measured-height page.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct OverridePage {
    heights: [f32; 256],
    measured_mask: [u64; 4],
    base_unmeasured_height: f32,
    width_epoch: u32,
}

impl OverridePage {
    /// Creates an unused page that cannot be confused with any live width epoch.
    const fn empty() -> Self {
        Self {
            heights: [0.0; 256],
            measured_mask: [0; 4],
            base_unmeasured_height: 0.0,
            width_epoch: 0,
        }
    }

    /// Creates a fresh live page for its owning block and current width epoch.
    const fn for_owner(base_height: f32, width_epoch: u32) -> Self {
        Self {
            heights: [base_height; 256],
            measured_mask: [0; 4],
            base_unmeasured_height: base_height,
            width_epoch,
        }
    }

    /// Tests the measured bit for one row offset.
    fn is_measured(&self, offset: usize) -> bool {
        self.measured_mask
            .get(offset / 64)
            .is_some_and(|word| word & (1u64 << (offset % 64)) != 0)
    }

    /// Changes one measured bit and returns its previous height when it was present.
    fn set_height(&mut self, offset: usize, height: f32) -> Option<f32> {
        let word = self.measured_mask.get_mut(offset / 64)?;
        let mask = 1u64 << (offset % 64);
        let was_measured = *word & mask != 0;
        let previous = was_measured.then(|| self.heights[offset]);
        *word |= mask;
        self.heights[offset] = height;
        previous
    }

    /// Returns a measured row height without exposing the page's backing arrays.
    fn height(&self, offset: usize) -> Option<f32> {
        self.is_measured(offset).then(|| self.heights[offset])
    }

    /// Counts measured bits across the four fixed mask words.
    fn measured_count(&self) -> u16 {
        self.measured_mask
            .iter()
            .map(|word| word.count_ones() as u16)
            .sum()
    }
}

/// A fixed-capacity height page pool; pin bits and owners are inline in the controller object.
#[derive(Debug)]
pub(crate) struct OverrideCache {
    pages: Box<[OverridePage]>,
    links: Box<[[u32; 2]; MAX_OVERRIDE_PAGES]>,
    owners: [u32; MAX_OVERRIDE_PAGES],
    pinned: [u64; 4],
    head: u32,
    tail: u32,
}

impl Default for OverrideCache {
    /// Allocates the exact page and link pools once; no growth capacity is retained.
    fn default() -> Self {
        Self {
            pages: vec![OverridePage::empty(); MAX_OVERRIDE_PAGES].into_boxed_slice(),
            links: Box::new([[NIL; 2]; MAX_OVERRIDE_PAGES]),
            owners: [NIL; MAX_OVERRIDE_PAGES],
            pinned: [0; 4],
            head: NIL,
            tail: NIL,
        }
    }
}

impl OverrideCache {
    /// Acquires an existing or new page and reports the owner whose page was evicted.
    pub(crate) fn acquire(
        &mut self,
        owner_row_start: u32,
        base_height: f32,
        width_epoch: u32,
    ) -> Option<(u32, Option<u32>)> {
        let free = self.pages.iter().position(|page| page.width_epoch == 0);
        let selected = free.or_else(|| self.find_unpinned_lru())?;
        let evicted = (self.owners[selected] != NIL).then_some(self.owners[selected]);
        if evicted.is_some() {
            self.unlink(selected as u32);
        }
        self.pages[selected] = OverridePage::for_owner(base_height, width_epoch);
        self.owners[selected] = owner_row_start;
        self.link_front(selected as u32);
        Some((selected as u32, evicted))
    }

    /// Marks the currently visible page set as non-evictable for the next realization pass.
    pub(crate) fn pin_pages(&mut self, page_ids: impl IntoIterator<Item = u32>) {
        self.pinned = [0; 4];
        for page in page_ids {
            let index = page as usize;
            if index < MAX_OVERRIDE_PAGES {
                self.pinned[index / 64] |= 1u64 << (index % 64);
            }
        }
    }

    /// Reads a measured height without changing LRU order for prefix-only queries.
    pub(crate) fn peek_height(&self, page: u32, offset: usize, width_epoch: u32) -> Option<f32> {
        let index = usize::try_from(page).ok()?;
        let value = self.pages.get(index)?;
        (value.width_epoch == width_epoch)
            .then(|| value.height(offset))
            .flatten()
    }

    /// Stores one row measurement and reports the previous measured value, if any.
    pub(crate) fn set_height(
        &mut self,
        page: u32,
        offset: usize,
        height: f32,
    ) -> Option<Option<f32>> {
        let index = usize::try_from(page).ok()?;
        let old = self.pages.get_mut(index)?.set_height(offset, height);
        self.touch(page);
        Some(old)
    }

    /// Returns the page's current number of measured row overrides.
    pub(crate) fn measured_count(&self, page: u32) -> Option<u16> {
        let index = usize::try_from(page).ok()?;
        let value = self.pages.get(index)?;
        (value.width_epoch != 0).then(|| value.measured_count())
    }

    /// Resets all entries while retaining the two exact fixed backing allocations.
    pub(crate) fn clear(&mut self) {
        self.pages.fill(OverridePage::empty());
        self.links.fill([NIL; 2]);
        self.owners.fill(NIL);
        self.pinned = [0; 4];
        self.head = NIL;
        self.tail = NIL;
    }

    /// Returns the exact 255,360-byte page array plus 1,920-byte link array allocation.
    pub(crate) const fn allocated_bytes() -> usize {
        size_of::<[OverridePage; MAX_OVERRIDE_PAGES]>()
            + size_of::<[[u32; 2]; MAX_OVERRIDE_PAGES]>()
    }

    /// Returns the number of active override pages.
    pub(crate) fn active_pages(&self) -> usize {
        self.pages
            .iter()
            .filter(|page| page.width_epoch != 0)
            .count()
    }

    /// Returns the least-recent unpinned page, if one exists.
    fn find_unpinned_lru(&self) -> Option<usize> {
        let mut candidate = self.tail;
        while candidate != NIL {
            let index = usize::try_from(candidate).ok()?;
            if self.pinned[index / 64] & (1u64 << (index % 64)) == 0 {
                return Some(index);
            }
            candidate = self.links.get(index)?.first().copied()?;
        }
        None
    }

    /// Moves a live page to the front of the intrusive LRU chain.
    fn touch(&mut self, page: u32) {
        if page != self.head {
            self.unlink(page);
            self.link_front(page);
        }
    }

    /// Inserts a page at the most-recent end of the LRU chain.
    fn link_front(&mut self, page: u32) {
        let index = page as usize;
        self.links[index] = [NIL, self.head];
        if self.head == NIL {
            self.tail = page;
        } else {
            self.links[self.head as usize][0] = page;
        }
        self.head = page;
    }

    /// Removes one page from its current position in the intrusive LRU chain.
    fn unlink(&mut self, page: u32) {
        let index = page as usize;
        let [previous, next] = self.links[index];
        if previous == NIL {
            self.head = next;
        } else {
            self.links[previous as usize][1] = next;
        }
        if next == NIL {
            self.tail = previous;
        } else {
            self.links[next as usize][0] = previous;
        }
        self.links[index] = [NIL; 2];
    }
}

const _: () = {
    assert!(size_of::<OverridePage>() == 1_064);
    assert!(align_of::<OverridePage>() == 8);
    assert!(OverrideCache::allocated_bytes() == 257_280);
    assert!(OverrideCache::allocated_bytes() < 262_144);
};
