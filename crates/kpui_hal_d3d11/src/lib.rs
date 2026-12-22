// @author kongweiguang

//! Windows 原生 Direct3D 11 渲染后端（4 条核心 AOT 管线 + WARP `0x1414:0x8c` 软件适配器遮挡剔除特化）。

/// Microsoft Basic Render Driver (WARP) 标准 PCI 标识，用于在无硬件 GPU 的虚拟机/远程桌面自动激活遮挡剔除与局部拷贝。
pub const MICROSOFT_WARP_PCI_ID: (u32, u32) = (0x1414, 0x008c);

/// 判断 DXGI 适配器是否为软件光栅设备。
#[must_use]
pub const fn is_warp_adapter(vendor_id: u32, device_id: u32, is_software_flag: bool) -> bool {
    is_software_flag
        || (vendor_id == MICROSOFT_WARP_PCI_ID.0 && device_id == MICROSOFT_WARP_PCI_ID.1)
}
