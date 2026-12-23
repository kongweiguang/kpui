// @author kongweiguang

//! Independent layout, interaction, IME, and scene planning assertions.

use kpui_kernel::{Kernel, PropBinding, ReduceError, Registry, SlotWriter, Tx, ValueState};
use kpui_scene::RenderOp;
use kpui_style::{
    ColorVal, DisplayMode, LayoutStyle, PaintOverride, PaintStyle, Palette, Sizing, StyleEntry,
    StyleTable, VariantSet,
};
use kpui_types::{Color, NodeId, NodeKey, Px, Revision, RowKey, ScaleFactor, Size, StateMask};

use crate::runtime::{CommittedFrameInput, FramePipeline, InteractionProjection};

struct Fixture {
    kernel: Kernel,
    scope: kpui_types::ScopeId,
    styles: StyleTable,
    palette: Palette,
    front: NodeId,
    back: NodeId,
    focused: Color,
    hovered: Color,
    active: Color,
}

/// Accepts a committed unit action without changing application state.
fn reduce_noop(_: &mut ValueState<()>, _: (), _: &mut Tx) -> Result<(), ReduceError> {
    Ok(())
}

/// Builds the fixed styles and state colors shared by pipeline projection cases.
fn fixture_styles() -> (
    StyleTable,
    kpui_types::StyleId,
    kpui_types::StyleId,
    kpui_types::StyleId,
    Color,
    Color,
    Color,
) {
    let normal = Color::from_rgba8_unpremultiplied(22, 33, 44, 255);
    let focused = Color::from_rgba8_unpremultiplied(200, 30, 40, 255);
    let hovered = Color::from_rgba8_unpremultiplied(30, 190, 50, 255);
    let active = Color::from_rgba8_unpremultiplied(40, 60, 220, 255);
    let mut styles = StyleTable::new();
    let scroll = styles
        .intern(
            StyleEntry::new()
                .with_layout(
                    LayoutStyle::new()
                        .with_display(DisplayMode::Scroll)
                        .with_width(Sizing::Fixed(Px(80.0)))
                        .with_height(Sizing::Fixed(Px(40.0))),
                )
                .with_paint(
                    PaintStyle::new()
                        .with_background(ColorVal::literal(Color::BLACK))
                        .with_opacity(0.5),
                ),
        )
        .unwrap();
    let stack = styles
        .intern(
            StyleEntry::new().with_layout(
                LayoutStyle::new()
                    .with_display(DisplayMode::Stack)
                    .with_width(Sizing::Fixed(Px(80.0)))
                    .with_height(Sizing::Fixed(Px(40.0))),
            ),
        )
        .unwrap();
    let children = styles
        .intern(
            StyleEntry::new()
                .with_layout(
                    LayoutStyle::new()
                        .with_width(Sizing::Fixed(Px(60.0)))
                        .with_height(Sizing::Fixed(Px(30.0))),
                )
                .with_paint(PaintStyle::new().with_background(ColorVal::literal(normal)))
                .with_variants(
                    VariantSet::new()
                        .with_rule(
                            StateMask::FOCUS_VISIBLE,
                            PaintOverride::new().with_background(ColorVal::literal(focused)),
                        )
                        .with_rule(
                            StateMask::HOVER,
                            PaintOverride::new().with_background(ColorVal::literal(hovered)),
                        )
                        .with_rule(
                            StateMask::ACTIVE,
                            PaintOverride::new().with_background(ColorVal::literal(active)),
                        ),
                ),
        )
        .unwrap();
    (styles, scroll, stack, children, focused, hovered, active)
}

/// Creates overlapping interactive slots inside a clipped, translucent scroll container.
fn fixture() -> Fixture {
    let mut registry = Registry::new();
    let domain = registry.domain(ValueState(()), reduce_noop).unwrap();
    let route = registry.route(domain.mailbox(), |_: RowKey| ()).unwrap();
    let (styles, scroll, stack, children, focused, hovered, active) = fixture_styles();
    let mut kernel = Kernel::new();
    let scope = kernel
        .create_scope_for_registry(Some(registry.registry_id()))
        .unwrap();
    let mut writer = SlotWriter::for_registry(registry.registry_id());
    writer.begin_container(NodeKey::from_str("projection/scroll"), scroll);
    writer.begin_container(NodeKey::from_str("projection/stack"), stack);
    writer.begin_container(NodeKey::from_str("projection/front"), children);
    writer.on_click(route.bind(RowKey::new(1).unwrap()));
    writer.end();
    writer.begin_container(NodeKey::from_str("projection/back"), children);
    writer.on_click(route.bind(RowKey::new(2).unwrap()));
    writer.end();
    writer.end();
    writer.end();
    kernel.reconcile(scope, writer.finish().unwrap()).unwrap();
    let front = kernel.committed_scope_node_id(scope, 2).unwrap();
    let back = kernel.committed_scope_node_id(scope, 3).unwrap();
    Fixture {
        kernel,
        scope,
        styles,
        palette: Palette::dark_default(),
        front,
        back,
        focused,
        hovered,
        active,
    }
}

/// Projects real logical and physical geometry, topmost hits, IME, and scene barriers.
#[test]
fn committed_projection_builds_geometry_hit_ime_and_both_frame_plans() {
    let fixture = fixture();
    let scopes = [fixture.scope];
    let interaction = InteractionProjection::default()
        .with_focused(Some(fixture.back))
        .with_ime_session_id(Some(73))
        .with_ime_caret_offset(Some(kpui_types::Point::new(Px(3.0), Px(2.0))));
    let input = CommittedFrameInput::new(
        &fixture.kernel,
        &scopes,
        &fixture.styles,
        &fixture.palette,
        Size::new(Px(640.0), Px(400.0)),
        ScaleFactor::STANDARD_1X,
    )
    .with_interaction(interaction)
    .with_tile_columns(1);
    let mut pipeline = FramePipeline::default();
    let snapshot = pipeline.project_snapshot(&input).unwrap();

    assert_eq!(snapshot.layout_boxes().len(), 4);
    assert_eq!(snapshot.snapped_bounds().len(), 4);
    assert!(
        snapshot
            .layout_boxes()
            .iter()
            .any(|(node, _)| *node == fixture.back)
    );
    assert!(
        snapshot
            .snapped_bounds()
            .iter()
            .any(|(node, rect)| *node == fixture.back && rect.size.width.0 > 0)
    );
    assert_eq!(
        snapshot.hit_test(kpui_types::Point::new(Px(5.0), Px(5.0))),
        Some(fixture.back)
    );
    assert_eq!(
        snapshot.hit_test(kpui_types::Point::new(Px(5.0), Px(35.0))),
        None
    );

    let ime = snapshot.ime_target().unwrap();
    assert_eq!(ime.ime_session_id(), 73);
    assert!(ime.composition_rect().size.width.0 > 0.0);
    assert!(ime.caret_rect().origin.x.0 >= ime.composition_rect().origin.x.0);
    assert!(
        snapshot
            .painter_plan()
            .ops()
            .iter()
            .any(|op| matches!(op, RenderOp::PushClip(_)))
    );
    assert!(
        snapshot
            .painter_plan()
            .ops()
            .iter()
            .any(|op| matches!(op, RenderOp::Composite(_)))
    );
    assert!(
        snapshot
            .frame_plan()
            .ops()
            .iter()
            .any(|op| matches!(op, RenderOp::PushClip(_)))
    );
    assert!(
        snapshot
            .frame_plan()
            .ops()
            .iter()
            .any(|op| matches!(op, RenderOp::Composite(_)))
    );
    assert_eq!(snapshot.painter_plan().quads().len(), 3);
    assert_eq!(snapshot.frame_plan().quads().len(), 3);
}

/// Confirms focused, hovered, and active identities select their declared state variants.
#[test]
fn interaction_projection_resolves_focused_hovered_and_active_masks() {
    let fixture = fixture();
    let scopes = [fixture.scope];
    let cases = [
        (
            InteractionProjection::default().with_focused(Some(fixture.back)),
            fixture.focused,
        ),
        (
            InteractionProjection::default().with_hovered(Some(fixture.back)),
            fixture.hovered,
        ),
        (
            InteractionProjection::default().with_active(Some(fixture.back)),
            fixture.active,
        ),
    ];
    for (interaction, expected) in cases {
        let input = CommittedFrameInput::new(
            &fixture.kernel,
            &scopes,
            &fixture.styles,
            &fixture.palette,
            Size::new(Px(640.0), Px(400.0)),
            ScaleFactor::STANDARD_1X,
        )
        .with_interaction(interaction)
        .with_tile_columns(1);
        let mut pipeline = FramePipeline::default();
        let snapshot = pipeline.project_snapshot(&input).unwrap();
        assert_eq!(snapshot.painter_plan().quads()[2].bg_color_a, expected.0);
    }
}

/// Verifies cold construction and reused layout/scene scratch produce identical snapshots.
#[test]
fn cold_and_warm_frame_pipeline_projections_are_identical() {
    let fixture = fixture();
    let scopes = [fixture.scope];
    let input = CommittedFrameInput::new(
        &fixture.kernel,
        &scopes,
        &fixture.styles,
        &fixture.palette,
        Size::new(Px(640.0), Px(400.0)),
        ScaleFactor::STANDARD_1X,
    )
    .with_interaction(InteractionProjection::default().with_focused(Some(fixture.front)))
    .with_tile_columns(1);
    let mut cold = FramePipeline::default();
    let mut warm = FramePipeline::default();
    let cold_snapshot = cold.project_snapshot(&input).unwrap();
    let _ = warm.project_snapshot(&input).unwrap();
    let warm_snapshot = warm.project_snapshot(&input).unwrap();
    assert_eq!(cold_snapshot, warm_snapshot);
    assert_eq!(
        cold_snapshot.hit_test(kpui_types::Point::new(Px(5.0), Px(5.0))),
        Some(fixture.back)
    );
}

/// Confirms an externally supplied revision reaches both frame and stable presentation targets.
#[test]
fn supplied_frame_revision_updates_scene_and_presentation_target_generation() {
    let mut registry = Registry::new();
    let signal = registry.signal().unwrap();
    let mut kernel = Kernel::new();
    let scope = kernel
        .create_scope_for_registry(Some(registry.registry_id()))
        .unwrap();
    let mut writer = SlotWriter::for_registry(registry.registry_id());
    writer.begin_container(
        NodeKey::from_str("revision/target"),
        kpui_types::StyleId::DEFAULT,
    );
    writer.bind_prop(PropBinding::new(
        signal,
        0,
        crate::runtime::presentation::PROP_COLOR,
        0,
    ));
    writer.end();
    kernel.reconcile(scope, writer.finish().unwrap()).unwrap();

    let scopes = [scope];
    let signals = [(signal, 0.25)];
    let styles = StyleTable::new();
    let palette = Palette::dark_default();
    let revision = Revision(17);
    let input = CommittedFrameInput::new(
        &kernel,
        &scopes,
        &styles,
        &palette,
        Size::new(Px(320.0), Px(200.0)),
        ScaleFactor::STANDARD_1X,
    )
    .with_signals(&signals)
    .with_frame_revision(revision);
    let mut pipeline = FramePipeline::default();
    let snapshot = pipeline.project_snapshot(&input).unwrap();

    assert_eq!(snapshot.frame_plan().revision(), revision);
    assert_eq!(snapshot.presentation_targets().len(), 1);
    assert_eq!(
        snapshot.presentation_targets()[0].scene_generation(),
        revision.get()
    );
}

/// Prevents DPI double-scaling across fractional scales and keeps zero-area geometry empty.
#[test]
fn non_unit_dpi_scales_logical_constraints_once_and_preserves_empty_bounds() {
    let mut styles = StyleTable::new();
    let root_style = styles
        .intern(
            StyleEntry::new().with_layout(
                LayoutStyle::new()
                    .with_display(DisplayMode::FlexRow)
                    .with_width(Sizing::Fixed(Px(100.0)))
                    .with_height(Sizing::Fixed(Px(40.0))),
            ),
        )
        .unwrap();
    let fill_style = styles
        .intern(
            StyleEntry::new().with_layout(
                LayoutStyle::new()
                    .with_width(Sizing::Grow {
                        weight: 1.0,
                        min: Some(Px(0.0)),
                        max: None,
                    })
                    .with_height(Sizing::Fixed(Px(20.0))),
            ),
        )
        .unwrap();
    let empty_style = styles
        .intern(
            StyleEntry::new().with_layout(
                LayoutStyle::new()
                    .with_width(Sizing::Fixed(Px(0.0)))
                    .with_height(Sizing::Fixed(Px(0.0))),
            ),
        )
        .unwrap();
    let mut kernel = Kernel::new();
    let scope = kernel.create_scope_for_registry(None).unwrap();
    let mut writer = SlotWriter::new();
    writer.begin_container(NodeKey::from_str("dpi/root"), root_style);
    writer.begin_container(NodeKey::from_str("dpi/fill"), fill_style);
    writer.end();
    writer.begin_container(NodeKey::from_str("dpi/empty"), empty_style);
    writer.end();
    writer.end();
    kernel.reconcile(scope, writer.finish().unwrap()).unwrap();
    let fill_node = kernel.committed_scope_node_id(scope, 1).unwrap();
    let empty_node = kernel.committed_scope_node_id(scope, 2).unwrap();
    let scopes = [scope];
    let palette = Palette::dark_default();

    for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
        let scale_factor = ScaleFactor::new(scale).unwrap();
        let input = CommittedFrameInput::new(
            &kernel,
            &scopes,
            &styles,
            &palette,
            Size::new(Px(100.0), Px(40.0)),
            scale_factor,
        )
        .with_tile_columns(1);
        let mut pipeline = FramePipeline::default();
        let snapshot = pipeline.project_snapshot(&input).unwrap();
        let fill_rect = snapshot
            .snapped_bounds()
            .iter()
            .find(|(id, _)| *id == fill_node)
            .unwrap()
            .1;
        let expected_width = scale_factor.snap_edge(100.0).unwrap().0;
        assert_eq!(fill_rect.size.width.0, expected_width, "scale={scale}");
        let empty_rect = snapshot
            .snapped_bounds()
            .iter()
            .find(|(id, _)| *id == empty_node)
            .unwrap()
            .1;
        assert_eq!(empty_rect.size.width.0, 0, "scale={scale}");
        assert_eq!(empty_rect.size.height.0, 0, "scale={scale}");
        assert!(snapshot.frame_plan().quads().is_empty());
    }
}
