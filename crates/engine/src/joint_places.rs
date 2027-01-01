//! Where the joints have the parts they move, kept by the timeline's Capture Positions (#43507).
//!
//! A Capture Position records the values of the joints, which place the parts. That was all it
//! kept of a part a joint moved, so nothing said where the part stood before: the features made
//! before the joint could hold it, such as a cut across two parts that made the face it is on,
//! were built with the part where the joint had taken it. Now it keeps both ends. The part's
//! timeline start (`Occurrence::base_transform`) is where it stood before the joints moved it, and
//! the step has where the joints had it then ([`CapturedPlacement`]). While the joints hold the
//! part they place it, and its place on the step only says where they start from. When they no
//! longer do, it stays there.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use solidcraft_doc::joints::{self, JointKind, placement_moved};
use solidcraft_doc::{CapturedJoint, CapturedPlacement, Document, FeatureKind, JointPlaces, JointTie, Mat, mat_inverse, mat_mul};

use crate::{Result, Session, normalize_joint_exprs};

/// What the joints driven since they were last captured had before, for the next capture.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct JointBases {
    /// Each joint's values and expressions, before any Capture Position takes ownership of it.
    pub(crate) joints: BTreeMap<u64, (Vec<f64>, Vec<Option<String>>)>,
    /// Where each part they moved stood, for a part with no timeline start of its own yet.
    pub(crate) parts: BTreeMap<u64, Mat>,
}

impl JointBases {
    pub(crate) fn is_empty(&self) -> bool {
        self.joints.is_empty() && self.parts.is_empty()
    }
}

/// Joint `j` of `doc` as a Capture Position records it: the values it stands at (`now`:
/// [`joints::joint_values`]) and the expressions of those no motion link sets.
pub(crate) fn captured_joint(doc: &Document, now: &BTreeMap<u64, Vec<f64>>, j: &joints::Joint) -> CapturedJoint {
    let dofs = j.kind.dofs().len();
    let mut values = now.get(&j.id).unwrap_or(&j.values).clone();
    values.resize(dofs, 0.0);
    let mut exprs = normalize_joint_exprs(&j.exprs.values, dofs);
    for (i, slot) in exprs.iter_mut().enumerate() {
        if doc.assembly.links.iter().any(|l| (l.b, l.ib) == (j.id, i)) {
            *slot = None;
        }
    }
    CapturedJoint { joint: j.id, values, exprs: normalize_joint_exprs(&exprs, dofs) }
}

/// Write on the Capture Position `step` where each part in `parts` stands now.
pub(crate) fn place_parts(doc: &mut Document, step: u64, parts: &BTreeSet<u64>) {
    if parts.is_empty() {
        return;
    }
    let mut free = Vec::new();
    doc.replay_captured_moves(&doc.evaluation_values(), |_, f, at| {
        if f.id == step {
            free = at.to_vec();
        }
    });
    let places: Vec<CapturedPlacement> = (doc.occurrences.iter().zip(&free))
        .filter(|(o, _)| parts.contains(&o.id))
        .filter_map(|(o, free)| Some(CapturedPlacement { occurrence: o.id, by: mat_mul(&mat_inverse(free)?, &o.transform) }))
        .filter(|p| solidcraft_doc::is_placement(&p.by))
        .collect();
    if let Some(FeatureKind::CapturePosition { placed, .. }) = doc.feature_mut(step).map(|f| &mut f.kind) {
        for p in places {
            match placed.iter_mut().find(|had| had.occurrence == p.occurrence) {
                Some(had) => *had = p,
                None => placed.push(p),
            }
        }
    }
}

/// Those of `parts` that a Capture Position keeps a place of. A step that moves such a part keeps
/// its place too, which is not the move on top of the place before.
pub(crate) fn placed_of(doc: &Document, parts: impl Iterator<Item = u64>) -> BTreeSet<u64> {
    let placed = doc.all_placed_by_joints();
    parts.filter(|id| placed.contains_key(id)).collect()
}

/// `parts` and those held together with one of them, with what is placed inside them. What is
/// `grounded` holds no two parts together.
fn held_together(doc: &Document, ties: &[JointTie], grounded: &BTreeSet<u64>, parts: Vec<u64>) -> BTreeSet<u64> {
    let mut held: HashMap<u64, Vec<u64>> = HashMap::new();
    for t in ties {
        held.entry(t.a).or_default().push(t.b);
        held.entry(t.b).or_default().push(t.a);
    }
    let component: HashMap<u64, u64> = doc.occurrences.iter().map(|o| (o.id, o.component)).collect();
    let mut inside: HashMap<u64, Vec<u64>> = HashMap::new();
    for o in &doc.occurrences {
        inside.entry(o.parent).or_default().push(o.id);
    }
    let mut reached = BTreeSet::new();
    let mut walk = parts;
    while let Some(part) = walk.pop() {
        if part == 0 || !reached.insert(part) {
            continue;
        }
        walk.extend(component.get(&part).and_then(|c| inside.get(c)).into_iter().flatten());
        if !grounded.contains(&part) {
            walk.extend(held.get(&part).into_iter().flatten());
        }
    }
    reached
}

fn grounded(doc: &Document) -> BTreeSet<u64> {
    doc.occurrences.iter().filter(|o| o.grounded).map(|o| o.id).collect()
}

/// The ends of the joints among `ties` that `of` picks.
fn ends(ties: &[JointTie], of: impl Fn(u64) -> bool) -> Vec<u64> {
    ties.iter().filter(|t| t.joint.is_some_and(&of)).flat_map(|t| [t.a, t.b]).collect()
}

/// The joints and the parts of a design before something moves the joints.
pub(crate) struct JointsStood {
    joints: HashMap<u64, Stood>,
    parts: Vec<(u64, Mat)>,
}

/// A joint's values and expressions, and whether no capture has it yet.
struct Stood {
    values: Vec<f64>,
    exprs: Vec<Option<String>>,
    uncaptured: bool,
}

impl JointsStood {
    pub(crate) fn of(doc: &Document) -> Self {
        let moving = doc.assembly.joints.iter().filter(|j| j.kind != JointKind::Rigid);
        let joints = moving.map(|j| {
            let uncaptured = j.captured.is_none() || j.base_values.is_none();
            (j.id, Stood { values: j.values.clone(), exprs: joint_exprs(j), uncaptured })
        });
        Self { joints: joints.collect(), parts: doc.occurrences.iter().map(|o| (o.id, o.transform)).collect() }
    }

    /// The joints of `doc` that stand at other values than here.
    fn driven<'a>(&'a self, doc: &'a Document) -> impl Iterator<Item = (&'a joints::Joint, &'a Stood)> {
        let joints = doc.assembly.joints.iter().filter_map(|j| Some((j, self.joints.get(&j.id)?)));
        joints.filter(|(j, stood)| j.values != stood.values || joint_exprs(j) != stood.exprs)
    }

    /// The parts of `doc` that stand elsewhere than here, each with where it stood. Not a mirrored
    /// part: it has no place of its own, but follows the one it mirrors.
    fn moved(&self, doc: &Document) -> BTreeMap<u64, Mat> {
        let at: HashMap<u64, &Mat> = self.parts.iter().map(|(id, m)| (*id, m)).collect();
        let moved = doc.occurrences.iter().filter_map(|o| Some((o.id, **at.get(&o.id)?, o.transform)));
        let mirrored: HashSet<u64> = doc.assembly.mirrors.iter().map(|m| m.occurrence).collect();
        let moved = moved.filter(|(id, stood, now)| !mirrored.contains(id) && placement_moved(stood, now));
        moved.map(|(id, stood, _)| (id, stood)).collect()
    }
}

fn joint_exprs(j: &joints::Joint) -> Vec<Option<String>> {
    normalize_joint_exprs(&j.exprs.values, j.kind.dofs().len())
}

impl Session {
    /// The joints moved from where they `stood`: what the next capture needs of it is kept. In
    /// Assemble mode that is now: the move is captured where it is made, as a drag of a free part
    /// is (#26617), with any move the joints made before without a capture.
    pub(crate) fn joints_moved(&mut self, stood: &JointsStood) -> Result<()> {
        self.keep_joint_bases(stood);
        if !self.assembling() {
            return Ok(());
        }
        let moved = stood.moved(&self.doc);
        if moved.is_empty() && stood.driven(&self.doc).next().is_none() {
            return Ok(());
        }
        let mut parts = self.parts_moved_by_joints();
        for (id, stood) in moved {
            parts.entry(id).or_insert(stood);
        }
        let mut driven = self.uncaptured_joints();
        driven.extend(stood.driven(&self.doc).map(|(j, _)| j.id));
        crate::cmd::capture_with_jointed(self, &[], &parts, &driven.into_iter().collect::<Vec<_>>(), &[])?;
        // The joints stand as the move left them: the capture changed the timeline alone.
        self.joints_placed();
        Ok(())
    }

    /// The joints that stand at other values than the last capture of them has, or than before they
    /// were first driven.
    fn uncaptured_joints(&self) -> BTreeSet<u64> {
        let now = joints::joint_values(&self.doc.assembly);
        let bases = &self.pending_joint_bases.joints;
        let off = |j: &&joints::Joint| {
            bases.contains_key(&j.id) || j.captured.as_ref().is_some_and(|had| *had != captured_joint(&self.doc, &now, j).values)
        };
        self.doc.assembly.joints.iter().filter(off).map(|j| j.id).collect()
    }

    /// What the next Capture Position needs of a move of the joints from where they `stood`.
    pub(crate) fn keep_joint_bases(&mut self, stood: &JointsStood) {
        let mut bases = std::mem::take(&mut self.pending_joint_bases);
        for (j, was) in stood.driven(&self.doc).filter(|(_, was)| was.uncaptured) {
            bases.joints.entry(j.id).or_insert_with(|| (was.values.clone(), was.exprs.clone()));
        }
        let moved = stood.moved(&self.doc);
        for o in self.doc.occurrences.iter().filter(|o| o.base_transform.is_none()) {
            if let Some(was) = moved.get(&o.id) {
                bases.parts.entry(o.id).or_insert(*was);
            }
        }
        self.pending_joint_bases = bases;
    }

    /// The parts the joints have moved since the last capture, each with where it stood before.
    pub(crate) fn parts_moved_by_joints(&self) -> BTreeMap<u64, Mat> {
        let mut parts = self.pending_joint_bases.parts.clone();
        let timeline = self.model.resolved_occurrences();
        for o in self.doc.occurrences.iter().filter(|o| o.base_transform.is_some()) {
            if let Some(at) = timeline.get(&o.id).filter(|at| placement_moved(at, &o.transform)) {
                parts.entry(o.id).or_insert(*at);
            }
        }
        parts
    }

    /// Where a part stood before the joints moved it counts while they hold it and are not captured:
    /// one that was let go of since stands where it is for good.
    pub(crate) fn forget_starts_of_loose_parts(&mut self) {
        if self.pending_joint_bases.parts.is_empty() {
            return;
        }
        let off = self.uncaptured_joints();
        let ties = if off.is_empty() { Vec::new() } else { self.doc.joint_ties(&self.model.state(), &[]) };
        let held = held_together(&self.doc, &ties, &grounded(&self.doc), ends(&ties, |j| off.contains(&j)));
        self.pending_joint_bases.parts.retain(|id, _| held.contains(id));
    }

    /// Where the timeline has every part, and those the joints moved since without a capture before
    /// that.
    pub(crate) fn timeline_places(&self) -> BTreeMap<u64, Mat> {
        let timeline = self.model.resolved_occurrences();
        let at = |o: &solidcraft_doc::Occurrence| {
            let resolved = timeline.get(&o.id).filter(|_| o.base_transform.is_some());
            *resolved.or_else(|| self.pending_joint_bases.parts.get(&o.id)).unwrap_or(&o.transform)
        };
        self.doc.occurrences.iter().map(|o| (o.id, at(o))).collect()
    }

    /// The parts that the joints `given` to the Capture Position `step` moved are kept on it, as
    /// those of a capture of all joints are. `was`: [`Self::timeline_places`] before it; `started`:
    /// the parts that got their timeline start with it, where a joint may have had them already.
    pub(crate) fn keep_parts_of_given_joints(&mut self, step: u64, given: &BTreeSet<u64>, was: &BTreeMap<u64, Mat>, started: &BTreeSet<u64>) {
        self.refresh();
        let ties = self.doc.active_assembly().joint_ties(&self.model.state(), &[]);
        let held = held_together(&self.doc, &ties, &grounded(&self.doc), ends(&ties, |j| given.contains(&j)));
        let mirrored: HashSet<u64> = self.doc.assembly.mirrors.iter().map(|m| m.occurrence).collect();
        let now = self.model.resolved_occurrences();
        let moved =
            was.iter().filter(|(id, was)| held.contains(id) && !mirrored.contains(id) && now.get(id).is_some_and(|now| placement_moved(was, now)));
        let mut jointed: BTreeMap<u64, Mat> = moved.map(|(id, was)| (*id, *was)).collect();
        if !jointed.is_empty() {
            self.pending_joint_bases.parts.retain(|id, _| !jointed.contains_key(id));
            for o in self.doc_mut().occurrences.iter_mut().filter(|o| started.contains(&o.id) && jointed.contains_key(&o.id)) {
                o.base_transform = None;
            }
            self.start_jointed_parts(&mut jointed);
            place_parts(self.doc_mut(), step, &jointed.into_keys().collect());
        }
        self.keep_parts_that_follow(step);
    }

    /// The parts of the joints that the Capture Position `step` has follow an expression are kept on
    /// it where they don't move there yet: their parameters can move them later, from there on.
    pub(crate) fn keep_parts_that_follow(&mut self, step: u64) {
        let doc = &self.doc;
        let mut joints_before = HashMap::new();
        let mut follows = BTreeSet::new();
        for f in doc.features.iter().filter(|f| !f.suppressed) {
            let FeatureKind::CapturePosition { joints, .. } = &f.kind else { continue };
            if f.id == step {
                let typed = joints.iter().filter(|cj| cj.exprs.iter().any(Option::is_some));
                follows.extend(typed.filter(|cj| joints_before.get(&cj.joint) != Some(&&cj.exprs)).map(|cj| cj.joint));
                break;
            }
            joints_before.extend(joints.iter().map(|cj| (cj.joint, &cj.exprs)));
        }
        if follows.is_empty() {
            return;
        }
        let ties = doc.active_assembly().joint_ties(&self.model.state(), &[]);
        let fixed = grounded(doc);
        let mut parts = held_together(doc, &ties, &fixed, ends(&ties, |j| follows.contains(&j)));
        let mirrored: HashSet<u64> = doc.assembly.mirrors.iter().map(|m| m.occurrence).collect();
        let has = |id: &u64| matches!(doc.feature(step).map(|f| &f.kind), Some(FeatureKind::CapturePosition { placed, .. }) if placed.iter().any(|p| p.occurrence == *id));
        parts.retain(|id| !fixed.contains(id) && !mirrored.contains(id) && !has(id));
        let stand: BTreeMap<u64, Mat> = doc.occurrences.iter().filter(|o| parts.contains(&o.id)).map(|o| (o.id, o.transform)).collect();
        let doc = self.doc_mut();
        crate::cmd::keep_starts(doc, &stand);
        place_parts(doc, step, &parts);
    }

    /// The session went from `before` to another design of its history: where the joints had the
    /// parts there says nothing about a joint that is gone here. Only where the model is evaluated
    /// again for it; one that stays as it was (an item hidden, a colour) keeps its places.
    pub(crate) fn forget_joint_places_of(&mut self, before: &crate::Snapshot) {
        if !Arc::ptr_eq(&self.doc, &before.doc) && !self.render_only_change(before) {
            self.model.forget_joint_places();
        }
    }

    /// The parts that the joints moved since the last capture, when that is kept without a step of
    /// its own: each is where it stands now on the last step that keeps a place of it. Returns
    /// those parts by step.
    pub(crate) fn keep_joint_moves_on_last_captures(&mut self) -> BTreeMap<u64, BTreeSet<u64>> {
        let mut steps: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
        for part in self.parts_moved_by_joints().into_keys() {
            let mut active = self.doc.features.iter().take(self.doc.marker.unwrap_or(usize::MAX)).filter(|f| !f.suppressed);
            let keeps = |f: &&solidcraft_doc::Feature| matches!(&f.kind, FeatureKind::CapturePosition { placed, .. } if placed.iter().any(|p| p.occurrence == part));
            if let Some(step) = active.rfind(keeps) {
                steps.entry(step.id).or_default().insert(part);
            }
        }
        for (step, parts) in &steps {
            place_parts(self.doc_mut(), *step, parts);
        }
        steps
    }

    /// Each part the joints moved, with where it stood before, gets that as its timeline start if it
    /// has none yet.
    pub(crate) fn start_jointed_parts(&mut self, jointed: &mut BTreeMap<u64, Mat>) {
        let older = self.start_before_older_captures(jointed);
        let doc = self.doc_mut();
        crate::cmd::keep_starts(doc, jointed);
        for (step, parts) in older {
            place_parts(doc, step, &parts);
        }
    }

    /// Versions before #43507 captured the joints without the parts they moved. Such a part in
    /// `jointed` starts where its joints had it before the first of those captures, and is to be kept
    /// on them too: returned by step. Only where all the joints in its chain are older than they are:
    /// it may have been joined later to a chain that had moved by then.
    fn start_before_older_captures(&self, jointed: &mut BTreeMap<u64, Mat>) -> Vec<(u64, BTreeSet<u64>)> {
        let doc = &self.doc;
        let mut parts: BTreeSet<u64> =
            doc.occurrences.iter().filter(|o| o.base_transform.is_none() && jointed.contains_key(&o.id)).map(|o| o.id).collect();
        let captures = doc.features.iter().take(doc.marker.unwrap_or(usize::MAX)).filter(|f| !f.suppressed);
        let steps: Vec<(u64, BTreeSet<u64>)> = captures
            .filter_map(|f| match &f.kind {
                FeatureKind::CapturePosition { joints, .. } if !joints.is_empty() => Some((f.id, joints.iter().map(|cj| cj.joint).collect())),
                _ => None,
            })
            .collect();
        if parts.is_empty() || steps.is_empty() {
            return Vec::new();
        }
        let ties = doc.active_assembly().joint_ties(&self.model.state(), &[]);
        let fixed = grounded(doc);
        let mut older: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
        while let Some(part) = parts.pop_first() {
            let mut chain = held_together(doc, &ties, &fixed, vec![part]);
            chain.retain(|id| !fixed.contains(id));
            let joints: BTreeSet<u64> = ties.iter().filter(|t| chain.contains(&t.a) || chain.contains(&t.b)).filter_map(|t| t.joint).collect();
            let mut here: BTreeSet<u64> = parts.intersection(&chain).copied().collect();
            parts.retain(|id| !here.contains(id));
            here.insert(part);
            let holds: Vec<u64> = steps.iter().filter(|(_, captured)| !captured.is_disjoint(&joints)).map(|(step, _)| *step).collect();
            if joints.last().is_some_and(|newest| holds.iter().all(|step| step > newest)) {
                for step in holds {
                    older.entry(step).or_default().extend(&here);
                }
            }
        }
        let Some(before) = (!older.is_empty()).then(|| self.placed_before_captures()).flatten() else { return Vec::new() };
        let moved: BTreeSet<u64> = older.values().flatten().copied().collect();
        for o in before.occurrences.iter().filter(|o| moved.contains(&o.id)) {
            jointed.insert(o.id, o.transform);
        }
        older.into_iter().collect()
    }

    /// The design with its joints at the values they had before they were first captured or driven.
    fn placed_before_captures(&self) -> Option<Document> {
        let values = self.doc.evaluation_values();
        let mut doc = (*self.doc).clone();
        for j in doc.assembly.joints.iter_mut().filter(|j| j.kind != JointKind::Rigid) {
            let base = j.base_values.clone().map(|values| (values, j.base_exprs.clone()));
            let Some((stood, exprs)) = base.or_else(|| self.pending_joint_bases.joints.get(&j.id).cloned()) else { continue };
            let stood = CapturedJoint { joint: j.id, values: stood, exprs };
            let mut stood = solidcraft_doc::eval_captured_joint(&self.doc, &values, &stood).unwrap_or(stood).values;
            stood.resize(j.kind.dofs().len(), 0.0);
            joints::clamp(j, &mut stood);
            j.values = stood;
        }
        let held = joints::Held::new();
        let placed = joints::solve_holding_with_analysis(&doc, &self.model.state(), &held, joints::Analysis::Placement).grounded_placements();
        doc.with_joint_solution(&placed)
    }

    /// Before the model is evaluated: the parts that a joint placed which the design no longer has
    /// stay where they are ([`Self::keep_places`]).
    pub(crate) fn keep_places_of_gone_joints(&mut self) {
        // Every design without a kept place stops here.
        if self.model.joint_places().free.is_empty() {
            return;
        }
        let was = self.model.joint_places().clone();
        let now = self.doc.active_assembly().joint_ties(&self.model.state(), &[]);
        self.keep_places(&was, &now);
    }

    /// Evaluates the model, once more where that shows that a joint lost its hold, as one whose
    /// face is gone does: its parts stay where they are too.
    pub(crate) fn evaluate_keeping_joint_places(&mut self) -> bool {
        let was = (!self.model.joint_places().free.is_empty()).then(|| self.model.joint_places().clone());
        let evaluated = self.evaluate_with_drag();
        if let Some(was) = was.filter(|_| evaluated) {
            let now = self.model.joint_places().ties.clone();
            if self.keep_places(&was, &now) {
                self.evaluations = self.evaluations.saturating_add(1);
                self.model.evaluate_shared(&self.doc);
            }
        }
        evaluated
    }

    /// The parts that the joints placed in the last evaluation (`was`) and no longer do, with what
    /// holds parts together `now`: one was deleted or suppressed, it lost its face, or its part was
    /// grounded. Each stays where it is shown, and at each Capture Position where the joints had
    /// it then, which is written on those steps. Whether the design changed.
    ///
    /// Every refresh asks, so it is the same however a joint goes: by itself, with a component, a
    /// pattern's copy or a timeline folder, or in another configuration.
    fn keep_places(&mut self, was: &JointPlaces, now: &[JointTie]) -> bool {
        // Elsewhere in the history other joints hold, and none of them is lost.
        if was.marker != self.doc.marker {
            return false;
        }
        let now: BTreeSet<&JointTie> = now.iter().collect();
        let mut let_go: Vec<u64> = was.ties.iter().filter(|t| !now.contains(t)).flat_map(|t| [t.a, t.b]).collect();
        let grounded = self.doc.occurrences.iter().filter(|o| o.grounded && !was.grounded.contains(&o.id) && was.free.contains_key(&o.id));
        let fixed: BTreeSet<u64> = grounded.map(|o| o.id).collect();
        if let_go.is_empty() && fixed.is_empty() {
            return false;
        }
        let_go.retain(|o| !was.grounded.contains(o));
        let mut parts = held_together(&self.doc, &was.ties, &was.grounded, let_go);
        parts.retain(|part| was.free.contains_key(part));
        parts.extend(fixed);

        // A step that goes with the joint changes the timeline: its parts go where that has them.
        let stands = |step: &u64| !self.captures_going.contains(step) && self.doc.feature(*step).is_some_and(|f| !f.suppressed);
        let gone = was.at.iter().filter(|(step, _)| !stands(step)).flat_map(|(_, places)| places.iter().map(|p| p.occurrence));
        let gone: BTreeSet<u64> = gone.collect();
        let shown: BTreeMap<u64, Mat> = self
            .doc
            .occurrences
            .iter()
            .filter(|o| parts.contains(&o.id) && !gone.contains(&o.id))
            .filter_map(|o| Some((o.id, mat_mul(&mat_inverse(was.free.get(&o.id)?)?, &o.transform))))
            .filter(|(_, by)| solidcraft_doc::is_placement(by))
            .collect();

        let mut doc = (*self.doc).clone();
        let mut changed = false;
        for (step, places) in &was.at {
            let Some(FeatureKind::CapturePosition { placed, .. }) = doc.feature_mut(*step).map(|f| &mut f.kind) else { continue };
            for p in places.iter().filter(|p| parts.contains(&p.occurrence)) {
                if let Some(had) = placed.iter_mut().find(|had| had.occurrence == p.occurrence && placement_moved(&had.by, &p.by)) {
                    had.by = p.by;
                    changed = true;
                }
            }
        }
        if changed {
            *self.doc_mut() = doc;
        }
        self.keep_shown(shown, was) || changed
    }

    /// Each part in `shown` stays at its place there ([`CapturedPlacement::by`]) from the history
    /// marker on, where the last Capture Position has it elsewhere: a joint was driven since
    /// without a capture, or what it is on changed. The other joints that held it (`was`) and were
    /// driven too are captured with it, or they would take it back.
    fn keep_shown(&mut self, mut shown: BTreeMap<u64, Mat>, was: &JointPlaces) -> bool {
        let kept = self.doc.all_placed_by_joints();
        shown.retain(|id, by| kept.get(id).is_some_and(|had| placement_moved(had, by)));
        if shown.is_empty() {
            return false;
        }
        let held: BTreeSet<u64> = was.ties.iter().filter(|t| shown.contains_key(&t.a) || shown.contains_key(&t.b)).filter_map(|t| t.joint).collect();
        let joints: Vec<u64> = self.uncaptured_joints().intersection(&held).copied().collect();
        let (doc, bases) = (self.doc.clone(), self.pending_joint_bases.clone());
        let free = doc.replay_captured_moves(&doc.evaluation_values(), |_, _, _| {});
        for (o, free) in self.doc_mut().occurrences.iter_mut().zip(&free) {
            if let Some(by) = shown.get(&o.id) {
                o.transform = mat_mul(free, by);
            }
        }
        if crate::cmd::capture_with_jointed(self, &[], &shown, &joints, &[]).is_err() {
            // No room for another step: the parts go where the last one has them.
            self.set_doc((*doc).clone());
            self.pending_joint_bases = bases;
            return false;
        }
        true
    }
}
