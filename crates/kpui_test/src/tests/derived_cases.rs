// @author kongweiguang

//! Oracle 2 fault injection for geometry, hit indexing, paint invalidation, and IME state.

use super::support::CounterApp;
use crate::{DivergenceKind, TestApplication, TestConfig, TestContext, TestEvent, TestHost};
use kpui_diagnostics::DiagCode;
use kpui_kernel::{ReadCtx, SlotWriter};
use kpui_style::{LayoutStyle, Sizing, StyleEntry};
use kpui_types::{NodeKey, Px, SignalId, Size, StyleId};
use std::num::NonZeroU32;

const ROOT_KEY: NodeKey = NodeKey::from_str("derived/empty-root");
const FILL_ROOT_KEY: NodeKey = NodeKey::from_str("test/root");

#[derive(Debug)]
struct ViewportFillApp {
    root_style: StyleId,
}

impl TestApplication for ViewportFillApp {
    type Snapshot = ();

    /// Registers viewport-relative root sizing in the shared projection style table.
    fn initialize(&mut self, context: &mut TestContext<'_>) -> Result<(), crate::TestError> {
        let layout = LayoutStyle::new()
            .with_width(Sizing::Percent(1.0))
            .with_height(Sizing::Percent(1.0));
        self.root_style = context
            .style_table_mut()
            .intern(StyleEntry::new().with_layout(layout))
            .map_err(|_| crate::TestError::ApplicationSetup)?;
        Ok(())
    }

    /// Ignores events because this fixture only observes viewport-driven root reflow.
    fn dispatch(
        &mut self,
        _event: &TestEvent,
        _context: &mut TestContext<'_>,
    ) -> Result<(), crate::TestError> {
        Ok(())
    }

    /// Has no application state beyond the style registered during initialization.
    fn checkpoint(&self, _runtime: &crate::RuntimeView<'_>) -> Self::Snapshot {}

    /// Re-registers the root style when Oracle 1 builds an independent runtime.
    fn reconstruct(_snapshot: &Self::Snapshot) -> Result<Self, crate::TestError> {
        Ok(Self {
            root_style: StyleId::DEFAULT,
        })
    }

    /// Emits the root node with its viewport-filling style.
    fn emit(&self, _read: &ReadCtx, writer: &mut SlotWriter) {
        writer.begin_container(FILL_ROOT_KEY, self.root_style);
        writer.end();
    }
}

#[derive(Debug)]
struct EmptyApp;

impl TestApplication for EmptyApp {
    type Snapshot = ();

    /// Ignores events because this fixture isolates scale-driven root geometry.
    fn dispatch(
        &mut self,
        _event: &TestEvent,
        _context: &mut TestContext<'_>,
    ) -> Result<(), crate::TestError> {
        Ok(())
    }

    /// Rebuilds the empty deterministic fixture.
    fn checkpoint(&self, _runtime: &crate::RuntimeView<'_>) -> Self::Snapshot {}

    /// Creates a new empty fixture from its unit checkpoint.
    fn reconstruct(_snapshot: &Self::Snapshot) -> Result<Self, crate::TestError> {
        Ok(Self)
    }

    /// Emits one stable container whose snapped bounds depend on display density.
    fn emit(&self, _read: &ReadCtx, writer: &mut SlotWriter) {
        writer.begin_container(ROOT_KEY, StyleId::DEFAULT);
        writer.end();
    }
}

/// Proves a skipped viewport reflow reports the first canonical root layout node.
#[test]
fn stale_layout_after_viewport_change_reports_exact_root_path() {
    let mut host = TestHost::new(
        TestConfig::new(Size::new(Px(160.0), Px(120.0))),
        ViewportFillApp {
            root_style: StyleId::DEFAULT,
        },
    )
    .unwrap();
    host.runtime_mut().skip_next_projection();
    host.dispatch(TestEvent::ViewportChanged(Size::new(Px(104.0), Px(78.0))))
        .unwrap();
    let divergence = host.assert_incremental_matches_full().unwrap_err();
    assert_eq!(divergence.code(), DiagCode::IncrementalDivergence);
    assert_eq!(
        divergence.oracle(),
        crate::oracle::OracleLabel::DerivedState
    );
    assert_eq!(divergence.kind(), DivergenceKind::Layout);
    assert_eq!(
        divergence.path(),
        format!("root/key:{:016x}", NodeKey::from_str("test/root").0)
    );
}

/// Proves a DPI transition invalidates exact shared-edge physical bounds.
#[test]
fn stale_snapped_bounds_after_dpi_change_report_exact_root_path() {
    let mut host =
        TestHost::new(TestConfig::new(Size::new(Px(160.0), Px(120.0))), EmptyApp).unwrap();
    host.runtime_mut().skip_next_projection();
    host.dispatch(TestEvent::ScaleFactorChanged(1.5)).unwrap();
    let divergence = host.assert_incremental_matches_full().unwrap_err();
    assert_eq!(divergence.code(), DiagCode::IncrementalDivergence);
    assert_eq!(divergence.kind(), DivergenceKind::SnappedBounds);
    assert_eq!(divergence.path(), format!("root/key:{:016x}", ROOT_KEY.0));
}

/// Proves a missing signal-driven repaint is visible in the cold painter plan.
#[test]
fn dropped_signal_repaint_reports_frame_plan_divergence() {
    let mut host = TestHost::new(
        TestConfig::new(Size::new(Px(160.0), Px(120.0))),
        CounterApp::new(0, 0),
    )
    .unwrap();
    let signal = SignalId::new(0, NonZeroU32::MIN);
    host.runtime_mut().skip_next_projection();
    host.dispatch(TestEvent::SignalTick {
        signal,
        value: 0.75,
    })
    .unwrap();
    let divergence = host.assert_incremental_matches_full().unwrap_err();
    assert_eq!(divergence.code(), DiagCode::IncrementalDivergence);
    assert_eq!(divergence.kind(), DivergenceKind::FramePlan);
    assert_eq!(divergence.path(), "frame_plan");
}

/// Proves a skipped IME update reports its focused canonical node and stale target details.
#[test]
fn stale_ime_session_reports_exact_focused_path() {
    let mut host = TestHost::new(
        TestConfig::new(Size::new(Px(160.0), Px(120.0))),
        CounterApp::new(0, 0),
    )
    .unwrap();
    let path = format!(
        "root/key:{:016x}/key:{:016x}",
        NodeKey::from_str("test/root").0,
        NodeKey(7).0
    );
    host.dispatch(TestEvent::FocusChanged(Some(path.clone())))
        .unwrap();
    host.runtime_mut().skip_next_projection();
    host.dispatch(TestEvent::ImeSessionChanged {
        session_id: Some(91),
        caret_offset: Some(kpui_types::Point::new(Px(2.0), Px(1.0))),
    })
    .unwrap();
    let divergence = host.assert_incremental_matches_full().unwrap_err();
    assert_eq!(divergence.code(), DiagCode::IncrementalDivergence);
    assert_eq!(divergence.kind(), DivergenceKind::ImeTarget);
    assert_eq!(divergence.path(), path);
}

/// Proves a stale hit-index entry is detected at the exact node returned by the cold grid.
#[test]
fn stale_hit_test_region_reports_exact_canonical_node() {
    let mut host = TestHost::new(
        TestConfig::new(Size::new(Px(800.0), Px(120.0))),
        CounterApp::new(0, 0),
    )
    .unwrap();
    let snapshot = host
        .derived_snapshot()
        .expect("initial derived frame exists");
    let samples = crate::oracle::derived::hit_test_samples(
        host.config().viewport(),
        host.config().scale_factor(),
        snapshot.snapped_bounds(),
        snapshot.snapped_bounds(),
    );
    let sample = samples
        .into_iter()
        .find_map(|point| {
            let node = snapshot.hit_test(point)?;
            let path = host.runtime().path_for_node(node)?;
            path.contains("/row:").then(|| (point, path.to_owned()))
        })
        .expect("node-aware samples include a keyed interactive row");
    assert!(sample.1.contains("/row:"));
    host.runtime_mut().inject_stale_hit_test(sample.0, None);
    let divergence = host.assert_incremental_matches_full().unwrap_err();
    assert_eq!(divergence.code(), DiagCode::IncrementalDivergence);
    assert_eq!(divergence.kind(), DivergenceKind::HitTest);
    assert_eq!(divergence.path(), sample.1);
}
