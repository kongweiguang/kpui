// @author kongweiguang

use kpui_render::{GpuResourceLedger, ResourceLease};
use kpui_scene::{RASTER_TILE_BYTES, TileAction, TileKey, TilePolicy, TilePolicyInput};
use std::collections::HashMap;

/// Applies policy actions to real ledger leases in the integration fixture.
fn apply_ledger_actions(
    ledger: &GpuResourceLedger,
    leases: &mut HashMap<TileKey, ResourceLease>,
    actions: &[TileAction],
) {
    for action in actions {
        match *action {
            TileAction::Acquire { key, bytes } => {
                let lease = ledger.allocate(bytes).expect("tile allocation is valid");
                assert!(leases.insert(key, lease).is_none());
            }
            TileAction::Retain { .. } => {}
            TileAction::Evict { key, .. } => {
                let lease = leases.remove(&key).expect("evicted tile owns a lease");
                ledger
                    .retire(lease)
                    .expect("unpinned tile retires immediately");
            }
            _ => {}
        }
    }
}

/// Verifies policy actions allocate and retire ledger bytes across idle and DPI changes.
#[test]
fn tile_policy_actions_retire_ledger_bytes_after_idle_and_scale_change() {
    let visible: Vec<_> = (0..4).map(|x| TileKey::new(9, x, 0, 1.0)).collect();
    let ledger = GpuResourceLedger::new();
    let mut policy = TilePolicy::new();
    let mut leases = HashMap::new();
    let acquire = TilePolicyInput::new(9, 1.0, 0)
        .with_stable_vector_paths(2_001)
        .with_consecutive_scroll_frames(2)
        .with_visible_tiles(&visible)
        .with_scrolling(true);
    apply_ledger_actions(&ledger, &mut leases, &policy.update(acquire));
    assert_eq!(ledger.active_unretired_bytes(), 4 * RASTER_TILE_BYTES);

    for frame in 1..=120 {
        let input = TilePolicyInput::new(9, 1.0, frame).with_visible_tiles(&visible);
        apply_ledger_actions(&ledger, &mut leases, &policy.update(input));
    }
    assert_eq!(ledger.active_unretired_bytes(), 0);
    assert!(leases.is_empty());

    let reacquire = TilePolicyInput::new(9, 1.0, 121)
        .with_stable_vector_paths(2_001)
        .with_consecutive_scroll_frames(2)
        .with_visible_tiles(&visible)
        .with_scrolling(true);
    apply_ledger_actions(&ledger, &mut leases, &policy.update(reacquire));
    assert_eq!(ledger.active_unretired_bytes(), 4 * RASTER_TILE_BYTES);
    let dpi_change = TilePolicyInput::new(9, 1.25, 122);
    apply_ledger_actions(&ledger, &mut leases, &policy.update(dpi_change));
    assert_eq!(ledger.active_unretired_bytes(), 0);
    assert!(leases.is_empty());
}
