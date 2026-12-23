// @author kongweiguang

use super::*;

fn keys(container: u64, scale: f32, count: usize) -> Vec<TileKey> {
    (0..count)
        .map(|tile_x| TileKey::new(container, tile_x as i32, 0, scale))
        .collect()
}

fn promoting_input<'a>(frame: u64, visible: &'a [TileKey]) -> TilePolicyInput<'a> {
    TilePolicyInput::new(7, 1.0, frame)
        .with_stable_vector_paths(2_001)
        .with_consecutive_scroll_frames(2)
        .with_visible_tiles(visible)
        .with_scrolling(true)
}

/// Verifies strict path and scroll thresholds plus immediate external-surface eviction.
#[test]
fn promotion_thresholds_and_external_surfaces_are_enforced() {
    let visible = keys(7, 1.0, 1);
    let mut policy = TilePolicy::new();
    assert!(
        policy
            .update(
                TilePolicyInput::new(7, 1.0, 0)
                    .with_stable_vector_paths(2_000)
                    .with_consecutive_scroll_frames(2)
                    .with_visible_tiles(&visible)
                    .with_scrolling(true),
            )
            .is_empty()
    );
    assert!(
        policy
            .update(
                TilePolicyInput::new(7, 1.0, 1)
                    .with_stable_vector_paths(2_001)
                    .with_consecutive_scroll_frames(1)
                    .with_visible_tiles(&visible)
                    .with_scrolling(true),
            )
            .is_empty()
    );

    let promoted = policy.update(promoting_input(2, &visible));
    assert!(matches!(promoted.as_slice(), [TileAction::Acquire { .. }]));
    assert_eq!(policy.active_bytes(), RASTER_TILE_BYTES);

    let external = policy.update(promoting_input(3, &visible).with_external_surface(true));
    assert!(matches!(external.as_slice(), [TileAction::Evict { key, .. }] if *key == visible[0]));
    assert_eq!(policy.active_bytes(), 0);
}

/// Verifies the byte cap and least-recently-used eviction order.
#[test]
fn budget_eviction_is_lru_and_precedes_each_acquire() {
    let all = keys(7, 1.0, 24);
    let mut policy = TilePolicy::new();
    let initial = policy.update(promoting_input(0, &all[..16]));
    assert_eq!(initial.len(), 16);
    assert_eq!(policy.active_bytes(), MAX_RASTER_TILE_BUDGET_BYTES);

    let actions = policy.update(promoting_input(1, &all));
    assert_eq!(policy.active_bytes(), MAX_RASTER_TILE_BUDGET_BYTES);
    assert_eq!(policy.active_tile_count(), 16);
    let first_evict = actions
        .iter()
        .position(|action| matches!(action, TileAction::Evict { key, .. } if *key == all[0]));
    let first_new_acquire = actions
        .iter()
        .position(|action| matches!(action, TileAction::Acquire { key, .. } if *key == all[16]));
    assert!(
        first_evict.is_some_and(|index| first_new_acquire.is_some_and(|acquire| index < acquire))
    );

    let mut accounted = MAX_RASTER_TILE_BUDGET_BYTES;
    for action in actions {
        match action {
            TileAction::Acquire { bytes, .. } => accounted += bytes,
            TileAction::Evict { bytes, .. } => accounted -= bytes,
            TileAction::Retain { .. } => {}
        }
        assert!(accounted <= MAX_RASTER_TILE_BUDGET_BYTES);
    }
}

/// Verifies all active tiles expire after a full idle reclamation window.
#[test]
fn idle_reclamation_releases_every_tile_after_120_frames() {
    let visible = keys(7, 1.0, 4);
    let mut policy = TilePolicy::new();
    policy.update(promoting_input(0, &visible));
    assert_eq!(policy.active_bytes(), 4 * RASTER_TILE_BYTES);

    let mut final_actions = Vec::new();
    for frame in 1..=u64::from(TILE_IDLE_RECLAIM_FRAMES) {
        final_actions =
            policy.update(TilePolicyInput::new(7, 1.0, frame).with_visible_tiles(&visible));
    }
    assert_eq!(policy.active_bytes(), 0);
    assert_eq!(
        final_actions
            .iter()
            .filter(|action| matches!(action, TileAction::Evict { .. }))
            .count(),
        visible.len()
    );
}

/// Verifies old-scale resources are evicted before a changed scale can acquire tiles.
#[test]
fn scale_change_evicts_old_scale_before_any_new_acquisition() {
    let old = keys(7, 1.0, 3);
    let new = keys(7, 1.25, 2);
    let mut policy = TilePolicy::new();
    policy.update(promoting_input(0, &old));
    assert_eq!(policy.active_bytes(), 3 * RASTER_TILE_BYTES);

    let actions = policy.update(TilePolicyInput::new(7, 1.25, 1).with_visible_tiles(&new));
    assert_eq!(policy.active_bytes(), 0);
    assert_eq!(actions.len(), old.len());
    assert!(
        actions
            .iter()
            .all(|action| matches!(action, TileAction::Evict { .. }))
    );
    for old_key in old {
        assert!(
            actions
                .iter()
                .any(|action| matches!(action, TileAction::Evict { key, .. } if *key == old_key))
        );
    }
}

/// Verifies signed zero has one stable tile identity for hashing and equality.
#[test]
fn tile_key_normalizes_negative_zero_for_hash_identity() {
    let positive = TileKey::new(3, 4, 5, 0.0);
    let negative = TileKey::new(3, 4, 5, -0.0);
    assert_eq!(positive, negative);
    assert_eq!(positive.scale_bits(), 0.0_f32.to_bits());
}
