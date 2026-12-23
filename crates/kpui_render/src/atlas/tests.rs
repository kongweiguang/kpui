// @author kongweiguang

//! Glyph atlas collision, pinning, generation, storage-format, and alpha tests.

use super::*;
use crate::{DeviceGeneration, FrameResources, color_pipe::cleartype_blend_opaque};
use kpui_text::GlyphBitmap;
use kpui_types::GlyphCacheId;

#[test]
fn historical_glyph_key_collision_pair_stays_distinct() {
    let registry = kpui_text::GlyphKeyRegistry::default();
    let first = registry.intern(&kpui_text::GlyphRasterKey::new(7, 65, 896).with_weight(400));
    let second = registry.intern(&kpui_text::GlyphRasterKey::new(7, 64, 896).with_weight(402));
    assert_ne!(first, second);
}

#[test]
fn immediate_pin_prevents_same_frame_lru_self_eviction() {
    let ledger = GpuResourceLedger::new();
    let mut atlas = GlyphAtlas::new(&ledger, R8_PAGE_BYTES);
    let first = GlyphBitmap::new(300, 512, 0, 0, vec![90; 300 * 512]).unwrap();
    let second = GlyphBitmap::new(300, 512, 0, 0, vec![180; 300 * 512]).unwrap();
    let first_id = GlyphCacheId::new(1).unwrap();
    let second_id = GlyphCacheId::new(2).unwrap();
    let mut frame = FrameResources::new(&ledger);
    let location = atlas
        .resolve_glyph(first_id, &first, true, &mut frame)
        .unwrap();
    assert_eq!(
        ledger.pin_count(page_resource_id(&atlas, location.page_id)),
        1
    );
    assert_eq!(
        atlas.resolve_glyph(second_id, &second, true, &mut frame),
        Err(AtlasError::AllPagesPinned)
    );
    assert!(atlas.location_is_current(location));
}

#[test]
fn page_content_revision_and_dirty_upload_watermark_are_independent() {
    let mut state = AtlasPageState::new(7);
    let initial_generation = state.page_generation();
    assert_eq!(
        state.append_glyph(3, 5, 6, 2, 0, AtlasPageFormat::R8Unorm),
        Some(1)
    );
    assert_eq!(state.page_generation(), initial_generation);
    assert_eq!(state.content_revision(), 1);
    let first = state.upload_snapshot();
    let first_rect = first.regions().next().unwrap();
    assert_eq!(first_rect.texture_offset_bytes(), 5 * 512 + 3);
    assert_eq!(first_rect.row_pitch_bytes(), 6);

    assert!(
        state
            .append_glyph(3, 6, 6, 2, 12, AtlasPageFormat::Rgba8UnormPremultipliedSrgb,)
            .is_some()
    );
    assert!(state.mark_upload_enqueued(first).is_some());
    assert_eq!(state.uploaded_revision(), 1);
    assert_eq!(state.content_revision(), 2);
    assert_eq!(state.dirty_regions().len(), 1);
    let remaining = state.upload_snapshot().regions().next().unwrap();
    assert_eq!(remaining.texture_offset_bytes(), (6 * 512 + 3) * 4);
    assert_eq!(remaining.row_pitch_bytes(), 24);
}

#[test]
fn ninth_dirty_rect_overflows_to_full_page_rebuild() {
    let mut state = AtlasPageState::new(2);
    for x in 0..9 {
        state
            .append_glyph(x, 0, 1, 1, usize::from(x), AtlasPageFormat::R8Unorm)
            .unwrap();
    }
    let snapshot = state.upload_snapshot();
    assert!(snapshot.requires_full_page());
    assert_eq!(state.dirty_regions().len(), MAX_DIRTY_ATLAS_RECTS);
    assert_eq!(snapshot.content_revision(), 9);
}

#[test]
fn a_dirty_rect_arriving_after_snapshot_survives_upload_commit() {
    let mut state = AtlasPageState::new(11);
    state
        .append_glyph(1, 1, 2, 1, 0, AtlasPageFormat::R8Unorm)
        .unwrap();
    let snapshot = state.upload_snapshot();
    state
        .append_glyph(8, 9, 3, 2, 2, AtlasPageFormat::R8Unorm)
        .unwrap();
    assert!(state.mark_upload_enqueued(snapshot).is_some());
    assert_eq!(state.uploaded_revision(), 1);
    assert_eq!(state.content_revision(), 2);
    let pending = state.upload_snapshot();
    let rects: Vec<_> = pending.regions().collect();
    assert_eq!(rects.len(), 1);
    assert_eq!((rects[0].x(), rects[0].y()), (8, 9));
}

#[test]
fn cleartype_region_uses_three_times_the_logical_row_width() {
    let mut state = AtlasPageState::new(1);
    state
        .append_glyph(4, 2, 15, 3, 0, AtlasPageFormat::R8Unorm)
        .unwrap();
    let rect = state.upload_snapshot().regions().next().unwrap();
    assert_eq!(rect.texture_offset_bytes(), 2 * 512 + 4);
    assert_eq!(rect.width(), 15);
    assert_eq!(rect.row_pitch_bytes(), 15);
}

#[test]
fn page_generation_rejects_stale_chunks_and_color_pages_are_lazy() {
    let ledger = GpuResourceLedger::new();
    let mut atlas = GlyphAtlas::new(&ledger, R8_PAGE_BYTES);
    assert_eq!(atlas.allocated_bytes(), 0);
    assert_eq!(atlas.color_bytes(), 0);
    let old = {
        let mut frame = FrameResources::new(&ledger);
        let bitmap = GlyphBitmap::new(512, 512, 0, 0, vec![128; 512 * 512]).unwrap();
        atlas
            .resolve_glyph(GlyphCacheId::new(9).unwrap(), &bitmap, true, &mut frame)
            .unwrap()
    };
    let replacement = {
        let mut frame = FrameResources::new(&ledger);
        let bitmap = GlyphBitmap::new(1, 1, 0, 0, vec![255]).unwrap();
        atlas
            .resolve_glyph(GlyphCacheId::new(10).unwrap(), &bitmap, true, &mut frame)
            .unwrap()
    };
    assert_eq!(atlas.color_bytes(), 0);
    assert_eq!(atlas.allocated_bytes(), R8_PAGE_BYTES);
    assert_eq!(old.page_id(), replacement.page_id());
    assert!(replacement.page_generation() > old.page_generation());
    assert!(
        !atlas
            .validate_cached_chunk(&[old], &mut FrameResources::new(&ledger))
            .unwrap()
    );
    {
        let mut frame = FrameResources::new(&ledger);
        assert!(
            atlas
                .validate_cached_chunk(&[replacement], &mut frame)
                .unwrap()
        );
        assert_eq!(
            ledger.pin_count(page_resource_id(&atlas, replacement.page_id())),
            1
        );
    }
    let previous_generation = replacement.page_generation();
    let _ = ledger.bump_device_generation();
    assert!(
        !atlas
            .validate_cached_chunk(&[replacement], &mut FrameResources::new(&ledger))
            .unwrap()
    );
    let rebuilt = {
        let mut frame = FrameResources::new(&ledger);
        let bitmap = GlyphBitmap::new(1, 1, 0, 0, vec![127]).unwrap();
        atlas
            .resolve_glyph(GlyphCacheId::new(10).unwrap(), &bitmap, true, &mut frame)
            .unwrap()
    };
    assert_eq!(rebuilt.device_generation(), DeviceGeneration(2));
    assert!(rebuilt.page_generation() > previous_generation);

    let color_ledger = GpuResourceLedger::new();
    let mut color_atlas = GlyphAtlas::new(&color_ledger, COLOR_PAGE_BYTES);
    assert_eq!(color_atlas.color_bytes(), 0);
    let mut color_frame = FrameResources::new(&color_ledger);
    let location = color_atlas
        .resolve_color_glyph(
            GlyphCacheId::new(11).unwrap(),
            1,
            1,
            &[10, 20, 30, 64],
            &mut color_frame,
        )
        .unwrap();
    assert_eq!(
        location.format(),
        AtlasPageFormat::Rgba8UnormPremultipliedSrgb
    );
    assert_eq!(color_atlas.color_bytes(), COLOR_PAGE_BYTES);
}

#[test]
fn cleartype_uses_three_linear_r8_texels_and_keeps_opaque_alpha() {
    let ledger = GpuResourceLedger::new();
    let mut atlas = GlyphAtlas::new(&ledger, R8_PAGE_BYTES);
    let bitmap = GlyphBitmap::new_cleartype(2, 1, 0, 0, vec![255, 0, 0, 0, 128, 255]).unwrap();
    let mut frame = FrameResources::new(&ledger);
    let location = atlas
        .resolve_glyph(GlyphCacheId::new(12).unwrap(), &bitmap, true, &mut frame)
        .unwrap();
    assert_eq!(location.mode(), GlyphMode::ClearTypeGlyph);
    assert_eq!(location.format(), AtlasPageFormat::R8Unorm);
    assert_eq!(location.storage_width_texels(), 6);
    assert_eq!(
        cleartype_blend_opaque([20, 40, 60, 255], [255, 200, 100, 255], [255, 128, 64]),
        Some([255, 120, 70, 255])
    );
    let fallback = atlas
        .resolve_glyph(GlyphCacheId::new(13).unwrap(), &bitmap, false, &mut frame)
        .unwrap();
    assert_eq!(fallback.mode(), GlyphMode::MonoGlyph);
    assert_eq!(fallback.storage_width_texels(), 2);
}

fn page_resource_id(atlas: &GlyphAtlas<'_>, page: AtlasPageId) -> crate::ResourceId {
    atlas
        .page(page)
        .map_or(crate::ResourceId(0), |entry| entry.lease.id())
}
