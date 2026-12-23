// @author kongweiguang

#![deny(unsafe_code)]

//! Generational window lifecycle transitions, independent of native window APIs.

#[cfg(windows)]
use kpui_platform::{PlatformError, WindowConfig};
use kpui_platform::{PlatformHost, PlatformPopupHost};
use kpui_types::{SurfaceId, WindowId};
use std::num::NonZeroU32;

/// The eight ordered states for one live window generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WindowLifecycleState {
    Allocated,
    Creating,
    Attached,
    Alive,
    Closing,
    Destroying,
    Detached,
    Retired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArenaError {
    UnknownWindow,
    InvalidTransition {
        current: WindowLifecycleState,
        requested: WindowLifecycleState,
    },
    NativeHandleAlreadyAttached,
    NativeInstanceGenerationExhausted,
    StaleNativeInstance,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NativeInstanceBinding {
    window: WindowId,
    native_instance_generation: u64,
    hwnd: isize,
    surface: SurfaceId,
}

#[derive(Clone, Debug)]
struct WindowSlot {
    generation: u32,
    native_instance_generation: u64,
    state: WindowLifecycleState,
    native_handle: Option<isize>,
    surface: Option<SurfaceId>,
}

/// UI-thread-owned generation arena; native callbacks store only the packed `WindowId`.
#[derive(Debug, Default)]
pub(crate) struct WindowArena {
    slots: Vec<WindowSlot>,
    reusable: Vec<u32>,
    next_native_instance_generation: u64,
}

impl WindowArena {
    /// Allocates an id in the first reusable slot or appends a generation-one slot.
    pub(crate) fn allocate(&mut self) -> Result<WindowId, ArenaError> {
        if let Some(index) = self.reusable.pop() {
            let slot = self.slot_mut_by_index(index)?;
            if slot.state != WindowLifecycleState::Retired {
                return Err(ArenaError::InvalidTransition {
                    current: slot.state,
                    requested: WindowLifecycleState::Allocated,
                });
            }
            slot.state = WindowLifecycleState::Allocated;
            slot.native_instance_generation = 0;
            slot.native_handle = None;
            slot.surface = None;
            return id_for(index, slot.generation);
        }
        let index = u32::try_from(self.slots.len()).map_err(|_| ArenaError::UnknownWindow)?;
        self.slots.push(WindowSlot {
            generation: 1,
            native_instance_generation: 0,
            state: WindowLifecycleState::Allocated,
            native_handle: None,
            surface: None,
        });
        id_for(index, 1)
    }

    /// Advances one window through exactly one edge of the eight-state lifecycle.
    pub(crate) fn transition(
        &mut self,
        id: WindowId,
        requested: WindowLifecycleState,
    ) -> Result<(), ArenaError> {
        let slot = self.slot_mut(id)?;
        if next_state(slot.state) != Some(requested) {
            return Err(ArenaError::InvalidTransition {
                current: slot.state,
                requested,
            });
        }
        slot.state = requested;
        Ok(())
    }

    /// Attaches a native handle while moving `Creating` to `Attached` during `WM_NCCREATE`.
    pub(crate) fn attach(&mut self, id: WindowId, native_handle: isize) -> Result<(), ArenaError> {
        let native_instance_generation = self
            .next_native_instance_generation
            .checked_add(1)
            .ok_or(ArenaError::NativeInstanceGenerationExhausted)?;
        let surface_generation =
            NonZeroU32::new(id.generation()).ok_or(ArenaError::UnknownWindow)?;
        let slot = self.slot_mut(id)?;
        if slot.native_handle.is_some() {
            return Err(ArenaError::NativeHandleAlreadyAttached);
        }
        if next_state(slot.state) != Some(WindowLifecycleState::Attached) {
            return Err(ArenaError::InvalidTransition {
                current: slot.state,
                requested: WindowLifecycleState::Attached,
            });
        }
        slot.native_instance_generation = native_instance_generation;
        slot.native_handle = Some(native_handle);
        slot.surface = Some(SurfaceId::new(id.index(), surface_generation));
        slot.state = WindowLifecycleState::Attached;
        self.next_native_instance_generation = native_instance_generation;
        Ok(())
    }

    /// Clears the native handle only while processing the unique `WM_NCDESTROY` detach.
    pub(crate) fn detach(&mut self, id: WindowId) -> Result<(), ArenaError> {
        let slot = self.slot_mut(id)?;
        if next_state(slot.state) != Some(WindowLifecycleState::Detached) {
            return Err(ArenaError::InvalidTransition {
                current: slot.state,
                requested: WindowLifecycleState::Detached,
            });
        }
        slot.native_handle = None;
        slot.surface = None;
        slot.state = WindowLifecycleState::Detached;
        Ok(())
    }

    /// Detaches during `WM_NCDESTROY`, including the attached-but-failed creation path.
    pub(crate) fn detach_after_nc_destroy(&mut self, id: WindowId) -> Result<(), ArenaError> {
        if self.state(id)? == WindowLifecycleState::Attached {
            self.transition(id, WindowLifecycleState::Alive)?;
            self.transition(id, WindowLifecycleState::Closing)?;
            self.transition(id, WindowLifecycleState::Destroying)?;
        }
        self.detach(id)
    }

    /// Reclaims a detached slot after native callbacks have returned and retires max generation.
    pub(crate) fn reclaim_detached(&mut self, id: WindowId) -> Result<(), ArenaError> {
        let slot = self.slot_mut(id)?;
        if slot.state != WindowLifecycleState::Detached {
            return Err(ArenaError::InvalidTransition {
                current: slot.state,
                requested: WindowLifecycleState::Retired,
            });
        }
        slot.state = WindowLifecycleState::Retired;
        if slot.generation != u32::MAX {
            slot.generation += 1;
            self.reusable.push(id.index());
        }
        Ok(())
    }

    /// Retires a failed native creation after `CreateWindowExW` and all callbacks have returned.
    pub(crate) fn retire_failed_create(&mut self, id: WindowId) -> Result<(), ArenaError> {
        loop {
            let current = self.state(id)?;
            if current == WindowLifecycleState::Detached {
                return self.reclaim_detached(id);
            }
            let next = next_state(current).ok_or(ArenaError::UnknownWindow)?;
            let slot = self.slot_mut(id)?;
            slot.state = next;
            if next == WindowLifecycleState::Detached {
                slot.native_handle = None;
                slot.surface = None;
            }
        }
    }

    /// Returns the current state after validating both slot index and generation.
    pub(crate) fn state(&self, id: WindowId) -> Result<WindowLifecycleState, ArenaError> {
        Ok(self.slot(id)?.state)
    }

    /// Returns the current native binding for a live window generation.
    pub(crate) fn native_instance_binding(
        &self,
        id: WindowId,
    ) -> Result<NativeInstanceBinding, ArenaError> {
        let slot = self.slot(id)?;
        let hwnd = slot.native_handle.ok_or(ArenaError::StaleNativeInstance)?;
        let surface = slot.surface.ok_or(ArenaError::StaleNativeInstance)?;
        if slot.native_instance_generation == 0 || slot.state == WindowLifecycleState::Detached {
            return Err(ArenaError::StaleNativeInstance);
        }
        Ok(NativeInstanceBinding {
            window: id,
            native_instance_generation: slot.native_instance_generation,
            hwnd,
            surface,
        })
    }

    /// Rejects a callback token unless its HWND, surface, and native generation still agree.
    pub(crate) fn validate_native_instance(
        &self,
        binding: NativeInstanceBinding,
    ) -> Result<(), ArenaError> {
        let slot = self.slot(binding.window)?;
        if slot.native_instance_generation != binding.native_instance_generation
            || slot.native_handle != Some(binding.hwnd)
            || slot.surface != Some(binding.surface)
            || slot.state == WindowLifecycleState::Detached
        {
            return Err(ArenaError::StaleNativeInstance);
        }
        Ok(())
    }

    /// Reports whether a queued window event still belongs to an attached native instance.
    pub(crate) fn has_live_native_instance(&self, id: WindowId) -> bool {
        self.native_instance_binding(id)
            .is_ok_and(|binding| self.validate_native_instance(binding).is_ok())
    }

    /// Returns the native handle only while the full native instance binding remains valid.
    pub(crate) fn native_handle(&self, id: WindowId) -> Result<Option<isize>, ArenaError> {
        let handle = self.slot(id)?.native_handle;
        if handle.is_some() && !self.has_live_native_instance(id) {
            return Err(ArenaError::StaleNativeInstance);
        }
        Ok(handle)
    }

    /// Sets a vacant slot to a chosen test generation without changing its lifecycle state.
    #[cfg(test)]
    pub(crate) fn set_generation_for_test(
        &mut self,
        id: WindowId,
        generation: u32,
    ) -> Result<WindowId, ArenaError> {
        let slot = self.slot_mut(id)?;
        slot.generation = generation;
        id_for(id.index(), generation)
    }

    /// Resolves an id only when its generation matches a non-retired slot.
    fn slot(&self, id: WindowId) -> Result<&WindowSlot, ArenaError> {
        let slot = self
            .slots
            .get(id.index() as usize)
            .ok_or(ArenaError::UnknownWindow)?;
        if slot.generation != id.generation() || slot.state == WindowLifecycleState::Retired {
            return Err(ArenaError::UnknownWindow);
        }
        Ok(slot)
    }

    /// Resolves a mutable slot by generation-checked id.
    fn slot_mut(&mut self, id: WindowId) -> Result<&mut WindowSlot, ArenaError> {
        let slot = self
            .slots
            .get_mut(id.index() as usize)
            .ok_or(ArenaError::UnknownWindow)?;
        if slot.generation != id.generation() || slot.state == WindowLifecycleState::Retired {
            return Err(ArenaError::UnknownWindow);
        }
        Ok(slot)
    }

    /// Resolves a mutable slot by its physical index for reuse.
    fn slot_mut_by_index(&mut self, index: u32) -> Result<&mut WindowSlot, ArenaError> {
        self.slots
            .get_mut(index as usize)
            .ok_or(ArenaError::UnknownWindow)
    }
}

/// Recreates a native window through the existing arena to preserve monotonic generations.
#[cfg(windows)]
impl crate::Win32PlatformHost {
    /// Closes and recreates `window` under a new surface style without replacing its arena.
    pub fn recreate_window_for_surface_path(
        &mut self,
        window: WindowId,
        surface_path: crate::WindowSurfacePath,
        config: WindowConfig,
    ) -> Result<WindowId, PlatformError> {
        config.validate()?;
        self.close_window(window)?;
        self.surface_path = surface_path;
        self.create_window(config)
    }
}

/// Returns the only legal successor for the supplied lifecycle state.
fn next_state(state: WindowLifecycleState) -> Option<WindowLifecycleState> {
    match state {
        WindowLifecycleState::Allocated => Some(WindowLifecycleState::Creating),
        WindowLifecycleState::Creating => Some(WindowLifecycleState::Attached),
        WindowLifecycleState::Attached => Some(WindowLifecycleState::Alive),
        WindowLifecycleState::Alive => Some(WindowLifecycleState::Closing),
        WindowLifecycleState::Closing => Some(WindowLifecycleState::Destroying),
        WindowLifecycleState::Destroying => Some(WindowLifecycleState::Detached),
        WindowLifecycleState::Detached => Some(WindowLifecycleState::Retired),
        WindowLifecycleState::Retired => None,
    }
}

/// Packs a validated nonzero generation into a public window identifier.
fn id_for(index: u32, generation: u32) -> Result<WindowId, ArenaError> {
    NonZeroU32::new(generation)
        .map(|generation| WindowId::new(index, generation))
        .ok_or(ArenaError::UnknownWindow)
}

/// Exposes one mutable platform owner and its optional popup command capability.
impl kpui_platform::DesktopCommands for crate::Win32PlatformHost {
    /// Returns the native host without creating an overlapping mutable alias.
    fn platform(&mut self) -> &mut dyn PlatformHost {
        self
    }

    /// Reuses the same Win32 owner or its deterministic headless popup adapter.
    fn popup(&mut self) -> Option<&mut dyn PlatformPopupHost> {
        #[cfg(windows)]
        {
            Some(self)
        }
        #[cfg(not(windows))]
        {
            Some(&mut self.popup_host)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A retained native id is rejected after a same-arena HWND and surface-path recreation.
    #[cfg(windows)]
    #[test]
    fn host_surface_path_recreation_advances_generation_and_rejects_stale_id() {
        use kpui_types::{Px, Size};

        let mut host = crate::Win32PlatformHost::new_with_surface_path(
            crate::WindowSurfacePath::GpuComposition,
        );
        let config = WindowConfig::new("KPUI generation recreation", Size::new(Px(96.0), Px(72.0)));
        let old_window = host.create_window(config.clone()).unwrap();
        let new_window = host
            .recreate_window_for_surface_path(old_window, crate::WindowSurfacePath::CpuDib, config)
            .unwrap();
        assert_eq!(old_window.index(), new_window.index());
        assert_eq!(new_window.generation(), old_window.generation() + 1);
        assert!(host.window_raw_handle(old_window).is_err());
        assert!(host.window_raw_handle(new_window).is_ok());
        host.close_window(new_window).unwrap();
    }

    /// A retained native message token cannot cross HWND recreation or surface reassignment.
    #[test]
    fn native_instance_generation_rejects_old_messages_after_recreation() {
        let mut arena = WindowArena::default();
        let old_window = arena.allocate().unwrap();
        arena
            .transition(old_window, WindowLifecycleState::Creating)
            .unwrap();
        arena.attach(old_window, 0x100).unwrap();
        let old_binding = arena.native_instance_binding(old_window).unwrap();

        arena.detach_after_nc_destroy(old_window).unwrap();
        arena.reclaim_detached(old_window).unwrap();
        let new_window = arena.allocate().unwrap();
        arena
            .transition(new_window, WindowLifecycleState::Creating)
            .unwrap();
        arena.attach(new_window, 0x200).unwrap();
        let new_binding = arena.native_instance_binding(new_window).unwrap();

        assert_eq!(old_window.index(), new_window.index());
        assert_ne!(
            old_binding.native_instance_generation,
            new_binding.native_instance_generation
        );
        assert_eq!(
            arena.validate_native_instance(old_binding),
            Err(ArenaError::UnknownWindow)
        );
        assert_eq!(arena.validate_native_instance(new_binding), Ok(()));
        assert!(!arena.has_live_native_instance(old_window));
        assert!(arena.has_live_native_instance(new_window));
    }
}
