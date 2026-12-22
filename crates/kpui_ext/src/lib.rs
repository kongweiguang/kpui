// @author kongweiguang

//! Dynamic plugin anti-corruption layer: full `SpecChunk v1` record-tree topology validation, capability sandbox, and `PluginTransport` open contract.

#[cfg(test)]
mod tests;
pub mod validator;
pub mod wire;

use core::fmt;
use kpui_types::{NodeKey, Revision};

pub use validator::{validate_frame, validate_header, validate_spec_chunk};
pub use wire::{
    MAX_PLUGIN_ACTIONS, MAX_PLUGIN_NODES, MAX_PLUGIN_STRING_BYTES, MAX_PLUGIN_TREE_DEPTH,
    SPEC_ACTION_NONE, SPEC_ACTION_RECORD_LEN, SPEC_CHUNK_HEADER_LEN, SPEC_CHUNK_MAGIC,
    SPEC_CHUNK_VERSION, SPEC_FLAG_DELTA_PATCH, SPEC_NODE_RECORD_LEN, SPEC_ROOT_PARENT_NONE,
    SpecActionRecordV1, SpecChunkHeader, SpecNodeRecordV1, SpecPrimKind, encode_spec_chunk_v1,
};

/// Host-side per-plugin session state tracking restart generation and last committed `Revision`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginSession {
    plugin_generation: u32,
    committed_revision: Revision,
}

impl PluginSession {
    /// Creates a session with the given plugin process generation and baseline revision.
    #[must_use]
    pub const fn new(plugin_generation: u32, committed_revision: Revision) -> Self {
        Self {
            plugin_generation,
            committed_revision,
        }
    }

    /// Expected generation of the current plugin instance.
    #[must_use]
    pub const fn plugin_generation(&self) -> u32 {
        self.plugin_generation
    }

    /// Panel revision committed by the last successful frame.
    #[must_use]
    pub const fn committed_revision(&self) -> Revision {
        self.committed_revision
    }

    /// Advances the committed revision after validation passes and atomic mounting completes.
    pub fn record_commit(&mut self, new_revision: Revision) {
        self.committed_revision = new_revision;
    }
}

/// Least-privilege capability and quota policy granted by the host to a plugin (private Seam Builder fields).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapabilityPolicy {
    allowed_flags: u16,
    max_nodes: u32,
    max_string_bytes: u32,
    max_actions: u16,
}

impl Default for CapabilityPolicy {
    fn default() -> Self {
        Self::new()
    }
}

impl CapabilityPolicy {
    /// Constructs the default sandbox policy with zero privilege flags and standard quota caps.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            allowed_flags: 0,
            max_nodes: MAX_PLUGIN_NODES,
            max_string_bytes: MAX_PLUGIN_STRING_BYTES,
            max_actions: MAX_PLUGIN_ACTIONS,
        }
    }

    /// Sets the header `flags` capability bitmask the plugin is allowed to request.
    #[must_use]
    pub const fn with_allowed_flags(mut self, allowed_flags: u16) -> Self {
        self.allowed_flags = allowed_flags;
        self
    }

    /// Tightens the per-panel node cap (clamped to at most `MAX_PLUGIN_NODES`).
    #[must_use]
    pub const fn with_max_nodes(mut self, max_nodes: u32) -> Self {
        self.max_nodes = if max_nodes < MAX_PLUGIN_NODES {
            max_nodes
        } else {
            MAX_PLUGIN_NODES
        };
        self
    }

    /// Tightens the per-frame string-pool byte cap (clamped to at most `MAX_PLUGIN_STRING_BYTES`).
    #[must_use]
    pub const fn with_max_string_bytes(mut self, max_string_bytes: u32) -> Self {
        self.max_string_bytes = if max_string_bytes < MAX_PLUGIN_STRING_BYTES {
            max_string_bytes
        } else {
            MAX_PLUGIN_STRING_BYTES
        };
        self
    }

    /// Allowed `flags` mask.
    #[must_use]
    pub const fn allowed_flags(&self) -> u16 {
        self.allowed_flags
    }

    /// Maximum allowed node count.
    #[must_use]
    pub const fn max_nodes(&self) -> u32 {
        self.max_nodes
    }

    /// Maximum allowed string-pool bytes.
    #[must_use]
    pub const fn max_string_bytes(&self) -> u32 {
        self.max_string_bytes
    }

    /// Maximum allowed action bindings.
    #[must_use]
    pub const fn max_actions(&self) -> u16 {
        self.max_actions
    }
}

/// Rejection reason for untrusted plugin frame validation (maps to diagnostic code `KUI024`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpecValidationError {
    /// Input frame is shorter than the fixed 40-byte protocol header.
    TruncatedFrame { actual: usize, minimum: usize },
    /// Total frame byte length does not equal `40 + node_count*32 + action_count*16 + string_bytes` (fixes `P0-05`).
    ExactLengthMismatch { actual: usize, expected: usize },
    /// Magic bytes are not `KPSP`.
    InvalidMagic,
    /// Unsupported protocol version number.
    UnsupportedVersion(u16),
    /// Reserved field is non-zero.
    NonZeroReserved(u16),
    /// Requested capability bits are not authorized by the host `CapabilityPolicy`.
    CapabilityDenied { requested: u16 },
    /// Plugin process generation mismatch.
    StalePluginGeneration { expected: u32, actual: u32 },
    /// `base_revision` does not match the host's currently committed revision.
    RevisionMismatch {
        expected_base: Revision,
        actual_base: Revision,
    },
    /// `new_revision` is not strictly greater than `base_revision`.
    NonMonotonicRevision { base: Revision, new: Revision },
    /// Node count exceeds the policy limit.
    NodeLimitExceeded { count: u32, limit: u32 },
    /// String-pool byte count exceeds the policy limit.
    StringBytesLimitExceeded { bytes: u32, limit: u32 },
    /// Action count exceeds the policy limit.
    ActionLimitExceeded { count: u16, limit: u16 },
    /// Full snapshot frame contains no root node (`node_count == 0`).
    EmptySnapshotTree,
    /// Node `NodeKey` is the invalid zero sentinel.
    InvalidNodeKey { node_index: u32 },
    /// Parent index violates rooted forward single-parent tree topology (e.g. root `parent_index != u32::MAX` or child `parent_index >= node_index`).
    InvalidParentIndex { node_index: u32, parent_index: u32 },
    /// Host-computed tree depth exceeds `MAX_PLUGIN_TREE_DEPTH` (`16`).
    TreeDepthExceeded {
        node_index: u32,
        depth: usize,
        max_depth: usize,
    },
    /// Duplicate sibling `NodeKey` under the same parent node.
    DuplicateSiblingKey { parent_index: u32, key: NodeKey },
    /// Declared primitive kind is not in the host safety allowlist.
    InvalidPrimitiveKind { node_index: u32, raw_kind: u16 },
    /// Node `action_slot` is out of range for `header.action_count`.
    InvalidActionSlot {
        node_index: u32,
        slot: u16,
        action_count: u16,
    },
    /// String pool is not valid UTF-8.
    InvalidUtf8StringPool,
    /// Node `(str_offset, str_len)` is out of bounds or splits a multi-byte UTF-8 code-point boundary.
    InvalidStringSlice {
        node_index: u32,
        offset: u32,
        len: u32,
    },
}

impl SpecValidationError {
    fn fmt_record_error(&self, f: &mut fmt::Formatter<'_>) -> Option<fmt::Result> {
        let res = match self {
            Self::EmptySnapshotTree => write!(f, "full SpecChunk snapshot requires >= 1 root node"),
            Self::InvalidNodeKey { node_index } => {
                write!(f, "node {node_index} has invalid zero NodeKey")
            }
            Self::InvalidParentIndex {
                node_index,
                parent_index,
            } => write!(f, "node {node_index} has invalid parent {parent_index}"),
            Self::TreeDepthExceeded {
                node_index,
                depth,
                max_depth,
            } => write!(
                f,
                "node {node_index} depth {depth} exceeds max plugin depth {max_depth}"
            ),
            Self::DuplicateSiblingKey { parent_index, key } => write!(
                f,
                "duplicate sibling key {:#x} under parent {parent_index}",
                key.0
            ),
            Self::InvalidPrimitiveKind {
                node_index,
                raw_kind,
            } => write!(f, "node {node_index} uses disallowed prim_kind {raw_kind}"),
            Self::InvalidActionSlot {
                node_index,
                slot,
                action_count,
            } => write!(
                f,
                "node {node_index} action_slot {slot} out of range (action_count={action_count})"
            ),
            Self::InvalidUtf8StringPool => write!(f, "plugin string pool is not valid UTF-8"),
            Self::InvalidStringSlice {
                node_index,
                offset,
                len,
            } => write!(
                f,
                "node {node_index} string slice ({offset}, {len}) violates UTF-8 char boundaries"
            ),
            _ => return None,
        };
        Some(res)
    }
}

impl fmt::Display for SpecValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(res) = self.fmt_record_error(f) {
            return res;
        }
        match self {
            Self::TruncatedFrame { actual, minimum } => {
                write!(f, "truncated SpecChunk header ({actual}B < {minimum}B)")
            }
            Self::ExactLengthMismatch { actual, expected } => write!(
                f,
                "SpecChunk frame length mismatch (got {actual}B, expected exact {expected}B)"
            ),
            Self::InvalidMagic => write!(f, "invalid SpecChunk magic"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported SpecChunk version {v}"),
            Self::NonZeroReserved(r) => write!(f, "non-zero SpecChunk reserved field {r:#x}"),
            Self::CapabilityDenied { requested } => {
                write!(f, "unauthorized plugin capability flags {requested:#x}")
            }
            Self::StalePluginGeneration { expected, actual } => {
                write!(f, "stale plugin generation {actual} (expected {expected})")
            }
            Self::RevisionMismatch {
                expected_base,
                actual_base,
            } => write!(
                f,
                "plugin base_revision {} does not match host {}",
                actual_base.0, expected_base.0
            ),
            Self::NonMonotonicRevision { base, new } => write!(
                f,
                "new_revision {} must exceed base_revision {}",
                new.0, base.0
            ),
            Self::NodeLimitExceeded { count, limit } => {
                write!(f, "plugin node count {count} exceeds limit {limit}")
            }
            Self::StringBytesLimitExceeded { bytes, limit } => {
                write!(f, "plugin string_bytes {bytes} exceeds limit {limit}")
            }
            Self::ActionLimitExceeded { count, limit } => {
                write!(f, "plugin action_count {count} exceeds limit {limit}")
            }
            _ => Ok(()),
        }
    }
}

impl core::error::Error for SpecValidationError {}

/// Immutable plugin panel frame verified by the non-bypassable host safety gate (private fields; constructible only via `validate_spec_chunk`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedSpecChunk {
    header: SpecChunkHeader,
    nodes: Vec<SpecNodeRecordV1>,
    actions: Vec<SpecActionRecordV1>,
    string_pool: String,
}

impl ValidatedSpecChunk {
    pub(crate) const fn new_verified(
        header: SpecChunkHeader,
        nodes: Vec<SpecNodeRecordV1>,
        actions: Vec<SpecActionRecordV1>,
        string_pool: String,
    ) -> Self {
        Self {
            header,
            nodes,
            actions,
            string_pool,
        }
    }

    /// Returns the validated 40-byte header metadata.
    #[must_use]
    pub const fn header(&self) -> &SpecChunkHeader {
        &self.header
    }

    /// Returns the node table verified for single-parent rooted topology, depth `<= 16`, unique sibling keys, and UTF-8 char boundaries.
    #[must_use]
    pub fn nodes(&self) -> &[SpecNodeRecordV1] {
        &self.nodes
    }

    /// Returns the local action table verified for zeroed reserved fields.
    #[must_use]
    pub fn actions(&self) -> &[SpecActionRecordV1] {
        &self.actions
    }

    /// Returns the UTF-8 validated string-pool contents.
    #[must_use]
    pub fn string_pool(&self) -> &str {
        &self.string_pool
    }
}

/// Result of a non-blocking receive attempt on a plugin channel.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiveStatus {
    /// Successfully read one complete frame (byte length written into the output buffer).
    Frame(usize),
    /// No pending frame is currently available.
    Empty,
    /// Peer plugin process or sandbox has disconnected.
    Disconnected,
}

/// Low-level I/O error from a plugin transport channel.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportError {
    /// Transport pipe is disconnected.
    Disconnected,
    /// Total frame size sent by peer exceeds the host receive buffer hard cap.
    FrameTooLarge { len: usize, max: usize },
    /// Underlying pipe or shared-memory read/write failure.
    IoFailure(&'static str),
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disconnected => write!(f, "plugin transport disconnected"),
            Self::FrameTooLarge { len, max } => {
                write!(f, "plugin frame {len}B exceeds transport cap {max}B")
            }
            Self::IoFailure(msg) => write!(f, "plugin transport I/O error: {msg}"),
        }
    }
}

impl core::error::Error for TransportError {}

/// One of the eight open extension points: byte-frame transport contract for external IPC subprocess or Wasm sandbox plugins.
pub trait PluginTransport: fmt::Debug {
    /// Sends host events or an initialization handshake frame to the plugin.
    fn send(&mut self, frame: &[u8]) -> Result<(), TransportError>;

    /// Non-blockingly attempts to read the next raw byte frame into the reusable `output` buffer.
    fn try_receive(&mut self, output: &mut Vec<u8>) -> Result<ReceiveStatus, TransportError>;

    /// Gracefully shuts down the plugin transport channel.
    fn shutdown(&mut self) -> Result<(), TransportError>;
}
