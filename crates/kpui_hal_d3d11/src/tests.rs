// @author kongweiguang

use super::*;

mod recovery;
mod rendering;

/// Preserves the public WARP adapter identifiers while accepting DXGI software flags.
#[test]
fn warp_adapter_detection_covers_pci_and_software_flag() {
    assert!(is_warp_adapter(0x1414, 0x008c, false));
    assert!(is_warp_adapter(0, 0, true));
    assert!(!is_warp_adapter(0x10de, 0x2684, false));
}

/// Checks a shared ledger clone permits preparing while the backend remains mutably borrowed.
#[test]
fn shared_ledger_separates_frame_resource_and_backend_borrows() {
    let mut backend = D3D11Backend::new();
    let ledger = backend.shared_ledger();
    assert_eq!(ledger.id(), backend.ledger().id());

    let mut resources = kpui_render::FrameResources::new(&ledger);
    let plan = kpui_scene::FramePlan::default();
    let frame = kpui_render::RenderBackend::prepare(&mut backend, &plan, &mut resources)
        .expect("empty plan should prepare against the shared ledger");
    assert_eq!(frame.revision(), plan.revision());
}

/// Non-Windows builds retain deterministic metadata without a D3D compiler DLL dependency.
#[cfg(not(windows))]
#[test]
fn non_windows_shader_metadata_is_the_empty_deterministic_stub() {
    assert_eq!(AOT_SHADER_BYTES, 0);
    assert_eq!(AOT_SHADER_COUNT, 0);
    assert!(!AOT_DXBC_VALIDATED);
}

/// Confirms all nine embedded stripped bytecodes fit the 60KB budget and pass DXBC container validation.
#[cfg(windows)]
#[test]
fn stripped_sm50_shader_table_is_complete_and_under_budget() {
    const BLOBS: [&[u8]; 9] = [
        include_bytes!(concat!(env!("OUT_DIR"), "/quad_vs_main.cso")),
        include_bytes!(concat!(env!("OUT_DIR"), "/quad_ps_main.cso")),
        include_bytes!(concat!(env!("OUT_DIR"), "/mono_glyph_vs_main.cso")),
        include_bytes!(concat!(env!("OUT_DIR"), "/mono_glyph_ps_main.cso")),
        include_bytes!(concat!(env!("OUT_DIR"), "/mono_glyph_ps_cleartype.cso")),
        include_bytes!(concat!(env!("OUT_DIR"), "/color_sprite_vs_main.cso")),
        include_bytes!(concat!(env!("OUT_DIR"), "/color_sprite_ps_main.cso")),
        include_bytes!(concat!(env!("OUT_DIR"), "/composite_vs_main.cso")),
        include_bytes!(concat!(env!("OUT_DIR"), "/composite_ps_main.cso")),
    ];
    assert_eq!(AOT_SHADER_COUNT, BLOBS.len());
    const {
        assert!(AOT_DXBC_VALIDATED);
    }
    let byte_count = std::hint::black_box(AOT_SHADER_BYTES);
    assert!(byte_count > 0 && byte_count < 61_440);
    assert_eq!(
        BLOBS.iter().map(|blob| blob.len()).sum::<usize>(),
        AOT_SHADER_BYTES
    );
    for bytecode in BLOBS {
        assert!(valid_dxbc_container(bytecode));
    }
}

#[cfg(windows)]
fn valid_dxbc_container(bytes: &[u8]) -> bool {
    let Some(total) = read_u32(bytes, 24) else {
        return false;
    };
    let Some(count) = read_u32(bytes, 28) else {
        return false;
    };
    if bytes.get(..4) != Some(b"DXBC") || total as usize != bytes.len() {
        return false;
    }
    let Some(table_end) = 32usize.checked_add(count as usize * 4) else {
        return false;
    };
    if table_end > bytes.len() {
        return false;
    }
    (0..count).all(|index| {
        let Some(offset) = read_u32(bytes, 32 + index as usize * 4) else {
            return false;
        };
        let offset = offset as usize;
        if offset < table_end {
            return false;
        }
        let Some(length) = read_u32(bytes, offset.saturating_add(4)) else {
            return false;
        };
        offset
            .checked_add(8)
            .and_then(|start| start.checked_add(length as usize))
            .is_some_and(|end| end <= bytes.len())
    })
}

#[cfg(windows)]
fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let field: [u8; 4] = bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_le_bytes(field))
}
