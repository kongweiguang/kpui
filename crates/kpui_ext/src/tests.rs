// @author kongweiguang

//! Golden `SpecChunk v1` vectors and host validation regression tests.

use crate::{
    CapabilityPolicy, MAX_PLUGIN_ACTIONS, MAX_PLUGIN_FRAME_BYTES, MAX_PLUGIN_NODES,
    MAX_PLUGIN_STRING_BYTES, MAX_PLUGIN_TREE_DEPTH, PluginSession, SPEC_ACTION_RECORD_LEN,
    SPEC_CHUNK_HEADER_LEN, SPEC_FLAG_FULL_SNAPSHOT, SPEC_NODE_RECORD_LEN, SpecActionRecordV1,
    SpecChunkHeader, SpecNodeRecordV1, SpecValidationError, validate_spec_chunk,
};
use kpui_types::Revision;

/// One golden invalid frame and its exact rejection reason.
#[derive(Clone, Debug, PartialEq, Eq)]
struct InvalidGoldenVector {
    name: &'static str,
    bytes: Vec<u8>,
    expected_error: SpecValidationError,
}

/// Returns the canonical valid chain covering depths one through sixteen.
fn valid_depth_16_vector() -> Vec<u8> {
    build_chain(16, true)
}

/// Returns the frozen negative byte vectors used by the reference implementation.
fn invalid_vectors() -> Vec<InvalidGoldenVector> {
    let valid = valid_depth_16_vector();
    let mut invalid_flags_zero = valid.clone();
    write_u16(&mut invalid_flags_zero, 6, 0x0000);
    let mut invalid_flags_reserved = valid.clone();
    write_u16(&mut invalid_flags_reserved, 6, 0x0002);

    let short_header = SpecChunkHeader::full_snapshot(1, 1, 0, 1, 5, 0);
    let mut truncated = short_header.to_bytes().to_vec();
    truncated.extend_from_slice(b"hello");

    let mut empty_offset = valid.clone();
    let second_node = SPEC_CHUNK_HEADER_LEN + SPEC_NODE_RECORD_LEN;
    write_u32(&mut empty_offset, second_node + 16, 1);

    let forward_parent = build_frame(12, 10, &[node(1, u32::MAX), node(2, 2)], &[], b"");
    let duplicate_key = build_frame(
        12,
        10,
        &[node(1, u32::MAX), node(2, 0), node(2, 0)],
        &[],
        b"",
    );
    let deep_chain = build_chain(17, true);
    let mut invalid_primitive = valid;
    write_u16(&mut invalid_primitive, SPEC_CHUNK_HEADER_LEN + 26, 6);

    vec![
        InvalidGoldenVector {
            name: "flags_zero",
            bytes: invalid_flags_zero,
            expected_error: SpecValidationError::InvalidFrameFlags,
        },
        InvalidGoldenVector {
            name: "flags_reserved_v2_delta",
            bytes: invalid_flags_reserved,
            expected_error: SpecValidationError::InvalidFrameFlags,
        },
        InvalidGoldenVector {
            name: "truncated_45_byte_frame",
            bytes: truncated,
            expected_error: SpecValidationError::ExactLengthMismatch,
        },
        InvalidGoldenVector {
            name: "empty_string_nonzero_offset",
            bytes: empty_offset,
            expected_error: SpecValidationError::EmptyStringOffset,
        },
        InvalidGoldenVector {
            name: "forward_parent_dag_edge",
            bytes: forward_parent,
            expected_error: SpecValidationError::InvalidParent,
        },
        InvalidGoldenVector {
            name: "duplicate_sibling_node_key",
            bytes: duplicate_key,
            expected_error: SpecValidationError::InvalidNodeKey,
        },
        InvalidGoldenVector {
            name: "depth_seventeen",
            bytes: deep_chain,
            expected_error: SpecValidationError::DepthExceeded,
        },
        InvalidGoldenVector {
            name: "primitive_kind_six",
            bytes: invalid_primitive,
            expected_error: SpecValidationError::InvalidPrimitiveKind,
        },
    ]
}

/// Builds a deterministic full snapshot with a single root-to-leaf chain.
fn build_chain(depth: usize, with_payloads: bool) -> Vec<u8> {
    let mut nodes = Vec::with_capacity(depth);
    for index in 0..depth {
        let root_payload = index == 0 && with_payloads;
        let mut record = node(
            index as u64 + 1,
            if index == 0 {
                u32::MAX
            } else {
                index as u32 - 1
            },
        );
        if root_payload {
            record.style_token = 7;
            record.str_len = 5;
            record.action_slot = 0;
            record.prim_kind = 2;
            record.width_q2 = 40;
            record.height_q2 = 24;
        }
        nodes.push(record);
    }
    let actions = if with_payloads {
        vec![SpecActionRecordV1 {
            local_action_id: 0x1122_3344,
            action_kind: 2,
            reserved: 0,
            payload: 0x0102_0304_0506_0708,
        }]
    } else {
        Vec::new()
    };
    build_frame(
        11,
        10,
        &nodes,
        &actions,
        if with_payloads { b"hello" } else { b"" },
    )
}

/// Encodes complete tables after deriving their exact lengths for the header.
fn build_frame(
    new_revision: u64,
    base_revision: u64,
    nodes: &[SpecNodeRecordV1],
    actions: &[SpecActionRecordV1],
    string_pool: &[u8],
) -> Vec<u8> {
    let header = SpecChunkHeader::full_snapshot(
        1,
        nodes.len() as u32,
        base_revision,
        new_revision,
        string_pool.len() as u32,
        actions.len() as u16,
    );
    let mut bytes = Vec::with_capacity(
        SPEC_CHUNK_HEADER_LEN
            + nodes.len() * SPEC_NODE_RECORD_LEN
            + actions.len() * SPEC_ACTION_RECORD_LEN
            + string_pool.len(),
    );
    bytes.extend_from_slice(&header.to_bytes());
    for record in nodes {
        bytes.extend_from_slice(&record.to_bytes());
    }
    for record in actions {
        bytes.extend_from_slice(&record.to_bytes());
    }
    bytes.extend_from_slice(string_pool);
    bytes
}

/// Creates one node record with all optional fields cleared.
fn node(node_key: u64, parent_index: u32) -> SpecNodeRecordV1 {
    SpecNodeRecordV1 {
        node_key,
        parent_index,
        style_token: 0,
        str_offset: 0,
        str_len: 0,
        action_slot: u16::MAX,
        prim_kind: 0,
        width_q2: 0,
        height_q2: 0,
    }
}

/// Writes a little-endian 16-bit integer into a fixed fixture offset.
fn write_u16(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

/// Writes a little-endian 32-bit integer into a fixed fixture offset.
fn write_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

/// Creates a host policy that grants every representable action kind for golden fixtures.
fn allow_all_policy() -> CapabilityPolicy {
    CapabilityPolicy::new().with_allowed_action_kinds_mask(u32::MAX)
}

/// Confirms the frozen record sizes, flags, quotas, and maximum-frame arithmetic.
#[test]
fn wire_constants_and_maximum_length_match_docs() {
    assert_eq!(SPEC_CHUNK_HEADER_LEN, 40);
    assert_eq!(SPEC_NODE_RECORD_LEN, 32);
    assert_eq!(SPEC_ACTION_RECORD_LEN, 16);
    assert_eq!(SPEC_FLAG_FULL_SNAPSHOT, 0x0001);
    assert_eq!(MAX_PLUGIN_NODES, 4_096);
    assert_eq!(MAX_PLUGIN_ACTIONS, 1_024);
    assert_eq!(MAX_PLUGIN_STRING_BYTES, 262_144);
    assert_eq!(MAX_PLUGIN_TREE_DEPTH, 16);
    assert_eq!(MAX_PLUGIN_FRAME_BYTES, 409_640);
    assert_eq!(
        SPEC_CHUNK_HEADER_LEN
            + 4_096 * SPEC_NODE_RECORD_LEN
            + 1_024 * SPEC_ACTION_RECORD_LEN
            + 262_144,
        MAX_PLUGIN_FRAME_BYTES
    );
}

/// Confirms exact little-endian fields and offsets for each fixed record.
#[test]
fn canonical_record_bytes_match_frozen_offsets() {
    let header = SpecChunkHeader::full_snapshot(9, 16, 10, 11, 5, 1).to_bytes();
    assert_eq!(&header[0..4], b"KPSP");
    assert_eq!(&header[4..8], &[1, 0, 1, 0]);
    assert_eq!(&header[8..16], &[9, 0, 0, 0, 16, 0, 0, 0]);
    assert_eq!(&header[16..24], &[10, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(&header[24..32], &[11, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(&header[32..40], &[5, 0, 0, 0, 1, 0, 0, 0]);

    let mut canonical_node = node(1, u32::MAX);
    canonical_node.style_token = 7;
    canonical_node.str_len = 5;
    canonical_node.action_slot = 0;
    canonical_node.prim_kind = 2;
    canonical_node.width_q2 = 40;
    canonical_node.height_q2 = 24;
    let node_bytes = canonical_node.to_bytes();
    assert_eq!(&node_bytes[0..8], &[1, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(&node_bytes[8..16], &[255, 255, 255, 255, 7, 0, 0, 0]);
    assert_eq!(&node_bytes[16..24], &[0, 0, 0, 0, 5, 0, 0, 0]);
    assert_eq!(&node_bytes[24..32], &[0, 0, 2, 0, 40, 0, 24, 0]);

    let action = SpecActionRecordV1 {
        local_action_id: 0x1122_3344,
        action_kind: 2,
        reserved: 0,
        payload: 0x0102_0304_0506_0708,
    }
    .to_bytes();
    assert_eq!(&action[0..8], &[68, 51, 34, 17, 2, 0, 0, 0]);
    assert_eq!(&action[8..16], &[8, 7, 6, 5, 4, 3, 2, 1]);
}

/// Confirms the deterministic positive vector validates every legal depth and carries payload data.
#[test]
fn valid_vector_covers_depth_one_through_sixteen() {
    let bytes = valid_depth_16_vector();
    assert_eq!(bytes, valid_depth_16_vector());
    assert_eq!(bytes.len(), 40 + 16 * 32 + 16 + 5);
    let session = PluginSession::new(1, Revision(10));
    let validated = validate_spec_chunk(&bytes, &session, &allow_all_policy());
    assert!(matches!(validated, Ok(frame)
        if frame.string_pool() == "hello"
            && frame.actions().len() == 1
            && frame.depths() == (1_u8..=16).collect::<Vec<_>>().as_slice()));
}

/// Confirms every frozen negative byte vector returns its exact host error.
#[test]
fn invalid_vectors_cover_flags_lengths_topology_strings_depth_and_primitives() {
    let vectors = invalid_vectors();
    assert_eq!(vectors.len(), 8);
    let session = PluginSession::new(1, Revision(10));
    let policy = allow_all_policy();
    for vector in vectors {
        assert_eq!(
            validate_spec_chunk(&vector.bytes, &session, &policy),
            Err(vector.expected_error),
            "{}",
            vector.name
        );
    }
    assert_eq!(invalid_vectors()[2].bytes.len(), 45);
}

/// Confirms accepted frames are bound to the active generation and committed base revision.
#[test]
fn session_generation_and_revision_are_bound() {
    let bytes = valid_depth_16_vector();
    let stale_generation = PluginSession::new(2, Revision(10));
    let stale_revision = PluginSession::new(1, Revision(9));
    let policy = allow_all_policy();
    assert_eq!(
        validate_spec_chunk(&bytes, &stale_generation, &policy).map(|_| ()),
        Err(SpecValidationError::GenerationMismatch)
    );
    assert_eq!(
        validate_spec_chunk(&bytes, &stale_revision, &policy).map(|_| ()),
        Err(SpecValidationError::RevisionMismatch)
    );
}

/// Confirms the host rejects a node style token above its configured ceiling.
#[test]
fn host_policy_caps_style_tokens() {
    let policy = allow_all_policy().with_max_style_token(6);
    let session = PluginSession::new(1, Revision(10));
    assert_eq!(
        validate_spec_chunk(&valid_depth_16_vector(), &session, &policy).map(|_| ()),
        Err(SpecValidationError::StyleTokenExceeded)
    );
}

/// Confirms action kinds require an in-range bit explicitly granted by the host.
#[test]
fn action_capability_mask_is_enforced() {
    let bytes = valid_depth_16_vector();
    let session = PluginSession::new(1, Revision(10));
    let denied = CapabilityPolicy::new().with_allowed_action_kinds_mask(1 << 1);
    assert_eq!(
        validate_spec_chunk(&bytes, &session, &denied).map(|_| ()),
        Err(SpecValidationError::InvalidActionKind)
    );
    let granted = CapabilityPolicy::new().with_allowed_action_kinds_mask(1 << 2);
    assert!(validate_spec_chunk(&bytes, &session, &granted).is_ok());
}

/// Confirms all reserved v1 flag bits are rejected even when the full-snapshot bit is present.
#[test]
fn all_noncanonical_frame_flags_are_rejected() {
    let session = PluginSession::new(1, Revision(10));
    let policy = allow_all_policy();
    for flags in [0x0000, 0x0002, 0x0003, 0x0005, 0x8001, u16::MAX] {
        let mut bytes = valid_depth_16_vector();
        write_u16(&mut bytes, 6, flags);
        assert_eq!(
            validate_spec_chunk(&bytes, &session, &policy),
            Err(SpecValidationError::InvalidFrameFlags),
            "flags={flags:#06x}"
        );
    }
}

/// Confirms UTF-8 pools, string boundaries, and empty-string offsets are independently checked.
#[test]
fn utf8_pool_and_string_ranges_are_checked() {
    let session = PluginSession::new(1, Revision(10));
    let policy = allow_all_policy();
    let root = node(1, u32::MAX);
    let child = node(2, 0).with_text_slice(0, 2);
    let pool = "中文".as_bytes();
    let bytes = build_frame(11, 10, &[root, child], &[], pool);
    assert_eq!(
        validate_spec_chunk(&bytes, &session, &policy),
        Err(SpecValidationError::InvalidStringRange)
    );

    let mut invalid_utf8 = build_frame(11, 10, &[root], &[], &[0xff]);
    let declared_string_bytes = u32::from_le_bytes([
        invalid_utf8[32],
        invalid_utf8[33],
        invalid_utf8[34],
        invalid_utf8[35],
    ]);
    assert_eq!(declared_string_bytes, 1);
    assert_eq!(
        validate_spec_chunk(&invalid_utf8, &session, &policy),
        Err(SpecValidationError::InvalidUtf8)
    );
    invalid_utf8[SPEC_CHUNK_HEADER_LEN] = 0xfe;
    assert_eq!(
        validate_spec_chunk(&invalid_utf8, &session, &policy),
        Err(SpecValidationError::InvalidUtf8)
    );
}

/// Confirms action slots and reserved record fields cannot bypass the validator.
#[test]
fn action_slots_and_reserved_fields_are_checked() {
    let session = PluginSession::new(1, Revision(10));
    let policy = allow_all_policy();
    let root = node(1, u32::MAX);
    let invalid_slot = SpecNodeRecordV1 {
        action_slot: 0,
        ..root
    };
    assert_eq!(
        validate_spec_chunk(
            &build_frame(11, 10, &[invalid_slot], &[], b""),
            &session,
            &policy
        ),
        Err(SpecValidationError::InvalidActionSlot)
    );

    let mut nonzero_header_reserved = build_frame(11, 10, &[root], &[], b"");
    write_u16(&mut nonzero_header_reserved, 38, 1);
    assert_eq!(
        validate_spec_chunk(&nonzero_header_reserved, &session, &policy),
        Err(SpecValidationError::ReservedNonZero)
    );

    let action = SpecActionRecordV1::new(7, 2, 42);
    let mut nonzero_action_reserved = build_frame(11, 10, &[root], &[action], b"");
    let reserved_offset = SPEC_CHUNK_HEADER_LEN + SPEC_NODE_RECORD_LEN + 6;
    write_u16(&mut nonzero_action_reserved, reserved_offset, 1);
    assert_eq!(
        validate_spec_chunk(&nonzero_action_reserved, &session, &policy),
        Err(SpecValidationError::ReservedNonZero)
    );
}

/// Confirms frame builders preserve the reference record-count and byte-order contract.
#[test]
fn frame_builder_matches_declared_table_lengths() {
    let bytes = build_frame(11, 10, &[node(1, u32::MAX)], &[], b"");
    assert_eq!(bytes.len(), SPEC_CHUNK_HEADER_LEN + SPEC_NODE_RECORD_LEN);
    assert_eq!(&bytes[0..4], b"KPSP");
    assert_eq!(
        u16::from_le_bytes([bytes[6], bytes[7]]),
        SPEC_FLAG_FULL_SNAPSHOT
    );
    assert_eq!(
        u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]),
        1
    );
    assert_eq!(u16::from_le_bytes([bytes[36], bytes[37]]), 0);
}
