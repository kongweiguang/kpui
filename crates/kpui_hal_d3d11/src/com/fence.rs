// @author kongweiguang

//! Non-blocking D3D11 event-query fence operations.

use super::{ComPtr, method};
use core::ffi::c_void;
use core::mem::size_of;

#[repr(C)]
struct QueryDesc {
    query: u32,
    misc_flags: u32,
}

/// Creates a `D3D11_EVENT` query whose data becomes ready after prior commands complete.
pub(crate) fn create_event_query(device: &ComPtr) -> Result<ComPtr, i32> {
    type CreateQuery =
        unsafe extern "system" fn(*mut c_void, *const QueryDesc, *mut *mut c_void) -> i32;
    let description = QueryDesc {
        query: 0,
        misc_flags: 0,
    };
    let mut output = core::ptr::null_mut();
    // SAFETY: D3D11_QUERY_EVENT is zero in d3d11.h; descriptor and output storage are valid.
    let create: CreateQuery = unsafe { method(device.as_raw(), 24) };
    // SAFETY: descriptor and output follow ID3D11Device::CreateQuery.
    let result = unsafe { create(device.as_raw(), &description, &mut output) };
    if result < 0 {
        return Err(result);
    }
    ComPtr::from_raw(output)
}

/// Ends an event query after all prior immediate-context commands and flushes asynchronously.
pub(crate) fn end_event_query(context: &ComPtr, query: &ComPtr) {
    type End = unsafe extern "system" fn(*mut c_void, *mut c_void);
    type Flush = unsafe extern "system" fn(*mut c_void);
    // SAFETY: query is a live ID3D11Asynchronous-compatible interface and End is slot 28.
    let end: End = unsafe { method(context.as_raw(), 28) };
    // SAFETY: the context retains the query reference as part of the command stream.
    unsafe { end(context.as_raw(), query.as_raw()) };
    // SAFETY: ID3D11DeviceContext::Flush is slot 111 and has no pointer arguments.
    let flush: Flush = unsafe { method(context.as_raw(), 111) };
    // SAFETY: flushing submits queued commands without waiting for completion.
    unsafe { flush(context.as_raw()) };
}

/// Polls a query once; `Ok(false)` means the UI thread should continue without waiting.
pub(crate) fn poll_event_query(context: &ComPtr, query: &ComPtr) -> Result<bool, i32> {
    type GetData =
        unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, u32, u32) -> i32;
    let mut completed = 0u32;
    // SAFETY: the query is live and the four-byte result slot is writable.
    let get_data: GetData = unsafe { method(context.as_raw(), 29) };
    // SAFETY: zero flags make this a non-blocking GetData query on the immediate context.
    let result = unsafe {
        get_data(
            context.as_raw(),
            query.as_raw(),
            (&mut completed as *mut u32).cast(),
            size_of::<u32>() as u32,
            0,
        )
    };
    if result < 0 {
        Err(result)
    } else {
        Ok(completed != 0)
    }
}
