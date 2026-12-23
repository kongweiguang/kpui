// @author kongweiguang

use super::super::{Constraints, LayoutEngine, LayoutNode, LayoutResult, LayoutTree};
use kpui_style::{AlignItems, DisplayMode, JustifyContent, LayoutStyle, Sizing};
use kpui_text::{
    GlyphBitmap, GlyphRasterRequest, LineMetrics, ParagraphLayout, ParagraphLayoutParts,
    ParagraphMetrics, ParagraphRequest, TextBackend, TextError, TextProfile, TextRange,
};
use kpui_types::{Edges, Px, Rect, ScaleFactor, Size};
use std::sync::Arc;

/// Exercises all six main-axis free-space modes through the public layout engine.
#[test]
fn justify_modes_place_fixed_children_and_pack_overflow_from_start() {
    let cases = [
        (JustifyContent::Start, [0.0, 10.0, 20.0]),
        (JustifyContent::End, [70.0, 80.0, 90.0]),
        (JustifyContent::Center, [35.0, 45.0, 55.0]),
        (JustifyContent::SpaceBetween, [0.0, 45.0, 90.0]),
        (JustifyContent::SpaceAround, [11.666_667, 45.0, 78.333_33]),
        (JustifyContent::SpaceEvenly, [17.5, 45.0, 72.5]),
    ];
    for (justify, expected) in cases {
        let result = layout_fixed_row(justify, 100.0, &[10.0, 10.0, 10.0]);
        for (child, position) in expected.into_iter().enumerate() {
            assert!((result.boxes()[child + 1].x - position).abs() < 0.001);
        }
    }
    let overflow = layout_fixed_row(JustifyContent::End, 20.0, &[15.0, 15.0]);
    assert_eq!(overflow.boxes()[1].x, 0.0);
    assert_eq!(overflow.boxes()[2].x, 15.0);
}

/// Builds a fixed-height row and returns its final public layout snapshot.
fn layout_fixed_row(justify: JustifyContent, width: f32, child_widths: &[f32]) -> LayoutResult {
    let root = LayoutNode::new(Size::new(Px(0.0), Px(0.0)))
        .with_style(
            LayoutStyle::new()
                .with_display(DisplayMode::FlexRow)
                .with_width(Sizing::Fixed(Px(width)))
                .with_height(Sizing::Fixed(Px(20.0)))
                .with_justify_content(justify),
            1,
        )
        .with_children((1..=child_widths.len()).collect());
    let mut nodes = vec![root];
    for &child_width in child_widths {
        nodes.push(
            LayoutNode::new(Size::new(Px(child_width), Px(10.0))).with_style(
                LayoutStyle::new()
                    .with_width(Sizing::Fixed(Px(child_width)))
                    .with_height(Sizing::Fixed(Px(10.0))),
                2,
            ),
        );
    }
    let tree = LayoutTree::new(nodes, 0).unwrap();
    let constraints = Constraints::tight(Size::new(Px(width), Px(20.0))).unwrap();
    LayoutEngine::default()
        .layout(&tree, constraints, ScaleFactor::STANDARD_1X, None)
        .unwrap()
}

/// Runs every cross-axis mode through a row, including auto-height stretch.
#[test]
fn align_items_modes_set_cross_axis_size_and_position() {
    let cases = [
        (AlignItems::Start, 0.0, 20.0),
        (AlignItems::End, 80.0, 20.0),
        (AlignItems::Center, 40.0, 20.0),
        (AlignItems::Stretch, 0.0, 100.0),
        (AlignItems::Baseline, 0.0, 20.0),
    ];
    for (align, expected_y, expected_height) in cases {
        let root = LayoutNode::new(Size::new(Px(0.0), Px(0.0)))
            .with_style(
                LayoutStyle::new()
                    .with_display(DisplayMode::FlexRow)
                    .with_width(Sizing::Fixed(Px(30.0)))
                    .with_height(Sizing::Fixed(Px(100.0)))
                    .with_align_items(align),
                1,
            )
            .with_children(vec![1]);
        let child = LayoutNode::new(Size::new(Px(20.0), Px(20.0)))
            .with_style(LayoutStyle::new().with_width(Sizing::Fixed(Px(20.0))), 2);
        let tree = LayoutTree::new(vec![root, child], 0).unwrap();
        let constraints = Constraints::tight(Size::new(Px(30.0), Px(100.0))).unwrap();
        let result = LayoutEngine::default()
            .layout(&tree, constraints, ScaleFactor::STANDARD_1X, None)
            .unwrap();
        assert_eq!(result.boxes()[1].y, expected_y);
        assert_eq!(
            result.boxes()[1].height,
            expected_height,
            "align={align:?} box={:?}",
            result.boxes()[1]
        );
    }
}

/// Keeps the shared edge exact when signed margins cancel at fractional DPI.
#[test]
fn signed_fractional_margins_preserve_a_shared_physical_edge() {
    let root = LayoutNode::new(Size::new(Px(0.0), Px(0.0)))
        .with_style(
            LayoutStyle::new()
                .with_display(DisplayMode::FlexRow)
                .with_width(Sizing::Fixed(Px(40.0)))
                .with_height(Sizing::Fixed(Px(20.0))),
            1,
        )
        .with_children(vec![1, 2]);
    let first = LayoutNode::new(Size::new(Px(10.0), Px(10.0))).with_style(
        LayoutStyle::new()
            .with_width(Sizing::Fixed(Px(10.0)))
            .with_height(Sizing::Fixed(Px(10.0)))
            .with_margin(Edges::new(Px(0.0), Px(-0.5), Px(0.0), Px(0.0))),
        2,
    );
    let second = LayoutNode::new(Size::new(Px(10.0), Px(10.0))).with_style(
        LayoutStyle::new()
            .with_width(Sizing::Fixed(Px(10.0)))
            .with_height(Sizing::Fixed(Px(10.0)))
            .with_margin(Edges::new(Px(0.0), Px(0.0), Px(0.0), Px(0.5))),
        3,
    );
    let tree = LayoutTree::new(vec![root, first, second], 0).unwrap();
    let constraints = Constraints::tight(Size::new(Px(40.0), Px(20.0))).unwrap();
    let result = LayoutEngine::default()
        .layout(&tree, constraints, ScaleFactor::new(1.25).unwrap(), None)
        .unwrap();
    let first_bounds = result.physical_bounds()[1];
    let second_bounds = result.physical_bounds()[2];
    assert_eq!(
        first_bounds.origin.x.0 + first_bounds.size.width.0,
        second_bounds.origin.x.0
    );
}

/// Backend that shapes the same text to a new height at the assigned width.
#[derive(Debug)]
struct WidthSensitiveBackend;

impl TextBackend for WidthSensitiveBackend {
    fn profile(&self) -> TextProfile {
        TextProfile::PinnedPortable
    }

    fn layout_paragraph(
        &self,
        request: &ParagraphRequest,
    ) -> Result<Arc<ParagraphLayout>, TextError> {
        let width = request.max_width().map_or(40.0, |limit| limit.0);
        let height = if width <= 40.0 { 40.0 } else { 20.0 };
        let baseline = height * 0.75;
        let text = request.text().to_owned();
        let bounds = Rect::from_xywh(0.0, 0.0, width, height);
        let metrics = ParagraphMetrics::new(
            Size::new(Px(width), Px(height)),
            bounds,
            Px(baseline),
            Px(baseline),
            1,
        );
        let line = LineMetrics {
            line_index: 0,
            range: TextRange::new(0, text.len()),
            top_y: Px(0.0),
            height: Px(height),
            baseline_y: Px(baseline),
            advance_width: Px(width),
            ink_bounds: bounds,
        };
        ParagraphLayout::build_checked(ParagraphLayoutParts::new(text, metrics, vec![line], vec![]))
            .map(Arc::new)
    }

    fn rasterize(&self, _request: &GlyphRasterRequest) -> Result<GlyphBitmap, TextError> {
        Err(TextError::InvalidRasterRequest)
    }
}

/// Verifies measured paragraph height changes the column's final distribution before placement.
#[test]
fn shaped_text_height_reflows_column_before_final_placement() {
    let root = LayoutNode::new(Size::new(Px(0.0), Px(0.0)))
        .with_style(
            LayoutStyle::new()
                .with_display(DisplayMode::FlexCol)
                .with_width(Sizing::Fixed(Px(40.0)))
                .with_height(Sizing::Fixed(Px(100.0)))
                .with_justify_content(JustifyContent::Center)
                .with_align_items(AlignItems::Start),
            1,
        )
        .with_children(vec![1, 2]);
    let text = LayoutNode::new(Size::new(Px(40.0), Px(5.0)))
        .with_style(LayoutStyle::new().with_width(Sizing::Fixed(Px(40.0))), 2)
        .with_text(
            ParagraphRequest::with_default_style("shape me", Px(12.0)),
            1,
        );
    let following = LayoutNode::new(Size::new(Px(10.0), Px(10.0))).with_style(
        LayoutStyle::new()
            .with_width(Sizing::Fixed(Px(10.0)))
            .with_height(Sizing::Fixed(Px(10.0))),
        3,
    );
    let tree = LayoutTree::new(vec![root, text, following], 0).unwrap();
    let constraints = Constraints::tight(Size::new(Px(40.0), Px(100.0))).unwrap();
    let result = LayoutEngine::default()
        .layout(
            &tree,
            constraints,
            ScaleFactor::STANDARD_1X,
            Some(&WidthSensitiveBackend),
        )
        .unwrap();
    assert_eq!(
        result.boxes()[1].height,
        40.0,
        "paragraph={:?}",
        result.paragraphs()[1]
    );
    assert_eq!(result.boxes()[1].y, 25.0);
    assert_eq!(result.boxes()[2].y, 65.0);
}

/// Continues rejecting negative non-margin spacing inputs.
#[test]
fn negative_gap_and_padding_remain_invalid_layout_inputs() {
    for style in [
        LayoutStyle::new().with_gap(Px(-1.0)),
        LayoutStyle::new().with_padding(Edges::all(Px(-1.0))),
    ] {
        let tree = LayoutTree::new(
            vec![LayoutNode::new(Size::new(Px(0.0), Px(0.0))).with_style(style, 1)],
            0,
        )
        .unwrap();
        let constraints = Constraints::tight(Size::new(Px(10.0), Px(10.0))).unwrap();
        assert_eq!(
            LayoutEngine::default()
                .layout(&tree, constraints, ScaleFactor::STANDARD_1X, None)
                .unwrap_err(),
            super::super::LayoutError::ConstraintViolation
        );
    }
}
