// @author kongweiguang

//! Unit tests for `SpecChunk v1` exact frame length rejection, rooted single-parent topology, computed depth `<= 16`, sibling key uniqueness, and slice-level UTF-8 boundaries.

use crate::{
    CapabilityPolicy, MAX_PLUGIN_STRING_BYTES, MAX_PLUGIN_TREE_DEPTH, PluginSession,
    SPEC_CHUNK_MAGIC, SPEC_CHUNK_VERSION, SpecActionRecordV1, SpecChunkHeader, SpecNodeRecordV1,
    SpecPrimKind, SpecValidationError, encode_spec_chunk_v1, validate_spec_chunk,
};
use kpui_types::{NodeKey, Revision};

fn header_for(node_count: u32, action_count: u16, string_bytes: u32) -> SpecChunkHeader {
    SpecChunkHeader {
        magic: SPEC_CHUNK_MAGIC,
        version: SPEC_CHUNK_VERSION,
        flags: 0,
        plugin_generation: 1,
        node_count,
        base_revision: Revision(5),
        new_revision: Revision(6),
        string_bytes,
        action_count,
        reserved: 0,
    }
}

#[test]
fn incomplete_header_only_frame_is_rejected_with_exact_length_mismatch() {
    let session = PluginSession::new(1, Revision(5));
    let policy = CapabilityPolicy::new();

    // Historical P0-05 defect fixture: declares 12 nodes and 2 actions but appends only 5 string bytes!
    let incomplete_hdr = header_for(12, 2, 5);
    let mut bad_wire = Vec::from(incomplete_hdr.encode_le());
    bad_wire.extend_from_slice(b"hello");
    assert_eq!(
        validate_spec_chunk(&bad_wire, &session, &policy),
        Err(SpecValidationError::ExactLengthMismatch {
            actual: 45,
            expected: 40 + 12 * 32 + 2 * 16 + 5,
        })
    );

    let mut huge_str = header_for(1, 0, MAX_PLUGIN_STRING_BYTES + 1);
    assert_eq!(
        validate_spec_chunk(&huge_str.encode_le(), &session, &policy),
        Err(SpecValidationError::StringBytesLimitExceeded {
            bytes: MAX_PLUGIN_STRING_BYTES + 1,
            limit: MAX_PLUGIN_STRING_BYTES,
        })
    );

    huge_str.string_bytes = 0;
    huge_str.base_revision = Revision(4);
    assert_eq!(
        validate_spec_chunk(&huge_str.encode_le(), &session, &policy),
        Err(SpecValidationError::RevisionMismatch {
            expected_base: Revision(5),
            actual_base: Revision(4),
        })
    );
}

#[test]
fn valid_two_node_tree_passes_while_excess_depth_duplicate_sibling_and_mid_utf8_are_rejected() {
    let session = PluginSession::new(1, Revision(5));
    let policy = CapabilityPolicy::new();

    let root = SpecNodeRecordV1::root_container(NodeKey::from_str("plugin/root"));
    let btn = SpecNodeRecordV1::child(NodeKey::from_str("plugin/btn"), 0, SpecPrimKind::Button)
        .with_text_slice(0, 5)
        .with_action_slot(0);
    let act = SpecActionRecordV1::new(7, 42);
    let hdr = header_for(2, 1, 5);
    let wire = encode_spec_chunk_v1(&hdr, &[root, btn], &[act], b"hello");

    let chunk = validate_spec_chunk(&wire, &session, &policy).unwrap();
    assert_eq!(chunk.header(), &hdr);
    assert_eq!(chunk.nodes().len(), 2);
    assert_eq!(chunk.actions().len(), 1);
    assert_eq!(chunk.string_pool(), "hello");

    // 1. Duplicate sibling key under parent 0 -> DuplicateSiblingKey.
    let dup_btn = SpecNodeRecordV1::child(NodeKey::from_str("plugin/btn"), 0, SpecPrimKind::Text);
    let dup_wire = encode_spec_chunk_v1(&header_for(3, 0, 0), &[root, dup_btn, dup_btn], &[], b"");
    assert!(matches!(
        validate_spec_chunk(&dup_wire, &session, &policy),
        Err(SpecValidationError::DuplicateSiblingKey {
            parent_index: 0,
            ..
        })
    ));

    // 2. Depth 17 (> MAX_PLUGIN_TREE_DEPTH = 16) -> TreeDepthExceeded.
    let mut chain = vec![root];
    for idx in 1..=(MAX_PLUGIN_TREE_DEPTH as u32 + 1) {
        chain.push(SpecNodeRecordV1::child(
            NodeKey(u64::from(idx) + 100),
            idx - 1,
            SpecPrimKind::Container,
        ));
    }
    let deep_wire = encode_spec_chunk_v1(&header_for(chain.len() as u32, 0, 0), &chain, &[], b"");
    assert_eq!(
        validate_spec_chunk(&deep_wire, &session, &policy),
        Err(SpecValidationError::TreeDepthExceeded {
            node_index: 17,
            depth: 17,
            max_depth: MAX_PLUGIN_TREE_DEPTH,
        })
    );

    // 3. Valid UTF-8 string pool (2 CJK chars = 6 bytes), but node slices mid-codepoint (0..2) -> InvalidStringSlice!
    let cjk = "中文".as_bytes();
    let mid_slice_child =
        SpecNodeRecordV1::child(NodeKey::from_str("plugin/cjk"), 0, SpecPrimKind::Text)
            .with_text_slice(0, 2);
    let mid_wire = encode_spec_chunk_v1(
        &header_for(2, 0, cjk.len() as u32),
        &[root, mid_slice_child],
        &[],
        cjk,
    );
    assert_eq!(
        validate_spec_chunk(&mid_wire, &session, &policy),
        Err(SpecValidationError::InvalidStringSlice {
            node_index: 1,
            offset: 0,
            len: 2,
        })
    );
}
