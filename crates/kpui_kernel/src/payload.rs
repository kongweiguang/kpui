// @author kongweiguang

//! Parent-local persistent `ReconcileKey`, emit structural error `EmitError`, and bounded per-scope UTF-8 `ScopePayloadBank`.

use core::fmt::{self, Write as _};
use kpui_types::{NodeId, NodeKey, ScopeId, SourceSite, mix64};

/// Shared hard nesting depth limit across emit and reconcile (prevents depth-limit drift between layers).
pub const MAX_TREE_DEPTH: usize = 128;

/// Container nesting depth alias for `MAX_TREE_DEPTH`.
pub const MAX_CONTAINER_DEPTH: usize = MAX_TREE_DEPTH;

/// Maximum byte capacity of a single scope's dynamic UTF-8 text pool (`4 MiB`).
pub const MAX_SCOPE_PAYLOAD_BYTES: usize = 4 * 1024 * 1024;

/// Composite persistent identity key for reconciliation (fixes `A02`).
///
/// Rationale: distinct parent containers within one `ScopeId` legitimately reuse local semantic keys (e.g., `"icon"` and
/// `"label"` inside sibling buttons). Including `parent: NodeId` guarantees sibling uniqueness while preserving focus, hot
/// state, and layout caches across reorders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ReconcileKey {
    pub scope: ScopeId,
    pub parent: NodeId,
    pub key: NodeKey,
}

impl ReconcileKey {
    /// Constructs a parent-local reconcile key (scope roots use `NodeId::INVALID` as the virtual parent).
    #[inline]
    #[must_use]
    pub const fn new(scope: ScopeId, parent: NodeId, key: NodeKey) -> Self {
        Self { scope, parent, key }
    }
}

/// Structural or capacity violation during declarative emit (maps to `KUI001`, `KUI016`, and `KUI017`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmitError {
    /// Emitted `NodeKey::INVALID` (zero key).
    InvalidNodeKey { site: SourceSite },
    /// Duplicate sibling `NodeKey` under the same parent and key namespace (`KUI001`); rejects the whole candidate chunk and reports both source sites.
    DuplicateSiblingKey {
        parent_slot: u32,
        key: NodeKey,
        first_site: SourceSite,
        duplicate_site: SourceSite,
    },
    /// Called `end()` with no matching open container (`KUI016`).
    UnbalancedContainerClose { site: SourceSite },
    /// Called `finish()` with containers still lacking a matching `end()` (`KUI016`).
    UnclosedContainers {
        open_count: usize,
        last_open_site: SourceSite,
    },
    /// Attempted to attach an event or signal binding before emitting any target slot.
    BindingWithoutTarget { site: SourceSite },
    /// Container nesting depth exceeded `MAX_TREE_DEPTH` (`128`).
    NestingDepthExceeded { limit: usize, site: SourceSite },
    /// Scope slot count exceeded `MAX_SLOTS_PER_SCOPE`.
    SlotLimitExceeded { limit: usize, site: SourceSite },
    /// Scope dynamic string bytes exceeded `MAX_SCOPE_PAYLOAD_BYTES` (bounded before append to prevent unbounded growth).
    PayloadLimitExceeded { limit: usize, site: SourceSite },
    /// A `Display::fmt` implementation itself returned `fmt::Error` during `text_fmt`.
    FormattingFailed { site: SourceSite },
}

impl fmt::Display for EmitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidNodeKey { site } => {
                write!(f, "invalid zero NodeKey at {}:{}", site.file, site.line)
            }
            Self::DuplicateSiblingKey {
                key,
                first_site,
                duplicate_site,
                ..
            } => write!(
                f,
                "duplicate sibling NodeKey({:#x}) at {}:{} (first declared at {}:{})",
                key.0, duplicate_site.file, duplicate_site.line, first_site.file, first_site.line
            ),
            Self::UnbalancedContainerClose { site } => {
                write!(
                    f,
                    "unmatched SlotWriter::end() at {}:{}",
                    site.file, site.line
                )
            }
            Self::UnclosedContainers {
                open_count,
                last_open_site,
            } => write!(
                f,
                "{open_count} unclosed container(s), last opened at {}:{}",
                last_open_site.file, last_open_site.line
            ),
            Self::BindingWithoutTarget { site } => {
                write!(
                    f,
                    "binding attached without preceding slot at {}:{}",
                    site.file, site.line
                )
            }
            Self::NestingDepthExceeded { limit, site } => {
                write!(
                    f,
                    "container depth exceeded {limit} at {}:{}",
                    site.file, site.line
                )
            }
            Self::SlotLimitExceeded { limit, site } => {
                write!(
                    f,
                    "scope slot count exceeded {limit} at {}:{}",
                    site.file, site.line
                )
            }
            Self::PayloadLimitExceeded { limit, site } => {
                write!(
                    f,
                    "scope payload bytes exceeded {limit} at {}:{}",
                    site.file, site.line
                )
            }
            Self::FormattingFailed { site } => {
                write!(
                    f,
                    "text_fmt Display implementation returned fmt::Error at {}:{}",
                    site.file, site.line
                )
            }
        }
    }
}

impl core::error::Error for EmitError {}

struct CapBoundedWriter<'a> {
    buf: &'a mut Vec<u8>,
    hit_cap: bool,
}

impl fmt::Write for CapBoundedWriter<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let remaining = MAX_SCOPE_PAYLOAD_BYTES.saturating_sub(self.buf.len());
        if s.len() > remaining {
            self.hit_cap = true;
            return Err(fmt::Error);
        }
        self.buf.extend_from_slice(s.as_bytes());
        Ok(())
    }
}

/// Reusable per-scope dynamic UTF-8 payload bank (fixes `A04`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopePayloadBank {
    bytes: Vec<u8>,
    ranges: Vec<(u32, u32)>,
    content_hash: u64,
}

impl Default for ScopePayloadBank {
    fn default() -> Self {
        Self::new()
    }
}

impl ScopePayloadBank {
    const HASH_SEED: u64 = 0x517c_c1b7_2722_0a95;

    /// Creates an empty dynamic text payload bank.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            bytes: Vec::new(),
            ranges: Vec::new(),
            content_hash: Self::HASH_SEED,
        }
    }

    /// Pre-allocates byte and entry capacity for zero-allocation steady-state re-emits.
    #[must_use]
    pub fn with_capacity(byte_cap: usize, entry_cap: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(byte_cap),
            ranges: Vec::with_capacity(entry_cap),
            content_hash: Self::HASH_SEED,
        }
    }

    /// Clears stored text while keeping backing heap capacity for zero-allocation warm re-emits.
    pub fn clear_keep_capacity(&mut self) {
        self.bytes.clear();
        self.ranges.clear();
        self.content_hash = Self::HASH_SEED;
    }

    /// Appends dynamic UTF-8 text and returns its scope-local payload index (stored in `Slot.payload`).
    pub fn push_str(&mut self, text: &str, site: SourceSite) -> Result<u32, EmitError> {
        let new_total =
            self.bytes
                .len()
                .checked_add(text.len())
                .ok_or(EmitError::PayloadLimitExceeded {
                    limit: MAX_SCOPE_PAYLOAD_BYTES,
                    site,
                })?;
        if new_total > MAX_SCOPE_PAYLOAD_BYTES {
            return Err(EmitError::PayloadLimitExceeded {
                limit: MAX_SCOPE_PAYLOAD_BYTES,
                site,
            });
        }
        let offset =
            u32::try_from(self.bytes.len()).map_err(|_| EmitError::PayloadLimitExceeded {
                limit: MAX_SCOPE_PAYLOAD_BYTES,
                site,
            })?;
        let len = u32::try_from(text.len()).map_err(|_| EmitError::PayloadLimitExceeded {
            limit: MAX_SCOPE_PAYLOAD_BYTES,
            site,
        })?;
        let idx =
            u32::try_from(self.ranges.len()).map_err(|_| EmitError::PayloadLimitExceeded {
                limit: MAX_SCOPE_PAYLOAD_BYTES,
                site,
            })?;
        self.bytes.extend_from_slice(text.as_bytes());
        self.ranges.push((offset, len));
        self.content_hash = Self::mix_hash_bytes(self.content_hash, text.as_bytes());
        Ok(idx)
    }

    /// Streams formatted arguments directly into the bank through `CapBoundedWriter`.
    ///
    /// Rationale (fixes `A04`): checks remaining capacity before each chunk so adversarial `Display` impls cannot allocate
    /// gigabytes before tripping the cap, and propagates `Display::fmt`'s own `fmt::Error` while rolling back partial bytes.
    pub fn push_fmt(
        &mut self,
        args: fmt::Arguments<'_>,
        site: SourceSite,
    ) -> Result<u32, EmitError> {
        let start_len = self.bytes.len();
        let idx =
            u32::try_from(self.ranges.len()).map_err(|_| EmitError::PayloadLimitExceeded {
                limit: MAX_SCOPE_PAYLOAD_BYTES,
                site,
            })?;
        let mut writer = CapBoundedWriter {
            buf: &mut self.bytes,
            hit_cap: false,
        };
        if writer.write_fmt(args).is_err() {
            let hit_cap = writer.hit_cap;
            self.bytes.truncate(start_len);
            return if hit_cap {
                Err(EmitError::PayloadLimitExceeded {
                    limit: MAX_SCOPE_PAYLOAD_BYTES,
                    site,
                })
            } else {
                Err(EmitError::FormattingFailed { site })
            };
        }
        let written_len = self.bytes.len() - start_len;
        let offset = u32::try_from(start_len).map_err(|_| EmitError::PayloadLimitExceeded {
            limit: MAX_SCOPE_PAYLOAD_BYTES,
            site,
        })?;
        let len = u32::try_from(written_len).map_err(|_| EmitError::PayloadLimitExceeded {
            limit: MAX_SCOPE_PAYLOAD_BYTES,
            site,
        })?;
        self.ranges.push((offset, len));
        self.content_hash = Self::mix_hash_bytes(self.content_hash, &self.bytes[start_len..]);
        Ok(idx)
    }

    fn mix_hash_bytes(seed: u64, raw: &[u8]) -> u64 {
        let mut h = seed ^ (raw.len() as u64);
        for chunk in raw.chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            h = mix64(h ^ u64::from_le_bytes(word));
        }
        mix64(h)
    }

    /// Safely retrieves a UTF-8 slice by `Slot.payload` index (100% safe Rust).
    #[must_use]
    pub fn get_str(&self, index: u32) -> Option<&str> {
        let &(offset, len) = self.ranges.get(index as usize)?;
        let start = offset as usize;
        let end = start.checked_add(len as usize)?;
        core::str::from_utf8(self.bytes.get(start..end)?).ok()
    }

    /// Returns the content fingerprint hash.
    #[inline]
    #[must_use]
    pub const fn content_hash(&self) -> u64 {
        self.content_hash
    }

    /// Returns the total string bytes currently stored.
    #[inline]
    #[must_use]
    pub fn byte_len(&self) -> usize {
        self.bytes.len()
    }

    /// Hash-accelerated exact byte equality check so no single-byte text change is ever skipped by `identical_skip`.
    #[must_use]
    pub fn content_eq(&self, other: &Self) -> bool {
        self.content_hash == other.content_hash
            && self.ranges == other.ranges
            && self.bytes == other.bytes
    }
}
