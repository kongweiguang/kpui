// @author kongweiguang

//! Wire codec for the `SpecChunk v1` 40-byte little-endian header, 32-byte `SpecNodeRecordV1`, and 16-byte `SpecActionRecordV1`.

use crate::SpecValidationError;
use kpui_types::{NodeKey, Revision};

/// Fixed little-endian binary header length for `SpecChunk v1` (strictly 40 bytes, fixes `A19`).
pub const SPEC_CHUNK_HEADER_LEN: usize = 40;
/// Fixed little-endian length of a single `SpecChunk v1` node record (strictly 32 bytes, fixes `P0-05`).
pub const SPEC_NODE_RECORD_LEN: usize = 32;
/// Fixed little-endian length of a single `SpecChunk v1` action record (strictly 16 bytes, fixes `P0-05`).
pub const SPEC_ACTION_RECORD_LEN: usize = 16;
/// Maximum nodes a single plugin panel may publish (prevents runaway scripts from exhausting host memory).
pub const MAX_PLUGIN_NODES: u32 = 4_096;
/// Hard cap on computed nesting depth for a plugin tree (root is depth `0`, children `<= 16`).
pub const MAX_PLUGIN_TREE_DEPTH: usize = 16;
/// Maximum UTF-8 byte length allowed for a plugin frame's string pool (`256 KiB`).
pub const MAX_PLUGIN_STRING_BYTES: u32 = 262_144;
/// Maximum action slots a plugin frame may declare.
pub const MAX_PLUGIN_ACTIONS: u16 = 1_024;
/// Four-byte `SpecChunk` magic identifier.
pub const SPEC_CHUNK_MAGIC: [u8; 4] = *b"KPSP";
/// Currently supported `SpecChunk` wire protocol major version.
pub const SPEC_CHUNK_VERSION: u16 = 1;
/// Header `flags` bit for delta-patch frames (when clear, indicates `FULL_SNAPSHOT` requiring `node_count >= 1`).
pub const SPEC_FLAG_DELTA_PATCH: u16 = 1 << 0;
/// Fixed no-parent sentinel for root node `0`.
pub const SPEC_ROOT_PARENT_NONE: u32 = u32::MAX;
/// Sentinel indicating a node has no bound action slot.
pub const SPEC_ACTION_NONE: u16 = u16::MAX;

/// Safe UI primitive allowlist for controlled plugins (encoded in `SpecNodeRecordV1.prim_kind: u16`).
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
    /// Single-line input primitive.
    Input = 3,
    /// Virtual/scrolling list primitive.
    List = 4,
    /// Restricted 2D vector canvas primitive.
    Canvas = 5,
}

impl SpecPrimKind {
    /// Checks whether a raw `u16` is in the host's safe UI primitive allowlist for plugins.
    #[inline]
    #[must_use]
    pub const fn from_raw(raw: u16) -> Option<Self> {
        match raw {
            0 => Some(Self::Container),
            1 => Some(Self::Text),
            2 => Some(Self::Button),
            3 => Some(Self::Input),
            4 => Some(Self::List),
            5 => Some(Self::Canvas),
            _ => None,
        }
    }
}

/// 40-byte wire protocol header for `SpecChunk v1`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpecChunkHeader {
    pub magic: [u8; 4],
    pub version: u16,
    pub flags: u16,
    pub plugin_generation: u32,
    pub node_count: u32,
    pub base_revision: Revision,
    pub new_revision: Revision,
    pub string_bytes: u32,
    pub action_count: u16,
    pub reserved: u16,
}

/// 32-byte little-endian `SpecChunk v1` node record (single-parent rooted directed tree; shared DAG children are forbidden).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpecNodeRecordV1 {
    pub key: NodeKey,
    pub parent_index: u32,
    pub style_token: u32,
    pub str_offset: u32,
    pub str_len: u32,
    pub prim_kind: u16,
    pub action_slot: u16,
    pub width_px: u16,
    pub height_px: u16,
}

impl SpecNodeRecordV1 {
    /// Constructs the root container node (`parent_index = SPEC_ROOT_PARENT_NONE`).
    #[must_use]
    pub const fn root_container(key: NodeKey) -> Self {
        Self {
            key,
            parent_index: SPEC_ROOT_PARENT_NONE,
            style_token: 0,
            str_offset: 0,
            str_len: 0,
            prim_kind: SpecPrimKind::Container as u16,
            action_slot: SPEC_ACTION_NONE,
            width_px: 0,
            height_px: 0,
        }
    }

    /// Constructs a child node record attached under `parent_index`.
    #[must_use]
    pub const fn child(key: NodeKey, parent_index: u32, kind: SpecPrimKind) -> Self {
        Self {
            key,
            parent_index,
            style_token: 0,
            str_offset: 0,
            str_len: 0,
            prim_kind: kind as u16,
            action_slot: SPEC_ACTION_NONE,
            width_px: 0,
            height_px: 0,
        }
    }

    /// Binds a UTF-8 byte range `[offset, offset + len)` in the string pool.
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

    /// Encodes into a fixed 32-byte array in explicit little-endian order.
    #[must_use]
    pub const fn encode_le(&self) -> [u8; SPEC_NODE_RECORD_LEN] {
        let mut out = [0u8; SPEC_NODE_RECORD_LEN];
        let k = self.key.0.to_le_bytes();
        let p = self.parent_index.to_le_bytes();
        let st = self.style_token.to_le_bytes();
        let so = self.str_offset.to_le_bytes();
        let sl = self.str_len.to_le_bytes();
        let pk = self.prim_kind.to_le_bytes();
        let ac = self.action_slot.to_le_bytes();
        let w = self.width_px.to_le_bytes();
        let h = self.height_px.to_le_bytes();
        let mut i = 0;
        while i < 8 {
            out[i] = k[i];
            i += 1;
        }
        out[8] = p[0];
        out[9] = p[1];
        out[10] = p[2];
        out[11] = p[3];
        out[12] = st[0];
        out[13] = st[1];
        out[14] = st[2];
        out[15] = st[3];
        out[16] = so[0];
        out[17] = so[1];
        out[18] = so[2];
        out[19] = so[3];
        out[20] = sl[0];
        out[21] = sl[1];
        out[22] = sl[2];
        out[23] = sl[3];
        out[24] = pk[0];
        out[25] = pk[1];
        out[26] = ac[0];
        out[27] = ac[1];
        out[28] = w[0];
        out[29] = w[1];
        out[30] = h[0];
        out[31] = h[1];
        out
    }

    /// Decodes a single `SpecNodeRecordV1` from a 32-byte little-endian slice.
    pub fn decode_le(bytes: &[u8]) -> Result<Self, SpecValidationError> {
        if bytes.len() < SPEC_NODE_RECORD_LEN {
            return Err(SpecValidationError::TruncatedFrame {
                actual: bytes.len(),
                minimum: SPEC_NODE_RECORD_LEN,
            });
        }
        Ok(Self {
            key: NodeKey(u64::from_le_bytes([
                bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
            ])),
            parent_index: u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]),
            style_token: u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]),
            str_offset: u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]),
            str_len: u32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]),
            prim_kind: u16::from_le_bytes([bytes[24], bytes[25]]),
            action_slot: u16::from_le_bytes([bytes[26], bytes[27]]),
            width_px: u16::from_le_bytes([bytes[28], bytes[29]]),
            height_px: u16::from_le_bytes([bytes[30], bytes[31]]),
        })
    }
}

/// 16-byte little-endian `SpecChunk v1` action record.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpecActionRecordV1 {
    pub local_action_id: u32,
    pub flags: u16,
    pub reserved: u16,
    pub payload: u64,
}

impl SpecActionRecordV1 {
    /// Constructs a local action record within the plugin's namespace.
    #[must_use]
    pub const fn new(local_action_id: u32, payload: u64) -> Self {
        Self {
            local_action_id,
            flags: 0,
            reserved: 0,
            payload,
        }
    }

    /// Encodes into a fixed 16-byte array in explicit little-endian order.
    #[must_use]
    pub const fn encode_le(&self) -> [u8; SPEC_ACTION_RECORD_LEN] {
        let mut out = [0u8; SPEC_ACTION_RECORD_LEN];
        let id = self.local_action_id.to_le_bytes();
        let flg = self.flags.to_le_bytes();
        let rsv = self.reserved.to_le_bytes();
        let pay = self.payload.to_le_bytes();
        out[0] = id[0];
        out[1] = id[1];
        out[2] = id[2];
        out[3] = id[3];
        out[4] = flg[0];
        out[5] = flg[1];
        out[6] = rsv[0];
        out[7] = rsv[1];
        let mut i = 0;
        while i < 8 {
            out[8 + i] = pay[i];
            i += 1;
        }
        out
    }

    /// Decodes a single `SpecActionRecordV1` from a 16-byte little-endian slice.
    pub fn decode_le(bytes: &[u8]) -> Result<Self, SpecValidationError> {
        if bytes.len() < SPEC_ACTION_RECORD_LEN {
            return Err(SpecValidationError::TruncatedFrame {
                actual: bytes.len(),
                minimum: SPEC_ACTION_RECORD_LEN,
            });
        }
        Ok(Self {
            local_action_id: u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            flags: u16::from_le_bytes([bytes[4], bytes[5]]),
            reserved: u16::from_le_bytes([bytes[6], bytes[7]]),
            payload: u64::from_le_bytes([
                bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14],
                bytes[15],
            ]),
        })
    }
}

const _: () = {
    assert!(size_of::<SpecChunkHeader>() == SPEC_CHUNK_HEADER_LEN);
    assert!(size_of::<SpecNodeRecordV1>() == SPEC_NODE_RECORD_LEN);
    assert!(size_of::<SpecActionRecordV1>() == SPEC_ACTION_RECORD_LEN);
};

impl SpecChunkHeader {
    /// Decodes the 40-byte `SpecChunkHeader` from the start of a raw byte slice in explicit little-endian order.
    pub fn decode_le(bytes: &[u8]) -> Result<Self, SpecValidationError> {
        if bytes.len() < SPEC_CHUNK_HEADER_LEN {
            return Err(SpecValidationError::TruncatedFrame {
                actual: bytes.len(),
                minimum: SPEC_CHUNK_HEADER_LEN,
            });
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

    /// Encodes the header into a fixed 40-byte array in canonical little-endian order.
    #[must_use]
    pub const fn encode_le(&self) -> [u8; SPEC_CHUNK_HEADER_LEN] {
        let mut out = [0u8; SPEC_CHUNK_HEADER_LEN];
        out[0] = self.magic[0];
        out[1] = self.magic[1];
        out[2] = self.magic[2];
        out[3] = self.magic[3];
        let ver = self.version.to_le_bytes();
        out[4] = ver[0];
        out[5] = ver[1];
        let flg = self.flags.to_le_bytes();
        out[6] = flg[0];
        out[7] = flg[1];
        let pgen = self.plugin_generation.to_le_bytes();
        out[8] = pgen[0];
        out[9] = pgen[1];
        out[10] = pgen[2];
        out[11] = pgen[3];
        let nc = self.node_count.to_le_bytes();
        out[12] = nc[0];
        out[13] = nc[1];
        out[14] = nc[2];
        out[15] = nc[3];
        let br = self.base_revision.0.to_le_bytes();
        let nr = self.new_revision.0.to_le_bytes();
        let mut i = 0;
        while i < 8 {
            out[16 + i] = br[i];
            out[24 + i] = nr[i];
            i += 1;
        }
        let sb = self.string_bytes.to_le_bytes();
        out[32] = sb[0];
        out[33] = sb[1];
        out[34] = sb[2];
        out[35] = sb[3];
        let ac = self.action_count.to_le_bytes();
        out[36] = ac[0];
        out[37] = ac[1];
        let rsv = self.reserved.to_le_bytes();
        out[38] = rsv[0];
        out[39] = rsv[1];
        out
    }
}

/// Assembles header, node records, action records, and UTF-8 string pool into a complete `SpecChunk v1` wire frame.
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
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&header.encode_le());
    for node in nodes {
        out.extend_from_slice(&node.encode_le());
    }
    for action in actions {
        out.extend_from_slice(&action.encode_le());
    }
    out.extend_from_slice(string_pool);
    out
}
