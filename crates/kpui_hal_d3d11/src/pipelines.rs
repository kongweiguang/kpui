// @author kongweiguang

//! Embedded stripped Shader Model 5 bytecode and native D3D11 pipeline objects.

include!(concat!(env!("OUT_DIR"), "/shader_metadata.rs"));

#[cfg(windows)]
mod native {
    use super::{AOT_SHADER_BYTES, AOT_SHADER_COUNT};
    use crate::com::{ComPtr, create_blend_state, create_pixel_shader, create_vertex_shader};

    const QUAD_VS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/quad_vs_main.cso"));
    const QUAD_PS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/quad_ps_main.cso"));
    const MONO_VS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mono_glyph_vs_main.cso"));
    const MONO_PS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mono_glyph_ps_main.cso"));
    const CLEARTYPE_PS: &[u8] =
        include_bytes!(concat!(env!("OUT_DIR"), "/mono_glyph_ps_cleartype.cso"));
    const SPRITE_VS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/color_sprite_vs_main.cso"));
    const SPRITE_PS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/color_sprite_ps_main.cso"));
    const COMPOSITE_VS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/composite_vs_main.cso"));
    const COMPOSITE_PS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/composite_ps_main.cso"));

    /// Owns the four core AOT pipelines and both required blend states.
    #[derive(Debug)]
    pub(crate) struct PipelineSet {
        pub(crate) quad_vs: ComPtr,
        pub(crate) quad_ps: ComPtr,
        pub(crate) mono_vs: ComPtr,
        pub(crate) mono_ps: ComPtr,
        pub(crate) cleartype_ps: ComPtr,
        pub(crate) sprite_vs: ComPtr,
        pub(crate) sprite_ps: ComPtr,
        pub(crate) composite_vs: ComPtr,
        pub(crate) composite_ps: ComPtr,
        pub(crate) src_over: ComPtr,
        pub(crate) cleartype_blend: ComPtr,
    }

    impl PipelineSet {
        /// Creates the compiled shader objects and alpha-correct blend states for one device.
        pub(crate) fn new(device: &ComPtr) -> Result<Self, i32> {
            validate_shader_table()?;
            Ok(Self {
                quad_vs: create_vertex_shader(device, QUAD_VS)?,
                quad_ps: create_pixel_shader(device, QUAD_PS)?,
                mono_vs: create_vertex_shader(device, MONO_VS)?,
                mono_ps: create_pixel_shader(device, MONO_PS)?,
                cleartype_ps: create_pixel_shader(device, CLEARTYPE_PS)?,
                sprite_vs: create_vertex_shader(device, SPRITE_VS)?,
                sprite_ps: create_pixel_shader(device, SPRITE_PS)?,
                composite_vs: create_vertex_shader(device, COMPOSITE_VS)?,
                composite_ps: create_pixel_shader(device, COMPOSITE_PS)?,
                src_over: create_blend_state(device, false)?,
                cleartype_blend: create_blend_state(device, true)?,
            })
        }
    }

    /// Checks that every embedded artifact matches build metadata before creating a device object.
    fn validate_shader_table() -> Result<(), i32> {
        let blobs = shader_blobs();
        if blobs.len() != AOT_SHADER_COUNT || AOT_SHADER_BYTES > 61_440 {
            return Err(0x8007_0057u32 as i32);
        }
        let mut total = 0usize;
        for bytes in blobs {
            if bytes.get(..4) != Some(b"DXBC") || bytes.len() < 32 {
                return Err(0x8007_0057u32 as i32);
            }
            let size_bytes: [u8; 4] = bytes
                .get(24..28)
                .and_then(|slice| slice.try_into().ok())
                .ok_or(0x8007_0057u32 as i32)?;
            if u32::from_le_bytes(size_bytes) as usize != bytes.len() {
                return Err(0x8007_0057u32 as i32);
            }
            total = total
                .checked_add(bytes.len())
                .ok_or(0x8007_0057u32 as i32)?;
        }
        if total == AOT_SHADER_BYTES {
            Ok(())
        } else {
            Err(0x8007_0057u32 as i32)
        }
    }

    /// Returns the embedded AOT shader bytecode table for invariant checks.
    pub(crate) fn shader_blobs() -> [&'static [u8]; 9] {
        [
            QUAD_VS,
            QUAD_PS,
            MONO_VS,
            MONO_PS,
            CLEARTYPE_PS,
            SPRITE_VS,
            SPRITE_PS,
            COMPOSITE_VS,
            COMPOSITE_PS,
        ]
    }
}

#[cfg(windows)]
pub(crate) use native::PipelineSet;

#[cfg(test)]
mod tests {
    use super::{AOT_DXBC_VALIDATED, AOT_SHADER_BYTES, AOT_SHADER_COUNT};

    /// Keeps the build-time sum of stripped shader objects inside the exact 60 KiB contract.
    #[test]
    fn stripped_shader_byte_sum_stays_within_61_440_bytes() {
        assert!(
            std::hint::black_box(AOT_SHADER_BYTES) <= 61_440,
            "AOT_SHADER_BYTES={AOT_SHADER_BYTES}"
        );
        #[cfg(windows)]
        {
            assert_eq!(AOT_SHADER_COUNT, 9);
            assert!(std::hint::black_box(AOT_DXBC_VALIDATED));
        }
        #[cfg(not(windows))]
        {
            assert_eq!(AOT_SHADER_BYTES, 0);
            assert_eq!(AOT_SHADER_COUNT, 0);
            assert!(!AOT_DXBC_VALIDATED);
        }
    }
}
