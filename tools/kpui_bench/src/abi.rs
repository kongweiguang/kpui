// @author kongweiguang
#![deny(unsafe_code)]

//! Baseline ABI size assertions are isolated so the Integration Owner can update them after WP-04.

use kpui_ext::{
    SPEC_ACTION_RECORD_LEN, SPEC_CHUNK_HEADER_LEN, SPEC_NODE_RECORD_LEN, SpecActionRecordV1,
    SpecChunkHeader, SpecNodeRecordV1,
};
use kpui_kernel::{ActionBinding, PropBinding, Slot};
use kpui_layout::{BlockSummary, LayoutBox, LayoutMemo};
use kpui_scene::{GlyphInstance, QuadInstance, RetainedGlyph};
use std::mem::{align_of, size_of};

/// Checks the frozen Wave-1 ABI sizes consumed by the WP-02 benchmark.
pub(crate) fn check_abi_invariants() -> Result<(), String> {
    let checks = [
        ("Slot", size_of::<Slot>(), 32),
        ("ActionBinding", size_of::<ActionBinding>(), 16),
        ("PropBinding", size_of::<PropBinding>(), 16),
        ("LayoutBox", size_of::<LayoutBox>(), 32),
        ("LayoutMemo", size_of::<LayoutMemo>(), 16),
        ("BlockSummary", size_of::<BlockSummary>(), 16),
        ("QuadInstance", size_of::<QuadInstance>(), 48),
        ("GlyphInstance", size_of::<GlyphInstance>(), 32),
        ("RetainedGlyph", size_of::<RetainedGlyph>(), 32),
        (
            "SpecChunkHeader",
            size_of::<SpecChunkHeader>(),
            SPEC_CHUNK_HEADER_LEN,
        ),
        (
            "SpecNodeRecordV1",
            size_of::<SpecNodeRecordV1>(),
            SPEC_NODE_RECORD_LEN,
        ),
        (
            "SpecActionRecordV1",
            size_of::<SpecActionRecordV1>(),
            SPEC_ACTION_RECORD_LEN,
        ),
    ];
    for (name, actual, expected) in checks {
        if actual != expected {
            return Err(format!(
                "ABI size mismatch for {name}: got {actual}B, expected {expected}B"
            ));
        }
    }
    let aligns = [
        ("Slot", align_of::<Slot>(), 8),
        ("ActionBinding", align_of::<ActionBinding>(), 8),
        ("PropBinding", align_of::<PropBinding>(), 8),
        ("LayoutBox", align_of::<LayoutBox>(), 4),
        ("LayoutMemo", align_of::<LayoutMemo>(), 8),
        ("BlockSummary", align_of::<BlockSummary>(), 8),
        ("QuadInstance", align_of::<QuadInstance>(), 4),
        ("GlyphInstance", align_of::<GlyphInstance>(), 4),
        ("RetainedGlyph", align_of::<RetainedGlyph>(), 8),
        ("SpecChunkHeader", align_of::<SpecChunkHeader>(), 8),
        ("SpecNodeRecordV1", align_of::<SpecNodeRecordV1>(), 8),
        ("SpecActionRecordV1", align_of::<SpecActionRecordV1>(), 8),
    ];
    for (name, actual, expected) in aligns {
        if actual != expected {
            return Err(format!(
                "ABI alignment mismatch for {name}: got {actual}B, expected {expected}B"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms ABI assertions match the current Wave-1 baseline before WP-04 integration.
    #[test]
    fn wave_one_abi_layout_matches_contract() {
        assert_eq!(check_abi_invariants(), Ok(()));
    }
}
