// @author kongweiguang

//! Pass 2: definite parent sizing, axis allocation, custom algorithms, and flex distribution.

mod sizing;

use super::{LayoutNode, LayoutTree, NodeState};
use crate::algorithm::{ArrangeCtx, LayoutAlgorithmRegistry, MeasureCtx};
use crate::solver::{FlexItemSpec64, FlexSolverScratch, solve_flex_water_filling_f64_with_scratch};
use crate::{Constraints, LayoutError, valid_extent};
use kpui_style::DisplayMode;
use kpui_text::TextBackend;
use kpui_types::{Px, ScaleFactor, Size};
use sizing::{make_flex_spec, resolve_child_axis, resolve_root_axis};

pub(super) struct AllocationContext<'a> {
    pub(super) scale_factor: ScaleFactor,
    pub(super) text_backend: Option<&'a dyn TextBackend>,
    pub(super) algorithms: &'a LayoutAlgorithmRegistry,
    pub(super) scratch: &'a mut FlexSolverScratch,
}

struct ChildAllocation {
    origin: [f64; 2],
    size: Size<Px>,
    available: Size<Px>,
}

impl ChildAllocation {
    /// Groups a canonical local origin with the assigned size and parent bounds.
    fn new(origin: [f64; 2], size: Size<Px>, available: Size<Px>) -> Self {
        Self {
            origin,
            size,
            available,
        }
    }
}

/// Resolves definite sizes top-down after pass 1 has established intrinsic widths.
pub(super) fn allocate_definite_sizes(
    tree: &LayoutTree,
    preorder: &[usize],
    states: &mut [NodeState],
    root_constraints: Constraints,
    context: &mut AllocationContext<'_>,
) -> Result<(), LayoutError> {
    let root = tree.root;
    states[root].constraints = Some(root_constraints);
    states[root].width = resolve_root_axis(
        tree.nodes[root].style.width(),
        states[root].min_width,
        states[root].max_width,
        root_constraints.min().width.0,
        root_constraints.max().width.0,
        None,
        true,
    )?;
    states[root].height = resolve_root_axis(
        tree.nodes[root].style.height(),
        states[root].min_height,
        states[root].max_height,
        root_constraints.min().height.0,
        root_constraints.max().height.0,
        Some(states[root].width),
        false,
    )?;
    for index in preorder.iter().copied() {
        allocate_children(index, &tree.nodes, states, context)?;
    }
    Ok(())
}

/// Allocates children according to the selected display mode without recursive traversal.
fn allocate_children(
    index: usize,
    nodes: &[LayoutNode],
    states: &mut [NodeState],
    context: &mut AllocationContext<'_>,
) -> Result<(), LayoutError> {
    let node = &nodes[index];
    let padding = node.style.padding();
    let reserves_gutter = node.style.display() == DisplayMode::Scroll
        && node.style.scroll_gutter() == kpui_style::ScrollGutterPolicy::Reserved;
    let gutter = if reserves_gutter {
        node.scrollbar_width.0
    } else {
        0.0
    };
    let inner_width = (states[index].width - padding.left.0 - padding.right.0 - gutter).max(0.0);
    let inner_height = (states[index].height - padding.top.0 - padding.bottom.0).max(0.0);
    if !valid_extent(inner_width) || !valid_extent(inner_height) {
        return Err(LayoutError::ConstraintViolation);
    }
    match node.style.display() {
        DisplayMode::FlexRow => allocate_flex_row(
            node,
            nodes,
            states,
            inner_width,
            inner_height,
            context.scratch,
        ),
        DisplayMode::FlexCol | DisplayMode::Scroll => allocate_flex_column(
            node,
            nodes,
            states,
            inner_width,
            inner_height,
            context.scratch,
        ),
        DisplayMode::Stack | DisplayMode::Overlay => {
            allocate_overlay(node, nodes, states, inner_width, inner_height, false)
        }
        DisplayMode::Absolute => {
            allocate_overlay(node, nodes, states, inner_width, inner_height, true)
        }
        DisplayMode::Custom(id) => {
            allocate_custom(node, states, inner_width, inner_height, context, id)
        }
        _ => Err(LayoutError::InvalidCustomOutput),
    }
}

/// Distributes row widths and resolves each child's cross-axis height.
fn allocate_flex_row(
    node: &LayoutNode,
    nodes: &[LayoutNode],
    states: &mut [NodeState],
    inner_width: f32,
    inner_height: f32,
    scratch: &mut FlexSolverScratch,
) -> Result<(), LayoutError> {
    let children = &node.children;
    let gap_total = f64::from(node.style.gap().0) * children.len().saturating_sub(1) as f64;
    let margin_total = children
        .iter()
        .map(|child| {
            let margin = nodes[*child].style.margin();
            f64::from(margin.left.0) + f64::from(margin.right.0)
        })
        .sum::<f64>();
    let target = (f64::from(inner_width) - gap_total - margin_total).max(0.0);
    let specs = flex_specs(children, nodes, states, true, inner_width)?;
    let mut widths = Vec::new();
    solve_flex_water_filling_f64_with_scratch(target, &specs, &mut widths, scratch)?;
    let padding = node.style.padding();
    let rtl = node.direction == crate::WritingDirection::RightToLeft;
    let mut cursor_x = if rtl {
        f64::from(padding.left.0) + f64::from(inner_width)
    } else {
        f64::from(padding.left.0)
    };
    for (position, (child, width)) in children.iter().zip(widths).enumerate() {
        let child_node = &nodes[*child];
        let margin = child_node.style.margin();
        let width_px = width as f32;
        let child_x = if rtl {
            cursor_x -= f64::from(margin.right.0) + f64::from(width_px);
            let origin = cursor_x;
            cursor_x -= f64::from(margin.left.0);
            origin
        } else {
            cursor_x += f64::from(margin.left.0);
            let origin = cursor_x;
            cursor_x += f64::from(width_px) + f64::from(margin.right.0);
            origin
        };
        let cross_available = (inner_height - margin.top.0 - margin.bottom.0).max(0.0);
        let child_height = resolve_child_axis(
            child_node.style.height(),
            states[*child].min_height,
            states[*child].max_height,
            cross_available,
            Some(width_px),
            false,
        )?;
        set_child(
            states,
            *child,
            ChildAllocation::new(
                [child_x, f64::from(padding.top.0) + f64::from(margin.top.0)],
                Size::new(Px(width_px), Px(child_height)),
                Size::new(Px(inner_width), Px(inner_height)),
            ),
        )?;
        states[*child].parent_observed = states[*child]
            .parent_observed
            .union(crate::LayoutDeps::RESOLVED_WIDTH)
            .union(crate::LayoutDeps::RESOLVED_HEIGHT);
        if position + 1 < children.len() {
            cursor_x += if rtl {
                -f64::from(node.style.gap().0)
            } else {
                f64::from(node.style.gap().0)
            };
        }
    }
    Ok(())
}

/// Distributes column heights and resolves each child's cross-axis width.
fn allocate_flex_column(
    node: &LayoutNode,
    nodes: &[LayoutNode],
    states: &mut [NodeState],
    inner_width: f32,
    inner_height: f32,
    scratch: &mut FlexSolverScratch,
) -> Result<(), LayoutError> {
    let children = &node.children;
    let gap_total = f64::from(node.style.gap().0) * children.len().saturating_sub(1) as f64;
    let margin_total = children
        .iter()
        .map(|child| {
            let margin = nodes[*child].style.margin();
            f64::from(margin.top.0) + f64::from(margin.bottom.0)
        })
        .sum::<f64>();
    let target = (f64::from(inner_height) - gap_total - margin_total).max(0.0);
    let specs = flex_specs(children, nodes, states, false, inner_height)?;
    let mut heights = Vec::new();
    solve_flex_water_filling_f64_with_scratch(target, &specs, &mut heights, scratch)?;
    let padding = node.style.padding();
    let mut cursor_y = f64::from(padding.top.0);
    for (position, (child, height)) in children.iter().zip(heights).enumerate() {
        let child_node = &nodes[*child];
        let margin = child_node.style.margin();
        cursor_y += f64::from(margin.top.0);
        let child_height = height as f32;
        let child_width = resolve_child_axis(
            child_node.style.width(),
            states[*child].min_width,
            states[*child].max_width,
            (inner_width - margin.left.0 - margin.right.0).max(0.0),
            Some(child_height),
            true,
        )?;
        set_child(
            states,
            *child,
            ChildAllocation::new(
                [
                    f64::from(padding.left.0) + f64::from(margin.left.0),
                    cursor_y,
                ],
                Size::new(Px(child_width), Px(child_height)),
                Size::new(Px(inner_width), Px(inner_height)),
            ),
        )?;
        states[*child].parent_observed = states[*child]
            .parent_observed
            .union(crate::LayoutDeps::RESOLVED_WIDTH)
            .union(crate::LayoutDeps::RESOLVED_HEIGHT);
        cursor_y += f64::from(child_height) + f64::from(margin.bottom.0);
        if position + 1 < children.len() {
            cursor_y += f64::from(node.style.gap().0);
        }
    }
    Ok(())
}

/// Sizes overlapping and absolute children in one parent content region.
fn allocate_overlay(
    node: &LayoutNode,
    nodes: &[LayoutNode],
    states: &mut [NodeState],
    inner_width: f32,
    inner_height: f32,
    absolute: bool,
) -> Result<(), LayoutError> {
    let padding = node.style.padding();
    for child in &node.children {
        let child_node = &nodes[*child];
        let margin = child_node.style.margin();
        let available_width = (inner_width - margin.left.0 - margin.right.0).max(0.0);
        let available_height = (inner_height - margin.top.0 - margin.bottom.0).max(0.0);
        let width = resolve_child_axis(
            child_node.style.width(),
            states[*child].min_width,
            states[*child].max_width,
            available_width,
            Some(available_height),
            true,
        )?;
        let height = resolve_child_axis(
            child_node.style.height(),
            states[*child].min_height,
            states[*child].max_height,
            available_height,
            Some(width),
            false,
        )?;
        let origin = if absolute {
            [
                f64::from(padding.left.0)
                    + f64::from(margin.left.0)
                    + f64::from(child_node.position.x.0),
                f64::from(padding.top.0)
                    + f64::from(margin.top.0)
                    + f64::from(child_node.position.y.0),
            ]
        } else {
            [
                f64::from(padding.left.0) + f64::from(margin.left.0),
                f64::from(padding.top.0) + f64::from(margin.top.0),
            ]
        };
        set_child(
            states,
            *child,
            ChildAllocation::new(
                origin,
                Size::new(Px(width), Px(height)),
                Size::new(Px(inner_width), Px(inner_height)),
            ),
        )?;
    }
    Ok(())
}

/// Measures and arranges one registered custom algorithm under the current parent bounds.
fn allocate_custom(
    node: &LayoutNode,
    states: &mut [NodeState],
    inner_width: f32,
    inner_height: f32,
    context: &mut AllocationContext<'_>,
    id: kpui_style::LayoutAlgoId,
) -> Result<(), LayoutError> {
    let algorithm = context
        .algorithms
        .get(id)
        .ok_or(LayoutError::InvalidCustomOutput)?;
    let children: Vec<_> = node
        .children
        .iter()
        .map(|child| Size::new(Px(states[*child].max_width), Px(states[*child].max_height)))
        .collect();
    let limits = Constraints::new(
        Size::new(Px(0.0), Px(0.0)),
        Size::new(Px(inner_width), Px(inner_height)),
    )?;
    let mut measure = match context.text_backend {
        Some(text_backend) => {
            MeasureCtx::engine_backed(&children, context.scale_factor, text_backend)
        }
        None => MeasureCtx::new(&children, context.scale_factor),
    };
    let measured = algorithm.measure(&mut measure, limits)?;
    if measured.size().width.0 > inner_width || measured.size().height.0 > inner_height {
        return Err(LayoutError::InvalidCustomOutput);
    }
    let mut arrange = ArrangeCtx::new(node.children.len(), context.scale_factor);
    algorithm.arrange(&mut arrange, Size::new(Px(inner_width), Px(inner_height)))?;
    if arrange.placements().iter().any(Option::is_none) {
        return Err(LayoutError::InvalidCustomOutput);
    }
    let mut fingerprint = node.custom_output;
    for dependency in measure.custom_dependencies() {
        fingerprint = fingerprint.rotate_left(5) ^ dependency;
    }
    for (position, child) in node.children.iter().copied().enumerate() {
        let rect = arrange.placements()[position].ok_or(LayoutError::InvalidCustomOutput)?;
        set_child(
            states,
            child,
            ChildAllocation::new(
                [f64::from(rect.origin.x.0), f64::from(rect.origin.y.0)],
                rect.size,
                Size::new(Px(inner_width), Px(inner_height)),
            ),
        )?;
        states[child].parent_observed = measure.recorded_deps();
        states[child].custom_output = fingerprint;
    }
    Ok(())
}

/// Creates normalized flex specifications for a parent main axis.
fn flex_specs(
    children: &[usize],
    nodes: &[LayoutNode],
    states: &[NodeState],
    width_axis: bool,
    main_available: f32,
) -> Result<Vec<FlexItemSpec64>, LayoutError> {
    let mut specs = Vec::with_capacity(children.len());
    for child in children {
        let state = &states[*child];
        let style = if width_axis {
            nodes[*child].style.width()
        } else {
            nodes[*child].style.height()
        };
        let (minimum, maximum, cross) = if width_axis {
            (state.min_width, state.max_width, state.max_height)
        } else {
            (state.min_height, state.max_height, state.max_width)
        };
        specs.push(make_flex_spec(
            style,
            minimum,
            maximum,
            main_available,
            cross,
            width_axis,
        )?);
    }
    Ok(specs)
}

/// Stores one child allocation and its parent-available constraint snapshot.
fn set_child(
    states: &mut [NodeState],
    child: usize,
    allocation: ChildAllocation,
) -> Result<(), LayoutError> {
    let ChildAllocation {
        origin,
        size,
        available,
    } = allocation;
    let coordinates = origin;
    if [size.width.0, size.height.0]
        .iter()
        .any(|value| !valid_extent(*value))
        || coordinates.iter().any(|value| {
            !value.is_finite() || value.abs() > f64::from(kpui_types::MAX_LAYOUT_EXTENT_PX)
        })
    {
        return Err(LayoutError::ConstraintViolation);
    }
    states[child].x = origin[0];
    states[child].y = origin[1];
    states[child].width = size.width.0;
    states[child].height = size.height.0;
    states[child].constraints = Some(Constraints::new(Size::new(Px(0.0), Px(0.0)), available)?);
    Ok(())
}
