//! What the evaluations kept with the undo and redo steps hold beside the model
//! ([`StepEvaluationLedger`], #29271).
//!
//! A step keeps the results the model had before it ([`Model::kept_evaluation`]), which share with
//! the model every state the step did not change. The steps are bounded by what they do not share,
//! so each is counted against what the model and the steps counted before it hold. The states are
//! gone over along the timeline, each for the bodies and the sketches it does not share with the
//! state before it (#27041): an undo step of a design of n features and n bodies is counted in some
//! n steps, not in n for each of its n states.
//!
//! Speed #27041 (S7): without it a command measures every body of every undo step's states. Pinned
//! by `speed_27041_undo_and_redo_cost_each_feature_a_few_reads`.

use super::release::apart;
use super::{Addresses, KeptEvaluation, KeyHasher, Model, ModelBody, ModelState};
use std::collections::HashSet;
use std::sync::Arc;

/// What states hold, each thing once, by its address: the states themselves, the bodies in them
/// and those their names are copied from, the records of these bodies (a moved one by its key,
/// [`solidcraft_kernel::Body::shape_keys`]) and the sketches.
#[derive(Debug, Default)]
struct Held {
    states: Addresses,
    bodies: Addresses,
    records: Addresses,
    moved: HashSet<u64, KeyHasher>,
    sketches: Addresses,
}

impl Held {
    fn holds_state(&self, state: &Arc<ModelState>) -> bool {
        self.states.contains(&(Arc::as_ptr(state) as usize))
    }

    fn holds_record(&self, (ready, moved): (Option<usize>, Option<u64>)) -> bool {
        ready.is_some_and(|key| self.records.contains(&key)) || moved.is_some_and(|key| self.moved.contains(&key))
    }

    fn absorb(&mut self, other: Held) {
        self.states.extend(other.states);
        self.bodies.extend(other.bodies);
        self.records.extend(other.records);
        self.moved.extend(other.moved);
        self.sketches.extend(other.sketches);
    }
}

/// What `states`, given in the order of the timeline, hold that `known` does not, with the states
/// their bodies take their names from; and its bytes, which are left at 0 without `most`. `None`
/// where they come to more than `most`.
fn beside<'a>(known: &Held, states: impl Iterator<Item = &'a Arc<ModelState>>, most: Option<usize>) -> Option<(Held, usize)> {
    let (mut found, mut bytes) = (Held::default(), 0_usize);
    let mut charge = |more: &dyn Fn() -> usize| {
        bytes = most.map_or(0, |_| bytes.saturating_add(more()));
        most.is_none_or(|most| bytes <= most).then_some(())
    };
    let mut states = states.fuse();
    let mut earlier: Vec<Arc<ModelState>> = Vec::new();
    let mut last: Option<Arc<ModelState>> = None;
    while let Some(state) = states.next().cloned().or_else(|| earlier.pop()) {
        if !known.holds_state(&state) && found.states.insert(Arc::as_ptr(&state) as usize) {
            #[cfg(test)]
            super::cost_tests::count_reads(|r| r.step_states += 1);
            charge(&|| state.container_bytes())?;
            let before = last.as_ref().map(|last| &*last.sketches).unwrap_or_default();
            for (_, sketch) in crate::shared_list::apart(&state.sketches, before) {
                let at = Arc::as_ptr(sketch) as usize;
                if !known.sketches.contains(&at) && found.sketches.insert(at) {
                    charge(&|| sketch.retained_bytes())?;
                }
            }
            for body in apart(&state, last.as_deref()) {
                // The body, and the one its names are copied from, on to the first.
                let mut next = Some(body);
                while let Some(body) = next {
                    #[cfg(test)]
                    super::cost_tests::count_reads(|r| r.step_bodies += 1);
                    let at = std::ptr::from_ref(body) as usize;
                    if known.bodies.contains(&at) || !found.bodies.insert(at) {
                        break;
                    }
                    charge(&|| ModelBody::OWN_BYTES)?;
                    let record = body.body.shape_keys();
                    if !known.holds_record(record) && !found.holds_record(record) {
                        charge(&|| if body.bytes > 0 { body.bytes } else { body.body.retained_bytes() })?;
                    }
                    found.records.extend(record.0);
                    found.moved.extend(record.1);
                    if let Some(before) = body.names.origin_before()
                        && !known.holds_state(before)
                        && !found.holds_state(before)
                    {
                        earlier.push(before.clone());
                    }
                    next = body.names.copy_source().map(|copied| &**copied);
                }
            }
        }
        last = Some(state);
    }
    Some((found, bytes))
}

/// Counts what each [`KeptEvaluation`] holds beside a live [`Model`] and beside the evaluations
/// counted before it.
pub struct StepEvaluationLedger<'a> {
    model: &'a Model,
    /// The states of the model, by address.
    live: Addresses,
    /// The evaluations counted, by address.
    counted: Addresses,
    /// What the model and the evaluations counted hold: gathered for the first evaluation with a
    /// state the model does not have.
    held: Option<Held>,
}

impl<'a> StepEvaluationLedger<'a> {
    pub(super) fn new(model: &'a Model) -> Self {
        let live = model.all_states().map(|state| Arc::as_ptr(state) as usize).collect();
        StepEvaluationLedger { model, live, counted: Addresses::default(), held: None }
    }

    /// Measures the unshared bytes `kept` would add beyond the live model (including states
    /// reachable through `NamingOrigin::before` and `NameCell::copy_source`) and any previously
    /// admitted evaluations. Returns `Some(added_bytes)` and records `kept` when it fits within
    /// `remaining_budget`; returns `None` without mutating the ledger when it exceeds the budget.
    pub fn try_charge(&mut self, kept: &KeptEvaluation, remaining_budget: usize) -> Option<usize> {
        let address = Arc::as_ptr(&kept.0) as usize;
        if self.counted.contains(&address) {
            return Some(0);
        }
        let mut bytes = kept.0.own_bytes();
        let most = remaining_budget.checked_sub(bytes)?;
        let states = || kept.0.results.list.iter().map(|r| &r.state);
        // With every state the model's, so is all the states hold.
        if states().any(|state| !self.live.contains(&(Arc::as_ptr(state) as usize))) {
            let model = self.model;
            let held = self.held.get_or_insert_with(|| beside(&Held::default(), model.all_states(), None).map(|(held, _)| held).unwrap_or_default());
            let (found, more) = beside(held, states(), Some(most))?;
            held.absorb(found);
            bytes = bytes.saturating_add(more);
        }
        self.counted.insert(address);
        Some(bytes)
    }
}
