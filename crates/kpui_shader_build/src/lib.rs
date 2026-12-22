// @author kongweiguang

#![deny(unsafe_code)]

//! Build-time offline HLSL compilation, stripped DXBC validation, and deterministic manifests.

mod manifest;
mod sha256;
#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "This isolated module is the authorized d3dcompiler_47 FFI boundary."
)]
mod windows;

pub use manifest::{
    ShaderArtifact, ShaderBuildError, ShaderManifest, ShaderVerificationInput,
    emit_rerun_if_changed, verify_manifest,
};
pub use sha256::sha256;

/// Precompiled target shader bytecode format.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShaderTarget {
    /// `Direct3D` 11 `Shader Model 5.0` offline stripped `.cso` bytecode.
    DxbcSm50,
    /// `macOS` offline precompiled `.metallib` library.
    MetalLib,
    /// Vulkan / Linux offline `SPIR-V` binary module.
    SpirV,
}

/// Validates the bounded DXBC container header and all chunk offsets without native dependencies.
pub fn validate_dxbc_bytecode(bytes: &[u8]) -> Result<(), ShaderBuildError> {
    if bytes.len() < 32 {
        return Err(ShaderBuildError::InvalidDxbc(
            "container is shorter than its 32-byte header",
        ));
    }
    if bytes.get(..4) != Some(b"DXBC") {
        return Err(ShaderBuildError::InvalidDxbc("container magic is not DXBC"));
    }
    let total = read_u32(bytes, 24)? as usize;
    if total != bytes.len() {
        return Err(ShaderBuildError::InvalidDxbc(
            "container size header does not match input length",
        ));
    }
    let count = read_u32(bytes, 28)? as usize;
    let table_bytes = count
        .checked_mul(4)
        .ok_or(ShaderBuildError::InvalidDxbc("chunk table size overflow"))?;
    let table_end = 32usize
        .checked_add(table_bytes)
        .ok_or(ShaderBuildError::InvalidDxbc("chunk table end overflow"))?;
    if table_end > bytes.len() {
        return Err(ShaderBuildError::InvalidDxbc(
            "chunk-offset table extends beyond the container",
        ));
    }
    for index in 0..count {
        let offset_pos = 32 + index * 4;
        let offset = read_u32(bytes, offset_pos)? as usize;
        let chunk_header_end = offset
            .checked_add(8)
            .ok_or(ShaderBuildError::InvalidDxbc("chunk offset overflow"))?;
        if offset < table_end || chunk_header_end > bytes.len() {
            return Err(ShaderBuildError::InvalidDxbc(
                "chunk offset points outside the chunk area",
            ));
        }
        let chunk_len = read_u32(bytes, offset + 4)? as usize;
        let chunk_end = chunk_header_end
            .checked_add(chunk_len)
            .ok_or(ShaderBuildError::InvalidDxbc("chunk length overflow"))?;
        if chunk_end > bytes.len() {
            return Err(ShaderBuildError::InvalidDxbc(
                "chunk payload extends beyond the container",
            ));
        }
    }
    Ok(())
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, ShaderBuildError> {
    let end = offset
        .checked_add(4)
        .ok_or(ShaderBuildError::InvalidDxbc("header offset overflow"))?;
    let raw = bytes
        .get(offset..end)
        .ok_or(ShaderBuildError::InvalidDxbc("truncated container header"))?;
    let array: [u8; 4] = raw
        .try_into()
        .map_err(|_| ShaderBuildError::InvalidDxbc("truncated container header"))?;
    Ok(u32::from_le_bytes(array))
}

/// Compiles, strips, and validates HLSL with the system D3D compiler on Windows.
#[cfg(windows)]
pub fn compile_hlsl(
    source: &[u8],
    source_name: &str,
    entry: &str,
    profile: &str,
) -> Result<Vec<u8>, ShaderBuildError> {
    windows::compile_and_strip(source, source_name, entry, profile)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dxbc_validation_checks_size_table_and_payload_bounds() {
        let mut bytes = vec![0u8; 48];
        bytes[..4].copy_from_slice(b"DXBC");
        bytes[24..28].copy_from_slice(&(48u32).to_le_bytes());
        bytes[28..32].copy_from_slice(&(1u32).to_le_bytes());
        bytes[32..36].copy_from_slice(&(36u32).to_le_bytes());
        bytes[40..44].copy_from_slice(&(4u32).to_le_bytes());
        assert_eq!(validate_dxbc_bytecode(&bytes), Ok(()));
        bytes[24..28].copy_from_slice(&(47u32).to_le_bytes());
        assert!(validate_dxbc_bytecode(&bytes).is_err());
        bytes[24..28].copy_from_slice(&(48u32).to_le_bytes());
        bytes[32..36].copy_from_slice(&(u32::MAX).to_le_bytes());
        assert!(validate_dxbc_bytecode(&bytes).is_err());
    }

    #[test]
    fn sha256_matches_standard_empty_and_abc_vectors() {
        assert_eq!(
            hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}
