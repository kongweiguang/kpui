// @author kongweiguang

//! Reusable open-addressing sibling key dedup table: flat linear scan for `<= 32` children, switching to `O(N)` hashing above `32`.

use kpui_types::{NodeKey, SourceSite, mix64};

/// Flat linear-scan threshold for small containers (`<= 32` siblings avoid hash-table activation overhead).
pub(crate) const LINEAR_SIBLING_SCAN_LIMIT: usize = 32;

const EMPTY_BUCKET: u32 = u32::MAX;
const ROW_NS_SALT: u64 = 0x9e37_79b9_7f4a_7c15;

#[derive(Clone, Copy, Debug)]
pub(crate) struct SiblingEntry {
    pub(crate) key: NodeKey,
    pub(crate) is_row_keyed: bool,
    pub(crate) site: SourceSite,
}

impl SiblingEntry {
    #[inline]
    pub(crate) const fn same_namespaced_key(self, key: NodeKey, is_row_keyed: bool) -> bool {
        self.is_row_keyed == is_row_keyed && self.key.0 == key.0
    }

    #[inline]
    fn hash64(key: NodeKey, is_row_keyed: bool) -> u64 {
        mix64(key.0 ^ if is_row_keyed { ROW_NS_SALT } else { 0 })
    }
}

/// Reusable open-addressing probe table storing local offsets (`0..count`) into a shared flat `SiblingEntry` slice.
#[derive(Clone, Debug, Default)]
pub(crate) struct SiblingHashTable {
    buckets: Vec<u32>,
    count: usize,
}

impl SiblingHashTable {
    /// Clears buckets while retaining `Vec<u32>` heap capacity for zero-alloc reuse across containers and warm frames.
    pub(crate) fn clear_keep_capacity(&mut self) {
        if !self.buckets.is_empty() {
            self.buckets.fill(EMPTY_BUCKET);
        }
        self.count = 0;
    }

    /// Indexes the first `32` unique siblings into open-addressing buckets once a container passes `LINEAR_SIBLING_SCAN_LIMIT`.
    pub(crate) fn populate_initial(&mut self, existing: &[SiblingEntry]) {
        let needed = (existing.len().saturating_add(1) * 2)
            .next_power_of_two()
            .max(128);
        if self.buckets.len() < needed {
            self.buckets.resize(needed, EMPTY_BUCKET);
        }
        self.buckets.fill(EMPTY_BUCKET);
        self.count = 0;
        let mask = self.buckets.len() - 1;
        for (local_idx, entry) in existing.iter().enumerate() {
            let mut slot = (SiblingEntry::hash64(entry.key, entry.is_row_keyed) as usize) & mask;
            while self.buckets[slot] != EMPTY_BUCKET {
                slot = (slot + 1) & mask;
            }
            self.buckets[slot] = local_idx as u32;
            self.count += 1;
        }
    }

    /// Checks and inserts the `existing.len()`-th sibling in amortized `O(1)`; returns the first `SourceSite` on a namespaced duplicate.
    pub(crate) fn check_or_insert(
        &mut self,
        existing: &[SiblingEntry],
        key: NodeKey,
        is_row_keyed: bool,
    ) -> Option<SourceSite> {
        if (self.count + 1) * 2 > self.buckets.len() {
            self.rehash_double(existing);
        }
        let mask = self.buckets.len() - 1;
        let mut slot = (SiblingEntry::hash64(key, is_row_keyed) as usize) & mask;
        loop {
            let occupant = self.buckets[slot];
            if occupant == EMPTY_BUCKET {
                self.buckets[slot] = existing.len() as u32;
                self.count += 1;
                return None;
            }
            let prev = existing[occupant as usize];
            if prev.same_namespaced_key(key, is_row_keyed) {
                return Some(prev.site);
            }
            slot = (slot + 1) & mask;
        }
    }

    fn rehash_double(&mut self, existing: &[SiblingEntry]) {
        let next_cap = (self.buckets.len() * 2).max(128);
        self.buckets.resize(next_cap, EMPTY_BUCKET);
        self.buckets.fill(EMPTY_BUCKET);
        let mask = next_cap - 1;
        for (local_idx, entry) in existing.iter().enumerate() {
            let mut slot = (SiblingEntry::hash64(entry.key, entry.is_row_keyed) as usize) & mask;
            while self.buckets[slot] != EMPTY_BUCKET {
                slot = (slot + 1) & mask;
            }
            self.buckets[slot] = local_idx as u32;
        }
    }
}

/// Performs adaptive dedup and appends to a container's or root's sibling slice (`<= 32` linear scan, `> 32` `O(1)` open addressing).
pub(crate) fn check_and_push_sibling(
    entries: &mut Vec<SiblingEntry>,
    start: usize,
    active_hash: &mut Option<SiblingHashTable>,
    hash_pool: &mut Vec<SiblingHashTable>,
    entry: SiblingEntry,
) -> Option<SourceSite> {
    let active_slice = &entries[start..];
    if active_slice.len() < LINEAR_SIBLING_SCAN_LIMIT {
        if let Some(prev) = active_slice
            .iter()
            .find(|e| e.same_namespaced_key(entry.key, entry.is_row_keyed))
        {
            return Some(prev.site);
        }
        entries.push(entry);
        return None;
    }

    let table = active_hash.get_or_insert_with(|| {
        let mut recycled = hash_pool.pop().unwrap_or_default();
        recycled.populate_initial(active_slice);
        recycled
    });
    if let Some(first_site) = table.check_or_insert(active_slice, entry.key, entry.is_row_keyed) {
        return Some(first_site);
    }
    entries.push(entry);
    None
}
