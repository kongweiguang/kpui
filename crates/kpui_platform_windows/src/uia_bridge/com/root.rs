// @author kongweiguang

//! Root screen-point routing for the committed physical-coordinate semantic tree.

use super::abi::*;
use super::provider;

/// Resolves screen physical coordinates to the deepest logical popup or window element.
///
/// # Safety
/// `this` must be a live `FragmentRoot` pointer and `output` must be writable.
pub(super) unsafe extern "system" fn element_provider_from_point(
    this: *mut RawElementProviderFragmentRoot,
    x: f64,
    y: f64,
    output: *mut *mut RawElementProviderFragment,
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
    let Some((state, tree)) = provider.live_snapshot() else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    if tree.root() != provider.node_id() {
        return UIA_E_ELEMENTNOTAVAILABLE;
    }
    let Some(node_id) = tree.hit_test_screen_point(x, y) else {
        return S_OK;
    };
    let Some(interfaces) = provider::create_provider(&state, node_id) else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    if state.is_disconnected() || !state.contains_node(node_id) {
        // SAFETY: the Fragment interface owns the new provider's initial reference.
        unsafe { provider::release_fragment(interfaces.fragment) };
        return UIA_E_ELEMENTNOTAVAILABLE;
    }
    // SAFETY: output was checked and receives the hit element's initial Fragment reference.
    unsafe { *output = interfaces.fragment };
    S_OK
}

/// Returns no focused fragment because semantic state does not claim current focus ownership.
///
/// # Safety
/// `this` must be a live `FragmentRoot` pointer and `output` must be writable.
pub(super) unsafe extern "system" fn get_focus(
    this: *mut RawElementProviderFragmentRoot,
    output: *mut *mut RawElementProviderFragment,
) -> i32 {
    if output.is_null() {
        return E_POINTER;
    }
    // SAFETY: output was checked and null is the documented absent focus result.
    unsafe { *output = core::ptr::null_mut() };
    // SAFETY: this is the live interface pointer supplied by COM.
    let Some(provider) = (unsafe { provider::provider_from_iface(this.cast()) }) else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    let Some((state, tree)) = provider.live_snapshot() else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    if tree.root() != provider.node_id()
        || state.is_disconnected()
        || !state.contains_node(provider.node_id())
    {
        return UIA_E_ELEMENTNOTAVAILABLE;
    }
    S_OK
}
