//! Bounded layout cache owned by the text engine.

use std::collections::HashMap;
use std::sync::Arc;

use crate::layout::TextLayout;

use super::engine::LayoutKey;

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
    layout: Arc<TextLayout>,
    weight: usize,
    last_used: u64,
}

/// Bounded least-recently-used cache keyed by text, style, width, and font generation.
pub(crate) struct LayoutCache {
    entries: HashMap<LayoutKey, CacheEntry>,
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
            entries: HashMap::new(),
            max_entries,
            max_bytes,
            weight: 0,
            tick: 0,
            hits: 0,
            misses: 0,
        }
    }

    pub(crate) fn get(&mut self, key: &LayoutKey) -> Option<Arc<TextLayout>> {
        if let Some(entry) = self.entries.get_mut(key) {
            self.tick = self.tick.saturating_add(1);
            entry.last_used = self.tick;
            self.hits = self.hits.saturating_add(1);
            Some(Arc::clone(&entry.layout))
        } else {
            self.misses = self.misses.saturating_add(1);
            None
        }
    }

    pub(crate) fn insert(&mut self, key: LayoutKey, layout: Arc<TextLayout>, weight: usize) {
        if self.max_entries == 0 || self.max_bytes == 0 {
            return;
        }
        self.tick = self.tick.saturating_add(1);
        let weight = weight.min(self.max_bytes);
        if let Some(previous) = self.entries.insert(
            key,
            CacheEntry {
                layout,
                weight,
                last_used: self.tick,
            },
        ) {
            self.weight = self.weight.saturating_sub(previous.weight);
        }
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
        self.weight = 0;
    }

    pub(crate) fn stats(&self) -> CacheStats {
        CacheStats {
            hits: self.hits,
            misses: self.misses,
            entries: self.entries.len(),
            bytes: self.weight,
        }
    }

    fn trim(&mut self) {
        while self.entries.len() > self.max_entries
            || (self.weight > self.max_bytes && !self.entries.is_empty())
        {
            let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some(removed) = self.entries.remove(&oldest_key) {
                self.weight = self.weight.saturating_sub(removed.weight);
            }
        }
    }
}
