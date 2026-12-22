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

use super::{Model, ModelState, kernel};
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

/// A noted body's kernel forms together with a witness state known to hold it.
#[derive(Debug)]
struct NotedForm {
    forms: kernel::KernelForms,
    /// A noted state that holds this solid: while it stays among the model's held states, this
    /// solid is held without scanning every historical state's bodies. Holding a `Weak` prevents
    /// allocator address reuse while the witness is checked.
    witness: Option<Weak<ModelState>>,
}

/// The bodies of the states evaluated in a cache, to let go of their forms.
#[derive(Debug, Default)]
pub(super) struct Noted {
    /// The states looked at, by address. Held weakly, which keeps a state's address its own:
    /// a state seen again is not looked at again.
    states: HashMap<usize, Weak<ModelState>>,
    /// The forms of their bodies, by solid ([`kernel::Body::solid_id`]). They stay noted while
    /// the body lives anywhere, so one that is used again after its forms went is let go again.
    forms: HashMap<usize, NotedForm>,
    /// A state was noted since forms were last let go.
    fresh: bool,
    /// Counted up by a noted body that keeps a form after it was let go
    /// ([`kernel::KernelForms::tell`]), and its value when forms were last let go: more since
    /// means a body off the model is in use again.
    made_again: Arc<AtomicU64>,
    made_again_seen: u64,
    /// The states the session's model held when forms were last let go. Kept here and not in
    /// the model: a model adopted from a copy, or put back from an earlier one, is compared with
    /// what the session held, not with what that model once held.
    released_for: Vec<usize>,
    /// The states noted after the last sweep of those that are gone.
    swept_at: usize,
}

impl Noted {
    fn note_body(&mut self, body: &kernel::Body, witness: Option<&Weak<ModelState>>) {
        let mut cur = Some(body);
        let mut direct = witness;
        while let Some(b) = cur {
            match self.forms.entry(b.solid_id()) {
                Entry::Vacant(forms) => {
                    forms.insert(NotedForm { forms: b.kernel_forms(), witness: direct.cloned() }).forms.tell(&self.made_again);
                }
                // Another body has the address of one that is gone, or going.
                Entry::Occupied(mut forms) if !forms.get().forms.of(b) => {
                    forms.insert(NotedForm { forms: b.kernel_forms(), witness: direct.cloned() });
                    forms.get().forms.tell(&self.made_again);
                }
                Entry::Occupied(mut forms) => {
                    if let Some(w) = direct {
                        forms.get_mut().witness = Some(w.clone());
                    }
                }
            }
            direct = None;
            cur = b.rounds().map(|(earlier, _, _)| earlier);
        }
    }

    fn note<'a>(&mut self, states: impl Iterator<Item = &'a Arc<ModelState>>) {
        let mut ancestors: Vec<Arc<ModelState>> = Vec::new();
        for state in states {
            let Entry::Vacant(new) = self.states.entry(Arc::as_ptr(state) as usize) else { continue };
            let weak = Arc::downgrade(state);
            new.insert(weak.clone());
            self.fresh = true;
            for b in &state.bodies {
                self.note_body(&b.body, Some(&weak));
                if let Ok(cuts) = b.cuts.try_lock() {
                    for cut in cuts.iter() {
                        if let Some(left) = &cut.left {
                            self.note_body(&left.body, None);
                        }
                    }
                }
                if let Ok(sections) = b.sections.try_lock() {
                    for (_, section) in sections.iter() {
                        if let Some(sec) = section {
                            self.note_body(&sec.body, None);
                        }
                    }
                }
                if let Some(origin) = &b.names.origin
                    && !self.states.contains_key(&(Arc::as_ptr(&origin.before) as usize))
                {
                    ancestors.push(origin.before.clone());
                }
                if let Some(copy) = b.names.copy_source() {
                    self.note_body(&copy.body, None);
                    if let Some(origin) = &copy.names.origin
                        && !self.states.contains_key(&(Arc::as_ptr(&origin.before) as usize))
                    {
                        ancestors.push(origin.before.clone());
                    }
                }
            }
        }
        while let Some(state) = ancestors.pop() {
            let Entry::Vacant(new) = self.states.entry(Arc::as_ptr(&state) as usize) else { continue };
            new.insert(Arc::downgrade(&state));
            self.fresh = true;
            for b in &state.bodies {
                self.note_body(&b.body, None);
                if let Ok(cuts) = b.cuts.try_lock() {
                    for cut in cuts.iter() {
                        if let Some(left) = &cut.left {
                            self.note_body(&left.body, None);
                        }
                    }
                }
                if let Ok(sections) = b.sections.try_lock() {
                    for (_, section) in sections.iter() {
                        if let Some(sec) = section {
                            self.note_body(&sec.body, None);
                        }
                    }
                }
                if let Some(origin) = &b.names.origin
                    && !self.states.contains_key(&(Arc::as_ptr(&origin.before) as usize))
                {
                    ancestors.push(origin.before.clone());
                }
                if let Some(copy) = b.names.copy_source() {
                    self.note_body(&copy.body, None);
                    if let Some(origin) = &copy.names.origin
                        && !self.states.contains_key(&(Arc::as_ptr(&origin.before) as usize))
                    {
                        ancestors.push(origin.before.clone());
                    }
                }
            }
        }
        // Copies evaluate many times between two releases: what is gone since goes here, once
        // the states noted have doubled.
        if self.states.len() > self.swept_at.saturating_mul(2).max(4096) {
            self.states.retain(|_, state| state.strong_count() > 0);
            self.forms.retain(|_, entry| !entry.forms.gone());
            self.swept_at = self.states.len();
        }
    }
}

/// The solids held by the states an evaluation starts from (the model's results and those
/// rolled behind the marker), kept from one evaluation to the next: a state already counted is
/// not read again, so letting go of a superseded body's forms costs the states that changed,
/// not every body of every state (#27041).
///
/// It costs 8 bytes per body per counted state (each state's solid ids), plus one count per
/// distinct solid. The ids of a state are shared, so cloning a [`Model`] copies a handle per
/// state, not its ids.
#[derive(Clone, Debug, Default)]
pub(super) struct HeldSolids {
    /// The states counted, by address, with the solids each added to `counts`. Held weakly,
    /// which keeps a state's address its own while it is counted.
    states: HashMap<usize, (Weak<ModelState>, Arc<[usize]>)>,
    /// How many counted states hold each solid ([`kernel::Body::solid_id`]).
    counts: HashMap<usize, usize>,
}

impl HeldSolids {
    /// Counts exactly the solids of `states` (a state listed twice counts once), reading the
    /// bodies only of the states not counted already.
    pub(super) fn sync<'a>(&mut self, states: impl IntoIterator<Item = &'a Arc<ModelState>>) {
        let now: HashMap<usize, &Arc<ModelState>> = states.into_iter().map(|s| (Arc::as_ptr(s) as usize, s)).collect();
        let counts = &mut self.counts;
        self.states.retain(|addr, (_, ids)| {
            let kept = now.contains_key(addr);
            if !kept {
                for id in ids.iter() {
                    if let Entry::Occupied(mut n) = counts.entry(*id) {
                        *n.get_mut() -= 1;
                        if *n.get() == 0 {
                            n.remove();
                        }
                    }
                }
            }
            kept
        });
        for (addr, state) in now {
            if let Entry::Vacant(slot) = self.states.entry(addr) {
                #[cfg(test)]
                super::cost_tests::count(|c| c.held_states_read += 1);
                let ids: Arc<[usize]> = state.bodies.iter().map(|b| b.body.solid_id()).collect();
                for &id in ids.iter() {
                    *counts.entry(id).or_default() += 1;
                }
                slot.insert((Arc::downgrade(state), ids));
            }
        }
    }

    /// A counted state holds solid `id`.
    pub(super) fn holds(&self, id: usize) -> bool {
        self.counts.contains_key(&id)
    }
}

/// The display units ([`super::placed_mesh::DisplayUnit::id`]) the states of the session's model
/// hold, counted once per state as [`HeldSolids`] counts solids: charging the cache for the meshes
/// only it keeps ([`Model::charge_display`]) reads the bodies of the states that joined the model
/// since the last charge, not every body of every state (#34467).
///
/// A stale state ([`Model::show_live_sketch`]) not counted already is read on every charge and is
/// not held weakly: each live frame swaps it in place, which a weak handle would turn into a move.
#[derive(Debug, Default)]
pub(super) struct HeldDisplay {
    /// The states counted, by address, with the units each added to `counts`. Held weakly, which
    /// keeps a state's address its own while it is counted.
    states: HashMap<usize, (Weak<ModelState>, Box<[usize]>)>,
    /// The units of the stale states read on the last charge.
    passing: Vec<usize>,
    /// How many counted states hold each unit.
    counts: super::ByAddress<usize>,
}

impl HeldDisplay {
    /// Counts exactly the units of `states`, each with whether it is stale (a state listed twice
    /// counts once), reading the bodies only of the states not counted already. Gives the units
    /// that joined or left them since the last count.
    pub(super) fn sync<'a>(&mut self, states: impl IntoIterator<Item = (&'a Arc<ModelState>, bool)>) -> Vec<usize> {
        let now: HashMap<usize, (&Arc<ModelState>, bool)> = states.into_iter().map(|(s, stale)| (Arc::as_ptr(s) as usize, (s, stale))).collect();
        // Whether each unit counted on or off was held before.
        let mut was: super::ByAddress<bool> = super::ByAddress::default();
        let counts = &mut self.counts;
        let mut off = |id: usize| {
            was.entry(id).or_insert(true);
            if let Entry::Occupied(mut n) = counts.entry(id) {
                *n.get_mut() -= 1;
                if *n.get() == 0 {
                    n.remove();
                }
            }
        };
        for id in std::mem::take(&mut self.passing) {
            off(id);
        }
        self.states.retain(|addr, (_, ids)| {
            let kept = now.contains_key(addr);
            if !kept {
                ids.iter().for_each(|id| off(*id));
            }
            kept
        });
        for (addr, (state, stale)) in now {
            if self.states.contains_key(&addr) {
                continue;
            }
            let mut ids = Vec::new();
            for b in &state.bodies {
                #[cfg(test)]
                super::cost_tests::count(|c| c.release_display_bodies_read += 1);
                b.display_held_ids(|id| ids.push(id));
            }
            for &id in &ids {
                let n = self.counts.entry(id).or_default();
                was.entry(id).or_insert(*n > 0);
                *n += 1;
            }
            if stale {
                self.passing.extend(ids);
            } else {
                self.states.insert(addr, (Arc::downgrade(state), ids.into_boxed_slice()));
            }
        }
        was.into_iter().filter(|(id, held)| self.counts.contains_key(id) != *held).map(|(id, _)| id).collect()
    }

    /// A counted state holds unit `id`.
    pub(super) fn holds(&self, id: usize) -> bool {
        self.counts.contains_key(&id)
    }
}

#[cfg(test)]
impl Model {
    /// The live states [`HeldSolids`] holds weakly, by address, and those of them the cache's
    /// noted states ([`Noted`]) do not hold weakly too.
    pub(super) fn held_states_not_noted(&self) -> (usize, Vec<usize>) {
        let live: Vec<(usize, &Weak<ModelState>)> =
            self.held_solids.states.iter().filter(|(_, (w, _))| w.strong_count() > 0).map(|(&addr, (w, _))| (addr, w)).collect();
        let Ok(cache) = self.cache.lock() else { return (live.len(), live.iter().map(|(addr, _)| *addr).collect()) };
        let missing = live.iter().filter(|(addr, w)| !cache.noted.states.get(addr).is_some_and(|n| n.ptr_eq(w))).map(|(addr, _)| *addr).collect();
        (live.len(), missing)
    }
}

impl Model {
    /// Every state this model holds: after every feature, and of the features the history marker
    /// hides ([`Model::rolled_results`]).
    fn all_states(&self) -> impl Iterator<Item = &Arc<ModelState>> {
        self.results.iter().map(|r| &r.state).chain(self.rolled_results.values().map(|(_, _, r)| &r.state))
    }

    /// The addresses of the states whose bodies keep their kernel forms (the active shown state
    /// and any results kept behind the history marker), in one order whatever order they are held in.
    fn held_now(&self, shown: &Arc<ModelState>) -> Vec<usize> {
        let mut held: Vec<usize> =
            std::iter::once(shown).chain(self.rolled_results.values().map(|(_, _, r)| &r.state)).map(|s| Arc::as_ptr(s) as usize).collect();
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
    pub fn held_solid_ids(&self) -> HashSet<usize> {
        let shown = self.state();
        let mut ids = HashSet::with_capacity(shown.bodies.len());
        for b in &shown.bodies {
            ids.insert(b.body.solid_id());
        }
        for (_, _, r) in self.rolled_results.values() {
            for b in &r.state.bodies {
                ids.insert(b.body.solid_id());
            }
        }
        ids
    }

    /// Release kernel forms of superseded moved bodies held by this model's `FrameBodies` cache,
    /// preserving any solid still present in `shown` or `rolled_results`.
    fn release_superseded_frame_bodies(&self, shown: &Arc<ModelState>) {
        let Ok(fb) = self.frame_bodies.lock() else { return };
        if fb.is_empty() {
            return;
        }
        let mut keep_ids = HashSet::with_capacity(shown.bodies.len());
        for b in &shown.bodies {
            keep_ids.insert(b.body.solid_id());
        }
        for (_, _, r) in self.rolled_results.values() {
            for b in &r.state.bodies {
                keep_ids.insert(b.body.solid_id());
            }
        }
        fb.release_superseded(&keep_ids);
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
    /// No form is let go and no body looked at unless something happened since the last call:
    /// the model holds other states, a state was noted, or a body that was asked to let its
    /// forms go made one again. Each noted solid keeps a witness state known to contain it, so
    /// when that state is still among the model's held states the solid is proved held in O(1);
    /// only solids whose witness left the model scan held states to re-verify or release them.
    pub fn release_left(&self) {
        let _span = solidcraft_profile::span("doc", "release");
        self.charge_display();
        let shown = self.state();
        let shown_stale = self.results.iter().rev().find(|r| !r.skipped).is_some_and(|r| r.stale);
        let held_now = self.held_now(&shown);
        let held_addrs: HashSet<usize> = held_now.iter().copied().collect();
        let frame_dirty = self.frame_bodies.lock().is_ok_and(|mut fb| fb.take_dirty());
        let Ok(mut cache) = self.cache.lock() else {
            if frame_dirty {
                self.release_superseded_frame_bodies(&shown);
            }
            return;
        };
        let noted = &mut cache.noted;
        let made_again = noted.made_again.load(Ordering::Acquire);
        let due = std::mem::take(&mut noted.fresh) | (noted.made_again_seen != made_again) | (noted.released_for != held_now);
        if !due {
            drop(cache);
            if frame_dirty {
                self.release_superseded_frame_bodies(&shown);
            }
            return;
        }
        noted.made_again_seen = made_again;
        noted.released_for = held_now;
        noted.forms.retain(|_, entry| !entry.forms.gone());
        let mut unresolved: HashMap<usize, kernel::KernelForms> = HashMap::new();
        for (&id, entry) in &mut noted.forms {
            let live = entry.witness.as_ref().is_some_and(|w| w.strong_count() > 0 && held_addrs.contains(&(Weak::as_ptr(w) as usize)));
            if !live {
                if entry.witness.as_ref().is_some_and(|w| w.strong_count() == 0) {
                    entry.witness = None;
                }
                unresolved.insert(id, entry.forms.clone());
            }
        }
        cache.release_passes += 1;
        // The forms are let go without the cache's lock: freeing them holds no evaluation up.
        drop(cache);
        self.release_superseded_frame_bodies(&shown);
        if unresolved.is_empty() {
            return;
        }
        let mut found_witnesses: Vec<(usize, Weak<ModelState>)> = Vec::new();
        for (state, skip_witness) in std::iter::once((&shown, shown_stale)).chain(self.rolled_results.values().map(|(_, _, r)| (&r.state, false))) {
            #[cfg(test)]
            super::cost_tests::count(|c| c.release_states_scanned += 1);
            for b in &state.bodies {
                let id = b.body.solid_id();
                if unresolved.remove(&id).is_some() {
                    // Do not attach a `Weak` witness to a stale live-drag state, or `Arc::make_mut`
                    // on the next live frame would reallocate instead of swapping in place.
                    if !skip_witness {
                        found_witnesses.push((id, Arc::downgrade(state)));
                    }
                    if unresolved.is_empty() {
                        break;
                    }
                }
            }
            if unresolved.is_empty() {
                break;
            }
        }
        for forms in unresolved.into_values() {
            forms.release();
        }
        if !found_witnesses.is_empty()
            && let Ok(mut cache) = self.cache.lock()
        {
            for (id, witness) in found_witnesses {
                if witness.strong_count() > 0
                    && let Some(entry) = cache.noted.forms.get_mut(&id)
                    && entry.witness.as_ref().is_none_or(|old| old.strong_count() == 0 || !held_addrs.contains(&(Weak::as_ptr(old) as usize)))
                {
                    entry.witness = Some(witness);
                }
            }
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
        let states = self.results.iter().chain(self.rolled_results.values().map(|(_, _, r)| r)).map(|r| (&r.state, r.stale));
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
        // The welds' beads are drawn but are not in the state.
        self.beads.take_kernel_forms(&mut forms);
        forms
    }
}
