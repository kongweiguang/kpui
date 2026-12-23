// @author kongweiguang

//! Native COM implementation modules kept behind the Windows-only FFI boundary.

mod abi;
mod fragment;
mod loader;
mod provider;
mod root;
mod simple;

use super::registry::UiaWindowState;
use abi::RawElementProviderSimple;
use std::sync::Arc;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};

pub(super) use provider::ComProvider;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

/// Routes one `WM_GETOBJECT` request through the lazily loaded UIA entry point.
pub(super) fn on_wm_getobject(
    state: &Arc<UiaWindowState>,
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    on_wm_getobject_with(state, |provider| {
        loader::return_raw_provider(hwnd, wparam, lparam, provider)
    })
}

/// Creates the root COM object only when a `WM_GETOBJECT` caller actually requests it.
fn on_wm_getobject_with(
    state: &Arc<UiaWindowState>,
    return_provider: impl FnOnce(*mut RawElementProviderSimple) -> LRESULT,
) -> LRESULT {
    let Some(snapshot) = state.latest_snapshot() else {
        return 0;
    };
    let Some(provider) = provider::create_provider(state, snapshot.root()) else {
        return 0;
    };
    if state.is_disconnected() {
        // SAFETY: `provider.simple` owns the sole initial COM reference from create_provider.
        unsafe { provider::release_simple(provider.simple) };
        return 0;
    }
    return_provider(provider.simple)
}

/// Calls `UiaDisconnectProvider` for active objects while their weak registrations are upgraded.
pub(super) fn disconnect_providers(state: &UiaWindowState) {
    for provider in state.take_active_providers() {
        loader::disconnect_provider(&provider);
    }
}
