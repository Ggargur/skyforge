//! Least-recently-used accounting of GPU-resident resources under a byte
//! budget.
//!
//! In turns, and in every frame over the budget, the scene
//! [`touch`](Lru::touch)es what it draws; then [`evict`](Lru::evict) names
//! the least recently used resources to free until the total fits the
//! budget. Anything touched in the current frame is never evicted, so the
//! budget can be exceeded by a frame's working set.

use std::collections::HashMap;
use std::hash::Hash;

#[derive(Debug, Clone, Copy)]
struct Entry {
    bytes: u64,
    last_used: u64,
}

/// Byte-budgeted LRU set.
#[derive(Debug, Clone)]
pub struct Lru<K> {
    entries: HashMap<K, Entry>,
    total: u64,
}

impl<K> Default for Lru<K> {
    fn default() -> Self {
        Lru {
            entries: HashMap::new(),
            total: 0,
        }
    }
}

impl<K: Hash + Eq + Clone> Lru<K> {
    /// Records a resident resource (replacing any previous size).
    pub fn insert(&mut self, key: K, bytes: u64, frame: u64) {
        if let Some(old) = self.entries.insert(
            key,
            Entry {
                bytes,
                last_used: frame,
            },
        ) {
            self.total -= old.bytes;
        }
        self.total += bytes;
    }

    /// Marks `key` as used in `frame`.
    pub fn touch(&mut self, key: &K, frame: u64) {
        if let Some(e) = self.entries.get_mut(key) {
            e.last_used = e.last_used.max(frame);
        }
    }

    pub fn remove(&mut self, key: &K) {
        if let Some(e) = self.entries.remove(key) {
            self.total -= e.bytes;
        }
    }

    pub fn contains(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    /// Bytes currently accounted.
    pub fn total(&self) -> u64 {
        self.total
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Removes and returns least-recently-used keys (oldest first, never
    /// one used in `frame`) until the total is within `budget`.
    pub fn evict(&mut self, budget: u64, frame: u64) -> Vec<K> {
        if self.total <= budget {
            return Vec::new();
        }
        let mut candidates: Vec<(u64, K)> = self
            .entries
            .iter()
            .filter(|(_, e)| e.last_used < frame)
            .map(|(k, e)| (e.last_used, k.clone()))
            .collect();
        candidates.sort_by_key(|(t, _)| *t);
        let mut out = Vec::new();
        for (_, k) in candidates {
            if self.total <= budget {
                break;
            }
            self.remove(&k);
            out.push(k);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_evicted_within_budget() {
        let mut l = Lru::default();
        l.insert("a", 10, 0);
        l.insert("b", 10, 0);
        assert!(l.evict(20, 5).is_empty());
        assert_eq!(l.total(), 20);
    }

    #[test]
    fn least_recently_used_goes_first() {
        let mut l = Lru::default();
        l.insert("a", 10, 0);
        l.insert("b", 10, 0);
        l.insert("c", 10, 0);
        l.touch(&"a", 3);
        l.touch(&"c", 2);
        // b (0) then c (2) are older than a (3).
        assert_eq!(l.evict(10, 4), ["b", "c"]);
        assert_eq!(l.total(), 10);
        assert!(l.contains(&"a"));
    }

    #[test]
    fn current_frame_is_never_evicted() {
        let mut l = Lru::default();
        l.insert("a", 100, 0);
        l.insert("b", 100, 0);
        l.touch(&"a", 7);
        l.touch(&"b", 7);
        assert!(l.evict(0, 7).is_empty());
        assert_eq!(l.evict(0, 8).len(), 2);
        assert!(l.is_empty() && l.total() == 0);
    }

    #[test]
    fn reinsert_and_remove_keep_total_exact() {
        let mut l = Lru::default();
        l.insert("a", 10, 0);
        l.insert("a", 25, 1);
        assert_eq!((l.total(), l.len()), (25, 1));
        l.remove(&"a");
        l.remove(&"missing");
        assert_eq!(l.total(), 0);
    }

    #[test]
    fn touch_never_moves_backwards() {
        let mut l = Lru::default();
        l.insert("a", 10, 5);
        l.insert("b", 10, 4);
        l.touch(&"a", 1);
        assert_eq!(l.evict(10, 6), ["b"]);
    }
}
