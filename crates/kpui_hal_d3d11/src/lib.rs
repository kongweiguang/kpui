// @author kongweiguang

//! Windows native `Direct3D` 11 rendering backend (4 core AOT pipelines + `WARP` `0x1414:0x008c` software-adapter occlusion-culling specialization).

/// Standard PCI vendor and device ID for Microsoft Basic Render Driver (`WARP`).
/// Enables occlusion culling and partial-scroll copy fast paths on VMs and RDP sessions without hardware GPUs.
pub const MICROSOFT_WARP_PCI_ID: (u32, u32) = (0x1414, 0x008c);

/// Returns `true` if the DXGI adapter is a software rasterizer (checks `DXGI_ADAPTER_FLAG_SOFTWARE` and the standard `WARP` PCI ID).
#[must_use]
pub const fn is_warp_adapter(vendor_id: u32, device_id: u32, is_software_flag: bool) -> bool {
    is_software_flag
        || (vendor_id == MICROSOFT_WARP_PCI_ID.0 && device_id == MICROSOFT_WARP_PCI_ID.1)
}
