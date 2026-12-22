// @author kongweiguang

//! SDK-ordered DirectWrite ABI layouts verified against Windows 10.0.26100.0 dwrite*.h.

#![allow(
    unsafe_code,
    dead_code,
    unreachable_pub,
    reason = "This module preserves complete SDK COM ABI layouts, including unused interface slots."
)]

use core::ffi::c_void;

pub(crate) mod interfaces;
pub(crate) use interfaces::*;

pub type HResult = i32;
pub type Bool = i32;
pub type RawMethod = unsafe extern "system" fn();

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

pub const IID_IUNKNOWN: Guid = guid(0x0000_0000, 0x0000, 0x0000, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
pub const IID_IDWRITE_FACTORY: Guid = guid(
    0xb859_ee5a,
    0xd838,
    0x4b5b,
    [0xa2, 0xe8, 0x1a, 0xdc, 0x7d, 0x93, 0xdb, 0x48],
);
pub const IID_IDWRITE_FACTORY1: Guid = guid(
    0x3057_2f99,
    0xdac6,
    0x41db,
    [0xa1, 0x6e, 0x04, 0x86, 0x30, 0x7e, 0x60, 0x6a],
);
pub const IID_IDWRITE_FACTORY2: Guid = guid(
    0x0439_fc60,
    0xca44,
    0x4994,
    [0x8d, 0xee, 0x3a, 0x9a, 0xf7, 0xb7, 0x32, 0xec],
);
pub const IID_IDWRITE_FONT_COLLECTION: Guid = guid(
    0xa84c_ee02,
    0x3eea,
    0x4eee,
    [0xa8, 0x27, 0x87, 0xc1, 0xa0, 0x2a, 0x0f, 0xcc],
);
pub const IID_IDWRITE_FONT_LIST: Guid = guid(
    0x1a0d_8438,
    0x1d97,
    0x4ec1,
    [0xae, 0xf9, 0xa2, 0xfb, 0x86, 0xed, 0x6a, 0xcb],
);
pub const IID_IDWRITE_FONT_FAMILY: Guid = guid(
    0xda20_d8ef,
    0x812a,
    0x4c43,
    [0x98, 0x02, 0x62, 0xec, 0x4a, 0xbd, 0x7a, 0xdd],
);
pub const IID_IDWRITE_FONT: Guid = guid(
    0xacd1_6696,
    0x8c14,
    0x4f5d,
    [0x87, 0x7e, 0xfe, 0x3f, 0xc1, 0xd3, 0x27, 0x37],
);
pub const IID_IDWRITE_FONT_FACE: Guid = guid(
    0x5f49_804d,
    0x7024,
    0x4d43,
    [0xbf, 0xa9, 0xd2, 0x59, 0x84, 0xf5, 0x38, 0x49],
);
pub const IID_IDWRITE_TEXT_ANALYZER: Guid = guid(
    0xb7e6_163e,
    0x7f46,
    0x43b4,
    [0x84, 0xb3, 0xe4, 0xe6, 0x24, 0x9c, 0x36, 0x5d],
);
pub const IID_IDWRITE_TEXT_ANALYZER1: Guid = guid(
    0x80da_d800,
    0xe21f,
    0x4e83,
    [0x96, 0xce, 0xbf, 0xcc, 0xe5, 0x00, 0xdb, 0x7c],
);
pub const IID_IDWRITE_FONT_FALLBACK: Guid = guid(
    0xefa0_08f9,
    0xf7a1,
    0x48bf,
    [0xb0, 0x5c, 0xf2, 0x24, 0x71, 0x3c, 0xc0, 0xff],
);
pub const IID_IDWRITE_GLYPH_RUN_ANALYSIS: Guid = guid(
    0x7d97_dbf7,
    0xe085,
    0x42d4,
    [0x81, 0xe3, 0x6a, 0x88, 0x3b, 0xde, 0xd1, 0x18],
);
pub const IID_IDWRITE_TEXT_ANALYSIS_SOURCE: Guid = guid(
    0x688e_1a58,
    0x5094,
    0x47c8,
    [0xad, 0xc8, 0xfb, 0xce, 0xa6, 0x0a, 0xe9, 0x2b],
);
pub const IID_IDWRITE_TEXT_ANALYSIS_SINK: Guid = guid(
    0x5810_cd44,
    0x0ca0,
    0x4701,
    [0xb3, 0xfa, 0xbe, 0xc5, 0x18, 0x2a, 0xe4, 0xf6],
);
pub const IID_IDWRITE_NUMBER_SUBSTITUTION: Guid = guid(
    0x1488_5cc9,
    0xbab0,
    0x4f90,
    [0xb6, 0xed, 0x5c, 0x36, 0x6a, 0x2c, 0xd0, 0x3d],
);

const fn guid(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Guid {
    Guid {
        data1,
        data2,
        data3,
        data4,
    }
}

#[repr(C)]
pub struct IUnknownVTable {
    pub query_interface:
        unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> HResult,
    pub add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    pub release: unsafe extern "system" fn(*mut c_void) -> u32,
}

macro_rules! com_interface {
    ($name:ident, $vtable:ident) => {
        #[repr(C)]
        pub struct $name {
            pub vtable: *const $vtable,
        }
    };
}

com_interface!(IDWriteFactory, IDWriteFactoryVTable);
com_interface!(IDWriteFactory2, IDWriteFactory2VTable);
com_interface!(IDWriteFontCollection, IDWriteFontCollectionVTable);
com_interface!(IDWriteFontList, IDWriteFontListVTable);
com_interface!(IDWriteFontFamily, IDWriteFontFamilyVTable);
com_interface!(IDWriteFont, IDWriteFontVTable);
com_interface!(IDWriteFontFace, IDWriteFontFaceVTable);
com_interface!(IDWriteTextAnalyzer, IDWriteTextAnalyzerVTable);
com_interface!(IDWriteTextAnalyzer1, IDWriteTextAnalyzer1VTable);
com_interface!(IDWriteFontFallback, IDWriteFontFallbackVTable);
com_interface!(IDWriteGlyphRunAnalysis, IDWriteGlyphRunAnalysisVTable);
com_interface!(IDWriteTextAnalysisSource, IDWriteTextAnalysisSourceVTable);
com_interface!(IDWriteTextAnalysisSink, IDWriteTextAnalysisSinkVTable);
com_interface!(IDWriteNumberSubstitution, IUnknownVTable);

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DWriteScriptAnalysis {
    pub script: u16,
    pub shapes: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct DWriteLineBreakpoint {
    pub bits: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct DWriteGlyphOffset {
    pub advance_offset: f32,
    pub ascender_offset: f32,
}

#[repr(C)]
pub struct DWriteGlyphRun {
    pub font_face: *mut IDWriteFontFace,
    pub font_em_size: f32,
    pub glyph_count: u32,
    pub glyph_indices: *const u16,
    pub glyph_advances: *const f32,
    pub glyph_offsets: *const DWriteGlyphOffset,
    pub is_sideways: Bool,
    pub bidi_level: u32,
}

#[repr(C)]
pub struct DWriteFontMetrics {
    pub design_units_per_em: u16,
    pub ascent: u16,
    pub descent: u16,
    pub line_gap: i16,
    pub cap_height: u16,
    pub x_height: u16,
    pub underline_position: i16,
    pub underline_thickness: u16,
    pub strikethrough_position: i16,
    pub strikethrough_thickness: u16,
}

#[repr(C)]
pub struct DWriteGlyphMetrics {
    pub left_side_bearing: i32,
    pub advance_width: u32,
    pub right_side_bearing: i32,
    pub top_side_bearing: i32,
    pub advance_height: u32,
    pub bottom_side_bearing: i32,
    pub vertical_origin_y: i32,
}

#[repr(C)]
pub struct DWriteFontFeature {
    pub name_tag: u32,
    pub parameter: u32,
}

#[repr(C)]
pub struct DWriteTypographicFeatures {
    pub features: *mut DWriteFontFeature,
    pub feature_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct DWriteShapingTextProperties {
    pub bits: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct DWriteShapingGlyphProperties {
    pub bits: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DWriteMatrix {
    pub m11: f32,
    pub m12: f32,
    pub m21: f32,
    pub m22: f32,
    pub dx: f32,
    pub dy: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DWriteRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
