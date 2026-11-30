//! The vectors cached by their key (fit's `cache`): within a bound of bytes, the least used
//! dropped first. The transform is called on one thread, so it needs no lock.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// What an entry is reckoned to take beside its vector (fit's `entryOverhead`).
pub(crate) const ENTRY_OVERHEAD: u64 = 128;

/// A key: the SHA-256 of the model, the dimensions and the text.
pub(crate) type Key = [u8; 32];

/// The cache.
#[derive(Debug)]
pub(crate) struct Cache {
    most: u64,
    size: u64,
    tick: u64,
    items: HashMap<Key, (Arc<[f32]>, u64)>,
    /// The keys by their last use, the least used first.
    order: BTreeMap<u64, Key>,
}

fn cost(vec: &[f32]) -> u64 {
    u64::try_from(vec.len())
        .unwrap_or(u64::MAX)
        .saturating_mul(4)
        .saturating_add(ENTRY_OVERHEAD)
}

impl Cache {
    pub(crate) fn new(most: u64) -> Cache {
        Cache {
            most,
            size: 0,
            tick: 0,
            items: HashMap::new(),
            order: BTreeMap::new(),
        }
    }

    fn next_tick(&mut self) -> u64 {
        self.tick = self.tick.wrapping_add(1);
        self.tick
    }

    /// The vector of `k`, made the most recently used.
    pub(crate) fn get(&mut self, k: &Key) -> Option<Arc<[f32]>> {
        let t = self.next_tick();
        let (vec, used) = self.items.get_mut(k)?;
        self.order.remove(used);
        *used = t;
        self.order.insert(t, *k);
        Some(Arc::clone(vec))
    }

    /// Keeps `vec` as `k`'s, unless it is kept already or larger than the bound, dropping the
    /// least used past the bound.
    pub(crate) fn put(&mut self, k: Key, vec: Arc<[f32]>) {
        let n = cost(&vec);
        if self.items.contains_key(&k) || n > self.most {
            return;
        }
        let t = self.next_tick();
        self.items.insert(k, (vec, t));
        self.order.insert(t, k);
        self.size = self.size.saturating_add(n);
        while self.size > self.most {
            let Some((_, old)) = self.order.pop_first() else {
                break;
            };
            if let Some((v, _)) = self.items.remove(&old) {
                self.size = self.size.saturating_sub(cost(&v));
            }
        }
    }

    /// How many vectors are kept.
    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    /// fit's TestCache: the least used dropped past the bound.
    #[test]
    fn bound() {
        let mut c = Cache::new(2 * (ENTRY_OVERHEAD + 8));
        let k = |b: u8| {
            let mut x = [0u8; 32];
            x[0] = b;
            x
        };
        let v = |a: &[f32]| -> Arc<[f32]> { Arc::from(a) };
        c.put(k(1), v(&[1.0, 1.0]));
        c.put(k(2), v(&[2.0, 2.0]));
        assert!(c.get(&k(1)).is_some(), "1");
        c.put(k(3), v(&[3.0, 3.0]));
        assert!(c.get(&k(2)).is_none(), "2 kept");
        assert!(
            c.get(&k(1)).is_some() && c.len() == 2,
            "1 dropped {}",
            c.len()
        );
        c.put(k(1), v(&[9.0, 9.0]));
        c.put(k(4), v(&[0.0; 1000]));
        assert_eq!(c.get(&k(1)).unwrap()[0], 1.0);
        assert_eq!(c.len(), 2);
    }
}
