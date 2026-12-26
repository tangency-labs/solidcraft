//! The states a STEP file gives one part in (the CAx-IF recommended practices for alternative
//! shapes, their section 6): a sheet metal part folded and flat, a casting before and after it is
//! machined. [`read`] takes them from the parsed [`Exchange`] and says which one stands for the
//! part, so that a reader counts the part once.
//!
//! Each state is a `PRODUCT_DEFINITION` of its own under the same `PRODUCT_DEFINITION_FORMATION`:
//! another view of the same part number and revision. The main state's shape has no name; every
//! other one's is named `alternative shape representation`, as [`crate::alternative`] reads it for
//! the shapes of one state. Where the states are steps of making the part, a
//! `PRODUCT_DEFINITION_RELATIONSHIP` called `process state relationship` leads from each step to
//! the next one.
//!
//! Two views of a part number that neither says are states of it stay two parts. Nothing here
//! fails.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::alternative::{self, Shape, Walk};
use crate::p21::{Entity, Exchange, Param};

/// The name of the relationship from one step of making a part to the next.
const STEP: &str = "process state relationship";

/// Most states of one part. A part with more is read as if none were a state.
const MAX_STATES: usize = 64;

/// One state of a part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    /// Its `PRODUCT_DEFINITION` (entity id).
    pub definition: u64,
    /// The part's `PRODUCT_DEFINITION_FORMATION` (entity id), the same for each of its states.
    pub formation: u64,
    /// What the file calls the state; empty when no name of it tells it from the others.
    pub name: String,
    /// Its place among the steps of making the part, from 1; `None` when the file gives it none.
    pub order: Option<usize>,
    /// The file names it as an alternative, not as the part's main state.
    pub alternative: bool,
    /// Nothing says that this view shows a state, where the steps name the part's main one: a part
    /// of its own under the same number, such as a fixture. It stands for no state, and none for it.
    pub apart: bool,
    /// An assembly places it.
    pub placed: bool,
    /// It comes in: every state an assembly places; without one, the main state; and every view
    /// that is `apart`.
    pub used: bool,
    /// Its shapes that hold bodies, the best one to read first.
    pub shapes: Vec<Shape>,
}

/// The states of one part: those used first, then the best one to read in their place.
pub type States = Vec<State>;

/// The parts the file gives in several states. `parts`: the product definitions a reader brings in
/// as parts, none with components of its own, and whether an assembly places each.
pub fn read(ex: &Exchange, parts: &BTreeMap<u64, bool>) -> Vec<States> {
    let mut views: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for id in parts.keys() {
        if let Some(formation) = fields(ex, *id, "PRODUCT_DEFINITION").get(2).and_then(Param::as_ref_id) {
            views.entry(formation).or_default().push(*id);
        }
    }
    views.retain(|_, ids| (2..=MAX_STATES).contains(&ids.len()));
    if views.is_empty() {
        return Vec::new();
    }
    let (named, steps) = (alternative::named(ex), steps(ex));
    if named.is_empty() && steps.is_empty() {
        return Vec::new();
    }
    let given = alternative::given(ex, &named);
    let walk = Walk::new(ex, &given);
    let mut out = Vec::new();
    for (formation, ids) in views {
        // `None` where not all of a shape was followed: which states there are is not known then.
        let state = |(id, given): (u64, &BTreeMap<u64, bool>)| {
            let mut shapes = given.iter().map(|(rep, alternative)| walk.shape(*rep, *alternative)).collect::<Option<Vec<Shape>>>()?;
            shapes.retain(|s| !s.items.is_empty());
            let alternative = shapes.iter().all(|s| s.alternative);
            alternative::choose(&mut shapes);
            let placed = parts.get(&id).copied().unwrap_or_default();
            Some(State { definition: id, formation, name: String::new(), order: None, alternative, apart: false, placed, used: false, shapes })
        };
        let shown = ids.iter().filter_map(|id| Some((*id, given.get(id)?)));
        let Some(mut states) = shown.map(state).collect::<Option<States>>() else { continue };
        states.retain(|s| !s.shapes.is_empty());
        let is_state = |id: &u64| states.iter().any(|s| s.definition == *id);
        let next = |a: &u64| steps.get(a).into_iter().flatten().map(|b| (*a, *b)).collect::<Vec<_>>();
        let steps: BTreeSet<(u64, u64)> = ids.iter().flat_map(next).filter(|(a, b)| a != b && is_state(a) && is_state(b)).collect();
        if !states.iter().any(|s| s.alternative) {
            // Only the steps say which views are states.
            states.retain(|s| steps.iter().any(|(a, b)| s.definition == *a || s.definition == *b));
        }
        if states.len() < 2 {
            continue;
        }
        let at = |id: u64| states.iter().position(|s| s.definition == id);
        let steps: BTreeSet<(usize, usize)> = steps.into_iter().filter_map(|(a, b)| Some((at(a)?, at(b)?))).collect();
        choose(&mut states, &steps);
        let order = order(states.len(), &steps);
        states.iter_mut().zip(order).for_each(|(state, order)| state.order = order);
        name(ex, formation, &mut states);
        states.sort_by_key(|s| (!s.used, s.alternative, s.definition));
        out.push(states);
    }
    // Shapes that take too much work to follow are cut short, so what they hold is not known.
    if walk.goes_on(0) { out } else { Vec::new() }
}

/// The parameters of `#id`'s record `name`, or of a subtype's own record, which begins with them.
fn fields<'a>(ex: &'a Exchange, id: u64, name: &str) -> &'a [Param] {
    ex.get(id).map(|e| e.record(name).unwrap_or(e.params())).unwrap_or_default()
}

/// Each step of making a part the file states: the states after each one.
fn steps(ex: &Exchange) -> BTreeMap<u64, Vec<u64>> {
    let step = |e: &Entity| {
        let p = e.record("PRODUCT_DEFINITION_RELATIONSHIP")?;
        let named = p.get(1)?.as_str()?.trim().eq_ignore_ascii_case(STEP);
        named.then_some((p.get(3)?.as_ref_id()?, p.get(4)?.as_ref_id()?))
    };
    let mut steps: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for (before, after) in ex.entities.values().filter_map(step) {
        steps.entry(before).or_default().push(after);
    }
    steps
}

/// Mark the views that are parts of their own, and the states that stand for the part.
fn choose(states: &mut [State], steps: &BTreeSet<(usize, usize)>) {
    let in_steps: BTreeSet<usize> = steps.iter().flat_map(|(a, b)| [*a, *b]).collect();
    let main: Vec<usize> = states.iter().enumerate().filter(|(_, s)| !s.alternative).map(|(i, _)| i).collect();
    let (main, apart): (Vec<usize>, Vec<usize>) =
        if main.iter().any(|i| in_steps.contains(i)) { main.into_iter().partition(|i| in_steps.contains(i)) } else { (main, Vec::new()) };
    states.iter_mut().enumerate().for_each(|(i, s)| s.apart = apart.contains(&i));
    let placed = states.iter().any(|s| s.placed && !s.apart);
    // The steps say of several states without a mark that they are states of one part.
    let stepped: Vec<usize> = main.iter().copied().filter(|a| main.iter().any(|b| steps.contains(&(*a, *b)) || steps.contains(&(*b, *a)))).collect();
    let first = if main.is_empty() { Some(0) } else { stepped.first().copied() };
    for (i, s) in states.iter_mut().enumerate() {
        s.used = s.placed
            || s.apart
            || match main.as_slice() {
                [only] => !placed && i == *only,
                // Nothing says that this view is a state: it stays a part of its own.
                _ if !s.alternative && !stepped.contains(&i) => true,
                _ => !placed && first == Some(i),
            };
    }
}

/// Each state's place among the steps, from 1: one more than the last step before it. None for a
/// state that no step names, and for those whose steps lead round in a loop.
fn order(states: usize, steps: &BTreeSet<(usize, usize)>) -> Vec<Option<usize>> {
    let named: HashSet<usize> = steps.iter().flat_map(|(a, b)| [*a, *b]).collect();
    let mut order: Vec<Option<usize>> = (0..states).map(|i| named.contains(&i).then_some(1)).collect();
    for _ in 0..states {
        for (before, after) in steps {
            let next = order.get(*before).copied().flatten().map(|last| last + 1);
            if let Some(after) = order.get_mut(*after) {
                *after = (*after).max(next);
            }
        }
    }
    // Every round moves a loop on by one, past the number of states.
    order.into_iter().map(|place| place.filter(|place| *place <= states)).collect()
}

/// Name each state from the first field of the file that tells the states apart: the name of its
/// shape, the description or the id of its definition, the name of its body. The part's own name or
/// number is no name of a state.
fn name(ex: &Exchange, formation: u64, states: &mut [State]) {
    let text = |p: Option<&Param>| p.and_then(Param::as_str).map(str::trim).unwrap_or_default().to_string();
    let product = fields(ex, formation, "PRODUCT_DEFINITION_FORMATION").get(2).and_then(Param::as_ref_id);
    let product = product.map(|id| fields(ex, id, "PRODUCT")).unwrap_or_default();
    let part = [text(product.first()), text(product.get(1))];
    let field = |s: &State, field: usize| match field {
        0 => s.shapes.first().map(|shape| shape.name.clone()).unwrap_or_default(),
        1 => text(fields(ex, s.definition, "PRODUCT_DEFINITION").get(1)),
        2 => text(fields(ex, s.definition, "PRODUCT_DEFINITION").first()),
        _ => text(s.shapes.first().and_then(|shape| fields(ex, *shape.items.first()?, "REPRESENTATION_ITEM").first())),
    };
    for at in 0..4 {
        let names: Vec<String> = states.iter().map(|s| Some(field(s, at)).filter(|n| !part.contains(n)).unwrap_or_default()).collect();
        let given: Vec<&String> = names.iter().filter(|n| !n.is_empty()).collect();
        if !given.is_empty() && given.iter().collect::<HashSet<_>>().len() == given.len() {
            states.iter_mut().zip(names).for_each(|(s, name)| s.name = name);
            return;
        }
    }
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;
