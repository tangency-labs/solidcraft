//! Dragging a part to put it somewhere (#2804): what the viewport's left-button drag on a free
//! part runs each frame, and what scripts and agents use to move a placement by a grabbed point.
//! A grounded part stays where it is, and so does one that joints hold to something fixed
//! (`joint.reach` moves those as far as their joints allow). A chain of joints joined to nothing
//! fixed moves as one, so its joints stay as they are.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::{Mat, mat_inverse, mat_mul};

use super::{move_vector, occurrence, occurrence_path, translation, valid_position};
use crate::params::bad;
use crate::schema::component::{DragResult, DragRotate, DragTurned};
use crate::schema::{Direction3, Point3};
use crate::{EngineError, Result, Session};

#[cfg(test)]
#[path = "component_drag_perf_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod perf_tests;

// Element visits and lookups `drag_group` makes, to prove its cost in tests.
#[cfg(test)]
thread_local!(static PROBES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) });
#[cfg(test)]
fn probe(n: usize) {
    PROBES.with(|p| p.set(p.get() + n as u64));
}

/// Most placements one drag moves (the dragged one and the chain of joints it is in).
const MAX_MOVED: usize = 1000;

fn refused(message: String) -> EngineError {
    EngineError::Other(message)
}

impl Session {
    pub(crate) fn can_keep_drag_solution(&self) -> bool {
        !self.is_copy
            && !self.model.is_shown_only()
            && !self.stop.is_stopped()
            && !self.deferred_dirty
            && self.deferred_edits.is_empty()
            && !self.live_drag_open()
            && self.active_sketch.is_none()
            && self.pending_moves.is_empty()
            && self.pending_move_records.is_empty()
            && self.pending_joint_bases.is_empty()
            && self.pending_poses.is_none()
            && self.hold_after_body_move.is_empty()
            && self.exploded_view.is_none()
            && self.drag_preview.is_none()
            && self.play_preview.is_none()
            && self.joint_issues().is_empty()
            && !self.model.is_stale()
            && !self.model.no_cache
            && self.model.primed_count() == 0
            && !self.model.checking_features()
            && !self.model.has_pending_import_checks()
    }

    /// Keep the original markers, expressions and order. Every move in the timeline
    /// must leave all joint endpoints at their already solved placements.
    fn captured_drag_inputs(&self) -> Option<Arc<solidcraft_doc::Document>> {
        use solidcraft_doc::FeatureKind;
        // What is left out here are the joints: features may read a named joint value.
        if self.doc.has_joint_value_params() {
            return None;
        }
        let placed = self.joints_settled.as_ref()?;
        if placed.drag != crate::DragProof::Captured
            || !self.assembling()
            || !Arc::ptr_eq(&placed.doc, &self.doc)
            || placed.model.as_ptr() != Arc::as_ptr(&self.model.state())
            || !self.can_keep_drag_solution()
        {
            return None;
        }
        if !matches!(self.doc.features.last()?.kind, FeatureKind::CapturePosition { .. }) {
            return None;
        }
        let mut moving = HashSet::new();
        for f in &self.doc.features {
            if let FeatureKind::CapturePosition { moves, joints } = &f.kind {
                if f.suppressed || !joints.is_empty() || moves.is_empty() {
                    return None;
                }
                moving.extend(moves.iter().map(|m| m.occurrence));
            }
        }
        if self.doc.occurrences.iter().any(|o| o.base_transform.is_some() && !moving.contains(&o.id))
            || self.doc.assembly.joints.iter().any(|j| moving.contains(&j.a.occurrence) || moving.contains(&j.b.occurrence))
            || self.doc.occurrences.iter().filter(|o| moving.contains(&o.id)).count() != moving.len()
        {
            return None;
        }
        let mut inputs = (*self.doc).clone();
        inputs.assembly.joints.clear();
        inputs.assembly.links.clear();
        Some(Arc::new(inputs))
    }

    /// A capture may give the model a new final state. Carry the proof across that
    /// change only when every solve would see the very same joint inputs.
    pub(crate) fn evaluate_with_drag(&mut self) -> bool {
        use crate::DragProof;
        use solidcraft_doc::joints::Snap;
        if self.joints_settled.as_ref().is_none_or(|p| p.drag != DragProof::Captured) {
            return self.model.evaluate_shared(&self.doc);
        }
        let inputs = self.captured_drag_inputs();
        self.joints_settled = None;
        let Some(inputs) = inputs else { return self.model.evaluate_shared(&self.doc) };
        // A point in the middle of a slot follows the slot's faces.
        let explicit = self
            .doc
            .assembly
            .joints
            .iter()
            .flat_map(|j| [&j.a, &j.b])
            .all(|o| matches!(o.snap, Snap::Point { slot_faces: None, .. } | Snap::Frame { .. }));
        let geometry = if explicit { None } else { self.model.capture_joint_geometry(&self.doc) };
        if !explicit && geometry.is_none() {
            return self.model.evaluate_shared(&self.doc);
        }
        // Run every feature and resolve each recorded move, including its parameters.
        // No marker reads a joint value or starts a joint, so all fingerprints carry over.
        let evaluated = self.model.evaluate_shared(&inputs);
        if !evaluated
            || !self.model.fingerprinted_for(&inputs)
            || geometry.is_some_and(|(marker, before)| !Arc::ptr_eq(&before, &self.model.state_before(marker)))
        {
            // Matching feature fingerprints during a background check do not prove
            // the resolved placements. Replay the timeline with all its joints.
            self.model.settle_feature_checks(true);
            return self.model.evaluate_shared(&self.doc);
        }
        self.model.refingerprint_shared(&self.doc, self.doc.features.len());
        self.remember_placement(DragProof::Moved);
        true
    }

    /// A one-member drag group alone is not enough: an origin can refer to a child or
    /// read another part's datum. Restrict this proof to flat placements and local
    /// frames. Numerical motion links between other joints do not read the moved part.
    fn independent_drag(&self, id: u64) -> bool {
        use solidcraft_doc::joints::JointKind;
        let Some(placed) = &self.joints_settled else { return false };
        if placed.drag != crate::DragProof::Unchanged
            || !Arc::ptr_eq(&placed.doc, &self.doc)
            || placed.model.as_ptr() != Arc::as_ptr(&self.model.state())
            || !self.can_keep_drag_solution()
        {
            return false;
        }
        let d = &self.doc;
        let a = &d.assembly;
        if id == 0
            || a.joints.is_empty()
            || a.contact_enabled
            || a.contact_all
            || !a.contact_sets.is_empty()
            || !a.intended_contacts.is_empty()
            || !d.collision_shapes.is_empty()
            || !d.configs.suppressed_occurrences.is_empty()
            || !d.links.is_empty()
            || !d.welds.is_empty()
            || !a.rigid_groups.is_empty()
            || !a.poses.is_empty()
            || !a.mirrors.is_empty()
            || !a.traces.is_empty()
            || !a.studies.is_empty()
            || d.marker.is_some()
            || crate::has_component_pattern(d)
            || d.components.iter().any(|c| c.parent != 0)
        {
            return false;
        }
        let mut ids = HashSet::with_capacity(d.occurrences.len());
        for o in &d.occurrences {
            if o.id == 0 || !ids.insert(o.id) || o.parent != 0 || !o.expressed_moves.is_empty() || (o.id == id && o.grounded) {
                return false;
            }
        }
        ids.contains(&id)
            && a.links.iter().all(|l| l.coupling.is_none() && l.offset_expr.is_none() && !l.carried_cam && l.lift.is_empty())
            && a.joints.iter().all(|j| {
                matches!(j.kind, JointKind::Rigid | JointKind::Revolute)
                    && !j.suppressed
                    && j.starts_at.is_none()
                    && j.constraint.is_none()
                    && j.exprs.is_empty()
                    && j.base_values.is_none()
                    && j.captured.is_none()
                    && [&j.a, &j.b].into_iter().all(|side| side.occurrence != id && (side.occurrence == 0 || ids.contains(&side.occurrence)))
            })
            && d.joint_origins_are_local(&self.model.state())
    }

    /// The placements a drag on the placement `path` moves, each by its exact path: that
    /// placement first, then those a chain of joints joined to nothing fixed carries along with
    /// it. An error says why it can't be dragged (grounded, held by joints to something fixed,
    /// or held in a rigid group). Shared definitions move in all of their placements.
    pub fn drag_group(&self, path: &[u64]) -> Result<Vec<Vec<u64>>> {
        let placement = self.occurrence_placement(path)?;
        if placement.grounded {
            return Err(refused(format!("{} is grounded", placement.name)));
        }
        self.carried_group(path)
    }

    /// The placements that go with the placement `path` when it is moved on purpose (Move/Copy,
    /// `occurrence.move` with `move_grounded`): as [`Session::drag_group`], but a grounded
    /// placement is moved too and carries the chain of joints joined to it. An error says why the
    /// chain can't go with it (held by joints to something else fixed, or held in a rigid group).
    pub fn carried_group(&self, path: &[u64]) -> Result<Vec<Vec<u64>>> {
        let placement = self.occurrence_placement(path)?;
        let doc = &self.doc;
        let name = |id: u64| doc.occurrences.iter().find(|o| o.id == id).map_or_else(|| id.to_string(), |o| o.name.clone());
        let dragged = placement.occurrence;
        if let Some(group) = self.held_by_rigid_group(dragged) {
            let group = doc.components.iter().find(|c| c.id == group).map(|c| c.name.clone()).unwrap_or_default();
            // Inside a linked subassembly there is nothing to unlock: the linked design places it.
            if doc.link_keeping_occurrence(dragged).is_some() {
                return Err(refused(format!(
                    "{} is inside the linked subassembly {group}, which places it: drag {group}, or drive the joints of a flexible occurrence of it",
                    placement.name
                )));
            }
            return Err(refused(format!("{} is held in {group} by a rigid group: drag {group}, or Unlock Contents first", placement.name)));
        }
        // Index once what the sweeps below look up: each placement's (parent, component), each
        // component's parent, active placement parents, and the components around each placement
        // a joint names (by creation or placement). The first entry of a duplicated id wins, as
        // `find` did.
        let mut occ = HashMap::new();
        let inactive = doc.inactive_pattern_occurrences();
        let mut placed_parents: HashMap<u64, Vec<u64>> = HashMap::new();
        let mut placed_edges: HashSet<(u64, u64)> = HashSet::new();
        for o in &doc.occurrences {
            occ.entry(o.id).or_insert((o.parent, o.component));
            if o.parent != 0 && !inactive.contains(&o.id) && placed_edges.insert((o.component, o.parent)) {
                placed_parents.entry(o.component).or_default().push(o.parent);
            }
        }
        let mut comp_parent = HashMap::new();
        for c in &doc.components {
            comp_parent.entry(c.id).or_insert(c.parent);
        }
        #[cfg(test)]
        probe(doc.occurrences.len() + doc.components.len());
        // Welded parts move as one: each weld between two placements is a rigid joint of the chain,
        // and so is what holds a part in the component it sits in. (Not a rigid group's: above.)
        let held = doc.held_joints(&self.model.state());
        let tied = held.iter().skip(doc.rigid_group_joints().len());
        let joints: Vec<_> = doc.assembly.joints.iter().filter(|j| !j.suppressed).chain(tied).collect();
        let mut by_parent: HashMap<u64, Vec<u64>> = HashMap::new();
        let mut around: HashMap<u64, Vec<u64>> = HashMap::new();
        for id in std::iter::once(dragged).chain(joints.iter().flat_map(|j| [j.a.occurrence, j.b.occurrence])) {
            let Some(&(parent, _)) = occ.get(&id) else { continue };
            if parent == 0 || around.contains_key(&id) {
                continue;
            }
            let chain = by_parent.entry(parent).or_insert_with(|| {
                let mut seen = HashSet::new();
                let mut chain = Vec::new();
                // 1. Creation hierarchy (`component_within`), up to 1000 steps.
                let mut c = parent;
                for _ in 0..1000 {
                    if !seen.insert(c) {
                        break;
                    }
                    chain.push(c);
                    #[cfg(test)]
                    probe(1);
                    match comp_parent.get(&c) {
                        Some(&up) if c != 0 => c = up,
                        _ => break,
                    }
                }
                // 2. Placement hierarchy (`inside_component`) for reparented or nested subassemblies.
                if let Some(parents) = placed_parents.get(&parent) {
                    let mut visited_placed = HashSet::from([parent]);
                    let mut stack = parents.clone();
                    while let Some(p) = stack.pop() {
                        if p == 0 || !visited_placed.insert(p) {
                            continue;
                        }
                        if seen.insert(p) {
                            chain.push(p);
                        }
                        #[cfg(test)]
                        probe(1);
                        if let Some(up) = placed_parents.get(&p) {
                            stack.extend_from_slice(up);
                        }
                    }
                }
                chain
            });
            around.insert(id, chain.clone());
        }
        // Is `o` the placement `top` or inside its component (created or placed inside it)? `o`
        // is always the dragged placement or one a joint names, so `around` has it unless it is
        // no placement or sits at the root.
        let within = |o: u64, top: u64| -> bool {
            #[cfg(test)]
            probe(1 + around.get(&o).map_or(0, Vec::len));
            o == top || occ.get(&top).is_some_and(|&(_, tc)| around.get(&o).is_some_and(|a| a.contains(&tc)))
        };
        let mut members = vec![dragged];
        let mut member_ids = HashSet::from([dragged]);
        let mut member_components: HashSet<u64> = occ.get(&dragged).map(|&(_, c)| c).into_iter().collect();
        // Grow the chain one joint at a time; each pass adds a member or stops.
        for _ in 0..MAX_MOVED {
            // `members.iter().any(|m| within(o, *m))`, through the members' components.
            let inside = |o: u64| {
                #[cfg(test)]
                probe(1 + around.get(&o).map_or(0, Vec::len));
                member_ids.contains(&o) || around.get(&o).is_some_and(|a| a.iter().any(|c| member_components.contains(c)))
            };
            let next = joints.iter().find_map(|j| match (inside(j.a.occurrence), inside(j.b.occurrence)) {
                (true, false) => Some((j, j.b.occurrence)),
                (false, true) => Some((j, j.a.occurrence)),
                _ => None,
            });
            let Some((joint, other)) = next else {
                break;
            };
            if other == 0 {
                return Err(refused(format!("{} holds {} to the design's origin", joint.name, placement.name)));
            }
            // Only this member's placement is edited. A grounded ancestor fixes its own
            // transform, while its free contents may still move inside that frame.
            if doc.occurrences.iter().any(|o| o.id == other && o.grounded) {
                return Err(refused(format!(
                    "{} holds {} to grounded {}: it moves only as far as its joints allow (joint.reach)",
                    joint.name,
                    placement.name,
                    name(other)
                )));
            }
            if path.contains(&other) || within(dragged, other) {
                return Err(refused(format!("{} holds {} to the assembly it is in: drag {}", joint.name, placement.name, name(other))));
            }
            members.push(other);
            member_ids.insert(other);
            member_components.extend(occ.get(&other).map(|&(_, c)| c));
            if members.len() > MAX_MOVED {
                return Err(refused(format!("the chain of joints {} is in moves more than {MAX_MOVED} parts", placement.name)));
            }
        }
        // A member inside another one moves with it (moving both would move it twice).
        let tops: Vec<u64> = members.iter().copied().filter(|m| !members.iter().any(|o| o != m && within(*m, *o))).collect();
        let mut out = vec![path.to_vec()];
        for m in tops.into_iter().filter(|m| *m != dragged) {
            let parent = doc.occurrences.iter().find(|o| o.id == m).map_or(0, |o| o.parent);
            let mut chain = doc.first_path(parent);
            chain.push(m);
            out.push(chain);
        }
        Ok(out)
    }
}

/// What `occurrence.drag` with its parameters does: the placement dragged, the move (world), how it was given, and where
/// each placement it moves goes (in its parent).
struct Planned {
    path: Vec<u64>,
    world_move: Mat,
    t: Vec3,
    turn: Option<DragRotate>,
    moves: Vec<(u64, Mat)>,
}

impl Session {
    /// Where `occurrence.drag` with `params` would put the placements it moves (in their parents), those of `shown` taken
    /// from there: a frame of a drag whose command waits, which changes nothing.
    pub fn drag_frame(&self, params: &Value, shown: &BTreeMap<u64, Mat>) -> Result<BTreeMap<u64, Mat>> {
        planned(self, params, shown).map(|planned| planned.moves.into_iter().collect())
    }
}

fn planned(s: &Session, p: &Value, shown: &BTreeMap<u64, Mat>) -> Result<Planned> {
    let cmd = "occurrence.drag";
    let mut over = BTreeMap::new();
    if !shown.is_empty() {
        over.clone_from(&s.pending_moves);
        over.extend(shown.iter().map(|(o, m)| (*o, *m)));
    }
    let placed = |path: &[u64]| if shown.is_empty() { s.occurrence_placement(path) } else { s.occurrence_placement_with(path, &over) };
    let path = if p.get("occurrence").is_some() {
        let id = occurrence(s, p, cmd)?;
        occurrence_path(s, p, id, cmd)?
    } else {
        let path = p
            .get("path")
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty() && a.len() <= 64)
            .and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
            .ok_or_else(|| bad(cmd, "give `occurrence` or `path` (1..64 occurrence ids)"))?;
        s.occurrence_placement(&path).map_err(|e| bad(cmd, e.to_string()))?;
        path
    };
    // A move by `point - at`, or a turn about a world line (`rotate`, Assemble mode's Alt drag).
    let (world_move, t, turn) = if let Some(r) = p.get("rotate") {
        if p.get("at").is_some() || p.get("point").is_some() {
            return Err(bad(cmd, "give either `rotate` or `at` and `point`, not both"));
        }
        let turn = rotation(r, cmd)?;
        (solidcraft_doc::rigid(Vec3::ZERO, turn.origin.0, turn.axis.0, turn.angle), Vec3::ZERO, Some(turn))
    } else {
        if p.get("at").is_none() || p.get("point").is_none() {
            return Err(bad(cmd, "`at` and `point` must both be given"));
        }
        let at = move_vector(p, "at", Default::default(), true, cmd)?;
        let point = move_vector(p, "point", Default::default(), true, cmd)?;
        let t = point - at;
        (translation(t), t, None)
    };
    if let Some(id) = path.last() {
        super::mirror::placed_by_mirror(s, *id, cmd)?;
    }
    let group = s.drag_group(&path).map_err(|e| bad(cmd, e.to_string()))?;
    // A copy welded to what it is placed from drags it along, and so moves.
    if let Some(&id) = path.last() {
        super::placed_by_pattern(s, id, &group.iter().filter_map(|member| member.last().copied()).collect(), cmd)?;
    }
    let dragged = placed(&path).map_err(|e| bad(cmd, e.to_string()))?;
    let inverse = mat_inverse(&dragged.parent_world).ok_or_else(|| bad(cmd, "parent frame is singular"))?;
    let local_delta = mat_mul(&mat_mul(&inverse, &world_move), &dragged.parent_world);
    // Joints refer to shared occurrence definitions, and the solver places them through their
    // first path. Carry the selected placement's local change into that same frame before
    // moving its peers. Using the pointer's world delta directly would break the joint when
    // the selected instance has a different rotation from the first one.
    let parent = s.doc.occurrences.iter().find(|o| o.id == dragged.occurrence).map_or(0, |o| o.parent);
    let mut first_path = s.doc.first_path(parent);
    first_path.push(dragged.occurrence);
    let first = placed(&first_path).map_err(|e| bad(cmd, e.to_string()))?;
    let first_inverse = mat_inverse(&first.parent_world).ok_or_else(|| bad(cmd, "parent frame is singular"))?;
    let world_delta = mat_mul(&mat_mul(&first.parent_world, &local_delta), &first_inverse);
    // Every new position first, from the placements as they are, then all of them at once.
    let mut moves = Vec::with_capacity(group.len());
    for placement_path in &group {
        let placement = placed(placement_path).map_err(|e| bad(cmd, e.to_string()))?;
        let inverse = mat_inverse(&placement.parent_world).ok_or_else(|| bad(cmd, "parent frame is singular"))?;
        let delta =
            if placement.occurrence == dragged.occurrence { local_delta } else { mat_mul(&mat_mul(&inverse, &world_delta), &placement.parent_world) };
        let next = mat_mul(&delta, &placement.local);
        if !valid_position(&next) {
            return Err(bad(cmd, "drag exceeds supported numeric range"));
        }
        moves.push((placement.occurrence, next));
    }
    Ok(Planned { path, world_move, t, turn, moves })
}

/// `occurrence.drag`: move a placement by `point - at` in world coordinates (and the free chain
/// of joints it is in), capturing its position.
pub(super) fn drag(s: &mut Session, p: &Value) -> Result<Value> {
    let Planned { path, world_move, t, turn, moves } = planned(s, p, &BTreeMap::new())?;
    let moved: Vec<u64> = moves.iter().map(|(id, _)| *id).collect();
    if world_move != solidcraft_doc::IDENTITY {
        // In Assemble mode a drag is captured where it is made (#26617): the parts keep their
        // timeline start, and a Capture Position marker records the move, so the features before
        // it still build with the parts where they stood. A run of drags adds to one marker.
        // Elsewhere the drag moves the part's timeline start with it, as before.
        let assembling = s.assembling();
        let independent = moves.len() == 1 && matches!(path.as_slice(), [only] if s.independent_drag(*only));
        let mut moved = Vec::with_capacity(moves.len());
        for (id, next) in moves {
            s.clear_pending_move(id);
            if let Some(o) = s.doc_mut().occurrences.iter_mut().find(|o| o.id == id) {
                let prev = o.transform;
                o.transform = next;
                if assembling {
                    moved.push((id, prev));
                } else {
                    o.adjust_base_for_direct_move(&prev, &next);
                    s.doc_mut().note_placed(id);
                }
            }
        }
        let captured = !moved.is_empty() && super::capture_now(s, &moved, &[], &[])?.is_some();
        if independent {
            s.remember_placement(if captured { crate::DragProof::Captured } else { crate::DragProof::Moved });
        }
    }
    let continuous = p.get("continuous").and_then(Value::as_bool).unwrap_or(false);
    super::reply(DragResult {
        occurrence: path.last().copied().unwrap_or_default(),
        path,
        moved,
        translate: [t.x, t.y, t.z],
        rotate: turn.map(|r| DragTurned {
            origin: [r.origin.0.x, r.origin.0.y, r.origin.0.z],
            axis: [r.axis.0.x, r.axis.0.y, r.axis.0.z],
            angle: r.angle,
        }),
        continuous,
        param_warnings: Vec::new(),
    })
}

/// `rotate` as `occurrence.drag` reads it: `{origin, axis, angle}`, a finite point, a nonzero
/// finite axis and a finite angle in radians.
fn rotation(r: &Value, cmd: &str) -> Result<DragRotate> {
    let Some(keys) = r.as_object() else {
        return Err(bad(cmd, "rotate must be {origin: [x,y,z], axis: [x,y,z], angle: radians}"));
    };
    if let Some(k) = keys.keys().find(|k| !matches!(k.as_str(), "origin" | "axis" | "angle")) {
        return Err(bad(cmd, format!("rotate: unknown key `{k}` (origin, axis, angle)")));
    }
    if keys.get("origin").is_none() || keys.get("axis").is_none() {
        return Err(bad(cmd, "rotate needs origin and axis"));
    }
    let origin = move_vector(r, "origin", Vec3::ZERO, true, cmd)?;
    let axis = move_vector(r, "axis", Vec3::Z, false, cmd)?;
    // The turn normalises the axis and falls back to Z when it can't: an axis too short
    // (`[1e-300, 0, 0]`) or so long its length overflows is refused instead. Its largest component
    // above 1e-9 and below 1e150 keeps the length above 1e-9 and finite.
    let largest = axis.x.abs().max(axis.y.abs()).max(axis.z.abs());
    if largest.is_nan() || largest <= 1e-9 || largest >= 1e150 {
        return Err(bad(cmd, "rotate: axis is too short or too long to give a direction (largest component above 1e-9 and below 1e150)"));
    }
    let angle = r
        .get("angle")
        .and_then(Value::as_f64)
        .filter(|a| a.is_finite())
        .ok_or_else(|| bad(cmd, "rotate: angle must be a finite number of radians"))?;
    Ok(DragRotate { origin: Point3(origin), axis: Direction3(axis), angle })
}
