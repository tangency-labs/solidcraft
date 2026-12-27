//! Type-erased stable slice sorting for cold call sites.
//!
//! Calling `[T]::sort_by` or `[T]::sort_by_key` monomorphizes the standard library's full
//! drift-sort + quicksort + small-sort + merge stack (~3–5 KB of code) for every unique
//! `(T, closure)` pair. Routing cold sorts through [`SliceSort`] compiles the stable sort body
//! once (over `usize` indices) and applies the resulting permutation in place with at most
//! `len - 1` swaps and zero `unsafe`.

use std::cmp::Ordering;

const SMALL_LEN: usize = 24;

/// Compute destination ranks into a stack buffer for small slices (`len <= SMALL_LEN`),
/// avoiding heap allocation on hot small sorts while staying 100% stable.
#[inline(never)]
fn sort_small_ranks(len: usize, cmp: &mut dyn FnMut(usize, usize) -> Ordering, rank: &mut [usize; SMALL_LEN]) -> bool {
    let mut sorted = true;
    for i in 1..len {
        if cmp(i - 1, i) == Ordering::Greater {
            sorted = false;
            break;
        }
    }
    if sorted {
        return false;
    }
    let mut order = [0usize; SMALL_LEN];
    for (i, slot) in order.iter_mut().take(len).enumerate() {
        *slot = i;
    }
    for i in 1..len {
        let Some(&key) = order.get(i) else { break };
        let mut j = i;
        while j > 0 {
            let Some(&prev) = order.get(j - 1) else { break };
            if cmp(prev, key) != Ordering::Greater {
                break;
            }
            if let Some(dst) = order.get_mut(j) {
                *dst = prev;
            }
            j -= 1;
        }
        if let Some(dst) = order.get_mut(j) {
            *dst = key;
        }
    }
    for (new_pos, &old_pos) in order.iter().take(len).enumerate() {
        if let Some(slot) = rank.get_mut(old_pos) {
            *slot = new_pos;
        }
    }
    true
}

/// Compute destination ranks `rank[old_pos] = new_pos` for stably sorting `len` elements.
///
/// Returns an empty vector (zero heap allocations) when `len <= 1` or the input is already
/// non-decreasing under `cmp`.
#[inline(never)]
fn sort_ranks(len: usize, cmp: &mut dyn FnMut(usize, usize) -> Ordering) -> Vec<usize> {
    if len <= 1 {
        return Vec::new();
    }
    let mut sorted = true;
    for i in 1..len {
        if cmp(i - 1, i) == Ordering::Greater {
            sorted = false;
            break;
        }
    }
    if sorted {
        return Vec::new();
    }
    let mut order: Vec<usize> = (0..len).collect();
    order.sort_by(|&a, &b| cmp(a, b));
    let mut rank = vec![0usize; len];
    for (new_pos, &old_pos) in order.iter().enumerate() {
        if let Some(slot) = rank.get_mut(old_pos) {
            *slot = new_pos;
        }
    }
    rank
}

/// Apply a rank permutation (`rank[old_pos] = new_pos`) in place in at most `len - 1` swaps.
#[inline(never)]
fn apply_ranks<T>(slice: &mut [T], rank: &mut [usize]) {
    let len = slice.len();
    if rank.len() != len {
        return;
    }
    for i in 0..len {
        while let Some(&target) = rank.get(i) {
            if target == i || target >= len || rank.get(target) == Some(&target) {
                break;
            }
            slice.swap(i, target);
            rank.swap(i, target);
        }
    }
}

enum RankBuf {
    None,
    Small([usize; SMALL_LEN]),
    Large(Vec<usize>),
}

#[inline(never)]
fn compute_ranks(len: usize, cmp: &mut dyn FnMut(usize, usize) -> Ordering) -> RankBuf {
    if len <= 1 {
        return RankBuf::None;
    }
    if len <= SMALL_LEN {
        let mut rank = [0usize; SMALL_LEN];
        if sort_small_ranks(len, cmp, &mut rank) {
            return RankBuf::Small(rank);
        }
        return RankBuf::None;
    }
    let rank = sort_ranks(len, cmp);
    if rank.is_empty() { RankBuf::None } else { RankBuf::Large(rank) }
}

fn apply_rank_buf<T>(slice: &mut [T], rank: RankBuf) {
    match rank {
        RankBuf::None => {}
        RankBuf::Small(mut buf) => {
            if let Some(sub) = buf.get_mut(..slice.len()) {
                apply_ranks(slice, sub);
            }
        }
        RankBuf::Large(mut buf) => apply_ranks(slice, &mut buf),
    }
}

/// Shared non-generic `f64::total_cmp` slice sort (one `driftsort<f64>` symbol across the workspace,
/// zero heap allocation, zero indirect comparator overhead).
#[inline(never)]
pub fn f64_total(slice: &mut [f64]) {
    slice.sort_by(f64::total_cmp);
}

/// Stably sort `slice` with comparator `cmp` without monomorphizing drift-sort per `(T, F)`.
pub fn by<T, F: FnMut(&T, &T) -> Ordering>(slice: &mut [T], mut cmp: F) {
    let rank = compute_ranks(slice.len(), &mut |a, b| match (slice.get(a), slice.get(b)) {
        (Some(x), Some(y)) => cmp(x, y),
        _ => Ordering::Equal,
    });
    apply_rank_buf(slice, rank);
}

/// Stably sort `slice` by key `key` without monomorphizing drift-sort per `(T, F, K)`.
pub fn by_key<T, K: Ord, F: FnMut(&T) -> K>(slice: &mut [T], mut key: F) {
    let rank = compute_ranks(slice.len(), &mut |a, b| match (slice.get(a), slice.get(b)) {
        (Some(x), Some(y)) => key(x).cmp(&key(y)),
        _ => Ordering::Equal,
    });
    apply_rank_buf(slice, rank);
}

/// Stably sort `slice` by cached key `key` without monomorphizing drift-sort per `(T, F, K)`.
pub fn by_cached_key<T, K: Ord, F: FnMut(&T) -> K>(slice: &mut [T], mut key: F) {
    if slice.len() <= 1 {
        return;
    }
    let keys: Vec<K> = slice.iter().map(&mut key).collect();
    let rank = compute_ranks(slice.len(), &mut |a, b| match (keys.get(a), keys.get(b)) {
        (Some(x), Some(y)) => x.cmp(y),
        _ => Ordering::Equal,
    });
    apply_rank_buf(slice, rank);
}

/// Extension methods for type-erased stable sorting of slices and vectors.
pub trait SliceSort<T> {
    /// Stably sort in place via the shared type-erased rank sorter.
    fn sort_erased(&mut self)
    where
        T: Ord;

    /// Stably sort in place with comparator `cmp` via the shared type-erased rank sorter.
    fn sort_by_erased<F: FnMut(&T, &T) -> Ordering>(&mut self, cmp: F);

    /// Stably sort in place by key `key` via the shared type-erased rank sorter.
    fn sort_by_key_erased<K: Ord, F: FnMut(&T) -> K>(&mut self, key: F);

    /// Stably sort in place by cached key `key` via the shared type-erased rank sorter.
    fn sort_by_cached_key_erased<K: Ord, F: FnMut(&T) -> K>(&mut self, key: F);
}

impl<T> SliceSort<T> for [T] {
    fn sort_erased(&mut self)
    where
        T: Ord,
    {
        by(self, Ord::cmp);
    }

    fn sort_by_erased<F: FnMut(&T, &T) -> Ordering>(&mut self, cmp: F) {
        by(self, cmp);
    }

    fn sort_by_key_erased<K: Ord, F: FnMut(&T) -> K>(&mut self, key: F) {
        by_key(self, key);
    }

    fn sort_by_cached_key_erased<K: Ord, F: FnMut(&T) -> K>(&mut self, key: F) {
        by_cached_key(self, key);
    }
}

/// Collect an iterator into a `BTreeMap` or `BTreeSet` via `insert` rather than `FromIterator`,
/// avoiding stdlib's `bulk_build_from_sorted_iter` + `core::slice::sort::stable` (`driftsort`)
/// monomorphization for every `(K, V)` pair at cold call sites.
pub trait CollectBTree: Iterator + Sized {
    /// Collect `(K, V)` pairs into a `BTreeMap` via `insert`.
    fn collect_btree_map<K: Ord, V>(self) -> std::collections::BTreeMap<K, V>
    where
        Self: Iterator<Item = (K, V)>,
    {
        let mut map = std::collections::BTreeMap::new();
        for (k, v) in self {
            map.insert(k, v);
        }
        map
    }

    /// Collect items into a `BTreeSet` via `insert`.
    fn collect_btree_set<T: Ord>(self) -> std::collections::BTreeSet<T>
    where
        Self: Iterator<Item = T>,
    {
        let mut set = std::collections::BTreeSet::new();
        for item in self {
            set.insert(item);
        }
        set
    }
}

impl<I: Iterator> CollectBTree for I {}

/// Build a `BTreeMap` from any iterable (such as an array literal) via `insert`, avoiding
/// `BTreeMap::from_iter`'s `driftsort` monomorphization.
pub fn btree_map_from<K: Ord, V>(iter: impl IntoIterator<Item = (K, V)>) -> std::collections::BTreeMap<K, V> {
    iter.into_iter().collect_btree_map()
}

/// Build a `BTreeSet` from any iterable (such as an array literal) via `insert`, avoiding
/// `BTreeSet::from_iter`'s `driftsort` monomorphization.
pub fn btree_set_from<T: Ord>(iter: impl IntoIterator<Item = T>) -> std::collections::BTreeSet<T> {
    iter.into_iter().collect_btree_set()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_singleton_and_already_sorted() {
        let mut empty: Vec<i32> = Vec::new();
        empty.sort_by_erased(i32::cmp);
        assert!(empty.is_empty());

        let mut one = vec![42];
        one.sort_by_erased(i32::cmp);
        assert_eq!(one, vec![42]);

        let mut sorted = vec![1, 2, 2, 5, 9];
        sorted.sort_by_erased(i32::cmp);
        assert_eq!(sorted, vec![1, 2, 2, 5, 9]);
    }

    #[test]
    fn preserves_stability_and_handles_non_copy_strings() {
        let mut items: Vec<(i32, String)> = vec![
            (3, "a".into()),
            (1, "b".into()),
            (3, "c".into()),
            (2, "d".into()),
            (1, "e".into()),
            (3, "f".into()),
            (0, "g".into()),
            (2, "h".into()),
        ];
        let mut expected = items.clone();
        expected.sort_by_key(|(k, _)| *k);
        items.sort_by_key_erased(|(k, _)| *k);
        assert_eq!(items, expected);

        let mut cached = vec![(3, "a".to_string()), (1, "b".into()), (3, "c".into()), (1, "d".into())];
        let mut expected_cached = cached.clone();
        expected_cached.sort_by_cached_key(|(k, _)| *k);
        cached.sort_by_cached_key_erased(|(k, _)| *k);
        assert_eq!(cached, expected_cached);
    }

    #[test]
    fn matches_std_sort_by_across_pseudorandom_sizes() {
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for len in [2, 3, 4, 7, 16, 33, 128] {
            let mut a: Vec<(u64, usize)> = (0..len).map(|i| (next() % 11, i)).collect();
            let mut b = a.clone();
            a.sort_by(|x, y| x.0.cmp(&y.0));
            b.sort_by_erased(|x, y| x.0.cmp(&y.0));
            assert_eq!(a, b, "len={len}");
        }
    }

    #[test]
    fn collect_btree_matches_from_iter_and_overwrites_duplicates() {
        let pairs = [(3, "a"), (1, "b"), (3, "c"), (2, "d")];
        let map = pairs.into_iter().collect_btree_map();
        assert_eq!(map, std::collections::BTreeMap::from(pairs));
        assert_eq!(btree_map_from(pairs), map);

        let vals = [5, 1, 3, 1, 5, 2];
        let set = vals.into_iter().collect_btree_set();
        assert_eq!(set, std::collections::BTreeSet::from(vals));
        assert_eq!(btree_set_from(vals), set);
    }
}
