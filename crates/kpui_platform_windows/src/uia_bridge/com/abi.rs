// @author kongweiguang

//! Raw Windows UI Automation ABI records verified against UIAutomationCore.h.

use core::ffi::c_void;

/// GUID layout used by the SDK's REFIID parameters.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

/// `IUnknown` identity from the Windows SDK.
pub(super) const IID_IUNKNOWN: Guid = Guid {
    data1: 0,
    data2: 0,
    data3: 0,
    data4: [0xc0, 0, 0, 0, 0, 0, 0, 0x46],
};

/// `IRawElementProviderSimple` identity from UIAutomationCore.h.
pub(super) const IID_RAW_PROVIDER_SIMPLE: Guid = Guid {
    data1: 0xd6dd_68d1,
    data2: 0x86fd,
    data3: 0x4332,
    data4: [0x86, 0x66, 0x9a, 0xbe, 0xde, 0xa2, 0xd2, 0x4c],
};

/// `IRawElementProviderFragment` identity from UIAutomationCore.h.
pub(super) const IID_RAW_PROVIDER_FRAGMENT: Guid = Guid {
    data1: 0xf706_3da8,
    data2: 0x8359,
    data3: 0x439c,
    data4: [0x92, 0x97, 0xbb, 0xc5, 0x29, 0x9a, 0x7d, 0x87],
};

/// `IRawElementProviderFragmentRoot` identity from UIAutomationCore.h.
pub(super) const IID_RAW_PROVIDER_FRAGMENT_ROOT: Guid = Guid {
    data1: 0x620c_e2a5,
    data2: 0xab8f,
    data3: 0x40a9,
    data4: [0x86, 0xcb, 0xde, 0x3c, 0x75, 0x59, 0x9b, 0x58],
};

/// `IInvokeProvider` identity from UIAutomationCore.h.
pub(super) const IID_INVOKE_PROVIDER: Guid = Guid {
    data1: 0x54fc_b24b,
    data2: 0xe18e,
    data3: 0x47a2,
    data4: [0xb4, 0xd3, 0xec, 0xcb, 0xe7, 0x75, 0x99, 0xa2],
};

/// Raw Simple interface pointer prefix.
#[repr(C)]
pub(super) struct RawElementProviderSimple {
    pub vtable: *const RawElementProviderSimpleVTable,
}

/// SDK-ordered `IUnknown` and `IRawElementProviderSimple` methods.
#[repr(C)]
pub(super) struct RawElementProviderSimpleVTable {
    pub query_interface: unsafe extern "system" fn(
        *mut RawElementProviderSimple,
        *const Guid,
        *mut *mut c_void,
    ) -> i32,
    pub add_ref: unsafe extern "system" fn(*mut RawElementProviderSimple) -> u32,
    pub release: unsafe extern "system" fn(*mut RawElementProviderSimple) -> u32,
    pub get_provider_options:
        unsafe extern "system" fn(*mut RawElementProviderSimple, *mut i32) -> i32,
    pub get_pattern_provider:
        unsafe extern "system" fn(*mut RawElementProviderSimple, i32, *mut *mut c_void) -> i32,
    pub get_property_value:
        unsafe extern "system" fn(*mut RawElementProviderSimple, i32, *mut Variant) -> i32,
    pub get_host_raw_element_provider: unsafe extern "system" fn(
        *mut RawElementProviderSimple,
        *mut *mut RawElementProviderSimple,
    ) -> i32,
}

/// Raw Fragment interface pointer prefix.
#[repr(C)]
pub(super) struct RawElementProviderFragment {
    pub vtable: *const RawElementProviderFragmentVTable,
}

/// SDK-ordered `IUnknown` and `IRawElementProviderFragment` methods.
#[repr(C)]
pub(super) struct RawElementProviderFragmentVTable {
    pub query_interface: unsafe extern "system" fn(
        *mut RawElementProviderFragment,
        *const Guid,
        *mut *mut c_void,
    ) -> i32,
    pub add_ref: unsafe extern "system" fn(*mut RawElementProviderFragment) -> u32,
    pub release: unsafe extern "system" fn(*mut RawElementProviderFragment) -> u32,
    pub navigate: unsafe extern "system" fn(
        *mut RawElementProviderFragment,
        i32,
        *mut *mut RawElementProviderFragment,
    ) -> i32,
    pub get_runtime_id:
        unsafe extern "system" fn(*mut RawElementProviderFragment, *mut *mut SafeArray) -> i32,
    pub get_bounding_rectangle:
        unsafe extern "system" fn(*mut RawElementProviderFragment, *mut UiaRect) -> i32,
    pub get_embedded_fragment_roots:
        unsafe extern "system" fn(*mut RawElementProviderFragment, *mut *mut SafeArray) -> i32,
    pub set_focus: unsafe extern "system" fn(*mut RawElementProviderFragment) -> i32,
    pub get_fragment_root: unsafe extern "system" fn(
        *mut RawElementProviderFragment,
        *mut *mut RawElementProviderFragmentRoot,
    ) -> i32,
}

/// Raw `FragmentRoot` interface pointer prefix.
#[repr(C)]
pub(super) struct RawElementProviderFragmentRoot {
    pub vtable: *const RawElementProviderFragmentRootVTable,
}

/// SDK-ordered root vtable; the SDK declares this interface directly over `IUnknown`.
#[repr(C)]
pub(super) struct RawElementProviderFragmentRootVTable {
    pub query_interface: unsafe extern "system" fn(
        *mut RawElementProviderFragmentRoot,
        *const Guid,
        *mut *mut c_void,
    ) -> i32,
    pub add_ref: unsafe extern "system" fn(*mut RawElementProviderFragmentRoot) -> u32,
    pub release: unsafe extern "system" fn(*mut RawElementProviderFragmentRoot) -> u32,
    pub element_provider_from_point: unsafe extern "system" fn(
        *mut RawElementProviderFragmentRoot,
        f64,
        f64,
        *mut *mut RawElementProviderFragment,
    ) -> i32,
    pub get_focus: unsafe extern "system" fn(
        *mut RawElementProviderFragmentRoot,
        *mut *mut RawElementProviderFragment,
    ) -> i32,
}

/// Raw Invoke interface pointer prefix.
#[repr(C)]
pub(super) struct InvokeProvider {
    pub vtable: *const InvokeProviderVTable,
}

/// SDK-ordered `IUnknown` and `IInvokeProvider` methods.
#[repr(C)]
pub(super) struct InvokeProviderVTable {
    pub query_interface:
        unsafe extern "system" fn(*mut InvokeProvider, *const Guid, *mut *mut c_void) -> i32,
    pub add_ref: unsafe extern "system" fn(*mut InvokeProvider) -> u32,
    pub release: unsafe extern "system" fn(*mut InvokeProvider) -> u32,
    pub invoke: unsafe extern "system" fn(*mut InvokeProvider) -> i32,
}

/// Physical rectangle layout used by `IRawElementProviderFragment`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct UiaRect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

/// Opaque SAFEARRAY handle returned as null for absent optional arrays.
#[repr(C)]
pub(super) struct SafeArray {
    _private: [u8; 0],
}

/// VARIANT union members used by `GetPropertyValue`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) union VariantValue {
    pub bstr: *mut u16,
    pub i4: i32,
    pub boolean: i16,
    pub words: [usize; 2],
}

/// Architecture-correct VARIANT header and union representation.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Variant {
    pub vt: u16,
    pub reserved: [u16; 3],
    pub value: VariantValue,
}

impl Variant {
    /// Creates a fully initialized `VT_EMPTY` value without invoking `OleAut32`.
    pub(super) const fn empty() -> Self {
        Self {
            vt: 0,
            reserved: [0; 3],
            value: VariantValue { words: [0; 2] },
        }
    }
}

pub(super) const S_OK: i32 = 0;
pub(super) const E_POINTER: i32 = 0x8000_4003_u32 as i32;
pub(super) const E_NOINTERFACE: i32 = 0x8000_4002_u32 as i32;
pub(super) const E_INVALIDARG: i32 = 0x8007_0057_u32 as i32;
pub(super) const E_OUTOFMEMORY: i32 = 0x8007_000e_u32 as i32;
pub(super) const UIA_E_ELEMENTNOTAVAILABLE: i32 = 0x8004_0201_u32 as i32;
pub(super) const PROVIDER_OPTIONS_SERVER_SIDE: i32 = 0x2;
pub(super) const UIA_INVOKE_PATTERN_ID: i32 = 10_000;
pub(super) const UIA_CONTROL_TYPE_PROPERTY_ID: i32 = 30_003;
pub(super) const UIA_NAME_PROPERTY_ID: i32 = 30_005;
pub(super) const UIA_IS_KEYBOARD_FOCUSABLE_PROPERTY_ID: i32 = 30_009;
pub(super) const UIA_IS_ENABLED_PROPERTY_ID: i32 = 30_010;
pub(super) const UIA_IS_PASSWORD_PROPERTY_ID: i32 = 30_019;
pub(super) const UIA_IS_OFFSCREEN_PROPERTY_ID: i32 = 30_022;
pub(super) const UIA_VALUE_VALUE_PROPERTY_ID: i32 = 30_045;
pub(super) const UIA_IS_INVOKE_PATTERN_AVAILABLE_PROPERTY_ID: i32 = 30_031;
pub(super) const VT_I4: u16 = 3;
pub(super) const VT_BSTR: u16 = 8;
pub(super) const VT_BOOL: u16 = 11;
pub(super) const VARIANT_TRUE: i16 = -1;
pub(super) const NAVIGATE_PARENT: i32 = 0;
pub(super) const NAVIGATE_NEXT_SIBLING: i32 = 1;
pub(super) const NAVIGATE_PREVIOUS_SIBLING: i32 = 2;
pub(super) const NAVIGATE_FIRST_CHILD: i32 = 3;
pub(super) const NAVIGATE_LAST_CHILD: i32 = 4;
