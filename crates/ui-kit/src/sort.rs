//! Type-erased stable slice sorting and `BTreeMap`/`BTreeSet` collection helpers for cold UI sites.
//!
//! Routing cold UI sorts through this module compiles a single `usize`-index stable sort instead of
//! monomorphizing stdlib's drift-sort + quicksort stack per `(T, closure)` pair.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

const SMALL_LEN: usize = 24;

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

#[inline(never)]
pub(crate) fn f32_total(slice: &mut [f32]) {
    slice.sort_by(f32::total_cmp);
}

pub(crate) fn by<T, F: FnMut(&T, &T) -> Ordering>(slice: &mut [T], mut cmp: F) {
    let rank = compute_ranks(slice.len(), &mut |a, b| match (slice.get(a), slice.get(b)) {
        (Some(x), Some(y)) => cmp(x, y),
        _ => Ordering::Equal,
    });
    apply_rank_buf(slice, rank);
}

pub(crate) fn by_key<T, K: Ord, F: FnMut(&T) -> K>(slice: &mut [T], mut key: F) {
    let rank = compute_ranks(slice.len(), &mut |a, b| match (slice.get(a), slice.get(b)) {
        (Some(x), Some(y)) => key(x).cmp(&key(y)),
        _ => Ordering::Equal,
    });
    apply_rank_buf(slice, rank);
}

pub(crate) fn by_cached_key<T, K: Ord, F: FnMut(&T) -> K>(slice: &mut [T], mut key: F) {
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

pub(crate) trait CollectBTree: Iterator + Sized {
    fn collect_btree_map<K: Ord, V>(self) -> BTreeMap<K, V>
    where
        Self: Iterator<Item = (K, V)>,
    {
        let mut map = BTreeMap::new();
        for (k, v) in self {
            map.insert(k, v);
        }
        map
    }

    #[allow(dead_code)]
    fn collect_btree_set<T: Ord>(self) -> BTreeSet<T>
    where
        Self: Iterator<Item = T>,
    {
        let mut set = BTreeSet::new();
        for item in self {
            set.insert(item);
        }
        set
    }
}

impl<I: Iterator> CollectBTree for I {}
