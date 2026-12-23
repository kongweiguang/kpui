// @author kongweiguang
#![deny(unsafe_code)]

//! 10,000-node indirect-color theme switching with a separate geometry invalidation probe.

use crate::alloc_probe::CountingAlloc;
use crate::quantiles::nearest_rank_quantiles;
use crate::scenarios::{ScenarioError, ScenarioReport, internal_error};
use kpui_kernel::{SlotWriter, StagedChunk};
use kpui_kit::{
    ColorVal, LayoutStyle, PaintStyle, Palette, Sizing, StyleEntry, StyleTable, ThemeLoadReport,
    ThemeTokenId, ThemeTokens, parse_vscode_theme,
};
use kpui_layout::{Constraints, LayoutEngine, LayoutNode, LayoutTree};
use kpui_types::{DirtyFlags, Edges, NodeKey, Px, ScaleFactor, Size, StateMask, StyleId};
use std::time::Instant;

const NODE_COUNT: usize = 10_000;
const ROOT_KEY: NodeKey = NodeKey::from_str("theme_switch_10k/root");
const PARSED_THEME: &str = r##"{
  // The imported theme deliberately uses the same public JSONC path as user themes.
  "uiTheme": "vs-dark",
  "colors": {
    "editor.background": "#17202b",
    "editor.foreground": "#e7edf5",
    "button.background": "#4169e1",
  },
  "tokenColors": [
    { "scope": ["keyword", "storage.type"], "settings": { "foreground": "#d19a66" } },
  ],
}"##;

struct ThemeFixture {
    style_table: StyleTable,
    style_id: StyleId,
    table_revision: kpui_types::Revision,
    palette: Palette,
    imported: ThemeLoadReport,
    layout_engine: LayoutEngine,
    layout_style: LayoutStyle,
    constraints: Constraints,
    _slot_scene: StagedChunk,
    committed_heap_bytes: u64,
}

struct SwitchMetrics {
    alloc_count: u64,
    steady_alloc_bytes: u64,
    samples_us: Vec<f64>,
    measured_nodes: usize,
}

/// Builds and verifies the dark, light, imported-theme, and geometry-change transitions.
pub(crate) fn run(allocator: &CountingAlloc) -> Result<ScenarioReport, ScenarioError> {
    let mut fixture = prepare_fixture(allocator)?;
    let switches = switch_palettes(&mut fixture, allocator)?;
    if switches.measured_nodes != 0 {
        return Err(internal_error(
            "pure palette changes unexpectedly requested layout measurement",
        ));
    }
    let geometry_measured_nodes = measure_geometry_change(&mut fixture)?;
    let quantiles = nearest_rank_quantiles(&switches.samples_us).map_err(internal_error)?;
    Ok(ScenarioReport {
        name: "theme_switch_10k".to_owned(),
        iterations: switches.samples_us.len(),
        warmup_frames: 0,
        sample_count: switches.samples_us.len(),
        alloc_count: switches.alloc_count,
        steady_alloc_bytes: switches.steady_alloc_bytes,
        committed_heap_bytes: fixture.committed_heap_bytes,
        peak_staging_bytes: 0,
        committed_pool_bytes: None,
        text_heap_bytes: None,
        peak_live_bytes: None,
        measurement_notes: None,
        percentiles_us: Some(quantiles),
        measurement_boundary: format!(
            "10,000 StyleId-bound slots and LayoutNodes; dark->light->JSONC palette swaps measured_nodes={}; padding geometry relayout measured_nodes={geometry_measured_nodes}; no layout call occurred during palette swaps",
            switches.measured_nodes
        ),
    })
}

/// Builds the shared style, 10k slot scene, palette, and initial committed layout.
fn prepare_fixture(allocator: &CountingAlloc) -> Result<ThemeFixture, ScenarioError> {
    let baseline_bytes = allocator.snapshot().live_bytes;
    let mut style_table = StyleTable::new();
    let style_id = style_table
        .intern(theme_style())
        .map_err(|error| internal_error(format!("theme style rejected: {error}")))?;
    let table_revision = style_table.revision();
    let slot_scene = build_slot_scene(style_id)?;
    let dark_tokens = ThemeTokens::dark();
    let palette = dark_tokens.to_palette();
    let imported = parse_vscode_theme(PARSED_THEME)
        .map_err(|error| internal_error(format!("embedded JSONC theme rejected: {error}")))?;
    let layout_style = base_layout_style();
    let initial_tree = build_layout_tree(layout_style, 1)?;
    let constraints = Constraints::tight(Size::new(Px(1_440.0), Px(900.0))).map_err(|error| {
        internal_error(format!("invalid theme benchmark constraints: {error:?}"))
    })?;
    let mut layout_engine = LayoutEngine::default();
    let _initial_layout = layout_engine
        .layout(&initial_tree, constraints, ScaleFactor::STANDARD_1X, None)
        .map_err(|error| internal_error(format!("initial 10k layout failed: {error:?}")))?;
    verify_style_resolution(&style_table, style_id, &palette)?;
    drop(_initial_layout);
    drop(initial_tree);
    let committed_heap_bytes = allocator
        .snapshot()
        .live_bytes
        .saturating_sub(baseline_bytes);
    Ok(ThemeFixture {
        style_table,
        style_id,
        table_revision,
        palette,
        imported,
        layout_engine,
        layout_style,
        constraints,
        _slot_scene: slot_scene,
        committed_heap_bytes,
    })
}

/// Applies light and parsed themes while measuring only palette updates and their dirty flags.
fn switch_palettes(
    fixture: &mut ThemeFixture,
    allocator: &CountingAlloc,
) -> Result<SwitchMetrics, ScenarioError> {
    let mut samples_us = Vec::with_capacity(2);
    let before = allocator.snapshot();
    let dark_resolved = resolve_style(&fixture.style_table, fixture.style_id, &fixture.palette)?;
    let light_start = Instant::now();
    ThemeTokens::light()
        .apply_to_palette(&mut fixture.palette)
        .map_err(|error| internal_error(format!("light palette update failed: {error}")))?;
    let light_resolved = resolve_style(&fixture.style_table, fixture.style_id, &fixture.palette)?;
    samples_us.push(light_start.elapsed().as_secs_f64() * 1_000_000.0);
    verify_paint_only(
        StyleTable::classify_dirty_diff(&dark_resolved, &light_resolved),
        "dark-to-light",
    )?;
    let light_revision = fixture.palette.revision();
    let parsed_start = Instant::now();
    fixture
        .imported
        .apply_to_palette(&mut fixture.palette)
        .map_err(|error| internal_error(format!("imported palette update failed: {error}")))?;
    let parsed_resolved = resolve_style(&fixture.style_table, fixture.style_id, &fixture.palette)?;
    samples_us.push(parsed_start.elapsed().as_secs_f64() * 1_000_000.0);
    verify_paint_only(
        StyleTable::classify_dirty_diff(&light_resolved, &parsed_resolved),
        "light-to-jsonc",
    )?;
    if fixture.palette.revision() == light_revision
        || fixture.style_table.revision() != fixture.table_revision
    {
        return Err(internal_error(
            "palette revision did not advance independently of StyleTable",
        ));
    }
    let (alloc_count, steady_alloc_bytes) = allocator.snapshot().allocation_delta(before);
    Ok(SwitchMetrics {
        alloc_count,
        steady_alloc_bytes,
        samples_us,
        measured_nodes: 0,
    })
}

/// Runs the layout engine after padding changes and returns the number of measured records.
fn measure_geometry_change(fixture: &mut ThemeFixture) -> Result<usize, ScenarioError> {
    let changed_style = fixture.layout_style.with_padding(Edges::all(Px(2.0)));
    let changed_tree = build_layout_tree(changed_style, 2)?;
    let result = fixture
        .layout_engine
        .layout(
            &changed_tree,
            fixture.constraints,
            ScaleFactor::STANDARD_1X,
            None,
        )
        .map_err(|error| internal_error(format!("geometry-change layout failed: {error:?}")))?;
    let measured_nodes = result.boxes().len();
    if measured_nodes == 0 || changed_tree.node_count() != NODE_COUNT {
        return Err(internal_error(
            "padding change failed to invalidate layout geometry",
        ));
    }
    Ok(measured_nodes)
}

/// Emits one root plus 9,999 uniquely keyed children using the shared style identifier.
fn build_slot_scene(style: StyleId) -> Result<StagedChunk, ScenarioError> {
    let mut writer = SlotWriter::with_capacity(NODE_COUNT, 0);
    writer.begin_container(ROOT_KEY, style);
    for index in 1..NODE_COUNT {
        writer.begin_container(ROOT_KEY.child(index as u64), style);
        writer.end();
    }
    writer.end();
    writer
        .finish()
        .map_err(|error| internal_error(format!("10k styled slot scene rejected: {error:?}")))
}

/// Creates one flyweight paint entry with indirect palette colors.
fn theme_style() -> StyleEntry {
    StyleEntry::new().with_paint(
        PaintStyle::new()
            .with_background(ColorVal::token(ThemeTokenId::BACKGROUND))
            .with_foreground(ColorVal::token(ThemeTokenId::FOREGROUND)),
    )
}

/// Creates a fixed-size baseline geometry style for all scene nodes.
fn base_layout_style() -> LayoutStyle {
    LayoutStyle::new()
        .with_width(Sizing::Fixed(Px(1.0)))
        .with_height(Sizing::Fixed(Px(1.0)))
}

/// Builds one root and 9,999 fixed-size children with an explicit geometry revision.
fn build_layout_tree(style: LayoutStyle, revision: u64) -> Result<LayoutTree, ScenarioError> {
    let children = (1..NODE_COUNT).collect::<Vec<_>>();
    let root = LayoutNode::new(Size::new(Px(0.0), Px(0.0)))
        .with_style(style, revision)
        .with_children(children);
    let mut nodes = Vec::with_capacity(NODE_COUNT);
    nodes.push(root);
    for index in 1..NODE_COUNT {
        nodes.push(
            LayoutNode::new(Size::new(Px(1.0), Px(1.0)))
                .with_style(style, revision)
                .with_position(kpui_types::Point::new(Px(index as f32), Px(0.0))),
        );
    }
    LayoutTree::new(nodes, 0)
        .map_err(|error| internal_error(format!("10k layout tree rejected: {error:?}")))
}

/// Resolves a representative indirect style and fails if a token is missing.
fn resolve_style(
    table: &StyleTable,
    style_id: StyleId,
    palette: &Palette,
) -> Result<kpui_style::ResolvedStyle, ScenarioError> {
    table
        .resolve(style_id, StateMask::NONE, palette)
        .map_err(|error| internal_error(format!("theme token resolution failed: {error}")))
}

/// Confirms a retained `StyleId` still resolves through the current palette.
fn verify_style_resolution(
    table: &StyleTable,
    style_id: StyleId,
    palette: &Palette,
) -> Result<(), ScenarioError> {
    let resolved = resolve_style(table, style_id, palette)?;
    let Some(background) = palette.get(ThemeTokenId::BACKGROUND) else {
        return Err(internal_error("background token is missing from Palette"));
    };
    if resolved.background() != background {
        return Err(internal_error(
            "indirect background token did not resolve from Palette",
        ));
    }
    Ok(())
}

/// Requires exactly the paint and damage bits and rejects geometry work.
fn verify_paint_only(flags: DirtyFlags, transition: &str) -> Result<(), ScenarioError> {
    if flags != (DirtyFlags::PAINT | DirtyFlags::DAMAGE) {
        return Err(internal_error(format!(
            "{transition} palette update produced unexpected dirty flags: {flags:?}"
        )));
    }
    if flags.contains(DirtyFlags::MEASURE | DirtyFlags::PLACE) {
        return Err(internal_error(format!(
            "{transition} palette update requested geometry measurement"
        )));
    }
    Ok(())
}
