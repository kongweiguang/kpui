// @author kongweiguang

//! On-demand paged glyph atlas with immediate page pinning and generation-checked chunk reuse.

mod dirty;
mod packing;
mod resolve;
#[cfg(test)]
mod tests;
mod types;

pub use dirty::{
    AtlasPageState, AtlasUploadRect, DirtyAtlasRegions, DirtyAtlasSnapshot,
    MAX_ATLAS_STAGING_BYTES, MAX_DIRTY_ATLAS_RECTS,
};
pub use types::{
    ATLAS_PAGE_SIDE, AtlasError, AtlasPageFormat, AtlasPageId, COLOR_PAGE_BYTES, GlyphLocation,
    GlyphMode, R8_PAGE_BYTES,
};

use crate::{GpuResourceLedger, ResourceLease};
use packing::planned_pack;
use types::{GlyphMap, Page, PageKind, PageSlot};

/// Paged glyph atlas. Each successful resolution pins its physical page before the next miss can evict it.
#[derive(Debug)]
pub struct GlyphAtlas<'a> {
    ledger: &'a GpuResourceLedger,
    budget_bytes: u64,
    allocated_bytes: u64,
    coverage_bytes: u64,
    color_bytes: u64,
    next_page_id: Option<u32>,
    tick: u64,
    pages: Vec<PageSlot>,
    glyphs: GlyphMap,
    seen_pages: Vec<AtlasPageId>,
}

impl<'a> GlyphAtlas<'a> {
    /// Creates an empty atlas with a byte budget; no page is allocated until a glyph arrives.
    #[must_use]
    pub fn new(ledger: &'a GpuResourceLedger, budget_bytes: u64) -> Self {
        Self {
            ledger,
            budget_bytes,
            allocated_bytes: 0,
            coverage_bytes: 0,
            color_bytes: 0,
            next_page_id: Some(0),
            tick: 0,
            pages: Vec::new(),
            glyphs: GlyphMap::new(),
            seen_pages: Vec::with_capacity(64),
        }
    }

    /// Total VRAM bytes assigned to pages in this atlas.
    #[must_use]
    pub const fn allocated_bytes(&self) -> u64 {
        self.allocated_bytes
    }

    /// Bytes assigned to linear R8 grayscale/ClearType pages.
    #[must_use]
    pub fn coverage_bytes(&self) -> u64 {
        self.coverage_bytes
    }

    /// Bytes assigned to premultiplied color pages; zero until the first color glyph.
    #[must_use]
    pub fn color_bytes(&self) -> u64 {
        self.color_bytes
    }

    fn find_or_create_page(
        &mut self,
        kind: PageKind,
        width: u16,
        height: u16,
    ) -> Result<(AtlasPageId, u16, u16), AtlasError> {
        for index in 0..self.pages.len() {
            let Some(page) = self.pages[index]
                .page
                .as_ref()
                .filter(|page| page.kind == kind)
            else {
                continue;
            };
            let Some((x, y, new_x, new_y, row_height)) = planned_pack(page, width, height) else {
                continue;
            };
            let page = self.pages[index]
                .page
                .as_mut()
                .ok_or(AtlasError::InvalidBitmap)?;
            page.cursor_x = new_x;
            page.cursor_y = new_y;
            page.row_height = row_height;
            return Ok((
                AtlasPageId(u32::try_from(index).map_err(|_| AtlasError::IdentifierExhausted)?),
                x,
                y,
            ));
        }
        let page_bytes = if kind == PageKind::Color {
            COLOR_PAGE_BYTES
        } else {
            R8_PAGE_BYTES
        };
        self.make_room(page_bytes)?;
        let resource = self.ledger.allocate(page_bytes)?;
        let page_id = self.insert_page(kind, resource, page_bytes)?;
        let page = self.page_mut(page_id).ok_or(AtlasError::InvalidBitmap)?;
        let (x, y, new_x, new_y, row_height) =
            planned_pack(page, width, height).ok_or(AtlasError::GlyphTooLarge)?;
        page.cursor_x = new_x;
        page.cursor_y = new_y;
        page.row_height = row_height;
        Ok((page_id, x, y))
    }

    fn make_room(&mut self, requested: u64) -> Result<(), AtlasError> {
        if requested > self.budget_bytes {
            return Err(AtlasError::BudgetExhausted);
        }
        while self
            .allocated_bytes
            .checked_add(requested)
            .ok_or(AtlasError::BudgetExhausted)?
            > self.budget_bytes
        {
            let candidate = self
                .pages
                .iter()
                .enumerate()
                .filter_map(|(index, slot)| {
                    slot.page
                        .as_ref()
                        .filter(|page| self.ledger.is_evictable(page.lease.id()))
                        .map(|page| (index, page.last_used))
                })
                .min_by_key(|(_, used)| *used);
            let Some((index, _)) = candidate else {
                return Err(if self.pages.iter().any(|slot| slot.page.is_some()) {
                    AtlasError::AllPagesPinned
                } else {
                    AtlasError::BudgetExhausted
                });
            };
            self.evict_page(index)?;
        }
        Ok(())
    }

    fn evict_page(&mut self, index: usize) -> Result<(), AtlasError> {
        let id = AtlasPageId(u32::try_from(index).map_err(|_| AtlasError::IdentifierExhausted)?);
        let Some(next_generation) = self.pages[index].generation.checked_add(1) else {
            return Err(AtlasError::IdentifierExhausted);
        };
        let page = self
            .pages
            .get_mut(index)
            .and_then(|slot| slot.page.take())
            .ok_or(AtlasError::InvalidBitmap)?;
        if !self.ledger.is_evictable(page.lease.id()) {
            self.pages[index].page = Some(page);
            return Err(AtlasError::AllPagesPinned);
        }
        let page_bytes = if page.kind == PageKind::Color {
            COLOR_PAGE_BYTES
        } else {
            R8_PAGE_BYTES
        };
        let remaining = self
            .allocated_bytes
            .checked_sub(page_bytes)
            .ok_or(AtlasError::InvalidBitmap)?;
        let new_coverage = if page.kind == PageKind::Coverage {
            self.coverage_bytes
                .checked_sub(page_bytes)
                .ok_or(AtlasError::InvalidBitmap)?
        } else {
            self.coverage_bytes
        };
        let new_color = if page.kind == PageKind::Color {
            self.color_bytes
                .checked_sub(page_bytes)
                .ok_or(AtlasError::InvalidBitmap)?
        } else {
            self.color_bytes
        };
        let Page {
            kind,
            lease,
            bytes,
            state,
            staging,
            cursor_x,
            cursor_y,
            row_height,
            last_used,
        } = page;
        match self.ledger.request_retire(lease) {
            Ok(_) => {
                self.allocated_bytes = remaining;
                self.coverage_bytes = new_coverage;
                self.color_bytes = new_color;
                self.pages[index].generation = next_generation;
                self.pages[index].retired = next_generation == u64::MAX;
                self.glyphs.retain(|_, entry| entry.location.page_id != id);
                Ok(())
            }
            Err(failure) => {
                self.pages[index].page = Some(Page {
                    kind,
                    lease: failure.lease,
                    bytes,
                    state,
                    staging,
                    cursor_x,
                    cursor_y,
                    row_height,
                    last_used,
                });
                Err(AtlasError::Ledger(failure.error))
            }
        }
    }

    fn insert_page(
        &mut self,
        kind: PageKind,
        lease: ResourceLease,
        bytes: u64,
    ) -> Result<AtlasPageId, AtlasError> {
        let index = if let Some(index) = self
            .pages
            .iter()
            .position(|slot| slot.page.is_none() && !slot.retired)
        {
            index
        } else {
            let Some(index) = self.next_page_id else {
                let _ = self.ledger.retire(lease);
                return Err(AtlasError::IdentifierExhausted);
            };
            if index as usize != self.pages.len() {
                let _ = self.ledger.retire(lease);
                return Err(AtlasError::IdentifierExhausted);
            }
            self.pages.push(PageSlot {
                generation: 0,
                retired: false,
                page: None,
            });
            self.next_page_id = index.checked_add(1);
            index as usize
        };
        let generation = if self.pages[index].generation == 0 {
            1
        } else {
            self.pages[index].generation
        };
        let Some(allocated) = self.allocated_bytes.checked_add(bytes) else {
            let _ = self.ledger.retire(lease);
            return Err(AtlasError::BudgetExhausted);
        };
        let (coverage_bytes, color_bytes) = if kind == PageKind::Coverage {
            let Some(total) = self.coverage_bytes.checked_add(bytes) else {
                let _ = self.ledger.retire(lease);
                return Err(AtlasError::BudgetExhausted);
            };
            (total, self.color_bytes)
        } else {
            let Some(total) = self.color_bytes.checked_add(bytes) else {
                let _ = self.ledger.retire(lease);
                return Err(AtlasError::BudgetExhausted);
            };
            (self.coverage_bytes, total)
        };
        self.pages[index].generation = generation;
        self.pages[index].page = Some(Page {
            kind,
            lease,
            bytes,
            state: AtlasPageState::new(generation),
            staging: Vec::new(),
            cursor_x: 0,
            cursor_y: 0,
            row_height: 0,
            last_used: self.tick,
        });
        self.allocated_bytes = allocated;
        self.coverage_bytes = coverage_bytes;
        self.color_bytes = color_bytes;
        Ok(AtlasPageId(
            u32::try_from(index).map_err(|_| AtlasError::IdentifierExhausted)?,
        ))
    }

    fn location_is_current(&self, location: GlyphLocation) -> bool {
        location.device_generation == self.ledger.device_generation()
            && self
                .pages
                .get(location.page_id.0 as usize)
                .is_some_and(|slot| {
                    slot.generation == location.page_generation
                        && slot.page.as_ref().is_some_and(|page| {
                            page.state.page_generation() == location.page_generation
                        })
                })
    }

    /// Returns the page's content and upload revisions for diagnostics or incremental upload.
    #[must_use]
    pub fn page_state(&self, id: AtlasPageId) -> Option<&AtlasPageState> {
        self.page(id).map(|page| &page.state)
    }

    /// Returns bounded staged glyph bytes referenced by an upload snapshot.
    #[must_use]
    pub fn upload_staging(&self, id: AtlasPageId) -> Option<&[u8]> {
        self.page(id).map(|page| page.staging.as_slice())
    }

    /// Commits a dirty snapshot after its upload command has entered the ordered GPU queue.
    pub fn mark_upload_enqueued(&mut self, id: AtlasPageId, snapshot: DirtyAtlasSnapshot) -> bool {
        let Some(page) = self.page_mut(id) else {
            return false;
        };
        let Some(released) = page.state.mark_upload_enqueued(snapshot) else {
            return false;
        };
        if released >= page.staging.len() {
            page.staging.clear();
        } else if released > 0 {
            let remaining = page.staging.len() - released;
            page.staging.copy_within(released.., 0);
            page.staging.truncate(remaining);
        }
        if page.state.dirty_regions().is_empty() {
            page.staging.clear();
        }
        true
    }

    fn page(&self, id: AtlasPageId) -> Option<&Page> {
        self.pages.get(id.0 as usize)?.page.as_ref()
    }
    fn page_mut(&mut self, id: AtlasPageId) -> Option<&mut Page> {
        self.pages.get_mut(id.0 as usize)?.page.as_mut()
    }
}
