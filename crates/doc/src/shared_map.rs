//! A map whose copies share their entries: what a model state keeps for each feature (#27041).
//!
//! Each state of a timeline holds the records of every feature before it and adds one or two of
//! its own, nearly always last. Held as a `BTreeMap`, every state copied every record, so the time
//! and the memory of a design grew with the square of its features. Here the entries lie in small
//! blocks that a copy shares, and a write copies the one block it is in.
//!
//! Speed #27041 (S2): without it every state holds every record before it. Pinned by
//! `memory_27041_a_session_holds_each_body_and_each_feature_once`.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::shared_list::Together;

/// The most entries in a block, so the most a write to a shared one copies.
const BLOCK: usize = 32;

/// A map in the order of its keys that shares its entries with its copies. See the module
/// documentation.
#[derive(Clone, Debug)]
pub struct SharedMap<K, V>(Vec<Arc<Vec<(K, V)>>>);

// Not derived: a derived `Default` would ask the same of `K` and `V`.
impl<K, V> Default for SharedMap<K, V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K, V> SharedMap<K, V> {
    /// An empty map.
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    pub fn len(&self) -> usize {
        self.0.iter().map(|b| b.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        entries(&self.0)
    }

    pub fn keys(&self) -> impl Iterator<Item = &K> {
        self.iter().map(|(key, _)| key)
    }

    /// The blocks of each map after those both begin with, whose entries are the same.
    fn past_shared<'a>(&'a self, other: &'a Self) -> [&'a [Arc<Vec<(K, V)>>]; 2] {
        let shared = self.0.iter().zip(&other.0).take_while(|(a, b)| Arc::ptr_eq(a, b)).count();
        [self, other].map(|m| m.0.get(shared..).unwrap_or_default())
    }

    /// The entries of the blocks not in `seen`, by address, which then holds them too: what maps
    /// that share blocks hold together.
    #[cfg(test)]
    pub(crate) fn entries_beside(&self, seen: &mut std::collections::BTreeSet<usize>) -> usize {
        self.0.iter().filter(|b| seen.insert(Arc::as_ptr(b) as usize)).map(|b| b.len()).sum()
    }

    /// The heap a map takes beside the map it was copied from: its pointers, and the last block,
    /// the only one that entries added at the end copy.
    pub fn own_bytes(&self) -> usize {
        let block = self.0.last().map_or(0, |b| b.capacity().saturating_mul(std::mem::size_of::<(K, V)>()));
        self.0.capacity().saturating_mul(std::mem::size_of::<Arc<Vec<(K, V)>>>()).saturating_add(block)
    }
}

fn entries<K, V>(blocks: &[Arc<Vec<(K, V)>>]) -> impl Iterator<Item = (&K, &V)> {
    blocks.iter().flat_map(|b| b.iter()).map(|(key, value)| (key, value))
}

impl<K: Ord, V> SharedMap<K, V> {
    /// The block `key` is in or belongs to, and its place there, or the place it would take.
    fn find(&self, key: &K) -> (usize, Result<usize, usize>) {
        let block = self.0.partition_point(|b| b.first().is_some_and(|(first, _)| first <= key)).saturating_sub(1);
        (block, self.0.get(block).map_or(Err(0), |b| b.binary_search_by(|(k, _)| k.cmp(key))))
    }

    pub fn get(&self, key: &K) -> Option<&V> {
        let (block, at) = self.find(key);
        self.0.get(block)?.get(at.ok()?).map(|(_, value)| value)
    }

    pub fn contains_key(&self, key: &K) -> bool {
        self.get(key).is_some()
    }

    /// Whether both hold the same entries, whatever they hold for `key`.
    pub fn same_but(&self, other: &Self, key: &K) -> bool
    where
        V: PartialEq,
    {
        let [a, b] = self.past_shared(other).map(|m| entries(m).filter(move |(k, _)| *k != key));
        a.eq(b)
    }
}

impl<K: Ord + Clone, V: Clone> SharedMap<K, V> {
    /// Set the value of `key`, and return the one it had.
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        let (block, at) = self.find(&key);
        let Some(entries) = self.0.get_mut(block) else {
            self.0.push(Arc::new(vec![(key, value)]));
            return None;
        };
        match at {
            Ok(i) => return Arc::make_mut(entries).get_mut(i).map(|(_, old)| std::mem::replace(old, value)),
            Err(i) if entries.len() < BLOCK => Arc::make_mut(entries).insert(i, (key, value)),
            // A full block stays as it is, shared, when the entry comes after it.
            Err(i) if i == entries.len() => self.0.insert(block + 1, Arc::new(vec![(key, value)])),
            Err(i) => {
                let entries = Arc::make_mut(entries);
                entries.insert(i, (key, value));
                let rest = entries.split_off(BLOCK / 2);
                self.0.insert(block + 1, Arc::new(rest));
            }
        }
        None
    }

    pub fn remove(&mut self, key: &K) -> Option<V> {
        let (block, at) = self.find(key);
        let (at, entries) = (at.ok()?, self.0.get_mut(block)?);
        if entries.len() == 1 {
            return Arc::unwrap_or_clone(self.0.remove(block)).pop().map(|(_, value)| value);
        }
        Some(Arc::make_mut(entries).remove(at).1)
    }

    /// Change the values `which` holds for with `set`, in this map as in the maps changed before it
    /// ([`Together`]). Only the blocks they are in are copied, and maps go on sharing them.
    pub(crate) fn change_together(&mut self, before: &mut Together<Vec<(K, V)>>, which: impl Fn(&V) -> bool, set: impl Fn(&mut V)) {
        let any = |block: &Vec<(K, V)>| block.iter().any(|(_, value)| which(value));
        before.change(&mut self.0, any, |block| block.iter_mut().map(|(_, value)| value).filter(|value| which(value)).for_each(&set));
    }
}

impl<K: PartialEq, V: PartialEq> PartialEq for SharedMap<K, V> {
    fn eq(&self, other: &Self) -> bool {
        let [a, b] = self.past_shared(other);
        entries(a).eq(entries(b))
    }
}

impl<K: Ord + Clone, V: Clone> FromIterator<(K, V)> for SharedMap<K, V> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        let mut map = Self::new();
        for (key, value) in iter {
            map.insert(key, value);
        }
        map
    }
}

/// Written and read as a `BTreeMap` of the same entries.
impl<K: Serialize, V: Serialize> Serialize for SharedMap<K, V> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.iter())
    }
}

impl<'de, K: Ord + Clone + Deserialize<'de>, V: Clone + Deserialize<'de>> Deserialize<'de> for SharedMap<K, V> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(BTreeMap::deserialize(deserializer)?.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks_hold(map: &SharedMap<u64, String>) {
        assert!(map.0.iter().all(|b| (1..=BLOCK).contains(&b.len())), "a block is empty or too long");
        assert!(map.keys().is_sorted_by(|a, b| a < b), "the keys are out of order");
    }

    /// Any mix of writes gives what a `BTreeMap` gives, and leaves every earlier copy as it was.
    #[test]
    fn a_shared_map_reads_as_a_btree_map_after_any_writes() {
        let (mut map, mut plain) = (SharedMap::new(), BTreeMap::new());
        let mut kept = Vec::new();
        let mut state = 27_041_u64;
        for step in 0..4_000_u64 {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let (key, what) = ((state >> 33) % 300, (state >> 20) % 5);
            if what < 3 {
                assert_eq!(map.insert(key, step.to_string()), plain.insert(key, step.to_string()));
            } else if what == 3 {
                assert_eq!(map.remove(&key), plain.remove(&key));
            } else {
                let ends = |v: &String| v.ends_with('7');
                map.change_together(&mut Together::default(), ends, |v| v.push('0'));
                plain.values_mut().filter(|v| ends(v)).for_each(|v| v.push('0'));
            }
            blocks_hold(&map);
            assert!(map.iter().eq(plain.iter()), "step {step}");
            assert_eq!((map.len(), map.is_empty(), map.get(&key)), (plain.len(), plain.is_empty(), plain.get(&key)));
            if step % 100 == 0 {
                kept.push((map.clone(), plain.clone()));
            }
        }
        for (map, plain) in &kept {
            assert!(map.iter().eq(plain.iter()), "a later write changed a copy");
        }
    }

    /// Entries added at the end, each to a copy of the map before, are held once and not once for
    /// each later copy: 1,000 maps of up to 1,000 entries hold 16,384 or so, not 500,500.
    #[test]
    fn speed_27041_s2_copies_share_the_entries_before_theirs() {
        for n in [250_u64, 500, 1_000] {
            let mut maps = vec![SharedMap::new()];
            for key in 0..n {
                let mut next = maps.last().cloned().unwrap_or_default();
                next.insert(key, "body".to_string());
                maps.push(next);
            }
            let mut blocks = std::collections::BTreeSet::new();
            let held: usize = maps.iter().map(|m| m.entries_beside(&mut blocks)).sum();
            assert!(held <= n as usize * (BLOCK / 2 + 1), "Speed #27041 (S2): {n} maps hold {held} entries, a copy no longer shares its blocks");
        }
    }

    /// Two maps are compared past the blocks they share, and `same_but` leaves out the one key.
    #[test]
    fn maps_compare_by_what_they_hold() {
        let map: SharedMap<u64, String> = (0..100).map(|k| (k * 2, k.to_string())).collect();
        let mut other = map.clone();
        assert_eq!(map, other);
        other.insert(51, "new".into());
        assert_ne!(map, other);
        assert!(map.same_but(&other, &51) && other.same_but(&map, &51), "they differ at 51 alone");
        assert!(!map.same_but(&other, &50));
        other.remove(&51);
        assert_eq!(map, other, "the same entries in other blocks");
        other.change_together(&mut Together::default(), |v| v == "99", |v| v.push('!'));
        assert!(map != other && map.same_but(&other, &198));
    }

    #[test]
    fn a_shared_map_is_saved_as_a_btree_map() {
        let plain: BTreeMap<u64, Vec<String>> = (0..70).map(|k| (k * 3, vec![format!("B{k}")])).collect();
        let map: SharedMap<u64, Vec<String>> = plain.clone().into_iter().collect();
        let saved = serde_json::to_string(&map).unwrap();
        assert_eq!(saved, serde_json::to_string(&plain).unwrap());
        assert_eq!(serde_json::from_str::<SharedMap<u64, Vec<String>>>(&saved).unwrap(), map);
    }
}
