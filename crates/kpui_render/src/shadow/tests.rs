// @author kongweiguang

use super::*;
use kpui_types::Px;

/// Builds one checked physical rounded rectangle.
fn geometry(width: u32, height: u32, radius: f32) -> ShadowGeometry {
    ShadowGeometry::new(width, height, Px(radius)).unwrap()
}

/// Builds one deterministic grayscale shadow specification.
fn spec(sigma: f32, offset_x: f32, offset_y: f32) -> ShadowSpec {
    ShadowSpec::new(sigma, [offset_x, offset_y], 0.0, [0.0; 4], 1.0)
}

/// Locks a centered nine-slice mask golden and verifies both-axis symmetry.
#[test]
fn nine_slice_mask_matches_golden_and_is_symmetric() {
    let cache = ShadowMaskCache::new();
    let lease = match cache
        .lookup(geometry(80, 60, 4.0), spec(2.0, 0.0, 0.0))
        .unwrap()
    {
        ShadowCacheLookup::Cached(lease) => lease,
        ShadowCacheLookup::Tiled(_) => panic!("small valid geometry should be cached"),
    };
    let mask = lease.mask();
    assert_eq!(
        mask.pixels().len(),
        mask.width() as usize * mask.height() as usize
    );
    for y in 0..mask.height() as usize {
        for x in 0..mask.width() as usize {
            let opposite_x = mask.width() as usize - 1 - x;
            let opposite_y = mask.height() as usize - 1 - y;
            assert_eq!(
                mask.pixels()[y * mask.width() as usize + x],
                mask.pixels()[y * mask.width() as usize + opposite_x]
            );
            assert_eq!(
                mask.pixels()[y * mask.width() as usize + x],
                mask.pixels()[opposite_y * mask.width() as usize + x]
            );
        }
    }
    assert_eq!(mask.slice_widths(), [18, 1, 18]);
    assert_eq!(mask.slice_heights(), [18, 1, 18]);
    let golden = mask
        .pixels()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3)
        });
    assert_eq!(golden, 0xAA82_8834_6425_AE3E);
}

/// Distinguishes valid translation-invariant nine-slice geometry from overlapping corners.
#[test]
fn nine_slice_validity_rejects_overlapping_corner_support() {
    let shadow = spec(2.0, 0.0, 0.0);
    assert!(is_nine_slice_valid(geometry(80, 60, 4.0), shadow).unwrap());
    assert!(!is_nine_slice_valid(geometry(20, 20, 4.0), shadow).unwrap());
    assert!(matches!(
        ShadowMaskCache::new()
            .lookup(geometry(20, 20, 4.0), shadow)
            .unwrap(),
        ShadowCacheLookup::Tiled(_)
    ));
}

/// Evicts the least recently used unpinned entry before admitting another mask.
#[test]
fn lru_evicts_unpinned_entries_under_a_small_budget() {
    let cache = ShadowMaskCache::with_budget(50).unwrap();
    let first = cache
        .lookup(geometry(60, 60, 0.0), spec(0.0, 0.0, 0.0))
        .unwrap();
    assert!(matches!(&first, ShadowCacheLookup::Cached(_)));
    drop(first);
    let second = cache
        .lookup(geometry(60, 60, 0.0), spec(0.0, 1.0, 0.0))
        .unwrap();
    assert!(matches!(&second, ShadowCacheLookup::Cached(_)));
    assert_eq!(cache.eviction_count(), 1);
    assert_eq!(cache.entry_count(), 1);
    assert!(cache.accounting().cpu_resident_bytes() <= 50);
}

/// Keeps all six byte buckets separate and the CPU resident masks below the hard cap.
#[test]
fn accounting_stays_bounded_and_reports_external_gpu_and_mirror_bytes() {
    let cache = ShadowMaskCache::new();
    for step in 1..=40 {
        let lookup = cache
            .lookup(
                geometry(1200, 900, (step % 8) as f32),
                spec((step % 12) as f32 + 1.0, (step % 3) as f32, 0.0),
            )
            .unwrap();
        drop(lookup);
        assert!(cache.accounting().cpu_resident_bytes() <= MAX_SHADOW_MASK_BYTES);
    }
    cache.set_external_bytes(8192, 2048);
    let accounting = cache.accounting();
    assert!(accounting.resident_mask_bytes() + accounting.in_flight_pinned_bytes() <= 262_144);
    assert_eq!(accounting.gpu_r8_bytes(), 8192);
    assert_eq!(accounting.mirror_bytes(), 2048);
    assert_eq!(accounting.scratch_bytes(), 0);
}

/// Refuses admission when every fitting entry is pinned and returns bounded tiled work.
#[test]
fn all_pinned_entries_fall_back_without_exceeding_the_budget() {
    let cache = ShadowMaskCache::with_budget(50).unwrap();
    let first = match cache
        .lookup(geometry(60, 60, 0.0), spec(0.0, 0.0, 0.0))
        .unwrap()
    {
        ShadowCacheLookup::Cached(lease) => lease,
        ShadowCacheLookup::Tiled(_) => panic!("first small mask should fit"),
    };
    let fallback = cache
        .lookup(geometry(60, 60, 0.0), spec(0.0, 1.0, 0.0))
        .unwrap();
    let plan = match fallback {
        ShadowCacheLookup::Tiled(plan) => plan,
        ShadowCacheLookup::Cached(_) => panic!("pinned pressure must not over-admit"),
    };
    let tile = cache.render_tile(plan, 0, 0, 8, 8).unwrap();
    assert_eq!(tile.len(), 64);
    assert!(cache.accounting().cpu_resident_bytes() <= 50);
    assert_eq!(cache.accounting().scratch_bytes(), 0);
    drop(first);
}

/// Rejects a cache configuration above the frozen CPU residency limit.
#[test]
fn cache_budget_cannot_exceed_256_kib() {
    assert_eq!(
        ShadowMaskCache::with_budget(MAX_SHADOW_MASK_BYTES + 1).err(),
        Some(ShadowError::InvalidBudget)
    );
}
