// @author kongweiguang

//! Generational window lifecycle transitions, independent of native window APIs.

use kpui_types::WindowId;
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
}

#[derive(Clone, Debug)]
struct WindowSlot {
    generation: u32,
    state: WindowLifecycleState,
    native_handle: Option<isize>,
}

/// UI-thread-owned generation arena; native callbacks store only the packed `WindowId`.
#[derive(Debug, Default)]
pub(crate) struct WindowArena {
    slots: Vec<WindowSlot>,
    reusable: Vec<u32>,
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
            slot.native_handle = None;
            return id_for(index, slot.generation);
        }
        let index = u32::try_from(self.slots.len()).map_err(|_| ArenaError::UnknownWindow)?;
        self.slots.push(WindowSlot {
            generation: 1,
            state: WindowLifecycleState::Allocated,
            native_handle: None,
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
        slot.native_handle = Some(native_handle);
        slot.state = WindowLifecycleState::Attached;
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
            }
        }
    }

    /// Returns the current state after validating both slot index and generation.
    pub(crate) fn state(&self, id: WindowId) -> Result<WindowLifecycleState, ArenaError> {
        Ok(self.slot(id)?.state)
    }

    /// Returns the native handle currently attached to a live generation.
    pub(crate) fn native_handle(&self, id: WindowId) -> Result<Option<isize>, ArenaError> {
        Ok(self.slot(id)?.native_handle)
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
