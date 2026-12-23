// @author kongweiguang

//! Real D3D11 offscreen target, AOT pipeline execution, atlas uploads, and staging readback.

use kpui_render::RenderError;
use kpui_scene::{DamageSet, FramePlan};

#[derive(Debug)]
struct HeadlessTargetState {
    width: u32,
    height: u32,
    #[cfg(windows)]
    native: native::NativeHeadlessTarget,
}

/// Offscreen `R8G8B8A8_UNORM` D3D11 target backed by a staging readback texture.
#[derive(Debug)]
pub struct D3D11HeadlessTarget {
    state: HeadlessTargetState,
}

impl D3D11HeadlessTarget {
    /// Creates a WARP target for deterministic offscreen rendering and readback.
    pub fn new(width: u32, height: u32) -> Result<Self, RenderError> {
        if width == 0 || height == 0 || width > 16_384 || height > 16_384 {
            return Err(RenderError::ExtensionFailed(
                "invalid D3D11 headless extent",
            ));
        }
        #[cfg(windows)]
        {
            let native =
                native::NativeHeadlessTarget::new(width, height, true).map_err(map_native_error)?;
            Ok(Self {
                state: HeadlessTargetState {
                    width,
                    height,
                    native,
                },
            })
        }
        #[cfg(not(windows))]
        {
            Err(RenderError::ExtensionFailed(
                "D3D11 is only available on Windows",
            ))
        }
    }

    /// Uploads or replaces a grayscale R8 atlas page at a strictly increasing page generation.
    pub fn upload_glyph_page(
        &mut self,
        page: u16,
        page_generation: u32,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<(), RenderError> {
        #[cfg(windows)]
        {
            self.state
                .native
                .upload_glyph_page(page, page_generation, width, height, pixels)
                .map_err(map_native_error)
        }
        #[cfg(not(windows))]
        {
            let _ = (page, page_generation, width, height, pixels);
            Err(RenderError::ExtensionFailed(
                "D3D11 is only available on Windows",
            ))
        }
    }

    /// Uploads or replaces a premultiplied RGBA8 sprite page at a new resource generation.
    pub fn upload_sprite_page(
        &mut self,
        page: u16,
        page_generation: u32,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<(), RenderError> {
        #[cfg(windows)]
        {
            self.state
                .native
                .upload_sprite_page(page, page_generation, width, height, pixels)
                .map_err(map_native_error)
        }
        #[cfg(not(windows))]
        {
            let _ = (page, page_generation, width, height, pixels);
            Err(RenderError::ExtensionFailed(
                "D3D11 is only available on Windows",
            ))
        }
    }

    /// Executes the plan through the real AOT shaders and returns tightly packed RGBA8 pixels.
    pub fn render(&mut self, plan: &FramePlan) -> Result<Vec<u8>, RenderError> {
        if plan.viewport().width.0 as u32 != self.state.width
            || plan.viewport().height.0 as u32 != self.state.height
        {
            return Err(RenderError::ExtensionFailed(
                "frame viewport does not match headless target",
            ));
        }
        #[cfg(windows)]
        {
            self.state.native.render(plan).map_err(map_native_error)
        }
        #[cfg(not(windows))]
        {
            let _ = plan;
            Err(RenderError::ExtensionFailed(
                "D3D11 is only available on Windows",
            ))
        }
    }

    /// Applies `BufferAgeRing` damage to the persistent offscreen target and reads back RGBA8 pixels.
    pub fn render_with_damage(
        &mut self,
        plan: &FramePlan,
        damage: DamageSet,
    ) -> Result<Vec<u8>, RenderError> {
        if plan.viewport().width.0 as u32 != self.state.width
            || plan.viewport().height.0 as u32 != self.state.height
        {
            return Err(RenderError::ExtensionFailed(
                "frame viewport does not match headless target",
            ));
        }
        #[cfg(windows)]
        {
            self.state
                .native
                .render_with_damage(plan, damage)
                .map_err(map_native_error)
        }
        #[cfg(not(windows))]
        {
            let _ = (plan, damage);
            Err(RenderError::ExtensionFailed(
                "D3D11 is only available on Windows",
            ))
        }
    }

    /// Returns the fixed physical target extent.
    #[must_use]
    pub const fn extent(&self) -> (u32, u32) {
        (self.state.width, self.state.height)
    }

    /// Creates a hardware-first target for an application surface.
    #[cfg(windows)]
    pub(crate) fn new_hardware(width: u32, height: u32) -> Result<Self, RenderError> {
        if width == 0 || height == 0 || width > 16_384 || height > 16_384 {
            return Err(RenderError::ExtensionFailed("invalid D3D11 surface extent"));
        }
        let native =
            native::NativeHeadlessTarget::new(width, height, false).map_err(map_native_error)?;
        Ok(Self {
            state: HeadlessTargetState {
                width,
                height,
                native,
            },
        })
    }

    #[cfg(windows)]
    pub(crate) fn is_warp(&self) -> bool {
        self.state.native.device.is_warp
    }

    #[cfg(windows)]
    pub(crate) fn native_device(&self) -> &crate::device::NativeDevice {
        &self.state.native.device
    }

    #[cfg(windows)]
    pub(crate) fn render_damage_only(
        &mut self,
        plan: &FramePlan,
        damage: DamageSet,
    ) -> Result<(), RenderError> {
        self.state
            .native
            .render_damage_only(plan, damage)
            .map_err(map_native_error)
    }

    #[cfg(windows)]
    pub(crate) fn copy_damage_to(
        &self,
        destination: &crate::com::ComPtr,
        damage: &DamageSet,
    ) -> Result<(), RenderError> {
        self.state
            .native
            .copy_damage_to(destination, damage)
            .map_err(map_native_error)
    }
}

#[cfg(windows)]
fn map_native_error(hresult: i32) -> RenderError {
    if hresult == crate::device::DXGI_ERROR_DEVICE_REMOVED
        || hresult == crate::device::DXGI_ERROR_DEVICE_RESET
    {
        RenderError::DeviceLost
    } else {
        RenderError::ExtensionFailed("D3D11 native operation failed")
    }
}

#[cfg(windows)]
pub(crate) mod native;
