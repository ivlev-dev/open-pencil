//! Bounded layout cache owned by the text engine.

use std::collections::{BTreeSet, hash_map::Entry};
use std::hash::{BuildHasherDefault, Hash, Hasher};
use std::sync::Arc;

use rustc_hash::FxHasher;

use crate::layout::TextLayout;

use super::engine::{LayoutKey, LayoutLookup};

type FxHashMap<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<FxHasher>>;

/// Snapshot of layout cache counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheStats {
    /// Number of cache lookups that returned a stored layout.
    pub hits: u64,
    /// Number of cache lookups that had to shape a new layout.
    pub misses: u64,
    /// Number of layouts currently stored.
    pub entries: usize,
    /// Approximate total weight of the stored layouts in bytes.
    pub bytes: usize,
}

struct CacheEntry {
    key: LayoutKey,
    layout: Arc<TextLayout>,
    weight: usize,
    last_used: u64,
}

/// Bounded least-recently-used cache keyed by text, style, width, and font generation.
pub(crate) struct LayoutCache {
    entries: FxHashMap<u64, Vec<CacheEntry>>,
    order: BTreeSet<(u64, u64)>,
    max_entries: usize,
    max_bytes: usize,
    weight: usize,
    tick: u64,
    hits: u64,
    misses: u64,
}

impl LayoutCache {
    pub(crate) fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: FxHashMap::default(),
            order: BTreeSet::new(),
            max_entries,
            max_bytes,
            weight: 0,
            tick: 0,
            hits: 0,
            misses: 0,
        }
    }

    pub(crate) fn get(&mut self, lookup: &LayoutLookup<'_>) -> Option<Arc<TextLayout>> {
        let hash = hash_lookup(lookup);
        let tick = self.tick.saturating_add(1);
        if let Some(bucket) = self.entries.get_mut(&hash)
            && let Some(entry) = bucket.iter_mut().find(|entry| entry.key.matches(lookup))
        {
            let previous = entry.last_used;
            entry.last_used = tick;
            self.tick = tick;
            self.order.remove(&(previous, hash));
            self.order.insert((tick, hash));
            self.hits = self.hits.saturating_add(1);
            return Some(Arc::clone(&entry.layout));
        }
        self.misses = self.misses.saturating_add(1);
        None
    }

    pub(crate) fn insert(&mut self, key: LayoutKey, layout: Arc<TextLayout>, weight: usize) {
        if self.max_entries == 0 || self.max_bytes == 0 {
            return;
        }
        let tick = self.tick.saturating_add(1);
        self.tick = tick;
        let weight = weight.min(self.max_bytes);
        let hash = hash_key(&key);
        let bucket = match self.entries.entry(hash) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(Vec::new()),
        };
        if let Some(position) = bucket.iter().position(|entry| entry.key.matches_key(&key)) {
            let removed = bucket.swap_remove(position);
            self.order.remove(&(removed.last_used, hash));
            self.weight = self.weight.saturating_sub(removed.weight);
        }
        bucket.push(CacheEntry {
            key,
            layout,
            weight,
            last_used: tick,
        });
        self.order.insert((tick, hash));
        self.weight = self.weight.saturating_add(weight);
        self.trim();
    }

    pub(crate) fn set_limits(&mut self, max_entries: usize, max_bytes: usize) {
        self.max_entries = max_entries;
        self.max_bytes = max_bytes;
        self.trim();
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.weight = 0;
    }

    pub(crate) fn stats(&self) -> CacheStats {
        CacheStats {
            hits: self.hits,
            misses: self.misses,
            entries: self.order.len(),
            bytes: self.weight,
        }
    }

    fn trim(&mut self) {
        while self.order.len() > self.max_entries
            || (self.weight > self.max_bytes && !self.order.is_empty())
        {
            let Some((last_used, hash)) = self.order.pop_first() else {
                break;
            };
            let mut removed = None;
            if let Some(bucket) = self.entries.get_mut(&hash) {
                if let Some(position) = bucket.iter().position(|entry| entry.last_used == last_used)
                {
                    removed = Some(bucket.swap_remove(position));
                }
                if bucket.is_empty() {
                    self.entries.remove(&hash);
                }
            }
            if let Some(entry) = removed {
                self.weight = self.weight.saturating_sub(entry.weight);
            }
        }
    }
}

fn hash_lookup(lookup: &LayoutLookup<'_>) -> u64 {
    let mut hasher = FxHasher::default();
    lookup.hash(&mut hasher);
    hasher.finish()
}

fn hash_key(key: &LayoutKey) -> u64 {
    let mut hasher = FxHasher::default();
    key.hash(&mut hasher);
    hasher.finish()
}
