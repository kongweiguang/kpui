// @author kongweiguang

//! Fixed-capacity atlas damage snapshots and exact texture sub-region offsets.

use super::types::{ATLAS_PAGE_SIDE, AtlasPageFormat};

/// Maximum number of independently staged rectangles before a full-page rebuild is required.
pub const MAX_DIRTY_ATLAS_RECTS: usize = 8;
/// Upper bound for staged glyph bytes retained per atlas page between upload batches.
pub const MAX_ATLAS_STAGING_BYTES: usize = 1024 * 1024;

/// Exact source and destination layout for one `UpdateSubresource` box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AtlasUploadRect {
    x: u16,
    y: u16,
    width: u16,
    height: u16,
    source_offset_bytes: usize,
    texture_offset_bytes: usize,
    row_pitch_bytes: usize,
}

impl AtlasUploadRect {
    /// Returns the left texture coordinate in stored texels.
    #[must_use]
    pub const fn x(self) -> u16 {
        self.x
    }

    /// Returns the top texture coordinate in pixels.
    #[must_use]
    pub const fn y(self) -> u16 {
        self.y
    }

    /// Returns the stored width; ClearType widths already include the three channels.
    #[must_use]
    pub const fn width(self) -> u16 {
        self.width
    }

    /// Returns the number of rows in the upload box.
    #[must_use]
    pub const fn height(self) -> u16 {
        self.height
    }

    /// Returns the first staged source byte for this rectangle.
    #[must_use]
    pub const fn source_offset_bytes(self) -> usize {
        self.source_offset_bytes
    }

    /// Returns the byte offset of the first destination texel in the full texture layout.
    #[must_use]
    pub const fn texture_offset_bytes(self) -> usize {
        self.texture_offset_bytes
    }

    /// Returns the tightly packed source row pitch for the sub-region.
    #[must_use]
    pub const fn row_pitch_bytes(self) -> usize {
        self.row_pitch_bytes
    }

    pub(super) fn new(
        x: u16,
        y: u16,
        width: u16,
        height: u16,
        source_offset_bytes: usize,
        format: AtlasPageFormat,
    ) -> Self {
        let bytes_per_texel = match format {
            AtlasPageFormat::R8Unorm => 1usize,
            AtlasPageFormat::Rgba8UnormPremultipliedSrgb => 4usize,
        };
        Self {
            x,
            y,
            width,
            height,
            source_offset_bytes,
            texture_offset_bytes: (usize::from(y) * usize::from(ATLAS_PAGE_SIDE) + usize::from(x))
                * bytes_per_texel,
            row_pitch_bytes: usize::from(width) * bytes_per_texel,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DirtyEntry {
    rect: AtlasUploadRect,
    revision: u64,
}

/// Copyable upload view captured before commands are queued.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirtyAtlasSnapshot {
    page_generation: u64,
    content_revision: u64,
    count: u8,
    regions: [Option<DirtyEntry>; MAX_DIRTY_ATLAS_RECTS],
    full_page: bool,
}

impl DirtyAtlasSnapshot {
    /// Returns the page generation that owns this snapshot.
    #[must_use]
    pub const fn page_generation(self) -> u64 {
        self.page_generation
    }

    /// Returns the newest content revision represented by the snapshot.
    #[must_use]
    pub const fn content_revision(self) -> u64 {
        self.content_revision
    }

    /// Returns whether upload must rebuild the complete texture from authoritative glyph sources.
    #[must_use]
    pub const fn requires_full_page(self) -> bool {
        self.full_page
    }

    /// Iterates the exact queued sub-region descriptors in stable append order.
    pub fn regions(&self) -> impl Iterator<Item = AtlasUploadRect> + '_ {
        self.regions
            .iter()
            .take(usize::from(self.count))
            .filter_map(|entry| entry.as_ref().map(|dirty| dirty.rect))
    }
}

/// Fixed-capacity dirty rectangle queue with revision-aware concurrent snapshot completion.
#[derive(Clone, Debug)]
pub struct DirtyAtlasRegions {
    regions: [Option<DirtyEntry>; MAX_DIRTY_ATLAS_RECTS],
    count: u8,
    overflow_full_page: bool,
    overflow_revision: u64,
    latest_revision: u64,
    uploaded_revision: u64,
}

impl Default for DirtyAtlasRegions {
    fn default() -> Self {
        Self::new()
    }
}

impl DirtyAtlasRegions {
    /// Creates an empty fixed-capacity dirty region queue.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            regions: [None; MAX_DIRTY_ATLAS_RECTS],
            count: 0,
            overflow_full_page: false,
            overflow_revision: 0,
            latest_revision: 0,
            uploaded_revision: 0,
        }
    }

    /// Returns the latest content revision recorded in this queue.
    #[must_use]
    pub const fn latest_revision(&self) -> u64 {
        self.latest_revision
    }

    /// Returns the newest revision whose upload command was enqueued.
    #[must_use]
    pub const fn uploaded_revision(&self) -> u64 {
        self.uploaded_revision
    }

    /// Returns whether the pending set has overflowed and needs a complete page rebuild.
    #[must_use]
    pub const fn requires_full_page(&self) -> bool {
        self.overflow_full_page
    }

    /// Returns the number of retained exact rectangles, capped at eight.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.count as usize
    }

    /// Returns whether no partial or full-page upload is pending.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.count == 0 && !self.overflow_full_page
    }

    pub(super) fn record(&mut self, revision: u64, rect: AtlasUploadRect) {
        self.latest_revision = revision;
        if self.overflow_full_page {
            self.overflow_revision = revision;
            return;
        }
        if usize::from(self.count) == MAX_DIRTY_ATLAS_RECTS {
            self.overflow_full_page = true;
            self.overflow_revision = revision;
            return;
        }
        let index = usize::from(self.count);
        self.regions[index] = Some(DirtyEntry { rect, revision });
        self.count = self.count.saturating_add(1);
    }

    pub(super) fn require_full_page(&mut self, revision: u64) {
        self.latest_revision = revision;
        self.overflow_full_page = true;
        self.overflow_revision = revision;
    }

    /// Captures the current upload obligation without advancing its completion watermark.
    #[must_use]
    pub fn snapshot(&self, page_generation: u64) -> DirtyAtlasSnapshot {
        DirtyAtlasSnapshot {
            page_generation,
            content_revision: self.latest_revision,
            count: self.count,
            regions: self.regions,
            full_page: self.overflow_full_page,
        }
    }

    /// Advances `uploaded_revision` after command enqueue and preserves newer arrivals.
    pub fn mark_enqueued(
        &mut self,
        page_generation: u64,
        snapshot: DirtyAtlasSnapshot,
    ) -> Option<usize> {
        if page_generation != snapshot.page_generation
            || snapshot.content_revision < self.uploaded_revision
            || snapshot.content_revision > self.latest_revision
        {
            return None;
        }
        self.uploaded_revision = snapshot.content_revision;
        let mut kept = [None; MAX_DIRTY_ATLAS_RECTS];
        let mut next_count = 0usize;
        let mut released_source_bytes = 0usize;
        for entry in self.regions.iter().flatten() {
            if entry.revision <= snapshot.content_revision {
                let source_end = entry.rect.source_offset_bytes.saturating_add(
                    entry
                        .rect
                        .row_pitch_bytes
                        .saturating_mul(usize::from(entry.rect.height)),
                );
                released_source_bytes = released_source_bytes.max(source_end);
            } else {
                let mut retained = *entry;
                retained.rect.source_offset_bytes = retained
                    .rect
                    .source_offset_bytes
                    .saturating_sub(released_source_bytes);
                kept[next_count] = Some(retained);
                next_count += 1;
            }
        }
        self.regions = kept;
        self.count = u8::try_from(next_count).unwrap_or(u8::MAX);
        if self.overflow_full_page && self.overflow_revision <= snapshot.content_revision {
            self.overflow_full_page = false;
            self.overflow_revision = 0;
        }
        Some(released_source_bytes)
    }
}

/// Atlas identity revisions and pending upload obligations for one physical page.
#[derive(Clone, Debug)]
pub struct AtlasPageState {
    page_generation: u64,
    content_revision: u64,
    uploaded_revision: u64,
    dirty: DirtyAtlasRegions,
}

impl AtlasPageState {
    /// Creates a newly allocated page whose first content revision is zero.
    #[must_use]
    pub const fn new(page_generation: u64) -> Self {
        Self {
            page_generation,
            content_revision: 0,
            uploaded_revision: 0,
            dirty: DirtyAtlasRegions::new(),
        }
    }

    /// Returns the texture allocation and occupied-region generation.
    #[must_use]
    pub const fn page_generation(&self) -> u64 {
        self.page_generation
    }

    /// Returns the revision advanced by appending glyph data into free space.
    #[must_use]
    pub const fn content_revision(&self) -> u64 {
        self.content_revision
    }

    /// Returns the last revision whose upload command was enqueued.
    #[must_use]
    pub const fn uploaded_revision(&self) -> u64 {
        self.uploaded_revision
    }

    /// Returns the fixed-capacity pending dirty region set.
    #[must_use]
    pub const fn dirty_regions(&self) -> &DirtyAtlasRegions {
        &self.dirty
    }

    pub(super) fn append_glyph(
        &mut self,
        x: u16,
        y: u16,
        width: u16,
        height: u16,
        source_offset_bytes: usize,
        format: AtlasPageFormat,
    ) -> Option<u64> {
        let revision = self.content_revision.checked_add(1)?;
        self.content_revision = revision;
        let rect = AtlasUploadRect::new(x, y, width, height, source_offset_bytes, format);
        self.dirty.record(revision, rect);
        Some(revision)
    }

    pub(super) fn require_rebuild(&mut self) -> Option<u64> {
        let revision = self.content_revision.checked_add(1)?;
        self.content_revision = revision;
        self.dirty.require_full_page(revision);
        Some(revision)
    }

    /// Returns a stable snapshot to mark complete only after upload command enqueue.
    #[must_use]
    pub fn upload_snapshot(&self) -> DirtyAtlasSnapshot {
        self.dirty.snapshot(self.page_generation)
    }

    /// Commits an enqueued upload snapshot while leaving any newer dirty revisions pending.
    pub fn mark_upload_enqueued(&mut self, snapshot: DirtyAtlasSnapshot) -> Option<usize> {
        let released = self.dirty.mark_enqueued(self.page_generation, snapshot)?;
        self.uploaded_revision = self.dirty.uploaded_revision();
        Some(released)
    }
}
