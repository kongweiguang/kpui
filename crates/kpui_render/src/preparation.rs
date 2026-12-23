// @author kongweiguang

//! Reusable, generation-checked storage for linear prepared-frame tokens.

use crate::{PinnedResourceGuard, PreparedFrame, RenderError, SubmissionId};
use core::num::NonZeroU64;
use core::sync::atomic::{AtomicU64, Ordering};
use kpui_scene::FramePlan;
use kpui_types::{Revision, SurfaceId};
use std::sync::{Arc, Mutex, MutexGuard};

static NEXT_BACKEND_ID: AtomicU64 = AtomicU64::new(1);

/// Stable identity for one render backend instance.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BackendId(NonZeroU64);

impl BackendId {
    /// Allocates a process-unique backend identity.
    #[must_use]
    pub fn fresh() -> Self {
        let raw = NEXT_BACKEND_ID.fetch_add(1, Ordering::Relaxed);
        Self(NonZeroU64::new(raw).unwrap_or(NonZeroU64::MAX))
    }
}

/// Configuration identity captured when a frame is prepared for one surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetStamp {
    surface: SurfaceId,
    configuration_revision: u64,
    device_generation: crate::DeviceGeneration,
}

impl TargetStamp {
    /// Creates a surface configuration stamp for prepare-to-submit validation.
    #[must_use]
    pub const fn new(
        surface: SurfaceId,
        configuration_revision: u64,
        device_generation: crate::DeviceGeneration,
    ) -> Self {
        Self {
            surface,
            configuration_revision,
            device_generation,
        }
    }

    /// Returns the stamped physical surface.
    #[must_use]
    pub const fn surface(self) -> SurfaceId {
        self.surface
    }

    /// Returns the surface configuration revision.
    #[must_use]
    pub const fn configuration_revision(self) -> u64 {
        self.configuration_revision
    }

    /// Returns the graphics device generation.
    #[must_use]
    pub const fn device_generation(self) -> crate::DeviceGeneration {
        self.device_generation
    }
}

/// Move-only authentication for one occupied preparation slot.
#[must_use]
#[derive(Debug, PartialEq, Eq)]
pub struct PreparedToken {
    backend_id: BackendId,
    device_generation: crate::DeviceGeneration,
    slot: u32,
    slot_generation: u64,
    frame_revision: Revision,
    target_stamp: TargetStamp,
}

impl PreparedToken {
    /// Returns the backend that issued this token.
    #[must_use]
    pub const fn backend_id(&self) -> BackendId {
        self.backend_id
    }

    /// Returns the device generation captured by this token.
    #[must_use]
    pub const fn device_generation(&self) -> crate::DeviceGeneration {
        self.device_generation
    }

    /// Returns the reusable preparation slot index.
    #[must_use]
    pub const fn slot(&self) -> u32 {
        self.slot
    }

    /// Returns the slot generation used to reject stale tokens.
    #[must_use]
    pub const fn slot_generation(&self) -> u64 {
        self.slot_generation
    }

    /// Returns the source frame revision.
    #[must_use]
    pub const fn frame_revision(&self) -> Revision {
        self.frame_revision
    }

    /// Returns the target configuration captured during preparation.
    #[must_use]
    pub const fn target_stamp(&self) -> TargetStamp {
        self.target_stamp
    }
}

#[derive(Debug)]
struct PreparationSlot {
    generation: u64,
    device_generation: crate::DeviceGeneration,
    occupied: bool,
    retired: bool,
    frame: FramePlan,
    upload_staging: Vec<u8>,
    completion_ids: Vec<SubmissionId>,
    max_lengths: [usize; 11],
}

#[derive(Debug)]
struct PoolState {
    slots: Vec<PreparationSlot>,
    buffer_growth_count: u64,
}

/// One-way reusable storage; slots own frame data and never own prepared tokens.
#[derive(Debug)]
pub struct PreparationPool {
    backend_id: BackendId,
    state: Mutex<PoolState>,
}

impl PreparationPool {
    /// Creates fixed reusable slots with bounded upload and completion scratch capacity.
    #[must_use]
    pub fn new(slot_count: usize) -> Arc<Self> {
        let mut slots = Vec::with_capacity(slot_count);
        for _ in 0..slot_count {
            slots.push(PreparationSlot {
                generation: 0,
                device_generation: crate::DeviceGeneration::INITIAL,
                occupied: false,
                retired: false,
                frame: FramePlan::default(),
                upload_staging: Vec::with_capacity(64 * 1024),
                completion_ids: Vec::with_capacity(64),
                max_lengths: [0; 11],
            });
        }
        Arc::new(Self {
            backend_id: BackendId::fresh(),
            state: Mutex::new(PoolState {
                slots,
                buffer_growth_count: 0,
            }),
        })
    }

    /// Returns the identity used to reject prepared frames from other backends.
    #[must_use]
    pub const fn backend_id(&self) -> BackendId {
        self.backend_id
    }

    /// Returns the number of currently occupied preparation slots.
    #[must_use]
    pub fn active_slots(&self) -> usize {
        self.lock()
            .slots
            .iter()
            .filter(|slot| slot.occupied)
            .count()
    }

    /// Returns observed high-water growth events for reusable frame-side vectors.
    #[must_use]
    pub fn buffer_growth_count(&self) -> u64 {
        self.lock().buffer_growth_count
    }

    /// Copies a plan into an idle reusable slot and transfers its resource pins to a linear token.
    pub fn prepare(
        self: &Arc<Self>,
        frame: &FramePlan,
        target_stamp: TargetStamp,
        op_count: u32,
        pinned_guards: Vec<PinnedResourceGuard>,
    ) -> Result<PreparedFrame, RenderError> {
        let mut state = self.lock();
        let (slot_index, generation, revision, grew) = {
            let Some((index, slot)) = state
                .slots
                .iter_mut()
                .enumerate()
                .find(|(_, slot)| !slot.occupied && !slot.retired)
            else {
                return Err(RenderError::ExtensionFailed(
                    "D3D11 preparation slots are exhausted",
                ));
            };
            let slot_index = u32::try_from(index).map_err(|_| RenderError::LedgerOverflow)?;
            let Some(next_generation) = slot.generation.checked_add(1) else {
                slot.retired = true;
                return Err(RenderError::LedgerOverflow);
            };
            let lengths = frame_lengths(frame);
            let mut grew = lengths
                .iter()
                .zip(slot.max_lengths)
                .any(|(length, maximum)| *length > maximum);
            slot.frame.clone_from(frame);
            slot.max_lengths = lengths;
            let previous_capacity = slot.upload_staging.capacity();
            slot.upload_staging.clear();
            encode_plan_uploads(&slot.frame, &mut slot.upload_staging)?;
            grew |= slot.upload_staging.capacity() > previous_capacity;
            slot.generation = next_generation;
            slot.device_generation = target_stamp.device_generation;
            slot.occupied = true;
            (slot_index, next_generation, frame.revision(), grew)
        };
        if grew {
            state.buffer_growth_count = state.buffer_growth_count.saturating_add(1);
        }
        let token = PreparedToken {
            backend_id: self.backend_id,
            device_generation: target_stamp.device_generation,
            slot: slot_index,
            slot_generation: generation,
            frame_revision: revision,
            target_stamp,
        };
        Ok(PreparedFrame::from_pool(
            Arc::clone(self),
            token,
            op_count,
            pinned_guards,
        ))
    }

    /// Returns the byte count encoded in this slot's reusable upload staging buffer.
    pub fn staged_upload_len(&self, token: &PreparedToken) -> Result<usize, RenderError> {
        let state = self.lock();
        let Some(slot) = state.slots.get(token.slot as usize) else {
            return Err(RenderError::ExtensionFailed("invalid preparation slot"));
        };
        if !slot.occupied || slot.generation != token.slot_generation {
            return Err(RenderError::ExtensionFailed("stale prepared token"));
        }
        Ok(slot.upload_staging.len())
    }

    /// Reuses a slot's bounded byte buffer for backend-specific encoded uploads.
    pub fn with_upload_staging<T>(
        &self,
        token: &PreparedToken,
        encode: impl FnOnce(&mut Vec<u8>) -> Result<T, RenderError>,
    ) -> Result<T, RenderError> {
        let mut state = self.lock();
        let Some(slot) = state.slots.get_mut(token.slot as usize) else {
            return Err(RenderError::ExtensionFailed("invalid preparation slot"));
        };
        if !slot.occupied || slot.generation != token.slot_generation {
            return Err(RenderError::ExtensionFailed("stale prepared token"));
        }
        slot.upload_staging.clear();
        encode(&mut slot.upload_staging)
    }

    /// Reuses a slot's completion ID scratch without creating a per-frame collection.
    pub fn with_completion_ids<T>(
        &self,
        token: &PreparedToken,
        complete: impl FnOnce(&mut Vec<SubmissionId>) -> T,
    ) -> Result<T, RenderError> {
        let mut state = self.lock();
        let Some(slot) = state.slots.get_mut(token.slot as usize) else {
            return Err(RenderError::ExtensionFailed("invalid preparation slot"));
        };
        if !slot.occupied || slot.generation != token.slot_generation {
            return Err(RenderError::ExtensionFailed("stale prepared token"));
        }
        Ok(complete(&mut slot.completion_ids))
    }

    fn lock(&self) -> MutexGuard<'_, PoolState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn with_frame<T>(
        &self,
        token: &PreparedToken,
        action: impl FnOnce(&FramePlan) -> T,
    ) -> Result<T, RenderError> {
        let state = self.lock();
        let Some(slot) = state.slots.get(token.slot as usize) else {
            return Err(RenderError::ExtensionFailed("invalid preparation slot"));
        };
        if !slot.occupied
            || slot.generation != token.slot_generation
            || slot.device_generation != token.device_generation
        {
            return Err(RenderError::ExtensionFailed("stale prepared token"));
        }
        Ok(action(&slot.frame))
    }

    fn release(&self, token: &PreparedToken) {
        let mut state = self.lock();
        if let Some(slot) = state.slots.get_mut(token.slot as usize)
            && slot.occupied
            && slot.generation == token.slot_generation
            && slot.device_generation == token.device_generation
            && slot.generation != 0
        {
            slot.occupied = false;
            slot.upload_staging.clear();
            slot.completion_ids.clear();
        }
    }
}

fn encode_plan_uploads(frame: &FramePlan, bytes: &mut Vec<u8>) -> Result<(), RenderError> {
    let total = frame
        .quads()
        .len()
        .checked_mul(48)
        .and_then(|size| size.checked_add(frame.glyph_instances().len().checked_mul(32)?))
        .and_then(|size| size.checked_add(frame.sprite_instances().len().checked_mul(48)?))
        .ok_or(RenderError::LedgerOverflow)?;
    bytes
        .try_reserve(total)
        .map_err(|_| RenderError::ExtensionFailed("D3D11 upload staging exhausted"))?;
    for quad in frame.quads() {
        for value in quad.bounds {
            bytes.extend_from_slice(&value.to_ne_bytes());
        }
        append_pair(bytes, quad.corner_radii_q2[0], quad.corner_radii_q2[1]);
        append_pair(bytes, quad.corner_radii_q2[2], quad.corner_radii_q2[3]);
        append_pair(bytes, quad.border_widths_q2[0], quad.border_widths_q2[1]);
        append_pair(bytes, quad.border_widths_q2[2], quad.border_widths_q2[3]);
        bytes.extend_from_slice(&quad.bg_color_a.to_ne_bytes());
        bytes.extend_from_slice(&quad.bg_color_b.to_ne_bytes());
        bytes.extend_from_slice(&quad.border_color.to_ne_bytes());
        bytes.extend_from_slice(&quad.xform_and_clip.to_ne_bytes());
    }
    for glyph in frame.glyph_instances() {
        for value in glyph.pos {
            bytes.extend_from_slice(&value.to_ne_bytes());
        }
        append_pair(bytes, glyph.size[0], glyph.size[1]);
        append_pair(bytes, glyph.atlas_uv[0], glyph.atlas_uv[1]);
        bytes.extend_from_slice(&glyph.color.to_ne_bytes());
        bytes.extend_from_slice(&glyph.atlas_page_and_flags.to_ne_bytes());
        bytes.extend_from_slice(&glyph.xform_and_clip.to_ne_bytes());
        bytes.extend_from_slice(&glyph.reserved.to_ne_bytes());
    }
    for sprite in frame.sprite_instances() {
        for value in sprite.bounds.into_iter().chain(sprite.atlas_uv) {
            bytes.extend_from_slice(&value.to_ne_bytes());
        }
        bytes.extend_from_slice(&sprite.tint.to_ne_bytes());
        bytes.extend_from_slice(&sprite.asset_page_and_flags.to_ne_bytes());
        bytes.extend_from_slice(&sprite.xform_and_clip.to_ne_bytes());
        bytes.extend_from_slice(&sprite.reserved.to_ne_bytes());
    }
    Ok(())
}

fn append_pair(bytes: &mut Vec<u8>, first: u16, second: u16) {
    let packed = u32::from(first) | (u32::from(second) << 16);
    bytes.extend_from_slice(&packed.to_ne_bytes());
}

fn frame_lengths(frame: &FramePlan) -> [usize; 11] {
    [
        frame.quads().len(),
        frame.glyph_instances().len(),
        frame.sprite_instances().len(),
        frame.retained_glyphs().len(),
        frame.retained_sprites().len(),
        frame.transform_records().len(),
        frame.executable_clips().len(),
        frame.ops().len(),
        frame.draw_streams().len(),
        frame.draw_segments().len(),
        frame.damage().len(),
    ]
}

impl PreparedFrame {
    pub(crate) fn from_pool(
        pool: Arc<PreparationPool>,
        token: PreparedToken,
        op_count: u32,
        pinned_guards: Vec<PinnedResourceGuard>,
    ) -> Self {
        Self {
            revision: token.frame_revision,
            op_count,
            pinned_guards,
            ledger_inner: None,
            pool: Some(pool),
            token: Some(token),
        }
    }

    /// Returns this token's owner identity when it was created by a preparation pool.
    #[must_use]
    pub fn backend_id(&self) -> Option<BackendId> {
        self.token.as_ref().map(PreparedToken::backend_id)
    }

    /// Returns the target stamp captured during preparation.
    #[must_use]
    pub fn target_stamp(&self) -> Option<TargetStamp> {
        self.token.as_ref().map(PreparedToken::target_stamp)
    }

    /// Borrows the complete linear token when the frame is pool-backed.
    #[must_use]
    pub fn prepared_token(&self) -> Option<&PreparedToken> {
        self.token.as_ref()
    }

    /// Checks backend ownership and target configuration before the receiver mutates state.
    pub fn validate_for(
        &self,
        backend_id: BackendId,
        target_stamp: TargetStamp,
    ) -> Result<(), RenderError> {
        let Some(token) = self.token.as_ref() else {
            return Err(RenderError::ExtensionFailed(
                "prepared frame has no backend token",
            ));
        };
        if token.backend_id != backend_id {
            return Err(RenderError::ExtensionFailed(
                "prepared frame belongs to another backend",
            ));
        }
        if token.target_stamp != target_stamp
            || token.device_generation != target_stamp.device_generation
        {
            return Err(RenderError::ExtensionFailed(
                "prepared target configuration changed",
            ));
        }
        Ok(())
    }

    /// Borrows the pre-copied frame while the token's exact slot generation is held.
    pub fn with_plan<T>(&self, action: impl FnOnce(&FramePlan) -> T) -> Result<T, RenderError> {
        let Some((pool, token)) = self.pool.as_ref().zip(self.token.as_ref()) else {
            return Err(RenderError::ExtensionFailed(
                "prepared frame has no reusable slot",
            ));
        };
        pool.with_frame(token, action)
    }
}

impl Drop for PreparedFrame {
    fn drop(&mut self) {
        if let (Some(pool), Some(token)) = (self.pool.as_ref(), self.token.as_ref()) {
            pool.release(token);
        }
    }
}

#[cfg(test)]
mod tests;
