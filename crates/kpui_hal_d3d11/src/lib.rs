// @author kongweiguang

#![deny(unsafe_code)]

//! Windows-native D3D11 renderer with offline Shader Model 5 pipelines and WARP headless execution.

mod backend;
#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "This crate's single COM boundary owns the audited D3D11 and DXGI FFI."
)]
mod com;
mod device;
mod headless;
mod pipelines;
mod present;
mod slab_pool;
mod warp_fast;

pub use backend::D3D11Backend;
pub use device::{
    DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DeviceLossRecovery, RecoveryStep,
};
pub use headless::D3D11HeadlessTarget;
pub const AOT_SHADER_BYTES: usize = pipelines::AOT_SHADER_BYTES;
pub const AOT_SHADER_COUNT: usize = pipelines::AOT_SHADER_COUNT;
pub const AOT_DXBC_VALIDATED: bool = pipelines::AOT_DXBC_VALIDATED;
#[cfg(windows)]
pub use present::D3D11FlipSurface;
pub use present::{PresentOutcome, PresentSession};
pub use slab_pool::{BufferReservation, StructuredBufferPool};
pub use warp_fast::{
    MAX_WARP_OCCLUDERS, WarpCullStats, WarpCulledPlan, WarpScrollCopyPlan, apply_scroll_copy_rgba8,
    cull_frame_plan_for_warp, plan_scroll_copy,
};

/// Standard PCI vendor and device ID for Microsoft Basic Render Driver (`WARP`).
pub const MICROSOFT_WARP_PCI_ID: (u32, u32) = (0x1414, 0x008c);

/// Returns whether a DXGI adapter is software or reports Microsoft's standard WARP PCI ID.
#[must_use]
pub const fn is_warp_adapter(vendor_id: u32, device_id: u32, is_software_flag: bool) -> bool {
    is_software_flag
        || (vendor_id == MICROSOFT_WARP_PCI_ID.0 && device_id == MICROSOFT_WARP_PCI_ID.1)
}

#[cfg(test)]
mod tests;
