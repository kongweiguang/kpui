// @author kongweiguang

//! Parent-local identity, sticky emit errors, and bounded scope-owned payload data.

use crate::driver::ComponentProps;
use crate::slot::{ActionBinding, PropBinding, RegistryId};
use core::fmt::{self, Write as _};
use kpui_types::{LocalNodeKey, NodeId, NodeKey, Revision, ScopeId, SourceSite, mix64};

/// Maximum declarative tree depth shared by emit and reconciliation.
pub const MAX_TREE_DEPTH: usize = 128;

/// Compatibility alias for the shared tree-depth limit.
pub const MAX_CONTAINER_DEPTH: usize = MAX_TREE_DEPTH;

/// Maximum dynamic UTF-8 payload bytes owned by one scope.
pub const MAX_SCOPE_PAYLOAD_BYTES: usize = 262_144;

/// Persistent identity key for one node under a specific parent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ReconcileKey {
    pub scope: ScopeId,
    pub parent: NodeId,
    pub local: LocalNodeKey,
}

impl ReconcileKey {
    /// Constructs a parent-local key while retaining the row namespace bit.
    #[inline]
    #[must_use]
    pub const fn new(scope: ScopeId, parent: NodeId, local: LocalNodeKey) -> Self {
        Self {
            scope,
            parent,
            local,
        }
    }
}

/// Structural or capacity violation during a candidate emit or commit.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmitError {
    /// A zero `NodeKey` was emitted.
    InvalidNodeKey { site: SourceSite },
    /// Two children under one parent used the same namespaced local key.
    DuplicateSiblingKey {
        parent_slot: u32,
        key: NodeKey,
        local_key: LocalNodeKey,
        first_site: SourceSite,
        duplicate_site: SourceSite,
    },
    /// `end()` had no matching open container.
    UnbalancedContainerClose { site: SourceSite },
    /// `finish()` found open containers.
    UnclosedContainers {
        open_count: usize,
        last_open_site: SourceSite,
    },
    /// A binding was emitted before a target slot.
    BindingWithoutTarget { site: SourceSite },
    /// The tree depth exceeded the shared maximum.
    MaxDepthExceeded { limit: usize, site: SourceSite },
    /// The scope exceeded the maximum slot count.
    SlotCapacityExceeded { limit: usize, site: SourceSite },
    /// The scope payload byte cap was exceeded.
    PayloadLimitExceeded { limit: usize, site: SourceSite },
    /// A `Display` implementation returned `fmt::Error`.
    FormattingFailed { site: SourceSite },
    /// A bound route came from a different registry or from an unbound writer.
    ForeignRegistryRoute {
        expected: Option<RegistryId>,
        actual: RegistryId,
        site: SourceSite,
    },
    /// A bound component driver came from a different registry or an unbound writer.
    ForeignRegistryComponent {
        expected: Option<RegistryId>,
        actual: RegistryId,
        site: SourceSite,
    },
}

impl fmt::Display for EmitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl core::error::Error for EmitError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StaticStringDescriptor {
    slot_index: u32,
    text: &'static str,
}

/// Scope attachment metadata kept beside the slot payload it describes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MountDescriptor {
    slot_index: u32,
    child_scope: ScopeId,
    component_id: Option<u32>,
}

impl MountDescriptor {
    /// Creates a child scope or component attachment record.
    #[must_use]
    pub const fn new(slot_index: u32, child_scope: ScopeId, component_id: Option<u32>) -> Self {
        Self {
            slot_index,
            child_scope,
            component_id,
        }
    }

    /// Returns the slot that owns this attachment.
    #[must_use]
    pub const fn slot_index(self) -> u32 {
        self.slot_index
    }

    /// Returns the mounted child scope.
    #[must_use]
    pub const fn child_scope(self) -> ScopeId {
        self.child_scope
    }

    /// Returns the registered component type index, when present.
    #[must_use]
    pub const fn component_id(self) -> Option<u32> {
        self.component_id
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ExternalResourceRevision {
    resource_id: u64,
    revision: Revision,
}

struct BoundedWriter<'a> {
    bytes: &'a mut Vec<u8>,
    hit_cap: bool,
}

impl fmt::Write for BoundedWriter<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let Some(end) = self.bytes.len().checked_add(text.len()) else {
            self.hit_cap = true;
            return Err(fmt::Error);
        };
        if end > MAX_SCOPE_PAYLOAD_BYTES {
            self.hit_cap = true;
            return Err(fmt::Error);
        }
        self.bytes.extend_from_slice(text.as_bytes());
        Ok(())
    }
}

/// All scope-private text, mount, event, property, and resource payload records.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScopePayloadBank {
    bytes: Vec<u8>,
    ranges: Vec<(u32, u32)>,
    static_strings: Vec<StaticStringDescriptor>,
    mounts: Vec<MountDescriptor>,
    actions: Vec<ActionBinding>,
    props: Vec<PropBinding>,
    resources: Vec<ExternalResourceRevision>,
}

impl ScopePayloadBank {
    /// Creates an empty payload bank.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            bytes: Vec::new(),
            ranges: Vec::new(),
            static_strings: Vec::new(),
            mounts: Vec::new(),
            actions: Vec::new(),
            props: Vec::new(),
            resources: Vec::new(),
        }
    }

    /// Reserves storage for a reusable writer or candidate chunk.
    #[must_use]
    pub fn with_capacity(byte_cap: usize, entry_cap: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(byte_cap.min(MAX_SCOPE_PAYLOAD_BYTES)),
            ranges: Vec::with_capacity(entry_cap),
            static_strings: Vec::with_capacity(entry_cap / 4),
            mounts: Vec::with_capacity(entry_cap / 8),
            actions: Vec::with_capacity(entry_cap / 4),
            props: Vec::with_capacity(entry_cap / 8),
            resources: Vec::with_capacity(entry_cap / 8),
        }
    }

    /// Clears logical content while keeping vector capacities for warm re-emits.
    pub fn clear_keep_capacity(&mut self) {
        self.bytes.clear();
        self.ranges.clear();
        self.static_strings.clear();
        self.mounts.clear();
        self.actions.clear();
        self.props.clear();
        self.resources.clear();
    }

    /// Appends dynamic UTF-8 bytes and returns a low-bit tagged local descriptor index.
    pub fn push_str(&mut self, text: &str, site: SourceSite) -> Result<u32, EmitError> {
        self.ensure_payload_room(text.len(), site)?;
        let offset = self.bytes.len() as u32;
        let len = text.len() as u32;
        let index = u32::try_from(self.ranges.len()).map_err(|_| Self::capacity_error(site))?;
        self.bytes.extend_from_slice(text.as_bytes());
        self.ranges.push((offset, len));
        Ok(index)
    }

    /// Appends a static descriptor without copying its string bytes.
    pub fn push_static(&mut self, slot_index: u32, text: &'static str) -> Result<u32, EmitError> {
        let index = u32::try_from(self.static_strings.len())
            .map_err(|_| Self::capacity_error(SourceSite::synthetic("payload", 0, 0)))?;
        if index >= 0x8000_0000 {
            return Err(Self::capacity_error(SourceSite::synthetic("payload", 0, 0)));
        }
        self.static_strings
            .push(StaticStringDescriptor { slot_index, text });
        Ok(index | 0x8000_0000)
    }

    /// Formats directly into the capped UTF-8 buffer and rolls back partial writes on error.
    pub fn push_fmt(
        &mut self,
        args: fmt::Arguments<'_>,
        site: SourceSite,
    ) -> Result<u32, EmitError> {
        let start = self.bytes.len();
        let index = u32::try_from(self.ranges.len()).map_err(|_| Self::capacity_error(site))?;
        let mut writer = BoundedWriter {
            bytes: &mut self.bytes,
            hit_cap: false,
        };
        if writer.write_fmt(args).is_err() {
            let hit_cap = writer.hit_cap;
            self.bytes.truncate(start);
            return if hit_cap {
                Err(Self::capacity_error(site))
            } else {
                Err(EmitError::FormattingFailed { site })
            };
        }
        let offset = u32::try_from(start).map_err(|_| Self::capacity_error(site))?;
        let len =
            u32::try_from(self.bytes.len() - start).map_err(|_| Self::capacity_error(site))?;
        self.ranges.push((offset, len));
        Ok(index)
    }

    /// Resolves either a static descriptor or a dynamic byte range.
    #[must_use]
    pub fn get_text(&self, index: u32) -> Option<&str> {
        if index & 0x8000_0000 != 0 {
            return self
                .static_strings
                .get((index & 0x7fff_ffff) as usize)
                .map(|entry| entry.text);
        }
        let &(offset, len) = self.ranges.get(index as usize)?;
        let start = offset as usize;
        let end = start.checked_add(len as usize)?;
        core::str::from_utf8(self.bytes.get(start..end)?).ok()
    }

    /// Adds a child scope attachment descriptor.
    pub(crate) fn push_mount(&mut self, descriptor: MountDescriptor) {
        self.mounts.push(descriptor);
    }

    /// Appends an ownership-checked action record and returns its range start.
    pub(crate) fn push_action(&mut self, action: ActionBinding) -> Result<u32, EmitError> {
        let index = u32::try_from(self.actions.len())
            .map_err(|_| Self::capacity_error(SourceSite::synthetic("payload", 0, 0)))?;
        self.actions.push(action);
        Ok(index)
    }

    /// Appends a property binding record.
    pub(crate) fn push_prop(&mut self, prop: PropBinding) {
        self.props.push(prop);
    }

    /// Adds an external resource version stamp.
    pub fn push_resource_revision(&mut self, resource_id: u64, revision: Revision) {
        self.resources.push(ExternalResourceRevision {
            resource_id,
            revision,
        });
    }

    /// Returns the deterministic fingerprint of every payload category.
    #[must_use]
    pub fn content_digest(&self) -> u64 {
        let mut hash = 0x517c_c1b7_2722_0a95;
        hash = mix_bytes(hash, &self.bytes);
        for &(offset, len) in &self.ranges {
            hash = mix_word(hash, (u64::from(offset) << 32) | u64::from(len));
        }
        for entry in &self.static_strings {
            hash = mix_word(hash, u64::from(entry.slot_index));
            hash = mix_bytes(hash, entry.text.as_bytes());
        }
        for mount in &self.mounts {
            hash = mix_word(hash, u64::from(mount.slot_index));
            hash = mix_word(hash, mount.child_scope.raw());
            hash = mix_word(hash, u64::from(mount.component_id.unwrap_or(u32::MAX)));
        }
        for action in &self.actions {
            hash = mix_word(hash, action.route.raw());
            hash = mix_word(hash, action.payload);
        }
        for prop in &self.props {
            hash = mix_word(hash, prop.signal.raw());
            hash = mix_word(hash, u64::from(prop.target_slot));
            hash = mix_word(
                hash,
                (u64::from(prop.prop_kind) << 16) | u64::from(prop.flags),
            );
        }
        for resource in &self.resources {
            hash = mix_word(hash, resource.resource_id);
            hash = mix_word(hash, resource.revision.get());
        }
        hash
    }

    /// Hash-accelerated exact comparison across all six scope-private payload categories.
    #[must_use]
    pub fn content_eq(&self, other: &Self) -> bool {
        self.content_digest() == other.content_digest()
            && self.bytes == other.bytes
            && self.ranges == other.ranges
            && self.static_strings == other.static_strings
            && self.mounts == other.mounts
            && self.actions == other.actions
            && self.props == other.props
            && self.resources == other.resources
    }

    /// Returns the dynamic UTF-8 bytes currently owned by this bank.
    #[must_use]
    pub fn byte_len(&self) -> usize {
        self.bytes.len()
    }

    /// Returns the dynamic bytes addressed by a text descriptor, if it is not static.
    #[must_use]
    pub(crate) fn payload_bytes(&self, index: u32) -> Option<&[u8]> {
        if index & 0x8000_0000 != 0 {
            return None;
        }
        let &(offset, len) = self.ranges.get(index as usize)?;
        let start = offset as usize;
        let end = start.checked_add(len as usize)?;
        self.bytes.get(start..end)
    }

    /// Returns all mount descriptors.
    #[must_use]
    pub fn mounts(&self) -> &[MountDescriptor] {
        &self.mounts
    }

    /// Returns all property binding records.
    #[must_use]
    pub fn props(&self) -> &[PropBinding] {
        &self.props
    }

    /// Compares external resource revision stamps exactly.
    pub(crate) fn resource_revisions_eq(&self, other: &Self) -> bool {
        self.resources == other.resources
    }

    pub(crate) fn actions(&self) -> &[ActionBinding] {
        &self.actions
    }

    fn ensure_payload_room(&self, count: usize, site: SourceSite) -> Result<(), EmitError> {
        match self.bytes.len().checked_add(count) {
            Some(total) if total <= MAX_SCOPE_PAYLOAD_BYTES => Ok(()),
            _ => Err(Self::capacity_error(site)),
        }
    }

    fn capacity_error(site: SourceSite) -> EmitError {
        EmitError::PayloadLimitExceeded {
            limit: MAX_SCOPE_PAYLOAD_BYTES,
            site,
        }
    }
}

fn mix_word(seed: u64, word: u64) -> u64 {
    mix64(seed ^ word)
}

fn mix_bytes(mut seed: u64, bytes: &[u8]) -> u64 {
    seed = mix_word(seed, bytes.len() as u64);
    for chunk in bytes.chunks(8) {
        let mut word = [0u8; 8];
        word[..chunk.len()].copy_from_slice(chunk);
        seed = mix_word(seed, u64::from_le_bytes(word));
    }
    seed
}

/// Immutable committed scope contents and the physical slot allocation that owns their lifetime.
#[derive(Clone, Debug)]
pub struct CommittedChunk {
    pub(crate) handle: crate::slot::ChunkHandle,
    pub(crate) payloads: ScopePayloadBank,
    pub(crate) component_props: Vec<ComponentProps>,
    pub(crate) registry_id: Option<RegistryId>,
    pub(crate) generation: u32,
}

impl CommittedChunk {
    /// Creates an empty committed scope chunk.
    #[must_use]
    pub const fn empty(registry_id: Option<RegistryId>) -> Self {
        Self {
            handle: crate::slot::ChunkHandle::EMPTY,
            payloads: ScopePayloadBank::new(),
            component_props: Vec::new(),
            registry_id,
            generation: 0,
        }
    }

    /// Returns the registry owner recorded when the chunk was committed.
    #[must_use]
    pub const fn registry_id(&self) -> Option<RegistryId> {
        self.registry_id
    }

    /// Returns the monotonically advanced chunk generation.
    #[must_use]
    pub const fn generation(&self) -> u32 {
        self.generation
    }

    /// Returns a read-only view of the scope payload bank.
    #[must_use]
    pub const fn payloads(&self) -> &ScopePayloadBank {
        &self.payloads
    }
}
