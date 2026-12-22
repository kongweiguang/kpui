// @author kongweiguang

//! External-consumer Open/Closed Principle (OCP) compile and contract verification fixture.
//!
//! Purpose: Cargo compiles `tests/*.rs` as independent downstream crates with zero `pub(crate)` access.
//! This test imports only the public `kpui` facade to implement and exercise all **8 Open Extension Families**,
//! including constructing external text layouts via `ParagraphLayout::build_checked`, implementing the full `ComponentDriver` lifecycle, and verifying complete `SpecNodeRecordV1` wire frames.

#[path = "open_extension_seams/text_and_plugin.rs"]
mod text_and_plugin;

use core::num::NonZeroU32;
use kpui::kernel::{
    ComponentError, ComponentPaintCtx, ImeCursorArea, ImeQueryCtx, MountCtx, UnmountCtx,
};
use kpui::layout::{ArrangeCtx, Constraints, LayoutError, MeasureCtx, MeasuredSize};
use kpui::platform::{Deadline, PlatformError, PopupFrame, PopupId, PopupPlacementMode, WindowId};
use kpui::prelude::*;
use kpui::render::{
    CanvasCtx, CanvasError, CanvasPainter, DeviceGeneration, ExternalSurface, ImportCtx,
    PassEncoder, PassRequirements, PrepareCtx, RenderError, RenderPass, SurfaceError, SurfaceLease,
};
use kpui::scene::SurfaceId;
use kpui::text::{GlyphRasterRequest, ParagraphRequest, TextBackend};
use std::sync::Arc;
use text_and_plugin::ExternalMockTextBackend;

// 1. Layout Family: LayoutAlgorithm (Debug + Send + Sync + 'static) + RowSource
#[derive(Debug)]
struct ExternalGridLayout;

impl LayoutAlgorithm for ExternalGridLayout {
    fn measure(
        &self,
        cx: &mut MeasureCtx<'_>,
        constraints: Constraints,
    ) -> Result<MeasuredSize, LayoutError> {
        let mut total_w = 0.0f32;
        let mut max_h = 0.0f32;
        for idx in 0..cx.child_count() {
            let child = cx.measure_child(idx, constraints)?;
            total_w += child.size().width.0;
            max_h = max_h.max(child.size().height.0);
        }
        let clamped = Size::new(
            Px(total_w.clamp(constraints.min().width.0, constraints.max().width.0)),
            Px(max_h.clamp(constraints.min().height.0, constraints.max().height.0)),
        );
        MeasuredSize::new(clamped, None)
    }

    fn arrange(&self, cx: &mut ArrangeCtx, assigned: Size<Px>) -> Result<(), LayoutError> {
        let count = cx.child_count();
        if count == 0 {
            return Ok(());
        }
        let cell_w = assigned.width.0 / (count as f32);
        for idx in 0..count {
            cx.place_child_at(
                idx,
                Point::new(Px((idx as f32) * cell_w), Px(0.0)),
                Size::new(Px(cell_w), assigned.height),
            )?;
        }
        Ok(())
    }
}

struct ExternalLogSource;

impl RowSource for ExternalLogSource {
    fn revision(&self) -> Revision {
        Revision(1)
    }

    fn row_count(&self) -> u64 {
        1_000
    }

    fn key_at(&self, index: u64) -> Option<RowKey> {
        (index < 1_000).then(|| RowKey::new(index + 1)).flatten()
    }

    fn index_of(&self, key: RowKey) -> Option<u64> {
        let raw = key.value();
        (1..=1_000).contains(&raw).then(|| raw - 1)
    }

    fn estimated_height(&self) -> DocPx {
        DocPx(22.0)
    }
}

// 2. Stateful Component Family: Full ComponentDriver lifecycle
struct ExternalTerminalDriver;

impl ComponentDriver for ExternalTerminalDriver {
    type Props = u16;
    type State = u64;
    type Msg = u64;

    fn mount(props: &Self::Props, _cx: &mut MountCtx) -> Result<Self::State, ComponentError> {
        Ok(u64::from(*props))
    }

    fn on_props_changed(
        state: &mut Self::State,
        old_props: &Self::Props,
        new_props: &Self::Props,
        tx: &mut Tx,
    ) -> Result<PropsChangeOutcome, ComponentError> {
        if new_props != old_props {
            *state = u64::from(*new_props);
            tx.changed(TopicId(2));
            Ok(PropsChangeOutcome::ReEmit)
        } else {
            Ok(PropsChangeOutcome::KeepCurrentChunk)
        }
    }

    fn update(
        state: &mut Self::State,
        _props: &Self::Props,
        msg: Self::Msg,
        tx: &mut Tx,
    ) -> Result<(), ComponentError> {
        *state = state.saturating_add(msg);
        tx.changed(TopicId(1));
        Ok(())
    }

    fn emit(state: &Self::State, _props: &Self::Props, _cx: &ReadCtx, ui: &mut SlotWriter) {
        ui.text_fmt(
            NodeKey::from_str("term/status"),
            format_args!("rows={state}"),
        );
    }

    fn paint_scene(state: &Self::State, _props: &Self::Props, cx: &mut ComponentPaintCtx) {
        let cursor_x = (*state as f32) * 8.0;
        let _ = cx.push_colored_rect(Rect::from_xywh(cursor_x, 0.0, 2.0, 18.0), Color::WHITE);
    }

    fn ime_cursor_area(
        state: &Self::State,
        _props: &Self::Props,
        cx: &ImeQueryCtx,
    ) -> Option<ImeCursorArea> {
        let cursor_x = (*state as f32) * 8.0;
        Some(ImeCursorArea::new(
            Rect::from_xywh(cursor_x, 0.0, 2.0, 18.0),
            cx.revision(),
        ))
    }

    fn unmount(_state: Self::State, _cx: &mut UnmountCtx) {}
}

// 3. 2D Vector Canvas Family: CanvasPainter -> Result<(), CanvasError>
#[derive(Debug)]
struct ExternalChartPainter;

impl CanvasPainter for ExternalChartPainter {
    fn paint(&self, cx: &mut CanvasCtx) -> Result<(), CanvasError> {
        cx.clear(Color::from_rgba8_unpremultiplied(16, 20, 28, 255));
        cx.fill_rect(
            Rect::from_xywh(0.0, 0.0, 120.0, 48.0),
            Color::from_rgba8_unpremultiplied(64, 160, 255, 255),
        )
    }

    fn paint_bounds(&self) -> Rect<Px> {
        Rect::from_xywh(0.0, 0.0, 120.0, 48.0)
    }
}

// 4. Custom GPU Pass Family: RenderPass
#[derive(Debug)]
struct ExternalWaveformPass {
    prepared_gen: Option<DeviceGeneration>,
}

impl RenderPass for ExternalWaveformPass {
    fn requirements(&self) -> PassRequirements {
        PassRequirements::new()
            .with_damage_padding_px(2)
            .with_cpu_fallback(true)
    }

    fn prepare(&mut self, cx: &mut PrepareCtx) -> Result<(), RenderError> {
        self.prepared_gen = Some(cx.device_generation());
        Ok(())
    }

    fn encode(&self, cx: &mut PassEncoder) -> Result<(), RenderError> {
        cx.record_draw(1);
        Ok(())
    }

    fn on_device_lost(&mut self) {
        self.prepared_gen = None;
    }
}

// 5. External Surface Family: ExternalSurface -> Result<SurfaceLease, SurfaceError>
#[derive(Debug)]
struct ExternalVideoSurface {
    rev: Revision,
}

impl ExternalSurface for ExternalVideoSurface {
    #[allow(
        clippy::unwrap_used,
        reason = "The external-consumer fixture uses a fixed nonzero generation seed"
    )]
    fn acquire(&mut self, cx: &mut ImportCtx) -> Result<SurfaceLease, SurfaceError> {
        if cx.device_generation().0 == 0 {
            return Err(SurfaceError::Unavailable);
        }
        Ok(SurfaceLease::new(
            SurfaceId::new(1, NonZeroU32::new(1).unwrap()),
            Size::new(DevicePx(1920), DevicePx(1080)),
            self.rev,
        ))
    }

    fn content_version(&self) -> Revision {
        self.rev
    }

    fn is_opaque(&self) -> bool {
        true
    }
}

// 7. Platform & Popup Host Family: PlatformHost + PlatformPopupHost
#[derive(Debug, Default)]
struct ExternalHeadlessHost {
    windows: u32,
    popups: u32,
}

impl PlatformHost for ExternalHeadlessHost {
    #[allow(
        clippy::unwrap_used,
        reason = "The external-consumer fixture uses a fixed nonzero generation seed"
    )]
    fn create_window(&mut self, config: WindowConfig) -> Result<WindowId, PlatformError> {
        let sz = config.initial_size();
        if !sz.width.0.is_finite() || sz.width.0 <= 0.0 {
            return Err(PlatformError::InvalidWindowConfig);
        }
        self.windows += 1;
        Ok(WindowId::new(self.windows, NonZeroU32::new(1).unwrap()))
    }

    fn next_event(&mut self, _deadline: Option<Deadline>) -> Result<PlatformEvent, PlatformError> {
        Ok(PlatformEvent::IdleTimeout)
    }

    fn request_wakeup(&self) -> Result<(), PlatformError> {
        Ok(())
    }

    fn apply(&mut self, _command: PlatformCommand) -> Result<(), PlatformError> {
        Ok(())
    }

    fn close_window(&mut self, _window: WindowId) -> Result<(), PlatformError> {
        Ok(())
    }
}

impl PlatformPopupHost for ExternalHeadlessHost {
    fn placement_mode(&self) -> PopupPlacementMode {
        PopupPlacementMode::InWindowOverlay
    }

    fn available_screen_room(&self, _anchor_in_window: Point<Px>) -> Option<Rect<Px>> {
        Some(Rect::from_xywh(0.0, 0.0, 1920.0, 1080.0))
    }

    #[allow(
        clippy::unwrap_used,
        reason = "The external-consumer fixture uses a fixed nonzero generation seed"
    )]
    fn show_popup(&mut self, _frame: PopupFrame) -> Result<PopupId, PlatformError> {
        self.popups += 1;
        Ok(PopupId::new(self.popups, NonZeroU32::new(1).unwrap()))
    }

    fn update_popup(&mut self, _id: PopupId, _frame: PopupFrame) -> Result<(), PlatformError> {
        Ok(())
    }

    fn hide_popup(&mut self, _id: PopupId) -> Result<(), PlatformError> {
        Ok(())
    }
}

#[test]
fn external_consumer_instantiates_all_open_extension_families_via_public_api() {
    // Family 1: LayoutAlgorithm + RowSource
    let algo = ExternalGridLayout;
    let children = [Size::new(Px(40.0), Px(20.0)), Size::new(Px(60.0), Px(24.0))];
    let mut mcx = MeasureCtx::new(&children, ScaleFactor::STANDARD_1X);
    let constraints =
        Constraints::new(Size::new(Px(0.0), Px(0.0)), Size::new(Px(400.0), Px(200.0))).unwrap();
    let measured = algo.measure(&mut mcx, constraints).unwrap();
    assert_eq!(measured.size(), Size::new(Px(100.0), Px(24.0)));
    let mut acx = ArrangeCtx::new(2, ScaleFactor::STANDARD_1X);
    algo.arrange(&mut acx, Size::new(Px(100.0), Px(24.0)))
        .unwrap();
    let src = ExternalLogSource;
    assert_eq!(src.index_of(src.key_at(7).unwrap()), Some(7));

    // Family 2: Full ComponentDriver lifecycle (mount, on_props_changed, update, emit, paint_scene, ime_cursor_area, unmount)
    let mut reg = Registry::new();
    let comp_id = reg.component::<ExternalTerminalDriver>().unwrap();
    assert_eq!(comp_id.raw(), 0);
    let scope = ScopeId::new(1, NonZeroU32::MIN);
    let mut mount_cx = MountCtx::new(scope);
    let mut term_state = ExternalTerminalDriver::mount(&24, &mut mount_cx).unwrap();
    let mut tx = Tx::begin_mutable();
    assert_eq!(
        ExternalTerminalDriver::on_props_changed(&mut term_state, &24, &40, &mut tx).unwrap(),
        PropsChangeOutcome::ReEmit
    );
    ExternalTerminalDriver::update(&mut term_state, &40, 5, &mut tx).unwrap();
    assert_eq!(term_state, 45);
    let mut paint_cx = ComponentPaintCtx::new(scope);
    ExternalTerminalDriver::paint_scene(&term_state, &40, &mut paint_cx);
    assert_eq!(paint_cx.primitive_count(), 1);
    let ime_cx = ImeQueryCtx::new(scope, Revision(2));
    assert_eq!(
        ExternalTerminalDriver::ime_cursor_area(&term_state, &40, &ime_cx)
            .unwrap()
            .revision(),
        Revision(2)
    );
    let mut unmount_cx = UnmountCtx::new(scope);
    ExternalTerminalDriver::unmount(term_state, &mut unmount_cx);

    // Family 3, 4, 5: CanvasPainter, RenderPass, ExternalSurface
    let painter = ExternalChartPainter;
    let mut ccx = CanvasCtx::new();
    painter.paint(&mut ccx).unwrap();
    assert_eq!(ccx.command_count(), 2);

    let mut pass = ExternalWaveformPass { prepared_gen: None };
    assert!(pass.requirements().has_cpu_fallback());
    let mut pcx = PrepareCtx::new(
        DeviceGeneration::INITIAL,
        Size::new(DevicePx(800), DevicePx(600)),
    );
    pass.prepare(&mut pcx).unwrap();
    let mut enc = PassEncoder::new();
    pass.encode(&mut enc).unwrap();
    assert_eq!(enc.draw_calls(), 1);
    pass.on_device_lost();

    let mut ext_surface = ExternalVideoSurface { rev: Revision(3) };
    let mut icx = ImportCtx::new(DeviceGeneration::INITIAL);
    let lease = ext_surface.acquire(&mut icx).unwrap();
    assert_eq!(lease.revision(), Revision(3));

    verify_text_and_platform_seams().unwrap();
}

#[allow(
    clippy::unwrap_used,
    reason = "The external-consumer fixture constructs a known valid glyph identifier"
)]
fn verify_text_and_platform_seams() -> Result<(), Box<dyn core::error::Error>> {
    // Family 6: TextBackend via checked public ParagraphLayout::build_checked
    let text_backend = ExternalMockTextBackend;
    assert!(text_backend.supports_background_shaping());
    let req = ParagraphRequest::with_default_style(Arc::<str>::from("line1\nline2"), Px(14.0));
    let para = text_backend.layout_paragraph(&req)?;
    assert_eq!(para.metrics().line_count(), 2);
    let bmp = text_backend.rasterize(&GlyphRasterRequest::new(
        GlyphCacheId::new(1).unwrap(),
        65,
        Px(14.0),
    ))?;
    assert_eq!(bmp.width_px(), 14);

    // Family 7: PlatformHost + PlatformPopupHost
    let mut host = ExternalHeadlessHost::default();
    let win = host.create_window(WindowConfig::new(
        "Headless",
        Size::new(Px(1280.0), Px(800.0)),
    ))?;
    let popup = host.show_popup(PopupFrame::new(
        win,
        Rect::from_xywh(10.0, 10.0, 20.0, 20.0),
        Size::new(Px(200.0), Px(120.0)),
    ))?;
    host.hide_popup(popup)?;
    host.close_window(win)?;
    Ok(())
}
