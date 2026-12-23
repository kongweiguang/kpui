// @author kongweiguang

//! Reusable resolution of executable, legacy, and packed clip references.

use kpui_scene::FramePlan;
use kpui_types::ClipId;

use super::resolve_transform;
use crate::kernel_scalar::ScalarRenderError;
use crate::kernel_scalar::geometry::{
    ClipShape, clip_record_rect, float_bounds_to_rect, intersect_optional_rects, world_bounds,
};
use crate::kernel_scalar::resources::ScalarReferenceResources;

/// Resolves an explicit clip ID and its parent chain into caller-owned world-aware masks.
pub(in crate::kernel_scalar) fn resolve_clip_into(
    plan: &FramePlan,
    resources: &ScalarReferenceResources<'_>,
    id: ClipId,
    output: &mut Vec<ClipShape>,
    visited: &mut Vec<ClipId>,
) -> Result<(), ScalarRenderError> {
    output.clear();
    visited.clear();
    if id == ClipId::NONE {
        return Ok(());
    }
    if plan.executable_clip(id).is_some() {
        let mut current = Some(id);
        while let Some(clip_id) = current {
            if visited.contains(&clip_id) {
                return Err(ScalarRenderError::UnknownClipId);
            }
            visited
                .try_reserve(1)
                .map_err(|_| ScalarRenderError::Overflow)?;
            visited.push(clip_id);
            let record = plan
                .executable_clip(clip_id)
                .ok_or(ScalarRenderError::UnknownClipId)?;
            current = record.parent();
        }
        output
            .try_reserve(visited.len())
            .map_err(|_| ScalarRenderError::Overflow)?;
        for clip_id in visited.iter().rev() {
            let record = plan
                .executable_clip(*clip_id)
                .ok_or(ScalarRenderError::UnknownClipId)?;
            let transform = resolve_transform(plan, record.transform())?;
            let bounds = record.local_bounds();
            let world = world_bounds(bounds, transform)?;
            let rect = float_bounds_to_rect(world)?;
            output.push(ClipShape::new(
                Some(rect),
                bounds,
                record.radii(),
                transform,
                record.radii().iter().any(|radius| *radius > 0.0),
            ));
        }
        return Ok(());
    }
    let frame_rect = plan.clip_rect(id.0);
    let record = resources.clip_record(id);
    if frame_rect.is_none() && record.is_none() {
        return Err(ScalarRenderError::UnknownClipId);
    }
    let record_rect = record.map(clip_record_rect).transpose()?;
    let rect = intersect_optional_rects(frame_rect, record_rect);
    output
        .try_reserve(1)
        .map_err(|_| ScalarRenderError::Overflow)?;
    if let Some(record) = record {
        if record
            .corner_radii
            .iter()
            .any(|radius| !radius.is_finite() || *radius < 0.0)
        {
            return Err(ScalarRenderError::Overflow);
        }
        output.push(ClipShape::new(
            rect,
            record.bounds,
            record.corner_radii,
            kpui_scene::TransformRecord::default(),
            record.is_complex(),
        ));
    } else {
        output.push(ClipShape::new(
            rect,
            [0.0; 4],
            [0.0; 4],
            kpui_scene::TransformRecord::default(),
            false,
        ));
    }
    Ok(())
}

/// Resolves a dense clip field and appends its shapes to reusable scratch storage.
pub(super) fn resolve_packed_clip_into(
    plan: &FramePlan,
    resources: &ScalarReferenceResources<'_>,
    segment: u32,
    packed: u32,
    output: &mut Vec<ClipShape>,
    visited: &mut Vec<ClipId>,
) -> Result<(), ScalarRenderError> {
    let local_clip = ((packed >> 16) & 0x3fff) as usize;
    if plan.draw_segments().is_empty() && segment == 0 && local_clip == 0 {
        output.clear();
        return Ok(());
    }
    let segment = usize::try_from(segment).map_err(|_| ScalarRenderError::UnknownClipId)?;
    let id = plan
        .draw_segments()
        .get(segment)
        .and_then(|entry| entry.clip_ids.get(local_clip))
        .copied()
        .ok_or(ScalarRenderError::UnknownClipId)?;
    resolve_clip_into(plan, resources, id, output, visited)
}
