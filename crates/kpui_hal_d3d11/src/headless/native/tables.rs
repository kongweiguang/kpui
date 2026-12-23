// @author kongweiguang

//! Frame-local transform and clip `StructuredBuffer` uploads for headless draws.

use std::collections::HashMap;

use crate::com::{ComPtr, bind_pixel_resource, create_structured_buffer};
use kpui_scene::{DrawSegment, ExecutableClipRecord, FramePlan, TransformClass, TransformRecord};
use kpui_types::{ClipId, TransformId};

const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;
pub(super) const E_UNSUPPORTED_TRANSFORM: i32 = 0x8000_4001u32 as i32;
pub(super) const E_GLYPH_MODE_MISMATCH: i32 = 0x8007_000du32 as i32;
const NO_PARENT: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct GpuTransformRecord {
    world_x: [f32; 4],
    world_y: [f32; 4],
    local_x: [f32; 4],
    local_y: [f32; 4],
}

#[derive(Clone, Copy)]
struct GpuClipRecord {
    bounds: [f32; 4],
    radii: [f32; 4],
    transform_index: u32,
    parent_index: u32,
    flags: u32,
    reserved: u32,
}

#[derive(Clone, Copy)]
struct ClipGeometry {
    bounds: [f32; 4],
    radii: [f32; 4],
    transform: TransformId,
}

/// Keeps buffer resources alive while their SRVs are bound on the immediate context.
pub(super) struct BoundFrameTables {
    _transform_buffer: ComPtr,
    _clip_buffer: ComPtr,
    _transform_view: ComPtr,
    _clip_view: ComPtr,
    pub(super) transform_count: usize,
    pub(super) clip_root_count: usize,
}

/// Uploads per-segment transforms and clip chains and binds them to the VS and PS stages.
pub(super) fn bind_frame_tables(
    device: &ComPtr,
    context: &ComPtr,
    plan: &FramePlan,
    segment_index: Option<u32>,
    extra_clips: &[ClipId],
    excluded_clips: &[ClipId],
) -> Result<BoundFrameTables, i32> {
    let (transform_bytes, clip_bytes, transform_count, clip_root_count) =
        encode_frame_tables(plan, segment_index, extra_clips, excluded_clips)?;
    let (transform_buffer, transform_view) =
        create_structured_buffer(device, &transform_bytes, 64)?;
    let (clip_buffer, clip_view) = create_structured_buffer(device, &clip_bytes, 48)?;
    bind_vertex_resource(context, &transform_view, 1);
    bind_pixel_resource(context, &clip_view, 2);
    bind_pixel_resource(context, &transform_view, 3);
    Ok(BoundFrameTables {
        _transform_buffer: transform_buffer,
        _clip_buffer: clip_buffer,
        _transform_view: transform_view,
        _clip_view: clip_view,
        transform_count,
        clip_root_count,
    })
}

/// Checks that ClearType can use this stream's already resolved grayscale-width layout safely.
pub(super) fn cleartype_ids_are_opaque_and_identity(
    plan: &FramePlan,
    segment_index: Option<u32>,
    glyphs: &[kpui_scene::GlyphInstance],
) -> Result<bool, i32> {
    let segment = resolve_segment(plan, segment_index)?;
    for glyph in glyphs {
        let packed = glyph.xform_and_clip;
        if packed >> 30 != 0 {
            return Ok(false);
        }
        let transform_local = (packed & 0xffff) as usize;
        let clip_local = ((packed >> 16) & 0x3fff) as usize;
        let transform_id = transform_id_at(segment, transform_local)?;
        let Some(transform) = plan.transform_record(transform_id) else {
            return Err(E_INVALIDARG);
        };
        if transform.classification() != TransformClass::Identity
            || clip_id_at(segment, clip_local)? != ClipId::NONE
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Validates packed local IDs before any shader can index beyond its uploaded SRV.
pub(super) fn validate_packed_ids(tables: &BoundFrameTables, packed: u32) -> Result<(), i32> {
    let transform = (packed & 0xffff) as usize;
    let clip = ((packed >> 16) & 0x3fff) as usize;
    if packed >> 30 != 0 || transform >= tables.transform_count || clip >= tables.clip_root_count {
        Err(E_INVALIDARG)
    } else {
        Ok(())
    }
}

/// Serializes a segment's direct remap roots and inherited clip chains into shader ABI records.
fn encode_frame_tables(
    plan: &FramePlan,
    segment_index: Option<u32>,
    extra_clips: &[ClipId],
    excluded_clips: &[ClipId],
) -> Result<(Vec<u8>, Vec<u8>, usize, usize), i32> {
    let segment = resolve_segment(plan, segment_index)?;
    let mut transforms = Vec::new();
    let mut transform_map = HashMap::new();
    if let Some(ids) = segment
        .map(|segment| segment.transform_ids.as_slice())
        .filter(|ids| !ids.is_empty())
    {
        for id in ids {
            ensure_transform(plan, *id, &mut transforms, &mut transform_map)?;
        }
    } else {
        ensure_transform(
            plan,
            TransformId::IDENTITY,
            &mut transforms,
            &mut transform_map,
        )?;
    }
    let (clips, clip_root_count) = encode_clip_table(
        plan,
        segment,
        extra_clips,
        excluded_clips,
        &mut transforms,
        &mut transform_map,
    )?;
    let transform_count = transforms.len();
    Ok((
        encode_transforms(&transforms),
        encode_clips(&clips),
        transform_count,
        clip_root_count,
    ))
}

/// Builds one synthetic root per packed clip index and appends its deduplicated chain records.
fn encode_clip_table(
    plan: &FramePlan,
    segment: Option<&DrawSegment>,
    extra_clips: &[ClipId],
    excluded_clips: &[ClipId],
    transforms: &mut Vec<GpuTransformRecord>,
    transform_map: &mut HashMap<TransformId, u32>,
) -> Result<(Vec<GpuClipRecord>, usize), i32> {
    let clip_roots = segment
        .map(|segment| segment.clip_ids.as_slice())
        .filter(|ids| !ids.is_empty())
        .map_or_else(|| vec![ClipId::NONE], <[ClipId]>::to_vec);
    if clip_roots.len() > 1 << 14 {
        return Err(E_INVALIDARG);
    }
    let empty_root = GpuClipRecord {
        bounds: [0.0; 4],
        radii: [0.0; 4],
        transform_index: 0,
        parent_index: NO_PARENT,
        flags: 1,
        reserved: 0,
    };
    let mut clips = vec![empty_root; clip_roots.len() + 1];
    for (local_index, root) in clip_roots.iter().copied().enumerate() {
        let root_index = local_index + 1;
        let mut chain_ids = Vec::new();
        let mut chain = Vec::new();
        append_root_chain(plan, root, excluded_clips, &mut chain_ids, &mut chain)?;
        for extra in extra_clips {
            append_root_chain(plan, *extra, excluded_clips, &mut chain_ids, &mut chain)?;
        }
        let mut parent = NO_PARENT;
        for geometry in chain.into_iter().rev() {
            let transform_index =
                ensure_transform(plan, geometry.transform, transforms, transform_map)?;
            let next_index = u32::try_from(clips.len()).map_err(|_| E_INVALIDARG)?;
            clips.push(GpuClipRecord {
                bounds: geometry.bounds,
                radii: geometry.radii,
                transform_index,
                parent_index: parent,
                flags: 0,
                reserved: 0,
            });
            parent = next_index;
        }
        clips[root_index].parent_index = parent;
    }
    Ok((clips, clip_roots.len()))
}

/// Resolves a stream segment while preserving the identity-only legacy path.
fn resolve_segment(plan: &FramePlan, index: Option<u32>) -> Result<Option<&DrawSegment>, i32> {
    match index {
        Some(index) if !plan.draw_segments().is_empty() => plan
            .draw_segments()
            .get(index as usize)
            .map(Some)
            .ok_or(E_INVALIDARG),
        Some(0) | None => Ok(None),
        Some(_) => Err(E_INVALIDARG),
    }
}

/// Resolves one packed transform index to its full-width frame identity.
fn transform_id_at(segment: Option<&DrawSegment>, local: usize) -> Result<TransformId, i32> {
    match segment {
        Some(segment) if !segment.transform_ids.is_empty() => segment
            .transform_ids
            .get(local)
            .copied()
            .ok_or(E_INVALIDARG),
        _ if local == 0 => Ok(TransformId::IDENTITY),
        _ => Err(E_INVALIDARG),
    }
}

/// Resolves one packed clip index to its full-width frame identity.
fn clip_id_at(segment: Option<&DrawSegment>, local: usize) -> Result<ClipId, i32> {
    match segment {
        Some(segment) if !segment.clip_ids.is_empty() => {
            segment.clip_ids.get(local).copied().ok_or(E_INVALIDARG)
        }
        _ if local == 0 => Ok(ClipId::NONE),
        _ => Err(E_INVALIDARG),
    }
}

/// Deduplicates a transform record and rejects `GeneralAffine` until its AA derivative path exists.
fn ensure_transform(
    plan: &FramePlan,
    id: TransformId,
    transforms: &mut Vec<GpuTransformRecord>,
    transform_map: &mut HashMap<TransformId, u32>,
) -> Result<u32, i32> {
    if let Some(index) = transform_map.get(&id) {
        return Ok(*index);
    }
    let record = plan.transform_record(id).ok_or(E_INVALIDARG)?;
    if record.classification() == TransformClass::GeneralAffine {
        return Err(E_UNSUPPORTED_TRANSFORM);
    }
    let index = u32::try_from(transforms.len()).map_err(|_| E_INVALIDARG)?;
    transforms.push(gpu_transform(record));
    transform_map.insert(id, index);
    Ok(index)
}

/// Converts checked affine coefficients into the stable four-vector HLSL record layout.
fn gpu_transform(record: TransformRecord) -> GpuTransformRecord {
    let [a, b, c, d, tx, ty] = record.world_from_local().coeffs();
    let [ia, ib, ic, id, itx, ity] = record.local_from_world().coeffs();
    GpuTransformRecord {
        world_x: [a, c, tx, 0.0],
        world_y: [b, d, ty, 0.0],
        local_x: [ia, ic, itx, 0.0],
        local_y: [ib, id, ity, 0.0],
    }
}

/// Resolves a clip and its parent chain, stopping at clips deferred by an enclosing layer.
fn append_root_chain(
    plan: &FramePlan,
    root: ClipId,
    excluded: &[ClipId],
    chain_ids: &mut Vec<ClipId>,
    output: &mut Vec<ClipGeometry>,
) -> Result<(), i32> {
    let mut current = Some(root);
    let mut visited = Vec::new();
    while let Some(id) = current {
        if id == ClipId::NONE || excluded.contains(&id) {
            break;
        }
        if visited.contains(&id) {
            return Err(E_INVALIDARG);
        }
        visited.push(id);
        if chain_ids.contains(&id) {
            current = plan
                .executable_clip(id)
                .and_then(ExecutableClipRecord::parent);
            continue;
        }
        if let Some(record) = plan.executable_clip(id) {
            output.push(ClipGeometry {
                bounds: record.local_bounds(),
                radii: record.radii(),
                transform: record.transform(),
            });
            chain_ids.push(id);
            current = record.parent();
        } else if let Some(rect) = plan.clip_rect(id.0) {
            output.push(ClipGeometry {
                bounds: [
                    rect.x0 as f32,
                    rect.y0 as f32,
                    (i64::from(rect.x1) - i64::from(rect.x0)) as f32,
                    (i64::from(rect.y1) - i64::from(rect.y0)) as f32,
                ],
                radii: [0.0; 4],
                transform: TransformId::IDENTITY,
            });
            chain_ids.push(id);
            current = None;
        } else {
            return Err(E_INVALIDARG);
        }
    }
    Ok(())
}

/// Encodes transform records without exposing Rust struct padding to D3D11.
fn encode_transforms(records: &[GpuTransformRecord]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(records.len() * 64);
    for record in records {
        for vector in [
            record.world_x,
            record.world_y,
            record.local_x,
            record.local_y,
        ] {
            for value in vector {
                bytes.extend_from_slice(&value.to_ne_bytes());
            }
        }
    }
    bytes
}

/// Encodes clip records with an explicit 48-byte stride shared with every pixel shader.
fn encode_clips(records: &[GpuClipRecord]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(records.len() * 48);
    for record in records {
        for value in record.bounds.into_iter().chain(record.radii) {
            bytes.extend_from_slice(&value.to_ne_bytes());
        }
        for value in [
            record.transform_index,
            record.parent_index,
            record.flags,
            record.reserved,
        ] {
            bytes.extend_from_slice(&value.to_ne_bytes());
        }
    }
    bytes
}

/// Binds a live SRV at VS slot `t1`, where vertex shaders read transform records.
fn bind_vertex_resource(context: &ComPtr, view: &ComPtr, slot: u32) {
    type SetResources =
        unsafe extern "system" fn(*mut core::ffi::c_void, u32, u32, *const *mut core::ffi::c_void);
    let raw_view = view.as_raw();
    // SAFETY: slot 25 is VSSetShaderResources and the live context has the D3D11 vtable.
    let set_resources: SetResources = unsafe { crate::com::method(context.as_raw(), 25) };
    // SAFETY: the SRV remains owned and valid for the one-resource binding call.
    unsafe { set_resources(context.as_raw(), slot, 1, &raw_view) };
}
