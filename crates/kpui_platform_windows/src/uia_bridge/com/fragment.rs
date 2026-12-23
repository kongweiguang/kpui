// @author kongweiguang

//! Fragment navigation, screen bounds, and fragment-root lookup.

use super::abi::*;
use super::provider;
use crate::uia_bridge::semantic::UiaSemanticTree;

/// Navigates through the immutable parent and ordered child links of the current tree.
///
/// # Safety
/// `this` must be a live Fragment interface pointer and `output` must be writable.
pub(super) unsafe extern "system" fn navigate(
    this: *mut RawElementProviderFragment,
    direction: i32,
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
    let Some(target) = navigation_target(&tree, provider.node_id(), direction) else {
        return if matches!(direction, 0..=4) {
            S_OK
        } else {
            E_INVALIDARG
        };
    };
    let Some(interfaces) = provider::create_provider(&state, target) else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    if state.is_disconnected() || !state.contains_node(target) {
        // SAFETY: the Fragment interface owns the new provider's initial reference.
        unsafe { provider::release_fragment(interfaces.fragment) };
        return UIA_E_ELEMENTNOTAVAILABLE;
    }
    // SAFETY: output was checked and receives the initial Fragment reference.
    unsafe { *output = interfaces.fragment };
    S_OK
}

/// Returns no runtime ID because logical `NodeIds` may be reused after their generation retires.
///
/// # Safety
/// `this` must be a live Fragment pointer and `output` must be writable.
pub(super) unsafe extern "system" fn get_runtime_id(
    this: *mut RawElementProviderFragment,
    output: *mut *mut SafeArray,
) -> i32 {
    if output.is_null() {
        return E_POINTER;
    }
    // SAFETY: output was checked and null is the documented absent runtime-ID representation.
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

/// Projects the current physical screen rectangle into the SDK `UiaRect` output structure.
///
/// # Safety
/// `this` must be a live Fragment pointer and `output` must be writable.
pub(super) unsafe extern "system" fn get_bounding_rectangle(
    this: *mut RawElementProviderFragment,
    output: *mut UiaRect,
) -> i32 {
    if output.is_null() {
        return E_POINTER;
    }
    // SAFETY: output was checked and initialized before resolving provider state.
    unsafe { *output = UiaRect::default() };
    // SAFETY: this is the live interface pointer supplied by COM.
    let Some(provider) = (unsafe { provider::provider_from_iface(this.cast()) }) else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    let Some((state, tree)) = provider.live_snapshot() else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    let Some(node) = tree.node(provider.node_id()) else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    let bounds = node.bounds();
    if state.is_disconnected() || !state.contains_node(provider.node_id()) {
        return UIA_E_ELEMENTNOTAVAILABLE;
    }
    // SAFETY: output remains writable for this synchronous COM call.
    unsafe {
        *output = UiaRect {
            left: f64::from(bounds.origin.x.0),
            top: f64::from(bounds.origin.y.0),
            width: f64::from(bounds.size.width.0),
            height: f64::from(bounds.size.height.0),
        }
    };
    S_OK
}

/// Returns no embedded fragment roots because popup nodes belong to the same semantic tree.
///
/// # Safety
/// `this` must be a live Fragment pointer and `output` must be writable.
pub(super) unsafe extern "system" fn get_embedded_fragment_roots(
    this: *mut RawElementProviderFragment,
    output: *mut *mut SafeArray,
) -> i32 {
    if output.is_null() {
        return E_POINTER;
    }
    // SAFETY: output was checked and null means no embedded native roots.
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

/// Accepts focus requests without executing user code inside the COM callback.
///
/// # Safety
/// `this` must be a live Fragment interface pointer created by this module.
pub(super) unsafe extern "system" fn set_focus(this: *mut RawElementProviderFragment) -> i32 {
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

/// Returns a new root provider reference for this node's current semantic tree.
///
/// # Safety
/// `this` must be a live Fragment pointer and `output` must be writable.
pub(super) unsafe extern "system" fn get_fragment_root(
    this: *mut RawElementProviderFragment,
    output: *mut *mut RawElementProviderFragmentRoot,
) -> i32 {
    if output.is_null() {
        return E_POINTER;
    }
    // SAFETY: output was checked and can be initialized before provider lookup.
    unsafe { *output = core::ptr::null_mut() };
    // SAFETY: this is the live interface pointer supplied by COM.
    let Some(provider) = (unsafe { provider::provider_from_iface(this.cast()) }) else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    let Some((state, tree)) = provider.live_snapshot() else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    let Some(interfaces) = provider::create_provider(&state, tree.root()) else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    if state.is_disconnected() || !state.contains_node(tree.root()) {
        // SAFETY: the root interface owns the new provider's initial reference.
        unsafe { provider::release_root(interfaces.root) };
        return UIA_E_ELEMENTNOTAVAILABLE;
    }
    // SAFETY: output was checked and receives the initial FragmentRoot reference.
    unsafe { *output = interfaces.root };
    S_OK
}

/// Resolves one parent, child, or ordered sibling target without invoking application code.
fn navigation_target(
    tree: &UiaSemanticTree,
    node_id: kpui_types::NodeId,
    direction: i32,
) -> Option<kpui_types::NodeId> {
    let node = tree.node(node_id)?;
    match direction {
        NAVIGATE_PARENT => node.parent(),
        NAVIGATE_FIRST_CHILD => node.children().first().copied(),
        NAVIGATE_LAST_CHILD => node.children().last().copied(),
        NAVIGATE_NEXT_SIBLING | NAVIGATE_PREVIOUS_SIBLING => {
            let parent = tree.node(node.parent()?)?;
            let index = parent
                .children()
                .iter()
                .position(|child| *child == node_id)?;
            if direction == NAVIGATE_NEXT_SIBLING {
                parent.children().get(index + 1).copied()
            } else {
                index
                    .checked_sub(1)
                    .and_then(|previous| parent.children().get(previous).copied())
            }
        }
        _ => None,
    }
}
