// @author kongweiguang

//! Validated retained vector path builders and grid configuration.

use kpui_render::CanvasError;
use kpui_types::{Color, Point, Px, Rect};

/// One retained path operation in content-space coordinates.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathSegment {
    /// Starts a new subpath at the supplied point.
    MoveTo(Point<Px>),
    /// Adds a straight segment to the supplied point.
    LineTo(Point<Px>),
    /// Adds a cubic Bézier segment from the current point through two controls.
    CubicTo {
        /// First Bézier control point.
        c1: Point<Px>,
        /// Second Bézier control point.
        c2: Point<Px>,
        /// Bézier endpoint.
        to: Point<Px>,
    },
    /// Adds a circular mark with a non-negative radius.
    Dot {
        /// Circle center.
        center: Point<Px>,
        /// Circle radius in content pixels.
        radius: Px,
    },
    /// Closes the active subpath back to its start.
    Close,
}

/// A validated collection of retained path segments and paint attributes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CanvasPath {
    segments: Vec<PathSegment>,
    stroke: Option<(Color, Px)>,
    fill: Option<Color>,
    z_order: i32,
}

impl CanvasPath {
    /// Creates an empty path with no fill or stroke.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            segments: Vec::new(),
            stroke: None,
            fill: None,
            z_order: 0,
        }
    }

    /// Appends a finite subpath start point.
    pub fn move_to(self, point: Point<Px>) -> Result<Self, CanvasError> {
        self.push_segment(PathSegment::MoveTo(point))
    }

    /// Appends a finite straight-segment endpoint.
    pub fn line_to(self, point: Point<Px>) -> Result<Self, CanvasError> {
        self.push_segment(PathSegment::LineTo(point))
    }

    /// Appends a cubic segment after validating all three supplied points.
    pub fn cubic_to(
        self,
        c1: Point<Px>,
        c2: Point<Px>,
        to: Point<Px>,
    ) -> Result<Self, CanvasError> {
        self.push_segment(PathSegment::CubicTo { c1, c2, to })
    }

    /// Appends a dot with a finite non-negative radius.
    pub fn dot(self, center: Point<Px>, radius: Px) -> Result<Self, CanvasError> {
        if !radius.0.is_finite() || radius.0 < 0.0 {
            return Err(CanvasError::NonFiniteGeometry);
        }
        self.push_segment(PathSegment::Dot { center, radius })
    }

    /// Closes the active subpath.
    pub fn close(self) -> Result<Self, CanvasError> {
        self.push_segment(PathSegment::Close)
    }

    /// Sets the stroke color and finite non-negative stroke width.
    pub fn with_stroke(mut self, color: Color, width: Px) -> Result<Self, CanvasError> {
        if !width.0.is_finite() || width.0 < 0.0 {
            return Err(CanvasError::InvalidStrokeWidth);
        }
        self.stroke = Some((color, width));
        if self.vertex_count() > 0 && self.bounds().is_none() {
            return Err(CanvasError::NonFiniteGeometry);
        }
        Ok(self)
    }

    /// Sets the fill color used by the retained path.
    #[must_use]
    pub const fn with_fill(mut self, color: Color) -> Self {
        self.fill = Some(color);
        self
    }

    /// Sets painter order; larger values are painted and picked above smaller values.
    #[must_use]
    pub const fn with_layer(mut self, z_order: i32) -> Self {
        self.z_order = z_order;
        self
    }

    /// Returns the conservative content-space bounds including dots and half-stroke padding.
    #[must_use]
    pub fn bounds(&self) -> Option<Rect<Px>> {
        let mut bounds = BoundsAccumulator::default();
        for segment in &self.segments {
            match *segment {
                PathSegment::MoveTo(point) | PathSegment::LineTo(point) => {
                    bounds.include_point(point);
                }
                PathSegment::CubicTo { c1, c2, to } => {
                    bounds.include_point(c1);
                    bounds.include_point(c2);
                    bounds.include_point(to);
                }
                PathSegment::Dot { center, radius } => {
                    bounds.include_circle(center, radius);
                }
                PathSegment::Close => {}
            }
        }
        let (min_x, min_y, max_x, max_y) = bounds.finish()?;
        let padding = self
            .stroke
            .map_or(0.0, |(_, width)| f64::from(width.0) * 0.5);
        rect_from_bounds(
            min_x - padding,
            min_y - padding,
            max_x + padding,
            max_y + padding,
        )
    }

    /// Returns the number of stored coordinate vertices, including Bézier controls.
    #[must_use]
    pub fn vertex_count(&self) -> usize {
        self.segments
            .iter()
            .map(|segment| match segment {
                PathSegment::MoveTo(_) | PathSegment::LineTo(_) | PathSegment::Dot { .. } => 1,
                PathSegment::CubicTo { .. } => 3,
                PathSegment::Close => 0,
            })
            .sum()
    }

    /// Returns the retained segment slice.
    #[must_use]
    pub fn segments(&self) -> &[PathSegment] {
        &self.segments
    }

    /// Returns the optional stroke color and width.
    #[must_use]
    pub const fn stroke(&self) -> Option<(Color, Px)> {
        self.stroke
    }

    /// Returns the optional fill color.
    #[must_use]
    pub const fn fill(&self) -> Option<Color> {
        self.fill
    }

    /// Returns the painter-order layer.
    #[must_use]
    pub const fn z_order(&self) -> i32 {
        self.z_order
    }

    /// Revalidates the bounds before a path enters retained storage.
    pub(crate) fn validate(&self) -> Result<(), CanvasError> {
        if self.vertex_count() > 0 && self.bounds().is_none() {
            return Err(CanvasError::NonFiniteGeometry);
        }
        Ok(())
    }

    /// Appends a segment only when every stored coordinate and derived bound is finite.
    fn push_segment(mut self, segment: PathSegment) -> Result<Self, CanvasError> {
        if !segment_points_are_finite(segment) {
            return Err(CanvasError::NonFiniteGeometry);
        }
        self.segments.push(segment);
        if self.bounds().is_none() {
            return Err(CanvasError::NonFiniteGeometry);
        }
        Ok(self)
    }
}

/// Grid spacing and line style retained by a canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridSpec {
    spacing: Px,
    color: Color,
    stroke_width: Px,
    major_interval: Option<u32>,
}

impl GridSpec {
    /// Creates a grid after validating positive spacing and a finite non-negative stroke width.
    pub fn new(spacing: Px, color: Color, stroke_width: Px) -> Result<Self, CanvasError> {
        if !spacing.0.is_finite() || spacing.0 <= 0.0 {
            return Err(CanvasError::NonFiniteGeometry);
        }
        if !stroke_width.0.is_finite() || stroke_width.0 < 0.0 {
            return Err(CanvasError::InvalidStrokeWidth);
        }
        Ok(Self {
            spacing,
            color,
            stroke_width,
            major_interval: None,
        })
    }

    /// Sets the optional major-line interval; zero is rejected as invalid geometry.
    pub fn with_major_interval(mut self, interval: Option<u32>) -> Result<Self, CanvasError> {
        if interval == Some(0) {
            return Err(CanvasError::NonFiniteGeometry);
        }
        self.major_interval = interval;
        Ok(self)
    }

    /// Returns grid spacing in content pixels.
    #[must_use]
    pub const fn spacing(&self) -> Px {
        self.spacing
    }

    /// Returns the grid line color.
    #[must_use]
    pub const fn color(&self) -> Color {
        self.color
    }

    /// Returns the minor grid stroke width.
    #[must_use]
    pub const fn stroke_width(&self) -> Px {
        self.stroke_width
    }

    /// Returns the optional interval between visually emphasized grid lines.
    #[must_use]
    pub const fn major_interval(&self) -> Option<u32> {
        self.major_interval
    }
}

/// Accumulates finite point and circle extrema in wider arithmetic.
#[derive(Default)]
struct BoundsAccumulator {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
    has_point: bool,
}

impl BoundsAccumulator {
    /// Adds one finite point to the current extrema.
    fn include_point(&mut self, point: Point<Px>) {
        self.include_xy(f64::from(point.x.0), f64::from(point.y.0));
    }

    /// Adds one wide coordinate pair without narrowing circle arithmetic.
    fn include_xy(&mut self, x: f64, y: f64) {
        if self.has_point {
            self.min_x = self.min_x.min(x);
            self.min_y = self.min_y.min(y);
            self.max_x = self.max_x.max(x);
            self.max_y = self.max_y.max(y);
        } else {
            self.min_x = x;
            self.min_y = y;
            self.max_x = x;
            self.max_y = y;
            self.has_point = true;
        }
    }

    /// Adds the exact axis-aligned extrema of a circle.
    fn include_circle(&mut self, center: Point<Px>, radius: Px) {
        let x = f64::from(center.x.0);
        let y = f64::from(center.y.0);
        let radius = f64::from(radius.0);
        self.include_xy(x - radius, y);
        self.include_xy(x + radius, y);
        self.include_xy(x, y - radius);
        self.include_xy(x, y + radius);
    }

    /// Returns accumulated bounds when at least one coordinate was stored.
    fn finish(&self) -> Option<(f64, f64, f64, f64)> {
        self.has_point
            .then_some((self.min_x, self.min_y, self.max_x, self.max_y))
    }
}

/// Checks all coordinates carried by one segment.
fn segment_points_are_finite(segment: PathSegment) -> bool {
    match segment {
        PathSegment::MoveTo(point) | PathSegment::LineTo(point) => point_is_finite(point),
        PathSegment::CubicTo { c1, c2, to } => {
            point_is_finite(c1) && point_is_finite(c2) && point_is_finite(to)
        }
        PathSegment::Dot { center, radius } => point_is_finite(center) && radius.0.is_finite(),
        PathSegment::Close => true,
    }
}

/// Checks both point coordinates for finite geometry.
fn point_is_finite(point: Point<Px>) -> bool {
    point.x.0.is_finite() && point.y.0.is_finite()
}

/// Converts wide extrema to an outward-rounded finite rectangle.
fn rect_from_bounds(min_x: f64, min_y: f64, max_x: f64, max_y: f64) -> Option<Rect<Px>> {
    if ![min_x, min_y, max_x, max_y]
        .iter()
        .all(|value| value.is_finite())
    {
        return None;
    }
    let origin_x = round_down(min_x)?;
    let origin_y = round_down(min_y)?;
    let mut width = round_up(max_x - f64::from(origin_x))?;
    let mut height = round_up(max_y - f64::from(origin_y))?;
    while f64::from(origin_x + width) < max_x {
        width = width.next_up();
        if !width.is_finite() {
            return None;
        }
    }
    while f64::from(origin_y + height) < max_y {
        height = height.next_up();
        if !height.is_finite() {
            return None;
        }
    }
    let rect = Rect::from_xywh(origin_x, origin_y, width, height);
    rect.is_valid_finite().then_some(rect)
}

/// Rounds a finite lower edge toward negative infinity.
fn round_down(value: f64) -> Option<f32> {
    let mut rounded = value as f32;
    if !rounded.is_finite() {
        return None;
    }
    if f64::from(rounded) > value {
        rounded = rounded.next_down();
    }
    rounded.is_finite().then_some(rounded)
}

/// Rounds a finite non-negative extent toward positive infinity.
fn round_up(value: f64) -> Option<f32> {
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    let mut rounded = value as f32;
    if !rounded.is_finite() {
        return None;
    }
    if f64::from(rounded) < value {
        rounded = rounded.next_up();
    }
    rounded.is_finite().then_some(rounded)
}
