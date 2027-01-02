//! Write stamps on a [`super::Brep`]'s fields (not upstream).
//!
//! Every field of a B-rep is a [`Stamped`] value: reads go through `Deref`, and every
//! mutable access (`DerefMut`: a `*_mut` accessor, an arena insert, a list push, a
//! whole-value assignment through `*`) counts as a write. The fields of one B-rep
//! value share an [`Origin`]: a fresh allocation made when the value is (`Default`, or
//! the B-rep's copy), compared by address, as the B-rep's progress and removal tags are.
//! A [`Stamp`] keeps its origin alive, so the address cannot be reused while a reading is
//! held. Two equal stamps therefore name the same field of the same value with no
//! mutable access between them, with no global state. The B-rep check uses this to tell
//! that a pass left the body as it found it ([`super::Brep::write_stamps`]).
//!
//! A stamp is conservative: a mutable access that changes nothing still counts. Interior
//! caches that geometry fills through `&self` are not writes; they never change a result.
//!
//! A write that only fills a cache of a value that was empty ([`Stamped::fill`]) counts as a
//! write too, and is told apart for a reader that does not depend on the cache
//! ([`Origin::fills`]). The shared origin counts them, once for the B-rep: a word more in each
//! field would make every [`super::Brep`] hundreds of bytes larger.
//!
//! A [`WriteLog`] notes the items an arena's accessors write; the arena's stamp tells
//! whether it saw every write.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// The identity of one B-rep value, shared by its fields: an allocation of its own,
/// compared by address. It holds how many writes of those fields only filled an empty cache
/// ([`Stamped::fill`]).
#[derive(Debug, Clone)]
pub(crate) struct Origin(Arc<AtomicU64>);

impl Origin {
    /// An origin no other live value has.
    pub(crate) fn new() -> Self {
        Self(Arc::new(AtomicU64::new(0)))
    }

    /// How many writes of the value's fields only filled an empty cache ([`Stamped::fill`]).
    /// The count needs no ordering: a fill has the B-rep to itself (`&mut`).
    pub(crate) fn fills(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

impl PartialEq for Origin {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Origin {}

/// Which value a [`Stamped`] is and how many mutable accesses it has had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stamp {
    origin: Origin,
    writes: u64,
}

/// A value that counts its mutable accesses (see the module docs).
pub(crate) struct Stamped<T> {
    value: T,
    origin: Origin,
    writes: u64,
}

impl<T> Stamped<T> {
    /// `value` under `origin`, with no writes yet.
    pub(crate) fn new(value: T, origin: &Origin) -> Self {
        Self {
            value,
            origin: origin.clone(),
            writes: 0,
        }
    }

    /// The value, for `const` readers (`Deref` is not `const`).
    pub(crate) const fn inner(&self) -> &T {
        &self.value
    }

    /// The identity of the B-rep value the field belongs to ([`Origin`]): the same for as long
    /// as that value lives, whatever is written to it.
    pub(crate) fn origin(&self) -> &Origin {
        &self.origin
    }

    /// How many mutable accesses this field has had (paired with the B-rep's shared [`Origin`]).
    pub(crate) const fn writes(&self) -> u64 {
        self.writes
    }

    /// Mutable access of a caller that only fills a cache which was empty: a write, as
    /// `deref_mut`, that [`Origin::fills`] counts too, for a reader to whom an empty cache and
    /// a filled one are the same.
    pub(crate) fn fill(&mut self) -> &mut T {
        self.origin.0.fetch_add(1, Ordering::Relaxed);
        self
    }

    /// The value's stamp now.
    pub(crate) fn stamp(&self) -> Stamp {
        Stamp {
            origin: self.origin.clone(),
            writes: self.writes,
        }
    }
}

impl<T> core::ops::Deref for Stamped<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T> core::ops::DerefMut for Stamped<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.writes = self.writes.wrapping_add(1);
        &mut self.value
    }
}

impl<T: core::fmt::Debug> core::fmt::Debug for Stamped<T> {
    /// The value alone, as without the stamp.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.value.fmt(f)
    }
}

/// The ids of the items written through one stamped arena since a stamp of it: each
/// mutable access noted with the one item it reaches. The arena's stamp proves the log
/// whole: when it has moved by exactly the writes noted, no other access wrote.
#[derive(Debug)]
pub(crate) struct WriteLog<I> {
    since: Stamp,
    writes: u64,
    ids: Vec<I>,
    /// More distinct ids than the arena has slots were noted (ids of no item): `ids` was
    /// dropped and the log proves nothing.
    lost: bool,
}

impl<I: Copy + Ord> WriteLog<I> {
    /// An empty log from `since`, the arena's stamp now.
    pub(crate) fn new(since: Stamp) -> Self {
        Self {
            since,
            writes: 0,
            ids: Vec::new(),
            lost: false,
        }
    }

    /// Notes one mutable access of the arena, reaching item `id` at most. `slots`, the
    /// arena's slot count, bounds the ids kept: past twice that, repeats are dropped.
    pub(crate) fn note(&mut self, id: I, slots: usize) {
        self.writes = self.writes.wrapping_add(1);
        if self.lost || self.ids.last() == Some(&id) {
            return;
        }
        self.ids.push(id);
        let bound = slots.saturating_add(64);
        if self.ids.len() > bound.saturating_mul(2) {
            self.ids.sort_unstable();
            self.ids.dedup();
            if self.ids.len() > bound {
                self.lost = true;
                self.ids = Vec::new();
            }
        }
    }

    /// The ids written, ascending and once each, when `now` (the arena's stamp) shows that
    /// the log noted every write since it began; `None` otherwise.
    pub(crate) fn written(&self, now: &Stamp) -> Option<Vec<I>> {
        let whole = !self.lost
            && now.origin == self.since.origin
            && now.writes.wrapping_sub(self.since.writes) == self.writes;
        whole.then(|| {
            let mut ids = self.ids.clone();
            ids.sort_unstable();
            ids.dedup();
            ids
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filled_cache_moves_the_stamp_but_not_the_count_without_fills() {
        let but_fills = |v: &Stamped<Vec<i32>>| v.writes() - v.origin().fills();
        let mut v = Stamped::new(vec![1, 2], &Origin::new());
        v.push(3);
        let (stamp, before) = (v.stamp(), but_fills(&v));
        v.fill().push(4);
        assert_eq!(*v, [1, 2, 3, 4]);
        assert_ne!(v.stamp(), stamp);
        assert_eq!(but_fills(&v), before);
        v.push(5);
        assert_ne!(but_fills(&v), before);
    }

    /// A B-rep has more than thirty stamped fields, and callers keep B-reps by value: a field
    /// carries its origin and its count of writes, and nothing more.
    #[test]
    fn a_stamp_adds_two_words_to_a_field() {
        assert_eq!(
            size_of::<Stamped<u64>>(),
            size_of::<u64>() + size_of::<Arc<()>>() + size_of::<u64>()
        );
    }

    #[test]
    fn a_read_keeps_the_stamp_and_a_mutable_access_moves_it() {
        let mut v = Stamped::new(vec![1, 2], &Origin::new());
        let before = v.stamp();
        assert_eq!(v.len(), 2);
        assert_eq!(v.stamp(), before);
        v.push(3);
        assert_ne!(v.stamp(), before);
        let after = v.stamp();
        // a mutable access that changes nothing still counts
        let _ = v.first_mut();
        assert_ne!(v.stamp(), after);
    }

    #[test]
    fn values_of_other_origins_never_share_a_stamp() {
        let (one, other) = (Origin::new(), Origin::new());
        assert_ne!(one, other);
        assert_eq!(one, one.clone());
        let mut a = Stamped::new(0_u32, &one);
        let mut c = Stamped::new(0_u32, &other);
        assert_ne!(a.stamp(), c.stamp());
        // a value put in place of another, even with as many writes, is told apart
        *a = 1;
        *c = 1;
        assert_ne!(a.stamp(), c.stamp());
        let a_stamp = a.stamp();
        core::mem::swap(&mut a, &mut c);
        assert_ne!(a.stamp(), a_stamp);
        // a reading keeps its origin alive, so a later origin cannot take its address
        drop((a, c, one));
        assert_ne!(Stamped::new(1_u32, &Origin::new()).stamp(), a_stamp);
    }

    #[test]
    fn debug_shows_the_value_alone() {
        assert_eq!(
            format!("{:?}", Stamped::new(vec![1], &Origin::new())),
            "[1]"
        );
    }
}
