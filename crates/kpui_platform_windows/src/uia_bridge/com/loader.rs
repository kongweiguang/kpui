// @author kongweiguang

//! Lazy `UIAutomationCore` and `OleAut32` export resolution without static accessibility links.

use super::abi::{RawElementProviderSimple, Variant};
use super::provider::{ComProvider, release_simple};
use core::ffi::c_void;
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

/// Function signature declared by `UIAutomationCoreApi.h` for `WM_GETOBJECT`.
type ReturnRawElementProvider =
    unsafe extern "system" fn(HWND, WPARAM, LPARAM, *mut RawElementProviderSimple) -> LRESULT;

/// Function signature declared by UIAutomationCoreApi.h for provider disconnection.
type DisconnectProvider = unsafe extern "system" fn(*mut RawElementProviderSimple) -> i32;

struct UiaApi {
    return_raw: ReturnRawElementProvider,
    disconnect: DisconnectProvider,
}

struct OleApi {
    allocate: unsafe extern "system" fn(*const u16, u32) -> *mut u16,
    free: unsafe extern "system" fn(*mut u16),
}

static UIA_API: OnceLock<Option<UiaApi>> = OnceLock::new();
static OLE_API: OnceLock<Option<OleApi>> = OnceLock::new();

/// Calls `UiaReturnRawElementProvider` and releases the initial COM reference on failure.
pub(super) fn return_raw_provider(
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
    provider: *mut RawElementProviderSimple,
) -> LRESULT {
    let Some(api) = UIA_API.get_or_init(load_uia_api).as_ref() else {
        // SAFETY: `provider` is the initial live reference returned by create_provider.
        unsafe { release_simple(provider) };
        return 0;
    };
    // SAFETY: the SDK function receives a live HWND and the provider's initial COM reference.
    let result = unsafe { (api.return_raw)(hwnd, wparam, lparam, provider) };
    if result == 0 {
        // SAFETY: a zero result leaves the initial provider reference with this caller.
        unsafe { release_simple(provider) };
    }
    result
}

/// Disconnects one still-live provider through the dynamically loaded UIA export.
pub(super) fn disconnect_provider(provider: &ComProvider) {
    if let Some(api) = UIA_API.get_or_init(load_uia_api).as_ref() {
        // SAFETY: the upgraded provider Arc pins its interface storage during this SDK call.
        let _ = unsafe { (api.disconnect)(provider.simple_interface()) };
    }
}

/// Initializes an empty VARIANT with an owned BSTR, returning false when allocation fails.
pub(super) fn set_bstr(variant: &mut Variant, value: &str) -> bool {
    let Some(api) = OLE_API.get_or_init(load_ole_api).as_ref() else {
        return false;
    };
    let utf16: Vec<u16> = value.encode_utf16().collect();
    let Ok(length) = u32::try_from(utf16.len()) else {
        return false;
    };
    let source = if utf16.is_empty() {
        core::ptr::null()
    } else {
        utf16.as_ptr()
    };
    // SAFETY: `source` covers `length` UTF-16 units and SysAllocStringLen copies them.
    let bstr = unsafe { (api.allocate)(source, length) };
    if bstr.is_null() {
        return false;
    }
    variant.vt = super::abi::VT_BSTR;
    variant.value = super::abi::VariantValue { bstr };
    true
}

/// Releases an owned BSTR when a provider becomes stale during property construction.
pub(super) fn free_bstr(value: *mut u16) {
    if !value.is_null()
        && let Some(api) = OLE_API.get_or_init(load_ole_api).as_ref()
    {
        // SAFETY: this pointer was allocated by the matching SysAllocStringLen export.
        unsafe { (api.free)(value) };
    }
}

/// Loads `UIAutomationCore` once and validates both required exports before publishing the table.
fn load_uia_api() -> Option<UiaApi> {
    let module = load_module("uiautomationcore.dll")?;
    // SAFETY: `module` is pinned for process lifetime and the symbol names are NUL-terminated.
    let return_address =
        unsafe { GetProcAddress(module, c"UiaReturnRawElementProvider".as_ptr().cast()) }?;
    // SAFETY: the SDK declaration fixes the exact exported WINAPI signature and ABI.
    let return_raw = unsafe {
        std::mem::transmute::<unsafe extern "system" fn() -> isize, ReturnRawElementProvider>(
            return_address,
        )
    };
    // SAFETY: `module` is pinned for process lifetime and the symbol name is NUL-terminated.
    let disconnect_address =
        unsafe { GetProcAddress(module, c"UiaDisconnectProvider".as_ptr().cast()) }?;
    // SAFETY: the SDK declaration fixes the exact exported WINAPI signature and ABI.
    let disconnect = unsafe {
        std::mem::transmute::<unsafe extern "system" fn() -> isize, DisconnectProvider>(
            disconnect_address,
        )
    };
    Some(UiaApi {
        return_raw,
        disconnect,
    })
}

/// Loads `OleAut32` lazily so safe semantic publication does not load automation libraries.
fn load_ole_api() -> Option<OleApi> {
    let module = load_module("oleaut32.dll")?;
    // SAFETY: `module` is pinned for process lifetime and the symbol name is NUL-terminated.
    let allocate_address = unsafe { GetProcAddress(module, c"SysAllocStringLen".as_ptr().cast()) }?;
    // SAFETY: OleAut32 exports this exact stdcall-compatible BSTR allocator signature.
    let allocate = unsafe {
        std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn(*const u16, u32) -> *mut u16,
        >(allocate_address)
    };
    // SAFETY: `module` is pinned for process lifetime and the symbol name is NUL-terminated.
    let free_address = unsafe { GetProcAddress(module, c"SysFreeString".as_ptr().cast()) }?;
    // SAFETY: OleAut32 exports this exact stdcall-compatible BSTR release signature.
    let free = unsafe {
        std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn(*mut u16),
        >(free_address)
    };
    Some(OleApi { allocate, free })
}

/// Loads one system DLL and intentionally keeps its handle alive for cached function pointers.
fn load_module(name: &str) -> Option<HMODULE> {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is NUL-terminated for the duration of LoadLibraryW.
    let module = unsafe { LoadLibraryW(wide.as_ptr()) };
    if module.is_null() { None } else { Some(module) }
}

/// Keeps the imported opaque C type visible to the FFI signature checker.
const _: Option<unsafe extern "system" fn(*mut c_void)> = None;
