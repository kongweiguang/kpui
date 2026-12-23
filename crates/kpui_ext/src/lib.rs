// @author kongweiguang

#![deny(unsafe_code)]

//! Dynamic plugin boundary with strict `SpecChunk v1` validation and an open transport contract.

#[cfg(test)]
mod tests;
pub mod validator;
pub mod wire;

use core::fmt;
use kpui_types::Revision;

pub use validator::{validate_frame, validate_header, validate_spec_chunk};
pub use wire::{
    MAX_PLUGIN_ACTIONS, MAX_PLUGIN_FRAME_BYTES, MAX_PLUGIN_NODES, MAX_PLUGIN_STRING_BYTES,
    MAX_PLUGIN_TREE_DEPTH, SPEC_ACTION_NONE, SPEC_ACTION_RECORD_LEN, SPEC_CHUNK_HEADER_LEN,
    SPEC_CHUNK_MAGIC, SPEC_CHUNK_VERSION, SPEC_FLAG_FULL_SNAPSHOT, SPEC_FLAG_RESERVED_V2_DELTA,
    SPEC_NODE_RECORD_LEN, SPEC_ROOT_PARENT_NONE, SpecActionRecordV1, SpecChunkHeader,
    SpecNodeRecordV1, SpecPrimKind, encode_spec_chunk_v1,
};

/// Host-side plugin session state for generation and last committed revision binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginSession {
    plugin_generation: u32,
    committed_revision: Revision,
}

impl PluginSession {
    /// Creates a session with the plugin process generation and revision baseline.
    #[must_use]
    pub const fn new(plugin_generation: u32, committed_revision: Revision) -> Self {
        Self {
            plugin_generation,
            committed_revision,
        }
    }

    /// Returns the expected generation of the current plugin instance.
    #[must_use]
    pub const fn generation(&self) -> u32 {
        self.plugin_generation
    }

    /// Returns the plugin generation using the compatibility accessor name.
    #[must_use]
    pub const fn plugin_generation(&self) -> u32 {
        self.generation()
    }

    /// Returns the revision committed by the last successful frame.
    #[must_use]
    pub const fn committed_revision(&self) -> Revision {
        self.committed_revision
    }

    /// Advances the committed revision after validation and mounting both succeed.
    pub fn record_commit(&mut self, new_revision: Revision) {
        self.committed_revision = new_revision;
    }
}

/// Host-controlled quotas, style ceiling, and granted action-kind capabilities.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapabilityPolicy {
    max_nodes: u32,
    max_string_bytes: u32,
    max_actions: u16,
    max_style_token: u32,
    allowed_action_kinds_mask: u32,
}

impl Default for CapabilityPolicy {
    fn default() -> Self {
        Self::new()
    }
}

impl CapabilityPolicy {
    /// Creates a least-privilege policy with standard quotas and no granted action kinds.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            max_nodes: MAX_PLUGIN_NODES,
            max_string_bytes: MAX_PLUGIN_STRING_BYTES,
            max_actions: MAX_PLUGIN_ACTIONS,
            max_style_token: u32::MAX,
            allowed_action_kinds_mask: 0,
        }
    }

    /// Tightens the node quota without exceeding the protocol maximum.
    #[must_use]
    pub const fn with_max_nodes(mut self, max_nodes: u32) -> Self {
        self.max_nodes = if max_nodes < MAX_PLUGIN_NODES {
            max_nodes
        } else {
            MAX_PLUGIN_NODES
        };
        self
    }

    /// Tightens the string-pool quota without exceeding the protocol maximum.
    #[must_use]
    pub const fn with_max_string_bytes(mut self, max_string_bytes: u32) -> Self {
        self.max_string_bytes = if max_string_bytes < MAX_PLUGIN_STRING_BYTES {
            max_string_bytes
        } else {
            MAX_PLUGIN_STRING_BYTES
        };
        self
    }

    /// Tightens the action-table quota without exceeding the protocol maximum.
    #[must_use]
    pub const fn with_max_actions(mut self, max_actions: u16) -> Self {
        self.max_actions = if max_actions < MAX_PLUGIN_ACTIONS {
            max_actions
        } else {
            MAX_PLUGIN_ACTIONS
        };
        self
    }

    /// Sets the highest style token accepted from this plugin.
    #[must_use]
    pub const fn with_max_style_token(mut self, max_style_token: u32) -> Self {
        self.max_style_token = max_style_token;
        self
    }

    /// Sets the exact action-kind capability mask granted by the host.
    #[must_use]
    pub const fn with_allowed_action_kinds_mask(mut self, allowed_action_kinds_mask: u32) -> Self {
        self.allowed_action_kinds_mask = allowed_action_kinds_mask;
        self
    }

    /// Returns the maximum node count accepted by this policy.
    #[must_use]
    pub const fn max_nodes(&self) -> u32 {
        self.max_nodes
    }

    /// Returns the maximum string-pool byte count accepted by this policy.
    #[must_use]
    pub const fn max_string_bytes(&self) -> u32 {
        self.max_string_bytes
    }

    /// Returns the maximum action count accepted by this policy.
    #[must_use]
    pub const fn max_actions(&self) -> u16 {
        self.max_actions
    }

    /// Returns the highest style token accepted by this policy.
    #[must_use]
    pub const fn max_style_token(&self) -> u32 {
        self.max_style_token
    }

    /// Returns the granted action-kind capability mask.
    #[must_use]
    pub const fn allowed_action_kinds_mask(&self) -> u32 {
        self.allowed_action_kinds_mask
    }
}

/// Structural or policy rejection detected in an untrusted frame.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpecValidationError {
    /// The `KPSP` magic bytes do not match.
    InvalidMagic,
    /// The frame version is not one.
    UnsupportedVersion,
    /// Frame flags differ from the sole v1 full-snapshot value.
    InvalidFrameFlags,
    /// The plugin generation is zero.
    InvalidGeneration,
    /// The plugin generation differs from the active session.
    GenerationMismatch,
    /// The base revision differs from the active session's committed revision.
    RevisionMismatch,
    /// A v1 full snapshot has no node records.
    EmptyNodeTable,
    /// The node count exceeds the policy or protocol limit.
    NodeLimitExceeded,
    /// The action count exceeds the policy or protocol limit.
    ActionLimitExceeded,
    /// The string pool exceeds the policy or protocol limit.
    StringPoolLimitExceeded,
    /// A reserved header or action-record field is nonzero.
    ReservedNonZero,
    /// Encoded bytes differ from the exact declared frame length.
    ExactLengthMismatch,
    /// The new revision does not advance beyond its base revision.
    InvalidRevision,
    /// The string pool is not valid UTF-8.
    InvalidUtf8,
    /// A node string range is out of bounds or splits a UTF-8 scalar.
    InvalidStringRange,
    /// An empty string reference has a nonzero offset.
    EmptyStringOffset,
    /// A node parent is not the root sentinel or an earlier node index.
    InvalidParent,
    /// A node key is zero or duplicated under the same parent.
    InvalidNodeKey,
    /// The computed root-based node depth exceeds sixteen.
    DepthExceeded,
    /// A style token exceeds the host policy ceiling.
    StyleTokenExceeded,
    /// A node action slot is outside the declared action table.
    InvalidActionSlot,
    /// A primitive kind is outside the safe `0..=5` set.
    InvalidPrimitiveKind,
    /// An action kind is outside the mask width or is not granted by host policy.
    InvalidActionKind,
}

impl fmt::Display for SpecValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl core::error::Error for SpecValidationError {}

/// Immutable plugin frame that has passed the host's complete validation boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedSpecChunk {
    header: SpecChunkHeader,
    nodes: Vec<SpecNodeRecordV1>,
    actions: Vec<SpecActionRecordV1>,
    string_pool: String,
    depths: Vec<u8>,
}

impl ValidatedSpecChunk {
    /// Constructs a trusted token for the validator after every frame check passes.
    pub(crate) const fn new_verified(
        header: SpecChunkHeader,
        nodes: Vec<SpecNodeRecordV1>,
        actions: Vec<SpecActionRecordV1>,
        string_pool: String,
        depths: Vec<u8>,
    ) -> Self {
        Self {
            header,
            nodes,
            actions,
            string_pool,
            depths,
        }
    }

    /// Returns the validated frame header.
    #[must_use]
    pub const fn header(&self) -> &SpecChunkHeader {
        &self.header
    }

    /// Returns validated nodes in wire order.
    #[must_use]
    pub fn nodes(&self) -> &[SpecNodeRecordV1] {
        &self.nodes
    }

    /// Returns validated action records in wire order.
    #[must_use]
    pub fn actions(&self) -> &[SpecActionRecordV1] {
        &self.actions
    }

    /// Returns the validated UTF-8 string pool.
    #[must_use]
    pub fn string_pool(&self) -> &str {
        &self.string_pool
    }

    /// Returns computed depths, with the root at depth one.
    #[must_use]
    pub fn depths(&self) -> &[u8] {
        &self.depths
    }
}

/// Result of a nonblocking receive attempt on a plugin channel.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiveStatus {
    /// One complete frame was read; the value is its byte length.
    Frame(usize),
    /// No pending frame is currently available.
    Empty,
    /// The peer plugin process or sandbox has disconnected.
    Disconnected,
}

/// Low-level I/O error from a plugin transport channel.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportError {
    /// The transport pipe is disconnected.
    Disconnected,
    /// The peer frame exceeds the host receive-buffer hard cap.
    FrameTooLarge { len: usize, max: usize },
    /// An underlying pipe or shared-memory operation failed.
    IoFailure(&'static str),
}

impl fmt::Display for TransportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disconnected => write!(formatter, "plugin transport disconnected"),
            Self::FrameTooLarge { len, max } => {
                write!(
                    formatter,
                    "plugin frame {len}B exceeds transport cap {max}B"
                )
            }
            Self::IoFailure(message) => {
                write!(formatter, "plugin transport I/O failure: {message}")
            }
        }
    }
}

impl core::error::Error for TransportError {}

/// Open byte-frame transport contract for external plugin processes or sandboxes.
pub trait PluginTransport: fmt::Debug {
    /// Sends host events or an initialization handshake frame to the plugin.
    fn send(&mut self, frame: &[u8]) -> Result<(), TransportError>;

    /// Nonblockingly reads the next raw frame into a reusable output buffer.
    fn try_receive(&mut self, output: &mut Vec<u8>) -> Result<ReceiveStatus, TransportError>;

    /// Gracefully shuts down the plugin transport channel.
    fn shutdown(&mut self) -> Result<(), TransportError>;
}
