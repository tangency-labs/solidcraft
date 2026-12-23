//! Bodies that leave the model let go of their kernel forms (#19629).
//!
//! The evaluation cache keeps the results of earlier evaluations so that a value set back finds
//! its result again, and counts each body by its record. A body's kernel forms (the SMLib form
//! its operations work on and the solidcore-ops form its faces are measured on) are several
//! times its record once operations have measured and checked it, and the cache does not count
//! them: every result kept held those forms too, so a session that tried many parameter values
//! held several times what the cache's budget allows. The record gives each form again on its
//! next use, so a body that is no longer in the model keeps only its record.
//!
//! A design's states are evaluated by its session's model and by that model's copies (previews,
//! trials, work done ahead on another thread), which share one cache. Every evaluation notes
//! the bodies of the states it starts from and ends with there ([`Model::note_states`]), by
//! their forms and not by their states: the cache keeps a body in what a feature changed
//! (`Change`) long after the state it was noted in is gone. The session's own model then lets
//! go of the forms of the noted bodies it does not hold ([`Model::release_left`]).
//!
//! What a timeline's states hold is read along the timeline (#27041). A feature leaves every body
//! it does not touch where it was, shared with the state before it, so a state is looked at only
//! for the bodies it does not share with that one ([`apart`]): a design of n features and n bodies
//! costs as many looks as its features made or changed bodies, not n for each of its n states.
//!
//! Speed #27041 (S5): without it every evaluation looks at every body of every state. Pinned by
//! `speed_27041_an_early_edit_costs_each_feature_a_few_reads`.

use super::{Addresses, ByAddress, FeatureResult, Model, ModelBody, ModelState, kernel};
use std::collections::hash_map::Entry;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

/// The bodies of `state` that `last` does not hold at the same place: all of them without a `last`.
pub(super) fn apart<'a>(state: &'a ModelState, last: Option<&'a ModelState>) -> impl Iterator<Item = &'a ModelBody> {
    let before = last.map(|last| &*last.bodies).unwrap_or_default();
    state.bodies.apart_from(before).map(|(_, body)| body)
}

/// The bodies of the states evaluated in a cache, to let go of their forms.
#[derive(Debug, Default)]
pub(super) struct Noted {
    /// The states looked at, by address. Held weakly, which keeps a state's address its own:
    /// a state seen again is not looked at again.
    states: ByAddress<Weak<ModelState>>,
    /// The forms of their bodies, by solid ([`kernel::Body::solid_id`]). They stay noted while
    /// the body lives anywhere, so one that is used again after its forms went is let go again.
    forms: ByAddress<kernel::KernelForms>,
    /// A state was noted since forms were last let go, and the solids noted since.
    fresh: bool,
    new: Vec<usize>,
    /// Counted up by a noted body that keeps a form after it was let go
    /// ([`kernel::KernelForms::tell`]), and its value when forms were last let go: more since
    /// means a body off the model is in use again.
    made_again: Arc<AtomicU64>,
    made_again_seen: u64,
    /// The solids the session's model held when forms were last let go, and the states it held
    /// them in. Kept here and not in the model: a model adopted from a copy, or put back from an
    /// earlier one, is compared with what the session held, not with what that model once held.
    held: Addresses,
    held_in: Vec<usize>,
    /// The states and solids noted after the last sweep of those that are gone.
    swept_at: usize,
}

impl Noted {
    /// Notes `body` and the earlier bodies its rounds were made on.
    fn note_body(&mut self, body: &kernel::Body) {
        let mut cur = Some(body);
        while let Some(b) = cur {
            let id = b.solid_id();
            // Another body can have the address of one that is gone, or going.
            if self.forms.get(&id).is_none_or(|noted| !noted.of(b)) {
                let forms = b.kernel_forms();
                forms.tell(&self.made_again);
                self.forms.insert(id, forms);
                self.new.push(id);
            }
            cur = b.rounds().map(|(earlier, _, _)| earlier);
        }
    }

    /// Notes what the last features and section views that cut `b` left of it, which it keeps
    /// ([`ModelBody::cut`], [`ModelBody::section`]).
    fn note_left(&mut self, b: &ModelBody) {
        if let Ok(cuts) = b.cuts.try_lock() {
            cuts.iter().filter_map(|cut| cut.left.as_ref()).for_each(|left| self.note_body(&left.body));
        }
        if let Ok(sections) = b.sections.try_lock() {
            sections.iter().filter_map(|(_, section)| section.as_ref()).for_each(|section| self.note_body(&section.body));
        }
    }

    /// Notes what `state` holds that `last`, the state before it, does not, and what its feature
    /// left of the bodies it took the place of; whether it was not noted before. The states its
    /// bodies take their names from are added to `earlier`.
    fn note_state(&mut self, state: &Arc<ModelState>, last: Option<&ModelState>, earlier: &mut Vec<Arc<ModelState>>) -> bool {
        let Entry::Vacant(new) = self.states.entry(Arc::as_ptr(state) as usize) else { return false };
        new.insert(Arc::downgrade(state));
        self.fresh = true;
        for b in apart(state, last) {
            #[cfg(test)]
            super::cost_tests::count_reads(|r| r.noted += 1);
            self.note_body(&b.body);
            self.note_left(b);
            let copy = b.names.copy_source();
            if let Some(copy) = copy {
                self.note_body(&copy.body);
            }
            let origins = [b.names.origin_before(), copy.and_then(|copy| copy.names.origin_before())];
            let unseen = |before: &&Arc<ModelState>| !self.states.contains_key(&(Arc::as_ptr(before) as usize));
            earlier.extend(origins.into_iter().flatten().filter(unseen).cloned());
        }
        for replaced in last.into_iter().flat_map(|last| apart(last, Some(state))) {
            self.note_left(replaced);
        }
        true
    }

    /// Notes `states`, given in the order of the timeline, and the states their bodies take their
    /// names from.
    fn note<'a>(&mut self, states: impl Iterator<Item = &'a Arc<ModelState>>) {
        let mut earlier = Vec::new();
        let (mut last, mut newest): (Option<&ModelState>, Option<&ModelState>) = (None, None);
        for state in states {
            if self.note_state(state, last, &mut earlier) {
                newest = Some(state);
            }
            last = Some(state);
        }
        // A section view cuts a body at any time, and so does a feature that then fails: the body
        // stays where it is, and what was left of it is noted with the next state that holds it.
        newest.into_iter().flat_map(|newest| newest.bodies.iter()).for_each(|b| self.note_left(b));
        let mut last: Option<Arc<ModelState>> = None;
        while let Some(state) = earlier.pop() {
            self.note_state(&state, last.as_deref(), &mut earlier);
            last = Some(state);
        }
        // Copies evaluate many times between two releases: what is gone since goes here, once
        // what is noted has doubled.
        if self.states.len() + self.forms.len() > self.swept_at.saturating_mul(2).max(1024) {
            self.states.retain(|_, state| state.strong_count() > 0);
            self.forms.retain(|_, forms| !forms.gone());
            self.new.retain(|id| self.forms.contains_key(id));
            self.swept_at = self.states.len() + self.forms.len();
        }
    }

    /// Whether forms may be kept that are to go: the model holds other states than when they were
    /// last let go (`held_in`), a state was noted since, or a body that let its forms go made one
    /// again.
    fn due(&mut self, held_in: Vec<usize>) -> bool {
        let moved = self.held_in != held_in;
        self.held_in = held_in;
        std::mem::take(&mut self.fresh) | moved | (self.made_again_seen != self.made_again.load(Ordering::Acquire))
    }

    /// The forms of the noted bodies to let go, now that the model holds the solids `held`: of the
    /// solids noted since the last time and of those it held then. The others let their forms go
    /// before, so they are looked at only when one of them made a form again.
    fn left(&mut self, held: Addresses) -> Vec<kernel::KernelForms> {
        let made_again = self.made_again.load(Ordering::Acquire);
        let again = std::mem::replace(&mut self.made_again_seen, made_again) != made_again;
        let new = std::mem::take(&mut self.new);
        let before = std::mem::replace(&mut self.held, held);
        let left: Vec<usize> = if again { self.forms.keys().copied().collect() } else { new.into_iter().chain(before).collect() };
        let left = left.into_iter().filter(|id| !self.held.contains(id));
        left.filter_map(|id| self.forms.get(&id).cloned()).collect()
    }
}

/// How many times each thing is held, by its address.
#[derive(Clone, Debug, Default)]
pub(super) struct Counts(ByAddress<u32>);

impl Counts {
    /// Counts `id` once more; whether nothing held it.
    fn add(&mut self, id: usize) -> bool {
        let n = self.0.entry(id).or_default();
        *n += 1;
        *n == 1
    }

    /// Counts `id` once less; whether nothing holds it now.
    fn take(&mut self, id: usize) -> bool {
        let Entry::Occupied(mut n) = self.0.entry(id) else { return false };
        *n.get_mut() -= 1;
        let last = *n.get() == 0;
        if last {
            n.remove();
        }
        last
    }

    /// `id` is held.
    pub(super) fn holds(&self, id: usize) -> bool {
        self.0.contains_key(&id)
    }
}

/// What the states of a timeline hold, kept from one count to the next (#27041). A state is counted
/// for the bodies it does not share with the state before it ([`apart`]), whose own are counted
/// with that one, so a thing is held while the count of some state has it. The states at the front
/// that are the same as last time stay counted; what follows them is counted again.
///
/// It costs a weak handle for each state and 8 bytes for each body a state does not share, plus
/// one count for each thing held.
#[derive(Clone, Debug, Default)]
struct Timeline {
    /// The states counted, each with where what it was counted for ends in `ids`. Held weakly,
    /// which keeps a state's address its own while it is counted.
    states: Vec<(Weak<ModelState>, usize)>,
    ids: Vec<usize>,
    /// What the stale states read last time hold.
    passing: Vec<usize>,
    counts: Counts,
}

impl Timeline {
    /// Counts exactly what `states` hold, given in the order of the timeline, each with whether it
    /// is stale; `read` gives what one body holds. `turned` is told each thing whose being held
    /// changed, each time it did. Gives how many states were read for it.
    ///
    /// A stale state ([`Model::show_live_sketch`]) not counted already is read every time and is
    /// not held weakly: each live frame swaps it in place, which a weak handle would turn into a
    /// move.
    fn count<'a>(
        &mut self,
        states: impl IntoIterator<Item = (&'a Arc<ModelState>, bool)>,
        mut read: impl FnMut(&ModelBody, &mut dyn FnMut(usize)),
        mut turned: impl FnMut(usize),
    ) -> usize {
        let (mut last, mut same) = (None::<&Arc<ModelState>>, 0);
        let (mut joined, mut stale): (Vec<&Arc<ModelState>>, Vec<&Arc<ModelState>>) = Default::default();
        for (state, passing) in states {
            if joined.is_empty() && self.states.get(same).is_some_and(|(counted, _)| std::ptr::eq(counted.as_ptr(), Arc::as_ptr(state))) {
                (last, same) = (Some(state), same + 1);
            } else if passing {
                stale.push(state);
            } else {
                joined.push(state);
            }
        }
        self.states.truncate(same);
        let kept = self.states.last().map_or(0, |(_, end)| *end);
        for id in self.passing.drain(..).chain(self.ids.drain(kept..)) {
            if self.counts.take(id) {
                turned(id);
            }
        }
        let states_read = joined.len() + stale.len();
        let mut add = |ids: &mut Vec<usize>, state: &'a Arc<ModelState>| {
            for b in apart(state, last.replace(state).map(|last| &**last)) {
                read(b, &mut |id| {
                    ids.push(id);
                    if self.counts.add(id) {
                        turned(id);
                    }
                });
            }
        };
        for state in joined {
            add(&mut self.ids, state);
            self.states.push((Arc::downgrade(state), self.ids.len()));
        }
        for state in stale {
            add(&mut self.passing, state);
        }
        states_read
    }
}

/// The solids held by the states an evaluation starts from (the model's results and those
/// rolled behind the marker), kept from one evaluation to the next: letting go of a superseded
/// body's forms costs the states that changed, not every body of every state (#27041).
#[derive(Clone, Debug, Default)]
pub(super) struct HeldSolids(Timeline);

impl HeldSolids {
    /// Counts exactly the solids of `states`, given in the order of the timeline.
    pub(super) fn sync<'a>(&mut self, states: impl IntoIterator<Item = &'a Arc<ModelState>>) {
        let _read = self.0.count(states.into_iter().map(|state| (state, false)), |b, held| held(b.body.solid_id()), |_| ());
        #[cfg(test)]
        super::cost_tests::count(|c| c.held_states_read += _read);
    }

    /// A counted state holds solid `id`.
    pub(super) fn holds(&self, id: usize) -> bool {
        self.0.counts.holds(id)
    }
}

/// The solids one state holds, brought from state to state by the bodies the two do not share: a
/// pass over a timeline asks after every feature what the state built so far holds.
#[derive(Default)]
pub(super) struct StateSolids {
    of: Option<Arc<ModelState>>,
    counts: Counts,
}

impl StateSolids {
    /// The solids `state` holds.
    pub(super) fn at(&mut self, state: &Arc<ModelState>) -> &Counts {
        let last = self.of.replace(state.clone());
        for b in apart(state, last.as_deref()) {
            #[cfg(test)]
            super::cost_tests::count_reads(|r| r.built += 1);
            self.counts.add(b.body.solid_id());
        }
        for b in last.iter().flat_map(|last| apart(last, Some(state))) {
            self.counts.take(b.body.solid_id());
        }
        &self.counts
    }
}

/// The display units ([`super::placed_mesh::DisplayUnit::id`]) the states of the session's model
/// hold, counted as [`HeldSolids`] counts solids: charging the cache for the meshes only it keeps
/// ([`Model::charge_display`]) reads the bodies that joined the model since the last charge, not
/// every body of every state (#34467).
#[derive(Debug, Default)]
pub(super) struct HeldDisplay(Timeline);

impl HeldDisplay {
    /// Counts exactly the units of `states`, given in the order of the timeline, each with whether
    /// it is stale. Gives the units that joined or left them since the last count.
    pub(super) fn sync<'a>(&mut self, states: impl IntoIterator<Item = (&'a Arc<ModelState>, bool)>) -> Addresses {
        let mut moved = Addresses::default();
        let read = |b: &ModelBody, held: &mut dyn FnMut(usize)| {
            #[cfg(test)]
            super::cost_tests::count(|c| c.release_display_bodies_read += 1);
            b.display_held_ids(held);
        };
        // A unit that left and came back, or the reverse, is where it was.
        self.0.count(states, read, |id| {
            if !moved.remove(&id) {
                moved.insert(id);
            }
        });
        moved
    }

    /// A counted state holds unit `id`.
    pub(super) fn holds(&self, id: usize) -> bool {
        self.0.counts.holds(id)
    }
}

#[cfg(test)]
impl Model {
    /// The live states [`HeldSolids`] holds weakly, by address, and those of them the cache's
    /// noted states ([`Noted`]) do not hold weakly too.
    pub(super) fn held_states_not_noted(&self) -> (usize, Vec<usize>) {
        let counted = self.held_solids.0.states.iter().map(|(w, _)| w);
        let live: Vec<(usize, &Weak<ModelState>)> = counted.filter(|w| w.strong_count() > 0).map(|w| (w.as_ptr() as usize, w)).collect();
        let Ok(cache) = self.cache.lock() else { return (live.len(), live.iter().map(|(addr, _)| *addr).collect()) };
        let missing = live.iter().filter(|(addr, w)| !cache.noted.states.get(addr).is_some_and(|n| n.ptr_eq(w))).map(|(addr, _)| *addr).collect();
        (live.len(), missing)
    }
}

impl Model {
    /// Every state this model holds: after every feature, and of the features the history marker
    /// hides ([`Model::rolled_results`]).
    pub(super) fn all_states(&self) -> impl Iterator<Item = &Arc<ModelState>> {
        self.results.iter().chain(self.rolled()).map(|r| &r.state)
    }

    /// The results of the features the history marker hides ([`Model::rolled_results`]). These and
    /// the ones before them are in the order of the timeline, along which their states share what
    /// they hold: every hidden feature has a row in the results.
    pub(super) fn rolled(&self) -> impl Iterator<Item = &FeatureResult> {
        self.results.iter().filter_map(|r| self.rolled_results.get(&r.id)).map(|(_, _, r)| r)
    }

    /// The addresses of the states whose bodies keep their kernel forms (the active shown state
    /// and any results kept behind the history marker), in one order whatever order they are held in.
    fn held_now(&self, shown: &Arc<ModelState>) -> Vec<usize> {
        let mut held: Vec<usize> = std::iter::once(shown).chain(self.rolled().map(|r| &r.state)).map(|s| Arc::as_ptr(s) as usize).collect();
        held.sort_unstable();
        held
    }

    /// Notes this model's states in the cache it shares with its copies, before an evaluation
    /// (the states it leaves, which no evaluation here may have made: a saved model opened) and
    /// after it.
    pub(super) fn note_states(&self) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.noted.note(self.all_states());
        }
    }

    /// Solid identities of every body currently held by this model (active shown state plus any
    /// results kept behind the history marker).
    pub fn held_solid_ids(&self) -> Addresses {
        let shown = self.state();
        let mut ids = Addresses::with_capacity_and_hasher(shown.bodies.len(), Default::default());
        let mut last: Option<&ModelState> = None;
        for state in std::iter::once(&shown).chain(self.rolled().map(|r| &r.state)) {
            ids.extend(apart(state, last).map(|b| b.body.solid_id()));
            last = Some(state);
        }
        ids
    }

    /// Lets go of the kernel forms ([`kernel::KernelForms::release`]) of the noted bodies this
    /// model no longer shows: its superseded intermediate states, earlier states, and states its
    /// copies evaluated, wherever the cache still keeps them. Only the active shown state and
    /// results kept behind the history marker retain kernel forms. For the model a session shows,
    /// never for a copy, whose session still holds the bodies the copy started from; a second
    /// session on the same cache would let go of the first one's model. A body another model still
    /// uses (a preview on screen, work ahead on another thread) makes its form again on its next
    /// use, which costs that use the time and changes nothing else, and is let go again by the
    /// next call.
    ///
    /// It first charges the results the cache keeps for the meshes they hold
    /// ([`Model::charge_display`]).
    ///
    /// No form is let go and no body looked at unless something happened since the last call
    /// ([`Noted::due`]), and then only the solids noted since and those the model held then are
    /// looked for among the ones it holds now ([`Noted::left`]).
    pub fn release_left(&self) {
        let _span = solidcraft_profile::span("doc", "release");
        self.charge_display();
        let shown = self.state();
        let held_in = self.held_now(&shown);
        let due = self.cache.lock().is_ok_and(|mut cache| cache.noted.due(held_in));
        let frames = self.frame_bodies.lock().ok().filter(|frames| !frames.is_empty()).is_some_and(|mut frames| frames.take_dirty() | due);
        if !due && !frames {
            return;
        }
        let held = self.held_solid_ids();
        if frames && let Ok(frames) = self.frame_bodies.lock() {
            // The superseded moved bodies of the model's own cache of them.
            frames.release_superseded(&held);
        }
        if !due {
            return;
        }
        let left = self.cache.lock().map(|mut cache| {
            cache.release_passes += 1;
            cache.noted.left(held)
        });
        // The forms are let go without the cache's lock: freeing them holds no evaluation up.
        for forms in left.unwrap_or_default() {
            #[cfg(test)]
            super::cost_tests::count_reads(|r| r.let_go += 1);
            forms.release();
        }
    }

    /// Charges the results the cache keeps for the display cells their bodies filled (meshes,
    /// display plans and edge polylines) that no state of this model holds (#34467). A view or
    /// a check (Clearance, Interference) meshes the bodies of the result it shows after the
    /// cache has kept it, charged for its record alone; once the design moves on, those meshes
    /// stay alive only through the cache, and the cache's budgets did not count them, so a
    /// session that tried many values kept many times what the budgets allow. The cells this
    /// model's states hold are not charged: dropping a result does not free them.
    ///
    /// Each call reads the display units of the bodies of the states that joined this model since
    /// the last call ([`HeldDisplay`]); the cache then looks only at the units that joined or left
    /// them.
    pub(super) fn charge_display(&self) {
        // Read without the cache's lock: copies of the model share the cache. Another charge
        // under way finds none to take and leaves the units to the next.
        let Some(mut held) = self.cache.lock().ok().and_then(|mut cache| cache.display_held.take()) else { return };
        let states = self.results.iter().chain(self.rolled()).map(|r| (&r.state, r.stale));
        let moved = held.sync(states);
        if let Ok(mut cache) = self.cache.lock() {
            cache.charge_display(held, moved);
        }
    }

    /// Release all kernel forms (`smlib`, `ops`) held by this model, including its active state,
    /// rolled-back results, and frame-placed copies, while keeping every B-rep record and display
    /// mesh intact. Intended for an idle tab that has moved to the background: forms rebuild on
    /// demand from their B-rep records when the tab is next edited. Returns the forms let go,
    /// which are freed where the caller drops them.
    pub fn release_background_forms(&self) -> Vec<kernel::LetGoForm> {
        self.release_left();
        let mut forms = Vec::new();
        let shown = self.state();
        for b in &shown.bodies {
            b.body.take_kernel_form(&mut forms);
        }
        for (_, _, r) in self.rolled_results.values() {
            for b in &r.state.bodies {
                b.body.take_kernel_form(&mut forms);
            }
        }
        if let Ok(fb) = self.frame_bodies.lock() {
            fb.take_kernel_forms(&mut forms);
        }
        forms
    }
}
