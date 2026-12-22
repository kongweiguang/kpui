// @author kongweiguang

//! BiDi-aware caret conversion, multi-run hit testing, and discontinuous selection geometry.

use super::{
    CaretAffinity, CaretPosition, LineMetrics, ParagraphLayout, PositionedGlyph, TextRange,
    VisualCaret,
};
use crate::TextError;
use kpui_types::{Point, Px, Rect};

impl ParagraphLayout {
    /// Converts a logical cluster edge to its visual x coordinate using affinity at wraps and `BiDi` boundaries.
    pub fn logical_to_visual_caret(
        &self,
        position: CaretPosition,
    ) -> Result<VisualCaret, TextError> {
        self.validate_caret_offset(position.byte_offset())?;
        let line = self.line_for_position(position);
        let Some(line) = line else {
            return Ok(VisualCaret::new(position, Px(0.0)));
        };
        let mut candidates = Vec::new();
        for glyph in self.glyphs_on_line(line.line_index) {
            let (start, end, level) = self.glyph_cluster(glyph);
            let rtl = level % 2 == 1;
            if position.byte_offset() == start {
                candidates.push((
                    if rtl {
                        glyph.x.0 + glyph.advance.0
                    } else {
                        glyph.x.0
                    },
                    CaretAffinity::Downstream,
                ));
            }
            if position.byte_offset() == end {
                candidates.push((
                    if rtl {
                        glyph.x.0
                    } else {
                        glyph.x.0 + glyph.advance.0
                    },
                    CaretAffinity::Upstream,
                ));
            }
        }
        let x = candidates
            .iter()
            .find(|(_, affinity)| *affinity == position.affinity())
            .map(|(x, _)| *x)
            .or_else(|| candidates.first().map(|(x, _)| *x))
            .unwrap_or_else(|| {
                if position.byte_offset() <= line.range.start {
                    0.0
                } else {
                    line.advance_width.0
                }
            });
        Ok(VisualCaret::new(
            CaretPosition::new(position.byte_offset(), line.line_index, position.affinity()),
            Px(x),
        ))
    }

    /// Maps a visual line and x coordinate to the nearest grapheme boundary across all its runs.
    #[must_use]
    pub fn visual_to_logical_caret(&self, line_index: usize, x: Px) -> CaretPosition {
        let Some(line) = self.lines().get(line_index) else {
            return CaretPosition::default();
        };
        let mut nearest: Option<(f32, CaretPosition)> = None;
        for glyph in self.glyphs_on_line(line.line_index) {
            let (start, end, level) = self.glyph_cluster(glyph);
            let rtl = level % 2 == 1;
            let midpoint = glyph.x.0 + glyph.advance.0 * 0.5;
            let candidate = if (x.0 < midpoint) ^ rtl {
                CaretPosition::new(start, line.line_index, CaretAffinity::Downstream)
            } else {
                CaretPosition::new(end, line.line_index, CaretAffinity::Upstream)
            };
            let caret_x = self
                .logical_to_visual_caret(candidate)
                .map_or(midpoint, |caret| caret.x().0);
            let distance = (caret_x - x.0).abs();
            if nearest.is_none_or(|(best, _)| distance < best) {
                nearest = Some((distance, candidate));
            }
        }
        nearest.map(|(_, caret)| caret).unwrap_or_else(|| {
            let at_end = x.0 >= line.advance_width.0;
            CaretPosition::new(
                if at_end {
                    line.range.end
                } else {
                    line.range.start
                },
                line.line_index,
                if at_end {
                    CaretAffinity::Upstream
                } else {
                    CaretAffinity::Downstream
                },
            )
        })
    }

    /// Hit tests a paragraph-local point against every visual run on the selected line.
    #[must_use]
    pub fn hit_test_point(&self, point: Point<Px>) -> CaretPosition {
        let Some(line) = self.line_at_y(point.y.0) else {
            return CaretPosition::default();
        };
        self.visual_to_logical_caret(line.line_index as usize, point.x)
    }

    /// Computes a one-and-a-half pixel caret rectangle at the resolved visual location.
    pub fn caret_rect(&self, position: CaretPosition) -> Result<Rect<Px>, TextError> {
        let caret = self.logical_to_visual_caret(position)?;
        let line = self
            .lines()
            .get(caret.position().line_index() as usize)
            .or_else(|| self.lines().last());
        let Some(line) = line else {
            return Ok(Rect::from_xywh(0.0, 0.0, 1.5, 14.0));
        };
        Ok(Rect::from_xywh(
            caret.x().0,
            line.top_y.0,
            1.5,
            line.height.0,
        ))
    }

    /// Appends one rectangle per contiguous visual selection segment, preserving `BiDi` gaps.
    pub fn selection_rects(
        &self,
        range: TextRange,
        output: &mut Vec<Rect<Px>>,
    ) -> Result<(), TextError> {
        if range.start > range.end
            || range.end > self.text().len()
            || !self.text().is_char_boundary(range.start)
            || !self.text().is_char_boundary(range.end)
        {
            return Err(TextError::InvalidTextRange {
                start: range.start,
                end: range.end,
                len: self.text().len(),
            });
        }
        output.clear();
        if range.is_empty() {
            return Ok(());
        }
        for line in self.lines() {
            let mut intervals = Vec::new();
            for glyph in self.glyphs_on_line(line.line_index) {
                let (start, end, _) = self.glyph_cluster(glyph);
                if start < range.end && end > range.start {
                    let left = glyph.x.0.min(glyph.x.0 + glyph.advance.0);
                    let right = glyph.x.0.max(glyph.x.0 + glyph.advance.0);
                    intervals.push((left, right));
                }
            }
            intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
            append_merged_intervals(line, intervals, output);
        }
        Ok(())
    }

    /// Validates that a logical caret is inside text and aligned to an extended grapheme boundary.
    fn validate_caret_offset(&self, offset: usize) -> Result<(), TextError> {
        if offset > self.text().len()
            || !self.text().is_char_boundary(offset)
            || self
                .grapheme_boundaries()
                .binary_search(&(offset as u32))
                .is_err()
        {
            return Err(TextError::InvalidTextRange {
                start: offset,
                end: offset,
                len: self.text().len(),
            });
        }
        Ok(())
    }

    /// Selects the requested visual line, resolving a wrap boundary by caret affinity.
    fn line_for_position(&self, position: CaretPosition) -> Option<&LineMetrics> {
        let preferred = self
            .lines()
            .get(position.line_index() as usize)
            .filter(|line| {
                position.byte_offset() >= line.range.start
                    && position.byte_offset() <= line.range.end
            });
        preferred
            .or_else(|| {
                self.lines().iter().find(|line| {
                    position.byte_offset() > line.range.start
                        && position.byte_offset() < line.range.end
                })
            })
            .or_else(|| match position.affinity() {
                CaretAffinity::Upstream => self
                    .lines()
                    .iter()
                    .rev()
                    .find(|line| line.range.end == position.byte_offset()),
                CaretAffinity::Downstream => self
                    .lines()
                    .iter()
                    .find(|line| line.range.start == position.byte_offset()),
            })
            .or_else(|| self.lines().last())
    }

    /// Returns the visual line containing a y coordinate, clamping above and below the paragraph.
    fn line_at_y(&self, y: f32) -> Option<&LineMetrics> {
        self.lines()
            .iter()
            .find(|line| y >= line.top_y.0 && y < line.top_y.0 + line.height.0)
            .or_else(|| {
                if self.lines().first().is_some_and(|line| y < line.top_y.0) {
                    self.lines().first()
                } else {
                    self.lines().last()
                }
            })
    }

    /// Iterates glyphs from every run assigned to one visual line.
    fn glyphs_on_line(&self, line_index: u32) -> impl Iterator<Item = &PositionedGlyph> {
        self.runs()
            .iter()
            .filter(move |run| run.line_index() == line_index)
            .flat_map(|run| run.glyphs().iter())
    }

    /// Resolves a glyph's cluster end and corresponding `BiDi` embedding level.
    fn glyph_cluster(&self, glyph: &PositionedGlyph) -> (usize, usize, u8) {
        let start = glyph.byte_offset;
        let end = start
            .saturating_add(usize::from(glyph.char_byte_len))
            .min(self.text().len());
        let cluster_index = self
            .grapheme_boundaries()
            .partition_point(|boundary| (*boundary as usize) <= start)
            .saturating_sub(1);
        (
            start,
            end,
            self.bidi_levels().get(cluster_index).copied().unwrap_or(0),
        )
    }
}

impl VisualCaret {
    /// Creates an internal resolved caret value.
    pub(super) const fn new(position: CaretPosition, x: Px) -> Self {
        Self { position, x }
    }
}

/// Coalesces overlapping or adjacent visual intervals into output selection rectangles.
fn append_merged_intervals(
    line: &LineMetrics,
    intervals: Vec<(f32, f32)>,
    output: &mut Vec<Rect<Px>>,
) {
    let mut active: Option<(f32, f32)> = None;
    for (left, right) in intervals {
        match active {
            Some((start, end)) if left <= end + 0.01 => active = Some((start, end.max(right))),
            Some((start, end)) => {
                output.push(Rect::from_xywh(
                    start,
                    line.top_y.0,
                    end - start,
                    line.height.0,
                ));
                active = Some((left, right));
            }
            None => active = Some((left, right)),
        }
    }
    if let Some((start, end)) = active {
        output.push(Rect::from_xywh(
            start,
            line.top_y.0,
            end - start,
            line.height.0,
        ));
    }
}
