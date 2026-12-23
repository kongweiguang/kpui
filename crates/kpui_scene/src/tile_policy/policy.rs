// @author kongweiguang

//! Stateful resource accounting and least-recently-used tile reclamation.

use super::*;
use std::collections::HashSet;

impl TilePolicy {
    /// Creates an empty tile policy.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            active: Vec::new(),
            active_bytes: 0,
            scale_bits: None,
            next_use_order: 0,
        }
    }

    /// Updates one container and returns ordered resource lifecycle actions.
    pub fn update(&mut self, input: TilePolicyInput<'_>) -> Vec<TileAction> {
        let mut actions = Vec::new();
        self.apply_scale(input.scale_bits, &mut actions);
        if input.external_surface {
            self.evict_container(input.container_id, &mut actions);
        }

        let visible = self.valid_visible_tiles(input);
        if input.scrolling {
            for key in &visible {
                self.touch(*key, input.frame_index);
            }
        }
        self.reclaim_idle(input.frame_index, &mut actions);

        let can_promote = input.scale_factor().is_finite()
            && input.scale_factor() > 0.0
            && input.stable_vector_paths > TILE_PROMOTE_MIN_VECTOR_PATHS
            && !input.external_surface
            && input.consecutive_scroll_frames >= TILE_PROMOTE_MIN_SCROLL_FRAMES;
        let mut acquired = HashSet::new();
        if can_promote {
            for key in &visible {
                if self.contains(*key) {
                    continue;
                }
                self.make_room(&mut actions);
                let use_order = self.take_use_order();
                self.active.push(ActiveTile {
                    key: *key,
                    last_used_frame: input.frame_index,
                    use_order,
                });
                self.active_bytes += RASTER_TILE_BYTES;
                acquired.insert(*key);
                actions.push(TileAction::Acquire {
                    key: *key,
                    bytes: RASTER_TILE_BYTES,
                });
            }
        }
        for key in visible {
            if self.contains(key) && !acquired.contains(&key) {
                actions.push(TileAction::Retain { key });
            }
        }
        actions
    }

    /// Returns the bytes currently held by active raster tiles.
    #[must_use]
    pub const fn active_bytes(&self) -> u64 {
        self.active_bytes
    }

    /// Returns the number of active raster tiles.
    #[must_use]
    pub fn active_tile_count(&self) -> usize {
        self.active.len()
    }

    /// Evicts every active tile and returns one release action per tile.
    pub fn evict_all(&mut self) -> Vec<TileAction> {
        let mut actions = Vec::with_capacity(self.active.len());
        self.evict_matching(|_| true, &mut actions);
        actions
    }

    /// Applies global scale invalidation before any tile with the new scale can be acquired.
    fn apply_scale(&mut self, scale_bits: u32, actions: &mut Vec<TileAction>) {
        if self.scale_bits.is_some_and(|current| current != scale_bits) {
            self.evict_matching(|_| true, actions);
        }
        self.scale_bits = Some(scale_bits);
    }

    /// Keeps only distinct visible keys belonging to the current container and scale.
    fn valid_visible_tiles(&self, input: TilePolicyInput<'_>) -> Vec<TileKey> {
        let mut seen = HashSet::new();
        input
            .visible_tiles
            .iter()
            .copied()
            .filter(|key| {
                key.container_id == input.container_id
                    && key.scale_bits == input.scale_bits
                    && seen.insert(*key)
            })
            .collect()
    }

    /// Reclaims every tile whose last active use is at least 120 frames old.
    fn reclaim_idle(&mut self, frame_index: u64, actions: &mut Vec<TileAction>) {
        self.evict_matching(
            |tile| {
                frame_index.saturating_sub(tile.last_used_frame)
                    >= u64::from(TILE_IDLE_RECLAIM_FRAMES)
            },
            actions,
        );
    }

    /// Evicts least-recently-used entries until one additional tile fits the hard budget.
    fn make_room(&mut self, actions: &mut Vec<TileAction>) {
        while self.active_bytes + RASTER_TILE_BYTES > MAX_RASTER_TILE_BUDGET_BYTES {
            let Some(index) = self
                .active
                .iter()
                .enumerate()
                .min_by_key(|(_, tile)| (tile.last_used_frame, tile.use_order))
                .map(|(index, _)| index)
            else {
                return;
            };
            self.evict_at(index, actions);
        }
    }

    /// Evicts every active tile owned by one container.
    fn evict_container(&mut self, container_id: u64, actions: &mut Vec<TileAction>) {
        self.evict_matching(|tile| tile.key.container_id == container_id, actions);
    }

    /// Removes matching entries without changing the order of the survivors.
    fn evict_matching(
        &mut self,
        mut predicate: impl FnMut(&ActiveTile) -> bool,
        actions: &mut Vec<TileAction>,
    ) {
        let mut index = 0;
        while index < self.active.len() {
            if predicate(&self.active[index]) {
                self.evict_at(index, actions);
            } else {
                index += 1;
            }
        }
    }

    /// Releases one active tile and updates the authoritative byte count.
    fn evict_at(&mut self, index: usize, actions: &mut Vec<TileAction>) {
        let tile = self.active.remove(index);
        self.active_bytes -= RASTER_TILE_BYTES;
        actions.push(TileAction::Evict {
            key: tile.key,
            bytes: RASTER_TILE_BYTES,
        });
    }

    /// Updates recency only while the owning container is actively scrolling.
    fn touch(&mut self, key: TileKey, frame_index: u64) {
        let use_order = self.take_use_order();
        let Some(tile) = self.active.iter_mut().find(|tile| tile.key == key) else {
            return;
        };
        tile.last_used_frame = frame_index;
        tile.use_order = use_order;
    }

    /// Returns a monotonic tie-breaker for touches that share the same frame index.
    fn take_use_order(&mut self) -> u64 {
        let order = self.next_use_order;
        self.next_use_order = self.next_use_order.saturating_add(1);
        order
    }

    /// Reports whether one exact tile key is currently active.
    fn contains(&self, key: TileKey) -> bool {
        self.active.iter().any(|tile| tile.key == key)
    }
}
