// @author kongweiguang

//! Three-tier retained scrolling decisions and the 120 ms hover repaint freeze.

use kpui_layout::ScrollStrategy;
use kpui_types::DocPx;

/// Hover styles remain visually stable for this interval after the most recent scroll.
pub const HOVER_FREEZE_MS: u64 = 120;

/// Immutable facts used to select the least expensive correct scrolling path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollPlanInput {
    scroll_offset: DocPx,
    all_content_resident: bool,
    newly_exposed_rows: bool,
    stable_vector_paths: u32,
    external_surface_present: bool,
    consecutive_scroll_frames: u8,
    raster_budget_available: bool,
}

impl ScrollPlanInput {
    /// Creates a planning input at the new logical document offset.
    pub const fn new(scroll_offset: DocPx) -> Self {
        Self {
            scroll_offset,
            all_content_resident: false,
            newly_exposed_rows: false,
            stable_vector_paths: 0,
            external_surface_present: false,
            consecutive_scroll_frames: 0,
            raster_budget_available: false,
        }
    }

    /// Declares that every command in the container is already resident.
    pub const fn with_all_content_resident(mut self, value: bool) -> Self {
        self.all_content_resident = value;
        self
    }

    /// Declares whether the new offset exposed rows that need realization.
    pub const fn with_newly_exposed_rows(mut self, value: bool) -> Self {
        self.newly_exposed_rows = value;
        self
    }

    /// Supplies the stable expensive vector primitive count for tile escalation.
    pub const fn with_stable_vector_paths(mut self, count: u32) -> Self {
        self.stable_vector_paths = count;
        self
    }

    /// Declares an external surface that cannot be captured in a raster tile.
    pub const fn with_external_surface(mut self, value: bool) -> Self {
        self.external_surface_present = value;
        self
    }

    /// Supplies the number of adjacent frames that have continued scrolling.
    pub const fn with_consecutive_scroll_frames(mut self, count: u8) -> Self {
        self.consecutive_scroll_frames = count;
        self
    }

    /// Declares that the caller can acquire a raster tile within its current budget.
    pub const fn with_raster_budget_available(mut self, value: bool) -> Self {
        self.raster_budget_available = value;
        self
    }
}

/// Hover freeze timer and last committed scroll position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HoverFreezeState {
    last_scroll_bits: Option<u64>,
    frozen_until_ms: u64,
}

impl HoverFreezeState {
    /// Updates the timer only when the scroll position actually changes.
    pub fn observe_scroll(&mut self, offset: DocPx, now_ms: u64) -> bool {
        let bits = offset.0.to_bits();
        if self
            .last_scroll_bits
            .is_some_and(|previous| previous != bits)
        {
            self.frozen_until_ms = now_ms.saturating_add(HOVER_FREEZE_MS);
        }
        self.last_scroll_bits = Some(bits);
        self.is_frozen(now_ms)
    }

    /// Reports whether hover visual invalidation is currently suppressed.
    pub const fn is_frozen(&self, now_ms: u64) -> bool {
        now_ms < self.frozen_until_ms
    }

    /// Returns the deadline at which hover repaint becomes eligible again.
    pub const fn frozen_until_ms(&self) -> u64 {
        self.frozen_until_ms
    }
}

/// A strategy plus the exact input offset required by spatial hit testing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollPlanDecision {
    strategy: ScrollStrategy,
    hit_test_scroll_offset: DocPx,
    suppress_hover_repaint: bool,
    realize_new_rows: bool,
    acquire_raster_tile: bool,
}

impl ScrollPlanDecision {
    /// Returns the selected retained scrolling strategy.
    pub const fn strategy(self) -> ScrollStrategy {
        self.strategy
    }

    /// Returns the current offset used by click hit testing.
    pub const fn hit_test_scroll_offset(self) -> DocPx {
        self.hit_test_scroll_offset
    }

    /// Reports whether hover visual repaint should be skipped for this frame.
    pub const fn suppress_hover_repaint(self) -> bool {
        self.suppress_hover_repaint
    }

    /// Reports whether newly exposed rows need realization.
    pub const fn realize_new_rows(self) -> bool {
        self.realize_new_rows
    }

    /// Reports whether this decision starts raster tile acquisition.
    pub const fn acquire_raster_tile(self) -> bool {
        self.acquire_raster_tile
    }
}

/// Stateful planner retaining hover timing between scroll frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScrollPlanner {
    hover_freeze: HoverFreezeState,
}

impl ScrollPlanner {
    /// Chooses raster tiles only for stable expensive content, otherwise replay or transform.
    pub fn plan(&mut self, input: ScrollPlanInput, now_ms: u64) -> ScrollPlanDecision {
        let suppress_hover_repaint = self
            .hover_freeze
            .observe_scroll(input.scroll_offset, now_ms);
        let raster = input.stable_vector_paths > 2_000
            && input.consecutive_scroll_frames >= 2
            && !input.external_surface_present
            && input.raster_budget_available;
        let transform = input.all_content_resident && !input.newly_exposed_rows;
        let strategy = if raster {
            ScrollStrategy::RasterTiles
        } else if transform {
            ScrollStrategy::TransformOnly
        } else {
            ScrollStrategy::RetainedCommandReplay
        };
        ScrollPlanDecision {
            strategy,
            hit_test_scroll_offset: input.scroll_offset,
            suppress_hover_repaint,
            realize_new_rows: input.newly_exposed_rows,
            acquire_raster_tile: raster,
        }
    }

    /// Returns a snapshot of the planner's hover timer.
    pub const fn hover_freeze(&self) -> HoverFreezeState {
        self.hover_freeze
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Covers the three strategy tiers and guards tile eligibility boundaries.
    #[test]
    fn selects_transform_replay_and_raster_tiers() {
        let mut planner = ScrollPlanner::default();
        let transform = planner.plan(
            ScrollPlanInput::new(DocPx(0.0)).with_all_content_resident(true),
            0,
        );
        assert_eq!(transform.strategy(), ScrollStrategy::TransformOnly);
        let replay = planner.plan(
            ScrollPlanInput::new(DocPx(8.0)).with_newly_exposed_rows(true),
            1,
        );
        assert_eq!(replay.strategy(), ScrollStrategy::RetainedCommandReplay);
        let raster = planner.plan(
            ScrollPlanInput::new(DocPx(16.0))
                .with_stable_vector_paths(2_001)
                .with_consecutive_scroll_frames(2)
                .with_raster_budget_available(true),
            2,
        );
        assert_eq!(raster.strategy(), ScrollStrategy::RasterTiles);
        assert!(
            !planner
                .plan(
                    ScrollPlanInput::new(DocPx(24.0))
                        .with_stable_vector_paths(2_100)
                        .with_consecutive_scroll_frames(2)
                        .with_external_surface(true)
                        .with_raster_budget_available(true),
                    3,
                )
                .acquire_raster_tile()
        );
    }

    /// Keeps click hit testing current while hover repaint stays frozen for exactly 120 ms.
    #[test]
    fn hover_freeze_does_not_freeze_hit_testing() {
        let mut planner = ScrollPlanner::default();
        let _ = planner.plan(ScrollPlanInput::new(DocPx(100.0)), 10);
        let moved = planner.plan(ScrollPlanInput::new(DocPx(28_000_000.125)), 11);
        assert!(moved.suppress_hover_repaint());
        assert_eq!(moved.hit_test_scroll_offset(), DocPx(28_000_000.125));
        let rapid = planner.plan(ScrollPlanInput::new(DocPx(28_000_016.25)), 80);
        assert!(rapid.suppress_hover_repaint());
        assert_eq!(rapid.hit_test_scroll_offset(), DocPx(28_000_016.25));
        assert!(planner.hover_freeze().is_frozen(199));
        assert!(!planner.hover_freeze().is_frozen(200));
    }
}
