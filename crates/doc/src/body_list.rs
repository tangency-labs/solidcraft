//! The bodies of a model state, each shared with the states that hold the same one.
//!
//! Every step of the timeline has a state that lists every body there is after it, so a design of
//! a thousand parts made in a thousand steps lists a million. A [`BodyList`] holds a reference for
//! each and reads as a list of [`ModelBody`]s; writing to a body another list holds copies that one
//! body first.

use std::sync::Arc;

use crate::ModelBody;

/// See the module's notes.
#[derive(Clone, Debug, Default)]
pub struct BodyList(Vec<Arc<ModelBody>>);

type Shared<'a> = fn(&'a Arc<ModelBody>) -> &'a ModelBody;
type SharedMut<'a> = fn(&'a mut Arc<ModelBody>) -> &'a mut ModelBody;

pub type Iter<'a> = std::iter::Map<std::slice::Iter<'a, Arc<ModelBody>>, Shared<'a>>;
pub type IterMut<'a> = std::iter::Map<std::slice::IterMut<'a, Arc<ModelBody>>, SharedMut<'a>>;
pub type IntoIter = std::iter::Map<std::vec::IntoIter<Arc<ModelBody>>, fn(Arc<ModelBody>) -> ModelBody>;

impl BodyList {
    #[must_use]
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> Iter<'_> {
        self.0.iter().map(Arc::as_ref)
    }

    /// Every body to write to. One another list holds is copied as it is reached, also where the
    /// caller then passes over it: ask with [`Self::find_mut`], [`Self::filter_mut`] or
    /// [`Self::from_mut`] for some of them.
    pub fn iter_mut(&mut self) -> IterMut<'_> {
        self.0.iter_mut().map(Arc::make_mut)
    }

    /// The first body `is` says yes to, to write to. The others stay shared.
    pub fn find_mut(&mut self, mut is: impl FnMut(&ModelBody) -> bool) -> Option<&mut ModelBody> {
        self.0.iter_mut().find(|b| is(b)).map(Arc::make_mut)
    }

    /// The bodies `is` says yes to, to write to. The others stay shared.
    pub fn filter_mut<'a>(&'a mut self, mut is: impl FnMut(&ModelBody) -> bool + 'a) -> impl Iterator<Item = &'a mut ModelBody> {
        self.0.iter_mut().filter(move |b| is(b)).map(Arc::make_mut)
    }

    /// The bodies from `at` on, to write to. The ones before stay shared.
    pub fn from_mut(&mut self, at: usize) -> impl Iterator<Item = &mut ModelBody> {
        self.0.iter_mut().skip(at).map(Arc::make_mut)
    }

    /// The bodies as they are shared.
    pub fn shared(&self) -> &[Arc<ModelBody>] {
        &self.0
    }

    /// The bodies as they are shared, to put others in their places.
    pub fn shared_mut(&mut self) -> &mut Vec<Arc<ModelBody>> {
        &mut self.0
    }

    #[must_use]
    pub fn get(&self, index: usize) -> Option<&ModelBody> {
        self.0.get(index).map(Arc::as_ref)
    }

    pub fn get_mut(&mut self, index: usize) -> Option<&mut ModelBody> {
        self.0.get_mut(index).map(Arc::make_mut)
    }

    #[must_use]
    pub fn first(&self) -> Option<&ModelBody> {
        self.0.first().map(Arc::as_ref)
    }

    #[must_use]
    pub fn last(&self) -> Option<&ModelBody> {
        self.0.last().map(Arc::as_ref)
    }

    /// The body where there is just one.
    #[must_use]
    pub fn only(&self) -> Option<&ModelBody> {
        match self.0.as_slice() {
            [body] => Some(body),
            _ => None,
        }
    }

    pub fn last_mut(&mut self) -> Option<&mut ModelBody> {
        self.0.last_mut().map(Arc::make_mut)
    }

    pub fn push(&mut self, body: ModelBody) {
        self.0.push(Arc::new(body));
    }

    pub fn pop(&mut self) -> Option<ModelBody> {
        self.0.pop().map(Arc::unwrap_or_clone)
    }

    pub fn insert(&mut self, index: usize, body: ModelBody) {
        self.0.insert(index, Arc::new(body));
    }

    pub fn remove(&mut self, index: usize) -> ModelBody {
        Arc::unwrap_or_clone(self.0.remove(index))
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn truncate(&mut self, len: usize) {
        self.0.truncate(len);
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&ModelBody) -> bool) {
        self.0.retain(|b| keep(b));
    }

    pub fn sort_by_key<K: Ord>(&mut self, mut key: impl FnMut(&ModelBody) -> K) {
        self.0.sort_by_key(|b| key(b));
    }

    /// How many bodies there is room for without growing.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.0.capacity()
    }

    pub fn shrink_to_fit(&mut self) {
        self.0.shrink_to_fit();
    }

    /// The bodies from `at` on, taken out of this list (none where it has no more than `at`).
    #[must_use]
    pub fn split_off(&mut self, at: usize) -> Self {
        Self(self.0.split_off(at.min(self.0.len())))
    }

    /// Puts `bodies` in the place of the one at `index` (at the end where there is none).
    pub fn replace(&mut self, index: usize, bodies: impl IntoIterator<Item = ModelBody>) {
        let mut rest = self.split_off(index);
        self.extend(bodies);
        self.0.extend(rest.0.drain(..).skip(1));
    }

    #[must_use]
    pub fn to_vec(&self) -> Vec<ModelBody> {
        self.iter().cloned().collect()
    }
}

/// For tests, as a `Vec` gives it: library code asks with [`BodyList::get`].
impl std::ops::Index<usize> for BodyList {
    type Output = ModelBody;
    fn index(&self, index: usize) -> &ModelBody {
        &self.0[index]
    }
}

/// For tests, as a `Vec` gives it: library code asks with [`BodyList::get_mut`].
impl std::ops::IndexMut<usize> for BodyList {
    fn index_mut(&mut self, index: usize) -> &mut ModelBody {
        Arc::make_mut(&mut self.0[index])
    }
}

impl From<Vec<ModelBody>> for BodyList {
    fn from(bodies: Vec<ModelBody>) -> Self {
        bodies.into_iter().collect()
    }
}

impl FromIterator<ModelBody> for BodyList {
    fn from_iter<I: IntoIterator<Item = ModelBody>>(bodies: I) -> Self {
        Self(bodies.into_iter().map(Arc::new).collect())
    }
}

impl FromIterator<Arc<ModelBody>> for BodyList {
    fn from_iter<I: IntoIterator<Item = Arc<ModelBody>>>(bodies: I) -> Self {
        Self(bodies.into_iter().collect())
    }
}

impl Extend<ModelBody> for BodyList {
    fn extend<I: IntoIterator<Item = ModelBody>>(&mut self, bodies: I) {
        self.0.extend(bodies.into_iter().map(Arc::new));
    }
}

impl Extend<Arc<ModelBody>> for BodyList {
    fn extend<I: IntoIterator<Item = Arc<ModelBody>>>(&mut self, bodies: I) {
        self.0.extend(bodies);
    }
}

impl<'a> IntoIterator for &'a BodyList {
    type Item = &'a ModelBody;
    type IntoIter = Iter<'a>;
    fn into_iter(self) -> Iter<'a> {
        self.iter()
    }
}

impl<'a> IntoIterator for &'a mut BodyList {
    type Item = &'a mut ModelBody;
    type IntoIter = IterMut<'a>;
    fn into_iter(self) -> IterMut<'a> {
        self.iter_mut()
    }
}

impl IntoIterator for BodyList {
    type Item = ModelBody;
    type IntoIter = IntoIter;
    fn into_iter(self) -> IntoIter {
        self.0.into_iter().map(Arc::unwrap_or_clone)
    }
}
