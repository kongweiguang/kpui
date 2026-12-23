// @author kongweiguang

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_SHADER_BYTES: usize = 60 * 1024;
const SHADERS: &[(&str, &str, &str)] = &[
    ("quad.hlsl", "vs_main", "vs_5_0"),
    ("quad.hlsl", "ps_main", "ps_5_0"),
    ("mono_glyph.hlsl", "vs_main", "vs_5_0"),
    ("mono_glyph.hlsl", "ps_main", "ps_5_0"),
    ("mono_glyph.hlsl", "ps_cleartype", "ps_5_0"),
    ("color_sprite.hlsl", "vs_main", "vs_5_0"),
    ("color_sprite.hlsl", "ps_main", "ps_5_0"),
    ("composite.hlsl", "vs_main", "vs_5_0"),
    ("composite.hlsl", "ps_main", "ps_5_0"),
];

fn main() {
    let manifest = PathBuf::from(
        env::var_os("CARGO_MANIFEST_DIR")
            .unwrap_or_else(|| panic!("CARGO_MANIFEST_DIR is required to build kpui_hal_d3d11")),
    );
    let out_dir = PathBuf::from(
        env::var_os("OUT_DIR")
            .unwrap_or_else(|| panic!("OUT_DIR is required to build kpui_hal_d3d11")),
    );
    let shader_dir = manifest.join("shaders");
    for name in [
        "quad.hlsl",
        "mono_glyph.hlsl",
        "color_sprite.hlsl",
        "composite.hlsl",
    ] {
        println!("cargo:rerun-if-changed={}", shader_dir.join(name).display());
    }
    println!("cargo:rerun-if-changed=build.rs");

    #[cfg(windows)]
    compile_windows(&shader_dir, &out_dir);
    #[cfg(not(windows))]
    write_stub(&out_dir);
}

#[cfg(windows)]
fn compile_windows(shader_dir: &Path, out_dir: &Path) {
    use kpui_shader_build::{compile_hlsl, validate_dxbc_bytecode};

    let mut total = 0usize;
    for (source_name, entry, profile) in SHADERS {
        let source_path = shader_dir.join(source_name);
        let source = fs::read(&source_path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", source_path.display()));
        let bytecode = compile_hlsl(&source, source_name, entry, profile)
            .unwrap_or_else(|error| panic!("failed to compile {source_name}:{entry}: {error}"));
        validate_dxbc_bytecode(&bytecode)
            .unwrap_or_else(|error| panic!("invalid output for {source_name}:{entry}: {error}"));
        total = total
            .checked_add(bytecode.len())
            .unwrap_or_else(|| panic!("total stripped shader size overflow"));
        let output = out_dir.join(shader_output_name(source_name, entry));
        fs::write(&output, &bytecode)
            .unwrap_or_else(|error| panic!("failed to write {}: {error}", output.display()));
    }
    assert!(
        total <= MAX_SHADER_BYTES,
        "stripped D3D11 shaders occupy {total} bytes, exceeding {}",
        MAX_SHADER_BYTES
    );
    write_metadata(out_dir, total, SHADERS.len(), true);
}

#[cfg(not(windows))]
fn write_stub(out_dir: &Path) {
    write_metadata(out_dir, 0, 0, false);
}

fn write_metadata(out_dir: &Path, total_bytes: usize, count: usize, validated: bool) {
    let metadata = format!(
        "pub(crate) const AOT_SHADER_BYTES: usize = {total_bytes};\npub(crate) const AOT_SHADER_COUNT: usize = {count};\npub(crate) const AOT_DXBC_VALIDATED: bool = {validated};\n"
    );
    let path = out_dir.join("shader_metadata.rs");
    fs::write(&path, metadata)
        .unwrap_or_else(|error| panic!("failed to write {}: {error}", path.display()));
}

fn shader_output_name(source: &str, entry: &str) -> String {
    let stem = Path::new(source)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("shader");
    format!("{stem}_{entry}.cso")
}
