// @author kongweiguang

//! Surface-aware preparation entry points for the D3D11 backend.

use super::D3D11Backend;
use kpui_render::{FrameResources, PreparedFrame, RenderError, TargetStamp};
use kpui_scene::FramePlan;
use kpui_types::SurfaceId;

impl D3D11Backend {
    /// Prepares a frame for an explicit surface when the backend owns multiple targets.
    pub fn prepare_for_surface(
        &mut self,
        plan: &FramePlan,
        resources: &mut FrameResources<'_>,
        surface: SurfaceId,
    ) -> Result<PreparedFrame, RenderError> {
        self.prepare_internal(plan, resources, Some(surface))
    }

    pub(super) fn prepare_internal(
        &mut self,
        plan: &FramePlan,
        resources: &mut FrameResources<'_>,
        requested_surface: Option<SurfaceId>,
    ) -> Result<PreparedFrame, RenderError> {
        if resources.ledger().id() != self.ledger.id() || self.fence_query_failed {
            return Err(RenderError::ExtensionFailed(
                "D3D11 prepare state or ledger mismatch",
            ));
        }
        let op_count = plan
            .ops()
            .len()
            .checked_add(plan.draw_streams().len())
            .and_then(|count| u32::try_from(count).ok())
            .ok_or(RenderError::LedgerOverflow)?;
        resources.reserve_pins(1)?;
        let target_stamp = self.stamp_for_prepare(requested_surface)?;
        resources.into_prepared_frame_with_pool(&self.preparation, plan, target_stamp, op_count)
    }

    fn stamp_for_prepare(
        &self,
        requested_surface: Option<SurfaceId>,
    ) -> Result<TargetStamp, RenderError> {
        #[cfg(windows)]
        let surface = match requested_surface {
            Some(surface) => surface,
            None if self.surfaces.len() == 1 => self.surfaces[0].id,
            None if self.surfaces.is_empty() => SurfaceId::INVALID,
            None => {
                return Err(RenderError::ExtensionFailed(
                    "prepare requires an explicit surface for a multi-surface backend",
                ));
            }
        };
        #[cfg(not(windows))]
        let surface = requested_surface.unwrap_or(SurfaceId::INVALID);
        #[cfg(windows)]
        let configuration_revision = if surface.is_defined() {
            self.surfaces
                .iter()
                .find(|entry| entry.id == surface)
                .map(|entry| entry.configuration_revision)
                .ok_or(RenderError::ExtensionFailed("unknown D3D11 surface"))?
        } else {
            self.configuration_revision
        };
        #[cfg(not(windows))]
        let configuration_revision = self.configuration_revision;
        Ok(TargetStamp::new(
            surface,
            configuration_revision,
            self.ledger.device_generation(),
        ))
    }

    pub(super) fn stamp_for_submit(&self, surface: SurfaceId) -> Result<TargetStamp, RenderError> {
        #[cfg(windows)]
        let configuration_revision = self
            .surfaces
            .iter()
            .find(|entry| entry.id == surface)
            .map(|entry| entry.configuration_revision)
            .ok_or(RenderError::ExtensionFailed("unknown D3D11 surface"))?;
        #[cfg(not(windows))]
        let configuration_revision = self.configuration_revision;
        Ok(TargetStamp::new(
            surface,
            configuration_revision,
            self.ledger.device_generation(),
        ))
    }
}
