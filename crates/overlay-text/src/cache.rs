//! A small thread-safe least-recently-used map, behind every cache in the engine.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Mutex;

pub struct Lru<K, V> {
    inner: Mutex<Inner<K, V>>,
}

struct Inner<K, V> {
    map: HashMap<K, (V, u64)>,
    tick: u64,
    cap: usize,
}

impl<K: Hash + Eq, V: Clone> Lru<K, V> {
    pub fn new(cap: usize) -> Self {
        Lru { inner: Mutex::new(Inner { map: HashMap::new(), tick: 0, cap: cap.max(1) }) }
    }

    /// Locks with poisoning ignored: a panicked holder can't leave an entry half-written.
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner<K, V>> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn get(&self, k: &K) -> Option<V> {
        let mut c = self.lock();
        c.tick += 1;
        let tick = c.tick;
        c.map.get_mut(k).map(|e| {
            e.1 = tick;
            e.0.clone()
        })
    }

    pub fn insert(&self, k: K, v: V) {
        let mut c = self.lock();
        c.tick += 1;
        if c.map.len() >= c.cap && !c.map.contains_key(&k) {
            // Evict the oldest eighth at once, so a full cache doesn't scan on every insert.
            let mut ticks: Vec<u64> = c.map.values().map(|e| e.1).collect();
            let n = (c.cap / 8).max(1).min(ticks.len());
            let (_, cut, _) = ticks.select_nth_unstable(n - 1);
            let cut = *cut;
            c.map.retain(|_, e| e.1 > cut);
        }
        let tick = c.tick;
        c.map.insert(k, (v, tick));
    }

    /// The cached value for `k`, made by `make` (outside the lock) and kept when missing.
    pub fn get_or_insert_with(&self, k: K, make: impl FnOnce() -> V) -> V
    where
        K: Clone,
    {
        if let Some(hit) = self.get(&k) {
            return hit;
        }
        let v = make();
        self.insert(k, v.clone());
        v
    }

    pub fn clear(&self) {
        self.lock().map.clear();
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.lock().map.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_least_recent() {
        let c = Lru::new(8);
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
