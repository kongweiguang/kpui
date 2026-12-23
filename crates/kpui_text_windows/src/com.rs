// @author kongweiguang

//! Safe ownership and method wrappers for the DirectWrite COM boundary.

#![allow(
    unsafe_code,
    reason = "This module is the audited DirectWrite COM call boundary."
)]

pub(crate) mod analysis_sink;
pub(crate) mod vtables;

use crate::TextError;
use core::ffi::c_void;
use core::fmt;
use core::marker::PhantomData;
use core::ptr::NonNull;
use std::sync::atomic::{AtomicUsize, Ordering};
use vtables::*;

static LIVE_COM_REFERENCES: AtomicUsize = AtomicUsize::new(0);

#[link(name = "dwrite")]
unsafe extern "system" {
    fn DWriteCreateFactory(
        factory_type: i32,
        iid: *const Guid,
        factory: *mut *mut c_void,
    ) -> HResult;
}

/// Marker for DirectWrite interfaces obtained from the shared multithreaded factory.
///
/// # Safety
/// Implementors must only represent DirectWrite interfaces whose shared-factory contract allows concurrent calls and ownership transfer across threads.
pub(crate) unsafe trait ThreadSafeCom {}

macro_rules! thread_safe_interfaces {
    ($($ty:ty),+ $(,)?) => {$ (
        // SAFETY: DirectWrite objects created from its shared factory support concurrent calls.
        unsafe impl ThreadSafeCom for $ty {}
    )+ };
}

thread_safe_interfaces!(
    IDWriteFactory,
    IDWriteFactory2,
    IDWriteFontCollection,
    IDWriteFontFamily,
    IDWriteFont,
    IDWriteFontFace,
    IDWriteTextAnalyzer1,
    IDWriteFontFallback,
    IDWriteGlyphRunAnalysis,
);

/// One owned COM reference released exactly once when this wrapper is dropped.
pub(crate) struct ComPtr<T> {
    pointer: NonNull<T>,
    marker: PhantomData<T>,
}

impl<T> fmt::Debug for ComPtr<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("ComPtr")
            .field(&self.pointer)
            .finish()
    }
}

impl<T> ComPtr<T> {
    /// Adopts the owned reference returned by an out-parameter.
    ///
    /// # Safety
    /// `pointer` must be a valid COM interface pointer with one owned reference.
    pub(crate) unsafe fn from_owned_raw(pointer: *mut T) -> Option<Self> {
        let pointer = NonNull::new(pointer)?;
        LIVE_COM_REFERENCES.fetch_add(1, Ordering::Relaxed);
        Some(Self {
            pointer,
            marker: PhantomData,
        })
    }

    /// Returns the borrowed interface pointer for calls made during this borrow.
    pub(crate) fn as_ptr(&self) -> *mut T {
        self.pointer.as_ptr()
    }

    /// Queries another interface while preserving the returned owned reference.
    pub(crate) fn query<U: ComInterface>(&self) -> Result<ComPtr<U>, TextError> {
        let mut output = core::ptr::null_mut();
        let unknown = self.pointer.as_ptr().cast::<c_void>();
        // SAFETY: The COM pointer begins with IUnknown and remains alive for this call.
        let vtable = unsafe { *(unknown.cast::<*const IUnknownVTable>()) };
        // SAFETY: QueryInterface receives a valid IID and writable out pointer.
        let result = unsafe { ((*vtable).query_interface)(unknown, &U::IID, &mut output) };
        check_hresult(result)?;
        // SAFETY: A successful QueryInterface returns one owned interface reference.
        unsafe { ComPtr::from_owned_raw(output.cast()) }.ok_or(TextError::BackendUnavailable)
    }
}

impl<T> Drop for ComPtr<T> {
    fn drop(&mut self) {
        let unknown = self.pointer.as_ptr().cast::<c_void>();
        // SAFETY: This owner holds exactly one live COM reference.
        let vtable = unsafe { *(unknown.cast::<*const IUnknownVTable>()) };
        // SAFETY: Releasing the owned reference is the matching COM lifetime operation.
        unsafe { ((*vtable).release)(unknown) };
        LIVE_COM_REFERENCES.fetch_sub(1, Ordering::Relaxed);
    }
}

// SAFETY: Only DirectWrite interfaces from the shared factory implement this marker.
unsafe impl<T: ThreadSafeCom> Send for ComPtr<T> {}
// SAFETY: DirectWrite's shared factory interfaces permit concurrent method calls.
unsafe impl<T: ThreadSafeCom> Sync for ComPtr<T> {}

pub(crate) trait ComInterface {
    const IID: Guid;
}

macro_rules! interface_iids {
    ($($ty:ty => $iid:ident),+ $(,)?) => {$ (
        impl ComInterface for $ty { const IID: Guid = $iid; }
    )+ };
}

interface_iids!(
    IDWriteFactory => IID_IDWRITE_FACTORY,
    IDWriteFactory2 => IID_IDWRITE_FACTORY2,
    IDWriteFontCollection => IID_IDWRITE_FONT_COLLECTION,
    IDWriteFontFamily => IID_IDWRITE_FONT_FAMILY,
    IDWriteFont => IID_IDWRITE_FONT,
    IDWriteFontFace => IID_IDWRITE_FONT_FACE,
    IDWriteTextAnalyzer1 => IID_IDWRITE_TEXT_ANALYZER1,
    IDWriteFontFallback => IID_IDWRITE_FONT_FALLBACK,
    IDWriteGlyphRunAnalysis => IID_IDWRITE_GLYPH_RUN_ANALYSIS,
);

/// Returns the number of owned DirectWrite and callback COM references tracked by this crate.
pub fn live_com_objects() -> usize {
    LIVE_COM_REFERENCES.load(Ordering::Acquire)
}

pub(crate) fn register_callback_object() {
    LIVE_COM_REFERENCES.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn unregister_callback_object() {
    LIVE_COM_REFERENCES.fetch_sub(1, Ordering::Relaxed);
}

/// Creates a shared DirectWrite factory and the analyzer and system fallback interfaces.
pub(crate) fn create_core() -> Result<CoreInterfaces, TextError> {
    let mut raw = core::ptr::null_mut();
    // SAFETY: The IID is static and `raw` is a valid writable COM out-parameter.
    let result = unsafe { DWriteCreateFactory(0, &IID_IDWRITE_FACTORY, &mut raw) };
    check_hresult(result)?;
    // SAFETY: DWriteCreateFactory returned one owned IDWriteFactory reference.
    let factory = unsafe { ComPtr::from_owned_raw(raw.cast::<IDWriteFactory>()) }
        .ok_or(TextError::BackendUnavailable)?;
    let factory2 = factory.query::<IDWriteFactory2>()?;
    let mut raw_analyzer = core::ptr::null_mut();
    // SAFETY: The factory pointer is live and the output is a writable interface pointer.
    let result = unsafe {
        ((*(*factory.as_ptr()).vtable).create_text_analyzer)(factory.as_ptr(), &mut raw_analyzer)
    };
    check_hresult(result)?;
    // SAFETY: CreateTextAnalyzer returned one owned analyzer reference.
    let analyzer =
        unsafe { ComPtr::from_owned_raw(raw_analyzer) }.ok_or(TextError::BackendUnavailable)?;
    let analyzer1 = analyzer.query::<IDWriteTextAnalyzer1>()?;
    let fallback = get_system_fallback(&factory2)?;
    let collection = get_system_fonts(&factory, true)?;
    Ok(CoreInterfaces {
        factory,
        factory2,
        analyzer: analyzer1,
        fallback,
        collection,
    })
}

#[derive(Debug)]
pub(crate) struct CoreInterfaces {
    pub(crate) factory: ComPtr<IDWriteFactory>,
    pub(crate) factory2: ComPtr<IDWriteFactory2>,
    pub(crate) analyzer: ComPtr<IDWriteTextAnalyzer1>,
    pub(crate) fallback: ComPtr<IDWriteFontFallback>,
    pub(crate) collection: ComPtr<IDWriteFontCollection>,
}

pub(crate) fn get_system_fonts(
    factory: &ComPtr<IDWriteFactory>,
    check_updates: bool,
) -> Result<ComPtr<IDWriteFontCollection>, TextError> {
    let mut output = core::ptr::null_mut();
    // SAFETY: The factory pointer is valid and `output` is a writable out-parameter.
    let result = unsafe {
        ((*(*factory.as_ptr()).vtable).get_system_font_collection)(
            factory.as_ptr(),
            &mut output,
            i32::from(check_updates),
        )
    };
    check_hresult(result)?;
    // SAFETY: A successful call returns one owned collection reference.
    unsafe { ComPtr::from_owned_raw(output) }.ok_or(TextError::BackendUnavailable)
}

pub(crate) fn get_system_fallback(
    factory: &ComPtr<IDWriteFactory2>,
) -> Result<ComPtr<IDWriteFontFallback>, TextError> {
    let mut output = core::ptr::null_mut();
    // SAFETY: The factory pointer is valid and `output` is a writable out-parameter.
    let result = unsafe {
        ((*(*factory.as_ptr()).vtable).get_system_font_fallback)(factory.as_ptr(), &mut output)
    };
    check_hresult(result)?;
    // SAFETY: A successful call returns one owned fallback reference.
    unsafe { ComPtr::from_owned_raw(output) }.ok_or(TextError::BackendUnavailable)
}

/// Inputs for one DirectWrite font fallback mapping request.
pub(crate) struct MapCharactersInput<'a> {
    pub(crate) source: *mut IDWriteTextAnalysisSource,
    pub(crate) position: u32,
    pub(crate) length: u32,
    pub(crate) collection: &'a ComPtr<IDWriteFontCollection>,
    pub(crate) family: &'a [u16],
    pub(crate) weight: u16,
    pub(crate) italic: bool,
}

/// Maps one UTF-16 source range to a fallback font and its scale.
pub(crate) fn map_characters(
    fallback: &ComPtr<IDWriteFontFallback>,
    input: MapCharactersInput<'_>,
) -> Result<(u32, Option<ComPtr<IDWriteFont>>, f32), TextError> {
    let mut family_z = input.family.to_vec();
    family_z.push(0);
    let mut mapped_length = 0;
    let mut raw_font = core::ptr::null_mut();
    let mut scale = 1.0;
    let style = if input.italic { 2 } else { 0 };
    // SAFETY: Source, collection, family text, and output pointers stay valid for this call.
    let result = unsafe {
        ((*(*fallback.as_ptr()).vtable).map_characters)(
            fallback.as_ptr(),
            input.source,
            input.position,
            input.length,
            input.collection.as_ptr(),
            family_z.as_ptr(),
            u32::from(input.weight.clamp(1, 999)),
            style,
            5,
            &mut mapped_length,
            &mut raw_font,
            &mut scale,
        )
    };
    check_hresult(result)?;
    // SAFETY: MapCharacters returns either null or one owned font reference.
    let font = unsafe { ComPtr::from_owned_raw(raw_font) };
    Ok((mapped_length, font, scale))
}

pub(crate) fn font_face(font: &ComPtr<IDWriteFont>) -> Result<ComPtr<IDWriteFontFace>, TextError> {
    let mut output = core::ptr::null_mut();
    // SAFETY: The font pointer is live and the output pointer is writable.
    let result =
        unsafe { ((*(*font.as_ptr()).vtable).create_font_face)(font.as_ptr(), &mut output) };
    check_hresult(result)?;
    // SAFETY: A successful call returns one owned face reference.
    unsafe { ComPtr::from_owned_raw(output) }.ok_or(TextError::BackendUnavailable)
}

pub(crate) fn analyze_text(
    analyzer: &ComPtr<IDWriteTextAnalyzer1>,
    source: *mut IDWriteTextAnalysisSource,
    sink: *mut IDWriteTextAnalysisSink,
    length: u32,
) -> Result<(), TextError> {
    if length == 0 {
        return Ok(());
    }
    let analyzer_base = analyzer.as_ptr().cast::<IDWriteTextAnalyzer>();
    // SAFETY: The source and sink objects remain owned during each synchronous analysis call.
    let script = unsafe {
        ((*(*analyzer.as_ptr()).vtable).base.analyze_script)(analyzer_base, source, 0, length, sink)
    };
    check_hresult(script)?;
    // SAFETY: The same callback pair remains valid for bidi analysis.
    let bidi = unsafe {
        ((*(*analyzer.as_ptr()).vtable).base.analyze_bidi)(analyzer_base, source, 0, length, sink)
    };
    check_hresult(bidi)?;
    // SAFETY: The same callback pair remains valid for line-break analysis.
    let breaks = unsafe {
        ((*(*analyzer.as_ptr()).vtable).base.analyze_line_breakpoints)(
            analyzer_base,
            source,
            0,
            length,
            sink,
        )
    };
    check_hresult(breaks)
}

pub(crate) fn face_metrics(face: &ComPtr<IDWriteFontFace>) -> DWriteFontMetrics {
    let mut metrics = DWriteFontMetrics {
        design_units_per_em: 0,
        ascent: 0,
        descent: 0,
        line_gap: 0,
        cap_height: 0,
        x_height: 0,
        underline_position: 0,
        underline_thickness: 0,
        strikethrough_position: 0,
        strikethrough_thickness: 0,
    };
    // SAFETY: The face pointer and writable metrics record remain valid for this call.
    unsafe { ((*(*face.as_ptr()).vtable).get_metrics)(face.as_ptr(), &mut metrics) };
    metrics
}

/// Returns a glyph's canonical design advance scaled to the requested em size.
pub(crate) fn canonical_glyph_advance(
    face: &ComPtr<IDWriteFontFace>,
    glyph: u16,
    em_size: f32,
) -> Result<f32, TextError> {
    if !em_size.is_finite() || em_size <= 0.0 {
        return Err(TextError::InvalidRasterRequest);
    }
    let mut metrics = DWriteGlyphMetrics {
        left_side_bearing: 0,
        advance_width: 0,
        right_side_bearing: 0,
        top_side_bearing: 0,
        advance_height: 0,
        bottom_side_bearing: 0,
        vertical_origin_y: 0,
    };
    // SAFETY: The face is live, the single glyph index is valid storage, and the metrics output is writable.
    let result = unsafe {
        ((*(*face.as_ptr()).vtable).get_design_glyph_metrics)(
            face.as_ptr(),
            &glyph,
            1,
            &mut metrics,
            0,
        )
    };
    check_hresult(result)?;
    let design_units = f32::from(face_metrics(face).design_units_per_em.max(1));
    Ok(metrics.advance_width as f32 * em_size / design_units)
}

/// Inputs for one one-glyph DirectWrite analysis request.
pub(crate) struct GlyphAnalysisInput<'a> {
    pub(crate) face: &'a ComPtr<IDWriteFontFace>,
    pub(crate) glyph: u16,
    pub(crate) em_size: f32,
    pub(crate) advance: f32,
    pub(crate) offset: DWriteGlyphOffset,
    pub(crate) scale: f32,
    pub(crate) phase_q2: u8,
}

/// Creates a one-glyph raster analysis object for a physical scale and phase.
pub(crate) fn create_glyph_analysis(
    factory: &ComPtr<IDWriteFactory>,
    input: GlyphAnalysisInput<'_>,
) -> Result<ComPtr<IDWriteGlyphRunAnalysis>, TextError> {
    let run = DWriteGlyphRun {
        font_face: input.face.as_ptr(),
        font_em_size: input.em_size,
        glyph_count: 1,
        glyph_indices: &input.glyph,
        glyph_advances: &input.advance,
        glyph_offsets: &input.offset,
        is_sideways: 0,
        bidi_level: 0,
    };
    let phase = f32::from(input.phase_q2 & 3) * 0.25 / input.scale;
    let mut output = core::ptr::null_mut();
    // SAFETY: The run arrays and COM interfaces stay valid for the synchronous factory call.
    let result = unsafe {
        ((*(*factory.as_ptr()).vtable).create_glyph_run_analysis)(
            factory.as_ptr(),
            &run,
            input.scale,
            core::ptr::null(),
            5,
            0,
            phase,
            0.0,
            &mut output,
        )
    };
    check_hresult(result)?;
    // SAFETY: A successful call returns one owned glyph analysis reference.
    unsafe { ComPtr::from_owned_raw(output) }.ok_or(TextError::BackendUnavailable)
}

pub(crate) fn alpha_bounds(
    analysis: &ComPtr<IDWriteGlyphRunAnalysis>,
    cleartype: bool,
) -> Result<DWriteRect, TextError> {
    let mut rect = DWriteRect::default();
    // SAFETY: The analysis pointer and writable rectangle are valid for this call.
    let result = unsafe {
        ((*(*analysis.as_ptr()).vtable).get_alpha_texture_bounds)(
            analysis.as_ptr(),
            if cleartype { 1 } else { 0 },
            &mut rect,
        )
    };
    check_hresult(result)?;
    Ok(rect)
}

pub(crate) fn create_alpha_texture(
    analysis: &ComPtr<IDWriteGlyphRunAnalysis>,
    bounds: DWriteRect,
    cleartype: bool,
    pixels: &mut [u8],
) -> Result<(), TextError> {
    let texture = if cleartype { 1 } else { 0 };
    // SAFETY: The texture buffer length is checked before the call and covers the requested rectangle.
    let result = unsafe {
        ((*(*analysis.as_ptr()).vtable).create_alpha_texture)(
            analysis.as_ptr(),
            texture,
            &bounds,
            pixels.as_mut_ptr(),
            pixels.len() as u32,
        )
    };
    check_hresult(result)
}

fn check_hresult(result: HResult) -> Result<(), TextError> {
    if result < 0 {
        Err(TextError::BackendUnavailable)
    } else {
        Ok(())
    }
}
