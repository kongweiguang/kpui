// @author kongweiguang

//! UTF-16 clipboard access with bounded retries and explicit failure outcomes.

use std::fmt;

/// Failure returned by clipboard operations when native data is unavailable or malformed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClipboardError {
    Locked,
    Empty,
    UnsupportedFormat,
    AllocationFailed,
    InvalidUtf16,
}

impl fmt::Display for ClipboardError {
    /// Writes the stable failure category without exposing platform error details.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Locked => "clipboard is locked or unavailable",
            Self::Empty => "clipboard text is empty",
            Self::UnsupportedFormat => "clipboard does not contain Unicode text",
            Self::AllocationFailed => "clipboard memory allocation failed",
            Self::InvalidUtf16 => "clipboard contains invalid UTF-16",
        })
    }
}

impl std::error::Error for ClipboardError {}

const MAX_CLIPBOARD_BYTES: usize = 16 * 1024 * 1024;

/// Adds the UTF-16 terminator and bounds the corresponding movable allocation.
fn clipboard_bytes_for_units(unit_count: usize) -> Result<usize, ClipboardError> {
    unit_count
        .checked_add(1)
        .and_then(|units| units.checked_mul(2))
        .filter(|bytes| *bytes <= MAX_CLIPBOARD_BYTES)
        .ok_or(ClipboardError::AllocationFailed)
}

/// Returns the format error before any clipboard memory is requested.
fn require_unicode_format(is_available: bool) -> Result<(), ClipboardError> {
    is_available
        .then_some(())
        .ok_or(ClipboardError::UnsupportedFormat)
}

/// Decodes a terminated `CF_UNICODETEXT` payload and rejects malformed or empty content.
fn decode_utf16_payload(units: &[u16]) -> Result<String, ClipboardError> {
    let end = units
        .iter()
        .position(|unit| *unit == 0)
        .ok_or(ClipboardError::InvalidUtf16)?;
    if end == 0 {
        return Err(ClipboardError::Empty);
    }
    let reserve = end
        .checked_mul(3)
        .filter(|bytes| *bytes <= MAX_CLIPBOARD_BYTES)
        .ok_or(ClipboardError::AllocationFailed)?;
    let mut text = String::new();
    text.try_reserve_exact(reserve)
        .map_err(|_| ClipboardError::AllocationFailed)?;
    for decoded in char::decode_utf16(units[..end].iter().copied()) {
        text.push(decoded.map_err(|_| ClipboardError::InvalidUtf16)?);
    }
    Ok(text)
}

/// Maps a failed `OpenClipboard` call to the only recoverable public open category.
#[cfg(any(windows, test))]
const fn map_open_error(_win32_error: u32) -> ClipboardError {
    ClipboardError::Locked
}

#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "This module is the isolated Win32 clipboard and global-memory FFI boundary"
)]
mod native {
    use super::{
        ClipboardError, MAX_CLIPBOARD_BYTES, clipboard_bytes_for_units, decode_utf16_payload,
        map_open_error, require_unicode_format,
    };
    use std::thread;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{
        ERROR_ACCESS_DENIED, GetLastError, GlobalFree, HANDLE, HGLOBAL, HWND,
    };
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable,
        OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
    };

    const CF_UNICODETEXT_VALUE: u32 = 13;
    const RETRY_DELAYS_MS: [u64; 7] = [2, 4, 8, 16, 32, 64, 128];

    /// Closes the process clipboard on every return path after a successful open.
    struct ClipboardGuard;

    impl ClipboardGuard {
        /// Opens the clipboard with a short bounded retry for transient access denial.
        fn open(owner: HWND) -> Result<Self, ClipboardError> {
            for attempt in 0..=RETRY_DELAYS_MS.len() {
                // SAFETY: owner is a live window handle on the current UI thread.
                if unsafe { OpenClipboard(owner) } != 0 {
                    return Ok(Self);
                }
                // SAFETY: GetLastError immediately follows the failed OpenClipboard call.
                let error = unsafe { GetLastError() };
                if error != ERROR_ACCESS_DENIED {
                    return Err(map_open_error(error));
                }
                if let Some(delay) = RETRY_DELAYS_MS.get(attempt) {
                    thread::sleep(Duration::from_millis(*delay));
                }
            }
            Err(ClipboardError::Locked)
        }
    }

    impl Drop for ClipboardGuard {
        /// Releases clipboard ownership even when an intermediate operation fails.
        fn drop(&mut self) {
            // SAFETY: this guard exists only after OpenClipboard succeeded on this thread.
            let _ = unsafe { CloseClipboard() };
        }
    }

    /// Owns movable global memory until `SetClipboardData` transfers it to Windows.
    struct GlobalAllocation {
        handle: HGLOBAL,
        owned: bool,
    }

    impl GlobalAllocation {
        /// Allocates a movable block that can be transferred to the clipboard.
        fn new(byte_len: usize) -> Result<Self, ClipboardError> {
            // SAFETY: GlobalAlloc receives a checked nonzero byte count and the movable flag.
            let handle = unsafe { GlobalAlloc(GMEM_MOVEABLE, byte_len) };
            if handle.is_null() {
                return Err(ClipboardError::AllocationFailed);
            }
            Ok(Self {
                handle,
                owned: true,
            })
        }

        /// Locks the block while UTF-16 data is copied into its checked allocation.
        fn lock(&self) -> Result<GlobalLockGuard, ClipboardError> {
            // SAFETY: this handle is a live movable block owned by this guard.
            let pointer = unsafe { GlobalLock(self.handle) };
            if pointer.is_null() {
                return Err(ClipboardError::AllocationFailed);
            }
            Ok(GlobalLockGuard {
                handle: self.handle,
                pointer: pointer.cast(),
            })
        }

        /// Marks the allocation as transferred after `SetClipboardData` succeeds.
        fn transfer_to_clipboard(&mut self) {
            self.owned = false;
        }
    }

    impl Drop for GlobalAllocation {
        /// Frees memory that Windows did not accept as clipboard data.
        fn drop(&mut self) {
            if self.owned {
                // SAFETY: the clipboard has not taken this still-owned global allocation.
                let _ = unsafe { GlobalFree(self.handle) };
            }
        }
    }

    /// Unlocks one successful `GlobalLock` call on every exit path.
    struct GlobalLockGuard {
        handle: HGLOBAL,
        pointer: *mut u16,
    }

    impl GlobalLockGuard {
        /// Returns the locked pointer for a bounded UTF-16 copy.
        fn as_mut_ptr(&mut self) -> *mut u16 {
            self.pointer
        }

        /// Exposes the locked memory as a slice limited by `GlobalSize`.
        fn as_slice(&self, unit_count: usize) -> &[u16] {
            // SAFETY: GlobalSize bounds this count and GlobalLock keeps the returned block stable.
            unsafe { std::slice::from_raw_parts(self.pointer, unit_count) }
        }
    }

    impl Drop for GlobalLockGuard {
        /// Balances the exact `GlobalLock` reference owned by this guard.
        fn drop(&mut self) {
            // SAFETY: this handle was locked once by this guard and remains valid until unlock.
            let _ = unsafe { GlobalUnlock(self.handle) };
        }
    }

    /// Reads a terminated `CF_UNICODETEXT` value without taking ownership of clipboard memory.
    pub(super) fn read_text(owner: HWND) -> Result<String, ClipboardError> {
        let _clipboard = ClipboardGuard::open(owner)?;
        // SAFETY: this query uses the predefined CF_UNICODETEXT format identifier.
        require_unicode_format(unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT_VALUE) } != 0)?;
        // SAFETY: the clipboard is open on this thread and the requested format was advertised.
        let handle = unsafe { GetClipboardData(CF_UNICODETEXT_VALUE) } as HGLOBAL;
        if handle.is_null() {
            return Err(ClipboardError::UnsupportedFormat);
        }
        // SAFETY: GlobalSize accepts the live handle returned by GetClipboardData.
        let byte_len = unsafe { GlobalSize(handle) };
        if byte_len == 0 {
            return Err(ClipboardError::Empty);
        }
        if byte_len > MAX_CLIPBOARD_BYTES || byte_len % 2 != 0 {
            return Err(ClipboardError::InvalidUtf16);
        }
        // SAFETY: the clipboard owns this live movable block during the open guard lifetime.
        let pointer = unsafe { GlobalLock(handle) };
        if pointer.is_null() {
            return Err(ClipboardError::AllocationFailed);
        }
        let locked = GlobalLockGuard {
            handle,
            pointer: pointer.cast(),
        };
        decode_utf16_payload(locked.as_slice(byte_len / 2))
    }

    /// Replaces clipboard contents with a checked UTF-16 `CF_UNICODETEXT` block.
    pub(super) fn write_text(owner: HWND, text: &str) -> Result<(), ClipboardError> {
        let unit_count = text.encode_utf16().count();
        let byte_len = clipboard_bytes_for_units(unit_count)?;
        let unit_count = byte_len / 2;
        let mut allocation = GlobalAllocation::new(byte_len)?;
        {
            let mut locked = allocation.lock()?;
            // SAFETY: the allocation contains unit_count writable UTF-16 slots including the NUL.
            let destination =
                unsafe { std::slice::from_raw_parts_mut(locked.as_mut_ptr(), unit_count) };
            let mut written = 0;
            for unit in text.encode_utf16() {
                destination[written] = unit;
                written += 1;
            }
            destination[written] = 0;
        }
        let _clipboard = ClipboardGuard::open(owner)?;
        // SAFETY: the clipboard is open and EmptyClipboard affects only its current contents.
        if unsafe { EmptyClipboard() } == 0 {
            return Err(ClipboardError::Locked);
        }
        // SAFETY: the unlocked movable allocation is valid for CF_UNICODETEXT transfer.
        let transferred =
            unsafe { SetClipboardData(CF_UNICODETEXT_VALUE, allocation.handle as HANDLE) };
        if transferred.is_null() {
            return Err(ClipboardError::Locked);
        }
        allocation.transfer_to_clipboard();
        Ok(())
    }
}

/// Reads Unicode text from the Windows clipboard.
#[cfg(windows)]
pub fn read_text(owner: windows_sys::Win32::Foundation::HWND) -> Result<String, ClipboardError> {
    native::read_text(owner)
}

/// Replaces the Windows clipboard with Unicode text.
#[cfg(windows)]
pub fn write_text(
    owner: windows_sys::Win32::Foundation::HWND,
    text: &str,
) -> Result<(), ClipboardError> {
    native::write_text(owner, text)
}

#[cfg(test)]
mod tests {
    use super::{
        ClipboardError, clipboard_bytes_for_units, decode_utf16_payload, map_open_error,
        require_unicode_format,
    };

    #[cfg(windows)]
    use windows_sys::Win32::Foundation::HWND;
    #[cfg(windows)]
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow};

    #[cfg(windows)]
    struct ClipboardOwner(HWND);

    #[cfg(windows)]
    impl Drop for ClipboardOwner {
        /// Destroys the hidden owner after all clipboard guards have closed.
        fn drop(&mut self) {
            // SAFETY: the test owns this live, invisible system-class window.
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }

    /// Creates a hidden system-class window to own clipboard mutations.
    #[cfg(windows)]
    fn clipboard_owner() -> ClipboardOwner {
        let class = [83_u16, 84, 65, 84, 73, 67, 0];
        // SAFETY: pointers are valid for the call and the predefined STATIC class needs no module instance.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        assert!(!hwnd.is_null());
        ClipboardOwner(hwnd)
    }

    /// Distinguishes empty, unsupported, malformed, allocation, and locked outcomes.
    #[test]
    fn clipboard_failure_categories_remain_distinct() {
        assert_eq!(map_open_error(5), ClipboardError::Locked);
        assert_eq!(
            require_unicode_format(false),
            Err(ClipboardError::UnsupportedFormat)
        );
        assert_eq!(
            clipboard_bytes_for_units(usize::MAX),
            Err(ClipboardError::AllocationFailed)
        );
        assert_eq!(decode_utf16_payload(&[0]), Err(ClipboardError::Empty));
        assert_eq!(
            decode_utf16_payload(&[0xd800, 0]),
            Err(ClipboardError::InvalidUtf16)
        );
        assert_eq!(
            decode_utf16_payload(&[0x4f60]),
            Err(ClipboardError::InvalidUtf16)
        );
        assert_eq!(decode_utf16_payload(&[]), Err(ClipboardError::InvalidUtf16));
    }

    /// Preserves valid non-ASCII UTF-16 while stopping at the required terminator.
    #[test]
    fn clipboard_utf16_decoder_round_trips_unicode_payload() {
        assert_eq!(
            decode_utf16_payload(&[0x62, 0x69, 0x6e, 0x67, 0x0000, 0x0061]),
            Ok("bing".to_owned())
        );
        assert_eq!(
            decode_utf16_payload(&[0x4f60, 0x597d, 0]),
            Ok("你好".to_owned())
        );
    }

    /// Round trips Unicode through the actual Windows system clipboard.
    #[cfg(windows)]
    #[test]
    #[ignore = "requires an unlocked interactive Windows clipboard"]
    fn windows_clipboard_round_trip() {
        let owner = clipboard_owner();
        super::write_text(owner.0, "中文 clipboard 🪟").expect("clipboard write should succeed");
        assert_eq!(
            super::read_text(owner.0).expect("clipboard read should succeed"),
            "中文 clipboard 🪟"
        );
    }
}
