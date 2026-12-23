// @author kongweiguang

//! Half-open damage replay and safe immutable framebuffer materialization.

use crate::config::TestError;
use kpui::scene::{
    BlendMode, DamageRect, DrawSegment, DrawStream, FramePlan, PrimitiveKind, PrimitiveRange,
    RetainedSprite,
};
use kpui_renderer_cpu::{
    RgbaBuffer, ScalarReferenceResources, ScalarRenderError, ScalarSpriteRgba8,
    render_scalar_reference_detailed,
};
use kpui_types::{AssetId, ClipId, Color, Size, TransformId};
use std::collections::HashMap;

/// Applies only half-open declared damage rectangles from the candidate to retained pixels.
pub(super) fn apply_declared_damage(
    previous: Option<&RgbaBuffer>,
    candidate: &RgbaBuffer,
    damage: &[DamageRect],
) -> Result<RgbaBuffer, TestError> {
    let width = candidate.width();
    let height = candidate.height();
    let bytes = if let Some(previous) =
        previous.filter(|buffer| buffer.width() == width && buffer.height() == height)
    {
        let mut bytes = previous.bytes().to_vec();
        for rect in damage {
            copy_damage_rect(&mut bytes, candidate, *rect);
        }
        bytes
    } else {
        candidate.bytes().to_vec()
    };
    materialize_framebuffer(width, height, &bytes).map_err(TestError::ScalarRender)
}

/// Copies one viewport-clipped damage rectangle row by row from the candidate frame.
fn copy_damage_rect(bytes: &mut [u8], candidate: &RgbaBuffer, damage: DamageRect) {
    let rect = damage.clip_to_viewport(candidate.width() as i32, candidate.height() as i32);
    let width = candidate.width() as usize;
    let x0 = rect.x0 as usize;
    let x1 = rect.x1 as usize;
    for y in rect.y0..rect.y1 {
        let start = (y as usize * width + x0) * 4;
        let end = (y as usize * width + x1) * 4;
        if let (Some(destination), Some(source)) =
            (bytes.get_mut(start..end), candidate.bytes().get(start..end))
        {
            destination.copy_from_slice(source);
        }
    }
}

/// Rebuilds an immutable `RgbaBuffer` through the scalar sprite path without unsafe writes.
fn materialize_framebuffer(
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Result<RgbaBuffer, ScalarRenderError> {
    let sprite = ScalarSpriteRgba8::new(width, height, pixels)?;
    let asset = AssetId(1);
    let plan = FramePlan::new(
        Size::new(
            kpui_types::DevicePx(width as i32),
            kpui_types::DevicePx(height as i32),
        ),
        Color::TRANSPARENT,
        kpui_types::Revision::INITIAL,
    )
    .with_retained_sprites(vec![RetainedSprite {
        asset,
        bounds: [0.0, 0.0, width as f32, height as f32],
        tint: Color::WHITE,
        transform: TransformId::IDENTITY,
        clip: ClipId::NONE,
        flags: 0,
        blend_mode: BlendMode::SrcOver,
    }])
    .with_draw_streams(
        vec![DrawStream {
            kind: PrimitiveKind::ColorSprite,
            range: PrimitiveRange { start: 0, count: 1 },
            segment: 0,
            op_index: 0,
            sequence: 0,
        }],
        vec![DrawSegment::default()],
    );
    let mut sprites = HashMap::new();
    sprites.insert(asset, sprite);
    render_scalar_reference_detailed(
        &plan,
        &ScalarReferenceResources::new().with_sprites(&sprites),
    )
}
