// @author kongweiguang

//! Strict host validation for complete untrusted `SpecChunk v1` frames.

use std::collections::BTreeSet;

use crate::wire::{
    MAX_PLUGIN_FRAME_BYTES, MAX_PLUGIN_TREE_DEPTH, SPEC_ACTION_RECORD_LEN, SPEC_CHUNK_HEADER_LEN,
    SPEC_CHUNK_VERSION, SPEC_FLAG_FULL_SNAPSHOT, SPEC_NODE_RECORD_LEN, SPEC_ROOT_PARENT_NONE,
    SpecActionRecordV1, SpecChunkHeader, SpecNodeRecordV1,
};
use crate::{CapabilityPolicy, PluginSession, SpecValidationError, ValidatedSpecChunk};

/// Validates header invariants, host quotas, generation, and committed revision binding.
pub fn validate_header(
    header: &SpecChunkHeader,
    session: &PluginSession,
    policy: &CapabilityPolicy,
) -> Result<(), SpecValidationError> {
    validate_header_fields(header, policy)?;
    validate_session_binding(header, session)
}

/// Validates a complete frame before returning a privately constructed trusted token.
pub fn validate_spec_chunk(
    bytes: &[u8],
    session: &PluginSession,
    policy: &CapabilityPolicy,
) -> Result<ValidatedSpecChunk, SpecValidationError> {
    if bytes.len() < SPEC_CHUNK_HEADER_LEN {
        return Err(SpecValidationError::ExactLengthMismatch);
    }
    let header = SpecChunkHeader::decode_le(bytes)?;
    validate_header_fields(&header, policy)?;
    if expected_frame_length(&header)? != bytes.len() {
        return Err(SpecValidationError::ExactLengthMismatch);
    }
    validate_session_binding(&header, session)?;

    let mut cursor = SPEC_CHUNK_HEADER_LEN;
    let nodes = decode_nodes(bytes, &mut cursor, header.node_count)?;
    let actions = decode_actions(bytes, &mut cursor, header.action_count, policy)?;
    let string_pool = std::str::from_utf8(&bytes[cursor..])
        .map_err(|_| SpecValidationError::InvalidUtf8)?
        .to_owned();
    let depths = validate_nodes(&nodes, header.action_count, &string_pool, policy)?;
    Ok(ValidatedSpecChunk::new_verified(
        header,
        nodes,
        actions,
        string_pool,
        depths,
    ))
}

/// Checks fixed header invariants and host quotas before record allocation.
fn validate_header_fields(
    header: &SpecChunkHeader,
    policy: &CapabilityPolicy,
) -> Result<(), SpecValidationError> {
    if header.magic != crate::wire::SPEC_CHUNK_MAGIC {
        return Err(SpecValidationError::InvalidMagic);
    }
    if header.version != SPEC_CHUNK_VERSION {
        return Err(SpecValidationError::UnsupportedVersion);
    }
    if header.flags != SPEC_FLAG_FULL_SNAPSHOT {
        return Err(SpecValidationError::InvalidFrameFlags);
    }
    if header.plugin_generation == 0 {
        return Err(SpecValidationError::InvalidGeneration);
    }
    if header.node_count == 0 {
        return Err(SpecValidationError::EmptyNodeTable);
    }
    if header.node_count > policy.max_nodes() {
        return Err(SpecValidationError::NodeLimitExceeded);
    }
    if header.action_count > policy.max_actions() {
        return Err(SpecValidationError::ActionLimitExceeded);
    }
    if header.string_bytes > policy.max_string_bytes() {
        return Err(SpecValidationError::StringPoolLimitExceeded);
    }
    if header.reserved != 0 {
        return Err(SpecValidationError::ReservedNonZero);
    }
    if header.new_revision.0 <= header.base_revision.0 {
        return Err(SpecValidationError::InvalidRevision);
    }
    Ok(())
}

/// Requires exact session generation and revision continuity after frame length is known.
fn validate_session_binding(
    header: &SpecChunkHeader,
    session: &PluginSession,
) -> Result<(), SpecValidationError> {
    if header.plugin_generation != session.generation() {
        return Err(SpecValidationError::GenerationMismatch);
    }
    if header.base_revision != session.committed_revision() {
        return Err(SpecValidationError::RevisionMismatch);
    }
    Ok(())
}

/// Computes the declared frame length with checked arithmetic and the protocol hard cap.
fn expected_frame_length(header: &SpecChunkHeader) -> Result<usize, SpecValidationError> {
    let node_bytes = (header.node_count as usize)
        .checked_mul(SPEC_NODE_RECORD_LEN)
        .ok_or(SpecValidationError::ExactLengthMismatch)?;
    let action_bytes = usize::from(header.action_count)
        .checked_mul(SPEC_ACTION_RECORD_LEN)
        .ok_or(SpecValidationError::ExactLengthMismatch)?;
    SPEC_CHUNK_HEADER_LEN
        .checked_add(node_bytes)
        .and_then(|length| length.checked_add(action_bytes))
        .and_then(|length| length.checked_add(header.string_bytes as usize))
        .filter(|length| *length <= MAX_PLUGIN_FRAME_BYTES)
        .ok_or(SpecValidationError::ExactLengthMismatch)
}

/// Decodes the declared node table and advances the shared frame cursor.
fn decode_nodes(
    bytes: &[u8],
    cursor: &mut usize,
    count: u32,
) -> Result<Vec<SpecNodeRecordV1>, SpecValidationError> {
    let mut nodes = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let end = cursor
            .checked_add(SPEC_NODE_RECORD_LEN)
            .ok_or(SpecValidationError::ExactLengthMismatch)?;
        nodes.push(SpecNodeRecordV1::decode_le(&bytes[*cursor..end])?);
        *cursor = end;
    }
    Ok(nodes)
}

/// Decodes action records and enforces reserved fields and granted capability bits.
fn decode_actions(
    bytes: &[u8],
    cursor: &mut usize,
    count: u16,
    policy: &CapabilityPolicy,
) -> Result<Vec<SpecActionRecordV1>, SpecValidationError> {
    let mut actions = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let end = cursor
            .checked_add(SPEC_ACTION_RECORD_LEN)
            .ok_or(SpecValidationError::ExactLengthMismatch)?;
        let action = SpecActionRecordV1::decode_le(&bytes[*cursor..end])?;
        if action.reserved != 0 {
            return Err(SpecValidationError::ReservedNonZero);
        }
        if action.action_kind >= u32::BITS as u16 {
            return Err(SpecValidationError::InvalidActionKind);
        }
        let capability = 1_u32 << action.action_kind;
        if policy.allowed_action_kinds_mask() & capability == 0 {
            return Err(SpecValidationError::InvalidActionKind);
        }
        actions.push(action);
        *cursor = end;
    }
    Ok(actions)
}

/// Validates identities, root-based topology, policy bounds, and UTF-8 references.
fn validate_nodes(
    nodes: &[SpecNodeRecordV1],
    action_count: u16,
    string_pool: &str,
    policy: &CapabilityPolicy,
) -> Result<Vec<u8>, SpecValidationError> {
    let mut depths = Vec::with_capacity(nodes.len());
    let mut sibling_keys = BTreeSet::new();
    for (index, node) in nodes.iter().enumerate() {
        let depth = validate_node(
            index,
            node,
            &depths,
            &mut sibling_keys,
            action_count,
            string_pool,
            policy,
        )?;
        depths.push(depth);
    }
    Ok(depths)
}

/// Checks one node and computes its depth from the already validated parent.
fn validate_node(
    index: usize,
    node: &SpecNodeRecordV1,
    depths: &[u8],
    sibling_keys: &mut BTreeSet<(u32, u64)>,
    action_count: u16,
    string_pool: &str,
    policy: &CapabilityPolicy,
) -> Result<u8, SpecValidationError> {
    if node.node_key == 0 || !sibling_keys.insert((node.parent_index, node.node_key)) {
        return Err(SpecValidationError::InvalidNodeKey);
    }
    let depth = node_depth(index, node.parent_index, depths)?;
    if usize::from(depth) > MAX_PLUGIN_TREE_DEPTH {
        return Err(SpecValidationError::DepthExceeded);
    }
    if node.style_token > policy.max_style_token() {
        return Err(SpecValidationError::StyleTokenExceeded);
    }
    if node.prim_kind > 5 {
        return Err(SpecValidationError::InvalidPrimitiveKind);
    }
    if node.action_slot != u16::MAX && node.action_slot >= action_count {
        return Err(SpecValidationError::InvalidActionSlot);
    }
    validate_string_reference(node, string_pool)?;
    Ok(depth)
}

/// Requires the first record to be the root and every later parent to precede its child.
fn node_depth(index: usize, parent_index: u32, depths: &[u8]) -> Result<u8, SpecValidationError> {
    if index == 0 {
        return if parent_index == SPEC_ROOT_PARENT_NONE {
            Ok(1)
        } else {
            Err(SpecValidationError::InvalidParent)
        };
    }
    let parent = parent_index as usize;
    if parent >= index {
        return Err(SpecValidationError::InvalidParent);
    }
    Ok(depths[parent].saturating_add(1))
}

/// Enforces zero offset for empty strings and legal UTF-8 slice boundaries otherwise.
fn validate_string_reference(
    node: &SpecNodeRecordV1,
    string_pool: &str,
) -> Result<(), SpecValidationError> {
    if node.str_len == 0 {
        return if node.str_offset == 0 {
            Ok(())
        } else {
            Err(SpecValidationError::EmptyStringOffset)
        };
    }
    let start = node.str_offset as usize;
    let end = start
        .checked_add(node.str_len as usize)
        .ok_or(SpecValidationError::InvalidStringRange)?;
    if end > string_pool.len()
        || !string_pool.is_char_boundary(start)
        || !string_pool.is_char_boundary(end)
    {
        return Err(SpecValidationError::InvalidStringRange);
    }
    Ok(())
}

/// Backwards-compatible alias for the host's non-bypassable validator.
#[inline]
pub fn validate_frame(
    bytes: &[u8],
    session: &PluginSession,
    policy: &CapabilityPolicy,
) -> Result<ValidatedSpecChunk, SpecValidationError> {
    validate_spec_chunk(bytes, session, policy)
}
