//! Retain a proven evaluation across changes to assembly placement. Kinds not classified yet
//! and any cross-component or external-placement reference use the ordinary evaluator.
//! [`placement_local_feature_in`] names every feature kind, with no catch-all: a new kind must be
//! given a rule, after checking all of its inputs, or listed as not classified.

use super::{AxisRef, Document, Feature, FeatureId, FeatureKind, Model, ModelBody, ModelState, Operation, PlaneRef, ScaleAbout};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};

#[derive(Clone, Debug)]
pub(super) struct Inputs {
    document: Arc<Document>,
    state: Weak<ModelState>,
}

impl Model {
    /// Geometry a settled, component-local joint graph would read at every Capture
    /// Position. The caller must check this same state was retained after evaluation:
    /// changing a marker's parameters can invalidate an earlier feature.
    pub fn capture_joint_geometry(&self, doc: &Document) -> Option<(u64, Arc<ModelState>)> {
        use crate::joints::Snap;
        // CaptureStepper can solve before more geometry arrives on a loop, before
        // changing an existing body, or before a feature reads a placement. Admit
        // only independent additions, with the joint inputs complete at marker one.
        if super::has_joint_loops(doc) {
            return None;
        }
        let components = doc.features.iter().map(|f| (f.id, f.component)).collect();
        let owners = super::FeatureComponents::new(doc);
        let mut first = None;
        let mut later_sketches = HashSet::new();
        let mut later_parts = HashSet::new();
        for (i, f) in doc.features.iter().enumerate() {
            if matches!(f.kind, FeatureKind::CapturePosition { .. }) {
                first.get_or_insert(f.id);
                continue;
            }
            if f.suppressed || f.profile_frame.is_some() || !local_geometry(f, &components) {
                return None;
            }
            let before = i.checked_sub(1).and_then(|n| self.results.get(n)).map_or(&self.empty, |r| &r.state);
            if super::placement_digest(doc, f, Some(before), &owners) != 0 {
                return None;
            }
            if first.is_some() {
                match f.kind {
                    FeatureKind::Sketch { .. } => {
                        later_sketches.insert(f.id);
                    }
                    // Imports and legacy transfers can give bodies to other parts.
                    FeatureKind::Import { .. } | FeatureKind::MeshImport { .. } => return None,
                    _ if doc.body_components.is_empty() => {
                        later_parts.insert(f.component);
                    }
                    _ => return None,
                }
            }
        }
        let marker = first?;
        // Index once even when many independent features separate the markers.
        let mut later = HashSet::new();
        if !later_parts.is_empty() {
            later.extend(doc.occurrences.iter().filter(|o| later_parts.contains(&o.component)).map(|o| o.id));
            if later_parts.contains(&0) {
                later.insert(0);
            }
        }
        if doc
            .assembly
            .joints
            .iter()
            .flat_map(|j| [&j.a, &j.b])
            .any(|o| later.contains(&o.occurrence) || matches!(o.snap, Snap::SketchPoint { sketch, .. } if later_sketches.contains(&sketch)))
        {
            return None;
        }
        Some((marker, self.state_before(marker)))
    }

    /// Evaluate a shared document, retaining a proof for subsequent placement-only changes.
    /// Returns whether the timeline was evaluated. The normal `evaluate` remains available
    /// for callers without a shared document and invalidates this proof.
    ///
    /// Only explicitly supported component-local geometry qualifies. Cross-component references,
    /// geometry edits, unknown feature kinds, stale/primed results and `no_cache` continue
    /// through the ordinary evaluator.
    pub fn evaluate_shared(&mut self, doc: &Arc<Document>) -> bool {
        if self.is_shown_only() {
            return false;
        }
        let reusable = !self.no_cache
            && self.primed.is_empty()
            && !doc.has_capture_position_timeline()
            && !self.has_pending_import_checks()
            && self.placement_inputs.as_ref().is_some_and(|inputs| {
                inputs.state.upgrade().is_some_and(|state| Arc::ptr_eq(&state, &self.state()))
                    && !self.is_stale()
                    && (Arc::ptr_eq(doc, &inputs.document) || (same_geometry_inputs(doc, &inputs.document) && invertible_placements(doc)))
            });
        // Or the checks of the last evaluation still run ([`Model::set_background_checks`]) and
        // `doc` is what it evaluated: evaluating again would keep every result, after waiting
        // for the checks.
        if reusable || (!self.no_cache && self.checking_features() && self.is_current(doc)) {
            self.last_recomputed = 0;
            self.last_restored = 0;
            return false;
        }
        self.evaluate(doc);
        self.mark_fingerprinted(doc);
        if !self.no_cache && self.primed.is_empty() && self.placement_local && invertible_placements(doc) {
            self.placement_inputs = Some(Inputs { document: doc.clone(), state: Arc::downgrade(&self.state()) });
        }
        true
    }

    /// [`Model::refingerprint`] for a shared document: a proof that held for the results before
    /// is kept for `doc`, since nothing was built differently (pinned body names, say). The
    /// first `keep` results keep their fingerprints: [`Model::pinned_prefix`] of the document
    /// before the pins, or 0. Nothing built differently, nothing read differently: the parameter
    /// values are those the evaluation just read, and are not worked out again.
    pub fn refingerprint_shared(&mut self, doc: &Arc<Document>, keep: usize) {
        let proven = !self.no_cache
            && self.primed.is_empty()
            && self.placement_inputs.as_ref().is_some_and(|inputs| inputs.state.upgrade().is_some_and(|state| Arc::ptr_eq(&state, &self.state())))
            && !self.is_stale();
        let known = self.evaluated_values.clone();
        #[cfg(test)]
        if let Some(known) = &known {
            // Worked out apart from the counts a test reads of this call.
            let (afresh, _) = super::cost_tests::measure(|| super::evaluation_values(doc).0);
            assert_eq!(**known, afresh, "refingerprint_shared: the parameters changed since the evaluation");
        }
        self.refingerprint_with(doc, keep, known);
        self.keep_tail_pinned(doc, keep);
        self.mark_fingerprinted(doc);
        if proven && self.placement_local && invertible_placements(doc) {
            self.placement_inputs = Some(Inputs { document: doc.clone(), state: Arc::downgrade(&self.state()) });
        }
    }
}

fn invertible_placements(doc: &Document) -> bool {
    doc.occurrences.iter().all(|o| crate::mat_inverse(&o.transform).is_some())
}

pub(super) fn local_plane(plane: &PlaneRef, depth: usize) -> bool {
    if depth > crate::MAX_PLACEMENT_DEPTH {
        return false;
    }
    match plane {
        PlaneRef::Origin { name: _ } | PlaneRef::Custom { plane: _ } | PlaneRef::Placed { origin: _, x_dir: _, y_dir: _ } => true,
        PlaneRef::Offset { base, distance: _ }
        | PlaneRef::Flipped { base, about_y: _ }
        | PlaneRef::AtAngle { base, axis_origin: _, axis_dir: _, angle: _, line: None, pivot: None, .. } => local_plane(base, depth + 1),
        _ => false,
    }
}

/// Whether no feature after the mirror `f` can cut, join or otherwise build on bodies: only
/// features that read none, and further mirrors, which copy them. A boolean depends on how a
/// copy's revolved faces are turned, so a copy it may reach is made with
/// [`solidcraft_kernel::transform_matrix`]; one that is only shown needs no search for that. It
/// depends on the design alone, so a design evaluates the same however it was reached.
pub(super) fn copies_only_shown(doc: &Document, f: &Feature) -> bool {
    let mut later = doc.features.iter().skip_while(|g| g.id != f.id).skip(1);
    let mut components = HashMap::with_capacity(doc.features.len());
    for g in &doc.features {
        components.entry(g.id).or_insert(g.component);
    }
    let copies = |g: &Feature| matches!(&g.kind, FeatureKind::Mirror { features, combine: false, .. } if features.is_empty());
    later.all(|g| copies(g) || local_geometry(g, &components))
}

/// Whether `f` creates geometry purely from local inputs without reading any existing bodies
/// (used by [`copies_only_shown`] and [`super::reads_none_of`]).
pub(super) fn local_geometry(f: &Feature, components: &HashMap<u64, u64>) -> bool {
    // Persistent picked-face/edge attachments can move an otherwise literal input.
    if !f.face_names.is_empty() || !f.edge_names.is_empty() || !f.edge_refs.is_empty() {
        return false;
    }
    match &f.kind {
        // A cylinder placed by reference edges follows the body it stands on.
        FeatureKind::Cylinder { references, .. } if !references.is_empty() => false,
        FeatureKind::Box { corner: _, length: _, width: _, height: _, operation: Operation::NewBody, centred: _, turn: _ }
        | FeatureKind::Cylinder { base: _, axis: _, radius: _, height: _, operation: Operation::NewBody, references: _ }
        | FeatureKind::Sphere { center: _, radius: _, operation: Operation::NewBody }
        | FeatureKind::Torus { center: _, major: _, minor: _, operation: Operation::NewBody }
        | FeatureKind::Wedge {
            corner: _,
            length: _,
            width: _,
            height: _,
            top_x_min: _,
            top_x_max: _,
            top_z_min: _,
            top_z_max: _,
            operation: Operation::NewBody,
            turn: _,
        }
        | FeatureKind::Import { file: _, step: _, components: _, skip: _, records: _, body_index: _ }
        | FeatureKind::MeshImport { file: _, meshes: _ } => true,
        FeatureKind::Sketch { plane, sketch } => sketch.links.is_empty() && sketch.wires.is_empty() && local_plane(plane, 0),
        FeatureKind::Extrude { sketch, profiles: _, extent, operation: Operation::NewBody, targets: _, target_features: _, thin: _ } => {
            let crate::Extent {
                distance: _,
                convention: _,
                direction: _,
                distance2: _,
                start_offset: _,
                symmetric_offset: _,
                through_all,
                second_follows_first: _,
                through_all_to_corner: _,
                through_all_by_direction: _,
                taper: _,
                taper2: _,
                profile_offset: _,
                to,
                to_offset: _,
                through_all2,
                to2,
                to_offset2: _,
                from,
                corner: _,
                to_body_apart: _,
                from_level: _,
                pick_clamped: _,
                from_curved_level: _,
                picked_placements: _,
                one_sided_direction: _,
                to_ref: _,
                from_ref: _,
                to2_ref: _,
                extend_to_face: _,
                to_snapped_face: _,
                to_guessed_end: _,
                to_next,
            } = extent;
            to.is_none()
                && from.is_none()
                && !through_all
                && !through_all2
                && !to_next
                && to2.is_none()
                && components.get(&sketch.0) == Some(&f.component)
        }
        _ => false,
    }
}

fn no_face_attachments(f: &Feature) -> bool {
    f.face_names.iter().all(String::is_empty)
}

fn no_edge_attachments(f: &Feature) -> bool {
    f.edge_names.iter().all(String::is_empty) && f.edge_refs.is_empty()
}

fn no_attachments(f: &Feature) -> bool {
    no_face_attachments(f) && no_edge_attachments(f)
}

/// [`no_attachments`] for a Sweep or Pipe along a body's edges: it keeps the name of each edge in
/// `edge_names` (#35212), looked up on that body alone, which its caller has found in the feature's
/// own part and so turns with it: the names tie the feature to nothing outside it.
fn no_attachments_but_path_names(f: &Feature) -> bool {
    no_face_attachments(f) && f.edge_refs.is_empty()
}

/// What a feature did to the bodies, by position in the body lists of the state before it and
/// the state after it: bodies it changed (before, after), removed (before) and created (after).
#[derive(Debug, Default)]
struct BodyDiff {
    changed: Vec<(usize, usize)>,
    removed: Vec<usize>,
    created: Vec<usize>,
}

/// The two states a [`BodyDiff`] was found between, held so that their addresses name them for as
/// long as the diff is kept.
#[derive(Clone, Debug)]
struct KeptDiff {
    _before: Arc<ModelState>,
    _after: Arc<ModelState>,
    diff: Option<Arc<BodyDiff>>,
    used: bool,
}

/// The body a stored face name finds in a state ([`crate::name_lookup::face_body`]), as its position
/// in the state's bodies, with the state held so that its address names it.
#[derive(Clone, Debug)]
struct KeptFace {
    body: Option<usize>,
    used: bool,
}

/// The face names looked up in one state, by name, with the state held.
#[derive(Clone, Debug)]
struct KeptFaces {
    _state: Arc<ModelState>,
    by_name: HashMap<String, KeptFace>,
}

/// What the last evaluation's proof found out about its states, kept for the next one
/// ([`Owners`]): the [`BodyDiff`] of each feature and the body each face name finds. A feature that
/// evaluation took from its cache stands between the very same two states again, and both are
/// facts about those states alone, so they are not worked out again. Walking every body of every
/// feature's states made a command at the end of a large design cost features x bodies (#33257).
#[derive(Clone, Debug, Default)]
pub(super) struct Diffs {
    diffs: HashMap<(usize, usize), KeptDiff>,
    faces: HashMap<usize, KeptFaces>,
}

/// The component of each feature of the document ([`Document::feature`]'s first of an id), as the
/// proof of each feature reads it, with the diffs it keeps between evaluations. It reads as the
/// table.
pub(super) struct Owners<'a> {
    table: &'a HashMap<u64, u64>,
    kept: RefCell<Diffs>,
    /// The states of the feature being proved, as shared states: what the diff is kept under.
    at: RefCell<Option<(Arc<ModelState>, Arc<ModelState>)>>,
}

impl std::ops::Deref for Owners<'_> {
    type Target = HashMap<u64, u64>;
    fn deref(&self) -> &HashMap<u64, u64> {
        self.table
    }
}

impl<'a> Owners<'a> {
    /// The table with nothing kept: every diff is worked out.
    #[cfg(test)]
    pub(super) fn plain(table: &'a HashMap<u64, u64>) -> Self {
        Self::new(table, Diffs::default())
    }

    pub(super) fn new(table: &'a HashMap<u64, u64>, kept: Diffs) -> Self {
        Self { table, kept: RefCell::new(kept), at: RefCell::new(None) }
    }

    /// The next feature stands between these two states.
    pub(super) fn at(&self, before: &Arc<ModelState>, after: &Arc<ModelState>) {
        *self.at.borrow_mut() = Some((before.clone(), after.clone()));
    }

    /// The diffs this pass used, for the next one; the rest are let go with their states.
    pub(super) fn finish(self) -> Diffs {
        let mut kept = self.kept.into_inner();
        kept.diffs.retain(|_, k| k.used);
        kept.faces.values_mut().for_each(|k| k.by_name.retain(|_, n| n.used));
        kept.faces.retain(|_, k| !k.by_name.is_empty());
        kept.diffs.values_mut().for_each(|k| k.used = false);
        kept.faces.values_mut().flat_map(|k| k.by_name.values_mut()).for_each(|n| n.used = false);
        kept
    }

    /// The state of the feature being proved that `st` is, shared.
    fn shared(&self, st: &ModelState) -> Option<Arc<ModelState>> {
        let at = self.at.borrow();
        let (b, a) = at.as_ref()?;
        [b, a].into_iter().find(|s| std::ptr::eq(Arc::as_ptr(s), st)).cloned()
    }

    /// The position in `st`'s bodies of the body the face name `name` finds, as
    /// [`crate::name_lookup::face_body`]: it looks over every body of the state.
    fn face_body_index(&self, st: &ModelState, name: &str) -> Option<usize> {
        let find = || {
            #[cfg(test)]
            super::cost_tests::count(|c| c.placement_body_walks += st.bodies.len());
            let body = crate::name_lookup::face_body(st, name)?;
            st.bodies.iter().position(|b| std::ptr::eq(b, body))
        };
        let Some(shared) = self.shared(st) else { return find() };
        let mut kept = self.kept.borrow_mut();
        let in_state = kept.faces.entry(Arc::as_ptr(&shared) as usize).or_insert_with(|| KeptFaces { _state: shared, by_name: HashMap::new() });
        if let Some(found) = in_state.by_name.get_mut(name) {
            found.used = true;
            return found.body;
        }
        let body = find();
        in_state.by_name.insert(name.to_string(), KeptFace { body, used: true });
        body
    }

    /// What a feature between `before` and `after` did to the bodies; `None` when two bodies of a
    /// state share a name.
    fn diff(&self, before: &ModelState, after: &ModelState) -> Option<Arc<BodyDiff>> {
        if let Some((b, a)) = self.at.borrow().as_ref()
            && std::ptr::eq(Arc::as_ptr(b), before)
            && std::ptr::eq(Arc::as_ptr(a), after)
        {
            let key = (Arc::as_ptr(b) as usize, Arc::as_ptr(a) as usize);
            let mut kept = self.kept.borrow_mut();
            let entry = kept.diffs.entry(key).or_insert_with(|| KeptDiff {
                _before: b.clone(),
                _after: a.clone(),
                diff: body_diff(before, after).map(Arc::new),
                used: false,
            });
            entry.used = true;
            return entry.diff.clone();
        }
        body_diff(before, after).map(Arc::new)
    }
}

/// What a feature did to the bodies between `before` and `after`: every body of both states is
/// walked. `None` when two bodies of a state share a name.
fn body_diff(before: &ModelState, after: &ModelState) -> Option<BodyDiff> {
    #[cfg(test)]
    super::cost_tests::count(|c| c.placement_body_walks += before.bodies.len() + after.bodies.len());
    let before_by_name: HashMap<&str, usize> = before.bodies.iter().enumerate().map(|(i, b)| (b.name.as_str(), i)).collect();
    let after_by_name: HashMap<&str, usize> = after.bodies.iter().enumerate().map(|(i, b)| (b.name.as_str(), i)).collect();
    if before_by_name.len() != before.bodies.len() || after_by_name.len() != after.bodies.len() {
        return None;
    }
    let mut diff = BodyDiff::default();
    for (i, old) in before.bodies.iter().enumerate() {
        match after_by_name.get(old.name.as_str()) {
            Some(&j) if after.bodies[j].body.same(&old.body) => {}
            Some(&j) => diff.changed.push((i, j)),
            None => diff.removed.push(i),
        }
    }
    for (j, now) in after.bodies.iter().enumerate() {
        if !before_by_name.contains_key(now.name.as_str()) {
            diff.created.push(j);
        }
    }
    Some(diff)
}

/// [`Document::model_body_component`] of `body`, its feature's component taken from `components`
/// (every feature of `doc`, the first of an id as [`Document::feature`] finds it) instead of
/// searching the timeline: [`placement_local_feature_in`] asks it of every body of every state.
pub(super) fn body_component(doc: &Document, components: &HashMap<u64, u64>, body: &ModelBody) -> u64 {
    doc.model_body_component_with(body, |f| components.get(&f).copied())
}

fn owned(doc: &Document, components: &Owners, body: &ModelBody, own: u64) -> bool {
    body.component == own && body_component(doc, components, body) == own
}

fn body_owned_by(doc: &Document, components: &Owners, st: &ModelState, name: &str, own: u64) -> bool {
    st.body(name).is_some_and(|b| owned(doc, components, b, own))
}

fn own_sketch(doc: &Document, components: &Owners, sketch: u64, own: u64) -> bool {
    components.get(&sketch) == Some(&own) && doc.sketch(sketch).is_ok_and(|s| s.wires.is_empty())
}

/// Whether every cosmetic thread record `f` made is on a body of component `own`: a thread, or a
/// pattern's or mirror's copy of one, looks on other components' bodies when its own have no face there.
fn threads_owned_by(doc: &Document, components: &Owners, after: &ModelState, f: &Feature, own: u64) -> bool {
    after.threads.iter().filter(|t| t.feature == f.id).all(|t| body_owned_by(doc, components, after, &t.body, own))
}

pub(super) fn face_names_owned_by(doc: &Document, components: &Owners, st: &ModelState, f: &Feature, own: u64) -> bool {
    f.face_names
        .iter()
        .filter(|n| !n.is_empty())
        .all(|n| components.face_body_index(st, n).and_then(|i| st.bodies.get(i)).is_some_and(|b| owned(doc, components, b, own)))
}

/// Whether every body modified, removed, or created between `before` and `after` belongs strictly
/// to component `own` (and, when `require_any` is true, at least one body in `own` changed).
pub(super) fn modified_or_created_bodies_owned_by(
    doc: &Document,
    components: &Owners,
    before: &ModelState,
    after: &ModelState,
    own: u64,
    require_any: bool,
) -> bool {
    let own_body = |b: &ModelBody| owned(doc, components, b, own);
    let Some(diff) = components.diff(before, after) else { return false };
    let any = !(diff.changed.is_empty() && diff.removed.is_empty() && diff.created.is_empty());
    diff.changed.iter().all(|&(i, j)| own_body(&before.bodies[i]) && own_body(&after.bodies[j]))
        && diff.removed.iter().all(|&i| own_body(&before.bodies[i]))
        && diff.created.iter().all(|&j| own_body(&after.bodies[j]))
        && (!require_any || any)
}

fn boolean_targets_local(doc: &Document, components: &Owners, st: &ModelState, scope: &Feature, op: Operation, targets: &[String]) -> bool {
    let effective: &[String] = if targets.is_empty() { &scope.participants } else { targets };
    if op == Operation::NewBody {
        return effective.iter().all(|n| n != "*" && body_owned_by(doc, components, st, n, scope.component));
    }
    if effective.iter().any(|n| n == "*") {
        return false;
    }
    if effective.is_empty() {
        st.bodies.iter().filter(|b| b.in_default_scope(scope)).all(|b| owned(doc, components, b, scope.component))
    } else {
        effective.iter().all(|n| body_owned_by(doc, components, st, n, scope.component))
    }
}

fn boolean_body_targets_local(
    doc: &Document,
    components: &Owners,
    st: &ModelState,
    scope: &Feature,
    op: Operation,
    targets: &[crate::BodyName],
) -> bool {
    if targets.is_empty() {
        return boolean_targets_local(doc, components, st, scope, op, &[]);
    }
    if targets.iter().any(|n| n.0 == "*") {
        return false;
    }
    targets.iter().all(|n| body_owned_by(doc, components, st, &n.0, scope.component))
}

fn local_axis(doc: &Document, components: &Owners, axis: &AxisRef, own: u64) -> bool {
    match axis {
        AxisRef::SketchAxis { axis: _ }
        | AxisRef::World { axis: _ }
        | AxisRef::Line { origin: _, dir: _ }
        | AxisRef::SketchLine { curve: _, sketch: None } => true,
        AxisRef::SketchLine { curve: _, sketch: Some(sketch) } => own_sketch(doc, components, *sketch, own),
        AxisRef::Model { .. } | AxisRef::Construction { .. } => false,
    }
}

fn local_pattern_kind(doc: &Document, before: &ModelState, components: &Owners, pattern: &crate::PatternKind, own: u64) -> bool {
    match pattern {
        crate::PatternKind::Rectangular {
            dir1: _,
            count1: _,
            spacing1: _,
            dir2: _,
            count2: _,
            spacing2: _,
            alignment: _,
            alignment2: _,
            reversed: _,
            reversed2: _,
            distance1: _,
            distance2: _,
            extent1: _,
            extent2: _,
            copy_at_end1: _,
            copy_at_end2: _,
            spacing_list1: _,
            spacing_list2: _,
            reference1,
            reference2,
            skip: _,
            skip_members: _,
        } => reference1.is_none() && reference2.is_none(),
        crate::PatternKind::Circular {
            origin: _,
            axis: _,
            count: _,
            angle: _,
            alignment: _,
            reversed: _,
            axis_ref,
            axis_feature,
            skip: _,
            skip_members: _,
        } => axis_ref.is_none() && axis_feature.is_none(),
        crate::PatternKind::Path {
            path_sketch,
            path: _,
            path_body,
            path_edges: _,
            count: _,
            spacing: _,
            extent: _,
            flip: _,
            orient: _,
            start: _,
            start_fraction: _,
            follow_frame: _,
            // Bodies: where they sit, which the caller requires to be local. Features: their
            // tools, which `local_replayed_features` requires to be local (#18476).
            even_spacing: _,
            from_seed: _,
            skip: _,
            skip_members: _,
            straight_spacing: _,
        } => match path_body {
            Some(body) => body_owned_by(doc, components, before, &body.0, own),
            None => own_sketch(doc, components, path_sketch.0, own),
        },
    }
}

fn local_replayed_features(
    doc: &Document,
    components: &Owners,
    f: &Feature,
    before: &ModelState,
    after: &ModelState,
    features: &[FeatureId],
) -> bool {
    if features.is_empty() || !features.iter().all(|id| super::source_feature(doc, *id).is_ok()) {
        return false;
    }
    let sources = super::replayed_sources(doc, features);
    if sources.is_empty() {
        return false;
    }
    for src in &sources {
        if src.component != f.component
            || super::kept_in(doc, before, f.component, src).is_some()
            || crate::body_transfer::carried_between(doc, src.id, f.id, &[]).1.is_some_and(|c| c != f.component)
        {
            return false;
        }
        match &src.kind {
            FeatureKind::Pattern { features: inner, bodies, components: pat_components, .. }
                if bodies.is_empty() && pat_components.is_empty() && !inner.iter().all(|id| super::source_feature(doc, *id).is_ok()) =>
            {
                return false;
            }
            FeatureKind::Pattern { bodies, placements, .. }
                if !bodies.is_empty()
                    && (!placements.is_empty() || !bodies.iter().all(|b| body_owned_by(doc, components, before, &b.0, f.component))) =>
            {
                return false;
            }
            FeatureKind::Mirror { features: inner, bodies, .. }
                if bodies.is_empty() && !inner.iter().all(|id| super::source_feature(doc, *id).is_ok()) =>
            {
                return false;
            }
            _ => {}
        }
        if let Some(tc) = super::tools_component(doc, src) {
            if tc != f.component {
                return false;
            }
            let (op, targets, scope) = super::copy_targets(doc, before, f, src);
            if scope.component != f.component || !boolean_targets_local(doc, components, before, &scope, op, &targets) {
                return false;
            }
        }
    }
    modified_or_created_bodies_owned_by(doc, components, before, after, f.component, false)
        && threads_owned_by(doc, components, after, f, f.component)
}

/// Whether `f`'s evaluation (from `before` to `after`) depends strictly on geometry and inputs
/// inside `f.component`, with zero cross-component or external-placement references.
///
/// Any unknown variant or any reference outside `f.component` conservatively returns `false`,
/// keeping the design on the ordinary evaluation path. `components` holds the component of every
/// feature of `doc`, the first of an id ([`Document::feature`]'s).
#[cfg(test)]
pub(super) fn placement_local_feature(doc: &Document, f: &Feature, before: &ModelState, after: &ModelState, components: &HashMap<u64, u64>) -> bool {
    placement_local_feature_in(doc, f, before, after, &Owners::plain(components))
}

/// Whether `f` is placement-local, with the diffs and face lookups a pass keeps ([`Owners`]).
pub(super) fn placement_local_feature_in(doc: &Document, f: &Feature, before: &ModelState, after: &ModelState, components: &Owners) -> bool {
    if f.profile_frame.is_some() {
        return false;
    }
    match &f.kind {
        // It reads its anchors' placements from the root.
        FeatureKind::CableBody { .. } => false,
        FeatureKind::Import { file: _, step: _, components: _, skip: _, records: _, body_index: _ }
        | FeatureKind::MeshImport { file: _, meshes: _ }
        // A given net is stored in its component's frame and reads nothing of the model.
        | FeatureKind::SurfaceFromNet { net: _ } => no_attachments(f),
        FeatureKind::Sketch { plane, sketch } => {
            no_attachments(f)
                && sketch.links.is_empty()
                && sketch.wires.is_empty()
                && sketch.wire_constraints.iter().all(|c| c.kind.model_plane().is_none())
                && local_plane(plane, 0)
        }
        FeatureKind::Box { corner: _, length: _, width: _, height: _, operation, centred: _, turn: _ }
        | FeatureKind::Sphere { center: _, radius: _, operation }
        | FeatureKind::Torus { center: _, major: _, minor: _, operation }
        | FeatureKind::Wedge {
            corner: _,
            length: _,
            width: _,
            height: _,
            top_x_min: _,
            top_x_max: _,
            top_z_min: _,
            top_z_max: _,
            operation,
            turn: _,
        } => no_attachments(f) && boolean_targets_local(doc, components, before, f, *operation, &[]),
        FeatureKind::Cylinder { base: _, axis: _, radius: _, height: _, operation, references }
        | FeatureKind::Cone { base: _, axis: _, radius: _, top_radius: _, height: _, operation, references } => {
            no_attachments(f) && references.is_empty() && boolean_targets_local(doc, components, before, f, *operation, &[])
        }
        FeatureKind::Extrude { sketch, profiles: _, extent, operation, targets, target_features, thin: _ } => {
            let crate::Extent {
                distance: _,
                convention: _,
                direction: _,
                distance2: _,
                start_offset: _,
                symmetric_offset: _,
                through_all: _,
                second_follows_first: _,
                taper: _,
                taper2: _,
                profile_offset: _,
                corner: _,
                to,
                to_offset: _,
                from,
                through_all2: _,
                to2,
                to_offset2: _,
                from_level: _,
                pick_clamped: _,
                from_curved_level: _,
                to_body_apart: _,
                picked_placements,
                one_sided_direction: _,
                to_ref,
                from_ref,
                to2_ref,
                extend_to_face: _,
                to_snapped_face: _,
                to_guessed_end: _,
                to_next,
                through_all_to_corner: _,
                through_all_by_direction: _,
            } = extent;
            no_attachments(f)
                && target_features.is_empty()
                && to.is_none()
                && from.is_none()
                && to2.is_none()
                && !to_next
                && to_ref.is_none()
                && from_ref.is_none()
                && to2_ref.is_none()
                && picked_placements.is_empty()
                && own_sketch(doc, components, sketch.0, f.component)
                && boolean_body_targets_local(doc, components, before, f, *operation, targets)
        }
        FeatureKind::Revolve {
            sketch,
            profiles: _,
            axis,
            angle: _,
            operation,
            targets,
            target_features,
            angle2: _,
            symmetric: _,
            convention: _,
            join_profile_arcs: _,
            join_profile_curves: _,
            to,
            to_ref,
        } => {
            no_attachments(f)
                && target_features.is_empty()
                && to.is_none()
                && to_ref.is_none()
                && own_sketch(doc, components, sketch.0, f.component)
                && local_axis(doc, components, axis, f.component)
                && boolean_body_targets_local(doc, components, before, f, *operation, targets)
        }
        FeatureKind::Sweep {
            sketch,
            profiles: _,
            path_sketch,
            path,
            path_body,
            path_edges: _,
            orientation,
            twist: _,
            scale: _,
            rails,
            rail_fit: _,
            operation,
            targets,
            target_features,
            whole_curves: _,
        } => {
            let path_ok = match path_body {
                Some(body) => body_owned_by(doc, components, before, &body.0, f.component),
                None => {
                    own_sketch(doc, components, path_sketch.0, f.component)
                        && path.iter().all(|entry| own_sketch(doc, components, entry.split(*path_sketch).0.0, f.component))
                }
            };
            no_attachments_but_path_names(f)
                && target_features.is_empty()
                && own_sketch(doc, components, sketch.0, f.component)
                && path_ok
                && orientation.faces().is_none_or(|on| body_owned_by(doc, components, before, &on.body.0, f.component))
                && rails.iter().flat_map(crate::SweepRail::sketches).all(|sketch| own_sketch(doc, components, sketch.0, f.component))
                && boolean_body_targets_local(doc, components, before, f, *operation, targets)
        }
        FeatureKind::Loft {
            sections,
            operation,
            targets,
            target_features,
            rails,
            rail_fit: _,
            centerline,
            connectors: _,
            leave: _,
            continuity: _,
            keep_circle_starts: _,
            rails_leaning: _,
            measured_spacing: _,
            measured_ends: _,
        } => {
            no_attachments(f)
                && target_features.is_empty()
                && !sections.is_empty()
                && sections.iter().all(|s| own_sketch(doc, components, s.sketch.0, f.component))
                && rails
                    .iter()
                    .chain(centerline)
                    .flat_map(crate::SweepRail::sketches)
                    .all(|sketch| own_sketch(doc, components, sketch.0, f.component))
                && boolean_body_targets_local(doc, components, before, f, *operation, targets)
        }
        FeatureKind::Fillet {
            faces: _,
            edges: _,
            radius: _,
            body,
            style: _,
            fit: _,
            corner: _,
            setbacks: _,
            turn: _,
            tangent_chain: _,
            edge_radii: _,
            overflow: _,
            saved_radii: _,
        }
        | FeatureKind::Chamfer { edges: _, distance: _, distance2: _, angle: _, flip: _, body, tangent_chain: _, measure: _, corner: _, overflow: _ } => {
            no_face_attachments(f)
                && match body {
                    Some(name) => body_owned_by(doc, components, before, &name.0, f.component),
                    None => modified_or_created_bodies_owned_by(doc, components, before, after, f.component, true),
                }
        }
        FeatureKind::Shell { faces: _, thickness: _, body, direction: _, tangent_chain: _ } => {
            no_edge_attachments(f)
                && face_names_owned_by(doc, components, before, f, f.component)
                && match body {
                    Some(name) => body_owned_by(doc, components, before, &name.0, f.component),
                    None => modified_or_created_bodies_owned_by(doc, components, before, after, f.component, true),
                }
        }
        FeatureKind::PartingDraft { plane, angle: _, angle2: _, method: _, split: _, normal: _, body, exclude: _ } => {
            no_edge_attachments(f)
                && local_plane(plane, 0)
                && face_names_owned_by(doc, components, before, f, f.component)
                && match body {
                    Some(name) => body_owned_by(doc, components, before, &name.0, f.component),
                    None => modified_or_created_bodies_owned_by(doc, components, before, after, f.component, true),
                }
        }
        FeatureKind::Draft { faces: _, angle: _, neutral, pull: _, tangent: _, body } => {
            no_edge_attachments(f)
                && local_plane(neutral, 0)
                && face_names_owned_by(doc, components, before, f, f.component)
                && match body {
                    Some(name) => body_owned_by(doc, components, before, &name.0, f.component),
                    None => modified_or_created_bodies_owned_by(doc, components, before, after, f.component, true),
                }
        }
        FeatureKind::Hole {
            position: _,
            at: _,
            direction: _,
            diameter: _,
            depth: _,
            hole: _,
            points,
            thread: _,
            auto_thread_diameter: _,
            saved_drill_for: _,
            thread_depth: _,
            hand: _,
            thread_class: _,
            modeled: _,
            ease_out: _,
            to,
            to_ref: _,
            references,
            old_surface_start: _,
            mirror_outward: _,
            measure_from: _,
            hardware: _,
            from_position: _,
            position_in_component: _,
            face_as_drawn: _,
            half_turn_flanks: _,
            drilled_then_sized: _,
            far: _,
            clearance: _,
            min_wall: _,
            allowance: _,
        } => {
            no_edge_attachments(f)
                && to.is_none()
                && references.is_empty()
                && face_names_owned_by(doc, components, before, f, f.component)
                && points.as_ref().is_none_or(|sp| own_sketch(doc, components, sp.sketch.0, f.component))
                && boolean_targets_local(doc, components, before, f, Operation::Cut, &[])
        }
        // A thread finds its faces on its target bodies, or (an older thread without them) on its
        // own component's bodies before any other's; an Up To face by name or as a point, an Up To
        // plane as a plane. What it marks or cuts shows which bodies it found its faces on.
        FeatureKind::Thread {
            face: _,
            designation: _,
            length: _,
            offset: _,
            modeled: _,
            continuous_flanks: _,
            cone_tip: _,
            start_on_face: _,
            from: _,
            up_to,
            series: _,
            class: _,
            hand: _,
            starts: _,
            ease_out: _,
            to_bottom: _,
            clearance: _,
            tip: _,
            chamfer_angle: _,
            chamfer_depth: _,
            steep_flank: _,
            old_auto_size: _,
            face_as_drawn: _,
            series_from_designation: _,
            additional_faces: _,
            target_bodies,
            single_face_selection: _,
        } => {
            no_edge_attachments(f)
                && match up_to {
                    None | Some(crate::ThreadLimit::Face(_)) => true,
                    Some(crate::ThreadLimit::Plane(plane)) => local_plane(plane, 0),
                }
                && face_names_owned_by(doc, components, before, f, f.component)
                && target_bodies.iter().all(|b| body_owned_by(doc, components, before, &b.0, f.component))
                && threads_owned_by(doc, components, after, f, f.component)
                && modified_or_created_bodies_owned_by(doc, components, before, after, f.component, false)
        }
        FeatureKind::Pattern {
            faces,
            faces_body: _,
            body_name_template: _,
            body_name_start: _,
            features,
            pattern,
            bodies,
            placements,
            components: pat_components,
            occurrences: _,
            seeds: _,
            join: _,
            blend_copies_together: _,
        } => {
            // A pattern of picked faces is not reused across placements.
            if !faces.is_empty() || !no_attachments(f) || !pat_components.is_empty() || doc.is_component_pattern(f.id) || !placements.is_empty() {
                return false;
            }
            if !local_pattern_kind(doc, before, components, pattern, f.component) {
                return false;
            }
            if !bodies.is_empty() {
                features.is_empty() && bodies.iter().all(|b| body_owned_by(doc, components, before, &b.0, f.component))
            } else {
                local_replayed_features(doc, components, f, before, after, features)
            }
        }
        FeatureKind::Mirror { features, plane, bodies, combine: _, placements } => {
            if !no_attachments(f) || !placements.is_empty() || !local_plane(plane, 0) {
                return false;
            }
            if !bodies.is_empty() {
                features.is_empty() && bodies.iter().all(|b| body_owned_by(doc, components, before, &b.0, f.component))
            } else {
                local_replayed_features(doc, components, f, before, after, features)
            }
        }
        FeatureKind::Move {
            bodies,
            body_features,
            translate: _,
            rotate_axis: _,
            rotate_about,
            origin: _,
            angle: _,
            copy: _,
            copy_frames: _,
            carry,
            leave,
            // A turn about the bodies' centre is found from their own geometry.
            follows_bodies: _,
        } => {
            no_attachments(f)
                && body_features.is_empty()
                && rotate_about.is_none()
                && carry.is_empty()
                && leave.is_empty()
                && !bodies.is_empty()
                && bodies.iter().all(|b| body_owned_by(doc, components, before, &b.0, f.component))
        }
        FeatureKind::Scale { bodies, body_features, origin: _, about, factor: _, factors: _, turn: _, keeps_thread_records: _ } => {
            no_attachments(f)
                && body_features.is_empty()
                && matches!(about, None | Some(ScaleAbout::Centre))
                && !bodies.is_empty()
                && bodies.iter().all(|b| body_owned_by(doc, components, before, &b.0, f.component))
        }
        FeatureKind::Split {
            body,
            plane,
            keep_name_at: _,
            plane_trim,
            tool,
            tool_plane: _,
            tool_sheet: _,
            tool_faces: _,
            tool_bodies,
            tool_body_features,
            sketch,
            line: _,
            curves: _,
            extend: _,
            whole_curves: _,
            passed_by_once: _,
        } => {
            let tool_ok = if let Some(trim) = plane_trim {
                trim.planes.iter().all(|plane| local_plane(plane, 0))
            } else if let Some(sk) = sketch {
                own_sketch(doc, components, sk.0, f.component)
            } else if let Some(t) = tool {
                body_owned_by(doc, components, before, &t.body.0, f.component)
                    && tool_bodies.iter().all(|tb| body_owned_by(doc, components, before, &tb.0, f.component))
            } else {
                local_plane(plane, 0)
            };
            no_edge_attachments(f)
                && face_names_owned_by(doc, components, before, f, f.component)
                && body_owned_by(doc, components, before, &body.0, f.component)
                && tool_body_features.is_empty()
                && tool_ok
        }
        FeatureKind::Combine {
            target,
            tools,
            tool_features,
            operation: _,
            keep_tools: _,
            offset: _,
            offset_edges: _,
            offset_faces: _,
            offset_radius: _,
            placement,
        } => {
            // A placed tool (#23542) is moved by constraints on references outside its own body.
            placement.is_empty()
                && tool_features.is_empty()
                && no_edge_attachments(f)
                && face_names_owned_by(doc, components, before, f, f.component)
                && body_owned_by(doc, components, before, &target.0, f.component)
                && !tools.is_empty()
                && tools.iter().all(|t| body_owned_by(doc, components, before, &t.0, f.component))
        }
        FeatureKind::SheetBase { sketch, profiles: _, rule: _, flip: _ }
        | FeatureKind::SheetContour { sketch, curves: _, distance: _, radius: _, rule: _, orientation: _, symmetric: _, flip: _, reverse: _ } => {
            no_attachments(f) && own_sketch(doc, components, sketch.0, f.component)
        }
        FeatureKind::SheetFlange {
            edges: _,
            height: _,
            angle: _,
            radius: _,
            position: _,
            flip: _,
            body,
            corner_relief_shape: _,
            corner_relief: _,
            height_from: _,
            bend_relief_shape: _,
            corners: _,
            offset: _,
            start_setback: _,
            end_setback: _,
            start_extension: _,
            end_extension: _,
            k_factor: _,
            bend_allowance: _,
            open_picks: _,
            profile,
        } => {
            // A flange from a profile sketch (#3516) is reused only with its own sketch.
            no_face_attachments(f)
                && profile.is_none_or(|sk| own_sketch(doc, components, sk.0, f.component))
                && match body {
                    Some(name) => body_owned_by(doc, components, before, &name.0, f.component),
                    None => modified_or_created_bodies_owned_by(doc, components, before, after, f.component, true),
                }
        }
        FeatureKind::SheetHem { edges: _, length: _, gap: _, flip: _, body } => {
            no_face_attachments(f)
                && match body {
                    Some(name) => body_owned_by(doc, components, before, &name.0, f.component),
                    None => modified_or_created_bodies_owned_by(doc, components, before, after, f.component, true),
                }
        }
        FeatureKind::SheetPerforate { diameter: _, pitch: _, margin: _, pattern: _, body, sketch, profiles: _, cut: _ } => {
            no_attachments(f)
                && sketch.is_none_or(|sk| own_sketch(doc, components, sk.0, f.component))
                && match body {
                    Some(name) => body_owned_by(doc, components, before, &name.0, f.component),
                    None => before.surface_sheets.iter().all(|s| body_owned_by(doc, components, before, &s.body, f.component)),
                }
        }
        FeatureKind::SheetFold {
            sketch,
            curve: _,
            a: _,
            b: _,
            angle: _,
            radius: _,
            position: _,
            flip: _,
            fixed: _,
            stays: _,
            side_as_before: _,
            body,
        } => {
            no_attachments(f)
                && sketch.is_none_or(|sk| own_sketch(doc, components, sk.0, f.component))
                && match body {
                    Some(name) => body_owned_by(doc, components, before, &name.0, f.component),
                    None => {
                        before.surface_sheets.iter().all(|s| body_owned_by(doc, components, before, &s.body, f.component))
                            && modified_or_created_bodies_owned_by(doc, components, before, after, f.component, true)
                    }
                }
        }
        FeatureKind::SheetPath { edge: _, sketch, curves: _, radius: _, body } | FeatureKind::SheetTab { sketch, profiles: _, body } => {
            no_face_attachments(f)
                && own_sketch(doc, components, sketch.0, f.component)
                && match body {
                    Some(name) => body_owned_by(doc, components, before, &name.0, f.component),
                    None => modified_or_created_bodies_owned_by(doc, components, before, after, f.component, true),
                }
        }
        FeatureKind::SheetBead {
            sketch,
            curves: _,
            shape: _,
            depth: _,
            width: _,
            angle: _,
            crown_width: _,
            base_radius: _,
            crown_radius: _,
            end_length: _,
            margin: _,
            flip: _,
            body,
        } => {
            no_attachments(f)
                && own_sketch(doc, components, sketch.0, f.component)
                && match body {
                    Some(name) => body_owned_by(doc, components, before, &name.0, f.component),
                    None => {
                        before.surface_sheets.iter().all(|s| body_owned_by(doc, components, before, &s.body, f.component))
                            && modified_or_created_bodies_owned_by(doc, components, before, after, f.component, true)
                    }
                }
        }
        FeatureKind::SheetUnfold { body, refold: _, fixed: _ } => {
            no_attachments(f)
                && match body {
                    Some(name) => body_owned_by(doc, components, before, &name.0, f.component),
                    None => modified_or_created_bodies_owned_by(doc, components, before, after, f.component, true),
                }
        }
        FeatureKind::FrameMember {
            path_sketch,
            lines: _,
            continuous: _,
            profile,
            anchor: _,
            locate: _,
            offset: _,
            corner: _,
            flip: _,
            fit_ends,
            coped: _,
            corners: _,
            gap: _,
            angle: _,
            mirror: _,
            up: _,
            body_name: _,
            names: _,
            pairs,
            next_pair: _,
            groups: _,
            turns: _,
        } => {
            let profile_ok = match profile {
                crate::frame::MemberProfile::Library { profile: _ } | crate::frame::MemberProfile::Custom { .. } => true,
                crate::frame::MemberProfile::Sketch { sketch, profiles: _ } => own_sketch(doc, components, sketch.0, f.component),
            };
            let fit_ok = !*fit_ends || before.bodies.iter().all(|b| b.frame_member_line.is_none() || owned(doc, components, b, f.component));
            no_attachments(f)
                && pairs.is_empty()
                && path_sketch.is_some_and(|sk| own_sketch(doc, components, sk.0, f.component))
                && profile_ok
                && fit_ok
        }
        FeatureKind::FrameMemberTurn { member, angle: _, move_across: _, move_up: _ } => no_attachments(f) && components.get(&member.feature.0) == Some(&f.component),
        FeatureKind::FrameTrim { members, to, end: _, gap: _ } => {
            no_attachments(f)
                && !members.is_empty()
                && members.iter().all(|m| doc.feature(m.feature.0).is_some_and(|mf| mf.component == f.component))
                && !to.is_empty()
                && to.iter().all(|target| match target {
                    crate::frame::TrimTarget::Member { member, side: _ } => {
                        doc.feature(member.feature.0).is_some_and(|mf| mf.component == f.component)
                    }
                    crate::frame::TrimTarget::Plane { plane } => local_plane(plane, 0),
                    // A point, line or face may be any model or sketch object: never reused.
                    crate::frame::TrimTarget::Point { .. } | crate::frame::TrimTarget::Line { .. } | crate::frame::TrimTarget::Surface { .. } => {
                        false
                    }
                    crate::frame::TrimTarget::Body { body } => body_owned_by(doc, components, before, &body.0, f.component),
                })
        }
        FeatureKind::BodyTransfer { bodies, from, to, transform } => {
            no_attachments(f)
                && !bodies.is_empty()
                && crate::body_transfer::valid_transfer_matrix(transform)
                && bodies.iter().all(|b| body_owned_by(doc, components, before, &b.0, *from) && body_owned_by(doc, components, after, &b.0, *to))
        }
        FeatureKind::FrameCope { member, tools, end: _ } => {
            no_attachments(f)
                && body_owned_by(doc, components, before, &member.0, f.component)
                && !tools.is_empty()
                && tools.iter().all(|t| body_owned_by(doc, components, before, &t.0, f.component))
        }
        // A pipe reads its path (the named curves of one sketch, mapped into the pipe's frame, or a
        // chain of one body's edges) and the bodies it cuts or joins: the inputs of a Sweep without
        // a profile sketch or rails.
        FeatureKind::Pipe { path_sketch, path: _, path_body, path_edges: _, diameter: _, wall: _, operation, targets, target_features } => {
            let path_ok = match path_body {
                Some(body) => body_owned_by(doc, components, before, &body.0, f.component),
                None => own_sketch(doc, components, path_sketch.0, f.component),
            };
            no_attachments_but_path_names(f)
                && target_features.is_empty()
                && path_ok
                && boolean_body_targets_local(doc, components, before, f, *operation, targets)
        }
        // A coil reads its axis, its section's sketch when it has one, and the bodies it cuts or
        // joins. An axis on the coil's sketch (no sketch named) needs that sketch to be its own. A
        // world axis is taken into the coil's frame through its component's placement, unlike a
        // revolve's (read in its sketch plane), so it is never local here.
        FeatureKind::Coil {
            base: _,
            axis: _,
            axis_ref,
            reversed: _,
            sketch,
            profiles: _,
            diameter: _,
            pitch: _,
            turns: _,
            section_size: _,
            section: _,
            position: _,
            start_angle: _,
            clockwise: _,
            end_cut: _,
            sizing: _,
            operation,
            targets,
            target_features,
        } => {
            let sketch_ok = sketch.is_none_or(|sk| own_sketch(doc, components, sk.0, f.component));
            let axis_ok = match axis_ref {
                None => true,
                Some(AxisRef::SketchAxis { axis: _ } | AxisRef::SketchLine { curve: _, sketch: None }) => sketch.is_some(),
                Some(AxisRef::World { axis: _ }) => false,
                Some(axis) => local_axis(doc, components, axis, f.component),
            };
            no_attachments(f)
                && target_features.is_empty()
                && sketch_ok
                && axis_ok
                && boolean_body_targets_local(doc, components, before, f, *operation, targets)
        }
        // A construction plane given by numbers, or offset, flipped or turned from one, reads
        // nothing of the model and makes no body.
        FeatureKind::ConstructionPlane { plane } => no_attachments(f) && local_plane(plane, 0),
        // Defined by faces, edges or points of the model, which may be any component's.
        FeatureKind::ConstructionAxis { .. } | FeatureKind::ConstructionPoint { def: _ } => false,
        // Holds what a newer version wrote; this one cannot tell what it reads.
        FeatureKind::NewerFileFeature { .. } => false,
        // Records the occurrences' placements: it reads them by definition.
        FeatureKind::CapturePosition { .. } => false,
        // Not classified yet: their inputs have not been checked against the rule above. Give a kind
        // its own arm, with a test, once every input it reads is known to be in its component. There
        // is no catch-all on purpose: a new kind cannot compile until it is placed in one of these.
        FeatureKind::Form { .. }
        | FeatureKind::VertexChamfer { .. }
        | FeatureKind::Dogbone { .. }
        | FeatureKind::FingerJoint { .. }
        | FeatureKind::Dome { .. }
        | FeatureKind::SplitFace { .. }
        | FeatureKind::OffsetFace { .. }
        | FeatureKind::TransformFace { .. }
        | FeatureKind::DeleteFace { .. }
        | FeatureKind::BoundingSolid { .. }
        | FeatureKind::FrameGusset { .. }
        | FeatureKind::FrameJointPlate { .. }
        | FeatureKind::FrameEndCap { .. }
        | FeatureKind::FrameEndPlate { .. }
        | FeatureKind::FramePlate { .. }
        | FeatureKind::Emboss { .. }
        | FeatureKind::Rib { .. }
        | FeatureKind::ReplaceFace { .. }
        | FeatureKind::Align { .. }
        | FeatureKind::CellGrid { .. }
        | FeatureKind::LivingHinge { .. }
        | FeatureKind::SolidSweep { .. }
        | FeatureKind::TabSlot { .. }
        | FeatureKind::ShaftSpline { .. }
        | FeatureKind::SheetCornerJoin { .. }
        | FeatureKind::SheetJog { .. }
        | FeatureKind::SheetConvert { .. }
        | FeatureKind::SheetSurfaceConvert { .. }
        | FeatureKind::SheetRecognize { .. }
        | FeatureKind::Boss { .. }
        | FeatureKind::Lip { .. }
        | FeatureKind::SnapFit { .. }
        | FeatureKind::Rest { .. }
        | FeatureKind::BoundaryFill { .. }
        | FeatureKind::Remove { .. }
        | FeatureKind::Patch { .. }
        | FeatureKind::Stitch { .. }
        | FeatureKind::Thicken { .. }
        | FeatureKind::SurfaceExtrude { .. }
        | FeatureKind::Unstitch { .. }
        | FeatureKind::ReverseNormal { .. }
        | FeatureKind::SurfaceUntrim { .. }
        | FeatureKind::SurfaceRevolve { .. }
        | FeatureKind::SurfaceSweep { .. }
        | FeatureKind::SurfaceLoft { .. }
        | FeatureKind::SurfaceOffset { .. }
        | FeatureKind::SurfaceMidsurface { .. }
        | FeatureKind::SurfaceRuled { .. }
        | FeatureKind::SurfaceExtend { .. }
        | FeatureKind::SurfaceBlend { .. }
        | FeatureKind::SurfaceBoundary { .. }
        | FeatureKind::SurfaceNetwork { .. }
        | FeatureKind::SurfaceTspline { .. }
        | FeatureKind::SurfaceMatch { .. }
        | FeatureKind::SurfaceFair { .. }
        | FeatureKind::SurfaceRebuild { .. }
        | FeatureKind::SurfaceConvertToNurbs { .. }
        | FeatureKind::EditFace { .. }
        | FeatureKind::SurfaceMorph { .. }
        | FeatureKind::SurfaceTrim { .. }
        | FeatureKind::SurfaceInset { .. }
        | FeatureKind::SurfaceFillet { .. }
        | FeatureKind::SurfaceChamfer { .. }
        | FeatureKind::MeshConvert { .. }
        | FeatureKind::MeshReduce { .. }
        | FeatureKind::Repair { .. } => false,
    }
}

/// Every non-placement field is named, so a new input requires an explicit decision here.
/// Assembly records do not feed any of the feature kinds accepted by `local_geometry`.
fn same_geometry_inputs(a: &Document, b: &Document) -> bool {
    let (x, y) = (&a.features, &b.features);
    same_beside_features(a, b) && (x.shared_with(y) || (x.len() == y.len() && x.iter().zip(y.iter()).all(|(x, y)| same_feature(x, y))))
}

/// [`same_geometry_inputs`] of all but the features. [`super::step_solves`] compares the inputs of
/// the timeline's joint solves with it too: a field left out here must be one no joint solve reads,
/// or one compared there (the occurrences, the assembly, the welds).
pub(super) fn same_beside_features(a: &Document, b: &Document) -> bool {
    let Document {
        load_warnings: _,
        faces_renumbered: _,
        pieces_named_before: _,
        rounds_named_before: _,
        unstitch_names_unsettled: _,
        renamed_faces: _,
        pieces_never_asked: _,
        tangents_estimated: _,
        unsure_picks: _,
        threads_as_symbols,
        joins_saved_as_one: _,
        // Which parts the built beads touch: read from the beads, never an input.
        weld_touches: _,
        beads_rebuilt: _,
        // Read from the evaluation, never an input.
        copied_bodies: _,
        body_origins: _,
        body_name_log: _,
        param_name_log: _,
        remade_log: _,
        newer_file: _,
        render,
        format,
        format_pending,
        name,
        units,
        certify_geometry,
        runs_on,
        metadata,
        params,
        features: _,
        marker,
        // `next_id` only hands out ids: every field whose values it numbers is compared here,
        // so a placement that takes an id leaves every evaluation input as it was (#1147).
        next_id: _,
        reserved_body_names,
        first_box_picks,
        components,
        occurrences: _,
        assembly: _,
        // Route centrelines read placements; the one feature that reads a route (a cable's
        // body) reads placements too, so `local_geometry` never accepts it.
        cable_routes: _,
        // Drawings draw the model; they feed none of it.
        drawings: _,
        sheet,
        plastic,
        parts,
        gears,
        links,
        // What a file keeps of its links; a design in memory holds their bodies either way.
        linked_bodies_left_out: _,
        configs,
        favorites,
        canvases,
        param_comments,
        text_params,
        // User parameter groups organize the window without changing geometry inputs.
        user_parameter_groups: _,
        next_component_color_index: _,
        materials,
        // Display only: which file colour shows over a material's look.
        file_materials: _,
        print_faces,
        // Read only by Use Rebuilt Body: no feature's geometry depends on it.
        kept_faces: _,
        // Read only as an edit brings such a body back: no feature's geometry depends on it.
        kept_pieces: _,
        // Read only by robot exports: no feature's geometry depends on it.
        collision_shapes: _,
        // Display only: no feature's geometry depends on it.
        body_visual_styles: _,
        edgeless_bodies: _,
        triangle_edge_bodies: _,
        // Read only where mass is worked out: no feature's geometry depends on it.
        massless_bodies: _,
        body_masses: _,
        user_materials,
        material_contacts: _,
        appearances,
        identification,
        body_components,
        body_offsets,
        browser_groups,
        timeline_groups,
        browser_order,
        named_views,
        // What is selected again never feeds geometry (#18716).
        named_selections: _,
        // Measured from the geometry, never an input to it.
        measurements: _,
        home_view,
        saved_sections,
        visibility,
        hidden_sketch_copies,
        placement_orders,
        point_clouds,
        // Read only when a Capture Position entry is deleted.
        placed_after: _,
        // Display only: a plane's drawn size shapes nothing.
        plane_extents: _,
        // Display only: the design's own view frame shapes nothing.
        view_frame: _,
        notes: _,
        // Annotations read the model after its timeline; no feature reads them.
        annotations: _,
        // Plugin data is kept beside the design; no feature reads it.
        plugin_data: _,
        plugin_data_omissions: _,
        // Review pictures: no feature reads them.
        markup_images: _,
        // Display only: where a plugin's canvas is drawn shapes nothing.
        plugin_screens: _,
        // Container provenance is informational and cannot affect geometry.
        container_generator: _,
        // The route a design was saved on is a record; the process's route builds it.
        kernel: _,
        kept_on_solidcore: _,
        // Weld graphics and their sequence do not feed feature evaluation.
        weld_sequence: _,
        welds: _,
        weld_standard: _,
        weld_bodies: _,
        weld_parts: _,
        weld_symbol_look: _,
        weld_execution_class: _,
        weld_procedures: _,
        bend_notes: _,
        // Design notes record changes; no feature reads them.
        design_notes: _,
        // The names of deleted features only label error messages.
        deleted_feature_names: _,
    } = a;
    (Arc::ptr_eq(render, &b.render) || *render == b.render)
        && *format == b.format
        && *format_pending == b.format_pending
        && *name == b.name
        && *units == b.units
        && *certify_geometry == b.certify_geometry
        && *threads_as_symbols == b.threads_as_symbols
        && *runs_on == b.runs_on
        && *metadata == b.metadata
        && *params == b.params
        && *marker == b.marker
        && *reserved_body_names == b.reserved_body_names
        && *first_box_picks == b.first_box_picks
        && (components.shared_with(&b.components)
            || (components.len() == b.components.len() && components.iter().zip(&b.components).all(|(a, b)| same_eval_component(a, b))))
        && *sheet == b.sheet
        && *plastic == b.plastic
        && *parts == b.parts
        && *gears == b.gears
        && *links == b.links
        && *configs == b.configs
        && *favorites == b.favorites
        && *canvases == b.canvases
        && *param_comments == b.param_comments
        && *text_params == b.text_params
        && *materials == b.materials
        && *print_faces == b.print_faces
        && *user_materials == b.user_materials
        && *appearances == b.appearances
        && *identification == b.identification
        && *body_components == b.body_components
        && *body_offsets == b.body_offsets
        && *browser_groups == b.browser_groups
        && *timeline_groups == b.timeline_groups
        && *browser_order == b.browser_order
        && *named_views == b.named_views
        && *home_view == b.home_view
        && *saved_sections == b.saved_sections
        && *visibility == b.visibility
        && *hidden_sketch_copies == b.hidden_sketch_copies
        && *placement_orders == b.placement_orders
        && *point_clouds == b.point_clouds
        // A joint's value is a parameter features read, so a joint that moved is not a placement
        // only (`assembly` is left out above).
        && a.joint_value_table() == b.joint_value_table()
}

/// Compare component fields that geometry evaluation can read; display and metadata fields
/// (`history_hidden`, `identification_color`, `metadata`, etc.) never affect geometry (#22662).
fn same_eval_component(a: &crate::Component, b: &crate::Component) -> bool {
    let crate::Component {
        id,
        name,
        parent,
        identification_color: _,
        identification_color_index: _,
        metadata: _,
        properties: _,
        name_split: _,
        history_hidden: _,
        physical_override: _,
    } = a;
    *id == b.id && *name == b.name && *parent == b.parent
}

/// Compare feature definitions without traversing immutable imported payloads. A replacement
/// allocation conservatively evaluates again, even when it happens to contain equal bytes.
pub(super) fn same_feature(a: &Feature, b: &Feature) -> bool {
    let Feature {
        id,
        name,
        suppressed,
        body_names,
        requested_body_names: _, // Naming provenance never changes evaluated geometry.
        param_names,
        component,
        started_component,
        edge_refs,
        edge_names,
        face_names,
        plain_face_names,
        piece_face_names,
        sheet_by_order,
        old_cap_names,
        exact_box_pick,
        participants,
        participant_features,
        touching,
        keep_removed,
        kept_names,
        requested_kept_names: _, // Naming provenance never changes evaluated geometry.
        split_names,
        shell_piece_order,
        kernel_piece_order,
        least_face_piece_order,
        guessed_side_names,
        numbered_piece_order,
        piece_axes,
        name_kept_by,
        section_face_order,
        section_whole_sides,
        equal_piece_by_place,
        continuous_pipe_seat,
        plate_face_history,
        network_face_history,
        geometry_face_names,
        sheet_walls,
        closed_surface_models,
        complex_unit_factors,
        pattern_names_in_order,
        pattern_names_by_place,
        names_by_pick,
        pieces_by_face,
        copy_places,
        inactive_pattern_pieces: _, // Only used to settle names after rebuilding.
        made_component,
        link_faces,
        link_face_numbers,
        link_threads,
        require_sheet_faces,
        profile_frame,
        added_by_open,
        material: _,         // No geometry reads it.
        scan_mesh_source: _, // Provenance does not affect the embedded triangles.
        kind,
    } = a;
    *id == b.id
        && *name == b.name
        && *suppressed == b.suppressed
        && *body_names == b.body_names
        && *param_names == b.param_names
        && *component == b.component
        && *started_component == b.started_component
        && *edge_refs == b.edge_refs
        && *edge_names == b.edge_names
        && *face_names == b.face_names
        && *plain_face_names == b.plain_face_names
        && *piece_face_names == b.piece_face_names
        && *sheet_by_order == b.sheet_by_order
        && *old_cap_names == b.old_cap_names
        && *exact_box_pick == b.exact_box_pick
        && *participants == b.participants
        && *participant_features == b.participant_features
        && *touching == b.touching
        && *keep_removed == b.keep_removed
        && *kept_names == b.kept_names
        && *split_names == b.split_names
        && *profile_frame == b.profile_frame
        && *added_by_open == b.added_by_open
        && *shell_piece_order == b.shell_piece_order
        && *kernel_piece_order == b.kernel_piece_order
        && *least_face_piece_order == b.least_face_piece_order
        && *guessed_side_names == b.guessed_side_names
        && *numbered_piece_order == b.numbered_piece_order
        && *piece_axes == b.piece_axes
        && *name_kept_by == b.name_kept_by
        && *section_face_order == b.section_face_order
        && *section_whole_sides == b.section_whole_sides
        && *equal_piece_by_place == b.equal_piece_by_place
        && *continuous_pipe_seat == b.continuous_pipe_seat
        && *plate_face_history == b.plate_face_history
        && *network_face_history == b.network_face_history
        && *geometry_face_names == b.geometry_face_names
        && *sheet_walls == b.sheet_walls
        && *closed_surface_models == b.closed_surface_models
        && *complex_unit_factors == b.complex_unit_factors
        && *pattern_names_in_order == b.pattern_names_in_order
        && *pattern_names_by_place == b.pattern_names_by_place
        && *names_by_pick == b.names_by_pick
        && *pieces_by_face == b.pieces_by_face
        && *copy_places == b.copy_places
        && *made_component == b.made_component
        && *link_faces == b.link_faces
        && *link_face_numbers == b.link_face_numbers
        && *link_threads == b.link_threads
        && *require_sheet_faces == b.require_sheet_faces
        && match (kind, &b.kind) {
            (FeatureKind::MeshImport { file: a, meshes }, FeatureKind::MeshImport { file: b, meshes: other }) => {
                a == b
                    && meshes.len() == other.len()
                    && meshes.iter().zip(other).all(|(a, b)| {
                        let crate::MeshData { name, positions, triangles, corner_normals, fan_diagonals, color } = a;
                        *name == b.name
                            && *color == b.color
                            && Arc::ptr_eq(positions, &b.positions)
                            && Arc::ptr_eq(triangles, &b.triangles)
                            && Arc::ptr_eq(corner_normals, &b.corner_normals)
                            && Arc::ptr_eq(fan_diagonals, &b.fan_diagonals)
                    })
            }
            (
                FeatureKind::Import { file: a, step, components, skip, records, body_index },
                FeatureKind::Import {
                    file: b,
                    step: other,
                    components: other_components,
                    skip: other_skip,
                    records: other_records,
                    body_index: other_index,
                },
            ) => {
                let same_records = match (records, other_records) {
                    (Some(r), Some(o)) => crate::SharedRecords::ptr_eq(r, o),
                    (None, None) => true,
                    _ => false,
                };
                a == b
                    && Arc::ptr_eq(step, other)
                    && components == other_components
                    && skip == other_skip
                    && body_index == other_index
                    && same_records
            }
            (a, b) => a == b,
        }
}
