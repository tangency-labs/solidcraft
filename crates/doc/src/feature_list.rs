//! A design's timeline, its features each held behind a shared pointer (#27041).
//!
//! A command's undo step keeps the design as it was, so the first change a command makes copies
//! the whole document (`Arc::make_mut`). With every feature held in place, adding or moving one
//! body copied every feature of a long timeline (with its names, picks and expressions) at every
//! command: on 800 boxes then 600 moves, about a tenth of each command's time. Here a copy of the
//! list copies only the pointers, and a feature is copied only when it is changed while another
//! copy still shares it ([`FeatureSlice::get_mut`], [`FeatureList::find_mut`]): a command that
//! changes one feature copies that one. Reading gives `&Feature`, and a run of features reads as a
//! slice would ([`FeatureSlice`]), so callers read the timeline as before.

use std::ops::{Bound, Deref, DerefMut, Index, IndexMut, RangeBounds};
use std::sync::Arc;

use ref_cast::RefCast;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::Feature;

/// The features of a design, in timeline order. See the module documentation.
#[derive(Clone, Debug, Default)]
pub struct FeatureList(Vec<Arc<Feature>>);

/// A run of a timeline's features, read and changed as a slice of features is.
#[derive(Debug, RefCast)]
#[repr(transparent)]
pub struct FeatureSlice([Arc<Feature>]);

impl FeatureList {
    /// An empty timeline.
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    pub fn push(&mut self, f: Feature) {
        self.0.push(Arc::new(f));
    }

    /// Insert `f` at `index`, as `Vec::insert` does.
    pub fn insert(&mut self, index: usize, f: Feature) {
        self.0.insert(index, Arc::new(f));
    }

    /// Remove the feature at `index`, as `Vec::remove` does.
    pub fn remove(&mut self, index: usize) -> Feature {
        Arc::unwrap_or_clone(self.0.remove(index))
    }

    pub fn pop(&mut self) -> Option<Feature> {
        self.0.pop().map(Arc::unwrap_or_clone)
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&Feature) -> bool) {
        self.0.retain(|f| keep(f));
    }

    pub fn truncate(&mut self, len: usize) {
        self.0.truncate(len);
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// The features in `range`, taken out, as `Vec::drain` does.
    pub fn drain(&mut self, range: impl RangeBounds<usize>) -> std::vec::IntoIter<Feature> {
        self.0.drain(range).map(Arc::unwrap_or_clone).collect::<Vec<_>>().into_iter()
    }

    /// Put `features` in place of the ones in `range`, as `Vec::splice` does; the removed
    /// features are returned.
    pub fn splice(&mut self, range: impl RangeBounds<usize>, features: impl IntoIterator<Item = Feature>) -> std::vec::IntoIter<Feature> {
        self.0.splice(range, features.into_iter().map(Arc::new)).map(Arc::unwrap_or_clone).collect::<Vec<_>>().into_iter()
    }

    /// The first feature `pred` holds for, copied first where it is shared; the features before
    /// it are only read, never copied.
    pub fn find_mut(&mut self, mut pred: impl FnMut(&Feature) -> bool) -> Option<&mut Feature> {
        let at = self.0.iter().position(|f| pred(f))?;
        self.0.get_mut(at).map(Arc::make_mut)
    }

    /// Each feature `pred` holds for, copied first where it is shared; the others are only read.
    pub fn filter_mut<'a>(&'a mut self, mut pred: impl FnMut(&Feature) -> bool + 'a) -> impl Iterator<Item = &'a mut Feature> + 'a {
        self.0.iter_mut().filter(move |f| pred(f)).map(Arc::make_mut)
    }

    /// Whether this list begins with `prefix`'s features: a feature the two share is not
    /// compared.
    pub fn starts_with(&self, prefix: &Self) -> bool {
        prefix.0.len() <= self.0.len() && self.0.iter().zip(&prefix.0).all(|(a, b)| Arc::ptr_eq(a, b) || a == b)
    }

    /// Whether the feature at `index` here is the one at `index` in `other`, shared or equal.
    pub fn same_at(&self, other: &Self, index: usize) -> bool {
        match (self.0.get(index), other.0.get(index)) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
            (a, b) => a.is_none() && b.is_none(),
        }
    }

    /// Make the feature at `index` the one `other` holds there, shared, not copied; false where
    /// either has no feature there.
    pub fn share_at(&mut self, other: &Self, index: usize) -> bool {
        match (self.0.get_mut(index), other.0.get(index)) {
            (Some(slot), Some(f)) => {
                *slot = f.clone();
                true
            }
            _ => false,
        }
    }
}

impl FeatureSlice {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> Iter<'_> {
        Iter(self.0.iter())
    }

    /// The shared features themselves, for a slice pattern (`let [f] = features.as_slice()`).
    pub fn as_slice(&self) -> &[Arc<Feature>] {
        &self.0
    }

    /// Each feature, copied first where another copy of the design still shares it: a loop that
    /// changes a few is better written with [`FeatureList::find_mut`] or
    /// [`FeatureList::filter_mut`].
    pub fn iter_mut(&mut self) -> IterMut<'_> {
        IterMut(self.0.iter_mut())
    }

    /// A feature (`usize`) or a run of them (a range), as a slice's `get` gives.
    pub fn get<I: FeatureIndex>(&self, index: I) -> Option<&I::Output> {
        index.get(self)
    }

    /// As [`FeatureSlice::get`], changeable: the features it gives are copied first where shared.
    pub fn get_mut<I: FeatureIndex>(&mut self, index: I) -> Option<&mut I::Output> {
        index.get_mut(self)
    }

    pub fn first(&self) -> Option<&Feature> {
        self.0.first().map(|f| &**f)
    }

    pub fn last(&self) -> Option<&Feature> {
        self.0.last().map(|f| &**f)
    }

    pub fn first_mut(&mut self) -> Option<&mut Feature> {
        self.0.first_mut().map(Arc::make_mut)
    }

    pub fn last_mut(&mut self) -> Option<&mut Feature> {
        self.0.last_mut().map(Arc::make_mut)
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

    pub fn sort_by_key<K: Ord>(&mut self, mut key: impl FnMut(&Feature) -> K) {
        self.0.sort_by_key(|f| key(f));
    }

    /// The features as an owned list, each copied out of the shared ones.
    pub fn to_vec(&self) -> Vec<Feature> {
        self.iter().cloned().collect()
    }
}

/// What [`FeatureSlice::get`] takes: an index or a range of them.
pub trait FeatureIndex {
    type Output: ?Sized;
    fn get(self, s: &FeatureSlice) -> Option<&Self::Output>;
    fn get_mut(self, s: &mut FeatureSlice) -> Option<&mut Self::Output>;
}

impl FeatureIndex for usize {
    type Output = Feature;
    fn get(self, s: &FeatureSlice) -> Option<&Feature> {
        s.0.get(self).map(|f| &**f)
    }
    fn get_mut(self, s: &mut FeatureSlice) -> Option<&mut Feature> {
        s.0.get_mut(self).map(Arc::make_mut)
    }
}

macro_rules! range_index {
    ($($r:ty),*) => {$(
        impl FeatureIndex for $r {
            type Output = FeatureSlice;
            fn get(self, s: &FeatureSlice) -> Option<&FeatureSlice> {
                s.0.get(self).map(FeatureSlice::ref_cast)
            }
            fn get_mut(self, s: &mut FeatureSlice) -> Option<&mut FeatureSlice> {
                s.0.get_mut(self).map(FeatureSlice::ref_cast_mut)
            }
        }
        impl Index<$r> for FeatureSlice {
            type Output = FeatureSlice;
            fn index(&self, r: $r) -> &FeatureSlice {
                FeatureSlice::ref_cast(&self.0[r])
            }
        }
        impl IndexMut<$r> for FeatureSlice {
            fn index_mut(&mut self, r: $r) -> &mut FeatureSlice {
                FeatureSlice::ref_cast_mut(&mut self.0[r])
            }
        }
        impl Index<$r> for FeatureList {
            type Output = FeatureSlice;
            fn index(&self, r: $r) -> &FeatureSlice {
                &(**self)[r]
            }
        }
        impl IndexMut<$r> for FeatureList {
            fn index_mut(&mut self, r: $r) -> &mut FeatureSlice {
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

impl Index<usize> for FeatureSlice {
    type Output = Feature;
    fn index(&self, index: usize) -> &Feature {
        &self.0[index]
    }
}

impl IndexMut<usize> for FeatureSlice {
    fn index_mut(&mut self, index: usize) -> &mut Feature {
        Arc::make_mut(&mut self.0[index])
    }
}

impl Index<usize> for FeatureList {
    type Output = Feature;
    fn index(&self, index: usize) -> &Feature {
        &self.0[index]
    }
}

impl IndexMut<usize> for FeatureList {
    fn index_mut(&mut self, index: usize) -> &mut Feature {
        Arc::make_mut(&mut self.0[index])
    }
}

impl Deref for FeatureList {
    type Target = FeatureSlice;
    fn deref(&self) -> &FeatureSlice {
        FeatureSlice::ref_cast(&self.0)
    }
}

impl DerefMut for FeatureList {
    fn deref_mut(&mut self) -> &mut FeatureSlice {
        FeatureSlice::ref_cast_mut(&mut self.0)
    }
}

impl PartialEq for FeatureSlice {
    fn eq(&self, other: &Self) -> bool {
        self.0.len() == other.0.len() && self.0.iter().zip(&other.0).all(|(a, b)| Arc::ptr_eq(a, b) || a == b)
    }
}

impl PartialEq for FeatureList {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl PartialEq<[Feature]> for FeatureSlice {
    fn eq(&self, other: &[Feature]) -> bool {
        self.0.len() == other.len() && self.0.iter().zip(other).all(|(a, b)| **a == *b)
    }
}

impl PartialEq<FeatureList> for FeatureSlice {
    fn eq(&self, other: &FeatureList) -> bool {
        *self == **other
    }
}

impl PartialEq<Vec<Feature>> for FeatureList {
    fn eq(&self, other: &Vec<Feature>) -> bool {
        **self == **other
    }
}

impl From<Vec<Feature>> for FeatureList {
    fn from(features: Vec<Feature>) -> Self {
        Self(features.into_iter().map(Arc::new).collect())
    }
}

impl From<FeatureList> for Vec<Feature> {
    fn from(features: FeatureList) -> Self {
        features.into_iter().collect()
    }
}

impl FromIterator<Feature> for FeatureList {
    fn from_iter<I: IntoIterator<Item = Feature>>(iter: I) -> Self {
        Self(iter.into_iter().map(Arc::new).collect())
    }
}

impl Extend<Feature> for FeatureList {
    fn extend<I: IntoIterator<Item = Feature>>(&mut self, iter: I) {
        self.0.extend(iter.into_iter().map(Arc::new));
    }
}

impl Serialize for FeatureSlice {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_seq(self.iter())
    }
}

impl Serialize for FeatureList {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        (**self).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for FeatureList {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        Vec::<Feature>::deserialize(deserializer).map(Self::from)
    }
}

/// [`FeatureSlice::iter`]'s iterator: `&Feature`, as a slice's.
#[derive(Clone, Debug)]
pub struct Iter<'a>(std::slice::Iter<'a, Arc<Feature>>);

impl<'a> Iterator for Iter<'a> {
    type Item = &'a Feature;
    fn next(&mut self) -> Option<&'a Feature> {
        self.0.next().map(|f| &**f)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
    fn nth(&mut self, n: usize) -> Option<&'a Feature> {
        self.0.nth(n).map(|f| &**f)
    }
}

impl DoubleEndedIterator for Iter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.0.next_back().map(|f| &**f)
    }
}

impl ExactSizeIterator for Iter<'_> {}

/// [`FeatureSlice::iter_mut`]'s iterator: each feature copied first where it is shared.
#[derive(Debug)]
pub struct IterMut<'a>(std::slice::IterMut<'a, Arc<Feature>>);

impl<'a> Iterator for IterMut<'a> {
    type Item = &'a mut Feature;
    fn next(&mut self) -> Option<&'a mut Feature> {
        self.0.next().map(Arc::make_mut)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}

impl DoubleEndedIterator for IterMut<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.0.next_back().map(Arc::make_mut)
    }
}

impl ExactSizeIterator for IterMut<'_> {}

impl<'a> IntoIterator for &'a FeatureSlice {
    type Item = &'a Feature;
    type IntoIter = Iter<'a>;
    fn into_iter(self) -> Iter<'a> {
        self.iter()
    }
}

impl<'a> IntoIterator for &'a mut FeatureSlice {
    type Item = &'a mut Feature;
    type IntoIter = IterMut<'a>;
    fn into_iter(self) -> IterMut<'a> {
        self.iter_mut()
    }
}

impl<'a> IntoIterator for &'a FeatureList {
    type Item = &'a Feature;
    type IntoIter = Iter<'a>;
    fn into_iter(self) -> Iter<'a> {
        self.iter()
    }
}

impl<'a> IntoIterator for &'a mut FeatureList {
    type Item = &'a mut Feature;
    type IntoIter = IterMut<'a>;
    fn into_iter(self) -> IterMut<'a> {
        self.iter_mut()
    }
}

impl IntoIterator for FeatureList {
    type Item = Feature;
    type IntoIter = std::iter::Map<std::vec::IntoIter<Arc<Feature>>, fn(Arc<Feature>) -> Feature>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter().map(Arc::unwrap_or_clone as fn(Arc<Feature>) -> Feature)
    }
}

/// The document's `features` as the file reader gives them ([`crate::format::deserialize_features`]).
pub(crate) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> std::result::Result<FeatureList, D::Error> {
    crate::format::deserialize_features(deserializer).map(FeatureList::from)
}

impl Default for &FeatureSlice {
    fn default() -> Self {
        FeatureSlice::ref_cast(&[])
    }
}
