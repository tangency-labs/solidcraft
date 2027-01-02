//! What an evaluation asks of all the bodies of the model built so far, kept from one feature to the
//! next (#27041).
//!
//! Every feature asks the same few things of the bodies before it: the digest its result is kept
//! under, whether a name is taken and where it stands, how deep the bodies' names go, which
//! components they reach, and once it has replaced a body, whether the solid it left is still in
//! use. Each answer took a walk over every body, and each step of a walk went to a
//! body elsewhere in memory: a design of n bodies paid n such steps, several times over, for each of
//! its features. Here the answers lie in one row for each body, side by side. The rows are brought
//! from state to state by the bodies the two do not share, so a feature pays for the bodies it made
//! or changed and for a run over numbers that are already at hand.
//!
//! Speed #27041 (S6): without it every feature evaluated reads every body before it. Pinned by
//! `speed_27041_an_early_edit_costs_each_feature_a_few_reads`.

use super::{ModelBody, ModelState};
use crate::shared_list::apart_run;
use crate::{BodySlice, naming};
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Weak};

/// The rows of one state's bodies, in their order. See the module documentation.
#[derive(Clone, Debug, Default)]
pub(super) struct Along {
    /// The state they are of. Held weakly: whoever asks holds the states it asks about, and the
    /// bodies of one that is gone are read again.
    of: Weak<ModelState>,
    /// What [`ModelState::digest`] takes of each body.
    digests: Vec<u64>,
    /// A digest of each body's name.
    names: Vec<u64>,
    /// The solid of each.
    solids: Vec<usize>,
    /// The feature that made each.
    makers: Vec<u64>,
    /// How deep each is in the chain of features that named it, 0 for one no feature made.
    depths: Vec<u32>,
    /// The component each is in, and the one the design records for its name.
    components: Vec<[u64; 2]>,
    /// Whether the feature that left the state made or changed it (its lineage is still the
    /// feature's), and whether its bytes were counted.
    marks: Vec<[bool; 2]>,
}

/// What [`Along`] holds of one body.
struct Row {
    digest: u64,
    name: u64,
    solid: usize,
    maker: u64,
    depth: u32,
    components: [u64; 2],
    marks: [bool; 2],
}

/// The digest [`Along`] finds a name by.
fn name_digest(name: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    name.hash(&mut h);
    h.finish()
}

impl Row {
    /// Of `b`, in a design that records the components of the bodies by name in `records`.
    fn of(b: &ModelBody, records: &BTreeMap<String, u64>) -> Self {
        #[cfg(test)]
        super::cost_tests::count_reads(|r| r.along += 1);
        let mut h = std::collections::hash_map::DefaultHasher::new();
        b.name.hash(&mut h);
        (b.key, b.feature, b.component, b.transferred).hash(&mut h);
        let recorded = if b.transferred || records.is_empty() { None } else { records.get(&b.name) };
        Row {
            digest: h.finish(),
            name: name_digest(&b.name),
            solid: b.body.solid_id(),
            maker: b.feature,
            depth: b.names.depth().map_or(0, |d| u32::try_from(d).unwrap_or(u32::MAX)),
            components: [b.component, recorded.copied().unwrap_or(b.component)],
            marks: [!matches!(b.made, crate::lineage::Made::Before), b.bytes > 0],
        }
    }
}

impl Along {
    /// The rows of `state` alone.
    pub(super) fn of(state: &ModelState, records: &BTreeMap<String, u64>) -> Self {
        let mut rows = Self::default();
        rows.bring(<&BodySlice>::default(), &state.bodies, records);
        rows
    }

    /// The rows of `state`, brought from those of the state asked for last. `records` is the
    /// design's [`crate::Document::body_components`]; one that records others starts over
    /// ([`Along::forget`]).
    pub(super) fn at(&mut self, state: &Arc<ModelState>, records: &BTreeMap<String, u64>) -> &Self {
        if !std::ptr::eq(self.of.as_ptr(), Arc::as_ptr(state)) {
            match self.of.upgrade() {
                Some(last) => self.bring(&last.bodies, &state.bodies, records),
                None => *self = Self::of(state, records),
            }
            self.of = Arc::downgrade(state);
        }
        self
    }

    /// Read every body of the next state asked for.
    pub(super) fn forget(&mut self) {
        *self = Self::default();
    }

    /// The row of the body at `at`.
    fn row(&self, at: usize) -> Option<Row> {
        Some(Row {
            digest: *self.digests.get(at)?,
            name: *self.names.get(at)?,
            solid: *self.solids.get(at)?,
            maker: *self.makers.get(at)?,
            depth: *self.depths.get(at)?,
            components: *self.components.get(at)?,
            marks: *self.marks.get(at)?,
        })
    }

    /// Bring the rows, which are `before`'s, to `after`: the rows of the bodies between the run the
    /// two begin with and the run they end with are put in the place of the ones there. Of those
    /// only the bodies `before` does not hold are read: a feature may change a body far from the
    /// one changed before it, and all between the two stay as they were.
    fn bring(&mut self, before: &BodySlice, after: &BodySlice, records: &BTreeMap<String, u64>) {
        let (was, is) = apart_run(before, after);
        if was.is_empty() && is.is_empty() {
            return;
        }
        let held = |i| after.place_in(i, before).and_then(|at| self.row(at));
        let rows: Vec<Row> = is.filter_map(|i| held(i).or_else(|| after.get(i).map(|b| Row::of(b, records)))).collect();
        self.digests.splice(was.clone(), rows.iter().map(|r| r.digest));
        self.names.splice(was.clone(), rows.iter().map(|r| r.name));
        self.solids.splice(was.clone(), rows.iter().map(|r| r.solid));
        self.makers.splice(was.clone(), rows.iter().map(|r| r.maker));
        self.depths.splice(was.clone(), rows.iter().map(|r| r.depth));
        self.components.splice(was.clone(), rows.iter().map(|r| r.components));
        self.marks.splice(was, rows.iter().map(|r| r.marks));
    }

    /// The places of the bodies called `name` among `bodies`, the state's, the first first.
    pub(super) fn places<'a>(&'a self, bodies: &'a BodySlice, name: &'a str) -> impl Iterator<Item = usize> + 'a {
        let digest = name_digest(name);
        let named = move |&(i, n): &(usize, &u64)| *n == digest && bodies.get(i).is_some_and(|b| b.name == name);
        self.names.iter().enumerate().filter(named).map(|(i, _)| i)
    }

    /// The place of the body called `name`, where one body alone has that name.
    pub(super) fn only(&self, bodies: &BodySlice, name: &str) -> Option<usize> {
        let mut places = self.places(bodies, name);
        places.next().filter(|_| places.next().is_none())
    }

    /// Whether a body of the state is solid `id`.
    pub(super) fn holds(&self, id: usize) -> bool {
        self.solids.contains(&id)
    }

    /// Whether one of `after`, the bodies a feature left of `before`, the state's, is solid `id`.
    pub(super) fn solids_after<'a>(&'a self, before: &BodySlice, after: &BodySlice) -> impl Fn(usize) -> bool + 'a {
        let made: Vec<usize> = after.apart_from(before).map(|(_, b)| b.body.solid_id()).collect();
        let gone: Vec<usize> = before.apart_from(after).map(|(i, _)| i).collect();
        #[cfg(test)]
        super::cost_tests::count_reads(|r| r.along += made.len());
        move |id| made.contains(&id) || self.solids.iter().enumerate().any(|(i, solid)| *solid == id && !gone.contains(&i))
    }

    /// Whether one of `bodies`, the state's, is called `name`.
    pub(super) fn has(&self, bodies: &BodySlice, name: &str) -> bool {
        self.places(bodies, name).next().is_some()
    }

    /// What [`ModelState::digest`] takes of the bodies.
    pub(super) fn digests(&self) -> &[u64] {
        &self.digests
    }

    /// Whether a body carries `feature`'s id.
    pub(super) fn made_by(&self, feature: u64) -> bool {
        self.makers.contains(&feature)
    }

    /// [`naming::depth_after`] of the state.
    pub(super) fn depth_after(&self) -> usize {
        self.depths.iter().max().map_or(0, |d| *d as usize) + 1
    }

    /// [`naming::past_limit`] of the state.
    pub(super) fn past_limit(&self) -> bool {
        self.depth_after() >= naming::MAX_DEPTH
    }

    /// The components the bodies are in and those the design records for their names, each once or
    /// more.
    pub(super) fn components(&self) -> impl Iterator<Item = u64> + '_ {
        let mut last = None;
        self.components.iter().filter(move |c| last.replace(**c) != Some(**c)).flatten().copied()
    }

    /// The places of the bodies the feature that left the state made or changed.
    pub(super) fn made(&self) -> impl Iterator<Item = usize> + '_ {
        self.marks.iter().enumerate().filter(|(_, [made, _])| *made).map(|(i, _)| i)
    }

    /// Whether the bytes of every body were counted.
    pub(super) fn counted(&self) -> bool {
        self.marks.iter().all(|[_, counted]| *counted)
    }
}

#[cfg(test)]
mod tests {
    use super::super::cost_tests::reads_in;
    use super::*;
    use crate::lineage::Made;
    use cad_values::Vec3;
    use std::collections::{BTreeSet, HashMap};

    /// Numbers that look random and are the same on every run.
    struct Dice(u64);

    impl Dice {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            usize::try_from(self.0 % n as u64).unwrap()
        }
    }

    /// Bodies of one solid that differ in everything [`Along`] keeps of them. Many share a name.
    fn pool(dice: &mut Dice, n: usize) -> Vec<Arc<ModelBody>> {
        let solid = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let body = |_| {
            let mut b = ModelBody::new(format!("Body{}", dice.below(9)), solid.clone(), dice.below(6) as u64);
            b.key = dice.below(5) as u64;
            b.component = dice.below(4) as u64;
            b.transferred = dice.below(4) == 0;
            if dice.below(3) > 0 {
                b.names.saved_at([0, 3, 17, 398, 399, 400][dice.below(6)]);
            }
            b.made = if dice.below(3) == 0 { Made::Unknown } else { Made::Before };
            b.bytes = 100 * dice.below(2);
            Arc::new(b)
        };
        (0..n).map(body).collect()
    }

    /// Every answer of `rows` is what the bodies of `state`, read one by one, give.
    fn check(rows: &Along, state: &ModelState, records: &BTreeMap<String, u64>, at: &str) {
        let bodies = &state.bodies;
        let which = |is: &dyn Fn(&ModelBody) -> bool| -> Vec<usize> { bodies.iter().enumerate().filter(|(_, b)| is(b)).map(|(i, _)| i).collect() };
        for name in (0..10).map(|k| format!("Body{k}")) {
            let places = which(&|b| b.name == name);
            assert_eq!(rows.places(bodies, &name).collect::<Vec<_>>(), places, "{at}: {name}");
            assert_eq!(rows.only(bodies, &name), places.first().copied().filter(|_| places.len() == 1), "{at}: {name}");
            assert_eq!(rows.has(bodies, &name), !places.is_empty(), "{at}: {name}");
        }
        for feature in 0..7 {
            assert_eq!(rows.made_by(feature), bodies.iter().any(|b| b.feature == feature), "{at}: feature {feature}");
        }
        assert_eq!((rows.depth_after(), rows.past_limit()), (naming::depth_after(state), naming::past_limit(state)), "{at}: depth");
        let recorded = bodies.iter().filter(|b| !b.transferred).filter_map(|b| records.get(&b.name).copied());
        let components: BTreeSet<u64> = bodies.iter().map(|b| b.component).chain(recorded).collect();
        assert_eq!(rows.components().collect::<BTreeSet<_>>(), components, "{at}: components");
        assert_eq!(rows.made().collect::<Vec<_>>(), which(&|b| !matches!(b.made, Made::Before)), "{at}: made by the last feature");
        assert_eq!(rows.counted(), bodies.iter().all(|b| b.bytes > 0), "{at}: bytes counted");
    }

    /// The rows brought from one state to the next give what the bodies of that state give, whatever
    /// the one before it was (#27041). Each of 400 random steps adds, drops, repeats, swaps or
    /// replaces bodies, goes back to an earlier state, or asks after the state before is gone; bodies
    /// share names, and the design records a component for some of them. Two states have one digest
    /// only where all that later features read of their bodies is the same.
    #[test]
    fn rows_brought_from_state_to_state_give_what_the_bodies_give() {
        let mut dice = Dice(0x2545_f491_4f6c_dd1d);
        let pool = pool(&mut dice, 60);
        let records: BTreeMap<String, u64> = [("Body1", 7), ("Body2", 0), ("Body5", 8)].map(|(n, c)| (n.to_owned(), c)).into();
        let mut rows = Along::default();
        let mut states: Vec<Arc<ModelState>> = vec![Arc::default()];
        let mut read: HashMap<u64, Vec<(String, u64, u64, u64, bool)>> = HashMap::new();
        for step in 0..400 {
            let from = if dice.below(3) > 0 { states.len() - 1 } else { dice.below(states.len()) };
            let mut next = (*states[from]).clone();
            for _ in 0..dice.below(5) {
                let (len, body) = (next.bodies.len(), &pool[dice.below(pool.len())]);
                match dice.below(6) {
                    0 if len > 0 => drop(next.bodies.remove(dice.below(len))),
                    1 if len > 1 => next.bodies.swap(dice.below(len), dice.below(len)),
                    2 if len > 0 => next.bodies.set_shared(dice.below(len), body.clone()),
                    3 => next.bodies.truncate(dice.below(len + 1)),
                    _ => next.bodies.push_shared(body.clone()),
                }
            }
            states.push(Arc::new(next));
            if dice.below(8) == 0 {
                // the state asked for last may be gone
                states.drain(..states.len() - 1);
            }
            let state = states.last().unwrap();
            let at = format!("step {step}, {} bodies", state.bodies.len());
            let rows = rows.at(state, &records);
            check(rows, state, &records, &at);
            let digest = state.digest_along(rows);
            assert_eq!(digest, state.digest_along(&Along::of(state, &records)), "{at}: digest");
            let list: Vec<_> = state.bodies.iter().map(|b| (b.name.clone(), b.key, b.feature, b.component, b.transferred)).collect();
            assert_eq!(read.entry(digest).or_insert_with(|| list.clone()), &list, "{at}: one digest for two lists of bodies");
        }
        assert!(read.len() > 100, "{} lists of bodies", read.len());
    }

    /// A state costs the bodies it does not share with the one asked for last, however many it has
    /// (#27041): in a design of 500 bodies, one for a body added, changed or put back, none for a body
    /// taken out or for the state asked for again. Read whole, each state is 500 bodies.
    #[test]
    fn a_state_costs_the_bodies_it_does_not_share_with_the_one_before() {
        let pool = pool(&mut Dice(0x9e37_79b9_7f4a_7c15), 502);
        let records = BTreeMap::new();
        let mut state = ModelState::default();
        pool[..500].iter().for_each(|b| state.bodies.push_shared(b.clone()));
        let base = Arc::new(state);
        let with = |change: &dyn Fn(&mut ModelState)| {
            let mut state = (*base).clone();
            change(&mut state);
            Arc::new(state)
        };
        let added = with(&|s| s.bodies.push_shared(pool[500].clone()));
        let changed = with(&|s| s.bodies.set_shared(250, pool[501].clone()));
        let without = with(&|s| drop(s.bodies.remove(100)));
        let mut rows = Along::default();
        let mut cost = |state: &Arc<ModelState>| {
            let read = reads_in(|| assert_eq!(rows.at(state, &records).digests().len(), state.bodies.len())).along;
            check(&rows, state, &records, "after the count");
            read
        };
        let costs = [&base, &added, &added, &base, &changed, &base, &without, &base].map(&mut cost);
        assert_eq!(costs, [500, 1, 0, 0, 1, 1, 0, 1]);
    }
}
