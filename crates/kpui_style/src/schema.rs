// @author kongweiguang

//! Layout geometry and base paint style definitions (`LayoutStyle` and `PaintStyle`).

use crate::palette::ColorVal;
use crate::shadow::Elevation;
use kpui_types::{Color, Corners, Edges, Px};

/// Handle for a custom layout algorithm registered in `kpui_layout` (2 bytes).
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct LayoutAlgoId(pub u16);

/// Container layout arrangement mode.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum JustifyContent {
    /// Packs items at the main-axis start edge.
    #[default]
    Start,
    /// Packs items at the main-axis end edge.
    End,
    /// Centers the packed items along the main axis.
    Center,
    /// Adds equal space between adjacent items when at least two items exist.
    SpaceBetween,
    /// Adds equal outer half-spaces and equal full spaces between items.
    SpaceAround,
    /// Adds equal spaces before, between, and after items.
    SpaceEvenly,
}

/// Cross-axis alignment policy for flex containers.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AlignItems {
    /// Aligns children at the cross-axis start edge.
    Start,
    /// Aligns children at the cross-axis end edge.
    End,
    /// Centers children along the cross axis.
    Center,
    /// Expands auto-sized children to the available cross-axis span.
    #[default]
    Stretch,
    /// Aligns first text baselines in horizontal flex rows; columns use start alignment.
    Baseline,
}

/// Container layout arrangement mode.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DisplayMode {
    /// Horizontal flex flow layout (default).
    #[default]
    FlexRow,
    /// Vertical flex flow layout.
    FlexCol,
    /// Z-axis stacked alignment container.
    Stack,
    /// Parent-local absolute positioning removed from normal flow.
    Absolute,
    /// Overlay container whose children are positioned over the same content region.
    Overlay,
    /// Viewport-clipped scrolling container.
    Scroll,
    /// Custom solver registered via the open `LayoutAlgorithm` extension point.
    Custom(LayoutAlgoId),
}

/// Per-axis sizing constraint vocabulary supporting fixed, percent, intrinsic fit, min/max clamping, flex grow, and aspect ratio.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Sizing {
    /// Exact logical pixel size.
    Fixed(Px),
    /// Percentage of available parent space (e.g., `0.5` for `50%`).
    Percent(f32),
    /// Fits intrinsic child content size (default).
    #[default]
    FitContent,
    /// Fits content clamped to the closed interval `min..=max`.
    MinMax { min: Px, max: Px },
    /// Participates in water-filling free space distribution by `weight`, with optional `min` / `max` freeze bounds.
    Grow {
        weight: f32,
        min: Option<Px>,
        max: Option<Px>,
    },
    /// Derives this axis size from the resolved cross axis using ratio `width / height`.
    AspectRatio(f32),
}

/// Scrollbar gutter reservation policy (prevents oscillation between horizontal width and vertical wrapping).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ScrollGutterPolicy {
    /// Always reserves the physical scrollbar gutter to prevent layout shift as content grows or shrinks (default).
    #[default]
    Reserved,
    /// Draws a floating translucent scrollbar over content without taking layout width.
    Overlay,
    /// Measures without a gutter first and re-measures at most once with a gutter on overflow (bounded feedback).
    AutoFirstPass,
}

/// Layout geometry style snapshot (Seam Builder pattern: private fields, `with_*` builders, and read-only getters).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LayoutStyle {
    display: DisplayMode,
    width: Sizing,
    height: Sizing,
    padding: Edges<Px>,
    margin: Edges<Px>,
    gap: Px,
    scroll_gutter: ScrollGutterPolicy,
    justify_content: JustifyContent,
    align_items: AlignItems,
}

impl LayoutStyle {
    /// Constructs the default horizontal content-fitting layout style.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            display: DisplayMode::FlexRow,
            width: Sizing::FitContent,
            height: Sizing::FitContent,
            padding: Edges::all(Px(0.0)),
            margin: Edges::all(Px(0.0)),
            gap: Px(0.0),
            scroll_gutter: ScrollGutterPolicy::Reserved,
            justify_content: JustifyContent::Start,
            align_items: AlignItems::Stretch,
        }
    }

    /// Sets the container display mode.
    #[must_use]
    pub const fn with_display(mut self, display: DisplayMode) -> Self {
        self.display = display;
        self
    }

    /// Sets the horizontal sizing constraint.
    #[must_use]
    pub const fn with_width(mut self, width: Sizing) -> Self {
        self.width = width;
        self
    }

    /// Sets the vertical sizing constraint.
    #[must_use]
    pub const fn with_height(mut self, height: Sizing) -> Self {
        self.height = height;
        self
    }

    /// Sets inner padding.
    #[must_use]
    pub const fn with_padding(mut self, padding: Edges<Px>) -> Self {
        self.padding = padding;
        self
    }

    /// Sets outer margin.
    #[must_use]
    pub const fn with_margin(mut self, margin: Edges<Px>) -> Self {
        self.margin = margin;
        self
    }

    /// Sets spacing between adjacent children along the main/cross axis.
    #[must_use]
    pub const fn with_gap(mut self, gap: Px) -> Self {
        self.gap = gap;
        self
    }

    /// Sets the scrollbar gutter policy.
    #[must_use]
    pub const fn with_scroll_gutter(mut self, policy: ScrollGutterPolicy) -> Self {
        self.scroll_gutter = policy;
        self
    }

    /// Sets the main-axis free-space distribution policy.
    #[must_use]
    pub const fn with_justify_content(mut self, justify_content: JustifyContent) -> Self {
        self.justify_content = justify_content;
        self
    }

    /// Sets the cross-axis alignment policy.
    #[must_use]
    pub const fn with_align_items(mut self, align_items: AlignItems) -> Self {
        self.align_items = align_items;
        self
    }

    /// Returns the display mode.
    #[must_use]
    pub const fn display(&self) -> DisplayMode {
        self.display
    }

    /// Returns the width constraint.
    #[must_use]
    pub const fn width(&self) -> Sizing {
        self.width
    }

    /// Returns the height constraint.
    #[must_use]
    pub const fn height(&self) -> Sizing {
        self.height
    }

    /// Returns inner padding.
    #[must_use]
    pub const fn padding(&self) -> Edges<Px> {
        self.padding
    }

    /// Returns outer margin.
    #[must_use]
    pub const fn margin(&self) -> Edges<Px> {
        self.margin
    }

    /// Returns child spacing.
    #[must_use]
    pub const fn gap(&self) -> Px {
        self.gap
    }

    /// Returns the scrollbar gutter policy.
    #[must_use]
    pub const fn scroll_gutter(&self) -> ScrollGutterPolicy {
        self.scroll_gutter
    }

    /// Returns the main-axis free-space distribution policy.
    #[must_use]
    pub const fn justify_content(&self) -> JustifyContent {
        self.justify_content
    }

    /// Returns the cross-axis alignment policy.
    #[must_use]
    pub const fn align_items(&self) -> AlignItems {
        self.align_items
    }
}

/// Visual paint and font-size style snapshot (encapsulated via Seam Builder pattern).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaintStyle {
    pub(crate) background: ColorVal,
    pub(crate) foreground: ColorVal,
    pub(crate) border_color: ColorVal,
    pub(crate) border_widths: Edges<Px>,
    pub(crate) corner_radii: Corners<Px>,
    pub(crate) font_size: Px,
    pub(crate) opacity: f32,
    pub(crate) background_bottom: ColorVal,
    pub(crate) elevation: Elevation,
}

impl Default for PaintStyle {
    fn default() -> Self {
        Self::new()
    }
}

impl PaintStyle {
    /// Constructs a base paint style with transparent background, 14px font size, and opacity `1.0`.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            background: ColorVal::TRANSPARENT,
            foreground: ColorVal::Literal(Color::WHITE),
            border_color: ColorVal::TRANSPARENT,
            border_widths: Edges::all(Px(0.0)),
            corner_radii: Corners::all(Px(0.0)),
            font_size: Px(14.0),
            opacity: 1.0,
            background_bottom: ColorVal::TRANSPARENT,
            elevation: Elevation::Flat,
        }
    }

    /// Sets a solid background color, clearing any previous gradient.
    #[must_use]
    pub const fn with_background(mut self, background: ColorVal) -> Self {
        self.background = background;
        self.background_bottom = background;
        self
    }

    /// Sets top and bottom colors using the two existing quad color channels.
    #[must_use]
    pub const fn with_vertical_gradient(mut self, top: ColorVal, bottom: ColorVal) -> Self {
        self.background = top;
        self.background_bottom = bottom;
        self
    }

    /// Sets the semantic elevation token resolved by the active theme.
    #[must_use]
    pub const fn with_elevation(mut self, elevation: Elevation) -> Self {
        self.elevation = elevation;
        self
    }

    /// Sets the foreground/text color value.
    #[must_use]
    pub const fn with_foreground(mut self, foreground: ColorVal) -> Self {
        self.foreground = foreground;
        self
    }

    /// Sets the border color value.
    #[must_use]
    pub const fn with_border_color(mut self, border_color: ColorVal) -> Self {
        self.border_color = border_color;
        self
    }

    /// Sets border widths for all four edges.
    #[must_use]
    pub const fn with_border_widths(mut self, border_widths: Edges<Px>) -> Self {
        self.border_widths = border_widths;
        self
    }

    /// Sets corner radii for all four corners.
    #[must_use]
    pub const fn with_corner_radii(mut self, corner_radii: Corners<Px>) -> Self {
        self.corner_radii = corner_radii;
        self
    }

    /// Sets logical text font size (must be `> 0.0`).
    #[must_use]
    pub const fn with_font_size(mut self, font_size: Px) -> Self {
        self.font_size = font_size;
        self
    }

    /// Sets node opacity (`0.0..=1.0`).
    #[must_use]
    pub const fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    /// Returns the background color descriptor used at the top edge.
    #[must_use]
    pub const fn background(&self) -> ColorVal {
        self.background
    }

    /// Returns the background color descriptor used at the bottom edge.
    #[must_use]
    pub const fn background_bottom(&self) -> ColorVal {
        self.background_bottom
    }

    /// Returns the semantic elevation token.
    #[must_use]
    pub const fn elevation(&self) -> Elevation {
        self.elevation
    }

    /// Returns the foreground color descriptor.
    #[must_use]
    pub const fn foreground(&self) -> ColorVal {
        self.foreground
    }

    /// Returns the border color descriptor.
    #[must_use]
    pub const fn border_color(&self) -> ColorVal {
        self.border_color
    }

    /// Returns border widths.
    #[must_use]
    pub const fn border_widths(&self) -> Edges<Px> {
        self.border_widths
    }

    /// Returns corner radii.
    #[must_use]
    pub const fn corner_radii(&self) -> Corners<Px> {
        self.corner_radii
    }

    /// Returns logical font size.
    #[must_use]
    pub const fn font_size(&self) -> Px {
        self.font_size
    }

    /// Returns node opacity.
    #[must_use]
    pub const fn opacity(&self) -> f32 {
        self.opacity
    }
}
