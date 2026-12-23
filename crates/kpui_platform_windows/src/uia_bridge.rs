// @author kongweiguang

//! Native UI Automation bridge with safe semantic state available on every target.

mod registry;
mod semantic;
mod tree;

#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "This module is the isolated Windows UI Automation COM ABI boundary"
)]
mod com;

pub use registry::{UiaRegistry, UiaRegistryError, UiaWindowState};
pub use semantic::{
    REDACTED_VALUE, UiaFlags, UiaRole, UiaSemanticNode, UiaSemanticTree, UiaTreeError,
};
pub use tree::UiaSemanticTreeBuilder;

const WM_GETOBJECT_VALUE: u32 = 0x003d;
pub const UIA_ROOT_OBJECT_ID: isize = -25;

/// Classifies the synchronous root-provider query without accepting fragment object IDs.
#[must_use]
pub const fn is_root_object_query(message: u32, lparam: isize) -> bool {
    message == WM_GETOBJECT_VALUE && lparam == UIA_ROOT_OBJECT_ID
}

/// Decodes the signed virtual-desktop point packed in a Win32 mouse lParam.
#[must_use]
pub(crate) fn physical_point_from_lparam(lparam: isize) -> kpui_types::Point<kpui_types::DevicePx> {
    let packed = lparam as u32;
    kpui_types::Point::new(
        kpui_types::DevicePx((packed as u16 as i16) as i32),
        kpui_types::DevicePx(((packed >> 16) as u16 as i16) as i32),
    )
}

/// Routes `WM_GETOBJECT` directly to the globally published tree and native COM return function.
#[cfg(windows)]
pub(crate) fn route_getobject(
    window: kpui_types::WindowId,
    hwnd: windows_sys::Win32::Foundation::HWND,
    wparam: usize,
    lparam: isize,
) -> Option<isize> {
    route_root_query_with(WM_GETOBJECT_VALUE, lparam, || {
        UiaRegistry::global().on_wm_getobject(window, hwnd as isize, wparam, lparam)
    })
}

/// Keeps the root-object callback on the caller's synchronous stack and bypasses other IDs.
fn route_root_query_with(
    message: u32,
    lparam: isize,
    return_root: impl FnOnce() -> isize,
) -> Option<isize> {
    is_root_object_query(message, lparam).then(return_root)
}

/// Disconnects the registered provider before its HWND generation is retired.
#[cfg(windows)]
pub(crate) fn disconnect_window(window: kpui_types::WindowId) {
    let _ = UiaRegistry::global().disconnect_window(window);
}

#[cfg(test)]
mod tests {
    use super::{UIA_ROOT_OBJECT_ID, is_root_object_query, route_root_query_with};
    use std::cell::Cell;

    /// Keeps root queries synchronous and ignores `WM_GETOBJECT` fragment identifiers.
    #[test]
    fn wm_getobject_root_classification_is_exact() {
        assert!(is_root_object_query(0x003d, UIA_ROOT_OBJECT_ID));
        assert!(!is_root_object_query(0x003d, 1));
        assert!(!is_root_object_query(0x0200, UIA_ROOT_OBJECT_ID));
        let calls = Cell::new(0);
        let result = route_root_query_with(0x003d, UIA_ROOT_OBJECT_ID, || {
            calls.set(calls.get() + 1);
            7
        });
        assert_eq!(result, Some(7));
        assert_eq!(calls.get(), 1);
        let ignored = route_root_query_with(0x003d, 1, || {
            calls.set(calls.get() + 1);
            9
        });
        assert_eq!(ignored, None);
        assert_eq!(calls.get(), 1);
    }
}
