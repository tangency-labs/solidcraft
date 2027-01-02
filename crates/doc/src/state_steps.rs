//! What each state of a model has that the one before it lacks, kept from one command to the next.
//!
//! The state after a feature holds every body of the design, nearly all of them as the state
//! before it had them. Work that follows the timeline needs only what each step changed. That is
//! a fact about the two states alone, and is kept: going over every body of every state made each
//! command cost features x bodies (#24011).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};

use super::{Model, ModelBody, ModelState, SolvedSketch};

/// Something read from two states that follow each other.
pub(super) trait Step: Default {
    /// Of `after`, with `before` the state before it, none before the first. The default is the
    /// step of a feature that left the state as it was.
    fn between(before: Option<&ModelState>, after: &ModelState) -> Self;
}

/// Two states, not kept alive by this. While they are named here a state is never changed in
/// place (`Arc::make_mut` moves it out first) and no other takes its address.
#[derive(Debug)]
struct Pair<T> {
    _before: Option<Weak<ModelState>>,
    _after: Weak<ModelState>,
    step: Arc<T>,
}

/// The steps last read, for the next time. Shared by a model's copies.
#[derive(Debug)]
pub(super) struct Steps<T>(Arc<Mutex<HashMap<(usize, usize), Pair<T>>>>);

impl<T> Clone for Steps<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Default for Steps<T> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

impl<T: Step> Steps<T> {
    /// The step of each of `states`, which follow each other. The steps beside a state in
    /// `changing` ([`Model::states_changing_in_place`]) are worked out and not kept.
    pub(super) fn of<'a>(&self, states: impl Iterator<Item = &'a Arc<ModelState>>, changing: &[usize]) -> Vec<Arc<T>> {
        let mut kept = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut used = HashSet::new();
        let mut before: Option<&Arc<ModelState>> = None;
        let steps = states
            .map(|after| {
                if before.is_some_and(|b| Arc::ptr_eq(b, after)) {
                    return Arc::default();
                }
                let key = (before.map_or(0, |b| Arc::as_ptr(b) as usize), Arc::as_ptr(after) as usize);
                let old = before.replace(after);
                let step = || {
                    #[cfg(test)]
                    super::cost_tests::count(|c| c.step_body_walks += old.map_or(0, |b| b.bodies.len()) + after.bodies.len());
                    Arc::new(T::between(old.map(|b| &**b), after))
                };
                if changing.contains(&key.0) || changing.contains(&key.1) {
                    return step();
                }
                used.insert(key);
                let pair = kept.entry(key).or_insert_with(|| Pair { _before: old.map(Arc::downgrade), _after: Arc::downgrade(after), step: step() });
                Arc::clone(&pair.step)
            })
            .collect();
        // A copy of the model may have other states: only a pile of old ones is let go.
        if kept.len() > used.len().saturating_mul(2).saturating_add(64) {
            kept.retain(|key, _| used.contains(key));
        }
        steps
    }
}

/// What [`super::StepEvaluationLedger`] has to look at in a state, as positions in its lists: all
/// the states' steps together are everything the states hold.
#[derive(Debug, Default)]
pub(super) struct Added {
    bodies: Vec<usize>,
    sketches: Vec<usize>,
}

impl Added {
    pub(super) fn bodies<'a>(&'a self, of: &'a ModelState) -> impl Iterator<Item = &'a ModelBody> {
        self.bodies.iter().filter_map(|&i| of.bodies.get(i))
    }

    pub(super) fn sketches<'a>(&'a self, of: &'a ModelState) -> impl Iterator<Item = &'a Arc<SolvedSketch>> {
        self.sketches.iter().filter_map(|&i| of.sketches.get(i))
    }
}

impl Step for Added {
    fn between(before: Option<&ModelState>, after: &ModelState) -> Self {
        // The states share the bodies a feature left alone (#27041), so a body `before` does not hold
        // at that address is one the ledger has to read. Addresses, of things both states hold while
        // they are compared.
        let held = |b: &ModelBody| std::ptr::from_ref(b);
        let bodies: HashSet<_> = before.iter().flat_map(|s| &s.bodies).map(held).collect();
        let sketches: HashSet<_> = before.iter().flat_map(|s| &s.sketches).map(Arc::as_ptr).collect();
        Self {
            bodies: after.bodies.iter().enumerate().filter(|(_, b)| !bodies.contains(&held(b))).map(|(i, _)| i).collect(),
            sketches: after.sketches.iter().enumerate().filter(|(_, s)| !sketches.contains(&Arc::as_ptr(s))).map(|(i, _)| i).collect(),
        }
    }
}

/// What a feature did to the bodies, by name.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct BodyStep {
    /// The names that were there before and are gone.
    pub gone: Vec<String>,
    /// The bodies, by position in the state after the feature, that no body of that name was
    /// before: changed, made by another feature, or new.
    pub changed: Vec<usize>,
}

/// The most bodies two states may not share for [`BodyStep`] to look up each of them in the whole
/// state rather than make an index of it.
const FEW_APART: usize = 16;

impl Step for BodyStep {
    fn between(before: Option<&ModelState>, after: &ModelState) -> Self {
        // A body both states share passed, and so the few others say what the feature did.
        if let Some(before) = before {
            let was: Vec<&ModelBody> = before.bodies.apart_from(&after.bodies).map(|(_, b)| b).collect();
            let now: Vec<(usize, &ModelBody)> = after.bodies.apart_from(&before.bodies).collect();
            if was.len() + now.len() <= FEW_APART {
                let same = |o: &ModelBody, b: &ModelBody| o.feature == b.feature && o.name == b.name && o.body.same(&b.body);
                let passed = |b: &ModelBody| was.iter().any(|o| same(o, b)) || before.bodies.iter().any(|o| same(o, b));
                let stays = |o: &ModelBody| now.iter().any(|(_, b)| b.name == o.name) || after.bodies.iter().any(|b| b.name == o.name);
                let gone: HashSet<&str> = was.iter().filter(|o| !stays(o)).map(|o| o.name.as_str()).collect();
                return Self {
                    gone: gone.into_iter().map(str::to_string).collect(),
                    changed: now.iter().filter(|(_, b)| !passed(b)).map(|(i, _)| *i).collect(),
                };
            }
        }
        #[cfg(test)]
        INDEXED.with(|n| n.set(n.get() + 1));
        let mut old: HashMap<&str, Vec<&ModelBody>> = HashMap::new();
        for b in before.iter().flat_map(|s| &s.bodies) {
            old.entry(&b.name).or_default().push(b);
        }
        let passed = |b: &ModelBody| old.get(b.name.as_str()).is_some_and(|o| o.iter().any(|o| o.body.same(&b.body) && o.feature == b.feature));
        let changed = after.bodies.iter().enumerate().filter(|(_, b)| !passed(b)).map(|(i, _)| i).collect();
        for b in &after.bodies {
            old.remove(b.name.as_str());
        }
        Self { gone: old.into_keys().map(str::to_string).collect(), changed }
    }
}

#[cfg(test)]
thread_local! {
    /// How many steps made an index of every body of the state before them.
    pub(super) static INDEXED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Model {
    /// What each feature of `results` did to the bodies, in their order. Only steps that are new
    /// since the last time are worked out.
    pub fn body_steps(&self) -> Vec<Arc<BodyStep>> {
        self.body_steps.of(self.results.iter().map(|r| &r.state), &self.states_changing_in_place())
    }

    /// The states, by address, that the frames of a drag change in place: the dragged sketch's
    /// own and the last one ([`Model::show_live_sketch`]). A `Weak` to one would have the next
    /// frame move it out instead.
    pub(super) fn states_changing_in_place(&self) -> Vec<usize> {
        let dragged = self.results.iter().find(|r| r.stale);
        let shown = self.results.iter().rev().find(|r| !r.skipped).filter(|r| r.stale);
        dragged.into_iter().chain(shown).map(|r| Arc::as_ptr(&r.state) as usize).collect()
    }
}
