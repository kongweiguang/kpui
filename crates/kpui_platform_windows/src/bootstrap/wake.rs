// @author kongweiguang

//! Shared wake/drain ordering and the Windows auto-reset event FFI wrapper.

use kpui_platform::CoalescedWaker;

/// Pure wake latch protocol shared by the Windows host and headless fault tests.
#[derive(Debug, Default)]
pub(crate) struct WakeProtocol {
    latch: CoalescedWaker,
}

impl WakeProtocol {
    /// Arms once, then signals the kernel event before attempting a message post.
    pub(crate) fn produce(&self, set_event: impl FnOnce(), post_message: impl FnOnce()) -> bool {
        self.latch.request_wake_with(|| {
            set_event();
            post_message();
        })
    }

    /// Clears the latch before the consumer begins draining its mailbox.
    pub(crate) fn begin_drain(&self) {
        self.latch.begin_drain();
    }

    /// Resignals a nonempty mailbox after draining, closing the enqueue-at-tail race.
    pub(crate) fn finish_drain(
        &self,
        mailbox_nonempty: bool,
        set_event: impl FnOnce(),
        post_message: impl FnOnce(),
    ) -> bool {
        self.latch.finish_drain_with(mailbox_nonempty, || {
            set_event();
            post_message();
        })
    }

    /// Returns whether the wake latch is armed after any concurrent producer or drain operation.
    pub(crate) fn is_armed(&self) -> bool {
        self.latch.is_pending()
    }
}

#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "This module owns the Win32 kernel event handle boundary"
)]
mod win32 {
    use core::num::NonZeroIsize;
    use core::ptr;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent};

    /// RAII owner for a Windows kernel handle used by the wake wait set.
    #[derive(Debug)]
    pub(crate) struct OwnedHandle {
        raw: NonZeroIsize,
    }

    impl OwnedHandle {
        /// Creates a non-signaled auto-reset event with no inherited handle.
        pub(crate) fn new_auto_reset_event() -> Result<Self, &'static str> {
            // SAFETY: null security/name pointers request default process-local attributes; the returned handle is checked before ownership is recorded.
            let handle = unsafe { CreateEventW(ptr::null(), 0, 0, ptr::null()) };
            let raw = NonZeroIsize::new(handle as isize).ok_or("CreateEventW failed")?;
            Ok(Self { raw })
        }

        /// Signals the event; the owning Arc keeps the handle alive for the call.
        pub(crate) fn set(&self) -> Result<(), &'static str> {
            // SAFETY: `raw` is a live CreateEventW handle owned until this wrapper is dropped.
            let succeeded = unsafe { SetEvent(self.raw_handle()) };
            if succeeded == 0 {
                Err("SetEvent failed")
            } else {
                Ok(())
            }
        }

        /// Returns the live handle for a host-owned wait call.
        pub(crate) fn raw_handle(&self) -> HANDLE {
            self.raw.get() as HANDLE
        }
    }

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            // SAFETY: this wrapper uniquely owns the nonzero handle and Drop runs once.
            let _ = unsafe { CloseHandle(self.raw_handle()) };
        }
    }

    /// Shared auto-reset event owner used by all producer threads.
    #[derive(Debug)]
    pub(crate) struct WakeEvent {
        handle: std::sync::Arc<OwnedHandle>,
    }

    impl WakeEvent {
        /// Creates the event before any producer can request a wake.
        pub(crate) fn new() -> Result<Self, &'static str> {
            Ok(Self {
                handle: std::sync::Arc::new(OwnedHandle::new_auto_reset_event()?),
            })
        }

        /// Signals the kernel event before the host attempts `PostMessageW`.
        pub(crate) fn set(&self) -> Result<(), &'static str> {
            self.handle.set()
        }

        /// Returns the stable wait handle while this owner remains alive.
        pub(crate) fn raw_handle(&self) -> HANDLE {
            self.handle.raw_handle()
        }
    }
}

#[cfg(windows)]
pub(crate) use win32::WakeEvent;
