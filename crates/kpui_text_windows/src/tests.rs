// @author kongweiguang

//! Headless Windows DirectWrite conformance and concurrency checks.

use super::*;
use crate::cache_bridge::GlyphRunDescriptor;
use kpui_text::{
    GlyphRasterKey, LineMetrics, ParagraphLayoutParts, ParagraphMetrics, RasterMode,
    TextLayoutCache, TextMemoryController, TextRange, TextSpan, TextSpanStyle, WrapMode,
};
use kpui_types::{Px, Rect, Revision, Size};
use std::sync::{Arc, Barrier, Mutex, MutexGuard};
use std::thread;

static NATIVE_TEST_LOCK: Mutex<()> = Mutex::new(());

/// Serializes native backend tests so the global COM reference count has an exact zero assertion.
fn native_test_guard() -> MutexGuard<'static, ()> {
    NATIVE_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Verifies the shared hard-break, caret, grapheme, and raster-ink contract on DirectWrite.
#[test]
fn directwrite_backend_passes_public_text_conformance() {
    let _guard = native_test_guard();
    let backend = DirectWriteBackend::try_new().unwrap();
    kpui_text::run_text_backend_conformance(&backend).unwrap();
    let trailing = backend
        .layout_paragraph(&ParagraphRequest::new("a\n", TextSpanStyle::new(Px(16.0))))
        .unwrap();
    assert_eq!(trailing.metrics().line_count(), 2);
    assert_eq!(trailing.lines()[1].range, TextRange::new(2, 2));
}

/// Exercises mixed scripts, fallback, spans, programming ligatures, and true italic overhang.
#[test]
fn directwrite_shapes_scripts_spans_ligatures_and_italic_ink() {
    let _guard = native_test_guard();
    let backend = DirectWriteBackend::try_new().unwrap();
    let mixed = ParagraphRequest::new(
        "Latin 中文 العربية עברית 🚀 🧑‍💻",
        TextSpanStyle::new(Px(19.0)),
    )
    .with_font_family("Segoe UI")
    .with_locale("en-US");
    let layout = backend.layout_paragraph(&mixed).unwrap();
    assert_eq!(layout.text(), mixed.text());
    assert!(layout.bidi_levels().iter().any(|level| level % 2 == 1));
    assert!(!layout.runs().is_empty());

    let styled = ParagraphRequest::new("Latin 中文", TextSpanStyle::new(Px(18.0)))
        .with_font_family("Segoe UI")
        .with_spans(vec![
            TextSpan::new(
                TextRange::new(0, 5),
                TextSpanStyle::new(Px(21.0)).with_weight(700),
            ),
            TextSpan::new(
                TextRange::new(6, 12),
                TextSpanStyle::new(Px(18.0)).with_italic(true),
            ),
        ]);
    assert!(backend.layout_paragraph(&styled).unwrap().runs().len() >= 2);

    let code_font_available = std::path::Path::new(r"C:\Windows\Fonts\CascadiaCode.ttf").exists();
    let mut contextual_substitution = false;
    let mut ligature_signatures = Vec::new();
    for pattern in ["->", "!=", "==="] {
        let text = format!("a{pattern}b");
        let shaped = native_glyph_signature(&backend, &text, "Cascadia Code");
        let isolated: Vec<_> = text
            .chars()
            .flat_map(|scalar| {
                native_glyph_signature(&backend, &scalar.to_string(), "Cascadia Code")
            })
            .collect();
        contextual_substitution |= shaped != isolated;
        ligature_signatures.push((pattern, shaped.len()));
    }
    if code_font_available {
        assert!(
            contextual_substitution,
            "Cascadia Code contextual substitutions: {ligature_signatures:?}"
        );
    }

    let standard_ligature = ParagraphRequest::new("office", TextSpanStyle::new(Px(24.0)))
        .with_font_family("Calibri")
        .with_locale("en-US");
    let standard = backend.layout_paragraph(&standard_ligature).unwrap();
    let standard_count: usize = standard.runs().iter().map(|run| run.glyphs().len()).sum();
    assert!(
        standard_count < standard_ligature.text().len(),
        "Calibri glyph count: {standard_count}"
    );

    let italic = ParagraphRequest::new("f", TextSpanStyle::new(Px(32.0)).with_italic(true))
        .with_font_family("Times New Roman");
    let italic_layout = backend.layout_paragraph(&italic).unwrap();
    assert!(
        italic_layout.metrics().ink_bounds().size.width.0
            > italic_layout.metrics().advance_bounds().width.0
    );
}

/// Compares contextual glyph IDs and advances against isolated scalars in the same requested face.
fn native_glyph_signature(
    backend: &DirectWriteBackend,
    text: &str,
    family: &str,
) -> Vec<(u32, u32)> {
    let request = ParagraphRequest::new(text, TextSpanStyle::new(Px(24.0)))
        .with_font_family(family)
        .with_locale("en-US");
    let layout = backend.layout_paragraph(&request).unwrap();
    layout
        .runs()
        .iter()
        .flat_map(|run| run.glyphs())
        .map(|glyph| (glyph.glyph_id, glyph.advance.0.to_bits()))
        .collect()
}

/// Confirms four phases and distinct canonical grayscale/ClearType identities rasterize safely.
#[test]
fn directwrite_rasterizes_four_phases_and_re_resolves_grayscale_fallback() {
    let _guard = native_test_guard();
    let backend = DirectWriteBackend::try_new().unwrap();
    let request =
        ParagraphRequest::new("M", TextSpanStyle::new(Px(28.0))).with_font_family("Segoe UI");
    let layout = backend.layout_paragraph(&request).unwrap();
    let run = layout.runs().first().unwrap();
    let detached = run.detach_glyph(0).unwrap();
    let binding = detached.font_binding();
    let resource = detached.font_resource_lease().clone();
    let inner = backend.inner.as_ref().unwrap();
    for phase in 0..=3 {
        let gray_request = detached.raster_request(layout.scale_factor(), phase);
        let gray = backend.rasterize(&gray_request).unwrap();
        assert_eq!(gray.pixel_format(), GlyphPixelFormat::Grayscale8);
        assert_eq!(
            gray.coverage().len(),
            usize::from(gray.width_px()) * usize::from(gray.height_px())
        );
        assert!(gray.coverage().iter().any(|coverage| *coverage != 0));

        let gray_key = run.glyph_key_lease(0).unwrap().key().unwrap();
        let clear_key = gray_key.with_raster_mode(RasterMode::Subpixel);
        let clear_lease = inner.registry.intern_lease(&clear_key).unwrap();
        let clear_request = gray_request
            .clone()
            .with_pixel_format(GlyphPixelFormat::ClearTypeRgb8)
            .with_font_binding(binding, resource.clone(), clear_lease);
        let cleartype = backend.rasterize(&clear_request).unwrap();
        assert_eq!(cleartype.pixel_format(), GlyphPixelFormat::ClearTypeRgb8);
        assert_eq!(
            cleartype.coverage().len(),
            3 * usize::from(cleartype.width_px()) * usize::from(cleartype.height_px())
        );
        assert!(cleartype.coverage().iter().any(|coverage| *coverage != 0));

        let resolved = clear_request
            .resolve_grayscale_fallback(&inner.registry, &clear_key)
            .unwrap();
        assert_ne!(resolved.cache_id(), clear_request.cache_id());
        assert_eq!(resolved.pixel_format(), GlyphPixelFormat::Grayscale8);
        assert_eq!(backend.rasterize(&resolved).unwrap(), gray);
    }
}

/// Stresses cache publication with eight named workers and verifies duplicate fills share glyph IDs.
#[test]
fn eight_threads_shape_one_thousand_paragraphs_each_and_deduplicate_fill() {
    let _guard = native_test_guard();
    let backend = Arc::new(DirectWriteBackend::try_new().unwrap());
    let start = Arc::new(Barrier::new(8));
    let shared = Arc::new(ParagraphRequest::new(
        "shared DirectWrite fill",
        TextSpanStyle::new(Px(15.0)),
    ));
    let mut workers = Vec::new();
    for worker in 0..8 {
        let backend = Arc::clone(&backend);
        let start = Arc::clone(&start);
        let shared = Arc::clone(&shared);
        workers.push(
            thread::Builder::new()
                .name(format!("wp14-text-{worker}"))
                .spawn(move || {
                    start.wait();
                    let first = backend.layout_paragraph(&shared).unwrap();
                    let shared_ids: Vec<_> = first
                        .runs()
                        .iter()
                        .flat_map(|run| run.glyphs())
                        .map(|glyph| glyph.cache_id)
                        .collect();
                    for _index in 0..999 {
                        let text = format!("worker {worker} paragraph cache check");
                        let request = ParagraphRequest::new(text, TextSpanStyle::new(Px(15.0)));
                        let layout = backend.layout_paragraph(&request).unwrap();
                        assert_eq!(layout.text(), request.text());
                        assert!(!layout.runs().is_empty());
                    }
                    shared_ids
                })
                .unwrap(),
        );
    }
    let ids: Vec<_> = workers
        .into_iter()
        .map(|worker| worker.join().unwrap())
        .collect();
    assert!(ids.iter().all(|candidate| candidate == &ids[0]));
    let entries = backend
        .inner
        .as_ref()
        .unwrap()
        .cache
        .controller()
        .snapshot()
        .live_entries();
    assert_eq!(entries, 9);
}

/// Confirms DirectWrite soft wraps follow measured width while `NoWrap` remains one visual line.
#[test]
fn directwrite_wraps_by_measured_width_and_honors_no_wrap() {
    let _guard = native_test_guard();
    let backend = DirectWriteBackend::try_new().unwrap();
    let style = TextSpanStyle::new(Px(18.0));
    let narrow = ParagraphRequest::new("alpha beta gamma delta", style)
        .with_font_family("Segoe UI")
        .with_wrap_mode(WrapMode::Word)
        .with_max_width(Some(Px(58.0)));
    let narrow_layout = backend.layout_paragraph(&narrow).unwrap();
    assert!(narrow_layout.lines().len() > 1);
    assert!(
        narrow_layout
            .lines()
            .iter()
            .all(|line| line.advance_width.0 <= 62.0)
    );

    let wide = narrow.clone().with_max_width(Some(Px(1200.0)));
    assert_eq!(backend.layout_paragraph(&wide).unwrap().lines().len(), 1);
    let no_wrap = narrow.with_wrap_mode(WrapMode::NoWrap);
    assert_eq!(backend.layout_paragraph(&no_wrap).unwrap().lines().len(), 1);
}

/// Proves live paragraph and detached glyph owners survive more than one descriptor-LRU rotation.
#[test]
fn old_live_and_detached_glyphs_rasterize_after_16384_descriptor_rotations() {
    let _guard = native_test_guard();
    let backend = DirectWriteBackend::try_new().unwrap();
    let request =
        ParagraphRequest::new("M", TextSpanStyle::new(Px(28.0))).with_font_family("Segoe UI");
    let layout = backend.layout_paragraph(&request).unwrap();
    let run = layout.runs().first().unwrap();
    let live_binding = run.detach_glyph(0).unwrap();
    let detached_binding = live_binding.clone();
    let scale = layout.scale_factor();
    let original_request = live_binding.raster_request(scale, 2);
    let expected = backend.rasterize(&original_request).unwrap();
    let binding = live_binding.font_binding();
    let resource = live_binding.font_resource_lease().clone();
    let glyph = live_binding.glyph();
    let inner = backend.inner.as_ref().unwrap();

    for index in 0..16_385u32 {
        let glyph_id = (index % (u32::from(u16::MAX) - 1) + 1) as u16;
        let key = GlyphRasterKey::new(binding.resource().get(), glyph_id, binding.raster_size_q6())
            .with_font_resource_revision(binding.resource_revision())
            .with_variation_instance(binding.variation_instance())
            .with_variation_hash(0x8000_0000_0000_0000 | u64::from(index))
            .with_weight(run.style().weight())
            .with_italic(run.style().is_italic());
        let em_size = f32::from(binding.raster_size_q6()) / 64.0 / scale.get() as f32;
        let descriptor = GlyphRunDescriptor {
            resource: resource.clone(),
            binding,
            key_lease: None,
            glyph_id,
            font_em_size: em_size,
            scale: scale.get() as f32,
            ink_bounds: glyph.ink_rect,
        };
        drop(inner.intern_descriptor(key, descriptor).unwrap());
    }

    assert!(inner.descriptor(original_request.cache_id()).is_none());
    let live_result = backend
        .rasterize(
            &layout.runs()[0]
                .detach_glyph(0)
                .unwrap()
                .raster_request(scale, 2),
        )
        .unwrap();
    let detached_result = backend
        .rasterize(&detached_binding.raster_request(scale, 2))
        .unwrap();
    assert_eq!(live_result, expected);
    assert_eq!(detached_result, expected);
}

/// Forces eight distinct paragraph fills through the same missing Unicode scalar and checks coalescing.
#[test]
fn missing_font_lookups_are_coalesced_and_bounded() {
    let _guard = native_test_guard();
    let backend = Arc::new(DirectWriteBackend::try_new().unwrap());
    let barrier = Arc::new(Barrier::new(8));
    let mut workers = Vec::new();
    for worker in 0..8 {
        let backend = Arc::clone(&backend);
        let barrier = Arc::clone(&barrier);
        workers.push(
            thread::Builder::new()
                .name(format!("wp14-missing-font-{worker}"))
                .spawn(move || {
                    barrier.wait();
                    for index in 0..8 {
                        let text = format!("unique {worker}-{index} \u{10ffff}");
                        let request = ParagraphRequest::new(text, TextSpanStyle::new(Px(14.0)))
                            .with_font_family("KPUI Missing Family 4C97");
                        backend.layout_paragraph(&request).unwrap();
                    }
                })
                .unwrap(),
        );
    }
    for worker in workers {
        worker.join().unwrap();
    }
    let snapshot = backend.inner.as_ref().unwrap().controller.snapshot();
    assert!(snapshot.negative_font_entries() > 0);
    assert!(snapshot.negative_font_entries() <= kpui_text::MAX_NEGATIVE_FONT_ENTRIES);
}

/// Confirms stale in-flight geometry is discarded and retried after a monotonic font-generation bump.
#[test]
fn font_revision_race_discards_stale_shape_and_retries_once() {
    let controller = TextMemoryController::new();
    let cache = Arc::new(TextLayoutCache::new(controller.clone()));
    let request = ParagraphRequest::new("revision race", TextSpanStyle::new(Px(16.0)));
    let initial = controller.font_revision();
    let entered = Arc::new(Barrier::new(2));
    let resume = Arc::new(Barrier::new(2));
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let worker_cache = Arc::clone(&cache);
    let worker_entered = Arc::clone(&entered);
    let worker_resume = Arc::clone(&resume);
    let worker_calls = Arc::clone(&calls);
    let worker = thread::Builder::new()
        .name("wp14-font-revision-race".to_owned())
        .spawn(move || {
            worker_cache.get_or_shape_with_font_rev(&request, initial, |revision| {
                if worker_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                    worker_entered.wait();
                    worker_resume.wait();
                }
                Ok(simple_parts(request.text(), revision))
            })
        })
        .unwrap();
    entered.wait();
    let current = controller.advance_font_revision();
    resume.wait();
    let layout = worker.join().unwrap().unwrap();
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert_eq!(layout.shape_revision(), current);
    assert_eq!(controller.font_revision(), current);
}

/// Returns a checked empty-glyph paragraph fixture for font-generation publication races.
fn simple_parts(text: &str, revision: Revision) -> ParagraphLayoutParts {
    let width = (text.len() as f32 * 8.0).max(1.0);
    let line = LineMetrics {
        line_index: 0,
        range: TextRange::new(0, text.len()),
        top_y: Px(0.0),
        height: Px(24.0),
        baseline_y: Px(18.0),
        advance_width: Px(width),
        ink_bounds: Rect::from_xywh(0.0, 0.0, width, 24.0),
    };
    let metrics = ParagraphMetrics::new_checked(
        Size::new(Px(width), Px(24.0)),
        Rect::from_xywh(0.0, 0.0, width, 24.0),
        Px(18.0),
        Px(18.0),
        1,
        false,
    )
    .unwrap();
    ParagraphLayoutParts::new(text, metrics, vec![line], Vec::new())
        .with_shape_revision(revision)
        .with_grapheme_boundaries(vec![0, text.len() as u32])
        .with_bidi_levels(vec![0])
}

/// Checks that native backend and callback references all return to zero after drop.
#[test]
fn directwrite_com_references_return_to_zero_after_backend_drop() {
    let _guard = native_test_guard();
    assert_eq!(live_com_objects(), 0);
    {
        let backend = DirectWriteBackend::try_new().unwrap();
        let request = ParagraphRequest::new("COM lifetime", TextSpanStyle::new(Px(16.0)));
        backend.layout_paragraph(&request).unwrap();
        backend.notify_font_collection_changed().unwrap();
    }
    assert_eq!(live_com_objects(), 0);
}
