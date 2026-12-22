// @author kongweiguang

//! Narrow `d3dcompiler_47.dll` ABI adapter; SDK signatures match Windows Kits 10.0.26100.0.

use crate::{ShaderBuildError, validate_dxbc_bytecode};
use core::ffi::{c_char, c_void};
use std::ffi::CString;
use std::ptr;

const D3DCOMPILE_OPTIMIZATION_LEVEL3: u32 = 1 << 15;
const D3DCOMPILE_WARNINGS_ARE_ERRORS: u32 = 1 << 18;
#[cfg(test)]
const D3DCOMPILE_DEBUG: u32 = 1 << 0;
#[cfg(test)]
const D3DCOMPILE_SKIP_OPTIMIZATION: u32 = 1 << 2;
const STRIP_REFLECTION_DATA: u32 = 1;
const STRIP_DEBUG_INFO: u32 = 2;
const STRIP_TEST_BLOBS: u32 = 4;

#[repr(C)]
struct ID3DBlob {
    vtable: *const BlobVTable,
}

#[repr(C)]
struct BlobVTable {
    query_interface:
        unsafe extern "system" fn(*mut ID3DBlob, *const c_void, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut ID3DBlob) -> u32,
    release: unsafe extern "system" fn(*mut ID3DBlob) -> u32,
    get_buffer_pointer: unsafe extern "system" fn(*mut ID3DBlob) -> *mut c_void,
    get_buffer_size: unsafe extern "system" fn(*mut ID3DBlob) -> usize,
}

#[link(name = "d3dcompiler")]
unsafe extern "system" {
    fn D3DCompile(
        source: *const c_void,
        source_len: usize,
        source_name: *const c_char,
        defines: *const c_void,
        include: *mut c_void,
        entry: *const c_char,
        profile: *const c_char,
        flags1: u32,
        flags2: u32,
        code: *mut *mut ID3DBlob,
        errors: *mut *mut ID3DBlob,
    ) -> i32;
    fn D3DStripShader(
        bytecode: *const c_void,
        bytecode_len: usize,
        strip_flags: u32,
        stripped: *mut *mut ID3DBlob,
    ) -> i32;
}

struct Blob(*mut ID3DBlob);
impl Blob {
    fn as_bytes(&self) -> Result<&[u8], ShaderBuildError> {
        if self.0.is_null() {
            return Err(ShaderBuildError::CompilerFailure(
                "D3DCompiler returned a null blob".to_owned(),
            ));
        }
        // SAFETY: D3DCompile/D3DStripShader returned this live COM blob; its vtable follows ID3DBlob and remains owned by `self`.
        let (pointer, length) = unsafe {
            let vtable = &*(*self.0).vtable;
            (
                (vtable.get_buffer_pointer)(self.0).cast::<u8>(),
                (vtable.get_buffer_size)(self.0),
            )
        };
        if pointer.is_null() {
            if length == 0 {
                return Ok(&[]);
            }
            return Err(ShaderBuildError::CompilerFailure(
                "ID3DBlob exposed a null non-empty buffer".to_owned(),
            ));
        }
        // SAFETY: ID3DBlob guarantees a readable buffer of `GetBufferSize()` bytes until Release.
        Ok(unsafe { core::slice::from_raw_parts(pointer, length) })
    }
}

impl Drop for Blob {
    fn drop(&mut self) {
        if self.0.is_null() {
            return;
        }
        // SAFETY: `self.0` is the unique owned reference returned by a D3DCompiler API call.
        unsafe {
            ((*(*self.0).vtable).release)(self.0);
        }
    }
}

/// Compiles optimized HLSL with warnings as errors and strips reflection, debug, and test chunks.
pub(super) fn compile_and_strip(
    source: &[u8],
    source_name: &str,
    entry: &str,
    profile: &str,
) -> Result<Vec<u8>, ShaderBuildError> {
    let code = compile(
        source,
        source_name,
        entry,
        profile,
        D3DCOMPILE_OPTIMIZATION_LEVEL3 | D3DCOMPILE_WARNINGS_ARE_ERRORS,
    )?;
    let mut stripped = ptr::null_mut();
    // SAFETY: `code` owns a valid DXBC buffer for the duration of this call, and `stripped` is a writable out pointer.
    let hr = unsafe {
        D3DStripShader(
            code.as_bytes()?.as_ptr().cast(),
            code.as_bytes()?.len(),
            STRIP_REFLECTION_DATA | STRIP_DEBUG_INFO | STRIP_TEST_BLOBS,
            &mut stripped,
        )
    };
    let output = Blob(stripped);
    if hr < 0 {
        return Err(ShaderBuildError::CompilerFailure(format!(
            "D3DStripShader HRESULT 0x{:08X}",
            hr as u32
        )));
    }
    let bytes = output.as_bytes()?.to_vec();
    validate_dxbc_bytecode(&bytes)?;
    Ok(bytes)
}

fn compile(
    source: &[u8],
    source_name: &str,
    entry: &str,
    profile: &str,
    flags: u32,
) -> Result<Blob, ShaderBuildError> {
    if source.is_empty() {
        return Err(ShaderBuildError::CompilerFailure(
            "source is empty".to_owned(),
        ));
    }
    let source_name = CString::new(source_name)
        .map_err(|_| ShaderBuildError::InvalidNativeString("source name"))?;
    let entry =
        CString::new(entry).map_err(|_| ShaderBuildError::InvalidNativeString("entry point"))?;
    let profile =
        CString::new(profile).map_err(|_| ShaderBuildError::InvalidNativeString("profile"))?;
    let mut code = ptr::null_mut();
    let mut errors = ptr::null_mut();
    // SAFETY: all byte/string buffers live across the synchronous call and output pointers are valid writable locals.
    let hr = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            source_name.as_ptr(),
            ptr::null(),
            ptr::null_mut(),
            entry.as_ptr(),
            profile.as_ptr(),
            flags,
            0,
            &mut code,
            &mut errors,
        )
    };
    let compiled = Blob(code);
    let diagnostic = Blob(errors);
    if hr < 0 {
        let message = diagnostic.as_bytes().map_or_else(
            |_| "no compiler diagnostic was supplied".to_owned(),
            |bytes| String::from_utf8_lossy(bytes).trim().to_owned(),
        );
        return Err(ShaderBuildError::CompilerFailure(format!(
            "HRESULT 0x{:08X}: {message}",
            hr as u32
        )));
    }
    Ok(compiled)
}

#[cfg(test)]
pub(super) fn compile_debug_unstripped(
    source: &[u8],
    source_name: &str,
    entry: &str,
    profile: &str,
) -> Result<Vec<u8>, ShaderBuildError> {
    compile(
        source,
        source_name,
        entry,
        profile,
        D3DCOMPILE_DEBUG | D3DCOMPILE_SKIP_OPTIMIZATION | D3DCOMPILE_WARNINGS_ARE_ERRORS,
    )?
    .as_bytes()
    .map(<[u8]>::to_vec)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VS: &[u8] =
        b"float4 main(float3 position : POSITION) : SV_POSITION { return float4(position, 1.0); }";
    const PS: &[u8] = b"float4 main() : SV_TARGET { return float4(0.25, 0.5, 0.75, 1.0); }";

    #[test]
    fn real_vertex_and_pixel_shaders_compile_to_valid_stripped_dxbc() {
        for (source, profile) in [(VS, "vs_5_0"), (PS, "ps_5_0")] {
            let bytecode = compile_and_strip(source, "minimal.hlsl", "main", profile).unwrap();
            assert_eq!(bytecode.get(..4), Some(&b"DXBC"[..]));
            assert_eq!(validate_dxbc_bytecode(&bytecode), Ok(()));
        }
    }

    #[test]
    fn stripping_debug_compile_strictly_reduces_output_size() {
        let stripped = compile_and_strip(VS, "debug_size.hlsl", "main", "vs_5_0").unwrap();
        let debug = compile_debug_unstripped(VS, "debug_size.hlsl", "main", "vs_5_0").unwrap();
        assert!(
            stripped.len() < debug.len(),
            "stripped={} debug={}",
            stripped.len(),
            debug.len()
        );
    }

    #[test]
    fn warnings_are_errors_and_failures_include_compiler_diagnostics() {
        let source = b"float4 main(float3 position : POSITION) : SV_POSITION { float2 narrowed = position; return float4(narrowed, 0.0, 1.0); }";
        assert!(
            compile(
                source,
                "warning.hlsl",
                "main",
                "vs_5_0",
                D3DCOMPILE_OPTIMIZATION_LEVEL3
            )
            .is_ok()
        );
        let error = compile_and_strip(source, "warning.hlsl", "main", "vs_5_0").unwrap_err();
        let message = error.to_string();
        assert!(message.contains("D3DCompile failed"), "{message}");
        assert!(message.contains("HRESULT"), "{message}");
    }
}
