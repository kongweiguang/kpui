// @author kongweiguang

//! Zero-D3D11 top-down Win32 DIB surface and safe pixel-format conversion.

#![allow(
    unsafe_code,
    reason = "This module owns the permitted Win32 GDI DIB and DC lifetime boundary"
)]

use core::fmt;

/// Maximum width or height accepted for one CPU raster surface.
pub const MAX_RASTER_DIM: u32 = 16_384;

/// Failure while validating or presenting a software DIB surface.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DibSurfaceError {
    /// Width or height exceeds the supported raster range.
    InvalidDimensions,
    /// Pixel or byte length arithmetic overflowed the addressable size.
    DimensionOverflow,
    /// A GDI operation failed while creating, selecting, or presenting the DIB.
    NativeFailure,
    /// The supplied RGBA byte slice has the wrong length for the surface.
    InvalidPixelLength,
}

impl fmt::Display for DibSurfaceError {
    /// Writes a stable explanation suitable for platform error reports.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::InvalidDimensions => "DIB surface dimensions exceed the supported limit",
            Self::DimensionOverflow => "DIB surface byte length overflowed",
            Self::NativeFailure => "Win32 GDI failed to create or present the DIB surface",
            Self::InvalidPixelLength => "DIB upload length does not match the surface dimensions",
        };
        formatter.write_str(message)
    }
}

impl core::error::Error for DibSurfaceError {}

/// CPU-backed premultiplied RGBA image and optional native top-down BGRA DIB.
#[derive(Debug)]
pub struct DibSurface {
    width: u32,
    height: u32,
    bgra: Vec<u8>,
    #[cfg(windows)]
    native: Option<NativeDib>,
}

impl DibSurface {
    /// Creates an empty minimized surface or a checked top-down 32-bit DIB section.
    pub fn new(width: u32, height: u32) -> Result<Self, DibSurfaceError> {
        let byte_len = checked_byte_len(width, height)?;
        let mut bgra = Vec::new();
        bgra.try_reserve_exact(byte_len)
            .map_err(|_| DibSurfaceError::DimensionOverflow)?;
        bgra.resize(byte_len, 0);
        #[cfg(windows)]
        let native = if byte_len == 0 {
            None
        } else {
            Some(NativeDib::new(width, height)?)
        };
        Ok(Self {
            width,
            height,
            bgra,
            #[cfg(windows)]
            native,
        })
    }

    /// Resizes the DIB transactionally; a zero axis releases all native backing resources.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), DibSurfaceError> {
        let byte_len = checked_byte_len(width, height)?;
        if width == self.width && height == self.height {
            return Ok(());
        }
        let mut bgra = Vec::new();
        bgra.try_reserve_exact(byte_len)
            .map_err(|_| DibSurfaceError::DimensionOverflow)?;
        bgra.resize(byte_len, 0);
        #[cfg(windows)]
        let native = if byte_len == 0 {
            None
        } else {
            Some(NativeDib::new(width, height)?)
        };
        self.width = width;
        self.height = height;
        self.bgra = bgra;
        #[cfg(windows)]
        {
            self.native = native;
        }
        Ok(())
    }

    /// Copies premultiplied RGBA pixels into the BGRA DIB storage.
    pub fn upload_rgba(&mut self, rgba: &[u8]) -> Result<(), DibSurfaceError> {
        if rgba.len() != self.bgra.len() {
            return Err(DibSurfaceError::InvalidPixelLength);
        }
        swizzle_rgba_bgra(rgba, &mut self.bgra)?;
        #[cfg(windows)]
        if let Some(native) = &mut self.native {
            native.copy_pixels(&self.bgra);
        }
        Ok(())
    }

    /// Copies the DIB bitmap to a window client area using `BitBlt` and a scoped window HDC.
    #[cfg(windows)]
    pub fn present(&self, hwnd: isize) -> Result<(), DibSurfaceError> {
        let Some(native) = &self.native else {
            return Ok(());
        };
        let window = WindowHdc::new(hwnd as windows_sys::Win32::Foundation::HWND)?;
        // SAFETY: both DCs are live RAII handles and the DIB dimensions were range-checked at creation.
        let copied = unsafe {
            windows_sys::Win32::Graphics::Gdi::BitBlt(
                window.handle,
                0,
                0,
                self.width as i32,
                self.height as i32,
                native.memory.handle,
                0,
                0,
                windows_sys::Win32::Graphics::Gdi::SRCCOPY,
            )
        };
        if copied == 0 {
            return Err(DibSurfaceError::NativeFailure);
        }
        Ok(())
    }

    /// Returns the surface width in physical pixels.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Returns the surface height in physical pixels.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Returns top-down row-major premultiplied BGRA bytes.
    #[must_use]
    pub fn bgra_bytes(&self) -> &[u8] {
        &self.bgra
    }

    /// Returns whether this surface currently owns a native bitmap and memory DC.
    #[must_use]
    pub fn has_backing_section(&self) -> bool {
        #[cfg(windows)]
        {
            self.native.is_some()
        }
        #[cfg(not(windows))]
        {
            !self.bgra.is_empty()
        }
    }
}

/// Swizzles RGBA and BGRA byte groups in either direction with a checked output length.
pub fn swizzle_rgba_bgra(source: &[u8], destination: &mut [u8]) -> Result<(), DibSurfaceError> {
    if source.len() != destination.len() || !source.len().is_multiple_of(4) {
        return Err(DibSurfaceError::InvalidPixelLength);
    }
    for (input, output) in source.chunks_exact(4).zip(destination.chunks_exact_mut(4)) {
        output.copy_from_slice(&[input[2], input[1], input[0], input[3]]);
    }
    Ok(())
}

/// Validates dimensions and computes exact row-major 32-bit storage length.
fn checked_byte_len(width: u32, height: u32) -> Result<usize, DibSurfaceError> {
    if width == 0 || height == 0 {
        return if width == 0 && height == 0 {
            Ok(0)
        } else {
            Err(DibSurfaceError::InvalidDimensions)
        };
    }
    if width > MAX_RASTER_DIM || height > MAX_RASTER_DIM {
        return Err(DibSurfaceError::InvalidDimensions);
    }
    usize::try_from(width)
        .ok()
        .and_then(|w| usize::try_from(height).ok().and_then(|h| w.checked_mul(h)))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or(DibSurfaceError::DimensionOverflow)
}

#[cfg(windows)]
#[derive(Debug)]
struct OwnedMemoryDc {
    handle: windows_sys::Win32::Graphics::Gdi::HDC,
}

#[cfg(windows)]
impl OwnedMemoryDc {
    /// Creates a compatible memory DC whose lifetime ends with this owner.
    fn new() -> Result<Self, DibSurfaceError> {
        // SAFETY: a null source DC asks GDI for a compatible memory DC without borrowing caller state.
        let handle =
            unsafe { windows_sys::Win32::Graphics::Gdi::CreateCompatibleDC(core::ptr::null_mut()) };
        if handle.is_null() {
            return Err(DibSurfaceError::NativeFailure);
        }
        Ok(Self { handle })
    }
}

#[cfg(windows)]
impl Drop for OwnedMemoryDc {
    fn drop(&mut self) {
        // SAFETY: this owner stores one live CreateCompatibleDC result and deletes it exactly once.
        let _ = unsafe { windows_sys::Win32::Graphics::Gdi::DeleteDC(self.handle) };
    }
}

#[cfg(windows)]
#[derive(Debug)]
struct OwnedBitmap {
    handle: windows_sys::Win32::Graphics::Gdi::HBITMAP,
}

#[cfg(windows)]
impl Drop for OwnedBitmap {
    fn drop(&mut self) {
        // SAFETY: this owner stores one live CreateDIBSection result, deselected before field drop.
        let _ = unsafe { windows_sys::Win32::Graphics::Gdi::DeleteObject(self.handle.cast()) };
    }
}

#[cfg(windows)]
#[derive(Debug)]
struct WindowHdc {
    hwnd: windows_sys::Win32::Foundation::HWND,
    handle: windows_sys::Win32::Graphics::Gdi::HDC,
}

#[cfg(windows)]
impl WindowHdc {
    /// Acquires a window DC and rejects a null HWND or failed GDI acquisition.
    fn new(hwnd: windows_sys::Win32::Foundation::HWND) -> Result<Self, DibSurfaceError> {
        if hwnd.is_null() {
            return Err(DibSurfaceError::NativeFailure);
        }
        // SAFETY: the caller supplies a live HWND for the duration of this short presentation call.
        let handle = unsafe { windows_sys::Win32::Graphics::Gdi::GetDC(hwnd) };
        if handle.is_null() {
            return Err(DibSurfaceError::NativeFailure);
        }
        Ok(Self { hwnd, handle })
    }
}

#[cfg(windows)]
impl Drop for WindowHdc {
    fn drop(&mut self) {
        // SAFETY: this DC was acquired from this HWND and is released exactly once.
        let _ = unsafe { windows_sys::Win32::Graphics::Gdi::ReleaseDC(self.hwnd, self.handle) };
    }
}

#[cfg(windows)]
#[derive(Debug)]
struct NativeDib {
    memory: OwnedMemoryDc,
    bitmap: OwnedBitmap,
    old_bitmap: windows_sys::Win32::Graphics::Gdi::HGDIOBJ,
    bits: core::ptr::NonNull<u8>,
    byte_len: usize,
}

#[cfg(windows)]
impl NativeDib {
    /// Creates and selects a top-down 32-bit `BI_RGB` section into an owned compatible DC.
    fn new(width: u32, height: u32) -> Result<Self, DibSurfaceError> {
        let byte_len = checked_byte_len(width, height)?;
        let memory = OwnedMemoryDc::new()?;
        let info = dib_info(width, height, byte_len)?;
        let mut raw_bits = core::ptr::null_mut();
        // SAFETY: info lives through the call, the output slot is writable, and no file mapping is supplied.
        let bitmap = unsafe {
            windows_sys::Win32::Graphics::Gdi::CreateDIBSection(
                memory.handle,
                &info,
                windows_sys::Win32::Graphics::Gdi::DIB_RGB_COLORS,
                &mut raw_bits,
                core::ptr::null_mut(),
                0,
            )
        };
        if bitmap.is_null() {
            return Err(DibSurfaceError::NativeFailure);
        }
        let bitmap_owner = OwnedBitmap { handle: bitmap };
        let bits =
            core::ptr::NonNull::new(raw_bits.cast::<u8>()).ok_or(DibSurfaceError::NativeFailure)?;
        // SAFETY: bitmap is a live DIB section and memory is its compatible DC; selection is reverted in Drop.
        let old_bitmap = unsafe {
            windows_sys::Win32::Graphics::Gdi::SelectObject(memory.handle, bitmap.cast())
        };
        if old_bitmap.is_null() || old_bitmap as isize == -1 {
            return Err(DibSurfaceError::NativeFailure);
        }
        Ok(Self {
            memory,
            bitmap: bitmap_owner,
            old_bitmap,
            bits,
            byte_len,
        })
    }

    /// Copies the checked shadow buffer into the DIB section's stable mapped pixel range.
    fn copy_pixels(&mut self, source: &[u8]) {
        if source.len() != self.byte_len {
            return;
        }
        // SAFETY: CreateDIBSection returned this pointer for byte_len writable bytes; bitmap ownership keeps it alive.
        let destination =
            unsafe { core::slice::from_raw_parts_mut(self.bits.as_ptr(), self.byte_len) };
        destination.copy_from_slice(source);
    }
}

#[cfg(windows)]
impl Drop for NativeDib {
    fn drop(&mut self) {
        // SAFETY: memory owns the DC and old_bitmap is the object displaced by this DIB selection.
        let _ = unsafe {
            windows_sys::Win32::Graphics::Gdi::SelectObject(self.memory.handle, self.old_bitmap)
        };
        let _ = &self.bitmap;
    }
}

#[cfg(windows)]
fn dib_info(
    width: u32,
    height: u32,
    byte_len: usize,
) -> Result<windows_sys::Win32::Graphics::Gdi::BITMAPINFO, DibSurfaceError> {
    use core::mem::size_of;
    use windows_sys::Win32::Graphics::Gdi::{BITMAPINFO, BITMAPINFOHEADER, RGBQUAD};
    Ok(BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: u32::try_from(size_of::<BITMAPINFOHEADER>())
                .map_err(|_| DibSurfaceError::DimensionOverflow)?,
            biWidth: i32::try_from(width).map_err(|_| DibSurfaceError::InvalidDimensions)?,
            biHeight: -i32::try_from(height).map_err(|_| DibSurfaceError::InvalidDimensions)?,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: windows_sys::Win32::Graphics::Gdi::BI_RGB,
            biSizeImage: u32::try_from(byte_len).map_err(|_| DibSurfaceError::DimensionOverflow)?,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [RGBQUAD {
            rgbBlue: 0,
            rgbGreen: 0,
            rgbRed: 0,
            rgbReserved: 0,
        }],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms the safe swizzle reverses exactly back to the source RGBA bytes.
    #[test]
    fn rgba_bgra_swizzle_round_trips() {
        let rgba = [1, 2, 3, 4, 20, 30, 40, 50];
        let mut bgra = [0; 8];
        swizzle_rgba_bgra(&rgba, &mut bgra).unwrap();
        assert_eq!(bgra, [3, 2, 1, 4, 40, 30, 20, 50]);
        let mut restored = [0; 8];
        swizzle_rgba_bgra(&bgra, &mut restored).unwrap();
        assert_eq!(restored, rgba);
    }

    /// Confirms minimized dimensions release the previous pixel and native backing storage.
    #[test]
    fn zero_sized_resize_releases_backing_section() {
        let mut surface = DibSurface::new(3, 2).unwrap();
        assert!(surface.has_backing_section());
        surface.resize(0, 0).unwrap();
        assert_eq!((surface.width(), surface.height()), (0, 0));
        assert!(surface.bgra_bytes().is_empty());
        assert!(!surface.has_backing_section());
    }

    /// Confirms dimensions beyond the raster contract are rejected before allocation.
    #[test]
    fn oversized_dimensions_fail_without_allocation() {
        assert_eq!(
            DibSurface::new(MAX_RASTER_DIM + 1, 1).err(),
            Some(DibSurfaceError::InvalidDimensions)
        );
        assert_eq!(
            DibSurface::new(u32::MAX, u32::MAX).err(),
            Some(DibSurfaceError::InvalidDimensions)
        );
    }

    /// Presents upload, steady-size reuse, resize, and `BitBlt` through a disposable hidden window.
    #[cfg(windows)]
    #[test]
    fn win32_create_upload_resize_and_present_smoke_test() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_POPUP,
        };

        let class = [83_u16, 84, 65, 84, 73, 67, 0];
        let title = [0_u16];
        // SAFETY: the built-in STATIC class and nul-terminated strings remain valid during creation.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                0,
                0,
                3,
                2,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                core::ptr::null(),
            )
        };
        if hwnd.is_null() {
            // A null HWND means this Windows session has no desktop DC for a presentation smoke test.
            return;
        }

        let mut surface = DibSurface::new(2, 2).unwrap();
        let original_bits = surface.native.as_ref().map(|native| native.bits);
        surface
            .upload_rgba(&[
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
            ])
            .unwrap();
        surface.present(hwnd as isize).unwrap();
        surface.resize(2, 2).unwrap();
        assert_eq!(
            surface.native.as_ref().map(|native| native.bits),
            original_bits
        );
        surface.resize(3, 2).unwrap();
        surface
            .upload_rgba(&[
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255, 16, 32, 48,
                255, 64, 80, 96, 255,
            ])
            .unwrap();
        surface.present(hwnd as isize).unwrap();
        // SAFETY: hwnd is the live window created above and is destroyed exactly once here.
        let destroyed = unsafe { DestroyWindow(hwnd) };
        assert_ne!(destroyed, 0);
    }
}
