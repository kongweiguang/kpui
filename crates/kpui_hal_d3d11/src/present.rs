// @author kongweiguang

//! Per-surface DXGI flip-buffer age proof and atomic Present1/DirectComposition coordination.

use kpui_scene::{BufferAgeRing, DamageRect, DamageSet};

const DXGI_STATUS_OCCLUDED: i32 = 0x087a_0001;
const DCOMP_COMMIT_E_FAIL: i32 = 0x8000_4005u32 as i32;
const DXGI_BUFFER_COUNT: usize = 2;

/// Result of one native Present1 attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentOutcome {
    /// Present1 returned `S_OK` and the DirectComposition commit succeeded; history advanced.
    Presented,
    /// The window is occluded; the surface pauses without advancing buffer history.
    Occluded,
    /// The DXGI device was removed or reset and requires scheduled recovery.
    DeviceLost,
    /// Present or composition failed with an HRESULT that does not identify device loss.
    Failed(i32),
}

/// Tracks a surface's initialized buffers, damage history, minimize state, and occlusion pause.
#[derive(Clone, Debug)]
pub struct PresentSession {
    history: BufferAgeRing,
    needs_full_present: bool,
    minimized: bool,
    paused_occluded: bool,
    viewport: (u32, u32),
    dxgi_present_serial: u64,
    dcomp_committed_revision: u64,
    buffer_present_serials: [Option<u64>; DXGI_BUFFER_COUNT],
    visual_rebuild_required: bool,
}

impl Default for PresentSession {
    fn default() -> Self {
        Self::new()
    }
}

impl PresentSession {
    /// Starts a surface with every flip buffer marked full-invalid.
    #[must_use]
    pub fn new() -> Self {
        Self {
            history: BufferAgeRing::new(),
            needs_full_present: true,
            minimized: false,
            paused_occluded: false,
            viewport: (0, 0),
            dxgi_present_serial: 0,
            dcomp_committed_revision: 0,
            buffer_present_serials: [None; DXGI_BUFFER_COUNT],
            visual_rebuild_required: false,
        }
    }

    /// Resolves current damage plus successful history, forcing full redraw on invalid state.
    pub fn damage_for_present(
        &mut self,
        buffer_age: usize,
        current: &[DamageRect],
        width: u32,
        height: u32,
    ) -> DamageSet {
        if width == 0 || height == 0 {
            self.minimized = true;
            self.history.on_minimize();
            self.buffer_present_serials = [None; DXGI_BUFFER_COUNT];
            self.needs_full_present = true;
            return DamageSet::FullInvalid(DamageRect::new(0, 0, 0, 0));
        }
        let extent_changed = self.viewport != (width, height);
        if self.minimized || extent_changed {
            self.history.on_expand();
            self.buffer_present_serials = [None; DXGI_BUFFER_COUNT];
            self.needs_full_present = true;
        }
        self.minimized = false;
        self.viewport = (width, height);
        if self.needs_full_present {
            return full_damage(width, height);
        }
        self.history
            .damage_for_age(buffer_age, current, width as i32, height as i32)
    }

    /// Records the compatible infallible commit callback used by existing callers.
    pub fn complete_present(
        &mut self,
        hresult: i32,
        current_damage: &[DamageRect],
        commit_dcomp: impl FnOnce(),
    ) -> PresentOutcome {
        self.complete_present_fallible(hresult, current_damage, || {
            commit_dcomp();
            Ok::<(), core::convert::Infallible>(())
        })
    }

    /// Records DXGI success independently from the fallible DirectComposition commit result.
    pub fn complete_present_fallible<E>(
        &mut self,
        hresult: i32,
        current_damage: &[DamageRect],
        commit_dcomp: impl FnOnce() -> Result<(), E>,
    ) -> PresentOutcome {
        match hresult {
            0 => {
                self.dxgi_present_serial = self.dxgi_present_serial.saturating_add(1);
                match commit_dcomp() {
                    Ok(()) => {
                        self.dcomp_committed_revision =
                            self.dcomp_committed_revision.saturating_add(1);
                        self.history.record_presented(current_damage);
                        self.needs_full_present = false;
                        self.paused_occluded = false;
                        PresentOutcome::Presented
                    }
                    Err(_) => {
                        self.history.on_surface_loss();
                        self.buffer_present_serials = [None; DXGI_BUFFER_COUNT];
                        self.needs_full_present = true;
                        self.paused_occluded = false;
                        self.visual_rebuild_required = true;
                        PresentOutcome::Failed(DCOMP_COMMIT_E_FAIL)
                    }
                }
            }
            DXGI_STATUS_OCCLUDED => {
                self.paused_occluded = true;
                PresentOutcome::Occluded
            }
            value
                if value == crate::device::DXGI_ERROR_DEVICE_REMOVED
                    || value == crate::device::DXGI_ERROR_DEVICE_RESET =>
            {
                self.on_surface_rebuild();
                PresentOutcome::DeviceLost
            }
            other => PresentOutcome::Failed(other),
        }
    }

    /// Returns the buffer's age relative to the next DXGI successful-present serial.
    #[must_use]
    pub fn buffer_age(&self, buffer_index: usize) -> usize {
        let Some(last_presented) = self
            .buffer_present_serials
            .get(buffer_index)
            .copied()
            .flatten()
        else {
            return 0;
        };
        let Some(next_serial) = self.dxgi_present_serial.checked_add(1) else {
            return 0;
        };
        usize::try_from(next_serial.saturating_sub(last_presented)).unwrap_or(0)
    }

    pub(super) fn record_buffer_presented(&mut self, index: usize) {
        if let Some(serial) = self.buffer_present_serials.get_mut(index) {
            *serial = Some(self.dxgi_present_serial);
        }
    }

    /// Returns the current DXGI serial, advanced only after `Present1 == S_OK`.
    #[must_use]
    pub const fn dxgi_present_serial(&self) -> u64 {
        self.dxgi_present_serial
    }

    /// Returns the last successfully committed DirectComposition revision.
    #[must_use]
    pub const fn dcomp_committed_revision(&self) -> u64 {
        self.dcomp_committed_revision
    }

    /// Returns whether a failed commit requires the native Visual to be rebuilt.
    #[must_use]
    pub const fn visual_rebuild_required(&self) -> bool {
        self.visual_rebuild_required
    }

    /// Clears the recovery flag only after a replacement Visual has committed successfully.
    pub fn mark_visual_rebuilt(&mut self) {
        self.visual_rebuild_required = false;
    }

    /// Invalidates every age slot on swapchain resize or recreation.
    pub fn on_surface_rebuild(&mut self) {
        self.history.on_surface_loss();
        self.buffer_present_serials = [None; DXGI_BUFFER_COUNT];
        self.needs_full_present = true;
        self.paused_occluded = false;
    }

    /// Forces a new full redraw after a minimized surface is restored.
    pub fn on_restore(&mut self) {
        self.minimized = false;
        self.history.on_expand();
        self.buffer_present_serials = [None; DXGI_BUFFER_COUNT];
        self.needs_full_present = true;
    }

    /// Returns whether a full viewport redraw is still required.
    #[must_use]
    pub const fn needs_full_present(&self) -> bool {
        self.needs_full_present
    }

    /// Returns whether a zero-sized minimized surface is currently paused.
    #[must_use]
    pub const fn is_minimized(&self) -> bool {
        self.minimized
    }

    /// Returns whether DXGI reported the surface as occluded.
    #[must_use]
    pub const fn is_occluded(&self) -> bool {
        self.paused_occluded
    }
}

fn full_damage(width: u32, height: u32) -> DamageSet {
    DamageSet::FullInvalid(DamageRect::new(0, 0, width as i32, height as i32))
}

#[cfg(windows)]
mod native {
    use super::{DXGI_BUFFER_COUNT, PresentOutcome, PresentSession};
    use crate::com::{
        ComPtr, create_composition_swap_chain, create_flip_swap_chain, current_back_buffer_index,
        present1, query_swap_chain3, swap_chain_buffer,
    };
    use crate::device::NativeDevice;
    use kpui_scene::{DamageRect, DamageSet};
    use std::ffi::c_void;

    /// D3D11 flip-sequential surface with a per-buffer successful-present age ledger.
    #[derive(Debug)]
    pub struct D3D11FlipSurface {
        swap_chain: ComPtr,
        swap_chain3: ComPtr,
        width: u32,
        height: u32,
        session: PresentSession,
    }

    impl D3D11FlipSurface {
        /// Creates a premultiplied-alpha flip-sequential composition swapchain.
        pub(crate) fn new(device: &NativeDevice, width: u32, height: u32) -> Result<Self, i32> {
            let swap_chain = create_composition_swap_chain(&device.device, width, height)?;
            Self::from_swap_chain(swap_chain, width, height)
        }

        /// Creates a window-bound flip swapchain for a host without a `DComp` composition target.
        pub(crate) fn new_for_window(
            device: &NativeDevice,
            hwnd: *mut c_void,
            width: u32,
            height: u32,
        ) -> Result<Self, i32> {
            let swap_chain = create_flip_swap_chain(&device.device, hwnd, width, height)?;
            Self::from_swap_chain(swap_chain, width, height)
        }

        fn from_swap_chain(swap_chain: ComPtr, width: u32, height: u32) -> Result<Self, i32> {
            let swap_chain3 = query_swap_chain3(&swap_chain)?;
            Ok(Self {
                swap_chain,
                swap_chain3,
                width,
                height,
                session: PresentSession::new(),
            })
        }

        /// Returns the current DXGI buffer index and an owned texture reference for damage copies.
        pub(crate) fn current_backbuffer(&self) -> Result<(u32, ComPtr), i32> {
            let index = current_back_buffer_index(&self.swap_chain3);
            let texture = swap_chain_buffer(&self.swap_chain, index)?;
            Ok((index, texture))
        }

        /// Computes the current buffer age from only successful Present1 calls.
        pub(crate) fn buffer_age(&self, index: u32) -> usize {
            usize::try_from(index)
                .ok()
                .map_or(0, |buffer_index| self.session.buffer_age(buffer_index))
        }

        /// Selects full or partial redraw regions for the active physical buffer.
        pub(crate) fn damage_for_present(
            &mut self,
            age: usize,
            current_damage: &[DamageRect],
        ) -> DamageSet {
            self.session
                .damage_for_present(age, current_damage, self.width, self.height)
        }

        /// Calls Present1 and advances buffer history only after `S_OK` plus a successful commit.
        pub(crate) fn present_damage(
            &mut self,
            buffer_index: u32,
            damage: &DamageSet,
            current_damage: &[DamageRect],
            commit_dcomp: impl FnOnce(),
        ) -> PresentOutcome {
            self.present_damage_fallible(buffer_index, damage, current_damage, || {
                commit_dcomp();
                Ok::<(), core::convert::Infallible>(())
            })
        }

        /// Calls Present1 and keeps its successful serial when the subsequent `DComp` commit fails.
        pub(crate) fn present_damage_fallible<E>(
            &mut self,
            buffer_index: u32,
            damage: &DamageSet,
            current_damage: &[DamageRect],
            commit_dcomp: impl FnOnce() -> Result<(), E>,
        ) -> PresentOutcome {
            if usize::try_from(buffer_index).map_or(true, |index| index >= DXGI_BUFFER_COUNT) {
                return PresentOutcome::Failed(0x8007_0057u32 as i32);
            }
            let dirty = dirty_rects(damage);
            let result = present1(&self.swap_chain, &dirty);
            let previous_serial = self.session.dxgi_present_serial();
            let outcome =
                self.session
                    .complete_present_fallible(result, current_damage, commit_dcomp);
            if self.session.dxgi_present_serial() != previous_serial {
                self.session.record_buffer_presented(buffer_index as usize);
            }
            outcome
        }

        /// Presents using the buffer's measured age and caller-provided frame damage.
        pub fn present(
            &mut self,
            current_damage: &[DamageRect],
            commit_dcomp: impl FnOnce(),
        ) -> (DamageSet, PresentOutcome) {
            self.present_fallible(current_damage, || {
                commit_dcomp();
                Ok::<(), core::convert::Infallible>(())
            })
        }

        /// Presents and reports a fallible DirectComposition commit without losing DXGI success.
        pub fn present_fallible<E>(
            &mut self,
            current_damage: &[DamageRect],
            commit_dcomp: impl FnOnce() -> Result<(), E>,
        ) -> (DamageSet, PresentOutcome) {
            let index = current_back_buffer_index(&self.swap_chain3);
            let age = self.buffer_age(index);
            let damage = self.damage_for_present(age, current_damage);
            let outcome =
                self.present_damage_fallible(index, &damage, current_damage, commit_dcomp);
            (damage, outcome)
        }

        /// Returns the borrowed DXGI swapchain pointer for its DirectComposition bridge.
        #[must_use]
        pub fn raw_swap_chain(&self) -> *mut c_void {
            self.swap_chain.as_raw()
        }

        /// Returns the physical swapchain dimensions.
        #[must_use]
        pub const fn extent(&self) -> (u32, u32) {
            (self.width, self.height)
        }

        /// Returns the current DXGI and `DComp` timelines for recovery diagnostics.
        #[must_use]
        pub const fn presentation_revisions(&self) -> (u64, u64) {
            (
                self.session.dxgi_present_serial(),
                self.session.dcomp_committed_revision(),
            )
        }

        /// Returns whether a failed `DComp` commit requires rebuilding the composition Visual.
        #[must_use]
        pub const fn visual_rebuild_required(&self) -> bool {
            self.session.visual_rebuild_required()
        }

        /// Clears the recovery flag after the replacement Visual was committed successfully.
        pub fn mark_visual_rebuilt(&mut self) {
            self.session.mark_visual_rebuilt();
        }

        /// Invalidates the age ring after device loss or swapchain reconstruction.
        pub(crate) fn on_surface_rebuild(&mut self) {
            self.session.on_surface_rebuild();
        }
    }

    fn dirty_rects(damage: &DamageSet) -> Vec<(i32, i32, i32, i32)> {
        match damage {
            DamageSet::FullInvalid(_) => Vec::new(),
            DamageSet::Partial(rects) => rects
                .iter()
                .map(|rect| (rect.x0, rect.y0, rect.x1, rect.y1))
                .collect(),
        }
    }
}

#[cfg(windows)]
pub use native::D3D11FlipSurface;

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms a successful Present1 advances only DXGI when the following `DComp` commit fails.
    #[test]
    fn present1_success_with_commit_failure_keeps_timelines_independent() {
        let mut session = PresentSession::new();
        let damage = [DamageRect::new(1, 1, 4, 4)];
        assert_eq!(
            session.complete_present_fallible(0, &damage, || Err("failed")),
            PresentOutcome::Failed(DCOMP_COMMIT_E_FAIL)
        );
        assert_eq!(session.dxgi_present_serial(), 1);
        assert_eq!(session.dcomp_committed_revision(), 0);
        session.record_buffer_presented(0);
        assert_eq!(session.buffer_present_serials[0], Some(1));
        assert!(session.needs_full_present());
        assert!(session.visual_rebuild_required());
        session.mark_visual_rebuilt();
        assert!(!session.visual_rebuild_required());
    }

    /// Confirms `BufferCount` serials and the four-frame damage ring wrap and reset together.
    #[test]
    fn buffer_age_serials_wrap_and_resize_minimize_force_full_damage() {
        let mut session = PresentSession::new();
        let initial = [DamageRect::new(1, 1, 4, 4)];
        let mut commits = 0;
        assert_eq!(
            session.complete_present(DXGI_STATUS_OCCLUDED, &initial, || commits += 1),
            PresentOutcome::Occluded
        );
        assert_eq!(commits, 0);
        assert!(session.needs_full_present());
        for frame in 1..=6 {
            let buffer_index = frame % DXGI_BUFFER_COUNT;
            let rect = DamageRect::new(frame as i32 * 10, 1, frame as i32 * 10 + 2, 3);
            let age = session.buffer_age(buffer_index);
            let _ = session.damage_for_present(age, &[rect], 1_000, 1_000);
            let previous_serial = session.dxgi_present_serial();
            let outcome = session.complete_present_fallible(0, &[rect], || Ok::<(), ()>(()));
            if session.dxgi_present_serial() != previous_serial {
                session.record_buffer_presented(buffer_index);
            }
            assert_eq!(outcome, PresentOutcome::Presented);
        }
        assert_eq!(session.dxgi_present_serial(), 6);
        assert_eq!(session.buffer_present_serials, [Some(6), Some(5)]);
        assert_eq!(session.buffer_age(1), 2);
        let current = DamageRect::new(70, 1, 72, 3);
        let wrapped = session.damage_for_present(session.buffer_age(1), &[current], 1_000, 1_000);
        assert!(matches!(wrapped, DamageSet::Partial(rects) if rects.len() == 2));

        assert!(matches!(
            session.damage_for_present(1, &[current], 1_001, 1_000),
            DamageSet::FullInvalid(_)
        ));
        assert_eq!(session.buffer_present_serials, [None, None]);
        assert!(matches!(
            session.damage_for_present(1, &[current], 0, 0),
            DamageSet::FullInvalid(_)
        ));
        assert!(session.is_minimized());
        assert!(matches!(
            session.damage_for_present(1, &[current], 1_001, 1_000),
            DamageSet::FullInvalid(_)
        ));
    }
}
