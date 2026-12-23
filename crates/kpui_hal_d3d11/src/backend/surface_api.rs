// @author kongweiguang

//! Safe surface attachment and resize operations for the D3D11 backend.

use super::D3D11Backend;
use kpui_render::RenderError;
use kpui_types::SurfaceId;

impl D3D11Backend {
    /// Attaches a stepped DComp-backed composition swapchain and returns active/backing extents.
    #[allow(
        clippy::type_complexity,
        reason = "The public API contract returns active and backing pixel extent pairs"
    )]
    pub fn attach_composition_surface(
        &mut self,
        surface: SurfaceId,
        hwnd: isize,
        width: u32,
        height: u32,
    ) -> Result<((u32, u32), (u32, u32)), RenderError> {
        #[cfg(windows)]
        {
            let entry = super::SurfaceEntry::create_composition(surface, hwnd, width, height)?;
            let active = (entry.active_width, entry.active_height);
            let backing = (entry.width, entry.height);
            self.install_surface(entry)?;
            Ok((active, backing))
        }
        #[cfg(not(windows))]
        {
            let _ = (surface, hwnd, width, height);
            Err(RenderError::ExtensionFailed(
                "D3D11 is only available on Windows",
            ))
        }
    }

    /// Updates one surface while retaining a composition swapchain until its backing must grow.
    #[allow(
        clippy::type_complexity,
        reason = "The public API contract returns active and backing pixel extent pairs"
    )]
    pub fn resize_surface(
        &mut self,
        surface: SurfaceId,
        width: u32,
        height: u32,
        interactive_resize: bool,
    ) -> Result<((u32, u32), (u32, u32)), RenderError> {
        #[cfg(windows)]
        {
            let index = self
                .surfaces
                .iter()
                .position(|entry| entry.id == surface)
                .ok_or(RenderError::ExtensionFailed("unknown D3D11 surface"))?;
            if self.surfaces[index].dcomp.is_some() {
                let reallocation_required = {
                    let entry = &self.surfaces[index];
                    let dcomp = entry.dcomp.as_ref().ok_or(RenderError::ExtensionFailed(
                        "D3D11 surface lost its DirectComposition Visual",
                    ))?;
                    let mut preview = dcomp.extent();
                    let allocation_changed = preview
                        .resize(width, height, interactive_resize)
                        .map_err(super::native::map_dcomp_operation)?;
                    allocation_changed || preview.allocated_px() != (entry.width, entry.height)
                };
                if reallocation_required {
                    self.advance_surface_revision(index)?;
                }
                let ((active, backing), _) =
                    self.surfaces[index].resize_composition(width, height, interactive_resize)?;
                return Ok((active, backing));
            }

            let entry = &self.surfaces[index];
            if (entry.width, entry.height) == (width, height) {
                return Ok((
                    (entry.active_width, entry.active_height),
                    (entry.width, entry.height),
                ));
            }
            let replacement = super::SurfaceEntry::create(surface, width, height, entry.hwnd)
                .map_err(super::map_hresult)?;
            self.install_surface(replacement)?;
            let entry = &self.surfaces[index];
            Ok((
                (entry.active_width, entry.active_height),
                (entry.width, entry.height),
            ))
        }
        #[cfg(not(windows))]
        {
            let _ = (surface, width, height, interactive_resize);
            Err(RenderError::ExtensionFailed(
                "D3D11 is only available on Windows",
            ))
        }
    }

    /// Advances the backend configuration stamp before a backing replacement becomes observable.
    #[cfg(windows)]
    fn advance_surface_revision(&mut self, index: usize) -> Result<(), RenderError> {
        let next_revision = self
            .configuration_revision
            .checked_add(1)
            .ok_or(RenderError::LedgerOverflow)?;
        self.configuration_revision = next_revision;
        self.surfaces[index].configuration_revision = next_revision;
        Ok(())
    }
}
