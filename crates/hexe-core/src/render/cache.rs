//! The render cache: least-recently-used, bounded by bytes (design §4.9).
//!
//! Keys are `(response digest, quick-switch choice, params)`: the digest is
//! SHA-256 over the raw response, so two rows with identical bytes share an
//! entry and an attacker cannot make two different bodies collide. The
//! `auto` choice is stored as `None`; what it resolved to depends on the
//! settings, which is why [`RenderCache::clear`] runs on every settings
//! change. An entry larger than the whole budget is never stored.

use std::sync::Arc;

use lru::LruCache;

/// What a cached render is keyed by.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CacheKey {
    /// SHA-256 of the raw response.
    pub digest: [u8; 32],
    /// The quick-switch renderer id (`None`: the configured choice).
    pub choice: Option<String>,
    /// Renderer parameters that change the output (viewport width, R5);
    /// 0 for none.
    pub params: u64,
    /// The document URL the render resolved relative URLs against (the
    /// same bytes at another URL load other images).
    pub url: Option<String>,
}

/// A byte-bounded LRU of shared values.
#[derive(Debug)]
pub struct RenderCache<V> {
    map: LruCache<CacheKey, (Arc<V>, usize)>,
    bytes: usize,
    budget: usize,
}

impl<V> RenderCache<V> {
    /// An empty cache holding at most `budget` bytes.
    pub fn new(budget: usize) -> Self {
        Self {
            map: LruCache::unbounded(),
            bytes: 0,
            budget,
        }
    }

    /// The value for `key`, marked most recently used.
    pub fn get(&mut self, key: &CacheKey) -> Option<Arc<V>> {
        self.map.get(key).map(|(v, _)| Arc::clone(v))
    }

    /// Stores `value` costing `cost` bytes, evicting the least recently
    /// used entries until it fits. Returns false (and stores nothing) if it
    /// alone is over the budget.
    pub fn insert(&mut self, key: CacheKey, value: Arc<V>, cost: usize) -> bool {
        if cost > self.budget {
            return false;
        }
        if let Some((_, old)) = self.map.pop(&key) {
            self.bytes -= old;
        }
        while self.bytes + cost > self.budget {
            match self.map.pop_lru() {
                Some((_, (_, c))) => self.bytes -= c,
                None => break,
            }
        }
        self.map.put(key, (value, cost));
        self.bytes += cost;
        true
    }

    /// Drops everything.
    pub fn clear(&mut self) {
        self.map.clear();
        self.bytes = 0;
    }

    /// Changes the budget (evicting down to it) and drops everything.
    pub fn reset(&mut self, budget: usize) {
        self.clear();
        self.budget = budget;
    }

    /// Bytes held.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Entries held.
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// True if nothing is cached.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn key(n: u8) -> CacheKey {
        CacheKey {
            digest: [n; 32],
            choice: None,
            params: 0,
            url: None,
        }
    }

    #[test]
    fn evicts_least_recently_used_by_bytes() {
        let mut c = RenderCache::new(100);
        assert!(c.insert(key(1), Arc::new(1), 40));
        assert!(c.insert(key(2), Arc::new(2), 40));
        // Touch 1: 2 is now the least recently used.
        assert_eq!(c.get(&key(1)).as_deref(), Some(&1));
        assert!(c.insert(key(3), Arc::new(3), 40));
        assert!(c.get(&key(2)).is_none());
        assert!(c.get(&key(1)).is_some() && c.get(&key(3)).is_some());
        assert_eq!(c.bytes(), 80);
        // Too big alone: refused, nothing evicted.
        assert!(!c.insert(key(4), Arc::new(4), 101));
        assert_eq!(c.len(), 2);
        // Replacing a key frees its old cost first.
        assert!(c.insert(key(1), Arc::new(9), 60));
        assert_eq!(c.bytes(), 100);
        assert_eq!(c.get(&key(1)).as_deref(), Some(&9));
        c.reset(10);
        assert!(c.is_empty());
        assert_eq!(c.bytes(), 0);
        assert!(!c.insert(key(1), Arc::new(1), 11));
    }

    #[test]
    fn choice_and_params_are_part_of_the_key() {
        let mut c = RenderCache::new(100);
        let mut k = key(1);
        c.insert(k.clone(), Arc::new("auto"), 1);
        k.choice = Some("body".into());
        assert!(c.get(&k).is_none());
        c.insert(k.clone(), Arc::new("body"), 1);
        k.params = 7;
        assert!(c.get(&k).is_none());
        assert_eq!(c.len(), 2);
    }

    proptest! {
        /// The byte bound holds after any sequence of inserts and reads.
        #[test]
        fn never_exceeds_the_budget(
            budget in 0usize..2000,
            ops in prop::collection::vec((0u8..20, 0usize..600, any::<bool>()), 0..200),
        ) {
            let mut c = RenderCache::new(budget);
            for (k, cost, read) in ops {
                if read {
                    let _ = c.get(&key(k));
                } else {
                    let stored = c.insert(key(k), Arc::new(()), cost);
                    prop_assert_eq!(stored, cost <= budget);
                }
                prop_assert!(c.bytes() <= budget);
                let sum: usize = c.map.iter().map(|(_, (_, cost))| *cost).sum();
                prop_assert_eq!(sum, c.bytes());
            }
        }
    }
}
