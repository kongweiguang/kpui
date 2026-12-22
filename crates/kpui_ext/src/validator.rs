// @author kongweiguang

//! Non-bypassable host-only 10-gate validator for `SpecChunk v1` headers and full node/action/string-pool records.

use crate::wire::{
    MAX_PLUGIN_TREE_DEPTH, SPEC_ACTION_NONE, SPEC_ACTION_RECORD_LEN, SPEC_CHUNK_HEADER_LEN,
    SPEC_CHUNK_MAGIC, SPEC_CHUNK_VERSION, SPEC_FLAG_DELTA_PATCH, SPEC_NODE_RECORD_LEN,
    SPEC_ROOT_PARENT_NONE, SpecActionRecordV1, SpecChunkHeader, SpecNodeRecordV1, SpecPrimKind,
};
use crate::{CapabilityPolicy, PluginSession, SpecValidationError, ValidatedSpecChunk};
use std::collections::HashSet;

/// Non-bypassable host safety-gate check for a `SpecChunk v1` header.
pub const fn validate_header(
    header: &SpecChunkHeader,
    session: &PluginSession,
    policy: &CapabilityPolicy,
) -> Result<(), SpecValidationError> {
    if header.magic[0] != SPEC_CHUNK_MAGIC[0]
        || header.magic[1] != SPEC_CHUNK_MAGIC[1]
        || header.magic[2] != SPEC_CHUNK_MAGIC[2]
        || header.magic[3] != SPEC_CHUNK_MAGIC[3]
    {
        return Err(SpecValidationError::InvalidMagic);
    }
    if header.version != SPEC_CHUNK_VERSION {
        return Err(SpecValidationError::UnsupportedVersion(header.version));
    }
    if header.reserved != 0 {
        return Err(SpecValidationError::NonZeroReserved(header.reserved));
    }
    if (header.flags & !policy.allowed_flags) != 0 {
        return Err(SpecValidationError::CapabilityDenied {
            requested: header.flags,
        });
    }
    if header.plugin_generation != session.plugin_generation() {
        return Err(SpecValidationError::StalePluginGeneration {
            expected: session.plugin_generation(),
            actual: header.plugin_generation,
        });
    }
    if header.base_revision.0 != session.committed_revision().0 {
        return Err(SpecValidationError::RevisionMismatch {
            expected_base: session.committed_revision(),
            actual_base: header.base_revision,
        });
    }
    if header.new_revision.0 <= header.base_revision.0 {
        return Err(SpecValidationError::NonMonotonicRevision {
            base: header.base_revision,
            new: header.new_revision,
        });
    }
    if header.node_count > policy.max_nodes() {
        return Err(SpecValidationError::NodeLimitExceeded {
            count: header.node_count,
            limit: policy.max_nodes(),
        });
    }
    if header.string_bytes > policy.max_string_bytes() {
        return Err(SpecValidationError::StringBytesLimitExceeded {
            bytes: header.string_bytes,
            limit: policy.max_string_bytes(),
        });
    }
    if header.action_count > policy.max_actions() {
        return Err(SpecValidationError::ActionLimitExceeded {
            count: header.action_count,
            limit: policy.max_actions(),
        });
    }
    Ok(())
}

/// Decodes and fully validates a raw `SpecChunk v1` frame (exact length, rooted single-parent topology, computed depth `<= 16`, unique sibling keys, and slice-level UTF-8 char boundaries).
pub fn validate_spec_chunk(
    bytes: &[u8],
    session: &PluginSession,
    policy: &CapabilityPolicy,
) -> Result<ValidatedSpecChunk, SpecValidationError> {
    let header = SpecChunkHeader::decode_le(bytes)?;
    validate_header(&header, session, policy)?;

    let nodes_bytes = (header.node_count as usize)
        .checked_mul(SPEC_NODE_RECORD_LEN)
        .ok_or(SpecValidationError::NodeLimitExceeded {
            count: header.node_count,
            limit: policy.max_nodes(),
        })?;
    let actions_bytes = (header.action_count as usize)
        .checked_mul(SPEC_ACTION_RECORD_LEN)
        .ok_or(SpecValidationError::ActionLimitExceeded {
            count: header.action_count,
            limit: policy.max_actions(),
        })?;
    let str_bytes = header.string_bytes as usize;
    let expected_len = SPEC_CHUNK_HEADER_LEN
        .checked_add(nodes_bytes)
        .and_then(|v| v.checked_add(actions_bytes))
        .and_then(|v| v.checked_add(str_bytes))
        .ok_or(SpecValidationError::StringBytesLimitExceeded {
            bytes: header.string_bytes,
            limit: policy.max_string_bytes(),
        })?;
    if bytes.len() != expected_len {
        return Err(SpecValidationError::ExactLengthMismatch {
            actual: bytes.len(),
            expected: expected_len,
        });
    }
    if (header.flags & SPEC_FLAG_DELTA_PATCH) == 0 && header.node_count == 0 {
        return Err(SpecValidationError::EmptySnapshotTree);
    }

    let actions_start = SPEC_CHUNK_HEADER_LEN + nodes_bytes;
    let str_start = actions_start + actions_bytes;
    let validated_str = core::str::from_utf8(&bytes[str_start..expected_len])
        .map_err(|_| SpecValidationError::InvalidUtf8StringPool)?;

    let actions = decode_and_check_actions(&bytes[actions_start..str_start], header.action_count)?;
    let nodes = decode_and_check_nodes(
        &bytes[SPEC_CHUNK_HEADER_LEN..actions_start],
        header.node_count,
        header.action_count,
        validated_str,
    )?;

    Ok(ValidatedSpecChunk::new_verified(
        header,
        nodes,
        actions,
        validated_str.to_owned(),
    ))
}

/// Backwards-compatible alias for `validate_spec_chunk`.
#[inline]
pub fn validate_frame(
    bytes: &[u8],
    session: &PluginSession,
    policy: &CapabilityPolicy,
) -> Result<ValidatedSpecChunk, SpecValidationError> {
    validate_spec_chunk(bytes, session, policy)
}

fn decode_and_check_actions(
    raw: &[u8],
    action_count: u16,
) -> Result<Vec<SpecActionRecordV1>, SpecValidationError> {
    let count = usize::from(action_count);
    let mut actions = Vec::with_capacity(count);
    for idx in 0..count {
        let off = idx * SPEC_ACTION_RECORD_LEN;
        let rec = SpecActionRecordV1::decode_le(&raw[off..off + SPEC_ACTION_RECORD_LEN])?;
        if rec.reserved != 0 {
            return Err(SpecValidationError::NonZeroReserved(rec.reserved));
        }
        actions.push(rec);
    }
    Ok(actions)
}

fn decode_and_check_nodes(
    raw: &[u8],
    node_count: u32,
    action_count: u16,
    string_pool: &str,
) -> Result<Vec<SpecNodeRecordV1>, SpecValidationError> {
    let count = node_count as usize;
    let mut nodes = Vec::with_capacity(count);
    let mut depths = Vec::with_capacity(count);
    let mut sibling_keys = HashSet::with_capacity(count);

    for i in 0..node_count {
        let off = (i as usize) * SPEC_NODE_RECORD_LEN;
        let node = SpecNodeRecordV1::decode_le(&raw[off..off + SPEC_NODE_RECORD_LEN])?;
        if !node.key.is_defined() {
            return Err(SpecValidationError::InvalidNodeKey { node_index: i });
        }
        if SpecPrimKind::from_raw(node.prim_kind).is_none() {
            return Err(SpecValidationError::InvalidPrimitiveKind {
                node_index: i,
                raw_kind: node.prim_kind,
            });
        }
        if node.action_slot != SPEC_ACTION_NONE && node.action_slot >= action_count {
            return Err(SpecValidationError::InvalidActionSlot {
                node_index: i,
                slot: node.action_slot,
                action_count,
            });
        }
        let depth = if i == 0 {
            if node.parent_index != SPEC_ROOT_PARENT_NONE {
                return Err(SpecValidationError::InvalidParentIndex {
                    node_index: 0,
                    parent_index: node.parent_index,
                });
            }
            0usize
        } else {
            if node.parent_index >= i {
                return Err(SpecValidationError::InvalidParentIndex {
                    node_index: i,
                    parent_index: node.parent_index,
                });
            }
            depths[node.parent_index as usize] + 1
        };
        if depth > MAX_PLUGIN_TREE_DEPTH {
            return Err(SpecValidationError::TreeDepthExceeded {
                node_index: i,
                depth,
                max_depth: MAX_PLUGIN_TREE_DEPTH,
            });
        }
        if !sibling_keys.insert((node.parent_index, node.key)) {
            return Err(SpecValidationError::DuplicateSiblingKey {
                parent_index: node.parent_index,
                key: node.key,
            });
        }
        check_node_string_slice(i, &node, string_pool)?;
        depths.push(depth);
        nodes.push(node);
    }
    Ok(nodes)
}

fn check_node_string_slice(
    node_index: u32,
    node: &SpecNodeRecordV1,
    string_pool: &str,
) -> Result<(), SpecValidationError> {
    let s_start = node.str_offset as usize;
    let s_end = s_start.checked_add(node.str_len as usize).ok_or(
        SpecValidationError::InvalidStringSlice {
            node_index,
            offset: node.str_offset,
            len: node.str_len,
        },
    )?;
    if s_end > string_pool.len()
        || !string_pool.is_char_boundary(s_start)
        || !string_pool.is_char_boundary(s_end)
    {
        return Err(SpecValidationError::InvalidStringSlice {
            node_index,
            offset: node.str_offset,
            len: node.str_len,
        });
    }
    Ok(())
}
