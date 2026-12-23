// @author kongweiguang

//! Shared text request, span style, line, and positioned glyph value contracts.

use super::WrapMode;
use crate::{FontResourceLease, GlyphKeyLease, RunFontBinding, VariationInstanceId};
use core::mem::size_of;
use kpui_types::{Color, GlyphCacheId, Px, Rect, Revision, ScaleFactor};
use std::sync::Arc;

/// Text typeface and line-spacing style with paint-only color kept alongside shaping data.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextSpanStyle {
    font_size: Px,
    line_height_factor: f32,
    color: Color,
    weight: u16,
    italic: bool,
    variation_hash: u64,
    variation_instance: VariationInstanceId,
}

impl Default for TextSpanStyle {
    /// Returns the standard 14px regular style.
    fn default() -> Self {
        Self::new(Px(14.0))
    }
}

impl TextSpanStyle {
    /// Creates a regular style with a 1.4 line-height factor and weight 400.
    #[must_use]
    pub const fn new(font_size: Px) -> Self {
        Self {
            font_size,
            line_height_factor: 1.4,
            color: Color::WHITE,
            weight: 400,
            italic: false,
            variation_hash: 0,
            variation_instance: VariationInstanceId::NONE,
        }
    }

    /// Sets the line-height multiplier relative to font size.
    #[must_use]
    pub const fn with_line_height_factor(mut self, factor: f32) -> Self {
        self.line_height_factor = factor;
        self
    }
    /// Sets the premultiplied text color without changing shaping identity.
    #[must_use]
    pub const fn with_color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }
    /// Sets the OpenType font weight.
    #[must_use]
    pub const fn with_weight(mut self, weight: u16) -> Self {
        self.weight = weight;
        self
    }
    /// Enables italic styling.
    #[must_use]
    pub const fn with_italic(mut self, italic: bool) -> Self {
        self.italic = italic;
        self
    }
    /// Sets the opaque variation identity used by variable-font cache keys.
    #[must_use]
    pub const fn with_variation_hash(mut self, variation_hash: u64) -> Self {
        self.variation_hash = variation_hash;
        self
    }
    /// Sets the exact interned variable-font axis instance.
    #[must_use]
    pub const fn with_variation_instance(mut self, variation: VariationInstanceId) -> Self {
        self.variation_instance = variation;
        self
    }
    /// Returns the logical font size.
    #[must_use]
    pub const fn font_size(&self) -> Px {
        self.font_size
    }
    /// Returns the line-height factor.
    #[must_use]
    pub const fn line_height_factor(&self) -> f32 {
        self.line_height_factor
    }
    /// Returns the paint color.
    #[must_use]
    pub const fn color(&self) -> Color {
        self.color
    }
    /// Returns the OpenType weight.
    #[must_use]
    pub const fn weight(&self) -> u16 {
        self.weight
    }
    /// Returns whether italic styling is enabled.
    #[must_use]
    pub const fn is_italic(&self) -> bool {
        self.italic
    }
    /// Returns the variable-font instance digest used by older callers.
    #[must_use]
    pub const fn variation_hash(&self) -> u64 {
        self.variation_hash
    }
    /// Returns the exact interned variable-font axis instance.
    #[must_use]
    pub const fn variation_instance(&self) -> VariationInstanceId {
        self.variation_instance
    }
}

/// Paint and shaping style applied to a UTF-8 byte range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextSpan {
    range: super::TextRange,
    style: TextSpanStyle,
}

impl TextSpan {
    /// Creates a styled text range; validation occurs when a shape key or layout is built.
    #[must_use]
    pub const fn new(range: super::TextRange, style: TextSpanStyle) -> Self {
        Self { range, style }
    }
    /// Returns the byte range covered by this span.
    #[must_use]
    pub const fn range(&self) -> super::TextRange {
        self.range
    }
    /// Returns the span style.
    #[must_use]
    pub const fn style(&self) -> &TextSpanStyle {
        &self.style
    }
}

/// Immutable paragraph request shared with a `TextBackend`.
#[derive(Clone, Debug, PartialEq)]
pub struct ParagraphRequest {
    text: Arc<str>,
    base_style: TextSpanStyle,
    spans: Vec<TextSpan>,
    font_family: Option<Arc<str>>,
    locale: Option<Arc<str>>,
    opentype_features: u64,
    max_width: Option<Px>,
    wrap_mode: WrapMode,
    scale_factor: ScaleFactor,
    revision: Revision,
    font_collection_revision: u32,
}

impl ParagraphRequest {
    /// Creates a request from shared UTF-8 text and its base style.
    #[must_use]
    pub fn new(text: impl Into<Arc<str>>, base_style: TextSpanStyle) -> Self {
        Self {
            text: text.into(),
            base_style,
            spans: Vec::new(),
            font_family: None,
            locale: None,
            opentype_features: 0,
            max_width: None,
            wrap_mode: WrapMode::NoWrap,
            scale_factor: ScaleFactor::STANDARD_1X,
            revision: Revision::INITIAL,
            font_collection_revision: 0,
        }
    }

    /// Creates a request with the default style at the supplied logical size.
    #[must_use]
    pub fn with_default_style(text: impl Into<Arc<str>>, default_size: Px) -> Self {
        Self::new(text, TextSpanStyle::new(default_size))
    }
    /// Replaces the sorted paint and shaping spans.
    #[must_use]
    pub fn with_spans(mut self, spans: Vec<TextSpan>) -> Self {
        self.spans = spans;
        self
    }
    /// Sets the preferred font family.
    #[must_use]
    pub fn with_font_family(mut self, family: impl Into<Arc<str>>) -> Self {
        self.font_family = Some(family.into());
        self
    }
    /// Sets the BCP-47 locale tag.
    #[must_use]
    pub fn with_locale(mut self, locale: impl Into<Arc<str>>) -> Self {
        self.locale = Some(locale.into());
        self
    }
    /// Sets the OpenType feature digest.
    #[must_use]
    pub const fn with_opentype_features(mut self, features: u64) -> Self {
        self.opentype_features = features;
        self
    }
    /// Sets the maximum wrap width; `None` disables width wrapping.
    #[must_use]
    pub const fn with_max_width(mut self, max_width: Option<Px>) -> Self {
        self.max_width = max_width;
        self
    }
    /// Sets the automatic wrapping policy.
    #[must_use]
    pub const fn with_wrap_mode(mut self, wrap_mode: WrapMode) -> Self {
        self.wrap_mode = wrap_mode;
        self
    }
    /// Sets the physical DPI scale factor.
    #[must_use]
    pub const fn with_scale_factor(mut self, scale_factor: ScaleFactor) -> Self {
        self.scale_factor = scale_factor;
        self
    }
    /// Attaches source text revision metadata.
    #[must_use]
    pub const fn with_revision(mut self, revision: Revision) -> Self {
        self.revision = revision;
        self
    }
    /// Sets the generation of the font collection used during shaping.
    #[must_use]
    pub const fn with_font_collection_revision(mut self, revision: u32) -> Self {
        self.font_collection_revision = revision;
        self
    }
    /// Returns the requested text.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }
    /// Returns the shared text allocation.
    #[must_use]
    pub const fn shared_text(&self) -> &Arc<str> {
        &self.text
    }
    /// Returns the base style.
    #[must_use]
    pub const fn base_style(&self) -> TextSpanStyle {
        self.base_style
    }
    /// Returns style spans in request order.
    #[must_use]
    pub fn spans(&self) -> &[TextSpan] {
        &self.spans
    }
    /// Returns the requested font family or `system-ui`.
    #[must_use]
    pub fn font_family(&self) -> &str {
        self.font_family.as_deref().unwrap_or("system-ui")
    }
    /// Returns the requested locale or `und`.
    #[must_use]
    pub fn locale(&self) -> &str {
        self.locale.as_deref().unwrap_or("und")
    }
    /// Returns the OpenType feature digest.
    #[must_use]
    pub const fn opentype_features(&self) -> u64 {
        self.opentype_features
    }
    /// Returns the width limit.
    #[must_use]
    pub const fn max_width(&self) -> Option<Px> {
        self.max_width
    }
    /// Returns the wrap policy.
    #[must_use]
    pub const fn wrap_mode(&self) -> WrapMode {
        self.wrap_mode
    }
    /// Returns the display scale.
    #[must_use]
    pub const fn scale_factor(&self) -> ScaleFactor {
        self.scale_factor
    }
    /// Returns source revision metadata.
    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.revision
    }
    /// Returns the font collection generation.
    #[must_use]
    pub const fn font_collection_revision(&self) -> u32 {
        self.font_collection_revision
    }
}

/// Exact geometry and UTF-8 byte range for one visual line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineMetrics {
    pub line_index: u32,
    pub range: super::TextRange,
    pub top_y: Px,
    pub height: Px,
    pub baseline_y: Px,
    pub advance_width: Px,
    pub ink_bounds: Rect<Px>,
}

/// Positioned glyph record with its source cluster and logical cache identity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PositionedGlyph {
    pub cache_id: GlyphCacheId,
    pub glyph_id: u32,
    pub byte_offset: usize,
    pub char_byte_len: u8,
    pub x: Px,
    pub baseline_y: Px,
    pub advance: Px,
    pub ink_rect: Rect<Px>,
}

/// A visual run of glyphs sharing one style and one line index.
#[derive(Clone, Debug, PartialEq)]
pub struct PositionedGlyphRun {
    line_index: u32,
    style: TextSpanStyle,
    glyphs: Vec<PositionedGlyph>,
    font_binding: Option<RunFontBinding>,
    font_resource: Option<FontResourceLease>,
    glyph_key_leases: Vec<GlyphKeyLease>,
}

impl PositionedGlyphRun {
    /// Creates a run owned by a single visual line.
    #[must_use]
    pub const fn new(line_index: u32, style: TextSpanStyle, glyphs: Vec<PositionedGlyph>) -> Self {
        Self {
            line_index,
            style,
            glyphs,
            font_binding: None,
            font_resource: None,
            glyph_key_leases: Vec::new(),
        }
    }

    /// Attaches the exact immutable resource lease and raster binding for this run.
    #[must_use]
    pub fn with_font_binding(
        mut self,
        binding: RunFontBinding,
        resource: FontResourceLease,
    ) -> Self {
        self.font_binding = Some(binding);
        self.font_resource = Some(resource);
        self
    }

    /// Attaches one key lease for every glyph in this run.
    #[must_use]
    pub fn with_glyph_key_leases(mut self, leases: Vec<GlyphKeyLease>) -> Self {
        self.glyph_key_leases = leases;
        self
    }

    /// Returns the binding that reconstructs this run's exact raster resource.
    #[must_use]
    pub const fn font_binding(&self) -> Option<RunFontBinding> {
        self.font_binding
    }

    /// Returns the immutable font resource lease retained by this run.
    #[must_use]
    pub const fn font_resource_lease(&self) -> Option<&FontResourceLease> {
        self.font_resource.as_ref()
    }

    /// Returns the registry lease for one positioned glyph.
    #[must_use]
    pub fn glyph_key_lease(&self, index: usize) -> Option<&GlyphKeyLease> {
        self.glyph_key_leases.get(index)
    }

    /// Returns the number of retained glyph key leases.
    #[must_use]
    pub fn glyph_key_leases_len(&self) -> usize {
        self.glyph_key_leases.len()
    }

    /// Detaches a glyph together with the owners required for later rasterization.
    #[must_use]
    pub fn detach_glyph(&self, index: usize) -> Option<DetachedGlyphBinding> {
        Some(DetachedGlyphBinding {
            glyph: *self.glyphs.get(index)?,
            binding: self.font_binding?,
            resource: self.font_resource.as_ref()?.clone(),
            key_lease: self.glyph_key_leases.get(index)?.clone(),
        })
    }

    /// Returns the allocation capacity of this run's positioned glyph storage.
    pub(super) fn glyph_capacity_bytes(&self) -> usize {
        self.glyphs
            .capacity()
            .saturating_mul(size_of::<PositionedGlyph>())
            .saturating_add(
                self.glyph_key_leases
                    .capacity()
                    .saturating_mul(size_of::<GlyphKeyLease>()),
            )
    }

    /// Returns the owning visual line.
    #[must_use]
    pub const fn line_index(&self) -> u32 {
        self.line_index
    }
    /// Returns this run's style.
    #[must_use]
    pub const fn style(&self) -> TextSpanStyle {
        self.style
    }
    /// Returns positioned glyphs in visual order.
    #[must_use]
    pub fn glyphs(&self) -> &[PositionedGlyph] {
        &self.glyphs
    }
}

/// Detached glyph identity with independent font and registry ownership.
#[derive(Clone, Debug, PartialEq)]
pub struct DetachedGlyphBinding {
    glyph: PositionedGlyph,
    binding: RunFontBinding,
    resource: FontResourceLease,
    key_lease: GlyphKeyLease,
}

impl DetachedGlyphBinding {
    /// Returns the copied positioned glyph record.
    #[must_use]
    pub const fn glyph(&self) -> PositionedGlyph {
        self.glyph
    }

    /// Returns the exact font binding.
    #[must_use]
    pub const fn font_binding(&self) -> RunFontBinding {
        self.binding
    }

    /// Returns the font resource owner.
    #[must_use]
    pub const fn font_resource_lease(&self) -> &FontResourceLease {
        &self.resource
    }

    /// Returns the namespaced registry identity retained by this glyph.
    #[must_use]
    pub fn namespaced_glyph_id(&self) -> crate::NamespacedGlyphId {
        self.key_lease.namespaced_id()
    }

    /// Builds a raster request using the captured physical Q6 size and retained owners.
    #[must_use]
    pub fn raster_request(
        &self,
        scale_factor: ScaleFactor,
        phase_q2: u8,
    ) -> crate::GlyphRasterRequest {
        let divisor = scale_factor.get() as f32;
        let logical_size = (f32::from(self.binding.raster_size_q6()) / 64.0) / divisor;
        crate::GlyphRasterRequest::new(self.glyph.cache_id, self.glyph.glyph_id, Px(logical_size))
            .with_scale_factor(scale_factor)
            .with_subpixel_phase_q2(phase_q2)
            .with_italic(self.binding.raster_flags() & 1 != 0)
            .with_font_binding(self.binding, self.resource.clone(), self.key_lease.clone())
    }
}
