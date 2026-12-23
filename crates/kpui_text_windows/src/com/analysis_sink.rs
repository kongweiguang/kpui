// @author kongweiguang

//! Reference-counted DirectWrite text-analysis source and sink callbacks.

#![allow(
    unsafe_code,
    reason = "This module implements native COM callback vtables."
)]

use super::vtables::*;
use super::{register_callback_object, unregister_callback_object};
mod data;
mod reserve;
use core::ffi::c_void;
use core::ptr;
pub(crate) use data::AnalysisData;
use kpui_text::{AllocationReservation, ReservationBackedBuilder};
use reserve::copy_reserved;
use std::sync::atomic::{AtomicU32, Ordering};

const S_OK: HResult = 0;
const E_NOINTERFACE: HResult = 0x8000_4002u32 as i32;
const E_POINTER: HResult = 0x8000_4003u32 as i32;

#[repr(C)]
struct SourceObject {
    vtable: *const IDWriteTextAnalysisSourceVTable,
    references: AtomicU32,
    text: Box<[u16]>,
    locale: Box<[u16]>,
    reading_direction: i32,
    _text_reservation: AllocationReservation,
    _locale_reservation: AllocationReservation,
}

#[repr(C)]
struct SinkObject {
    vtable: *const IDWriteTextAnalysisSinkVTable,
    references: AtomicU32,
    scripts: Vec<DWriteScriptAnalysis>,
    bidi_levels: Vec<u8>,
    breaks: Vec<DWriteLineBreakpoint>,
    _script_reservation: AllocationReservation,
    _bidi_reservation: AllocationReservation,
    _break_reservation: AllocationReservation,
}

static SOURCE_VTABLE: IDWriteTextAnalysisSourceVTable = IDWriteTextAnalysisSourceVTable {
    base: IUnknownVTable {
        query_interface: source_query_interface,
        add_ref: source_add_ref,
        release: source_release,
    },
    get_text_at_position: source_get_text_at,
    get_text_before_position: source_get_text_before,
    get_paragraph_reading_direction: source_reading_direction,
    get_locale_name: source_locale,
    get_number_substitution: source_number_substitution,
};

static SINK_VTABLE: IDWriteTextAnalysisSinkVTable = IDWriteTextAnalysisSinkVTable {
    base: IUnknownVTable {
        query_interface: sink_query_interface,
        add_ref: sink_add_ref,
        release: sink_release,
    },
    set_script_analysis: sink_set_script,
    set_line_breakpoints: sink_set_breaks,
    set_bidi_level: sink_set_bidi,
    set_number_substitution: sink_set_number_substitution,
};

/// Owns the initial COM reference to one immutable UTF-16 text source.
pub(crate) struct AnalysisSource {
    pointer: *mut IDWriteTextAnalysisSource,
}

impl AnalysisSource {
    /// Creates a contiguous source after reserving both encoded text and locale buffers.
    pub(crate) fn new(
        text: &[u16],
        locale: &str,
        right_to_left: bool,
        builder: &ReservationBackedBuilder,
    ) -> Result<Self, crate::TextError> {
        let locale_len = locale.encode_utf16().count().saturating_add(1);
        let text_reservation =
            builder.reserve_allocation(text.len().saturating_mul(size_of::<u16>()))?;
        let locale_reservation =
            builder.reserve_allocation(locale_len.saturating_mul(size_of::<u16>()))?;
        let text = copy_reserved(text)?;
        let mut locale_units = Vec::new();
        locale_units
            .try_reserve_exact(locale_len)
            .map_err(|_| crate::TextError::BudgetExhausted)?;
        locale_units.extend(locale.encode_utf16());
        locale_units.push(0);
        let object = Box::new(SourceObject {
            vtable: &SOURCE_VTABLE,
            references: AtomicU32::new(1),
            text: text.into_boxed_slice(),
            locale: locale_units.into_boxed_slice(),
            reading_direction: i32::from(right_to_left),
            _text_reservation: text_reservation,
            _locale_reservation: locale_reservation,
        });
        register_callback_object();
        Ok(Self {
            pointer: Box::into_raw(object).cast(),
        })
    }

    /// Returns the borrowed ABI pointer for a synchronous analyzer call.
    pub(crate) fn as_raw(&self) -> *mut IDWriteTextAnalysisSource {
        self.pointer
    }
}

impl Drop for AnalysisSource {
    fn drop(&mut self) {
        // SAFETY: This owner retains the initial COM reference until its drop.
        unsafe { source_release(self.pointer.cast()) };
    }
}

/// Owns analysis output populated synchronously by DirectWrite sink callbacks.
pub(crate) struct AnalysisSink {
    pointer: *mut IDWriteTextAnalysisSink,
}

impl AnalysisSink {
    /// Allocates per-unit output arrays only after their capacities are reserved.
    pub(crate) fn new(
        text_units: usize,
        builder: &ReservationBackedBuilder,
    ) -> Result<Self, crate::TextError> {
        let script_reservation = builder
            .reserve_allocation(text_units.saturating_mul(size_of::<DWriteScriptAnalysis>()))?;
        let bidi_reservation = builder.reserve_allocation(text_units)?;
        let break_reservation = builder
            .reserve_allocation(text_units.saturating_mul(size_of::<DWriteLineBreakpoint>()))?;
        let object = Box::new(SinkObject {
            vtable: &SINK_VTABLE,
            references: AtomicU32::new(1),
            scripts: vec![
                DWriteScriptAnalysis {
                    script: 0,
                    shapes: 0,
                };
                text_units
            ],
            bidi_levels: vec![0; text_units],
            breaks: vec![DWriteLineBreakpoint::default(); text_units],
            _script_reservation: script_reservation,
            _bidi_reservation: bidi_reservation,
            _break_reservation: break_reservation,
        });
        register_callback_object();
        Ok(Self {
            pointer: Box::into_raw(object).cast(),
        })
    }

    /// Returns the borrowed ABI pointer for a synchronous analyzer call.
    pub(crate) fn as_raw(&self) -> *mut IDWriteTextAnalysisSink {
        self.pointer
    }

    /// Copies analysis output after reserving its three result arrays.
    pub(crate) fn snapshot(
        &self,
        builder: &ReservationBackedBuilder,
    ) -> Result<AnalysisData, crate::TextError> {
        // SAFETY: The owning handle keeps the callback object alive and no callbacks are active here.
        let object = unsafe { &*self.pointer.cast::<SinkObject>() };
        let bytes = object
            .scripts
            .len()
            .saturating_mul(size_of::<DWriteScriptAnalysis>())
            .saturating_add(object.bidi_levels.len())
            .saturating_add(
                object
                    .breaks
                    .len()
                    .saturating_mul(size_of::<DWriteLineBreakpoint>()),
            );
        let reservation = builder.reserve_allocation(bytes)?;
        Ok(AnalysisData {
            scripts: object.scripts.clone(),
            bidi_levels: object.bidi_levels.clone(),
            breaks: object.breaks.clone(),
            _reservation: reservation,
        })
    }
}

impl Drop for AnalysisSink {
    fn drop(&mut self) {
        // SAFETY: This owner retains the initial COM reference until its drop.
        unsafe { sink_release(self.pointer.cast()) };
    }
}

unsafe extern "system" fn source_query_interface(
    this: *mut c_void,
    iid: *const Guid,
    output: *mut *mut c_void,
) -> HResult {
    if this.is_null() || iid.is_null() || output.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM supplies valid object, IID, and output pointers to QueryInterface.
    let requested = unsafe { *iid };
    if requested != IID_IUNKNOWN && requested != IID_IDWRITE_TEXT_ANALYSIS_SOURCE {
        // SAFETY: The output pointer was validated above and is writable.
        unsafe { *output = ptr::null_mut() };
        return E_NOINTERFACE;
    }
    // SAFETY: The requested interface shares this object's first-field vtable.
    unsafe { *output = this };
    // SAFETY: QueryInterface returns a new owned reference to the same live object.
    unsafe { source_add_ref(this) };
    S_OK
}

unsafe extern "system" fn source_add_ref(this: *mut c_void) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: COM invokes AddRef only on a live SourceObject interface pointer.
    let object = unsafe { &*this.cast::<SourceObject>() };
    object
        .references
        .fetch_add(1, Ordering::Relaxed)
        .saturating_add(1)
}

unsafe extern "system" fn source_release(this: *mut c_void) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: COM invokes Release only while this object's reference count is nonzero.
    let object = unsafe { &*this.cast::<SourceObject>() };
    let remaining = object
        .references
        .fetch_sub(1, Ordering::Release)
        .saturating_sub(1);
    if remaining == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        // SAFETY: The final Release uniquely owns the original Box allocation.
        unsafe { drop(Box::from_raw(this.cast::<SourceObject>())) };
        unregister_callback_object();
    }
    remaining
}

unsafe extern "system" fn source_get_text_at(
    this: *mut IDWriteTextAnalysisSource,
    position: u32,
    text: *mut *const u16,
    length: *mut u32,
) -> HResult {
    if this.is_null() || text.is_null() || length.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM supplies a live source object and writable output pointers.
    let object = unsafe { &*this.cast::<SourceObject>() };
    let start = position as usize;
    if start >= object.text.len() {
        // SAFETY: Both output pointers were validated above.
        unsafe {
            *text = ptr::null();
            *length = 0;
        };
        return S_OK;
    }
    // SAFETY: start is in range and output pointers remain writable.
    unsafe {
        *text = object.text.as_ptr().add(start);
        *length = (object.text.len() - start) as u32;
    }
    S_OK
}

unsafe extern "system" fn source_get_text_before(
    this: *mut IDWriteTextAnalysisSource,
    position: u32,
    text: *mut *const u16,
    length: *mut u32,
) -> HResult {
    if this.is_null() || text.is_null() || length.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM supplies a live source object and writable output pointers.
    let object = unsafe { &*this.cast::<SourceObject>() };
    let end = position as usize;
    if end == 0 || end > object.text.len() {
        // SAFETY: Both output pointers were validated above.
        unsafe {
            *text = ptr::null();
            *length = 0;
        };
        return S_OK;
    }
    // SAFETY: end is within the text buffer and output pointers remain writable.
    unsafe {
        *text = object.text.as_ptr();
        *length = end as u32;
    };
    S_OK
}

unsafe extern "system" fn source_reading_direction(this: *mut IDWriteTextAnalysisSource) -> i32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: COM invokes this callback on a live source object.
    unsafe { (*this.cast::<SourceObject>()).reading_direction }
}

unsafe extern "system" fn source_locale(
    this: *mut IDWriteTextAnalysisSource,
    position: u32,
    length: *mut u32,
    locale: *mut *const u16,
) -> HResult {
    if this.is_null() || length.is_null() || locale.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM supplies a live source object and writable output pointers.
    let object = unsafe { &*this.cast::<SourceObject>() };
    let text_len = object.text.len();
    if position as usize >= text_len {
        // SAFETY: Both output pointers were validated above.
        unsafe {
            *length = 0;
            *locale = object.locale.as_ptr();
        };
        return S_OK;
    }
    // SAFETY: Output pointers are writable and the locale allocation is stable.
    unsafe {
        *length = (text_len - position as usize) as u32;
        *locale = object.locale.as_ptr();
    };
    S_OK
}

unsafe extern "system" fn source_number_substitution(
    this: *mut IDWriteTextAnalysisSource,
    _position: u32,
    length: *mut u32,
    substitution: *mut *mut IDWriteNumberSubstitution,
) -> HResult {
    if this.is_null() || length.is_null() || substitution.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM supplies writable outputs for a live source object.
    unsafe {
        *length = u32::MAX;
        *substitution = ptr::null_mut();
    };
    S_OK
}

unsafe extern "system" fn sink_query_interface(
    this: *mut c_void,
    iid: *const Guid,
    output: *mut *mut c_void,
) -> HResult {
    if this.is_null() || iid.is_null() || output.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM supplies valid object, IID, and output pointers to QueryInterface.
    let requested = unsafe { *iid };
    if requested != IID_IUNKNOWN && requested != IID_IDWRITE_TEXT_ANALYSIS_SINK {
        // SAFETY: The output pointer was validated above and is writable.
        unsafe { *output = ptr::null_mut() };
        return E_NOINTERFACE;
    }
    // SAFETY: The requested interface shares this object's first-field vtable.
    unsafe { *output = this };
    // SAFETY: QueryInterface returns a new owned reference to the same live object.
    unsafe { sink_add_ref(this) };
    S_OK
}

unsafe extern "system" fn sink_add_ref(this: *mut c_void) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: COM invokes AddRef only on a live SinkObject interface pointer.
    let object = unsafe { &*this.cast::<SinkObject>() };
    object
        .references
        .fetch_add(1, Ordering::Relaxed)
        .saturating_add(1)
}

unsafe extern "system" fn sink_release(this: *mut c_void) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: COM invokes Release only while this object's reference count is nonzero.
    let object = unsafe { &*this.cast::<SinkObject>() };
    let remaining = object
        .references
        .fetch_sub(1, Ordering::Release)
        .saturating_sub(1);
    if remaining == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        // SAFETY: The final Release uniquely owns the original Box allocation.
        unsafe { drop(Box::from_raw(this.cast::<SinkObject>())) };
        unregister_callback_object();
    }
    remaining
}

unsafe extern "system" fn sink_set_script(
    this: *mut IDWriteTextAnalysisSink,
    position: u32,
    length: u32,
    script: *const DWriteScriptAnalysis,
) -> HResult {
    if this.is_null() || script.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM supplies a live sink, valid analysis record, and an analyzer-bounded range.
    let object = unsafe { &mut *this.cast::<SinkObject>() };
    let start = position as usize;
    let end = start
        .saturating_add(length as usize)
        .min(object.scripts.len());
    if start <= end {
        // SAFETY: The source record is readable and the destination slice is within the vector.
        let value = unsafe { *script };
        object.scripts[start..end].fill(value);
    }
    S_OK
}

unsafe extern "system" fn sink_set_breaks(
    this: *mut IDWriteTextAnalysisSink,
    position: u32,
    length: u32,
    breaks: *const DWriteLineBreakpoint,
) -> HResult {
    if this.is_null() || (breaks.is_null() && length != 0) {
        return E_POINTER;
    }
    // SAFETY: COM supplies a live sink and a source array covering the requested range.
    let object = unsafe { &mut *this.cast::<SinkObject>() };
    let start = position as usize;
    let count = (length as usize).min(object.breaks.len().saturating_sub(start));
    if count != 0 && start <= object.breaks.len() {
        // SAFETY: `count` fits both the analyzer-provided source and destination slices.
        let source = unsafe { core::slice::from_raw_parts(breaks, count) };
        object.breaks[start..start + count].copy_from_slice(source);
    }
    S_OK
}

unsafe extern "system" fn sink_set_bidi(
    this: *mut IDWriteTextAnalysisSink,
    position: u32,
    length: u32,
    _explicit_level: u8,
    resolved_level: u8,
) -> HResult {
    if this.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM supplies a live sink and an analyzer-bounded UTF-16 range.
    let object = unsafe { &mut *this.cast::<SinkObject>() };
    let start = position as usize;
    let end = start
        .saturating_add(length as usize)
        .min(object.bidi_levels.len());
    if start <= end {
        object.bidi_levels[start..end].fill(resolved_level);
    }
    S_OK
}

unsafe extern "system" fn sink_set_number_substitution(
    this: *mut IDWriteTextAnalysisSink,
    _position: u32,
    _length: u32,
    _substitution: *mut IDWriteNumberSubstitution,
) -> HResult {
    if this.is_null() { E_POINTER } else { S_OK }
}
