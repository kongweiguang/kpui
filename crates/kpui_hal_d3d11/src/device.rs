// @author kongweiguang

//! Hardware-first device selection and event-driven device-loss recovery.

use kpui_platform::Deadline;
use kpui_render::{DeviceGeneration, GpuResourceLedger};

/// `DXGI_ERROR_DEVICE_REMOVED` from dxgi.h.
pub const DXGI_ERROR_DEVICE_REMOVED: i32 = 0x887a_0005u32 as i32;
/// `DXGI_ERROR_DEVICE_RESET` from dxgi.h.
pub const DXGI_ERROR_DEVICE_RESET: i32 = 0x887a_0007u32 as i32;
const RETRY_LIMIT: u8 = 5;
const INITIAL_DELAY_MS: u64 = 350;
const MAX_DELAY_MS: u64 = 1_400;

/// Non-blocking recovery result for the host timer scheduler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryStep {
    /// The deadline has not elapsed; the caller should keep processing events.
    Waiting(Deadline),
    /// Device creation succeeded and the retry counter was reset.
    Recovered,
    /// The bounded retry budget was exhausted.
    Exhausted,
    /// No device-loss recovery was pending.
    Idle,
}

/// Bounded 350/700/1400ms device recovery schedule, independent of any blocking wait primitive.
#[derive(Clone, Debug, Default)]
pub struct DeviceLossRecovery {
    next_deadline: Option<Deadline>,
    scheduled_attempts: u8,
    generation: DeviceGeneration,
}

impl DeviceLossRecovery {
    /// Records device removal/reset and returns the first non-blocking retry deadline.
    pub fn device_lost(
        &mut self,
        hresult: i32,
        now_ms: u64,
        ledger: &GpuResourceLedger,
    ) -> Option<Deadline> {
        if hresult != DXGI_ERROR_DEVICE_REMOVED && hresult != DXGI_ERROR_DEVICE_RESET {
            return None;
        }
        if self.next_deadline.is_none() {
            self.generation = ledger.bump_device_generation();
            self.scheduled_attempts = 1;
            self.next_deadline = Some(Deadline::from_millis(
                now_ms.saturating_add(INITIAL_DELAY_MS),
            ));
        }
        self.next_deadline
    }

    /// Advances recovery at a timer delivery without sleeping or spinning on the UI thread.
    pub fn timer_fired(&mut self, now_ms: u64, device_created: bool) -> RecoveryStep {
        let Some(deadline) = self.next_deadline else {
            return RecoveryStep::Idle;
        };
        if now_ms < deadline.millis() {
            return RecoveryStep::Waiting(deadline);
        }
        if device_created {
            self.next_deadline = None;
            self.scheduled_attempts = 0;
            return RecoveryStep::Recovered;
        }
        if self.scheduled_attempts >= RETRY_LIMIT {
            self.next_deadline = None;
            return RecoveryStep::Exhausted;
        }
        let shift = u32::from(self.scheduled_attempts.min(2));
        let delay = (INITIAL_DELAY_MS << shift).min(MAX_DELAY_MS);
        self.scheduled_attempts += 1;
        let next = Deadline::from_millis(now_ms.saturating_add(delay));
        self.next_deadline = Some(next);
        RecoveryStep::Waiting(next)
    }

    /// Returns the generation advanced when the device was lost.
    #[must_use]
    pub const fn device_generation(&self) -> DeviceGeneration {
        self.generation
    }

    /// Returns the pending scheduler deadline, if a recovery retry is active.
    #[must_use]
    pub const fn deadline(&self) -> Option<Deadline> {
        self.next_deadline
    }

    /// Returns whether a timer retry is pending.
    #[must_use]
    pub const fn is_pending(&self) -> bool {
        self.next_deadline.is_some()
    }
}

#[cfg(windows)]
#[derive(Debug)]
pub(crate) struct NativeDevice {
    pub(crate) device: super::com::ComPtr,
    pub(crate) context: super::com::ComPtr,
    pub(crate) is_warp: bool,
}

#[cfg(windows)]
impl NativeDevice {
    /// Creates the requested device and retains whether DXGI selected Microsoft WARP.
    pub(crate) fn create(force_warp: bool) -> Result<Self, i32> {
        let (device, context, is_warp) = super::com::create_device(force_warp)?;
        Ok(Self {
            device,
            context,
            is_warp,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Proves device reset advances the generation and schedules a non-blocking 350ms deadline.
    #[test]
    fn device_removed_orphans_generation_and_returns_first_deadline() {
        let ledger = GpuResourceLedger::new();
        let lease = ledger.allocate(64).unwrap();
        let mut recovery = DeviceLossRecovery::default();
        let deadline = recovery
            .device_lost(DXGI_ERROR_DEVICE_REMOVED, 1_000, &ledger)
            .unwrap();
        assert_eq!(deadline, Deadline::from_millis(1_350));
        assert_eq!(ledger.device_generation().0, 2);
        assert_eq!(ledger.active_unretired_bytes(), 0);
        assert_eq!(ledger.device_lost_orphaned_bytes(), 64);
        assert!(ledger.retire_orphaned(lease).is_ok());
        assert_eq!(ledger.device_lost_orphaned_bytes(), 0);
        assert_eq!(
            recovery.timer_fired(1_349, false),
            RecoveryStep::Waiting(deadline)
        );
        assert_eq!(recovery.timer_fired(1_350, true), RecoveryStep::Recovered);
    }
}
