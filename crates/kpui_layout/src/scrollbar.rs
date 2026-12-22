// @author kongweiguang

//! Stateless one-remeasurement `AutoFirstPass` scrollbar policy and bounded custom feedback validation.

use crate::LayoutError;

/// Result of the full-width first pass and optional narrow second pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollbarResolution {
    /// Whether the vertical gutter is kept visible for this frame.
    pub visible: bool,
    /// Width available after applying the selected gutter state.
    pub content_width: f32,
    /// Content height from the result that was unconditionally selected.
    pub content_height: f32,
    /// Number of width measurements performed by this policy.
    pub measurement_count: u8,
}

/// Resolves `AutoFirstPass` from a full-width result and at most one narrow callback.
pub fn auto_first_pass<F>(
    full_width: f32,
    viewport_height: f32,
    gutter_width: f32,
    full_content_height: f32,
    remeasure_narrow: F,
) -> Result<ScrollbarResolution, LayoutError>
where
    F: FnOnce(f32) -> Result<f32, LayoutError>,
{
    if !valid(full_width)
        || !valid(viewport_height)
        || !valid(gutter_width)
        || !valid(full_content_height)
    {
        return Err(LayoutError::ConstraintViolation);
    }
    if full_content_height <= viewport_height {
        return Ok(ScrollbarResolution {
            visible: false,
            content_width: full_width,
            content_height: full_content_height,
            measurement_count: 1,
        });
    }
    let content_width = (full_width - gutter_width).max(0.0);
    let content_height = remeasure_narrow(content_width)?;
    if !valid(content_height) {
        return Err(LayoutError::ConstraintViolation);
    }
    Ok(ScrollbarResolution {
        visible: true,
        content_width,
        content_height,
        measurement_count: 2,
    })
}

/// Distinguishes custom visibility feedback exhaustion from deterministic `AutoFirstPass`.
pub fn validate_custom_scrollbar_rounds(rounds: u8) -> Result<(), LayoutError> {
    if rounds > 2 {
        Err(LayoutError::ScrollbarFeedbackExhausted)
    } else {
        Ok(())
    }
}

/// Checks non-negative finite layout extents before applying the feedback rule.
fn valid(value: f32) -> bool {
    (0.0..=kpui_types::MAX_LAYOUT_EXTENT_PX).contains(&value) && value.is_finite()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_first_pass_remeasures_once_and_keeps_the_second_result() {
        let mut calls = 0;
        let result = auto_first_pass(100.0, 40.0, 12.0, 60.0, |width| {
            calls += 1;
            assert_eq!(width, 88.0);
            Ok(20.0)
        })
        .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(result.content_height, 20.0);
        assert!(result.visible);
        assert_eq!(result.measurement_count, 2);
    }

    #[test]
    fn custom_feedback_has_a_distinct_kui011_failure() {
        assert_eq!(
            validate_custom_scrollbar_rounds(3),
            Err(LayoutError::ScrollbarFeedbackExhausted)
        );
    }
}
