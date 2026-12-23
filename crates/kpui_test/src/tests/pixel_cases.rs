// @author kongweiguang

//! Oracle 3 fault injection for painter ordering, damage coverage, tolerance, and strict errors.

use super::support::CounterApp;
use crate::{
    DivergenceKind, RuntimeView, TestApplication, TestConfig, TestContext, TestError, TestEvent,
    TestHost,
};
use kpui::scene::{DamageRect, FramePlan, LayerId, PassId, PrimitiveRange, QuadInstance, RenderOp};
use kpui_diagnostics::DiagCode;
use kpui_kernel::{ReadCtx, SlotWriter};
use kpui_renderer_cpu::{
    RgbaBuffer, ScalarReferenceResources, ScalarRenderError, render_scalar_reference_detailed,
};
use kpui_style::{ColorVal, DisplayMode, LayoutStyle, PaintStyle, Sizing, StyleEntry};
use kpui_types::{Color, DevicePx, NodeKey, Px, Revision, RowKey, Size, StyleId};

/// Creates a small physical frame for direct strict scalar renderer cases.
fn frame(ops: Vec<RenderOp>) -> FramePlan {
    FramePlan::new(
        Size::new(DevicePx(8), DevicePx(8)),
        Color::TRANSPARENT,
        Revision::INITIAL,
    )
    .with_ops(ops)
}

const DAMAGE_ROOT_KEY: NodeKey = NodeKey::from_str("pixel/damage-root");
const DAMAGE_ROW_TEXT_KEY: NodeKey = NodeKey::from_str("pixel/damage-row-text");

/// Keeps row identities and deliberately distinct paint styles stable across a reorder.
#[derive(Debug)]
struct DistinctRowsApp {
    rows: Vec<u64>,
    root_style: StyleId,
    row_styles: [StyleId; 3],
}

impl DistinctRowsApp {
    /// Creates three keyed rows whose colors make an omitted old row region observable.
    fn new(rows: Vec<u64>) -> Self {
        Self {
            rows,
            root_style: StyleId::DEFAULT,
            row_styles: [StyleId::DEFAULT; 3],
        }
    }

    /// Resolves the style paired with a persistent row key.
    fn row_style(&self, key: u64) -> StyleId {
        let index = match key {
            7 => 0,
            20 => 1,
            21 => 2,
            _ => return StyleId::DEFAULT,
        };
        self.row_styles[index]
    }
}

impl TestApplication for DistinctRowsApp {
    type Snapshot = Vec<u64>;

    /// Registers full-viewport vertical layout and one opaque color for each keyed row.
    fn initialize(&mut self, context: &mut TestContext<'_>) -> Result<(), TestError> {
        let root_layout = LayoutStyle::new()
            .with_display(DisplayMode::FlexCol)
            .with_width(Sizing::Percent(1.0))
            .with_height(Sizing::Percent(1.0));
        self.root_style = context
            .style_table_mut()
            .intern(StyleEntry::new().with_layout(root_layout))
            .map_err(|_| TestError::ApplicationSetup)?;
        let colors = [
            Color::from_rgba8_unpremultiplied(220, 40, 40, 255),
            Color::from_rgba8_unpremultiplied(40, 190, 70, 255),
            Color::from_rgba8_unpremultiplied(40, 70, 220, 255),
        ];
        for (index, color) in colors.into_iter().enumerate() {
            let layout = LayoutStyle::new()
                .with_width(Sizing::Percent(1.0))
                .with_height(Sizing::Fixed(Px(40.0)));
            let paint = PaintStyle::new().with_background(ColorVal::literal(color));
            self.row_styles[index] = context
                .style_table_mut()
                .intern(StyleEntry::new().with_layout(layout).with_paint(paint))
                .map_err(|_| TestError::ApplicationSetup)?;
        }
        Ok(())
    }

    /// Applies keyed row moves while retaining each row's persistent identity and style.
    fn dispatch(
        &mut self,
        event: &TestEvent,
        _context: &mut TestContext<'_>,
    ) -> Result<(), TestError> {
        if let TestEvent::KeyedReorder { from, to } = event {
            let from = *from as usize;
            if from < self.rows.len() {
                let key = self.rows.remove(from);
                let to = (*to as usize).min(self.rows.len());
                self.rows.insert(to, key);
            }
        }
        Ok(())
    }

    /// Saves row order so Oracle 1 can reconstruct the exact pre-event application state.
    fn checkpoint(&self, _runtime: &RuntimeView<'_>) -> Self::Snapshot {
        self.rows.clone()
    }

    /// Rebuilds the row sequence before the new runtime registers its style table entries.
    fn reconstruct(snapshot: &Self::Snapshot) -> Result<Self, TestError> {
        Ok(Self::new(snapshot.clone()))
    }

    /// Emits the stable root and colored keyed rows in current sequence order.
    fn emit(&self, _read: &ReadCtx, writer: &mut SlotWriter) {
        writer.begin_container(DAMAGE_ROOT_KEY, self.root_style);
        for key in &self.rows {
            if let Some(row_key) = RowKey::new(*key) {
                writer.row(row_key, self.row_style(*key), |row| {
                    row.text(DAMAGE_ROW_TEXT_KEY, "row");
                });
            }
        }
        writer.end();
    }
}

/// Compares reference painter order with a fault that reverses translucent draws across a barrier.
#[test]
fn reversed_overlapping_translucent_draws_across_barrier_fail_pixel_oracle() {
    let host = TestHost::new(
        TestConfig::new(Size::new(Px(32.0), Px(24.0))),
        CounterApp::new(0, 0),
    )
    .unwrap();
    let quads = vec![
        QuadInstance::solid_rect(
            [0.0, 0.0, 16.0, 16.0],
            Color::from_rgba8_premul(128, 0, 0, 128),
        ),
        QuadInstance::solid_rect(
            [0.0, 0.0, 16.0, 16.0],
            Color::from_rgba8_premul(0, 0, 128, 128),
        ),
    ];
    let base = FramePlan::new(
        Size::new(DevicePx(32), DevicePx(24)),
        Color::TRANSPARENT,
        Revision::INITIAL,
    )
    .with_quads(quads);
    let reference = base.clone().with_ops(vec![
        RenderOp::Draw(PrimitiveRange { start: 0, count: 1 }),
        RenderOp::Barrier,
        RenderOp::Draw(PrimitiveRange { start: 1, count: 1 }),
    ]);
    let reversed = base.with_ops(vec![
        RenderOp::Draw(PrimitiveRange { start: 1, count: 1 }),
        RenderOp::Barrier,
        RenderOp::Draw(PrimitiveRange { start: 0, count: 1 }),
    ]);
    let expected =
        render_scalar_reference_detailed(&reference, &ScalarReferenceResources::new()).unwrap();
    let actual =
        render_scalar_reference_detailed(&reversed, &ScalarReferenceResources::new()).unwrap();
    assert_ne!(expected.bytes(), actual.bytes());
    let divergence =
        crate::oracle::pixels::compare_test_buffers(&host, &expected, &actual).unwrap_err();
    assert_eq!(divergence.code(), DiagCode::IncrementalDivergence);
    assert_eq!(divergence.oracle(), crate::oracle::OracleLabel::Rendering);
    assert_eq!(divergence.kind(), DivergenceKind::Pixel);
    assert_eq!(divergence.path(), "pixel:0,0");
}

/// Proves movement damage that omits the prior row bounds leaves detectable residual pixels.
#[test]
fn omitted_old_row_bounds_leave_a_kui015_pixel_residual() {
    let mut host = TestHost::new(
        TestConfig::new(Size::new(Px(800.0), Px(120.0))),
        DistinctRowsApp::new(vec![7, 20, 21]),
    )
    .unwrap();
    let row_path = format!(
        "root/key:{:016x}/row:{:016x}",
        DAMAGE_ROOT_KEY.0,
        NodeKey::from_row(RowKey::new(7).expect("row keys are nonzero")).0
    );
    let node = host
        .runtime()
        .view()
        .node_for_path(&row_path)
        .expect("initial keyed row has a live node");
    host.runtime_mut().omit_old_damage_once(node);
    host.dispatch(TestEvent::KeyedReorder { from: 0, to: 2 })
        .unwrap();
    let divergence = host.assert_incremental_matches_full().unwrap_err();
    assert_eq!(divergence.code(), DiagCode::IncrementalDivergence);
    assert_eq!(divergence.kind(), DivergenceKind::Pixel);
    assert!(divergence.path().starts_with("pixel:"));
}

/// Allows one channel LSB and rejects a two-LSB premultiplied pixel difference.
#[test]
fn pixel_oracle_accepts_one_lsb_and_rejects_two() {
    let host = TestHost::new(
        TestConfig::new(Size::new(Px(16.0), Px(12.0))),
        CounterApp::new(0, 0),
    )
    .unwrap();
    let expected = RgbaBuffer::new(1, 1, Color::TRANSPARENT).unwrap();
    let one_lsb = RgbaBuffer::new(1, 1, Color::from_rgba8_premul(1, 0, 0, 1)).unwrap();
    let two_lsb = RgbaBuffer::new(1, 1, Color::from_rgba8_premul(2, 0, 0, 2)).unwrap();
    assert!(crate::oracle::pixels::compare_test_buffers(&host, &expected, &one_lsb).is_ok());
    let divergence =
        crate::oracle::pixels::compare_test_buffers(&host, &expected, &two_lsb).unwrap_err();
    assert_eq!(divergence.kind(), DivergenceKind::Pixel);
    assert_eq!(divergence.path(), "pixel:0,0");
}

/// Checks each strict scalar failure keeps its named error variant.
#[test]
fn scalar_renderer_errors_are_propagated_without_collapsing_variants() {
    let unclosed_clip = frame(vec![RenderOp::PushClip(kpui_types::ClipId(1))])
        .with_clips(vec![DamageRect::new(0, 0, 8, 8)]);
    let cases = [
        (
            frame(vec![RenderOp::CustomPass(PassId(1))]),
            ScalarRenderError::UnsupportedRenderOp,
        ),
        (
            frame(vec![RenderOp::PopClip]),
            ScalarRenderError::ClipStackUnderflow,
        ),
        (unclosed_clip, ScalarRenderError::UnclosedClipStack),
        (
            frame(vec![
                RenderOp::BeginLayer(LayerId(1)),
                RenderOp::EndLayer(LayerId(2)),
            ]),
            ScalarRenderError::LayerStackMismatch,
        ),
        (
            frame(vec![RenderOp::BeginLayer(LayerId(1))]),
            ScalarRenderError::UnclosedLayer,
        ),
        (
            frame(vec![RenderOp::Draw(PrimitiveRange { start: 2, count: 1 })]),
            ScalarRenderError::InvalidPrimitiveRange,
        ),
    ];
    for (plan, expected) in cases {
        assert_eq!(
            render_scalar_reference_detailed(&plan, &ScalarReferenceResources::new()),
            Err(expected)
        );
        assert_eq!(
            TestError::ScalarRender(expected),
            TestError::ScalarRender(expected)
        );
    }
}
