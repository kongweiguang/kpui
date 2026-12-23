// @author kongweiguang

//! Native UIA regression coverage for lazy activation, popup routing, and stale references.

use super::abi::*;
use super::provider;
use super::{loader, on_wm_getobject_with};
use crate::uia_bridge::{
    REDACTED_VALUE, UiaFlags, UiaRegistry, UiaRole, UiaSemanticNode, UiaSemanticTree,
    UiaSemanticTreeBuilder,
};
use kpui_types::{DevicePx, NodeId, Point, PopupId, Rect, Size, WindowId};
use std::sync::Arc;

const WINDOW: WindowId = WindowId::from_raw((1_u64 << 32) | 7);
const POPUP: PopupId = PopupId::from_raw((1_u64 << 32) | 3);
const ROOT: NodeId = NodeId::from_raw((1_u64 << 32) | 1);
const MENU: NodeId = NodeId::from_raw((1_u64 << 32) | 2);
const POPUP_ROOT: NodeId = NodeId::from_raw((1_u64 << 32) | 3);
const POPUP_ITEM: NodeId = NodeId::from_raw((1_u64 << 32) | 4);

/// Builds a connected main window tree and optionally attaches one beyond-window popup.
fn semantic_tree(with_popup: bool) -> Arc<UiaSemanticTree> {
    let mut builder = UiaSemanticTreeBuilder::new(ROOT);
    assert!(
        builder
            .insert(
                UiaSemanticNode::new(ROOT, UiaRole::Window, "Main window", bounds(0, 0, 400, 300))
                    .with_flags(UiaFlags::ENABLED)
                    .with_children(vec![MENU]),
            )
            .is_ok()
    );
    assert!(
        builder
            .insert(
                UiaSemanticNode::new(MENU, UiaRole::Menu, "File", bounds(20, 20, 120, 30))
                    .with_parent(Some(ROOT)),
            )
            .is_ok()
    );
    let main_tree = match builder.build() {
        Ok(tree) => tree,
        Err(error) => panic!("main semantic fixture must be valid: {error:?}"),
    };
    if !with_popup {
        return main_tree;
    }
    match main_tree.attach_popup_subtree(&popup_tree(), POPUP, MENU, bounds(500, 220, 180, 90)) {
        Ok(tree) => tree,
        Err(error) => panic!("popup semantic fixture must be valid: {error:?}"),
    }
}

/// Builds an isolated popup snapshot whose root can be attached to a main window snapshot.
fn popup_tree() -> Arc<UiaSemanticTree> {
    let mut builder = UiaSemanticTreeBuilder::new(POPUP_ROOT);
    assert!(
        builder
            .insert(
                UiaSemanticNode::new(
                    POPUP_ROOT,
                    UiaRole::Menu,
                    "File menu",
                    bounds(0, 0, 180, 90),
                )
                .with_children(vec![POPUP_ITEM])
                .with_popup_id(Some(POPUP)),
            )
            .is_ok()
    );
    assert!(
        builder
            .insert(
                UiaSemanticNode::new(
                    POPUP_ITEM,
                    UiaRole::MenuItem,
                    "Confidential command",
                    bounds(0, 0, 180, 30),
                )
                .with_value(Some("private payload".to_owned()))
                .with_flags(UiaFlags::ENABLED | UiaFlags::SENSITIVE)
                .with_parent(Some(POPUP_ROOT))
                .with_popup_id(Some(POPUP)),
            )
            .is_ok()
    );
    match builder.build() {
        Ok(tree) => tree,
        Err(error) => panic!("popup semantic fixture must be valid: {error:?}"),
    }
}

/// Creates a physical-pixel rectangle while preserving signed monitor coordinates.
fn bounds(x: i32, y: i32, width: i32, height: i32) -> Rect<DevicePx> {
    Rect {
        origin: Point::new(DevicePx(x), DevicePx(y)),
        size: Size::new(DevicePx(width), DevicePx(height)),
    }
}

/// Returns the first lazily created root provider while retaining its initial COM reference.
fn root_provider(
    registry: &UiaRegistry,
) -> (
    *mut RawElementProviderSimple,
    Arc<super::super::registry::UiaWindowState>,
) {
    let Some(state) = registry.window_state(WINDOW) else {
        panic!("published UIA window state must exist");
    };
    let mut simple = core::ptr::null_mut();
    assert_eq!(
        on_wm_getobject_with(&state, |provider| {
            simple = provider;
            1
        }),
        1
    );
    (simple, state)
}

/// Queries the root interface and keeps the COM reference returned by `QueryInterface`.
fn query_root(simple: *mut RawElementProviderSimple) -> *mut RawElementProviderFragmentRoot {
    let mut output: *mut core::ffi::c_void = core::ptr::null_mut();
    let output_slot = &mut output as *mut *mut core::ffi::c_void;
    // SAFETY: `simple` owns a live COM reference and `output_slot` is writable.
    let result = unsafe {
        ((*(*simple).vtable).query_interface)(simple, &IID_RAW_PROVIDER_FRAGMENT_ROOT, output_slot)
    };
    assert_eq!(result, S_OK);
    output.cast()
}

/// Queries the Simple interface of a live fragment and retains its returned reference.
fn query_simple(fragment: *mut RawElementProviderFragment) -> *mut RawElementProviderSimple {
    let mut output: *mut core::ffi::c_void = core::ptr::null_mut();
    let output_slot = &mut output as *mut *mut core::ffi::c_void;
    // SAFETY: `fragment` owns a live COM reference and `output_slot` is writable.
    let result = unsafe {
        ((*(*fragment).vtable).query_interface)(fragment, &IID_RAW_PROVIDER_SIMPLE, output_slot)
    };
    assert_eq!(result, S_OK);
    output.cast()
}

/// Hits the popup item through the window root using physical desktop coordinates.
fn hit_popup_item(root: *mut RawElementProviderFragmentRoot) -> *mut RawElementProviderFragment {
    let mut output = core::ptr::null_mut();
    // SAFETY: `root` owns a live COM reference and `output` is writable for the returned fragment.
    let result =
        unsafe { ((*(*root).vtable).element_provider_from_point)(root, 510.0, 230.0, &mut output) };
    assert_eq!(result, S_OK);
    assert!(!output.is_null());
    output
}

/// Checks that one property is returned as the redacted UIA BSTR and releases its allocation.
fn assert_redacted_property(simple: *mut RawElementProviderSimple, property_id: i32) {
    let mut value = Variant::empty();
    // SAFETY: `simple` owns a live reference and `value` is writable for one VARIANT.
    let result =
        unsafe { ((*(*simple).vtable).get_property_value)(simple, property_id, &mut value) };
    assert_eq!(result, S_OK);
    assert_eq!(value.vt, VT_BSTR);
    // SAFETY: VT_BSTR is set only when the provider returned an owned BSTR allocation.
    let bstr = unsafe { value.value.bstr };
    assert!(!bstr.is_null());
    let expected: Vec<u16> = REDACTED_VALUE.encode_utf16().collect();
    // SAFETY: the provider's BSTR contains the full redaction text for this property.
    let actual = unsafe { std::slice::from_raw_parts(bstr, expected.len()) };
    assert_eq!(actual, expected);
    loader::free_bstr(bstr);
}

/// Confirms popup attachment, lazy provider allocation, and the screen-point round trip.
#[test]
fn popup_tree_hit_testing_is_lazy_and_returns_the_exact_menu_item() {
    let registry = UiaRegistry::default();
    let tree = semantic_tree(true);
    assert_eq!(
        tree.node(MENU).map(UiaSemanticNode::children),
        Some(&[POPUP_ROOT][..])
    );
    assert_eq!(
        tree.node(POPUP_ROOT).and_then(UiaSemanticNode::parent),
        Some(MENU)
    );
    assert_eq!(tree.hit_test_screen_point(510.0, 230.0), Some(POPUP_ITEM));
    assert_eq!(
        tree.node(POPUP_ITEM).map(UiaSemanticNode::name),
        Some(REDACTED_VALUE)
    );
    assert_eq!(
        tree.node(POPUP_ITEM).and_then(UiaSemanticNode::value),
        Some(REDACTED_VALUE)
    );
    assert!(registry.publish_semantic_tree(WINDOW, tree).is_ok());
    assert_eq!(registry.provider_allocation_count(WINDOW), 0);

    let (simple, _) = root_provider(&registry);
    let root = query_root(simple);
    assert_eq!(registry.provider_allocation_count(WINDOW), 1);
    let item = hit_popup_item(root);
    assert_eq!(
        provider::node_id_from_interface(item.cast()),
        Some(POPUP_ITEM)
    );

    // SAFETY: each pointer owns one COM reference acquired by handoff or QueryInterface.
    assert_eq!(unsafe { ((*(*item).vtable).release)(item) }, 0);
    // SAFETY: each pointer owns one COM reference acquired by handoff or QueryInterface.
    assert_eq!(unsafe { ((*(*root).vtable).release)(root) }, 1);
    // SAFETY: each pointer owns one COM reference acquired by handoff or QueryInterface.
    assert_eq!(unsafe { ((*(*simple).vtable).release)(simple) }, 0);
}

/// Confirms Invoke queues an action and sensitive UIA strings always expose the redaction value.
#[test]
fn invoke_queues_popup_action_and_redacts_every_sensitive_string() {
    let registry = UiaRegistry::default();
    assert!(
        registry
            .publish_semantic_tree(WINDOW, semantic_tree(true))
            .is_ok()
    );
    let (simple, _) = root_provider(&registry);
    let root = query_root(simple);
    let item = hit_popup_item(root);
    let item_simple = query_simple(item);
    assert_redacted_property(item_simple, UIA_NAME_PROPERTY_ID);
    assert_redacted_property(item_simple, UIA_VALUE_VALUE_PROPERTY_ID);

    let mut output = core::ptr::null_mut();
    // SAFETY: `item_simple` is live and `output` accepts the returned Invoke interface.
    let result = unsafe {
        ((*(*item_simple).vtable).get_pattern_provider)(
            item_simple,
            UIA_INVOKE_PATTERN_ID,
            &mut output,
        )
    };
    assert_eq!(result, S_OK);
    let invoke = output.cast::<InvokeProvider>();
    assert!(!invoke.is_null());
    // SAFETY: `invoke` owns the initial provider reference returned above.
    assert_eq!(unsafe { ((*(*invoke).vtable).invoke)(invoke) }, S_OK);
    assert_eq!(
        registry.take_invoke_actions(WINDOW),
        vec![(WINDOW, POPUP_ITEM)]
    );

    // SAFETY: `invoke` owns the initial provider reference returned above.
    assert_eq!(unsafe { ((*(*invoke).vtable).release)(invoke) }, 0);
    assert_eq!(
        // SAFETY: `item_simple` owns one live provider reference until this call returns.
        unsafe { ((*(*item_simple).vtable).release)(item_simple) },
        1
    );
    // SAFETY: these interface pointers each own one provider reference.
    assert_eq!(unsafe { ((*(*item).vtable).release)(item) }, 0);
    // SAFETY: these interface pointers each own one provider reference.
    assert_eq!(unsafe { ((*(*root).vtable).release)(root) }, 1);
    // SAFETY: these interface pointers each own one provider reference.
    assert_eq!(unsafe { ((*(*simple).vtable).release)(simple) }, 0);
}

/// Calls every required stale-node method and verifies output slots stay initialized.
fn assert_unavailable_node_calls(
    simple: *mut RawElementProviderSimple,
    fragment: *mut RawElementProviderFragment,
    invoke: *mut InvokeProvider,
) {
    let mut value = Variant::empty();
    assert_eq!(
        // SAFETY: `simple` remains live and `value` is writable for one VARIANT.
        unsafe {
            ((*(*simple).vtable).get_property_value)(simple, UIA_NAME_PROPERTY_ID, &mut value)
        },
        UIA_E_ELEMENTNOTAVAILABLE
    );
    let mut rectangle = UiaRect::default();
    assert_eq!(
        // SAFETY: `fragment` remains live and `rectangle` is writable for one UiaRect.
        unsafe { ((*(*fragment).vtable).get_bounding_rectangle)(fragment, &mut rectangle) },
        UIA_E_ELEMENTNOTAVAILABLE
    );
    let mut next = core::ptr::null_mut();
    assert_eq!(
        // SAFETY: `fragment` remains live and `next` is writable for the optional result.
        unsafe { ((*(*fragment).vtable).navigate)(fragment, NAVIGATE_FIRST_CHILD, &mut next) },
        UIA_E_ELEMENTNOTAVAILABLE
    );
    assert_eq!(
        // SAFETY: `invoke` remains live through its retained COM reference.
        unsafe { ((*(*invoke).vtable).invoke)(invoke) },
        UIA_E_ELEMENTNOTAVAILABLE
    );
}

/// Verifies unmounted and destroyed nodes reject retained callbacks and release cleanly.
#[test]
fn unmounted_and_disconnected_provider_methods_return_element_unavailable() {
    let registry = UiaRegistry::default();
    assert!(
        registry
            .publish_semantic_tree(WINDOW, semantic_tree(true))
            .is_ok()
    );
    let (simple, _) = root_provider(&registry);
    let root = query_root(simple);
    let item = hit_popup_item(root);
    let item_simple = query_simple(item);
    let mut invoke_output = core::ptr::null_mut();
    assert_eq!(
        // SAFETY: `item_simple` is live and the output slot accepts the Invoke interface.
        unsafe {
            ((*(*item_simple).vtable).get_pattern_provider)(
                item_simple,
                UIA_INVOKE_PATTERN_ID,
                &mut invoke_output,
            )
        },
        S_OK
    );
    let invoke = invoke_output.cast::<InvokeProvider>();

    assert!(
        registry
            .publish_semantic_tree(WINDOW, semantic_tree(false))
            .is_ok()
    );
    assert_unavailable_node_calls(item_simple, item, invoke);
    let mut point_result = core::ptr::null_mut();
    assert_eq!(
        // SAFETY: `root` remains live and `point_result` accepts the optional hit provider.
        unsafe {
            ((*(*root).vtable).element_provider_from_point)(root, 510.0, 230.0, &mut point_result)
        },
        S_OK
    );
    assert!(point_result.is_null());

    assert!(registry.disconnect_window(WINDOW));
    assert_unavailable_node_calls(item_simple, item, invoke);
    assert_eq!(
        // SAFETY: the retained `root` reference pins the provider and `point_result` is writable.
        unsafe {
            ((*(*root).vtable).element_provider_from_point)(root, 510.0, 230.0, &mut point_result)
        },
        UIA_E_ELEMENTNOTAVAILABLE
    );

    // SAFETY: each retained pointer owns exactly the reference released by this call.
    assert_eq!(unsafe { ((*(*invoke).vtable).release)(invoke) }, 0);
    assert_eq!(
        // SAFETY: the retained `item_simple` reference owns one provider reference to release.
        unsafe { ((*(*item_simple).vtable).release)(item_simple) },
        1
    );
    // SAFETY: each retained pointer owns exactly the reference released by this call.
    assert_eq!(unsafe { ((*(*item).vtable).release)(item) }, 0);
    // SAFETY: each retained pointer owns exactly the reference released by this call.
    assert_eq!(unsafe { ((*(*root).vtable).release)(root) }, 1);
    // SAFETY: each retained pointer owns exactly the reference released by this call.
    assert_eq!(unsafe { ((*(*simple).vtable).release)(simple) }, 0);
}
