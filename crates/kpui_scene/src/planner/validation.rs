// @author kongweiguang

//! Boundary validation for borrowed scene commits.

use super::error::SceneError;
use super::types::{SceneInput, ScenePrimitive};
use crate::retained::ClipRecord;

/// Validates all geometry and barrier positions before the store mutates.
pub(super) fn validate_input(input: &SceneInput<'_>) -> Result<(), SceneError> {
    if input.viewport.size.width.0 <= 0 || input.viewport.size.height.0 <= 0 {
        return Err(SceneError::InvalidViewport);
    }
    validate_barriers(input)?;
    for clip in input.clips.records() {
        validate_clip(*clip)?;
    }
    for item in input.items {
        if !item.bounds.is_valid() {
            return Err(SceneError::InvalidBounds);
        }
        if !input.transforms.contains(item.transform()) {
            return Err(SceneError::InvalidTransformId(item.transform()));
        }
        if !input.clips.contains(item.clip()) {
            return Err(SceneError::InvalidClipId(item.clip()));
        }
        validate_primitive(*item)?;
    }
    Ok(())
}

fn validate_barriers(input: &SceneInput<'_>) -> Result<(), SceneError> {
    for barrier in input.barriers {
        if barrier.before_item > input.items.len() || !barrier.op.is_hard_barrier() {
            return Err(SceneError::InvalidBarrier);
        }
    }
    if input
        .barriers
        .windows(2)
        .any(|pair| pair[0].before_item > pair[1].before_item)
    {
        return Err(SceneError::InvalidBarrier);
    }
    Ok(())
}

fn validate_clip(clip: ClipRecord) -> Result<(), SceneError> {
    let [x, y, width, height] = clip.bounds;
    let finite_nonempty = [x, y, width, height, x + width, y + height]
        .iter()
        .all(|value| value.is_finite())
        && width > 0.0
        && height > 0.0;
    let radii_valid = clip
        .corner_radii
        .iter()
        .all(|radius| radius.is_finite() && *radius >= 0.0);
    if finite_nonempty && radii_valid {
        Ok(())
    } else {
        Err(SceneError::InvalidBounds)
    }
}

fn validate_primitive(item: super::types::SceneItem) -> Result<(), SceneError> {
    match item.primitive {
        ScenePrimitive::Quad(quad) => {
            if !quad.opacity.is_finite() || !(0.0..=1.0).contains(&quad.opacity) {
                return Err(SceneError::InvalidOpacity);
            }
            if !quad.bounds.iter().all(|value| value.is_finite())
                || quad.bounds[2] <= 0.0
                || quad.bounds[3] <= 0.0
            {
                return Err(SceneError::InvalidBounds);
            }
            validate_q2(quad.corner_radii)?;
            validate_q2(quad.border_widths)?;
        }
        ScenePrimitive::Glyph(glyph) => {
            if !glyph.x.is_finite() || !glyph.y.is_finite() {
                return Err(SceneError::InvalidBounds);
            }
        }
        ScenePrimitive::Sprite(sprite) => {
            if !sprite.bounds.iter().all(|value| value.is_finite())
                || sprite.bounds[2] <= 0.0
                || sprite.bounds[3] <= 0.0
            {
                return Err(SceneError::InvalidBounds);
            }
        }
    }
    Ok(())
}

fn validate_q2(values: [f32; 4]) -> Result<(), SceneError> {
    if values
        .iter()
        .all(|value| value.is_finite() && *value >= 0.0)
    {
        Ok(())
    } else {
        Err(SceneError::InvalidBounds)
    }
}
