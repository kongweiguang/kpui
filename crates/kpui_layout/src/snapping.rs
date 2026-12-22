// @author kongweiguang

//! Cumulative f64 shared-edge snapping with explicit terminal-edge anchoring.

use crate::LayoutError;
use kpui_types::{DevicePx, GeometryError, Px, ScaleFactor};

/// Delegates to the authoritative scale-factor partition accumulator.
pub fn snap_partition_edges(
    scale_factor: ScaleFactor,
    start: Px,
    spans: &[Px],
    output: &mut Vec<DevicePx>,
) -> Result<(), LayoutError> {
    scale_factor
        .snap_partition_edges(start, spans, output)
        .map_err(map_geometry_error)
}

/// Snaps shared siblings and anchors the final edge to a finite parent terminal coordinate.
pub fn snap_partition_edges_anchored(
    scale_factor: ScaleFactor,
    start: Px,
    spans: &[Px],
    terminal: Px,
    output: &mut Vec<DevicePx>,
) -> Result<(), LayoutError> {
    if !terminal.0.is_finite() {
        return Err(LayoutError::ConstraintViolation);
    }
    snap_partition_edges(scale_factor, start, spans, output)?;
    let terminal_edge = scale_factor
        .snap_edge(f64::from(terminal.0))
        .map_err(map_geometry_error)?;
    let prior = output
        .get(output.len().saturating_sub(2))
        .copied()
        .unwrap_or(terminal_edge);
    if terminal_edge.0 < prior.0 {
        return Err(LayoutError::ConstraintViolation);
    }
    if let Some(last) = output.last_mut() {
        *last = terminal_edge;
    }
    Ok(())
}

/// Maps geometry conversion failures to the layout KUI002 boundary.
fn map_geometry_error(_error: GeometryError) -> LayoutError {
    LayoutError::ConstraintViolation
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_partition_and_negative_half_tie_share_edges() {
        let scale = ScaleFactor::new(1.25).unwrap();
        let mut edges = Vec::new();
        snap_partition_edges(scale, Px(0.7), &[Px(0.5), Px(0.8)], &mut edges).unwrap();
        assert_eq!(edges[1], scale.snap_edge(f64::from(0.7_f32) + 0.5).unwrap());
        assert_eq!(
            ScaleFactor::STANDARD_1X.snap_edge(-0.5).unwrap(),
            DevicePx(0)
        );
    }

    #[test]
    fn randomized_partitions_anchor_the_parent_terminal_for_six_scales() {
        let scales = [1.0, 1.25, 1.5, 1.75, 2.0, 2.25];
        for scale_value in scales {
            let scale = ScaleFactor::new(scale_value).unwrap();
            for sibling_count in 2..=100 {
                let start = if sibling_count % 2 == 0 { -0.5 } else { 0.7 };
                let mut seed = sibling_count as u64 ^ scale_value.to_bits();
                let mut spans = Vec::with_capacity(sibling_count);
                let mut total = 0.0_f64;
                for _ in 0..sibling_count {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    let span = ((seed % 2_000) + 1) as f32 / 137.0;
                    spans.push(Px(span));
                    total += f64::from(span);
                }
                let terminal = Px((f64::from(start) + total) as f32);
                let mut edges = Vec::new();
                snap_partition_edges_anchored(scale, Px(start), &spans, terminal, &mut edges)
                    .unwrap();
                assert_eq!(edges.len(), sibling_count + 1);
                assert_eq!(
                    edges.last().copied(),
                    Some(scale.snap_edge(f64::from(terminal.0)).unwrap())
                );
                assert!(edges.windows(2).all(|pair| pair[0].0 <= pair[1].0));
            }
        }
    }
}
