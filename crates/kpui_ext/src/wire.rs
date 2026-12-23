// @author kongweiguang

//! Wire codec for the frozen `SpecChunk v1` little-endian records.

use crate::SpecValidationError;
use core::mem::size_of;
use kpui_types::Revision;

/// Fixed little-endian binary header length for `SpecChunk v1`.
pub const SPEC_CHUNK_HEADER_LEN: usize = 40;
/// Fixed little-endian length of one `SpecChunk v1` node record.
pub const SPEC_NODE_RECORD_LEN: usize = 32;
/// Fixed little-endian length of one `SpecChunk v1` action record.
pub const SPEC_ACTION_RECORD_LEN: usize = 16;
/// Maximum nodes in one plugin snapshot.
pub const MAX_PLUGIN_NODES: u32 = 4_096;
/// Maximum root-based node depth, where the root has depth one.
pub const MAX_PLUGIN_TREE_DEPTH: usize = 16;
/// Maximum UTF-8 string-pool size in bytes.
pub const MAX_PLUGIN_STRING_BYTES: u32 = 262_144;
/// Maximum action records in one plugin snapshot.
pub const MAX_PLUGIN_ACTIONS: u16 = 1_024;
/// Maximum complete frame length in bytes.
pub const MAX_PLUGIN_FRAME_BYTES: usize = 409_640;
/// Four-byte `SpecChunk` magic identifier.
pub const SPEC_CHUNK_MAGIC: [u8; 4] = *b"KPSP";
/// Currently supported `SpecChunk` wire protocol version.
pub const SPEC_CHUNK_VERSION: u16 = 1;
/// The only legal `SpecChunk v1` frame flag.
pub const SPEC_FLAG_FULL_SNAPSHOT: u16 = 0x0001;
/// Reserved for a future protocol version and forbidden in v1.
pub const SPEC_FLAG_RESERVED_V2_DELTA: u16 = 0x0002;
/// Fixed no-parent sentinel for the root node.
pub const SPEC_ROOT_PARENT_NONE: u32 = u32::MAX;
/// Sentinel indicating a node has no bound action slot.
pub const SPEC_ACTION_NONE: u16 = u16::MAX;

/// Safe UI primitive allowlist encoded in `SpecNodeRecordV1.prim_kind`.
#[non_exhaustive]
#[repr(u16)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SpecPrimKind {
    /// Container layout primitive.
    Container = 0,
    /// Text primitive.
    Text = 1,
    /// Button primitive.
    Button = 2,
    /// Single-line text input primitive.
    TextInput = 3,
    /// Virtual or scrolling list primitive.
    List = 4,
    /// Restricted two-dimensional vector canvas primitive.
    Canvas = 5,
}

impl SpecPrimKind {
    /// Converts a wire value only when it is in the host safety allowlist.
    #[must_use]
    pub const fn from_raw(raw: u16) -> Option<Self> {
        match raw {
            0 => Some(Self::Container),
            1 => Some(Self::Text),
            2 => Some(Self::Button),
            3 => Some(Self::TextInput),
            4 => Some(Self::List),
            5 => Some(Self::Canvas),
            _ => None,
        }
    }
}

/// Decoded v1 header; byte serialization always uses its frozen 40-byte layout.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpecChunkHeader {
    /// Fixed `KPSP` protocol magic.
    pub magic: [u8; 4],
    /// Protocol version, currently one.
    pub version: u16,
    /// Must equal [`SPEC_FLAG_FULL_SNAPSHOT`].
    pub flags: u16,
    /// Nonzero plugin runtime generation.
    pub plugin_generation: u32,
    /// Number of node records following the header.
    pub node_count: u32,
    /// Previously committed revision.
    pub base_revision: Revision,
    /// Strictly newer target revision.
    pub new_revision: Revision,
    /// Number of UTF-8 string bytes after fixed records.
    pub string_bytes: u32,
    /// Number of action records.
    pub action_count: u16,
    /// Reserved field, required to be zero.
    pub reserved: u16,
}

impl SpecChunkHeader {
    /// Creates the canonical full-snapshot header for the supplied table lengths.
    #[must_use]
    pub const fn full_snapshot(
        plugin_generation: u32,
        node_count: u32,
        base_revision: u64,
        new_revision: u64,
        string_bytes: u32,
        action_count: u16,
    ) -> Self {
        Self {
            magic: SPEC_CHUNK_MAGIC,
            version: 1,
            flags: SPEC_FLAG_FULL_SNAPSHOT,
            plugin_generation,
            node_count,
            base_revision: Revision(base_revision),
            new_revision: Revision(new_revision),
            string_bytes,
            action_count,
            reserved: 0,
        }
    }

    /// Decodes the first 40 bytes in explicit little-endian order.
    pub fn decode_le(bytes: &[u8]) -> Result<Self, SpecValidationError> {
        if bytes.len() < SPEC_CHUNK_HEADER_LEN {
            return Err(SpecValidationError::ExactLengthMismatch);
        }
        Ok(Self {
            magic: [bytes[0], bytes[1], bytes[2], bytes[3]],
            version: u16::from_le_bytes([bytes[4], bytes[5]]),
            flags: u16::from_le_bytes([bytes[6], bytes[7]]),
            plugin_generation: u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]),
            node_count: u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]),
            base_revision: Revision(u64::from_le_bytes([
                bytes[16], bytes[17], bytes[18], bytes[19], bytes[20], bytes[21], bytes[22],
                bytes[23],
            ])),
            new_revision: Revision(u64::from_le_bytes([
                bytes[24], bytes[25], bytes[26], bytes[27], bytes[28], bytes[29], bytes[30],
                bytes[31],
            ])),
            string_bytes: u32::from_le_bytes([bytes[32], bytes[33], bytes[34], bytes[35]]),
            action_count: u16::from_le_bytes([bytes[36], bytes[37]]),
            reserved: u16::from_le_bytes([bytes[38], bytes[39]]),
        })
    }

    /// Encodes the header in its canonical 40-byte little-endian representation.
    #[must_use]
    pub const fn encode_le(&self) -> [u8; SPEC_CHUNK_HEADER_LEN] {
        let mut bytes = [0_u8; SPEC_CHUNK_HEADER_LEN];
        bytes[0] = self.magic[0];
        bytes[1] = self.magic[1];
        bytes[2] = self.magic[2];
        bytes[3] = self.magic[3];
        let version = self.version.to_le_bytes();
        let flags = self.flags.to_le_bytes();
        let generation = self.plugin_generation.to_le_bytes();
        let node_count = self.node_count.to_le_bytes();
        let base_revision = self.base_revision.0.to_le_bytes();
        let new_revision = self.new_revision.0.to_le_bytes();
        let string_bytes = self.string_bytes.to_le_bytes();
        let action_count = self.action_count.to_le_bytes();
        let reserved = self.reserved.to_le_bytes();
        bytes[4] = version[0];
        bytes[5] = version[1];
        bytes[6] = flags[0];
        bytes[7] = flags[1];
        bytes[8] = generation[0];
        bytes[9] = generation[1];
        bytes[10] = generation[2];
        bytes[11] = generation[3];
        bytes[12] = node_count[0];
        bytes[13] = node_count[1];
        bytes[14] = node_count[2];
        bytes[15] = node_count[3];
        let mut index = 0;
        while index < 8 {
            bytes[16 + index] = base_revision[index];
            bytes[24 + index] = new_revision[index];
            index += 1;
        }
        bytes[32] = string_bytes[0];
        bytes[33] = string_bytes[1];
        bytes[34] = string_bytes[2];
        bytes[35] = string_bytes[3];
        bytes[36] = action_count[0];
        bytes[37] = action_count[1];
        bytes[38] = reserved[0];
        bytes[39] = reserved[1];
        bytes
    }

    /// Encodes the header using the frozen golden-vector API name.
    #[must_use]
    pub const fn to_bytes(self) -> [u8; SPEC_CHUNK_HEADER_LEN] {
        self.encode_le()
    }
}

/// Fixed 32-byte v1 node record in frozen wire field order.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpecNodeRecordV1 {
    /// Nonzero stable key unique among siblings.
    pub node_key: u64,
    /// Root sentinel or an earlier node record index.
    pub parent_index: u32,
    /// Host-controlled style token slot.
    pub style_token: u32,
    /// String-pool byte offset, zero when `str_len` is zero.
    pub str_offset: u32,
    /// String-pool byte length.
    pub str_len: u32,
    /// Action index or [`SPEC_ACTION_NONE`] when unbound.
    pub action_slot: u16,
    /// Safe primitive kind in `0..=5`.
    pub prim_kind: u16,
    /// Width in quarter logical pixels.
    pub width_q2: u16,
    /// Height in quarter logical pixels.
    pub height_q2: u16,
}

impl SpecNodeRecordV1 {
    /// Creates a root container with no text or action payload.
    #[must_use]
    pub const fn root_container(node_key: u64) -> Self {
        Self {
            node_key,
            parent_index: SPEC_ROOT_PARENT_NONE,
            style_token: 0,
            str_offset: 0,
            str_len: 0,
            action_slot: SPEC_ACTION_NONE,
            prim_kind: SpecPrimKind::Container as u16,
            width_q2: 0,
            height_q2: 0,
        }
    }

    /// Creates a child node with the selected safe primitive kind.
    #[must_use]
    pub const fn child(node_key: u64, parent_index: u32, kind: SpecPrimKind) -> Self {
        Self {
            node_key,
            parent_index,
            style_token: 0,
            str_offset: 0,
            str_len: 0,
            action_slot: SPEC_ACTION_NONE,
            prim_kind: kind as u16,
            width_q2: 0,
            height_q2: 0,
        }
    }

    /// Binds a UTF-8 byte range in the string pool.
    #[must_use]
    pub const fn with_text_slice(mut self, offset: u32, len: u32) -> Self {
        self.str_offset = offset;
        self.str_len = len;
        self
    }

    /// Binds a slot index into this frame's action table.
    #[must_use]
    pub const fn with_action_slot(mut self, action_slot: u16) -> Self {
        self.action_slot = action_slot;
        self
    }

    /// Encodes a node in the exact frozen field order and little-endian format.
    #[must_use]
    pub const fn encode_le(&self) -> [u8; SPEC_NODE_RECORD_LEN] {
        let mut bytes = [0_u8; SPEC_NODE_RECORD_LEN];
        let node_key = self.node_key.to_le_bytes();
        let parent_index = self.parent_index.to_le_bytes();
        let style_token = self.style_token.to_le_bytes();
        let str_offset = self.str_offset.to_le_bytes();
        let str_len = self.str_len.to_le_bytes();
        let action_slot = self.action_slot.to_le_bytes();
        let prim_kind = self.prim_kind.to_le_bytes();
        let width_q2 = self.width_q2.to_le_bytes();
        let height_q2 = self.height_q2.to_le_bytes();
        let mut index = 0;
        while index < 8 {
            bytes[index] = node_key[index];
            index += 1;
        }
        bytes[8] = parent_index[0];
        bytes[9] = parent_index[1];
        bytes[10] = parent_index[2];
        bytes[11] = parent_index[3];
        bytes[12] = style_token[0];
        bytes[13] = style_token[1];
        bytes[14] = style_token[2];
        bytes[15] = style_token[3];
        bytes[16] = str_offset[0];
        bytes[17] = str_offset[1];
        bytes[18] = str_offset[2];
        bytes[19] = str_offset[3];
        bytes[20] = str_len[0];
        bytes[21] = str_len[1];
        bytes[22] = str_len[2];
        bytes[23] = str_len[3];
        bytes[24] = action_slot[0];
        bytes[25] = action_slot[1];
        bytes[26] = prim_kind[0];
        bytes[27] = prim_kind[1];
        bytes[28] = width_q2[0];
        bytes[29] = width_q2[1];
        bytes[30] = height_q2[0];
        bytes[31] = height_q2[1];
        bytes
    }

    /// Decodes one exact-size node record from little-endian wire bytes.
    pub fn decode_le(bytes: &[u8]) -> Result<Self, SpecValidationError> {
        if bytes.len() < SPEC_NODE_RECORD_LEN {
            return Err(SpecValidationError::ExactLengthMismatch);
        }
        Ok(Self {
            node_key: u64::from_le_bytes([
                bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
            ]),
            parent_index: u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]),
            style_token: u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]),
            str_offset: u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]),
            str_len: u32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]),
            action_slot: u16::from_le_bytes([bytes[24], bytes[25]]),
            prim_kind: u16::from_le_bytes([bytes[26], bytes[27]]),
            width_q2: u16::from_le_bytes([bytes[28], bytes[29]]),
            height_q2: u16::from_le_bytes([bytes[30], bytes[31]]),
        })
    }

    /// Encodes the node using the frozen golden-vector API name.
    #[must_use]
    pub const fn to_bytes(self) -> [u8; SPEC_NODE_RECORD_LEN] {
        self.encode_le()
    }
}

/// Fixed 16-byte v1 action record in frozen wire field order.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpecActionRecordV1 {
    /// Plugin-local action identifier.
    pub local_action_id: u32,
    /// Host capability action kind.
    pub action_kind: u16,
    /// Reserved field, required to be zero.
    pub reserved: u16,
    /// Inline scalar payload.
    pub payload: u64,
}

impl SpecActionRecordV1 {
    /// Creates a local action record with its capability kind and inline payload.
    #[must_use]
    pub const fn new(local_action_id: u32, action_kind: u16, payload: u64) -> Self {
        Self {
            local_action_id,
            action_kind,
            reserved: 0,
            payload,
        }
    }

    /// Encodes an action in the exact frozen field order and little-endian format.
    #[must_use]
    pub const fn encode_le(&self) -> [u8; SPEC_ACTION_RECORD_LEN] {
        let mut bytes = [0_u8; SPEC_ACTION_RECORD_LEN];
        let local_action_id = self.local_action_id.to_le_bytes();
        let action_kind = self.action_kind.to_le_bytes();
        let reserved = self.reserved.to_le_bytes();
        let payload = self.payload.to_le_bytes();
        bytes[0] = local_action_id[0];
        bytes[1] = local_action_id[1];
        bytes[2] = local_action_id[2];
        bytes[3] = local_action_id[3];
        bytes[4] = action_kind[0];
        bytes[5] = action_kind[1];
        bytes[6] = reserved[0];
        bytes[7] = reserved[1];
        let mut index = 0;
        while index < 8 {
            bytes[8 + index] = payload[index];
            index += 1;
        }
        bytes
    }

    /// Decodes one exact-size action record from little-endian wire bytes.
    pub fn decode_le(bytes: &[u8]) -> Result<Self, SpecValidationError> {
        if bytes.len() < SPEC_ACTION_RECORD_LEN {
            return Err(SpecValidationError::ExactLengthMismatch);
        }
        Ok(Self {
            local_action_id: u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            action_kind: u16::from_le_bytes([bytes[4], bytes[5]]),
            reserved: u16::from_le_bytes([bytes[6], bytes[7]]),
            payload: u64::from_le_bytes([
                bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14],
                bytes[15],
            ]),
        })
    }

    /// Encodes the action using the frozen golden-vector API name.
    #[must_use]
    pub const fn to_bytes(self) -> [u8; SPEC_ACTION_RECORD_LEN] {
        self.encode_le()
    }
}

const _: () = {
    assert!(size_of::<SpecChunkHeader>() == SPEC_CHUNK_HEADER_LEN);
    assert!(size_of::<SpecNodeRecordV1>() == SPEC_NODE_RECORD_LEN);
    assert!(size_of::<SpecActionRecordV1>() == SPEC_ACTION_RECORD_LEN);
};

/// Assembles header, node records, action records, and string-pool bytes into a complete frame.
#[must_use]
pub fn encode_spec_chunk_v1(
    header: &SpecChunkHeader,
    nodes: &[SpecNodeRecordV1],
    actions: &[SpecActionRecordV1],
    string_pool: &[u8],
) -> Vec<u8> {
    let total = SPEC_CHUNK_HEADER_LEN
        + nodes.len() * SPEC_NODE_RECORD_LEN
        + actions.len() * SPEC_ACTION_RECORD_LEN
        + string_pool.len();
    let mut bytes = Vec::with_capacity(total);
    bytes.extend_from_slice(&header.encode_le());
    for node in nodes {
        bytes.extend_from_slice(&node.encode_le());
    }
    for action in actions {
        bytes.extend_from_slice(&action.encode_le());
    }
    bytes.extend_from_slice(string_pool);
    bytes
}
