// @author kongweiguang

//! Linear frame permits bound to one window configuration and presentation serial.

#![deny(unsafe_code)]

use crate::{SurfaceId, WindowId};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Clone, Copy, Debug)]
struct PermitState {
    surface: SurfaceId,
    configuration_revision: u64,
    next_serial: u64,
    alive: bool,
    dirty: bool,
    in_flight: bool,
    dirty_while_in_flight: bool,
}

/// Errors raised when a frame permit is requested or presented against stale window state.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FramePermitError {
    /// No permit state exists for the requested window generation.
    UnknownWindow(WindowId),
    /// The window generation has already been registered in this permit book.
    WindowAlreadyRegistered(WindowId),
    /// The window was closed after the permit was issued.
    WindowClosed(WindowId),
    /// No frame damage is pending for the window.
    NotDirty(WindowId),
    /// Another linear permit is already outstanding for the window.
    PermitAlreadyIssued(WindowId),
    /// The permit no longer matches the current surface, configuration, or serial.
    StalePermit(WindowId),
    /// Configuration revisions must increase when a surface is reconfigured.
    ConfigurationRevisionDidNotAdvance(WindowId),
    /// The monotonic presentation serial has no remaining values.
    PresentationSerialExhausted(WindowId),
}

/// Shared issuer for move-only, one-shot frame presentation permits.
#[derive(Clone, Debug, Default)]
pub struct FramePermitBook {
    states: Arc<Mutex<HashMap<WindowId, PermitState>>>,
}

impl FramePermitBook {
    /// Creates an empty permit book for a desktop runtime.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a live surface and marks its initial contents dirty.
    pub fn register(
        &self,
        window: WindowId,
        surface: SurfaceId,
        configuration_revision: u64,
    ) -> Result<(), FramePermitError> {
        let mut states = lock_recover(&self.states);
        if states.contains_key(&window) {
            return Err(FramePermitError::WindowAlreadyRegistered(window));
        }
        states.insert(
            window,
            PermitState {
                surface,
                configuration_revision,
                next_serial: 0,
                alive: true,
                dirty: true,
                in_flight: false,
                dirty_while_in_flight: false,
            },
        );
        Ok(())
    }

    /// Marks a live window dirty so the scheduler may issue a new permit.
    pub fn mark_dirty(&self, window: WindowId) -> Result<(), FramePermitError> {
        let mut states = lock_recover(&self.states);
        let state = states
            .get_mut(&window)
            .ok_or(FramePermitError::UnknownWindow(window))?;
        if !state.alive {
            return Err(FramePermitError::WindowClosed(window));
        }
        state.dirty = true;
        state.dirty_while_in_flight |= state.in_flight;
        Ok(())
    }

    /// Issues one linear permit while retaining dirty state until presentation succeeds.
    pub fn issue(&self, window: WindowId) -> Result<FramePermit, FramePermitError> {
        let mut states = lock_recover(&self.states);
        let state = states
            .get_mut(&window)
            .ok_or(FramePermitError::UnknownWindow(window))?;
        if !state.alive {
            return Err(FramePermitError::WindowClosed(window));
        }
        if !state.dirty {
            return Err(FramePermitError::NotDirty(window));
        }
        if state.in_flight {
            return Err(FramePermitError::PermitAlreadyIssued(window));
        }
        let presentation_serial = state
            .next_serial
            .checked_add(1)
            .ok_or(FramePermitError::PresentationSerialExhausted(window))?;
        state.next_serial = presentation_serial;
        state.in_flight = true;
        state.dirty_while_in_flight = false;
        Ok(FramePermit {
            states: Arc::clone(&self.states),
            window,
            surface: state.surface,
            configuration_revision: state.configuration_revision,
            presentation_serial,
            presented: false,
        })
    }

    /// Invalidates outstanding permits and schedules a full frame for a newer configuration.
    pub fn reconfigure(
        &self,
        window: WindowId,
        surface: SurfaceId,
        configuration_revision: u64,
    ) -> Result<(), FramePermitError> {
        let mut states = lock_recover(&self.states);
        let state = states
            .get_mut(&window)
            .ok_or(FramePermitError::UnknownWindow(window))?;
        if !state.alive {
            return Err(FramePermitError::WindowClosed(window));
        }
        if configuration_revision <= state.configuration_revision {
            return Err(FramePermitError::ConfigurationRevisionDidNotAdvance(window));
        }
        state.surface = surface;
        state.configuration_revision = configuration_revision;
        state.in_flight = false;
        state.dirty = true;
        state.dirty_while_in_flight = false;
        Ok(())
    }

    /// Invalidates all outstanding permits when a window enters native destruction.
    pub fn close(&self, window: WindowId) -> Result<(), FramePermitError> {
        let mut states = lock_recover(&self.states);
        let state = states
            .get_mut(&window)
            .ok_or(FramePermitError::UnknownWindow(window))?;
        state.alive = false;
        state.in_flight = false;
        state.dirty = false;
        state.dirty_while_in_flight = false;
        Ok(())
    }

    /// Reports whether the current window configuration still needs a frame.
    #[must_use]
    pub fn is_dirty(&self, window: WindowId) -> bool {
        lock_recover(&self.states)
            .get(&window)
            .is_some_and(|state| state.alive && state.dirty)
    }

    /// Returns the live window configuration revision, if the window is registered.
    #[must_use]
    pub fn configuration_revision(&self, window: WindowId) -> Option<u64> {
        lock_recover(&self.states)
            .get(&window)
            .filter(|state| state.alive)
            .map(|state| state.configuration_revision)
    }
}

/// Move-only one-shot authorization to present a frame to one exact surface configuration.
#[derive(Debug)]
pub struct FramePermit {
    states: Arc<Mutex<HashMap<WindowId, PermitState>>>,
    window: WindowId,
    surface: SurfaceId,
    configuration_revision: u64,
    presentation_serial: u64,
    presented: bool,
}

impl FramePermit {
    /// Returns the window generation bound to this permit.
    #[must_use]
    pub const fn window(&self) -> WindowId {
        self.window
    }

    /// Returns the surface generation bound to this permit.
    #[must_use]
    pub const fn surface(&self) -> SurfaceId {
        self.surface
    }

    /// Returns the configuration revision captured when this permit was issued.
    #[must_use]
    pub const fn configuration_revision(&self) -> u64 {
        self.configuration_revision
    }

    /// Returns the unique presentation serial captured when this permit was issued.
    #[must_use]
    pub const fn presentation_serial(&self) -> u64 {
        self.presentation_serial
    }

    /// Checks that this token still authorizes the current live surface configuration.
    pub fn validate(&self) -> Result<(), FramePermitError> {
        let states = lock_recover(&self.states);
        let state = states
            .get(&self.window)
            .ok_or(FramePermitError::UnknownWindow(self.window))?;
        if !state.alive {
            return Err(FramePermitError::WindowClosed(self.window));
        }
        if state.surface != self.surface
            || state.configuration_revision != self.configuration_revision
            || state.next_serial != self.presentation_serial
            || !state.in_flight
        {
            return Err(FramePermitError::StalePermit(self.window));
        }
        Ok(())
    }

    /// Commits a successful presentation and keeps damage raised during rendering pending.
    pub fn present(mut self) -> Result<(), FramePermitError> {
        let mut states = lock_recover(&self.states);
        let state = states
            .get_mut(&self.window)
            .ok_or(FramePermitError::UnknownWindow(self.window))?;
        if !state.alive {
            self.presented = true;
            return Err(FramePermitError::WindowClosed(self.window));
        }
        if state.surface != self.surface
            || state.configuration_revision != self.configuration_revision
            || state.next_serial != self.presentation_serial
            || !state.in_flight
        {
            self.presented = true;
            return Err(FramePermitError::StalePermit(self.window));
        }
        state.in_flight = false;
        state.dirty = state.dirty_while_in_flight;
        state.dirty_while_in_flight = false;
        self.presented = true;
        Ok(())
    }
}

impl Drop for FramePermit {
    /// Returns an abandoned permit to the scheduler while preserving pending damage.
    fn drop(&mut self) {
        if self.presented {
            return;
        }
        let mut states = lock_recover(&self.states);
        let Some(state) = states.get_mut(&self.window) else {
            return;
        };
        if state.alive
            && state.surface == self.surface
            && state.configuration_revision == self.configuration_revision
            && state.next_serial == self.presentation_serial
            && state.in_flight
        {
            state.in_flight = false;
            state.dirty = true;
            state.dirty_while_in_flight = false;
        }
    }
}

/// Recovers a poisoned mutex because the permit state remains internally consistent.
fn lock_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::num::NonZeroU32;

    fn ids() -> (WindowId, SurfaceId) {
        let generation = NonZeroU32::MIN;
        (WindowId::new(0, generation), SurfaceId::new(0, generation))
    }

    /// Dropping an unpresented token makes the same window eligible for a dirty retry.
    #[test]
    fn dropping_permit_preserves_dirty_state() {
        let (window, surface) = ids();
        let book = FramePermitBook::new();
        book.register(window, surface, 0)
            .expect("window should register");
        let permit = book.issue(window).expect("permit should issue");
        assert_eq!(permit.presentation_serial(), 1);
        drop(permit);
        assert!(book.is_dirty(window));
        assert_eq!(
            book.issue(window)
                .map(|permit| permit.presentation_serial()),
            Ok(2)
        );
    }

    /// A resize and close each reject the permit created for the previous native target.
    #[test]
    fn resize_and_close_reject_stale_permits() {
        let (window, surface) = ids();
        let book = FramePermitBook::new();
        book.register(window, surface, 1)
            .expect("window should register");
        let stale_resize = book.issue(window).expect("permit should issue");
        let next_surface = SurfaceId::new(1, NonZeroU32::MIN);
        book.reconfigure(window, next_surface, 2)
            .expect("configuration should advance");
        assert_eq!(
            stale_resize.validate(),
            Err(FramePermitError::StalePermit(window))
        );
        drop(stale_resize);
        let stale_close = book.issue(window).expect("permit should issue");
        book.close(window).expect("window should close");
        assert_eq!(
            stale_close.validate(),
            Err(FramePermitError::WindowClosed(window))
        );
    }

    /// Successful presentation clears damage unless another update arrived in flight.
    #[test]
    fn presentation_clears_only_the_damage_it_covers() {
        let (window, surface) = ids();
        let book = FramePermitBook::new();
        book.register(window, surface, 0)
            .expect("window should register");
        let permit = book.issue(window).expect("permit should issue");
        book.mark_dirty(window).expect("window should remain live");
        permit.present().expect("current permit should present");
        assert!(book.is_dirty(window));
    }
}
