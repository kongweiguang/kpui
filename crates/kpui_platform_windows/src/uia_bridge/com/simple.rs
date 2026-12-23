// @author kongweiguang

//! Simple-provider properties and Invoke action dispatch.

use super::abi::*;
use super::loader;
use super::provider::{self, ComProvider, supports_invoke};
use crate::uia_bridge::registry::{UiaRegistryError, UiaWindowState};
use crate::uia_bridge::semantic::{UiaFlags, UiaRole, UiaSemanticNode};
use std::sync::Arc;

/// Reports the server-side option used by a provider returned from `WM_GETOBJECT`.
///
/// # Safety
/// `this` must be a live `IRawElementProviderSimple` pointer and `output` must be writable.
pub(super) unsafe extern "system" fn get_provider_options(
    this: *mut RawElementProviderSimple,
    output: *mut i32,
) -> i32 {
    if output.is_null() {
        return E_POINTER;
    }
    // SAFETY: output was checked and belongs to the COM caller.
    unsafe { *output = 0 };
    // SAFETY: this is the live interface pointer supplied by COM.
    let Some(provider) = (unsafe { provider::provider_from_iface(this.cast()) }) else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    let Some((state, _)) = provider.live_snapshot() else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    if state.is_disconnected() || !state.contains_node(provider.node_id()) {
        return UIA_E_ELEMENTNOTAVAILABLE;
    }
    // SAFETY: output remains valid for the duration of this callback.
    unsafe { *output = PROVIDER_OPTIONS_SERVER_SIDE };
    S_OK
}

/// Supplies Invoke only for roles whose actions are queued outside the native callback.
///
/// # Safety
/// `this` must be a live Simple pointer and `output` must be writable.
pub(super) unsafe extern "system" fn get_pattern_provider(
    this: *mut RawElementProviderSimple,
    pattern_id: i32,
    output: *mut *mut core::ffi::c_void,
) -> i32 {
    if output.is_null() {
        return E_POINTER;
    }
    // SAFETY: output was checked and belongs to the COM caller.
    unsafe { *output = core::ptr::null_mut() };
    // SAFETY: this is the live interface pointer supplied by COM.
    let Some(provider) = (unsafe { provider::provider_from_iface(this.cast()) }) else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    let Some((state, node)) = live_node(provider) else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    if pattern_id != UIA_INVOKE_PATTERN_ID || !supports_invoke(node.role()) {
        return S_OK;
    }
    let Some(interfaces) = provider::create_provider(&state, provider.node_id()) else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    if state.is_disconnected() || !state.contains_node(provider.node_id()) {
        // SAFETY: the Invoke interface shares the newly created object's initial reference.
        unsafe { provider::release_invoke(interfaces.invoke) };
        return UIA_E_ELEMENTNOTAVAILABLE;
    }
    // SAFETY: output was checked and receives the new provider's initial Invoke reference.
    unsafe { *output = interfaces.invoke.cast() };
    S_OK
}

/// Returns the current accessible properties while enforcing sensitive-value redaction.
///
/// # Safety
/// `this` must be a live Simple pointer and `output` must be writable for one VARIANT.
pub(super) unsafe extern "system" fn get_property_value(
    this: *mut RawElementProviderSimple,
    property_id: i32,
    output: *mut Variant,
) -> i32 {
    if output.is_null() {
        return E_POINTER;
    }
    // SAFETY: output was checked and can hold a fully initialized VT_EMPTY value.
    unsafe { *output = Variant::empty() };
    // SAFETY: this is the live interface pointer supplied by COM.
    let Some(provider) = (unsafe { provider::provider_from_iface(this.cast()) }) else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    let Some((state, node)) = live_node(provider) else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    let Some(value) = property_variant(property_id, &node) else {
        return E_OUTOFMEMORY;
    };
    if state.is_disconnected() || !state.contains_node(provider.node_id()) {
        discard_variant(value);
        return UIA_E_ELEMENTNOTAVAILABLE;
    }
    // SAFETY: output was checked and value owns any BSTR it contains.
    unsafe { *output = value };
    S_OK
}

/// Returns no host provider because UIA owns the HWND handoff through `UiaReturnRawElementProvider`.
///
/// # Safety
/// `this` must be a live Simple pointer and `output` must be writable.
pub(super) unsafe extern "system" fn get_host_raw_element_provider(
    this: *mut RawElementProviderSimple,
    output: *mut *mut RawElementProviderSimple,
) -> i32 {
    if output.is_null() {
        return E_POINTER;
    }
    // SAFETY: output was checked and can be initialized to the documented null result.
    unsafe { *output = core::ptr::null_mut() };
    // SAFETY: this is the live interface pointer supplied by COM.
    let Some(provider) = (unsafe { provider::provider_from_iface(this.cast()) }) else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    if provider.live_snapshot().is_some_and(|(state, _)| {
        !state.is_disconnected() && state.contains_node(provider.node_id())
    }) {
        S_OK
    } else {
        UIA_E_ELEMENTNOTAVAILABLE
    }
}

/// Queues one Invoke action and never enters user code while COM is on the stack.
///
/// # Safety
/// `this` must be a live `IInvokeProvider` pointer created by this module.
pub(super) unsafe extern "system" fn invoke(this: *mut InvokeProvider) -> i32 {
    // SAFETY: this is the live interface pointer supplied by COM.
    let Some(provider) = (unsafe { provider::provider_from_iface(this.cast()) }) else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    let Some((state, node)) = live_node(provider) else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    if !supports_invoke(node.role()) {
        return UIA_E_ELEMENTNOTAVAILABLE;
    }
    match state.enqueue_invoke(provider.node_id()) {
        Ok(()) => S_OK,
        Err(UiaRegistryError::QueueFull) => E_OUTOFMEMORY,
        Err(UiaRegistryError::Disconnected | UiaRegistryError::InvalidWindow) => {
            UIA_E_ELEMENTNOTAVAILABLE
        }
    }
}

/// Resolves provider state and clones one current node while its snapshot Arc stays pinned.
fn live_node(provider: &ComProvider) -> Option<(Arc<UiaWindowState>, UiaSemanticNode)> {
    let (state, tree) = provider.live_snapshot()?;
    let node = tree.node(provider.node_id())?.clone();
    Some((state, node))
}

/// Builds one property VARIANT and returns `None` only when a required BSTR allocation fails.
fn property_variant(property_id: i32, node: &UiaSemanticNode) -> Option<Variant> {
    let mut result = Variant::empty();
    match property_id {
        UIA_NAME_PROPERTY_ID if !loader::set_bstr(&mut result, node.name()) => {
            return None;
        }
        UIA_VALUE_VALUE_PROPERTY_ID => {
            if let Some(value) = node.value()
                && !loader::set_bstr(&mut result, value)
            {
                return None;
            }
        }
        UIA_CONTROL_TYPE_PROPERTY_ID => set_i4(&mut result, control_type(node.role())),
        UIA_IS_ENABLED_PROPERTY_ID => {
            set_bool(&mut result, node.flags().contains(UiaFlags::ENABLED));
        }
        UIA_IS_OFFSCREEN_PROPERTY_ID => {
            set_bool(&mut result, node.flags().contains(UiaFlags::OFFSCREEN));
        }
        UIA_IS_KEYBOARD_FOCUSABLE_PROPERTY_ID => {
            set_bool(&mut result, node.flags().contains(UiaFlags::FOCUSABLE));
        }
        UIA_IS_PASSWORD_PROPERTY_ID => {
            set_bool(&mut result, node.flags().contains(UiaFlags::SENSITIVE));
        }
        UIA_IS_INVOKE_PATTERN_AVAILABLE_PROPERTY_ID => {
            set_bool(&mut result, supports_invoke(node.role()));
        }
        _ => {}
    }
    Some(result)
}

/// Releases a property BSTR when the live node disappears before output publication.
fn discard_variant(value: Variant) {
    if value.vt == VT_BSTR {
        // SAFETY: VT_BSTR was written only after SysAllocStringLen returned an owned BSTR.
        let bstr = unsafe { value.value.bstr };
        loader::free_bstr(bstr);
    }
}

/// Stores the scalar integer form required by UIA control type properties.
fn set_i4(value: &mut Variant, number: i32) {
    value.vt = VT_I4;
    value.value = VariantValue { i4: number };
}

/// Stores a `VARIANT_BOOL` using the Windows -1 true representation.
fn set_bool(value: &mut Variant, enabled: bool) {
    value.vt = VT_BOOL;
    value.value = VariantValue {
        boolean: if enabled { VARIANT_TRUE } else { 0 },
    };
}

/// Maps semantic roles to the SDK UIA control type IDs.
fn control_type(role: UiaRole) -> i32 {
    match role {
        UiaRole::Window | UiaRole::Dialog => 50_032,
        UiaRole::Region => 50_026,
        UiaRole::Toolbar => 50_021,
        UiaRole::Button | UiaRole::ToggleButton => 50_000,
        UiaRole::CheckBox => 50_002,
        UiaRole::TextBox => 50_004,
        UiaRole::Menu => 50_009,
        UiaRole::MenuItem => 50_011,
        UiaRole::List => 50_008,
        UiaRole::ListItem => 50_007,
        UiaRole::Tab => 50_018,
        UiaRole::TabItem => 50_019,
        UiaRole::Tooltip => 50_022,
        UiaRole::Custom => 50_025,
    }
}
