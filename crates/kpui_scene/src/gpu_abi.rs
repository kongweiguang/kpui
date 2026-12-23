// @author kongweiguang

//! Frozen frame-upload ABI and checked dense remapping for full-width scene IDs.

use crate::planner::SceneError;
use crate::retained::{ClipTable, TransformTable};
use kpui_types::{ClipId, Color, TransformId};
use std::collections::HashMap;
use std::mem::{align_of, size_of};

/// Shared 48-byte rounded-rectangle and border upload instance.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuadInstance {
    /// Physical-pixel origin followed by width and height.
    pub bounds: [f32; 4],
    pub corner_radii_q2: [u16; 4],
    pub border_widths_q2: [u16; 4],
    pub bg_color_a: u32,
    pub bg_color_b: u32,
    pub border_color: u32,
    pub xform_and_clip: u32,
}

impl QuadInstance {
    /// Constructs an unrounded, borderless premultiplied rectangle in physical pixels.
    #[must_use]
    pub const fn solid_rect(bounds: [f32; 4], color: Color) -> Self {
        Self {
            bounds,
            corner_radii_q2: [0; 4],
            border_widths_q2: [0; 4],
            bg_color_a: color.0,
            bg_color_b: color.0,
            border_color: 0,
            xform_and_clip: 0,
        }
    }
}

/// Shared 32-byte frame-prepared glyph upload instance.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphInstance {
    pub pos: [f32; 2],
    pub size: [u16; 2],
    pub atlas_uv: [u16; 2],
    pub color: u32,
    pub atlas_page_and_flags: u32,
    pub xform_and_clip: u32,
    pub reserved: u32,
}

/// Shared 48-byte frame-prepared color sprite upload instance.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpriteInstance {
    pub bounds: [f32; 4],
    pub atlas_uv: [f32; 4],
    pub tint: u32,
    pub asset_page_and_flags: u32,
    pub xform_and_clip: u32,
    pub reserved: u32,
}

/// Frame-local ID lookup tables for one draw segment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DrawSegment {
    /// Full-width transform IDs in local-index order.
    pub transform_ids: Vec<TransformId>,
    /// Full-width clip IDs in local-index order.
    pub clip_ids: Vec<ClipId>,
}

/// Dense transform and clip indices packed into a frame instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemappedIds {
    /// Segment containing the local indices.
    pub segment: u32,
    /// Dense transform index in `0..=u16::MAX`.
    pub local_transform: u16,
    /// Dense clip index in `0..=16_383`.
    pub local_clip: u16,
    /// Packed transform and clip indices; mode bits remain zero.
    pub packed: u32,
}

/// Checked per-frame dense remapper with segment rollover instead of modulo truncation.
#[derive(Clone, Debug)]
pub struct FrameRemapper {
    segments: Vec<DrawSegment>,
    transform_map: HashMap<TransformId, u16>,
    clip_map: HashMap<ClipId, u16>,
}

impl Default for FrameRemapper {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameRemapper {
    const TRANSFORM_CAPACITY: usize = 1 << 16;
    const CLIP_CAPACITY: usize = 1 << 14;

    /// Creates a remapper with one empty constant segment.
    #[must_use]
    pub fn new() -> Self {
        Self {
            segments: vec![DrawSegment::default()],
            transform_map: HashMap::new(),
            clip_map: HashMap::new(),
        }
    }

    /// Maps validated full-width IDs and opens a new segment before either local field can overflow.
    pub fn map(
        &mut self,
        transform: TransformId,
        clip: ClipId,
        transforms: &TransformTable,
        clips: &ClipTable,
    ) -> Result<RemappedIds, SceneError> {
        if !transforms.contains(transform) {
            return Err(SceneError::InvalidTransformId(transform));
        }
        if !clips.contains(clip) {
            return Err(SceneError::InvalidClipId(clip));
        }
        self.open_if_full(transform, clip)?;
        let local_transform = self.map_transform(transform)?;
        let local_clip = self.map_clip(clip)?;
        let segment =
            u32::try_from(self.segments.len() - 1).map_err(|_| SceneError::TooManyDrawSegments)?;
        Ok(RemappedIds {
            segment,
            local_transform,
            local_clip,
            packed: u32::from(local_transform) | (u32::from(local_clip) << 16),
        })
    }

    /// Returns the lookup tables in segment order for upload by the render backend.
    #[must_use]
    pub fn segments(&self) -> &[DrawSegment] {
        &self.segments
    }

    fn open_if_full(&mut self, transform: TransformId, clip: ClipId) -> Result<(), SceneError> {
        let transform_full = !self.transform_map.contains_key(&transform)
            && self.transform_map.len() >= Self::TRANSFORM_CAPACITY;
        let clip_full =
            !self.clip_map.contains_key(&clip) && self.clip_map.len() >= Self::CLIP_CAPACITY;
        if transform_full || clip_full {
            self.segments.push(DrawSegment::default());
            self.transform_map.clear();
            self.clip_map.clear();
        }
        if self.segments.is_empty() {
            self.segments.push(DrawSegment::default());
        }
        Ok(())
    }

    fn map_transform(&mut self, id: TransformId) -> Result<u16, SceneError> {
        if let Some(&local) = self.transform_map.get(&id) {
            return Ok(local);
        }
        let local = u16::try_from(self.transform_map.len())
            .map_err(|_| SceneError::TransformSegmentOverflow)?;
        self.transform_map.insert(id, local);
        self.segments
            .last_mut()
            .ok_or(SceneError::TooManyDrawSegments)?
            .transform_ids
            .push(id);
        Ok(local)
    }

    fn map_clip(&mut self, id: ClipId) -> Result<u16, SceneError> {
        if let Some(&local) = self.clip_map.get(&id) {
            return Ok(local);
        }
        let local =
            u16::try_from(self.clip_map.len()).map_err(|_| SceneError::ClipSegmentOverflow)?;
        if usize::from(local) >= Self::CLIP_CAPACITY {
            return Err(SceneError::ClipSegmentOverflow);
        }
        self.clip_map.insert(id, local);
        self.segments
            .last_mut()
            .ok_or(SceneError::TooManyDrawSegments)?
            .clip_ids
            .push(id);
        Ok(local)
    }
}

const _: () = {
    assert!(size_of::<QuadInstance>() == 48);
    assert!(align_of::<QuadInstance>() == 4);
    assert!(size_of::<GlyphInstance>() == 32);
    assert!(align_of::<GlyphInstance>() == 4);
    assert!(size_of::<SpriteInstance>() == 48);
    assert!(align_of::<SpriteInstance>() == 4);
    assert!(size_of::<crate::retained::RetainedGlyph>() == 32);
    assert!(align_of::<crate::retained::RetainedGlyph>() == 8);
};
