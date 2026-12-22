// @author kongweiguang

//! External-consumer fixture submodule for `TextBackend` (calling `ParagraphLayout::build_checked` directly) and `PluginTransport`.

use kpui::prelude::*;
use kpui::text::{
    GlyphBitmap, GlyphRasterRequest, LineMetrics, ParagraphLayout, ParagraphLayoutParts,
    ParagraphMetrics, ParagraphRequest, PositionedGlyph, PositionedGlyphRun, TextBackend,
    TextError, TextProfile, TextRange, TextSpanStyle,
};
use std::sync::Arc;

// 6. Typography Backend Family: External backend constructs a checked `ParagraphLayoutParts` snapshot!
#[derive(Debug)]
pub(super) struct ExternalMockTextBackend;

impl TextBackend for ExternalMockTextBackend {
    fn profile(&self) -> TextProfile {
        TextProfile::PinnedPortable
    }

    fn supports_background_shaping(&self) -> bool {
        true
    }

    fn layout_paragraph(
        &self,
        request: &ParagraphRequest,
    ) -> Result<Arc<ParagraphLayout>, TextError> {
        let style = request.base_style();
        let line_h = (style.font_size().0 * 1.4).ceil();
        let cell_w = (style.font_size().0 * 0.55).max(1.0);
        let text = request.text();
        let mut lines = Vec::new();
        let mut runs = Vec::new();
        let mut max_w = 0.0f32;
        let mut seg_start = 0usize;

        for (idx, ch) in text.char_indices() {
            if ch == '\n' {
                push_mock_line(
                    text, seg_start, idx, line_h, cell_w, style, &mut max_w, &mut lines, &mut runs,
                );
                seg_start = idx + 1;
            }
        }
        push_mock_line(
            text,
            seg_start,
            text.len(),
            line_h,
            cell_w,
            style,
            &mut max_w,
            &mut lines,
            &mut runs,
        );

        let line_count = lines.len() as u32;
        let total_h = line_h * (line_count as f32);
        let first_base = lines[0].baseline_y;
        let last_base = lines[lines.len() - 1].baseline_y;
        let metrics = ParagraphMetrics::new_checked(
            Size::new(Px(max_w), Px(total_h)),
            Rect::from_xywh(0.0, 0.0, max_w + 1.0, total_h + 1.0),
            first_base,
            last_base,
            line_count,
            false,
        )?;
        let boundaries: Vec<u32> = (0..=text.len() as u32).collect();
        let checked = ParagraphLayout::build_checked(
            ParagraphLayoutParts::new(Arc::clone(request.shared_text()), metrics, lines, runs)
                .with_source_revision(request.revision())
                .with_scale_factor(request.scale_factor())
                .with_grapheme_boundaries(boundaries)
                .with_bidi_levels(vec![0; text.chars().count()]),
        )?;
        Ok(Arc::new(checked))
    }

    fn rasterize(&self, request: &GlyphRasterRequest) -> Result<GlyphBitmap, TextError> {
        let dim = (request.font_size().0.ceil() as u16).clamp(1, 128);
        GlyphBitmap::new(dim, dim, 0, dim as i16, vec![220u8; usize::from(dim * dim)])
    }
}

#[allow(
    clippy::too_many_arguments,
    clippy::unwrap_used,
    reason = "The external test helper assembles glyph runs with a fixed nonzero cache ID"
)]
fn push_mock_line(
    full_text: &str,
    start: usize,
    end: usize,
    line_h: f32,
    cell_w: f32,
    style: TextSpanStyle,
    max_w: &mut f32,
    lines: &mut Vec<LineMetrics>,
    runs: &mut Vec<PositionedGlyphRun>,
) {
    let line_index = lines.len() as u32;
    let top_y = (line_index as f32) * line_h;
    let baseline_y = top_y + line_h * 0.8;
    let mut glyphs = Vec::new();
    let mut x = 0.0f32;
    for (rel, ch) in full_text[start..end].char_indices() {
        glyphs.push(PositionedGlyph {
            cache_id: GlyphCacheId::new(0x9000 + u64::from(u32::from(ch))).unwrap(),
            glyph_id: u32::from(ch),
            byte_offset: start + rel,
            char_byte_len: ch.len_utf8() as u8,
            x: Px(x),
            baseline_y: Px(baseline_y),
            advance: Px(cell_w),
            ink_rect: Rect::from_xywh(x, top_y, cell_w + 1.0, line_h),
        });
        x += cell_w;
    }
    *max_w = max_w.max(x);
    lines.push(LineMetrics {
        line_index,
        range: TextRange::new(start, end),
        top_y: Px(top_y),
        height: Px(line_h),
        baseline_y: Px(baseline_y),
        advance_width: Px(x),
        ink_bounds: Rect::from_xywh(0.0, top_y, x, line_h),
    });
    runs.push(PositionedGlyphRun::new(line_index, style, glyphs));
}

#[cfg(feature = "ext")]
#[test]
fn external_consumer_implements_plugin_transport_and_validates_complete_spec_node_records() {
    use kpui::ext::{
        CapabilityPolicy, PluginSession, PluginTransport, ReceiveStatus, SPEC_CHUNK_MAGIC,
        SPEC_CHUNK_VERSION, SpecActionRecordV1, SpecChunkHeader, SpecNodeRecordV1, SpecPrimKind,
        TransportError, encode_spec_chunk_v1, validate_spec_chunk,
    };

    #[derive(Debug, Default)]
    struct LoopbackTransport {
        wire: Vec<u8>,
    }

    impl PluginTransport for LoopbackTransport {
        fn send(&mut self, frame: &[u8]) -> Result<(), TransportError> {
            self.wire.clear();
            self.wire.extend_from_slice(frame);
            Ok(())
        }

        fn try_receive(&mut self, output: &mut Vec<u8>) -> Result<ReceiveStatus, TransportError> {
            if self.wire.is_empty() {
                return Ok(ReceiveStatus::Empty);
            }
            output.clear();
            output.extend_from_slice(&self.wire);
            let n = self.wire.len();
            self.wire.clear();
            Ok(ReceiveStatus::Frame(n))
        }

        fn shutdown(&mut self) -> Result<(), TransportError> {
            self.wire.clear();
            Ok(())
        }
    }

    let root = SpecNodeRecordV1::root_container(NodeKey::from_str("ext/root"));
    let btn = SpecNodeRecordV1::child(NodeKey::from_str("ext/btn"), 0, SpecPrimKind::Button)
        .with_text_slice(0, 4)
        .with_action_slot(0);
    let act = SpecActionRecordV1::new(1, 99);
    let hdr = SpecChunkHeader {
        magic: SPEC_CHUNK_MAGIC,
        version: SPEC_CHUNK_VERSION,
        flags: 0,
        plugin_generation: 1,
        node_count: 2,
        base_revision: Revision(0),
        new_revision: Revision(1),
        string_bytes: 4,
        action_count: 1,
        reserved: 0,
    };
    let frame = encode_spec_chunk_v1(&hdr, &[root, btn], &[act], b"ok!!");

    let mut transport = LoopbackTransport::default();
    transport.send(&frame).unwrap();
    let mut recv_buf = Vec::new();
    assert_eq!(
        transport.try_receive(&mut recv_buf).unwrap(),
        ReceiveStatus::Frame(40 + 2 * 32 + 16 + 4)
    );

    let session = PluginSession::new(1, Revision(0));
    let validated = validate_spec_chunk(&recv_buf, &session, &CapabilityPolicy::new()).unwrap();
    assert_eq!(validated.nodes().len(), 2);
    assert_eq!(validated.actions().len(), 1);
    assert_eq!(validated.string_pool(), "ok!!");
    transport.shutdown().unwrap();
}
