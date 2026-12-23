// @author kongweiguang

//! Per-surface DXGI flip-buffer age proof and atomic Present1/DirectComposition coordination.

use kpui_scene::{BufferAgeRing, DamageRect, DamageSet};

const DXGI_STATUS_OCCLUDED: i32 = 0x087a_0001;

/// Result of one native Present1 attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentOutcome {
    /// Present1 returned `S_OK`; history advanced and the `DComp` hook ran.
    Presented,
    /// The window is occluded; the surface pauses without advancing buffer history.
    Occluded,
    /// The DXGI device was removed or reset and requires scheduled recovery.
    DeviceLost,
    /// Present1 failed with an HRESULT that does not identify device loss.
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
            self.needs_full_present = true;
            return DamageSet::FullInvalid(DamageRect::new(0, 0, 0, 0));
        }
        let grows = width > self.viewport.0 || height > self.viewport.1;
        if self.minimized || grows {
            self.history.on_expand();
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

    /// Records a Present1 HRESULT and runs the `DComp` commit immediately after `S_OK` only.
    pub fn complete_present(
        &mut self,
        hresult: i32,
        current_damage: &[DamageRect],
        commit_dcomp: impl FnOnce(),
    ) -> PresentOutcome {
        match hresult {
            0 => {
                commit_dcomp();
                self.history.record_presented(current_damage);
                self.needs_full_present = false;
                self.paused_occluded = false;
                PresentOutcome::Presented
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

    /// Invalidates every age slot on swapchain resize or recreation.
    pub fn on_surface_rebuild(&mut self) {
        self.history.on_surface_loss();
        self.needs_full_present = true;
        self.paused_occluded = false;
    }

    /// Forces a new full redraw after a minimized surface is restored.
    pub fn on_restore(&mut self) {
        self.minimized = false;
        self.history.on_expand();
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
    use super::{PresentOutcome, PresentSession};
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
        successful_presents: u64,
        last_presented: [Option<u64>; 2],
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
                successful_presents: 0,
                last_presented: [None; 2],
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
            let Some(last_presented) = self.last_presented.get(index as usize).copied().flatten()
            else {
                return 0;
            };
            self.successful_presents
                .checked_add(1)
                .and_then(|next| next.checked_sub(last_presented))
                .and_then(|age| usize::try_from(age).ok())
                .unwrap_or(0)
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

        /// Calls Present1 and advances buffer history only after `S_OK`.
        pub(crate) fn present_damage(
            &mut self,
            buffer_index: u32,
            damage: &DamageSet,
            current_damage: &[DamageRect],
            commit_dcomp: impl FnOnce(),
        ) -> PresentOutcome {
            if buffer_index >= 2 {
                return PresentOutcome::Failed(0x8007_0057u32 as i32);
            }
            let dirty = dirty_rects(damage);
            let result = present1(&self.swap_chain, &dirty);
            let outcome = self
                .session
                .complete_present(result, current_damage, commit_dcomp);
            if outcome == PresentOutcome::Presented {
                if let Some(next) = self.successful_presents.checked_add(1) {
                    self.successful_presents = next;
                    self.last_presented[buffer_index as usize] = Some(next);
                } else {
                    self.on_surface_rebuild();
                }
            } else if outcome == PresentOutcome::DeviceLost {
                self.last_presented = [None; 2];
                self.successful_presents = 0;
            }
            outcome
        }

        /// Presents using the buffer's measured age and caller-provided frame damage.
        pub fn present(
            &mut self,
            current_damage: &[DamageRect],
            commit_dcomp: impl FnOnce(),
        ) -> (DamageSet, PresentOutcome) {
            let index = current_back_buffer_index(&self.swap_chain3);
            let age = self.buffer_age(index);
            let damage = self.damage_for_present(age, current_damage);
            let outcome = self.present_damage(index, &damage, current_damage, commit_dcomp);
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

        /// Invalidates the age ring after device loss or swapchain reconstruction.
        pub(crate) fn on_surface_rebuild(&mut self) {
            self.session.on_surface_rebuild();
            self.successful_presents = 0;
            self.last_presented = [None; 2];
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

    /// Confirms age history advances only after `S_OK` and occlusion pauses without fake history.
    #[test]
    fn flip_history_advances_only_after_successful_present() {
        let mut session = PresentSession::new();
        let current = [DamageRect::new(1, 1, 4, 4)];
        assert!(matches!(
            session.damage_for_present(2, &current, 20, 20),
            DamageSet::FullInvalid(_)
        ));
        let mut commits = 0;
        assert_eq!(
            session.complete_present(DXGI_STATUS_OCCLUDED, &current, || commits += 1),
            PresentOutcome::Occluded
        );
        assert_eq!(commits, 0);
        assert!(session.needs_full_present());
        assert_eq!(
            session.complete_present(0, &current, || commits += 1),
            PresentOutcome::Presented
        );
        assert_eq!(commits, 1);
        assert!(!session.needs_full_present());
        assert!(matches!(
            session.damage_for_present(2, &current, 20, 20),
            DamageSet::Partial(_)
        ));
    }

    /// Confirms minimize restoration and size growth invalidate every buffer-age slot.
    #[test]
    fn minimize_restore_and_growth_force_full_damage() {
        let mut session = PresentSession::new();
        let full = [DamageRect::new(0, 0, 8, 8)];
        let _ = session.damage_for_present(1, &full, 8, 8);
        let _ = session.complete_present(0, &full, || {});
        assert!(matches!(
            session.damage_for_present(1, &full, 0, 0),
            DamageSet::FullInvalid(_)
        ));
        assert!(session.is_minimized());
        assert!(matches!(
            session.damage_for_present(1, &full, 9, 8),
            DamageSet::FullInvalid(_)
        ));
    }
}
