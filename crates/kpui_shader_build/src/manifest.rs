// @author kongweiguang

//! Deterministic shader build manifests and cross-platform integrity verification.

use crate::{ShaderTarget, sha256, validate_dxbc_bytecode};
use core::fmt;
use std::io::Write;
use std::path::Path;

const MAGIC: &[u8; 4] = b"KPSM";
const VERSION: u16 = 1;

/// Failures from shader metadata encoding, verification, or native compilation.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShaderBuildError {
    /// Manifest fields are malformed, truncated, duplicated, or not canonically ordered.
    InvalidManifest(&'static str),
    /// A source or bytecode digest does not match the manifest.
    DigestMismatch {
        source_name: String,
        artifact: &'static str,
    },
    /// A bytecode buffer does not satisfy its target format's container rules.
    InvalidDxbc(&'static str),
    /// Windows `D3DCompiler` returned a failure HRESULT and optional diagnostic text.
    CompilerFailure(String),
    /// A name or path contains data that cannot be represented by the native compiler ABI.
    InvalidNativeString(&'static str),
}

impl fmt::Display for ShaderBuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidManifest(reason) => write!(f, "invalid shader manifest: {reason}"),
            Self::DigestMismatch {
                source_name,
                artifact,
            } => write!(
                f,
                "shader manifest {artifact} digest mismatch for {source_name}"
            ),
            Self::InvalidDxbc(reason) => write!(f, "invalid DXBC container: {reason}"),
            Self::CompilerFailure(message) => write!(f, "D3DCompile failed: {message}"),
            Self::InvalidNativeString(field) => write!(f, "shader {field} contains a NUL byte"),
        }
    }
}

impl core::error::Error for ShaderBuildError {}

/// Hash and target metadata for one compiled shader output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderArtifact {
    source_name: String,
    entry: String,
    profile: String,
    target: ShaderTarget,
    source_sha256: [u8; 32],
    bytecode_sha256: [u8; 32],
    bytecode_len: u64,
}

impl ShaderArtifact {
    /// Builds a manifest record from source and compiled bytes, validating DXBC when applicable.
    pub fn new(
        source_name: &str,
        entry: &str,
        profile: &str,
        target: ShaderTarget,
        source: &[u8],
        bytecode: &[u8],
    ) -> Result<Self, ShaderBuildError> {
        if source_name.is_empty() || entry.is_empty() || profile.is_empty() {
            return Err(ShaderBuildError::InvalidManifest(
                "source, entry, and profile names must not be empty",
            ));
        }
        if target == ShaderTarget::DxbcSm50 {
            validate_dxbc_bytecode(bytecode)?;
        }
        let bytecode_len = u64::try_from(bytecode.len())
            .map_err(|_| ShaderBuildError::InvalidManifest("bytecode length exceeds u64"))?;
        Ok(Self {
            source_name: source_name.to_owned(),
            entry: entry.to_owned(),
            profile: profile.to_owned(),
            target,
            source_sha256: sha256(source),
            bytecode_sha256: sha256(bytecode),
            bytecode_len,
        })
    }

    /// Source path or stable source identifier.
    #[must_use]
    pub fn source_name(&self) -> &str {
        &self.source_name
    }
    /// Entry point used by the compiler.
    #[must_use]
    pub fn entry(&self) -> &str {
        &self.entry
    }
    /// Compiler profile such as `vs_5_0` or `ps_5_0`.
    #[must_use]
    pub fn profile(&self) -> &str {
        &self.profile
    }
    /// Target bytecode format.
    #[must_use]
    pub const fn target(&self) -> ShaderTarget {
        self.target
    }
    /// SHA-256 digest of the original HLSL source.
    #[must_use]
    pub const fn source_sha256(&self) -> [u8; 32] {
        self.source_sha256
    }
    /// SHA-256 digest of the stripped shader bytecode.
    #[must_use]
    pub const fn bytecode_sha256(&self) -> [u8; 32] {
        self.bytecode_sha256
    }
    /// Byte length of the stripped shader bytecode.
    #[must_use]
    pub const fn bytecode_len(&self) -> u64 {
        self.bytecode_len
    }
}

/// Source and bytecode pair supplied to `verify_manifest` for one artifact.
#[derive(Debug)]
pub struct ShaderVerificationInput<'a> {
    /// Stable source identifier matching a manifest record.
    pub source_name: &'a str,
    /// Original shader source bytes.
    pub source: &'a [u8],
    /// Compiled bytecode bytes.
    pub bytecode: &'a [u8],
}

/// Stable, sorted manifest for a set of compiled shader artifacts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShaderManifest {
    artifacts: Vec<ShaderArtifact>,
}

impl ShaderManifest {
    /// Creates a canonical manifest sorted by source identifier and rejects duplicates.
    pub fn new(mut artifacts: Vec<ShaderArtifact>) -> Result<Self, ShaderBuildError> {
        artifacts.sort_by(|left, right| left.source_name.cmp(&right.source_name));
        if artifacts
            .windows(2)
            .any(|pair| pair[0].source_name == pair[1].source_name)
        {
            return Err(ShaderBuildError::InvalidManifest(
                "source identifiers must be unique",
            ));
        }
        Ok(Self { artifacts })
    }

    /// Returns artifacts in deterministic source-name order.
    #[must_use]
    pub fn artifacts(&self) -> &[ShaderArtifact] {
        &self.artifacts
    }

    /// Encodes a deterministic little-endian manifest with no external serialization dependency.
    pub fn encode(&self) -> Result<Vec<u8>, ShaderBuildError> {
        let count = u32::try_from(self.artifacts.len())
            .map_err(|_| ShaderBuildError::InvalidManifest("too many artifacts"))?;
        let mut output = Vec::new();
        output.extend_from_slice(MAGIC);
        output.extend_from_slice(&VERSION.to_le_bytes());
        output.extend_from_slice(&count.to_le_bytes());
        for artifact in &self.artifacts {
            encode_artifact(&mut output, artifact)?;
        }
        Ok(output)
    }

    /// Decodes a manifest and rejects truncation, trailing bytes, duplicate names, and bad tags.
    pub fn decode(bytes: &[u8]) -> Result<Self, ShaderBuildError> {
        let mut cursor = Cursor::new(bytes);
        if cursor.take(4)? != MAGIC {
            return Err(ShaderBuildError::InvalidManifest("bad magic"));
        }
        if cursor.u16()? != VERSION {
            return Err(ShaderBuildError::InvalidManifest("unsupported version"));
        }
        let count = cursor.u32()? as usize;
        let mut artifacts = Vec::with_capacity(count.min(4096));
        for _ in 0..count {
            artifacts.push(decode_artifact(&mut cursor)?);
        }
        if !cursor.is_empty() {
            return Err(ShaderBuildError::InvalidManifest("trailing bytes"));
        }
        let manifest = Self::new(artifacts)?;
        if manifest.encode()?.as_slice() != bytes {
            return Err(ShaderBuildError::InvalidManifest(
                "artifact order is not canonical",
            ));
        }
        Ok(manifest)
    }
}

/// Checks every manifest record against the exact source and output bytes supplied by the host.
pub fn verify_manifest(
    manifest: &ShaderManifest,
    inputs: &[ShaderVerificationInput<'_>],
) -> Result<(), ShaderBuildError> {
    if manifest.artifacts.len() != inputs.len() {
        return Err(ShaderBuildError::InvalidManifest(
            "input count differs from artifact count",
        ));
    }
    for artifact in &manifest.artifacts {
        let input = inputs
            .iter()
            .find(|input| input.source_name == artifact.source_name)
            .ok_or(ShaderBuildError::InvalidManifest(
                "source identifier is missing from verification inputs",
            ))?;
        if sha256(input.source) != artifact.source_sha256 {
            return Err(ShaderBuildError::DigestMismatch {
                source_name: artifact.source_name.clone(),
                artifact: "source",
            });
        }
        if u64::try_from(input.bytecode.len()).ok() != Some(artifact.bytecode_len)
            || sha256(input.bytecode) != artifact.bytecode_sha256
        {
            return Err(ShaderBuildError::DigestMismatch {
                source_name: artifact.source_name.clone(),
                artifact: "bytecode",
            });
        }
        if artifact.target == ShaderTarget::DxbcSm50 {
            validate_dxbc_bytecode(input.bytecode)?;
        }
    }
    Ok(())
}

/// Writes one stable Cargo rebuild directive while escaping Cargo's documented directive delimiters.
pub fn emit_rerun_if_changed(path: &Path, output: &mut impl Write) -> std::io::Result<()> {
    let value = path
        .to_string_lossy()
        .replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
        .replace('=', "%3D");
    writeln!(output, "cargo:rerun-if-changed={value}")
}

fn encode_artifact(
    output: &mut Vec<u8>,
    artifact: &ShaderArtifact,
) -> Result<(), ShaderBuildError> {
    let name = artifact.source_name.as_bytes();
    let entry = artifact.entry.as_bytes();
    let profile = artifact.profile.as_bytes();
    for length in [name.len(), entry.len(), profile.len()] {
        if length > usize::from(u16::MAX) {
            return Err(ShaderBuildError::InvalidManifest(
                "text field exceeds u16 length",
            ));
        }
    }
    output.extend_from_slice(&(name.len() as u16).to_le_bytes());
    output.extend_from_slice(&(entry.len() as u16).to_le_bytes());
    output.extend_from_slice(&(profile.len() as u16).to_le_bytes());
    output.push(target_tag(artifact.target)?);
    output.push(0);
    output.extend_from_slice(&artifact.bytecode_len.to_le_bytes());
    output.extend_from_slice(&artifact.source_sha256);
    output.extend_from_slice(&artifact.bytecode_sha256);
    output.extend_from_slice(name);
    output.extend_from_slice(entry);
    output.extend_from_slice(profile);
    Ok(())
}

fn decode_artifact(cursor: &mut Cursor<'_>) -> Result<ShaderArtifact, ShaderBuildError> {
    let name_len = usize::from(cursor.u16()?);
    let entry_len = usize::from(cursor.u16()?);
    let profile_len = usize::from(cursor.u16()?);
    let target = parse_target(cursor.byte()?)?;
    if cursor.byte()? != 0 {
        return Err(ShaderBuildError::InvalidManifest(
            "reserved flags are nonzero",
        ));
    }
    let bytecode_len = cursor.u64()?;
    let source_sha256 = cursor.array32()?;
    let bytecode_sha256 = cursor.array32()?;
    let source_name = cursor.text(name_len)?;
    let entry = cursor.text(entry_len)?;
    let profile = cursor.text(profile_len)?;
    if source_name.is_empty() || entry.is_empty() || profile.is_empty() {
        return Err(ShaderBuildError::InvalidManifest("empty text field"));
    }
    Ok(ShaderArtifact {
        source_name,
        entry,
        profile,
        target,
        source_sha256,
        bytecode_sha256,
        bytecode_len,
    })
}

fn target_tag(target: ShaderTarget) -> Result<u8, ShaderBuildError> {
    match target {
        ShaderTarget::DxbcSm50 => Ok(1),
        ShaderTarget::MetalLib => Ok(2),
        ShaderTarget::SpirV => Ok(3),
    }
}

fn parse_target(tag: u8) -> Result<ShaderTarget, ShaderBuildError> {
    match tag {
        1 => Ok(ShaderTarget::DxbcSm50),
        2 => Ok(ShaderTarget::MetalLib),
        3 => Ok(ShaderTarget::SpirV),
        _ => Err(ShaderBuildError::InvalidManifest("unknown target tag")),
    }
}

struct Cursor<'a> {
    bytes: &'a [u8],
    position: usize,
}
impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }
    fn is_empty(&self) -> bool {
        self.position == self.bytes.len()
    }
    fn take(&mut self, count: usize) -> Result<&'a [u8], ShaderBuildError> {
        let end = self
            .position
            .checked_add(count)
            .ok_or(ShaderBuildError::InvalidManifest("offset overflow"))?;
        let result = self
            .bytes
            .get(self.position..end)
            .ok_or(ShaderBuildError::InvalidManifest("truncated data"))?;
        self.position = end;
        Ok(result)
    }
    fn byte(&mut self) -> Result<u8, ShaderBuildError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, ShaderBuildError> {
        let raw: [u8; 2] = self
            .take(2)?
            .try_into()
            .map_err(|_| ShaderBuildError::InvalidManifest("truncated u16"))?;
        Ok(u16::from_le_bytes(raw))
    }
    fn u32(&mut self) -> Result<u32, ShaderBuildError> {
        let raw: [u8; 4] = self
            .take(4)?
            .try_into()
            .map_err(|_| ShaderBuildError::InvalidManifest("truncated u32"))?;
        Ok(u32::from_le_bytes(raw))
    }
    fn u64(&mut self) -> Result<u64, ShaderBuildError> {
        let raw: [u8; 8] = self
            .take(8)?
            .try_into()
            .map_err(|_| ShaderBuildError::InvalidManifest("truncated u64"))?;
        Ok(u64::from_le_bytes(raw))
    }
    fn array32(&mut self) -> Result<[u8; 32], ShaderBuildError> {
        self.take(32)?
            .try_into()
            .map_err(|_| ShaderBuildError::InvalidManifest("truncated digest"))
    }
    fn text(&mut self, length: usize) -> Result<String, ShaderBuildError> {
        String::from_utf8(self.take(length)?.to_vec())
            .map_err(|_| ShaderBuildError::InvalidManifest("text is not UTF-8"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_round_trip_verifies_source_and_bytecode_and_rejects_tampering() {
        let bytecode = portable_test_dxbc();
        let source = b"float4 main() : SV_POSITION { return 0; }";
        let artifact = ShaderArtifact::new(
            "quad.hlsl",
            "main",
            "vs_5_0",
            ShaderTarget::DxbcSm50,
            source,
            &bytecode,
        )
        .unwrap();
        let manifest = ShaderManifest::new(vec![artifact]).unwrap();
        let encoded = manifest.encode().unwrap();
        let decoded = ShaderManifest::decode(&encoded).unwrap();
        let input = ShaderVerificationInput {
            source_name: "quad.hlsl",
            source,
            bytecode: &bytecode,
        };
        assert_eq!(verify_manifest(&decoded, &[input]), Ok(()));
        let mut altered = bytecode.clone();
        altered[44] ^= 1;
        let input = ShaderVerificationInput {
            source_name: "quad.hlsl",
            source,
            bytecode: &altered,
        };
        assert!(matches!(
            verify_manifest(&decoded, &[input]),
            Err(ShaderBuildError::DigestMismatch {
                artifact: "bytecode",
                ..
            })
        ));
        let changed_source = b"changed source";
        let input = ShaderVerificationInput {
            source_name: "quad.hlsl",
            source: changed_source,
            bytecode: &bytecode,
        };
        assert!(matches!(
            verify_manifest(&decoded, &[input]),
            Err(ShaderBuildError::DigestMismatch {
                artifact: "source",
                ..
            })
        ));
    }

    #[test]
    fn rerun_directive_escapes_cargo_control_characters() {
        let mut output = Vec::new();
        emit_rerun_if_changed(Path::new("shaders/a=b.hlsl"), &mut output).unwrap();
        assert_eq!(
            String::from_utf8(output).unwrap(),
            "cargo:rerun-if-changed=shaders/a%3Db.hlsl\n"
        );
    }

    fn portable_test_dxbc() -> Vec<u8> {
        let mut bytes = vec![0u8; 48];
        bytes[..4].copy_from_slice(b"DXBC");
        bytes[24..28].copy_from_slice(&48u32.to_le_bytes());
        bytes[28..32].copy_from_slice(&1u32.to_le_bytes());
        bytes[32..36].copy_from_slice(&36u32.to_le_bytes());
        bytes[36..40].copy_from_slice(b"TEST");
        bytes[40..44].copy_from_slice(&4u32.to_le_bytes());
        bytes
    }
}
