//! A list whose items each lie behind a shared pointer: a copy of the list shares them, and an
//! item is copied only when it is changed while another copy still shares it (#27041).
//!
//! Two lists of a design are long, copied at every command and changed in one or two places: the
//! timeline's features (a command's undo step keeps the design as it was, so the command's first
//! change copies the document) and the bodies of a model state (every feature starts from the
//! bodies before it, and every state is kept). With the items held in place, adding or moving one
//! body of a design of n copied n features and n bodies at every command. Here a copy of the list
//! copies n pointers, and the item a command changes is the only one copied
//! ([`SharedSlice::get_mut`], [`SharedList::find_mut`]).
//!
//! The pointer also tells what did not change: an item two lists share is the same in both
//! ([`SharedSlice::shares`]), whatever it holds, so a pass over all of them compares pointers where
//! it would otherwise compare names, keys and geometry.
//!
//! Reading gives `&T`, and a run of items reads as a slice would ([`SharedSlice`]), so callers read
//! the list as they would a `Vec<T>`. A loop that changes a few items is written with
//! [`SharedList::filter_mut`], and one that changes the same items in many lists with `Together`,
//! so the lists go on sharing them: [`SharedSlice::iter_mut`] copies every item that is shared.

use std::ops::{Bound, Deref, DerefMut, Index, IndexMut, Range, RangeBounds};
use std::sync::Arc;

use ref_cast::RefCast;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A list that shares its items with its copies. See the module documentation.
#[derive(Debug)]
pub struct SharedList<T>(Vec<Arc<T>>);

/// A run of a [`SharedList`]'s items, read and changed as a slice of them is.
#[derive(Debug, RefCast)]
#[repr(transparent)]
pub struct SharedSlice<T>([Arc<T>]);

// Not derived: a derived `Clone` and `Default` would ask the same of `T`.
impl<T> Clone for SharedList<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Default for SharedList<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> SharedList<T> {
    /// An empty list.
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    pub fn push(&mut self, item: T) {
        self.0.push(Arc::new(item));
    }

    /// Add an item another list holds, shared with it.
    pub fn push_shared(&mut self, item: Arc<T>) {
        self.0.push(item);
    }

    /// Put `item`, shared with other lists, in the place of the one at `index`; nothing without one.
    pub(crate) fn set_shared(&mut self, index: usize, item: Arc<T>) {
        if let Some(at) = self.0.get_mut(index) {
            *at = item;
        }
    }

    /// Insert `item` at `index`, as `Vec::insert` does.
    pub fn insert(&mut self, index: usize, item: T) {
        self.0.insert(index, Arc::new(item));
    }

    /// Put `item` in the place of the one at `index`, which is not copied for it; false where there
    /// is none.
    pub fn set(&mut self, index: usize, item: T) -> bool {
        self.0.get_mut(index).map(|slot| *slot = Arc::new(item)).is_some()
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&T) -> bool) {
        self.0.retain(|item| keep(item));
    }

    pub fn truncate(&mut self, len: usize) {
        self.0.truncate(len);
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Take the items from `at` on out, into a list of their own.
    pub fn split_off(&mut self, at: usize) -> Self {
        Self(self.0.split_off(at))
    }

    /// Room for no more items than it holds: a list that is kept as it is from now on.
    pub fn shrink_to_fit(&mut self) {
        self.0.shrink_to_fit();
    }

    pub fn capacity(&self) -> usize {
        self.0.capacity()
    }

    /// The items themselves, each still shared with the other lists that hold it.
    pub fn into_shared(self) -> std::vec::IntoIter<Arc<T>> {
        self.0.into_iter()
    }

    /// Whether this list begins with `prefix`'s items: one the two share is not compared.
    pub fn starts_with(&self, prefix: &Self) -> bool
    where
        T: PartialEq,
    {
        prefix.0.len() <= self.0.len() && self.0.iter().zip(&prefix.0).all(|(a, b)| Arc::ptr_eq(a, b) || a == b)
    }

    /// Whether the item at `index` here is the one at `index` in `other`, shared or equal.
    pub fn same_at(&self, other: &Self, index: usize) -> bool
    where
        T: PartialEq,
    {
        match (self.0.get(index), other.0.get(index)) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
            (a, b) => a.is_none() && b.is_none(),
        }
    }

    /// Make the item at `index` the one `other` holds there, shared, not copied; false where either
    /// has none there.
    pub fn share_at(&mut self, other: &Self, index: usize) -> bool {
        match (self.0.get_mut(index), other.0.get(index)) {
            (Some(slot), Some(item)) => {
                *slot = item.clone();
                true
            }
            _ => false,
        }
    }
}

impl<T: Clone> SharedList<T> {
    /// Remove the item at `index`, as `Vec::remove` does.
    pub fn remove(&mut self, index: usize) -> T {
        Arc::unwrap_or_clone(self.0.remove(index))
    }

    pub fn pop(&mut self) -> Option<T> {
        self.0.pop().map(Arc::unwrap_or_clone)
    }

    /// The items in `range`, taken out, as `Vec::drain` does.
    pub fn drain(&mut self, range: impl RangeBounds<usize>) -> std::vec::IntoIter<T> {
        self.0.drain(range).map(Arc::unwrap_or_clone).collect::<Vec<_>>().into_iter()
    }

    /// Put `items` in place of the ones in `range`, as `Vec::splice` does; the removed items are
    /// returned.
    pub fn splice(&mut self, range: impl RangeBounds<usize>, items: impl IntoIterator<Item = T>) -> std::vec::IntoIter<T> {
        self.0.splice(range, items.into_iter().map(Arc::new)).map(Arc::unwrap_or_clone).collect::<Vec<_>>().into_iter()
    }

    /// The first item `pred` holds for, copied first where it is shared; the items before it are
    /// only read, never copied.
    pub fn find_mut(&mut self, mut pred: impl FnMut(&T) -> bool) -> Option<&mut T> {
        let at = self.0.iter().position(|item| pred(item))?;
        self.0.get_mut(at).map(Arc::make_mut)
    }

    /// The item at `index`, copied first where it is shared, with the items before it.
    pub(crate) fn with_earlier(&mut self, index: usize) -> Option<(&SharedSlice<T>, &mut T)> {
        let (earlier, rest) = self.0.split_at_mut_checked(index)?;
        Some((SharedSlice::ref_cast(earlier), Arc::make_mut(rest.first_mut()?)))
    }

    /// Each item `pred` holds for, copied first where it is shared; the others are only read.
    pub fn filter_mut<'a>(&'a mut self, mut pred: impl FnMut(&T) -> bool + 'a) -> impl Iterator<Item = &'a mut T> + 'a {
        self.0.iter_mut().filter(move |item| pred(item)).map(Arc::make_mut)
    }
}

impl<T> SharedSlice<T> {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> Iter<'_, T> {
        Iter(self.0.iter())
    }

    /// The shared items themselves, for a slice pattern (`let [f] = features.as_slice()`).
    pub fn as_slice(&self) -> &[Arc<T>] {
        &self.0
    }

    /// Whether the item at `index` here is the very one `other` holds at `other_index`: the two
    /// share it, so nothing about it differs. False where either has none.
    pub fn shares(&self, index: usize, other: &Self, other_index: usize) -> bool {
        matches!((self.0.get(index), other.0.get(other_index)), (Some(a), Some(b)) if Arc::ptr_eq(a, b))
    }

    /// Where `other` shares the item at `index`: at the same place, counted from the start or from
    /// the end. An item added, removed or changed between the two moves no other out of its place.
    pub fn place_in(&self, index: usize, other: &Self) -> Option<usize> {
        let from_end = (index + other.len()).checked_sub(self.len());
        [Some(index), from_end].into_iter().flatten().find(|&at| self.shares(index, other, at))
    }

    /// Whether `other` shares the item at `index` at the same place ([`SharedSlice::place_in`]).
    pub fn shares_place(&self, index: usize, other: &Self) -> bool {
        self.place_in(index, other).is_some()
    }

    /// The items `other` does not share at the same place ([`SharedSlice::shares_place`]), each with
    /// its index: of two states a feature lies between, the bodies it made or changed. The others
    /// cost one look at their pointers.
    pub fn apart_from<'a>(&'a self, other: &'a Self) -> impl Iterator<Item = (usize, &'a T)> + 'a {
        apart(&self.0, &other.0).map(|(i, item)| (i, &**item))
    }

    /// An item (`usize`) or a run of them (a range), as a slice's `get` gives.
    pub fn get<I: SharedIndex<T>>(&self, index: I) -> Option<&I::Output> {
        index.get(self)
    }

    /// The items `keep` holds for, in a list that shares them.
    pub fn only(&self, keep: impl Fn(&T) -> bool) -> SharedList<T> {
        self.0.iter().filter(|item| keep(item)).cloned().collect()
    }

    /// The items before `mid` and those from it on, as a slice's `split_at` gives them.
    pub fn split_at(&self, mid: usize) -> (&Self, &Self) {
        let (head, tail) = self.0.split_at(mid);
        (Self::ref_cast(head), Self::ref_cast(tail))
    }

    /// The last item and those before it, as a slice's `split_last` gives them.
    pub fn split_last(&self) -> Option<(&T, &Self)> {
        let (last, before) = self.0.split_last()?;
        Some((last, Self::ref_cast(before)))
    }

    /// The items in runs of `size`, as a slice's `chunks` gives them.
    pub fn chunks(&self, size: usize) -> impl Iterator<Item = &Self> {
        self.0.chunks(size).map(Self::ref_cast)
    }

    pub fn first(&self) -> Option<&T> {
        self.0.first().map(|item| &**item)
    }

    pub fn last(&self) -> Option<&T> {
        self.0.last().map(|item| &**item)
    }

    pub fn rotate_right(&mut self, k: usize) {
        self.0.rotate_right(k);
    }

    pub fn rotate_left(&mut self, k: usize) {
        self.0.rotate_left(k);
    }

    pub fn reverse(&mut self) {
        self.0.reverse();
    }

    pub fn swap(&mut self, a: usize, b: usize) {
        self.0.swap(a, b);
    }

    pub fn sort_by_key<K: Ord>(&mut self, mut key: impl FnMut(&T) -> K) {
        self.0.sort_by_key(|item| key(item));
    }
}

impl<T: Clone> SharedSlice<T> {
    /// Each item, copied first where another list still shares it: a loop that changes a few is
    /// better written with [`SharedList::find_mut`] or [`SharedList::filter_mut`].
    pub fn iter_mut(&mut self) -> IterMut<'_, T> {
        IterMut(self.0.iter_mut())
    }

    /// As [`SharedSlice::chunks`], changeable: only an item a run is asked to change is copied.
    pub fn chunks_mut(&mut self, size: usize) -> impl Iterator<Item = &mut Self> {
        self.0.chunks_mut(size).map(Self::ref_cast_mut)
    }

    /// Give each item what `want` works out for it, where that is not what it has (`has`): the
    /// others are only read, so they stay shared. The items `done` shares at the same place are
    /// passed over: they have what `want` gives them.
    pub(crate) fn change_apart<V: PartialEq>(&mut self, done: &Self, mut want: impl FnMut(&T) -> V, has: impl Fn(&T) -> V, set: impl Fn(&mut T, V)) {
        let (run, _) = between(&self.0, &done.0);
        for item in self.0.get_mut(run).unwrap_or_default() {
            let v = want(item);
            if v != has(item) {
                set(Arc::make_mut(item), v);
            }
        }
    }

    /// Change the items `which` holds for with `set`, in this list as in the lists changed before
    /// it ([`Together`]).
    pub(crate) fn change_together(&mut self, before: &mut Together<T>, which: impl Fn(&T) -> bool, set: impl Fn(&mut T)) {
        before.change(&mut self.0, which, set);
    }

    /// As [`SharedSlice::get`], changeable: the items it gives are copied first where shared.
    pub fn get_mut<I: SharedIndex<T>>(&mut self, index: I) -> Option<&mut I::Output> {
        index.get_mut(self)
    }

    pub fn first_mut(&mut self) -> Option<&mut T> {
        self.0.first_mut().map(Arc::make_mut)
    }

    pub fn last_mut(&mut self) -> Option<&mut T> {
        self.0.last_mut().map(Arc::make_mut)
    }

    /// The items as an owned list, each copied out of the shared ones.
    pub fn to_vec(&self) -> Vec<T> {
        self.iter().cloned().collect()
    }
}

/// Lists changed one after another so that they go on sharing what they shared: an item a list has
/// from the list before it is not changed again, it becomes what it became there. Changed each on
/// its own, the states of a timeline would hold a copy of a changed body each (#27041).
#[derive(Debug)]
pub(crate) struct Together<T> {
    /// The last list, as it was and as it is now.
    was: Vec<Arc<T>>,
    is: Vec<Arc<T>>,
}

// Not derived: a derived `Default` would ask the same of `T`.
impl<T> Default for Together<T> {
    fn default() -> Self {
        Self { was: Vec::new(), is: Vec::new() }
    }
}

impl<T: Clone> Together<T> {
    /// Change the items of `list` that `which` holds for with `set`. Both take an item to the same
    /// answer in every list.
    pub(crate) fn change(&mut self, list: &mut [Arc<T>], which: impl Fn(&T) -> bool, set: impl Fn(&mut T)) {
        let was = list.to_vec();
        let (run, before) = between(&was, &self.was);
        for (i, item) in list.iter_mut().enumerate() {
            let at = if i < run.start { Some(i) } else { i.checked_sub(run.end).map(|past| before.end + past) };
            match at.and_then(|at| self.is.get(at)) {
                Some(is) => *item = is.clone(),
                None if which(item) => set(Arc::make_mut(item)),
                None => (),
            }
        }
        *self = Self { was, is: list.to_vec() };
    }
}

/// The run of each list between the one both begin with and the one both end with, told by their
/// pointers.
fn between<T>(these: &[Arc<T>], others: &[Arc<T>]) -> (Range<usize>, Range<usize>) {
    let same = |(a, b): &(&Arc<T>, &Arc<T>)| Arc::ptr_eq(a, b);
    let ahead = these.iter().zip(others).take_while(same).count();
    let left = these.len().min(others.len()) - ahead;
    let behind = these.iter().rev().zip(others.iter().rev()).take(left).take_while(same).count();
    (ahead..these.len() - behind, ahead..others.len() - behind)
}

/// The run of each list between the items both begin with and those both end with: put the second's
/// in the place of the first's and the first list is the second.
pub(crate) fn apart_run<T>(these: &SharedSlice<T>, others: &SharedSlice<T>) -> (Range<usize>, Range<usize>) {
    between(&these.0, &others.0)
}

/// The items of `these` that `others` does not hold at the same place, counted from the start or from
/// the end, each with its index. The run both begin with and the run both end with are passed over by
/// comparing pointers, so only what lies between them is looked at one by one.
pub(crate) fn apart<'a, T>(these: &'a [Arc<T>], others: &'a [Arc<T>]) -> impl Iterator<Item = (usize, &'a Arc<T>)> + 'a {
    let (run, _) = between(these, others);
    these.iter().enumerate().take(run.end).skip(run.start).filter(move |&(i, item)| {
        let holds = |at: usize| others.get(at).is_some_and(|other| Arc::ptr_eq(item, other));
        !holds(i) && !(i + others.len()).checked_sub(these.len()).is_some_and(holds)
    })
}

/// What [`SharedSlice::get`] takes: an index or a range of them.
pub trait SharedIndex<T> {
    type Output: ?Sized;
    fn get(self, s: &SharedSlice<T>) -> Option<&Self::Output>;
    fn get_mut(self, s: &mut SharedSlice<T>) -> Option<&mut Self::Output>
    where
        T: Clone;
}

impl<T> SharedIndex<T> for usize {
    type Output = T;
    fn get(self, s: &SharedSlice<T>) -> Option<&T> {
        s.0.get(self).map(|item| &**item)
    }
    fn get_mut(self, s: &mut SharedSlice<T>) -> Option<&mut T>
    where
        T: Clone,
    {
        s.0.get_mut(self).map(Arc::make_mut)
    }
}

macro_rules! range_index {
    ($($r:ty),*) => {$(
        impl<T> SharedIndex<T> for $r {
            type Output = SharedSlice<T>;
            fn get(self, s: &SharedSlice<T>) -> Option<&SharedSlice<T>> {
                s.0.get(self).map(SharedSlice::ref_cast)
            }
            fn get_mut(self, s: &mut SharedSlice<T>) -> Option<&mut SharedSlice<T>>
            where
                T: Clone,
            {
                s.0.get_mut(self).map(SharedSlice::ref_cast_mut)
            }
        }
        impl<T> Index<$r> for SharedSlice<T> {
            type Output = SharedSlice<T>;
            fn index(&self, r: $r) -> &SharedSlice<T> {
                SharedSlice::ref_cast(&self.0[r])
            }
        }
        impl<T> IndexMut<$r> for SharedSlice<T> {
            fn index_mut(&mut self, r: $r) -> &mut SharedSlice<T> {
                SharedSlice::ref_cast_mut(&mut self.0[r])
            }
        }
        impl<T> Index<$r> for SharedList<T> {
            type Output = SharedSlice<T>;
            fn index(&self, r: $r) -> &SharedSlice<T> {
                &(**self)[r]
            }
        }
        impl<T> IndexMut<$r> for SharedList<T> {
            fn index_mut(&mut self, r: $r) -> &mut SharedSlice<T> {
                &mut (**self)[r]
            }
        }
    )*};
}
range_index!(
    std::ops::Range<usize>,
    std::ops::RangeFrom<usize>,
    std::ops::RangeTo<usize>,
    std::ops::RangeFull,
    std::ops::RangeInclusive<usize>,
    std::ops::RangeToInclusive<usize>,
    (Bound<usize>, Bound<usize>)
);

impl<T> Index<usize> for SharedSlice<T> {
    type Output = T;
    fn index(&self, index: usize) -> &T {
        &self.0[index]
    }
}

impl<T: Clone> IndexMut<usize> for SharedSlice<T> {
    fn index_mut(&mut self, index: usize) -> &mut T {
        Arc::make_mut(&mut self.0[index])
    }
}

impl<T> Index<usize> for SharedList<T> {
    type Output = T;
    fn index(&self, index: usize) -> &T {
        &self.0[index]
    }
}

impl<T: Clone> IndexMut<usize> for SharedList<T> {
    fn index_mut(&mut self, index: usize) -> &mut T {
        Arc::make_mut(&mut self.0[index])
    }
}

impl<T> Deref for SharedList<T> {
    type Target = SharedSlice<T>;
    fn deref(&self) -> &SharedSlice<T> {
        SharedSlice::ref_cast(&self.0)
    }
}

impl<T> DerefMut for SharedList<T> {
    fn deref_mut(&mut self) -> &mut SharedSlice<T> {
        SharedSlice::ref_cast_mut(&mut self.0)
    }
}

impl<T: PartialEq> PartialEq for SharedSlice<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0.len() == other.0.len() && self.0.iter().zip(&other.0).all(|(a, b)| Arc::ptr_eq(a, b) || a == b)
    }
}

impl<T: PartialEq> PartialEq for SharedList<T> {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl<T: PartialEq> PartialEq<[T]> for SharedSlice<T> {
    fn eq(&self, other: &[T]) -> bool {
        self.0.len() == other.len() && self.0.iter().zip(other).all(|(a, b)| **a == *b)
    }
}

impl<T: PartialEq> PartialEq<SharedList<T>> for SharedSlice<T> {
    fn eq(&self, other: &SharedList<T>) -> bool {
        *self == **other
    }
}

impl<T: PartialEq> PartialEq<Vec<T>> for SharedList<T> {
    fn eq(&self, other: &Vec<T>) -> bool {
        **self == **other
    }
}

impl<T> From<Vec<T>> for SharedList<T> {
    fn from(items: Vec<T>) -> Self {
        items.into_iter().collect()
    }
}

impl<T: Clone> From<SharedList<T>> for Vec<T> {
    fn from(items: SharedList<T>) -> Self {
        items.into_iter().collect()
    }
}

impl<T> FromIterator<T> for SharedList<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        Self(iter.into_iter().map(Arc::new).collect())
    }
}

impl<T> FromIterator<Arc<T>> for SharedList<T> {
    fn from_iter<I: IntoIterator<Item = Arc<T>>>(iter: I) -> Self {
        Self(iter.into_iter().collect())
    }
}

impl<T> Extend<T> for SharedList<T> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, iter: I) {
        self.0.extend(iter.into_iter().map(Arc::new));
    }
}

impl<T: Serialize> Serialize for SharedSlice<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_seq(self.iter())
    }
}

impl<T: Serialize> Serialize for SharedList<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        (**self).serialize(serializer)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for SharedList<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        Vec::<T>::deserialize(deserializer).map(Self::from)
    }
}

/// [`SharedSlice::iter`]'s iterator: `&T`, as a slice's.
#[derive(Debug)]
pub struct Iter<'a, T>(std::slice::Iter<'a, Arc<T>>);

impl<T> Clone for Iter<'_, T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<'a, T> Iterator for Iter<'a, T> {
    type Item = &'a T;
    fn next(&mut self) -> Option<&'a T> {
        self.0.next().map(|item| &**item)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
    fn nth(&mut self, n: usize) -> Option<&'a T> {
        self.0.nth(n).map(|item| &**item)
    }
}

impl<T> DoubleEndedIterator for Iter<'_, T> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.0.next_back().map(|item| &**item)
    }
}

impl<T> ExactSizeIterator for Iter<'_, T> {}

/// [`SharedSlice::iter_mut`]'s iterator: each item copied first where it is shared.
#[derive(Debug)]
pub struct IterMut<'a, T>(std::slice::IterMut<'a, Arc<T>>);

impl<'a, T: Clone> Iterator for IterMut<'a, T> {
    type Item = &'a mut T;
    fn next(&mut self) -> Option<&'a mut T> {
        self.0.next().map(Arc::make_mut)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
    // An item passed over is not copied.
    fn nth(&mut self, n: usize) -> Option<&'a mut T> {
        self.0.nth(n).map(Arc::make_mut)
    }
}

impl<T: Clone> DoubleEndedIterator for IterMut<'_, T> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.0.next_back().map(Arc::make_mut)
    }
}

impl<T: Clone> ExactSizeIterator for IterMut<'_, T> {}

impl<'a, T> IntoIterator for &'a SharedSlice<T> {
    type Item = &'a T;
    type IntoIter = Iter<'a, T>;
    fn into_iter(self) -> Iter<'a, T> {
        self.iter()
    }
}

impl<'a, T: Clone> IntoIterator for &'a mut SharedSlice<T> {
    type Item = &'a mut T;
    type IntoIter = IterMut<'a, T>;
    fn into_iter(self) -> IterMut<'a, T> {
        self.iter_mut()
    }
}

impl<'a, T> IntoIterator for &'a SharedList<T> {
    type Item = &'a T;
    type IntoIter = Iter<'a, T>;
    fn into_iter(self) -> Iter<'a, T> {
        self.iter()
    }
}

impl<'a, T: Clone> IntoIterator for &'a mut SharedList<T> {
    type Item = &'a mut T;
    type IntoIter = IterMut<'a, T>;
    fn into_iter(self) -> IterMut<'a, T> {
        self.iter_mut()
    }
}

impl<T: Clone> IntoIterator for SharedList<T> {
    type Item = T;
    type IntoIter = std::iter::Map<std::vec::IntoIter<Arc<T>>, fn(Arc<T>) -> T>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter().map(Arc::unwrap_or_clone as fn(Arc<T>) -> T)
    }
}

impl<T> Default for &SharedSlice<T> {
    fn default() -> Self {
        SharedSlice::ref_cast(&[])
    }
}
