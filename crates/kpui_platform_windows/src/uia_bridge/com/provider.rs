// @author kongweiguang

//! COM identity, reference counting, interface publication, and provider creation.

use super::abi::*;
use super::{fragment, root, simple};
use crate::uia_bridge::registry::UiaWindowState;
use crate::uia_bridge::semantic::{UiaRole, UiaSemanticTree};
use core::ffi::c_void;
use kpui_types::{NodeId, WindowId};
use std::sync::atomic::{AtomicU32, Ordering, fence};
use std::sync::{Arc, Weak};

/// First-word COM interface prefix with an owner back-reference stored as integer bits.
#[repr(C)]
struct InterfaceLink {
    vtable: usize,
    owner: usize,
}

/// One COM identity with four SDK-compatible interface prefixes and no window-slot pointers.
pub(in crate::uia_bridge) struct ComProvider {
    references: AtomicU32,
    simple: InterfaceLink,
    fragment: InterfaceLink,
    root: InterfaceLink,
    invoke: InterfaceLink,
    state: Weak<UiaWindowState>,
    window: WindowId,
    generation: u32,
    node_id: NodeId,
}

impl std::fmt::Debug for ComProvider {
    /// Shows only identity and reference state, never semantic text.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ComProvider")
            .field("window", &self.window)
            .field("generation", &self.generation)
            .field("node_id", &self.node_id)
            .field("references", &self.references.load(Ordering::Relaxed))
            .finish()
    }
}

/// Native interface pointers sharing one initial COM reference.
pub(super) struct ProviderPointers {
    pub simple: *mut RawElementProviderSimple,
    pub fragment: *mut RawElementProviderFragment,
    pub root: *mut RawElementProviderFragmentRoot,
    pub invoke: *mut InvokeProvider,
}

impl ComProvider {
    /// Resolves the current node snapshot after checking window generation and disconnect state.
    pub(super) fn live_snapshot(&self) -> Option<(Arc<UiaWindowState>, Arc<UiaSemanticTree>)> {
        let state = self.state.upgrade()?;
        if !state.matches(self.window) || state.generation() != self.generation {
            return None;
        }
        let tree = state.current_tree(self.node_id)?;
        Some((state, tree))
    }

    /// Returns the Simple interface pointer held in the pinned COM allocation.
    pub(super) fn simple_interface(&self) -> *mut RawElementProviderSimple {
        (&self.simple as *const InterfaceLink).cast_mut().cast()
    }

    /// Returns the node handle stored as a stable value rather than a kernel pointer.
    pub(super) const fn node_id(&self) -> NodeId {
        self.node_id
    }

    /// Returns the requested interface only when its role-specific contract is supported.
    fn interface_for_iid(&self, iid: Guid, tree: &UiaSemanticTree) -> Option<*mut c_void> {
        if iid == IID_IUNKNOWN || iid == IID_RAW_PROVIDER_SIMPLE {
            return Some((&self.simple as *const InterfaceLink).cast_mut().cast());
        }
        if iid == IID_RAW_PROVIDER_FRAGMENT {
            return Some((&self.fragment as *const InterfaceLink).cast_mut().cast());
        }
        if iid == IID_RAW_PROVIDER_FRAGMENT_ROOT && tree.root() == self.node_id {
            return Some((&self.root as *const InterfaceLink).cast_mut().cast());
        }
        if iid == IID_INVOKE_PROVIDER
            && tree
                .node(self.node_id)
                .is_some_and(|node| supports_invoke(node.role()))
        {
            return Some((&self.invoke as *const InterfaceLink).cast_mut().cast());
        }
        None
    }
}

/// Creates one provider object after the state has a live node snapshot.
pub(super) fn create_provider(
    state: &Arc<UiaWindowState>,
    node_id: NodeId,
) -> Option<ProviderPointers> {
    state.current_tree(node_id)?;
    let mut provider = Arc::new(ComProvider {
        references: AtomicU32::new(1),
        simple: InterfaceLink {
            vtable: &SIMPLE_VTABLE as *const _ as usize,
            owner: 0,
        },
        fragment: InterfaceLink {
            vtable: &FRAGMENT_VTABLE as *const _ as usize,
            owner: 0,
        },
        root: InterfaceLink {
            vtable: &ROOT_VTABLE as *const _ as usize,
            owner: 0,
        },
        invoke: InterfaceLink {
            vtable: &INVOKE_VTABLE as *const _ as usize,
            owner: 0,
        },
        state: Arc::downgrade(state),
        window: state.window_id(),
        generation: state.generation(),
        node_id,
    });
    let owner = Arc::as_ptr(&provider) as usize;
    if let Some(value) = Arc::get_mut(&mut provider) {
        value.simple.owner = owner;
        value.fragment.owner = owner;
        value.root.owner = owner;
        value.invoke.owner = owner;
    } else {
        return None;
    }
    let pointers = ProviderPointers {
        simple: (&provider.simple as *const InterfaceLink).cast_mut().cast(),
        fragment: (&provider.fragment as *const InterfaceLink)
            .cast_mut()
            .cast(),
        root: (&provider.root as *const InterfaceLink).cast_mut().cast(),
        invoke: (&provider.invoke as *const InterfaceLink).cast_mut().cast(),
    };
    state.track_provider(Arc::downgrade(&provider));
    #[cfg(test)]
    state.record_provider_allocation();
    let _ = Arc::into_raw(provider);
    Some(pointers)
}

/// Releases a provider's sole initial reference when native handoff fails.
///
/// # Safety
/// `this` must be a live Simple interface pointer holding one owned COM reference.
pub(super) unsafe extern "system" fn release_simple(this: *mut RawElementProviderSimple) -> u32 {
    release_reference(this.cast())
}

/// Reads the owner pointer from a valid interface prefix.
///
/// # Safety
/// `this` must point to one of this module's interface prefixes held by a COM reference.
pub(super) unsafe fn provider_from_iface<'a>(this: *mut c_void) -> Option<&'a ComProvider> {
    if this.is_null() {
        return None;
    }
    // SAFETY: a COM entry point supplies a pointer to the first-word InterfaceLink prefix.
    let owner = unsafe { (*(this.cast::<InterfaceLink>())).owner } as *const ComProvider;
    // SAFETY: the caller's COM reference keeps the Arc allocation alive for this callback.
    unsafe { owner.as_ref() }
}

/// Adds a COM and Arc reference while the caller's interface reference pins the allocation.
fn add_reference(this: *mut c_void) -> u32 {
    // SAFETY: each AddRef callback is entered with a live interface pointer by COM contract.
    let Some(provider) = (unsafe { provider_from_iface(this) }) else {
        return 0;
    };
    provider.references.fetch_add(1, Ordering::Relaxed);
    // SAFETY: owner was produced by Arc::into_raw and the current COM reference keeps it alive.
    unsafe { Arc::increment_strong_count(provider as *const ComProvider) };
    provider.references.load(Ordering::Relaxed)
}

/// Drops one COM and Arc reference with an acquire fence before final allocation release.
fn release_reference(this: *mut c_void) -> u32 {
    // SAFETY: each Release callback is entered with one live interface reference by COM contract.
    let Some(provider) = (unsafe { provider_from_iface(this) }) else {
        return 0;
    };
    let previous = provider.references.fetch_sub(1, Ordering::Release);
    if previous == 0 {
        provider.references.store(0, Ordering::Relaxed);
        return 0;
    }
    let remaining = previous - 1;
    if remaining == 0 {
        fence(Ordering::Acquire);
    }
    let owner = provider as *const ComProvider;
    // SAFETY: each COM reference corresponds to one strong count created or added above.
    unsafe { Arc::decrement_strong_count(owner) };
    remaining
}

/// Reads a logical node handle from an interface pointer in native vtable tests.
#[cfg(test)]
pub(super) fn node_id_from_interface(this: *mut c_void) -> Option<NodeId> {
    // SAFETY: callers pass a live interface pointer returned by this provider's vtable.
    let provider = unsafe { provider_from_iface(this) }?;
    Some(provider.node_id())
}

/// Routes `QueryInterface` after clearing output and checking the current tree generation.
fn query_interface(this: *mut c_void, iid: *const Guid, output: *mut *mut c_void) -> i32 {
    if output.is_null() || iid.is_null() {
        return E_POINTER;
    }
    // SAFETY: output is non-null and points to the caller's writable COM result slot.
    unsafe { *output = core::ptr::null_mut() };
    // SAFETY: QueryInterface receives its own live interface pointer by COM contract.
    let Some(provider) = (unsafe { provider_from_iface(this) }) else {
        return E_NOINTERFACE;
    };
    let Some((state, tree)) = provider.live_snapshot() else {
        return UIA_E_ELEMENTNOTAVAILABLE;
    };
    // SAFETY: iid is non-null and points to the 16-byte REFIID value supplied by COM.
    let requested = unsafe { *iid };
    let Some(interface) = provider.interface_for_iid(requested, &tree) else {
        return E_NOINTERFACE;
    };
    if state.is_disconnected() || !state.contains_node(provider.node_id) {
        return UIA_E_ELEMENTNOTAVAILABLE;
    }
    // SAFETY: output was checked and the selected interface belongs to this pinned provider.
    unsafe { *output = interface };
    add_reference(this);
    S_OK
}

/// Generates SDK-typed `IUnknown` callbacks while keeping the shared object layout uniform.
macro_rules! define_iunknown_callbacks {
    ($query:ident, $add_ref:ident, $release:ident, $interface:ty) => {
        #[doc = "Queries a native interface after validating provider liveness.\n\n# Safety\nThe interface pointer and COM output arguments must follow the SDK contract."]
        pub(super) unsafe extern "system" fn $query(
            this: *mut $interface,
            iid: *const Guid,
            output: *mut *mut c_void,
        ) -> i32 {
            query_interface(this.cast(), iid, output)
        }

        #[doc = "Adds one reference to a live COM provider.\n\n# Safety\nThe interface pointer must own a live COM reference."]
        pub(super) unsafe extern "system" fn $add_ref(this: *mut $interface) -> u32 {
            add_reference(this.cast())
        }

        #[doc = "Releases one COM provider reference.\n\n# Safety\nThe interface pointer must own one unreleased COM reference."]
        pub(super) unsafe extern "system" fn $release(this: *mut $interface) -> u32 {
            release_reference(this.cast())
        }
    };
}

define_iunknown_callbacks!(
    query_simple,
    add_ref_simple,
    release_simple_callback,
    RawElementProviderSimple
);
define_iunknown_callbacks!(
    query_fragment,
    add_ref_fragment,
    release_fragment,
    RawElementProviderFragment
);
define_iunknown_callbacks!(
    query_root,
    add_ref_root,
    release_root,
    RawElementProviderFragmentRoot
);
define_iunknown_callbacks!(query_invoke, add_ref_invoke, release_invoke, InvokeProvider);

/// Simple vtable slots match the SDK C interface order exactly.
static SIMPLE_VTABLE: RawElementProviderSimpleVTable = RawElementProviderSimpleVTable {
    query_interface: query_simple,
    add_ref: add_ref_simple,
    release: release_simple_callback,
    get_provider_options: simple::get_provider_options,
    get_pattern_provider: simple::get_pattern_provider,
    get_property_value: simple::get_property_value,
    get_host_raw_element_provider: simple::get_host_raw_element_provider,
};

/// Fragment vtable slots match the SDK C interface order exactly.
static FRAGMENT_VTABLE: RawElementProviderFragmentVTable = RawElementProviderFragmentVTable {
    query_interface: query_fragment,
    add_ref: add_ref_fragment,
    release: release_fragment,
    navigate: fragment::navigate,
    get_runtime_id: fragment::get_runtime_id,
    get_bounding_rectangle: fragment::get_bounding_rectangle,
    get_embedded_fragment_roots: fragment::get_embedded_fragment_roots,
    set_focus: fragment::set_focus,
    get_fragment_root: fragment::get_fragment_root,
};

/// `FragmentRoot` uses its SDK-declared `IUnknown`-based five-slot vtable.
static ROOT_VTABLE: RawElementProviderFragmentRootVTable = RawElementProviderFragmentRootVTable {
    query_interface: query_root,
    add_ref: add_ref_root,
    release: release_root,
    element_provider_from_point: root::element_provider_from_point,
    get_focus: root::get_focus,
};

/// `Invoke` uses its SDK-declared `IUnknown`-based four-slot vtable.
static INVOKE_VTABLE: InvokeProviderVTable = InvokeProviderVTable {
    query_interface: query_invoke,
    add_ref: add_ref_invoke,
    release: release_invoke,
    invoke: simple::invoke,
};

/// Returns whether this role supports the implemented Invoke pattern.
pub(super) fn supports_invoke(role: UiaRole) -> bool {
    matches!(
        role,
        UiaRole::Button | UiaRole::ToggleButton | UiaRole::CheckBox | UiaRole::MenuItem
    )
}
