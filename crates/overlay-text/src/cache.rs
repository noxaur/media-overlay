//! A small least-recently-used map for the global caches.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Mutex, MutexGuard, OnceLock};

/// A process-wide [`Lru`] for a `static`, locked with poisoning ignored (a panicked holder
/// can't leave a cache entry half-written).
pub struct Shared<K, V> {
    cache: OnceLock<Mutex<Lru<K, V>>>,
    cap: usize,
}

impl<K: Hash + Eq + Clone, V: Clone> Shared<K, V> {
    pub const fn new(cap: usize) -> Self {
        Shared { cache: OnceLock::new(), cap }
    }

    pub fn lock(&self) -> MutexGuard<'_, Lru<K, V>> {
        self.cache.get_or_init(|| Mutex::new(Lru::new(self.cap))).lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub struct Lru<K, V> {
    map: HashMap<K, (V, u64)>,
    tick: u64,
    cap: usize,
}

impl<K: Hash + Eq + Clone, V: Clone> Lru<K, V> {
    pub fn new(cap: usize) -> Self {
        Lru { map: HashMap::new(), tick: 0, cap: cap.max(1) }
    }

    pub fn get(&mut self, k: &K) -> Option<V> {
        self.tick += 1;
        let tick = self.tick;
        self.map.get_mut(k).map(|e| {
            e.1 = tick;
            e.0.clone()
        })
    }

    pub fn insert(&mut self, k: K, v: V) {
        self.tick += 1;
        if self.map.len() >= self.cap && !self.map.contains_key(&k) {
            // Evict the oldest eighth at once, so a full cache doesn't scan on every insert.
            let mut ticks: Vec<u64> = self.map.values().map(|e| e.1).collect();
            let n = (self.cap / 8).max(1).min(ticks.len());
            let (_, cut, _) = ticks.select_nth_unstable(n - 1);
            let cut = *cut;
            self.map.retain(|_, e| e.1 > cut);
        }
        self.map.insert(k, (v, self.tick));
    }

    pub fn clear(&mut self) {
        self.map.clear();
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.map.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_least_recent() {
        let mut c = Lru::new(8);
        for i in 0..8 {
            c.insert(i, i);
        }
        assert_eq!(c.get(&0), Some(0));
        c.insert(100, 100);
        assert_eq!(c.get(&0), Some(0), "recently used survives");
        assert_eq!(c.get(&1), None, "oldest is gone");
        assert!(c.len() <= 8);
    }
}
