//! What was worked out last, kept for the next time: a map that lets go of
//! what was not asked for longest when it is full.

use std::collections::HashMap;
use std::hash::Hash;

#[derive(Debug)]
struct Entry<V> {
    value: V,
    weight: usize,
    used: u64,
}

/// At most `most` entries that weigh `most_weight` together.
#[derive(Debug)]
pub(crate) struct Recent<K, V> {
    all: HashMap<K, Entry<V>>,
    weight: usize,
    clock: u64,
    most: usize,
    most_weight: usize,
}

impl<K: Copy + Eq + Hash, V> Recent<K, V> {
    pub(crate) fn new(most: usize, most_weight: usize) -> Self {
        Self {
            all: HashMap::new(),
            weight: 0,
            clock: 0,
            most,
            most_weight,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.all.len()
    }

    pub(crate) fn get(&mut self, key: &K) -> Option<&V> {
        self.clock += 1;
        let entry = self.all.get_mut(key)?;
        entry.used = self.clock;
        Some(&entry.value)
    }

    /// Keeps `value`, unless it alone is too heavy: then only what was there for
    /// `key` goes. When there is no room, first what is not `alive` goes, for
    /// nobody can ask for it again, then the older half.
    pub(crate) fn put(&mut self, key: K, value: V, weight: usize, alive: impl Fn(&V) -> bool) {
        if weight > self.most_weight {
            self.weight -= self.all.remove(&key).map_or(0, |e| e.weight);
            return;
        }
        if self.is_full(weight) {
            self.keep(&alive);
        }
        while self.is_full(weight) && self.len() > 0 {
            let mut used: Vec<u64> = self.all.values().map(|e| e.used).collect();
            let half = used.len() / 2;
            let (_, half, _) = used.select_nth_unstable(half);
            let half = *half;
            self.retain(|e| e.used > half);
        }
        self.clock += 1;
        let used = self.clock;
        let entry = Entry {
            value,
            weight,
            used,
        };
        let was = self.all.insert(key, entry);
        self.weight = self.weight + weight - was.map_or(0, |e| e.weight);
    }

    /// Lets go of what is not `alive`.
    pub(crate) fn keep(&mut self, alive: impl Fn(&V) -> bool) {
        self.retain(|e| alive(&e.value));
    }

    fn is_full(&self, more: usize) -> bool {
        self.all.len() >= self.most || self.weight + more > self.most_weight
    }

    fn retain(&mut self, keep: impl Fn(&Entry<V>) -> bool) {
        self.all.retain(|_, e| keep(e));
        self.weight = self.all.values().map(|e| e.weight).sum();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_older_half_goes_when_it_is_full() {
        let mut kept = Recent::new(8, 100);
        let put = |kept: &mut Recent<u32, u32>, n: u32, weight| kept.put(n, n, weight, |_| true);
        for n in 0..8 {
            put(&mut kept, n, 1);
        }
        assert_eq!(kept.len(), 8);
        // Asked for, so it is one of the newer ones.
        assert_eq!(kept.get(&0), Some(&0));
        put(&mut kept, 8, 1);
        let left: Vec<u32> = (0..9).filter(|n| kept.get(n).is_some()).collect();
        assert_eq!(left, [0, 6, 7, 8]);
        // The same key again weighs once.
        put(&mut kept, 8, 40);
        put(&mut kept, 8, 40);
        assert_eq!((kept.len(), kept.weight), (4, 43));
        // Too heavy for all of the room: it is not kept, and the others stay.
        put(&mut kept, 9, 101);
        assert_eq!((kept.len(), kept.weight), (4, 43));
        // Nor is what was there by its name.
        put(&mut kept, 8, 101);
        assert_eq!((kept.len(), kept.weight), (3, 3));
        // Too heavy for anything beside it.
        put(&mut kept, 9, 100);
        assert_eq!((kept.len(), kept.weight), (1, 100));
    }

    #[test]
    fn what_nobody_can_ask_for_goes_first() {
        let mut kept = Recent::new(4, 100);
        for n in 0..4 {
            kept.put(n, n, 1, |_| true);
        }
        kept.put(4, 4, 1, |n| n % 2 == 1);
        let left: Vec<i32> = (0..5).filter(|n| kept.get(n).is_some()).collect();
        assert_eq!(left, [1, 3, 4]);
    }
}
