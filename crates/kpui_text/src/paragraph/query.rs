// @author kongweiguang

//! Checked invariant validation for `ParagraphLayout`, plus multi-run hit-testing, caret rect lookup, and selection geometry queries.

use super::{
    CaretAffinity, CaretPosition, LineMetrics, ParagraphLayout, PositionedGlyphRun, TextRange,
};
use crate::{ParagraphMetrics, TextError};
use kpui_types::{Point, Px, Rect};

impl ParagraphLayout {
    /// Scans **all** glyph runs on the target visual line for a paragraph-local point and returns the closest valid UTF-8 char-boundary caret position (fixes `P1-06` multi-run hit truncation).
    #[must_use]
    pub fn hit_test_point(&self, point: Point<Px>) -> CaretPosition {
        let Some(first_line) = self.lines.first() else {
            return CaretPosition::default();
        };
        let target_line = if point.y.0 <= first_line.top_y.0 {
            first_line
        } else {
            self.lines
                .iter()
                .find(|l| point.y.0 < l.top_y.0 + l.height.0)
                .or_else(|| self.lines.last())
                .unwrap_or(first_line)
        };

        let mut nearest_after: Option<(f32, usize)> = None;
        for run in self
            .runs
            .iter()
            .filter(|r| r.line_index() == target_line.line_index)
        {
            for g in run.glyphs() {
                let g_right = g.x.0 + g.advance.0;
                if point.x.0 >= g.x.0 && point.x.0 < g_right {
                    let mid_x = g.x.0 + g.advance.0 * 0.5;
                    return if point.x.0 < mid_x {
                        CaretPosition {
                            byte_offset: g.byte_offset,
                            line_index: target_line.line_index,
                            affinity: CaretAffinity::Downstream,
                        }
                    } else {
                        CaretPosition {
                            byte_offset: g.byte_offset + usize::from(g.char_byte_len),
                            line_index: target_line.line_index,
                            affinity: CaretAffinity::Upstream,
                        }
                    };
                }
                if point.x.0 < g.x.0 && nearest_after.is_none_or(|(best_x, _)| g.x.0 < best_x) {
                    nearest_after = Some((g.x.0, g.byte_offset));
                }
            }
        }
        if let Some((_, offset)) = nearest_after {
            return CaretPosition {
                byte_offset: offset,
                line_index: target_line.line_index,
                affinity: CaretAffinity::Downstream,
            };
        }
        CaretPosition {
            byte_offset: target_line.range.end,
            line_index: target_line.line_index,
            affinity: CaretAffinity::Upstream,
        }
    }

    /// Computes the vertical caret rect for `CaretPosition` (scans all glyph runs on that visual line to support multi-span styled lines).
    pub fn caret_rect(&self, position: CaretPosition) -> Result<Rect<Px>, TextError> {
        if position.byte_offset > self.text.len()
            || !self.text.is_char_boundary(position.byte_offset)
        {
            return Err(TextError::InvalidTextRange {
                start: position.byte_offset,
                end: position.byte_offset,
                len: self.text.len(),
            });
        }
        let line = self
            .lines
            .get(position.line_index as usize)
            .or_else(|| {
                self.lines.iter().find(|l| {
                    position.byte_offset >= l.range.start && position.byte_offset <= l.range.end
                })
            })
            .or_else(|| self.lines.last());

        let Some(line) = line else {
            return Ok(Rect::from_xywh(0.0, 0.0, 1.0, 14.0));
        };

        let mut caret_x = line.advance_width.0;
        if position.byte_offset <= line.range.start {
            caret_x = 0.0;
        } else {
            'runs: for run in self
                .runs
                .iter()
                .filter(|r| r.line_index() == line.line_index)
            {
                for g in run.glyphs() {
                    if g.byte_offset == position.byte_offset {
                        caret_x = g.x.0;
                        break 'runs;
                    }
                    let g_end = g.byte_offset + usize::from(g.char_byte_len);
                    if g_end == position.byte_offset {
                        caret_x = g.x.0 + g.advance.0;
                    }
                }
            }
        }
        Ok(Rect::from_xywh(caret_x, line.top_y.0, 1.5, line.height.0))
    }

    /// Splits a cross-line UTF-8 selection range into per-line highlight rects appended to `output` (avoids allocating a temporary return `Vec`).
    pub fn selection_rects(
        &self,
        range: TextRange,
        output: &mut Vec<Rect<Px>>,
    ) -> Result<(), TextError> {
        if range.start > range.end
            || range.end > self.text.len()
            || !self.text.is_char_boundary(range.start)
            || !self.text.is_char_boundary(range.end)
        {
            return Err(TextError::InvalidTextRange {
                start: range.start,
                end: range.end,
                len: self.text.len(),
            });
        }
        output.clear();
        if range.is_empty() {
            return Ok(());
        }
        for line in &self.lines {
            let seg_start = range.start.max(line.range.start);
            let seg_end = range.end.min(line.range.end);
            if seg_start >= seg_end {
                continue;
            }
            let start_rect = self.caret_rect(CaretPosition {
                byte_offset: seg_start,
                line_index: line.line_index,
                affinity: CaretAffinity::Downstream,
            })?;
            let end_rect = self.caret_rect(CaretPosition {
                byte_offset: seg_end,
                line_index: line.line_index,
                affinity: CaretAffinity::Upstream,
            })?;
            let w = (end_rect.origin.x.0 - start_rect.origin.x.0).max(0.0);
            output.push(Rect::from_xywh(
                start_rect.origin.x.0,
                line.top_y.0,
                w,
                line.height.0,
            ));
        }
        Ok(())
    }
}

pub(super) fn validate_layout_parts(
    text: &str,
    metrics: &ParagraphMetrics,
    lines: &[LineMetrics],
    runs: &[PositionedGlyphRun],
) -> Result<(), TextError> {
    let adv = metrics.advance_bounds();
    if lines.is_empty()
        || metrics.line_count() as usize != lines.len()
        || !adv.width.0.is_finite()
        || !adv.height.0.is_finite()
        || adv.width.0 < 0.0
        || adv.height.0 < 0.0
        || !metrics.ink_bounds().is_valid_finite()
        || !metrics.first_baseline().0.is_finite()
        || !metrics.last_baseline().0.is_finite()
    {
        return Err(TextError::InvalidLayoutMetrics);
    }
    let text_len = text.len();
    for (idx, line) in lines.iter().enumerate() {
        validate_single_line(idx, line, lines.len(), text, text_len)?;
    }
    for run in runs {
        validate_single_run(run, lines.len(), text, text_len)?;
    }
    Ok(())
}

fn validate_single_line(
    idx: usize,
    line: &LineMetrics,
    line_count: usize,
    text: &str,
    text_len: usize,
) -> Result<(), TextError> {
    if line.line_index as usize != idx {
        return Err(TextError::InvalidLineIndex {
            line_index: line.line_index,
            line_count,
        });
    }
    if line.range.start > line.range.end
        || line.range.end > text_len
        || !text.is_char_boundary(line.range.start)
        || !text.is_char_boundary(line.range.end)
    {
        return Err(TextError::InvalidTextRange {
            start: line.range.start,
            end: line.range.end,
            len: text_len,
        });
    }
    if !line.top_y.0.is_finite()
        || !line.height.0.is_finite()
        || line.height.0 < 0.0
        || !line.baseline_y.0.is_finite()
        || !line.advance_width.0.is_finite()
        || line.advance_width.0 < 0.0
        || !line.ink_bounds.is_valid_finite()
    {
        return Err(TextError::InvalidLayoutMetrics);
    }
    Ok(())
}

fn validate_single_run(
    run: &PositionedGlyphRun,
    line_count: usize,
    text: &str,
    text_len: usize,
) -> Result<(), TextError> {
    if (run.line_index() as usize) >= line_count {
        return Err(TextError::InvalidLineIndex {
            line_index: run.line_index(),
            line_count,
        });
    }
    let s = run.style();
    if !s.font_size().0.is_finite()
        || s.font_size().0 <= 0.0
        || !s.line_height_factor().is_finite()
        || s.line_height_factor() <= 0.0
    {
        return Err(TextError::InvalidFontSize);
    }
    for g in run.glyphs() {
        let g_end = g
            .byte_offset
            .checked_add(usize::from(g.char_byte_len))
            .ok_or(TextError::InvalidTextRange {
                start: g.byte_offset,
                end: usize::MAX,
                len: text_len,
            })?;
        if g_end > text_len
            || !text.is_char_boundary(g.byte_offset)
            || !text.is_char_boundary(g_end)
        {
            return Err(TextError::InvalidTextRange {
                start: g.byte_offset,
                end: g_end,
                len: text_len,
            });
        }
        if !g.x.0.is_finite()
            || !g.baseline_y.0.is_finite()
            || !g.advance.0.is_finite()
            || g.advance.0 < 0.0
            || !g.ink_rect.is_valid_finite()
        {
            return Err(TextError::InvalidLayoutMetrics);
        }
    }
    Ok(())
}
