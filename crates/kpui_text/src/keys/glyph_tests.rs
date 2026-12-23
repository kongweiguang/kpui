// @author kongweiguang

//! Namespace, retirement, and grayscale fallback regressions.

use super::*;

/// Confirms separately created registries cannot alias equal local glyph numbers.
#[test]
fn registries_have_explicit_isolated_namespaces() {
    let first = GlyphKeyRegistry::default();
    let second = GlyphKeyRegistry::default();
    let key = GlyphRasterKey::new(7, 65, 896);
    let first_lease = first.intern_lease(&key).unwrap();
    let second_lease = second.intern_lease(&key).unwrap();
    assert_eq!(first_lease.glyph_id(), second_lease.glyph_id());
    assert_ne!(first_lease.registry_id(), second_lease.registry_id());
    assert_ne!(first_lease.namespaced_id(), second_lease.namespaced_id());
}

/// Confirms the final lease retires its key and monotonic IDs prevent ABA reuse.
#[test]
fn registry_retires_only_after_last_owner_without_aba_reuse() {
    let registry = GlyphKeyRegistry::default();
    let key = GlyphRasterKey::new(7, 65, 896);
    let first = registry.intern_lease(&key).unwrap();
    let old_id = first.glyph_id();
    let second = first.clone();
    drop(first);
    assert!(registry.lookup(old_id).is_some());
    drop(second);
    assert!(registry.lookup(old_id).is_none());
    let replacement = registry
        .intern_lease(&GlyphRasterKey::new(7, 66, 896))
        .unwrap();
    assert_ne!(replacement.glyph_id(), old_id);
}

/// Confirms clear-type fallback receives an independent one-channel cache identity.
#[test]
fn clear_type_fallback_reinterns_grayscale_identity() {
    let registry = GlyphKeyRegistry::default();
    let clear_type = GlyphRasterKey::new(11, 42, 1024).with_raster_mode(RasterMode::Subpixel);
    let clear_lease = registry.intern_lease(&clear_type).unwrap();
    let gray_lease = resolve_grayscale_fallback(&registry, &clear_type).unwrap();
    assert_ne!(clear_lease.glyph_id(), gray_lease.glyph_id());
    assert_eq!(
        registry
            .lookup(gray_lease.glyph_id())
            .map(|key| key.raster_mode()),
        Some(RasterMode::Grayscale)
    );
}
