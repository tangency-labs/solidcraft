//! Features that cut or join bodies which do not touch each other, evaluated in one kernel
//! operation (#17793).
//!
//! A boolean reads, writes and checks its whole body, so a part drilled by a thousand features
//! paid for the whole part a thousand times. Where features one after the other each cut one body
//! or join to it a box or a cylinder that stays inside its faces, the kernel makes all of them at
//! once ([`kernel::steps_ahead`]) and the last body is checked once. Each feature still has its
//! own result, the one it has evaluated on its own: the same names, keys and order of faces. Only
//! the body it left is made when something first reads it.
//!
//! Where the kernel does not show that the result is the same, and where the check refuses it, the
//! features are evaluated one by one, which says which of them fails and why.

use super::*;
use crate::lineage::{Made, Operand};
use crate::lineage_steps::{Step, Steps};

/// The fewest features made together, and the most: one that is changed or undone later has at
/// most this many made again.
const LEAST: usize = 8;
const MOST: usize = 256;

#[cfg(test)]
thread_local! {
    /// How often this thread's tests had the kernel make features together, refused or not.
    pub(super) static TRIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Features made together, whose results the timeline takes one by one.
pub(super) struct Together {
    steps: Arc<Steps>,
    first: usize,
    used: kernel::result_versions::Used,
    /// The time each took, an equal share of the whole.
    ms: f64,
    /// What a saved model says of each, where the features were made together before it was saved.
    saved: Vec<SavedStep>,
}

/// What a saved model keeps of a feature made together with others whose own body was never made.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SavedStep {
    /// How far its body reaches ([`Body::size`]).
    pub size: f64,
    pub ms: f64,
    pub used: Option<kernel::result_versions::Used>,
}

/// Where the timeline makes features together.
#[derive(Default)]
pub(super) struct Runs {
    now: Option<Together>,
    /// The first feature that may start a run: past those the last try was refused for.
    from: usize,
    /// How many tries were refused in a row.
    refused: u32,
    /// How many times in a row too few features were clear of each other for a try, up to five.
    short: u32,
    /// The features before this one were looked at for those that are to be made on their own.
    looked: usize,
    /// Those of them that are: their tools reach an edge of the body.
    alone: std::collections::BTreeSet<usize>,
}

/// A feature's place among those made together.
pub(super) struct Taken {
    steps: Arc<Steps>,
    at: usize,
    used: kernel::result_versions::Used,
    pub ms: f64,
}

impl Runs {
    /// The features made together that feature `i` is one of, its model before being `state`:
    /// those made already, else as many as `plan` finds and the kernel makes. `None` where it is
    /// evaluated on its own. `saved`: a saved model holds the feature's result as it is now, but
    /// not its state.
    pub(super) fn take(
        &mut self,
        i: usize,
        state: &Arc<ModelState>,
        saved: bool,
        plan: impl FnOnce() -> std::result::Result<Plan, Option<usize>>,
    ) -> Option<Taken> {
        if let Some(taken) = self.now.as_ref().filter(|t| saved || t.saved.is_empty()).and_then(|t| t.at(i, state)) {
            return Some(taken);
        }
        self.now = None;
        if i < self.from && !saved {
            return None;
        }
        if i < self.looked && !saved && self.ends_soon(i) {
            return None;
        }
        let mut plan = match plan() {
            Ok(plan) => plan,
            // Where tool after tool meets the next, these looks come further and further apart too.
            Err(next) => {
                if let Some(next) = next {
                    self.from = self.from.max(next).max(i.saturating_add(1 << self.short));
                    self.short = self.short.saturating_add(1).min(5);
                }
                return None;
            }
        };
        self.short = 0;
        if !plan.saved.is_empty() {
            self.now = plan.left(i, state);
            return self.now.as_ref().and_then(|t| t.at(i, state));
        }
        // A tool over an edge has the whole run refused, and only after its cut is made: the run
        // ends before it, and the next starts behind it.
        let looked = self.looked.clamp(i, i + plan.tools.len());
        for (j, alone) in (looked..).zip(plan.alone(looked - i, state)?) {
            if alone {
                self.alone.insert(j);
            }
            self.looked = j + 1;
        }
        if self.ends_soon(i) {
            return None;
        }
        if let Some(next) = self.alone.range(i..).next() {
            plan.tools.truncate(next - i);
        }
        while plan.tools.len() >= LEAST {
            if let Some(made) = plan.make(i, state) {
                self.refused = 0;
                self.now = Some(made);
                return self.now.as_ref().and_then(|t| t.at(i, state));
            }
            if kernel::watch::cancelled() || crate::progress::cancelled() {
                return None;
            }
            // one of them is not to be made with the others: fewer of them may be without it
            plan.tools.truncate(plan.tools.len() / 4);
        }
        // Each refused try costs a few features' time, so they come further and further apart.
        self.refused = self.refused.saturating_add(1).min(8);
        self.from = i.saturating_add(LEAST << self.refused);
        None
    }

    /// Whether one of the next few features from `i` on is to be made on its own, so that those
    /// before it are too few to be made together. The next run may then start behind it.
    fn ends_soon(&mut self, i: usize) -> bool {
        let next = self.alone.range(i..i.saturating_add(LEAST)).next();
        if let Some(next) = next {
            self.from = next + 1;
        }
        next.is_some()
    }

    /// Starts over from another feature.
    pub(super) fn clear(&mut self) {
        *self = Runs::default();
    }
}

impl Together {
    fn at(&self, i: usize, state: &ModelState) -> Option<Taken> {
        let at = i.checked_sub(self.first)?;
        let found = match at.checked_sub(1) {
            Some(k) => self.steps.ahead.bodies().get(k)?,
            None => &self.steps.before.body(&self.steps.body)?.body,
        };
        let is_next = at < self.steps.tools.len() && state.body(&self.steps.body).is_some_and(|b| b.body.same(found));
        let (used, ms) = self.saved.get(at).map_or((self.used, self.ms), |s| (s.used.unwrap_or(self.used), s.ms));
        is_next.then(|| Taken { steps: self.steps.clone(), at, used, ms })
    }
}

impl Taken {
    /// Leaves in `next`, the model feature `f` starts from, what it does.
    pub(super) fn apply(self, next: &mut ModelState, f: &Feature) {
        kernel::result_versions::mark_used(self.used);
        let steps = &self.steps;
        let (Some(body), Some((tool, _))) = (steps.ahead.bodies().get(self.at), steps.tools.get(self.at)) else { return };
        let Some(slot) = next.bodies.iter_mut().find(|b| b.name == steps.body) else { return };
        let from = slot.body.clone();
        *slot = slot.remade(Traced { body: body.clone(), lineage: None, recipe: None });
        slot.made = Made::Step(Arc::new(Step::new(steps.clone(), self.at)));
        if feature_operation(f) == Some(Operation::Join) {
            record_grown(next, &steps.body, from, std::slice::from_ref(tool));
        }
    }
}

/// Features that may be made together.
pub(super) struct Plan {
    /// The body they change, by name.
    body: String,
    tools: Vec<(Traced, u64, BoolOp)>,
    validation: kernel::Validation,
    rigor: kernel::rigor::Rigor,
    saved: Vec<SavedStep>,
}

impl Plan {
    /// The features from `i` on that each cut the same one body of `state`, or join to it, a box
    /// or a cylinder clear of the others', up to the first that does anything else, or that
    /// `stops` says is not evaluated now. Where `saved` knows the first of them, those it knows.
    /// Too few of them give the next feature from which there may be enough; nothing where the
    /// next ones are plainly none of these.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn from(
        doc: &Document,
        vals: &BTreeMap<String, Value>,
        perr: &BTreeMap<String, String>,
        i: usize,
        state: &ModelState,
        validation: kernel::Validation,
        stops: impl Fn(usize, &Feature) -> bool,
        saved: impl Fn(usize) -> Option<SavedStep>,
    ) -> std::result::Result<Plan, Option<usize>> {
        let features = || doc.features.iter().enumerate().skip(i).take(MOST);
        let of_saved: Vec<SavedStep> = features().map_while(|(j, _)| saved(j)).collect();
        let least = if of_saved.is_empty() { LEAST } else { 1 };
        // (a cheap look first: most features are none of these)
        if of_saved.is_empty() && features().take(LEAST).filter(|(j, f)| operation(f).is_some() && !stops(*j, f)).count() < LEAST {
            return Err(None);
        }
        let mut next = i + 1;
        let mut target = None;
        let mut tools = Vec::new();
        let mut boxes: Vec<solidcraft_geom::Aabb3> = Vec::new();
        for (j, f) in features().take(if of_saved.is_empty() { MOST } else { of_saved.len() }) {
            let Some(op) = operation(f).filter(|_| !stops(j, f)) else { break };
            if param_names(f).iter().any(|n| perr.contains_key(n)) || target_of(doc, state, f).is_none_or(|t| *target.get_or_insert(t) != t) {
                break;
            }
            // One that names a body joined to another since says so: it is evaluated on its own.
            if !JOINED_TARGETS.with(|n| std::mem::take(&mut *n.borrow_mut())).is_empty() {
                break;
            }
            let Ok(Ok(tool)) = kernel::guard(&f.name, || Ok(block_or_rod(doc, vals, f, state))) else { break };
            let named = |l: &crate::lineage::Lineage| {
                l.operands.iter().all(|o| matches!(o.as_ref(), Operand::Made(roles) if roles.iter().all(|r| !r.is_empty())))
            };
            let Ok(around) = kernel::room_of(&tool.body) else { break };
            if !tool.lineage.as_ref().is_some_and(named) {
                break;
            }
            // Every run from up to the tool it meets ends here too.
            if let Some(met) = boxes.iter().rposition(|b| b.meets(&around)) {
                next = i + met + 1;
                break;
            }
            boxes.push(around);
            tools.push((tool, f.id, op));
        }
        let Some(body) = target.and_then(|t| state.bodies.get(t)) else { return Err(Some(next)) };
        // Another body split from this one has a say in what a join leaves in it.
        if tools.len() < least || body.is_surface() || state.bodies.iter().any(|b| b.split_from.as_deref() == Some(&body.name)) {
            return Err(Some(next));
        }
        let Some(first) = doc.features.get(i) else { return Err(Some(next)) };
        let rigor = feature_rigor(doc, first);
        Ok(Plan { body: body.name.clone(), tools, validation, rigor, saved: of_saved })
    }

    /// Which of these features from the `skip`th on are to be made on their own
    /// ([`kernel::steps_alone`]); `None` where that can't be told.
    fn alone(&self, skip: usize, state: &ModelState) -> Option<Vec<bool>> {
        let tools: Vec<&Body> = self.tools.iter().skip(skip).map(|(tool, _, _)| &tool.body).collect();
        kernel::guard("features made together", || {
            kernel::steps_alone(&state.body(&self.body).ok_or_else(|| kernel::KernelError::Failed("no body".into()))?.body, &tools)
        })
        .ok()
    }

    /// These features' bodies as a saved model has them: made together before it was saved.
    fn left(&self, first: usize, state: &Arc<ModelState>) -> Option<Together> {
        let base = &state.body(&self.body)?.body;
        let steps = self.tools.iter().map(|(tool, _, op)| (tool.body.clone(), *op)).collect();
        let sizes: Vec<f64> = self.saved.iter().map(|s| s.size).collect();
        let ahead = kernel::with_rigor(self.rigor, || kernel::steps_left(base, steps, &sizes))?;
        Some(self.together(ahead, first, state, kernel::result_versions::Used::default(), 0.0))
    }

    fn together(&self, ahead: kernel::StepsAhead, first: usize, state: &Arc<ModelState>, used: kernel::result_versions::Used, ms: f64) -> Together {
        let tools = self.tools.iter().map(|(tool, id, _)| (tool.clone(), *id)).collect();
        let steps = Arc::new(Steps { ahead, before: state.clone(), body: self.body.clone(), tools, reopened: !self.saved.is_empty() });
        Together { steps, first, used, ms, saved: self.saved.clone() }
    }

    /// These features' bodies, the last of them made and checked; `None` where the kernel or its
    /// check refuses.
    fn make(&self, first: usize, state: &Arc<ModelState>) -> Option<Together> {
        #[cfg(test)]
        TRIES.set(TRIES.get() + 1);
        let base = &state.body(&self.body)?.body;
        let t0 = now();
        let _ = kernel::result_versions::take_used();
        let steps = self.tools.iter().map(|(tool, _, op)| (tool.body.clone(), *op)).collect();
        let made = kernel::with_rigor(self.rigor, || {
            kernel::guard("features made together", || {
                let (made, _) = kernel::validating(self.validation, || kernel::steps_ahead(base, steps));
                let Some(ahead) = made? else { return Ok(None) };
                match ahead.bodies().last() {
                    Some(last) => check_feature_body(last).map(|()| Some(ahead)),
                    None => Ok(None),
                }
            })
        });
        kernel::failure::clear();
        let used = kernel::result_versions::take_used();
        let ahead = match made {
            Ok(ahead) => ahead?,
            Err(e) => {
                log::debug!("features not made together: {e}");
                return None;
            }
        };
        let ms = ms_since(t0) / self.tools.len().max(1) as f64;
        Some(self.together(ahead, first, state, used, ms))
    }
}

/// Whether feature `f` cuts or joins a box or a cylinder and does nothing besides.
fn operation(f: &Feature) -> Option<BoolOp> {
    let operation = match &f.kind {
        FeatureKind::Box { operation, .. } => operation,
        FeatureKind::Cylinder { operation, references, .. } if references.is_empty() => operation,
        _ => return None,
    };
    let plain = !f.suppressed && !f.keep_removed && f.participant_features.is_empty() && f.face_names.iter().all(String::is_empty);
    match operation {
        Operation::Cut if plain => Some(BoolOp::Cut),
        Operation::Join if plain => Some(BoolOp::Union),
        _ => None,
    }
}

/// The one body of `state` feature `f` cuts or joins to: a plain solid that lies in the frame the
/// feature's tool is drawn in.
fn target_of(doc: &Document, state: &ModelState, f: &Feature) -> Option<usize> {
    if !state.surface_sheets.is_empty() || refuse_ambiguous_targets(doc, state, f, &f.participants).is_err() {
        return None;
    }
    let targets = boolean_targets(doc, state, f, &f.participants, true).ok()?;
    let [target] = targets.as_slice() else { return None };
    let body = state.bodies.get(*target)?;
    let _frames = ToolFrames::install(doc, f, state);
    let one = state.bodies.iter().filter(|b| b.name == body.name).count() == 1;
    (one && !body.body.is_mesh() && tool_frame(&body.name).is_none()).then_some(*target)
}
