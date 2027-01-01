//! The joint solves of a timeline with captured positions, kept for the next evaluation (#43617).
//!
//! [`super::CaptureStepper`] solves the joints along the timeline, in a design whose joints close
//! loops before every feature that adds to a jointed part. Dragging a part in Assemble mode only
//! changes the last Capture Position, so all the solves before it are the same at every step of
//! the drag. Each evaluation notes what its solves changed; the next one follows those notes, in
//! order, for as long as everything a solve reads is equal, and solves again from the first
//! difference on. In doubt it solves: what can't be compared is not kept.

use std::collections::BTreeSet;
use std::sync::{Arc, Weak};

use super::placement_reuse::{same_beside_features, same_feature};
use super::{Document, Feature, FeatureKind, ModelState};
use crate::Mat;

/// What the solves of one evaluation read as it began, and what each step changed.
#[derive(Clone, Debug)]
pub(super) struct StepSolves {
    start: Document,
    /// The assembly of `start` written out: unlike `==`, that tells -0.0 from 0.0 in all it holds.
    assembly: String,
    /// The occurrences the markers move, which a solve may leave where they are.
    moved: BTreeSet<u64>,
    /// The joints that hold from a marker on, as [`super::late_joints`] lists them. `start` has them
    /// suppressed, as it has the ones the user suppressed, which no marker starts.
    late: Vec<(u64, usize, Vec<u64>)>,
    steps: Vec<Step>,
}

#[derive(Clone, Debug)]
struct Step {
    at: At,
    change: Change,
    /// The joints the solve could not apply.
    failed: Vec<u64>,
    /// The solve read parameter values, which a marker's moves are among.
    read_parameters: bool,
}

/// Where in the timeline a step was.
#[derive(Clone, Debug)]
enum At {
    /// A solve on the empty model the timeline starts from.
    Start,
    /// A solve on this state. One with a `Weak` to it is never changed in place, and no other
    /// takes its address.
    State(Weak<ModelState>),
    /// The captured moves and joint values of this marker were applied.
    Marker(u64),
}

/// The placements and joint values a step changed, by index.
#[derive(Clone, Debug, Default)]
struct Change {
    occurrences: Vec<(usize, Mat)>,
    joints: Vec<(usize, JointValues)>,
}

/// A joint's values and the expressions they follow.
type JointValues = (Vec<f64>, Vec<Option<String>>);

/// Where the parts and joints stood before a step.
pub(super) struct Places {
    occurrences: Vec<Mat>,
    joints: Vec<JointValues>,
}

impl Places {
    fn of(doc: &Document) -> Self {
        Places {
            occurrences: doc.occurrences.iter().map(|o| o.transform).collect(),
            joints: doc.assembly.joints.iter().map(|j| (j.values.clone(), j.exprs.values.clone())).collect(),
        }
    }

    /// What is different in `doc` now.
    fn change_to(&self, doc: &Document) -> Change {
        let occurrences = self.occurrences.iter().zip(&doc.occurrences).enumerate();
        let joints = self.joints.iter().zip(&doc.assembly.joints).enumerate();
        Change {
            occurrences: occurrences.filter(|(_, (was, o))| !same_matrix(was, &o.transform)).map(|(i, (_, o))| (i, o.transform)).collect(),
            joints: joints
                .filter(|(_, ((values, exprs), j))| !same_values(values, &j.values) || *exprs != j.exprs.values)
                .map(|(i, (_, j))| (i, (j.values.clone(), j.exprs.values.clone())))
                .collect(),
        }
    }
}

impl Change {
    fn apply(&self, doc: &mut Document) {
        for (i, transform) in &self.occurrences {
            if let Some(o) = doc.occurrences.get_mut(*i) {
                o.transform = *transform;
            }
        }
        for (i, (values, exprs)) in &self.joints {
            if let Some(j) = doc.assembly.joints.get_mut(*i) {
                j.values.clone_from(values);
                j.exprs.values.clone_from(exprs);
            }
        }
    }

    fn same(&self, other: &Change) -> bool {
        self.occurrences.len() == other.occurrences.len()
            && self.joints.len() == other.joints.len()
            && self.occurrences.iter().zip(&other.occurrences).all(|((i, a), (k, b))| i == k && same_matrix(a, b))
            && self.joints.iter().zip(&other.joints).all(|((i, (a, e)), (k, (b, f)))| i == k && same_values(a, b) && e == f)
    }
}

/// To the bit, as everywhere here: a solve's result can turn on the sign of a zero.
fn same_values(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits())
}

fn same_matrix(a: &Mat, b: &Mat) -> bool {
    a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| a.to_bits() == b.to_bits())
}

/// How much of the features is the same in two designs, for the solves of the timeline.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Same {
    All,
    /// All but what a Capture Position holds. The solves see that through the placements and
    /// joint values after the marker, which are compared there, and as parameters.
    ButCaptured,
}

fn same_step(a: &Feature, b: &Feature) -> Option<Same> {
    if same_feature(a, b) {
        return Some(Same::All);
    }
    let marker = |f: &Feature| matches!(f.kind, FeatureKind::CapturePosition { .. });
    (marker(a) && marker(b) && a.id == b.id && a.suppressed == b.suppressed && a.component == b.component).then_some(Same::ButCaptured)
}

/// Whether the solves of the timeline start from the same in `b`, its assembly written out as
/// `assembly`, as in the `last` evaluation; `None` when they don't.
fn same_inputs(last: &StepSolves, b: &Document, assembly: &str) -> Option<Same> {
    let a = &last.start;
    let placed = a.occurrences.iter().zip(&b.occurrences).all(|(a, b)| same_matrix(&a.transform, &b.transform));
    let offsets = a.body_offsets.values().zip(b.body_offsets.values()).all(|(a, b)| same_matrix(a, b));
    let assemblies = a.assembly == b.assembly && last.assembly == assembly;
    if !placed || !offsets || !assemblies || a.occurrences != b.occurrences || !same_beside_features(a, b) {
        return None;
    }
    if a.features.shared_with(&b.features) {
        return Some(Same::All);
    }
    if a.features.len() != b.features.len() {
        return None;
    }
    a.features.iter().zip(b.features.iter()).try_fold(Same::All, |same, (a, b)| match same_step(a, b)? {
        Same::All => Some(same),
        Same::ButCaptured => Some(Same::ButCaptured),
    })
}

/// Follows the solves of the last evaluation, and notes this one's for the next.
pub(super) struct Follower {
    /// This evaluation's start and its steps so far; while `following`, the last evaluation's
    /// steps still to come are behind them.
    solves: StepSolves,
    /// How many steps this evaluation has made or followed.
    done: usize,
    /// Every step so far was the last evaluation's.
    following: bool,
    /// Every parameter has the value it had in the last evaluation.
    same_parameters: bool,
    /// A step could not be kept: nothing after it is.
    ended: bool,
    /// The empty state the timeline starts from.
    first: Arc<ModelState>,
    /// The state the timeline has reached.
    reached: Arc<ModelState>,
}

impl Follower {
    /// For an evaluation whose steps start from `start` on the empty state `first`, its markers
    /// moving `moved` and starting the joints `late`. `None` for a design with welds: the parts
    /// they join come from a table that is filled in beside the design ([`Document::weld_touches`]).
    pub(super) fn new(
        last: Option<Arc<StepSolves>>,
        start: &Document,
        moved: &BTreeSet<u64>,
        late: &[(u64, usize, Vec<u64>)],
        first: &Arc<ModelState>,
    ) -> Option<Self> {
        if !start.welds.is_empty() {
            return None;
        }
        let assembly = format!("{:?}", start.assembly);
        let same = last.as_ref().filter(|last| last.moved == *moved && last.late == *late).and_then(|last| same_inputs(last, start, &assembly));
        let steps = match last {
            Some(last) if same.is_some() => Arc::try_unwrap(last).map_or_else(|last| last.steps.clone(), |last| last.steps),
            _ => Vec::new(),
        };
        Some(Follower {
            solves: StepSolves { start: start.clone(), assembly, moved: moved.clone(), late: late.to_vec(), steps },
            done: 0,
            following: same.is_some(),
            same_parameters: same == Some(Same::All),
            ended: false,
            first: first.clone(),
            reached: first.clone(),
        })
    }

    /// The timeline has reached `state`: the solves until the next call are on it.
    pub(super) fn reach(&mut self, state: &Arc<ModelState>) {
        self.reached = state.clone();
    }

    /// Where a solve on `state` is, when that is a state the next evaluation can tell again.
    fn at(&self, state: &ModelState) -> Option<At> {
        if std::ptr::eq(Arc::as_ptr(&self.first), state) {
            Some(At::Start)
        } else {
            std::ptr::eq(Arc::as_ptr(&self.reached), state).then(|| At::State(Arc::downgrade(&self.reached)))
        }
    }

    /// From here on this evaluation differs from the last one.
    fn part(&mut self) {
        self.following = false;
        self.solves.steps.truncate(self.done);
    }

    /// Change `doc` as the last evaluation's solve on `state` did, when this one is the same.
    /// Returns the joints it could not apply; `None` when the joints must be solved.
    pub(super) fn follow(&mut self, doc: &mut Document, state: &ModelState) -> Option<Vec<u64>> {
        if !self.following {
            return None;
        }
        let now = self.at(state);
        let next = self.solves.steps.get(self.done).filter(|step| {
            let same_state = match (&step.at, &now) {
                (At::Start, Some(At::Start)) => true,
                (At::State(then), Some(At::State(now))) => then.ptr_eq(now),
                _ => false,
            };
            same_state && (self.same_parameters || !step.read_parameters)
        });
        let Some(step) = next else {
            self.part();
            return None;
        };
        step.change.apply(doc);
        let failed = step.failed.clone();
        self.done += 1;
        Some(failed)
    }

    /// Where `doc` stands before a step, for [`Self::solved`] or [`Self::captured`]; `None` when
    /// no more steps are kept.
    pub(super) fn before(&self, doc: &Document) -> Option<Places> {
        (!self.ended).then(|| Places::of(doc))
    }

    /// Note a solve on `state` that took `doc` from `before`: `None` for one that may come out
    /// otherwise next time.
    pub(super) fn solved(&mut self, state: &ModelState, before: &Places, doc: &Document, solved: Option<Solved>) {
        match self.at(state).zip(solved) {
            Some((at, Solved { failed, read_parameters })) => {
                self.push(Step { at, change: before.change_to(doc), failed, read_parameters });
            }
            None => self.ended = true,
        }
    }

    /// Marker `id` took `doc` from `before`. The solves after it are followed only when it did
    /// the same in the last evaluation.
    pub(super) fn captured(&mut self, id: u64, before: &Places, doc: &Document) {
        let change = before.change_to(doc);
        if self.following {
            let last = self.solves.steps.get(self.done);
            if last.is_some_and(|step| matches!(step.at, At::Marker(then) if then == id) && step.change.same(&change)) {
                self.done += 1;
                return;
            }
            self.part();
        }
        self.push(Step { at: At::Marker(id), change, failed: Vec::new(), read_parameters: false });
    }

    fn push(&mut self, step: Step) {
        self.solves.steps.push(step);
        self.done += 1;
    }

    /// The steps of this evaluation, for the next.
    pub(super) fn finish(mut self) -> Arc<StepSolves> {
        self.solves.steps.truncate(self.done);
        Arc::new(self.solves)
    }
}

/// What a solve that can be kept came to, beside the placements and values it changed.
pub(super) struct Solved {
    /// The joints it could not apply.
    pub failed: Vec<u64>,
    pub read_parameters: bool,
}
