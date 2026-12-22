// @author kongweiguang

//! DirectWrite COM vtable order copied from the Windows SDK interface declarations.

#![allow(
    unsafe_code,
    dead_code,
    unreachable_pub,
    reason = "The complete SDK slot sequence includes methods not called by this backend."
)]

use super::*;

pub type AnalyzeScript = unsafe extern "system" fn(
    *mut IDWriteTextAnalyzer,
    *mut IDWriteTextAnalysisSource,
    u32,
    u32,
    *mut IDWriteTextAnalysisSink,
) -> HResult;
pub type AnalyzeBidi = AnalyzeScript;
pub type AnalyzeLineBreakpoints = AnalyzeScript;
pub type GetGlyphs = unsafe extern "system" fn(
    *mut IDWriteTextAnalyzer,
    *const u16,
    u32,
    *mut IDWriteFontFace,
    Bool,
    Bool,
    *const DWriteScriptAnalysis,
    *const u16,
    *mut IDWriteNumberSubstitution,
    *const *const DWriteTypographicFeatures,
    *const u32,
    u32,
    u32,
    *mut u16,
    *mut DWriteShapingTextProperties,
    *mut u16,
    *mut DWriteShapingGlyphProperties,
    *mut u32,
) -> HResult;
pub type GetGlyphPlacements = unsafe extern "system" fn(
    *mut IDWriteTextAnalyzer,
    *const u16,
    *const u16,
    *mut DWriteShapingTextProperties,
    u32,
    *const u16,
    *const DWriteShapingGlyphProperties,
    u32,
    *mut IDWriteFontFace,
    f32,
    Bool,
    Bool,
    *const DWriteScriptAnalysis,
    *const u16,
    *const *const DWriteTypographicFeatures,
    *const u32,
    u32,
    *mut f32,
    *mut DWriteGlyphOffset,
) -> HResult;

#[repr(C)]
pub struct IDWriteTextAnalyzerVTable {
    pub base: IUnknownVTable,
    pub analyze_script: AnalyzeScript,
    pub analyze_bidi: AnalyzeBidi,
    pub analyze_number_substitution: AnalyzeScript,
    pub analyze_line_breakpoints: AnalyzeLineBreakpoints,
    pub get_glyphs: GetGlyphs,
    pub get_glyph_placements: GetGlyphPlacements,
    pub get_gdi_compatible_glyph_placements: RawMethod,
}

#[repr(C)]
pub struct IDWriteTextAnalyzer1VTable {
    pub base: IDWriteTextAnalyzerVTable,
    pub apply_character_spacing: RawMethod,
    pub get_baseline: RawMethod,
    pub analyze_vertical_glyph_orientation: RawMethod,
    pub get_glyph_orientation_transform: RawMethod,
    pub get_script_properties: RawMethod,
    pub get_text_complexity: RawMethod,
    pub get_justification_opportunities: RawMethod,
    pub justify_glyph_advances: RawMethod,
    pub get_justified_glyphs: RawMethod,
}

pub type GetSystemFontCollection = unsafe extern "system" fn(
    *mut IDWriteFactory,
    *mut *mut IDWriteFontCollection,
    Bool,
) -> HResult;
pub type CreateTextAnalyzer =
    unsafe extern "system" fn(*mut IDWriteFactory, *mut *mut IDWriteTextAnalyzer) -> HResult;
pub type CreateGlyphRunAnalysis = unsafe extern "system" fn(
    *mut IDWriteFactory,
    *const DWriteGlyphRun,
    f32,
    *const DWriteMatrix,
    i32,
    i32,
    f32,
    f32,
    *mut *mut IDWriteGlyphRunAnalysis,
) -> HResult;

#[repr(C)]
pub struct IDWriteFactoryVTable {
    pub base: IUnknownVTable,
    pub get_system_font_collection: GetSystemFontCollection,
    pub create_custom_font_collection: RawMethod,
    pub register_font_collection_loader: RawMethod,
    pub unregister_font_collection_loader: RawMethod,
    pub create_font_file_reference: RawMethod,
    pub create_custom_font_file_reference: RawMethod,
    pub create_font_face: RawMethod,
    pub create_rendering_params: RawMethod,
    pub create_monitor_rendering_params: RawMethod,
    pub create_custom_rendering_params: RawMethod,
    pub register_font_file_loader: RawMethod,
    pub unregister_font_file_loader: RawMethod,
    pub create_text_format: RawMethod,
    pub create_typography: RawMethod,
    pub get_gdi_interop: RawMethod,
    pub create_text_layout: RawMethod,
    pub create_gdi_compatible_text_layout: RawMethod,
    pub create_ellipsis_trimming_sign: RawMethod,
    pub create_text_analyzer: CreateTextAnalyzer,
    pub create_number_substitution: RawMethod,
    pub create_glyph_run_analysis: CreateGlyphRunAnalysis,
}

#[repr(C)]
pub struct IDWriteFactory1VTable {
    pub base: IDWriteFactoryVTable,
    pub get_eudc_font_collection: RawMethod,
    pub create_custom_rendering_params1: RawMethod,
}

pub type GetSystemFontFallback =
    unsafe extern "system" fn(*mut IDWriteFactory2, *mut *mut IDWriteFontFallback) -> HResult;

#[repr(C)]
pub struct IDWriteFactory2VTable {
    pub base: IDWriteFactory1VTable,
    pub get_system_font_fallback: GetSystemFontFallback,
    pub create_font_fallback_builder: RawMethod,
    pub translate_color_glyph_run: RawMethod,
    pub create_custom_rendering_params2: RawMethod,
    pub create_glyph_run_analysis2: RawMethod,
}

pub type GetFontFamily = unsafe extern "system" fn(
    *mut IDWriteFontCollection,
    u32,
    *mut *mut IDWriteFontFamily,
) -> HResult;
pub type FindFamilyName = unsafe extern "system" fn(
    *mut IDWriteFontCollection,
    *const u16,
    *mut u32,
    *mut Bool,
) -> HResult;

#[repr(C)]
pub struct IDWriteFontCollectionVTable {
    pub base: IUnknownVTable,
    pub get_font_family_count: unsafe extern "system" fn(*mut IDWriteFontCollection) -> u32,
    pub get_font_family: GetFontFamily,
    pub find_family_name: FindFamilyName,
    pub get_font_from_font_face: RawMethod,
}

#[repr(C)]
pub struct IDWriteFontListVTable {
    pub base: IUnknownVTable,
    pub get_font_collection: RawMethod,
    pub get_font_count: RawMethod,
    pub get_font: RawMethod,
}

pub type GetFirstMatchingFont = unsafe extern "system" fn(
    *mut IDWriteFontFamily,
    u32,
    u32,
    u32,
    *mut *mut IDWriteFont,
) -> HResult;

#[repr(C)]
pub struct IDWriteFontFamilyVTable {
    pub base: IDWriteFontListVTable,
    pub get_family_names: RawMethod,
    pub get_first_matching_font: GetFirstMatchingFont,
    pub get_matching_fonts: RawMethod,
}

pub type HasCharacter = unsafe extern "system" fn(*mut IDWriteFont, u32, *mut Bool) -> HResult;
pub type CreateFontFace =
    unsafe extern "system" fn(*mut IDWriteFont, *mut *mut IDWriteFontFace) -> HResult;

#[repr(C)]
pub struct IDWriteFontVTable {
    pub base: IUnknownVTable,
    pub get_font_family: RawMethod,
    pub get_weight: RawMethod,
    pub get_stretch: RawMethod,
    pub get_style: RawMethod,
    pub is_symbol_font: RawMethod,
    pub get_face_names: RawMethod,
    pub get_informational_strings: RawMethod,
    pub get_simulations: RawMethod,
    pub get_metrics: RawMethod,
    pub has_character: HasCharacter,
    pub create_font_face: CreateFontFace,
}

#[repr(C)]
pub struct IDWriteFontFaceVTable {
    pub base: IUnknownVTable,
    pub get_type: RawMethod,
    pub get_files: RawMethod,
    pub get_index: RawMethod,
    pub get_simulations: RawMethod,
    pub is_symbol_font: RawMethod,
    pub get_metrics: unsafe extern "system" fn(*mut IDWriteFontFace, *mut DWriteFontMetrics),
    pub get_glyph_count: RawMethod,
    pub get_design_glyph_metrics: unsafe extern "system" fn(
        *mut IDWriteFontFace,
        *const u16,
        u32,
        *mut DWriteGlyphMetrics,
        Bool,
    ) -> HResult,
    pub get_glyph_indices: RawMethod,
    pub try_get_font_table: RawMethod,
    pub release_font_table: RawMethod,
    pub get_glyph_run_outline: RawMethod,
    pub get_recommended_rendering_mode: RawMethod,
    pub get_gdi_compatible_metrics: RawMethod,
    pub get_gdi_compatible_glyph_metrics: RawMethod,
}

pub type MapCharacters = unsafe extern "system" fn(
    *mut IDWriteFontFallback,
    *mut IDWriteTextAnalysisSource,
    u32,
    u32,
    *mut IDWriteFontCollection,
    *const u16,
    u32,
    u32,
    u32,
    *mut u32,
    *mut *mut IDWriteFont,
    *mut f32,
) -> HResult;

#[repr(C)]
pub struct IDWriteFontFallbackVTable {
    pub base: IUnknownVTable,
    pub map_characters: MapCharacters,
}

pub type GetAlphaTextureBounds =
    unsafe extern "system" fn(*mut IDWriteGlyphRunAnalysis, i32, *mut DWriteRect) -> HResult;
pub type CreateAlphaTexture = unsafe extern "system" fn(
    *mut IDWriteGlyphRunAnalysis,
    i32,
    *const DWriteRect,
    *mut u8,
    u32,
) -> HResult;

#[repr(C)]
pub struct IDWriteGlyphRunAnalysisVTable {
    pub base: IUnknownVTable,
    pub get_alpha_texture_bounds: GetAlphaTextureBounds,
    pub create_alpha_texture: CreateAlphaTexture,
    pub get_alpha_blend_params: RawMethod,
}

pub type GetTextAtPosition = unsafe extern "system" fn(
    *mut IDWriteTextAnalysisSource,
    u32,
    *mut *const u16,
    *mut u32,
) -> HResult;
pub type GetTextBeforePosition = GetTextAtPosition;
pub type GetLocaleName = unsafe extern "system" fn(
    *mut IDWriteTextAnalysisSource,
    u32,
    *mut u32,
    *mut *const u16,
) -> HResult;
pub type GetNumberSubstitution = unsafe extern "system" fn(
    *mut IDWriteTextAnalysisSource,
    u32,
    *mut u32,
    *mut *mut IDWriteNumberSubstitution,
) -> HResult;

#[repr(C)]
pub struct IDWriteTextAnalysisSourceVTable {
    pub base: IUnknownVTable,
    pub get_text_at_position: GetTextAtPosition,
    pub get_text_before_position: GetTextBeforePosition,
    pub get_paragraph_reading_direction:
        unsafe extern "system" fn(*mut IDWriteTextAnalysisSource) -> i32,
    pub get_locale_name: GetLocaleName,
    pub get_number_substitution: GetNumberSubstitution,
}

pub type SetScriptAnalysis = unsafe extern "system" fn(
    *mut IDWriteTextAnalysisSink,
    u32,
    u32,
    *const DWriteScriptAnalysis,
) -> HResult;
pub type SetLineBreakpoints = unsafe extern "system" fn(
    *mut IDWriteTextAnalysisSink,
    u32,
    u32,
    *const DWriteLineBreakpoint,
) -> HResult;
pub type SetBidiLevel =
    unsafe extern "system" fn(*mut IDWriteTextAnalysisSink, u32, u32, u8, u8) -> HResult;
pub type SetNumberSubstitution = unsafe extern "system" fn(
    *mut IDWriteTextAnalysisSink,
    u32,
    u32,
    *mut IDWriteNumberSubstitution,
) -> HResult;

#[repr(C)]
pub struct IDWriteTextAnalysisSinkVTable {
    pub base: IUnknownVTable,
    pub set_script_analysis: SetScriptAnalysis,
    pub set_line_breakpoints: SetLineBreakpoints,
    pub set_bidi_level: SetBidiLevel,
    pub set_number_substitution: SetNumberSubstitution,
}
