// @author kongweiguang

//! Pass 3: fixed-width text shaping with retained immutable paragraph layouts.

use super::{LayoutTree, NodeState};
use crate::LayoutError;
use kpui_style::Sizing;
use kpui_text::{ParagraphLayout, ParagraphRequest, TextBackend};
use kpui_types::{Px, ScaleFactor};
use std::sync::Arc;

/// Shapes every text node at its already-resolved width and retains the exact returned `Arc`.
pub(super) fn measure_fixed_width_text(
    tree: &LayoutTree,
    states: &mut [NodeState],
    scale_factor: ScaleFactor,
    backend: Option<&dyn TextBackend>,
) -> Result<(), LayoutError> {
    for (index, state) in states.iter_mut().enumerate() {
        let node = &tree.nodes[index];
        if let Some(request) = &node.text {
            let text_backend = backend.ok_or(LayoutError::TextFailure(
                kpui_text::TextError::BackendUnavailable,
            ))?;
            let paragraph = shape_at_width(request, state.width, scale_factor, text_backend)?;
            apply_paragraph(node, state, paragraph)?;
        }
    }
    Ok(())
}

/// Re-shapes text descendants once at a scroll container's reserved-gutter width.
pub(super) fn remeasure_scroll_text(
    tree: &LayoutTree,
    states: &mut [NodeState],
    descendants: &[usize],
    reduced_width: f32,
    scale_factor: ScaleFactor,
    backend: Option<&dyn TextBackend>,
) -> Result<(), LayoutError> {
    let text_backend = backend.ok_or(LayoutError::TextFailure(
        kpui_text::TextError::BackendUnavailable,
    ))?;
    for index in descendants {
        let node = &tree.nodes[*index];
        if let Some(request) = &node.text {
            let width = states[*index].width.min(reduced_width).max(0.0);
            states[*index].width = width;
            let paragraph = shape_at_width(request, width, scale_factor, text_backend)?;
            apply_paragraph(node, &mut states[*index], paragraph)?;
        }
    }
    Ok(())
}

/// Requests a paragraph from the backend with one fixed width and the current scale.
fn shape_at_width(
    request: &ParagraphRequest,
    width: f32,
    scale_factor: ScaleFactor,
    backend: &dyn TextBackend,
) -> Result<Arc<ParagraphLayout>, LayoutError> {
    let fixed = request
        .clone()
        .with_max_width(Some(Px(width)))
        .with_scale_factor(scale_factor);
    backend
        .layout_paragraph(&fixed)
        .map_err(LayoutError::TextFailure)
}

/// Copies text metrics into the node state while preserving non-fit explicit height sizing.
fn apply_paragraph(
    node: &super::LayoutNode,
    state: &mut NodeState,
    paragraph: Arc<ParagraphLayout>,
) -> Result<(), LayoutError> {
    let metrics = paragraph.metrics();
    let advance = metrics.advance_bounds();
    let padding = node.style.padding();
    let measured_height = advance.height.0 + padding.top.0 + padding.bottom.0;
    if !advance.width.0.is_finite()
        || !advance.height.0.is_finite()
        || !metrics.first_baseline().0.is_finite()
        || !metrics.last_baseline().0.is_finite()
        || !measured_height.is_finite()
    {
        return Err(LayoutError::ConstraintViolation);
    }
    if matches!(
        node.style.height(),
        Sizing::FitContent | Sizing::Grow { .. }
    ) {
        state.height = measured_height;
    }
    state.first_baseline = metrics.first_baseline().0 + padding.top.0;
    state.last_baseline = metrics.last_baseline().0 + padding.top.0;
    state.paragraph = Some(paragraph);
    Ok(())
}
