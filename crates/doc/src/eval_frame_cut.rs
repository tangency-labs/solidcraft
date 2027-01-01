//! What a Break or Trim of a sketch line does to the Frame Members on it (#42978): the pieces take the
//! line's place, each with the member's turn, material and appearance, and what was on the member goes
//! to the piece it stands on.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use cad_values::{Plane, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_sketch::Sketch;

use super::{SolvedSketch, frame_corners, pair_lines, path_in_frame, planar_line, segments, trimming, wire_line};
use crate::config::{Column, ConfigCloneMaps, ConfigTable, MAX_COLUMNS};
use crate::expr::Value;
use crate::frame::{self, TrimEnd, TrimTarget};
use crate::{Document, Feature, FeatureId, FeatureKind, Model, ModelState, PlaneRef};

/// The design and its model before a cut, which say what stands where on the lines.
pub struct CutFrames {
    doc: Arc<Document>,
    state: Arc<ModelState>,
    /// For each member a Trim/Extend works on (the step, the frame and the line), the ends it moved.
    trimmed: BTreeMap<(u64, u64, String), [Option<Plane>; 2]>,
}

/// What [`CutFrames::follow`] did beside changing the frames.
#[derive(Default)]
pub struct Followed {
    /// Each new member's body with the body it was cut from: its material and appearance are to be
    /// carried over, and then its cells in the configurations ([`copy_body_columns`]).
    pub bodies: Vec<(String, String)>,
    /// What could not be kept, a sentence each.
    pub lost: Vec<String>,
}

/// A line that was cut, and its pieces in order along it.
struct CutLine {
    line: String,
    pieces: Vec<String>,
}

impl CutLine {
    /// The piece that goes on as the line's own member: the one with its id, else the first.
    fn kept(&self) -> &str {
        self.pieces.iter().find(|p| **p == self.line).or(self.pieces.first()).map_or("", String::as_str)
    }
}

/// The sketch before and after the cut, in the coordinates of the feature that reads it.
type Seen = [SolvedSketch; 2];

impl CutFrames {
    /// `None` when no Frame Member stands on sketch `sketch`. `opened`: the design and its model with every feature
    /// when the sketch was opened, while the features after it are rolled back for its edit.
    pub fn before(doc: &Arc<Document>, model: &Model, opened: Option<(Arc<Document>, Arc<ModelState>)>, sketch: u64) -> Option<CutFrames> {
        if !doc.features.iter().any(|f| on_sketch(&f.kind, sketch)) {
            return None;
        }
        let ends = |st: &ModelState, frame: u64, line: &str| st.frame_members.iter().find(|r| r.feature == frame && r.line == line).map(|r| r.ends);
        let state = opened.as_ref().map_or_else(|| model.state(), |(_, state)| state.clone());
        let mut trimmed = BTreeMap::new();
        for f in &doc.features {
            let FeatureKind::FrameTrim { members, .. } = &f.kind else { continue };
            let run = model.result(f.id).filter(|r| !r.skipped && r.error.is_none()).map(|r| (model.state_before(f.id), r.state.clone()));
            // An earlier cut of this edit can have given a member's step to a piece, which that model does not know:
            // the step's members keep their places, so its member then is the one at the same place.
            let then = opened.as_ref().and_then(|(doc, _)| doc.feature(f.id)).and_then(|f| match &f.kind {
                FeatureKind::FrameTrim { members, .. } => Some(members),
                _ => None,
            });
            for (at, m) in members.iter().enumerate() {
                let then = then.and_then(|members| members.get(at)).unwrap_or(m);
                // A member's ends have no plane until a step moves them.
                let (was, now) = match &run {
                    Some((before, after)) => (ends(before, m.feature.0, &m.line), ends(after, m.feature.0, &m.line)),
                    None => (Some([None, None]), ends(&state, then.feature.0, &then.line)),
                };
                let (Some(was), Some(mut moved)) = (was, now) else { continue };
                for (end, was) in moved.iter_mut().zip(was) {
                    if *end == was {
                        *end = None;
                    }
                }
                trimmed.insert((f.id, m.feature.0, m.line.clone()), moved);
            }
        }
        Some(CutFrames { doc: doc.clone(), state, trimmed })
    }

    /// Follow `cuts` of sketch `sketch` (each a curve and its pieces, as they were made) in `doc`: the
    /// sketch was `before` and is `after`.
    pub fn follow(&self, doc: &mut Document, sketch: u64, before: &Sketch, after: &Sketch, cuts: &[(String, Vec<String>)]) -> Followed {
        let mut out = Followed::default();
        let lines = cut_lines(before, after, cuts);
        if lines.is_empty() {
            return out;
        }
        let frames: Vec<u64> = doc.features.iter().filter(|f| on_sketch(&f.kind, sketch)).map(|f| f.id).collect();
        let mut taken = names_taken(doc, &self.state);
        let seen_by = |f: &Feature| -> Option<Seen> {
            let now = self.state.sketch(sketch)?;
            let seen = |sk: &Sketch| {
                let ss = SolvedSketch { sketch: sk.clone(), ..now.clone() };
                path_in_frame(&self.doc, &ss, f.component).ok().map(std::borrow::Cow::into_owned)
            };
            Some([seen(before)?, seen(after)?])
        };
        for frame in frames {
            let Some(old) = doc.feature(frame).cloned() else { continue };
            let seen = seen_by(&old);
            // The body of each member there is, by the member's id: those from before, then the pieces'.
            let mut names = self.member_names(&old, seen.as_ref().map(|[before, _]| before));
            for cut in lines.iter().filter(|cut| lays_on(&old.kind, before, &cut.line)) {
                let whole = names.remove(&cut.line);
                for piece in &cut.pieces {
                    let Some(whole) = &whole else { break };
                    if piece == cut.kept() {
                        names.insert(piece.clone(), whole.clone());
                    } else {
                        let name = free_name(whole, &mut taken);
                        out.bodies.push((name.clone(), whole.clone()));
                        names.insert(piece.clone(), name);
                    }
                }
                if let Some(f) = doc.feature_mut(frame) {
                    self.follow_member(f, cut, seen.as_ref(), &mut names, &mut out.lost);
                }
                let on = OnFrame { frame, cut, names: &names, whole: whole.as_deref(), seen: seen.as_ref() };
                self.follow_references(doc, &on, &seen_by, &mut out.lost);
                turn_each_piece(doc, &on, &mut out);
            }
            if !old.body_names.is_empty()
                && let Some([_, now]) = &seen
                && let Some(f) = doc.feature_mut(frame)
            {
                name_by_place(f, &self.state, now, &names, &mut taken);
            }
        }
        out
    }

    /// The body of each member of frame `f`, by the member's id.
    fn member_names(&self, f: &Feature, before: Option<&SolvedSketch>) -> BTreeMap<String, String> {
        let FeatureKind::FrameMember { names, .. } = &f.kind else { return BTreeMap::new() };
        if !f.body_names.is_empty() {
            // A copy names its members by their places.
            let ids = before.and_then(|before| member_ids(&self.state, before, f)).unwrap_or_default();
            return ids.into_iter().zip(f.body_names.iter().cloned()).filter(|(_, name)| !name.is_empty()).collect();
        }
        let bodies: Vec<&str> = self.state.bodies.iter().filter(|b| b.feature == f.id).map(|b| b.name.as_str()).collect();
        let ids = frame::members_of_bodies(&self.doc, &self.state, f, &bodies).unwrap_or_default();
        let mut found: BTreeMap<String, String> = ids.into_iter().zip(bodies).filter_map(|(id, body)| Some((id?, body.to_string()))).collect();
        for (id, name) in names {
            found.entry(id.clone()).or_insert_with(|| name.clone());
        }
        found
    }

    /// Where member `id` of frame `f`, which may be a pair of points, runs beside a cut line.
    fn other_line(&self, f: &Feature, [before, after]: &Seen, id: &str) -> Option<(Vec3, Vec3)> {
        // One stroke of Trim can have cut both: as it ran before, else a piece of it that took its place already.
        if let Some(line) = line_of(before, id).or_else(|| line_of(after, id)) {
            return Some(line);
        }
        let FeatureKind::FrameMember { pairs, .. } = &f.kind else { return None };
        let pair: Vec<_> = pairs.iter().filter(|p| p.id == id).cloned().collect();
        pair_lines(&self.doc, &self.doc.evaluation_values(), f, &self.state, &pair).ok()?.pop().map(|(_, a, b)| (a, b))
    }

    /// Where the member of `frame` on `line`, which a Trim/Extend works on, runs.
    fn member_line(&self, vals: &BTreeMap<String, Value>, seen: Option<&Seen>, frame: FeatureId, line: &str) -> Option<(Vec3, Vec3)> {
        let laid = self.doc.feature(frame.0).and_then(|f| segments(&self.doc, vals, f, &self.state).ok());
        let there = laid.and_then(|(members, ..)| members.into_iter().find(|m| m.0 == line));
        there.map(|(_, a, b)| (a, b)).or_else(|| {
            let [_, now] = seen?;
            line_of(now, line)
        })
    }

    /// The pieces of `cut` that meet all the members `ids`. The line and they may only pass each other close by, where
    /// their tubes overlap: a piece meets them when it comes as near as the line did.
    fn meeting(&self, f: &Feature, cut: &CutLine, seen: Option<&Seen>, ids: &[String]) -> Option<Vec<String>> {
        let seen = seen?;
        let [before, after] = seen;
        let others = ids.iter().map(|id| self.other_line(f, seen, id)).collect::<Option<Vec<_>>>()?;
        let apart = |a: Vec3, b: Vec3| {
            let mut most = 0.0_f64;
            for (c, d) in &others {
                let (p, q) = solidcraft_geom::mesh_distance::closest_on_segments(a, b, *c, *d);
                most = most.max(p.dist(q));
            }
            most
        };
        let (a, b) = line_of(before, &cut.line)?;
        let near = apart(a, b) + frame_corners::CORNER_TOL;
        Some(cut.pieces.iter().filter(|piece| line_of(after, piece).is_some_and(|(a, b)| apart(a, b) <= near)).cloned().collect())
    }

    /// The frame's own lists and settings on the cut line go to its pieces. `bodies`: the body of each member.
    fn follow_member(&self, f: &mut Feature, cut: &CutLine, seen: Option<&Seen>, bodies: &mut BTreeMap<String, String>, lost: &mut Vec<String>) {
        let was = f.clone();
        let FeatureKind::FrameMember { lines, groups, names, corners, turns, .. } = &mut f.kind else { return };
        for list in std::iter::once(lines).chain(groups.iter_mut().map(|g| &mut g.lines)) {
            if let Some(at) = list.iter().position(|l| *l == cut.line) {
                list.splice(at..=at, cut.pieces.iter().cloned());
            }
        }
        if let Some(turn) = turns.remove(&cut.line) {
            turns.extend(cut.pieces.iter().map(|piece| (piece.clone(), turn)));
        }
        corners.retain_mut(|corner| {
            if !corner.lines().any(|l| l == cut.line) {
                return true;
            }
            let others: Vec<String> = corner.lines().filter(|l| *l != cut.line).map(str::to_string).collect();
            let to = match self.meeting(&was, cut, seen, &others) {
                None => cut.kept().to_string(),
                Some(met) => match met.as_slice() {
                    [one] => one.clone(),
                    // The corner is gone with the part that was trimmed away.
                    [] => return false,
                    _ => {
                        let others = others.iter().map(|l| format!("`{l}`")).collect::<Vec<_>>().join(", ");
                        lost.push(format!(
                            "Frame Member `{}`: `{}` was cut where it meets {others}, which has no setting of its own now",
                            was.name, cut.line
                        ));
                        return false;
                    }
                },
            };
            for m in corner.members.iter_mut().filter(|m| m.line == cut.line) {
                m.line.clone_from(&to);
            }
            true
        });
        // The parts of a tube that others cut (`L>X`: line L from where it meets X) are parts of the piece there.
        let part = |id: &str| -> Option<String> {
            let one = |x: &str| match self.meeting(&was, cut, seen, &[x.to_string()])?.as_slice() {
                [one] => Some(one.clone()),
                _ => None,
            };
            match (
                id.strip_prefix(cut.line.as_str()).and_then(|x| x.strip_prefix('>')),
                id.strip_suffix(cut.line.as_str()).and_then(|l| l.strip_suffix('>')),
            ) {
                (Some(x), _) => Some(format!("{}>{x}", one(x)?)),
                (None, Some(l)) => Some(format!("{l}>{}", one(l)?)),
                (None, None) => None,
            }
        };
        for list in [&mut *bodies, &mut *names] {
            let moved: Vec<(String, String)> = list.keys().filter_map(|id| Some((id.clone(), part(id)?))).filter(|(from, to)| from != to).collect();
            for (from, to) in moved {
                if let Some(name) = list.remove(&from) {
                    list.insert(to, name);
                }
            }
        }
        // A copy names its members by their places instead ([`name_by_place`]).
        if was.body_names.is_empty() {
            names.remove(&cut.line);
            names.extend(cut.pieces.iter().filter_map(|piece| Some((piece.clone(), bodies.get(piece)?.clone()))));
        }
    }

    /// The steps that name the member of the cut line go to the piece they work on.
    fn follow_references(&self, doc: &mut Document, on: &OnFrame<'_>, seen_by: &dyn Fn(&Feature) -> Option<Seen>, lost: &mut Vec<String>) {
        // The features are shared with other copies of the design until one is changed.
        if !doc.features.iter().any(|f| names_member(&f.kind, on)) {
            return;
        }
        let vals = self.doc.evaluation_values();
        for f in &mut doc.features {
            if !names_member(&f.kind, on) {
                continue;
            }
            let seen = seen_by(&*f);
            let author = self.doc.feature(f.id);
            // The piece a picked face is on, by where the face is now, else by where it was picked.
            let piece = |plane: &PlaneRef| -> Option<String> {
                let Some(PlaneRef::Face { at, .. }) = face_of(plane) else { return None };
                let face = author.and_then(|author| trimming::target_plane(&self.doc, &vals, author, &self.state, plane, &mut None).ok());
                let at = face.map_or(*at, |face| cad_geom::circle_points::onto_plane(*at, face.origin, face.normal()));
                let [_, now] = seen.as_ref()?;
                on.nearest(now, at).map(str::to_string)
            };
            let face = |plane: &mut PlaneRef, line: &mut String| match piece(&*plane) {
                Some(to) => {
                    on.move_face(plane, &to);
                    *line = to;
                }
                None => *line = on.cut.kept().to_string(),
            };
            let (label, id) = (f.name.clone(), f.id);
            match &mut f.kind {
                FeatureKind::FrameEndCap { ends, .. } => {
                    for e in ends.iter_mut().filter(|e| on.is(e.member.feature, &e.member.line)) {
                        face(&mut e.plane, &mut e.member.line);
                    }
                }
                FeatureKind::FrameEndPlate { ends, .. } => {
                    for e in ends.iter_mut().filter(|e| on.is(e.member.feature, &e.member.line)) {
                        face(&mut e.plane, &mut e.member.line);
                    }
                }
                FeatureKind::FramePlate { plane, member: Some(member), .. } => face(plane, &mut member.line),
                FeatureKind::FrameGusset { supports, .. } => {
                    for s in supports {
                        if let Some(member) = s.member.as_mut().filter(|m| on.is(m.feature, &m.line)) {
                            face(&mut s.plane, &mut member.line);
                        }
                    }
                }
                FeatureKind::FrameJointPlate { joints, .. } => {
                    for joint in joints {
                        // The plate lies over the ends that meet at the joint: the member's is the piece nearest to it.
                        let to = piece(&joint.plane).unwrap_or_else(|| on.cut.kept().to_string());
                        if on.on_member(&joint.plane) {
                            on.move_face(&mut joint.plane, &to);
                        }
                        for m in joint.members.iter_mut().filter(|m| on.is(m.member.feature, &m.member.line)) {
                            m.member.line.clone_from(&to);
                        }
                    }
                }
                FeatureKind::FrameTrim { members, to, end, .. } => {
                    let is_target = |t: &TrimTarget| matches!(t, TrimTarget::Member { member, .. } if on.is(member.feature, &member.line));
                    if to.iter().any(is_target) {
                        // The pieces the trimmed members run at, each once.
                        let mut met: Vec<String> = Vec::new();
                        for m in members.iter() {
                            let piece = self.member_line(&vals, seen.as_ref(), m.feature, &m.line).and_then(|line| on.run_at(seen.as_ref()?, line));
                            match piece {
                                Some(piece) if met.iter().any(|p| p == piece) => {}
                                Some(piece) => met.push(piece.to_string()),
                                None => lost.push(format!("`{label}` trims to `{}` only: check which piece it has to end at", on.cut.kept())),
                            }
                        }
                        if met.is_empty() {
                            met.push(on.cut.kept().to_string());
                        }
                        let each = |t: TrimTarget| -> Vec<TrimTarget> {
                            let TrimTarget::Member { member, side } = &t else { return vec![t] };
                            if !is_target(&t) {
                                return vec![t];
                            }
                            let on_piece = |line: &String| TrimTarget::Member {
                                member: frame::TrimMemberRef { feature: member.feature, line: line.clone() },
                                side: *side,
                            };
                            met.iter().map(on_piece).collect()
                        };
                        *to = std::mem::take(to).into_iter().flat_map(each).collect();
                    }
                    let alone = members.len() == 1;
                    let Some(member) = members.iter_mut().find(|m| on.is(m.feature, &m.line)) else { continue };
                    let moved = self.trimmed.get(&(id, on.frame, on.cut.line.clone())).copied();
                    let found = on.trimmed_piece(moved.unwrap_or([None, None]), *end, alone);
                    let sure = moved.is_some() && found.is_some();
                    if let Some((piece, side)) = found {
                        member.line = piece;
                        if alone {
                            *end = side;
                        }
                    } else {
                        member.line = on.cut.kept().to_string();
                    }
                    if !sure {
                        lost.push(format!("`{label}` trims only `{}` of the pieces: check which end it moves", member.line));
                    }
                }
                FeatureKind::FrameCope { member, end, .. } => {
                    let piece = match end {
                        crate::frame_cope::End::Start => on.cut.pieces.first(),
                        crate::frame_cope::End::End => on.cut.pieces.last(),
                    };
                    if let Some(name) = piece.and_then(|p| on.names.get(p)) {
                        member.0.clone_from(name);
                    }
                }
                _ => {}
            }
        }
    }
}

/// A cut line of one Frame Member: `names` has the body of each member now, `whole` is the one the line had.
struct OnFrame<'a> {
    frame: u64,
    cut: &'a CutLine,
    names: &'a BTreeMap<String, String>,
    whole: Option<&'a str>,
    seen: Option<&'a Seen>,
}

impl OnFrame<'_> {
    fn is(&self, feature: FeatureId, line: &str) -> bool {
        feature.0 == self.frame && line == self.cut.line
    }

    /// How the faces of the member on `line` are named: `F2:l1:face:16`.
    fn face_prefix(&self, line: &str) -> String {
        format!("F{}:{line}:", self.frame)
    }

    /// Whether `plane` is on a face of the cut line's member.
    fn on_member(&self, plane: &PlaneRef) -> bool {
        let prefix = self.face_prefix(&self.cut.line);
        crate::face_anchor::plane_face_anchor(plane).is_some_and(|a| a.target.name.contains(&prefix))
    }

    /// `plane`, on a face of the cut line's member, goes to the same face of piece `to`'s.
    fn move_face(&self, plane: &mut PlaneRef, to: &str) {
        let Some(PlaneRef::Face { name, anchor, .. }) = face_of_mut(plane) else { return };
        let (from, prefix) = (self.face_prefix(&self.cut.line), self.face_prefix(to));
        if let Some(name) = name {
            *name = name.replace(&from, &prefix);
        }
        if let Some(anchor) = anchor {
            anchor.target.name = anchor.target.name.replace(&from, &prefix);
            if let Some(body) = self.names.get(to) {
                anchor.target.body.clone_from(body);
            }
        }
    }

    /// The piece nearest to `at`.
    fn nearest(&self, now: &SolvedSketch, at: Vec3) -> Option<&str> {
        let near = |id: &str| away(now, id, at).unwrap_or(f64::INFINITY);
        self.cut.pieces.iter().min_by(|a, b| near(a).total_cmp(&near(b))).map(String::as_str)
    }

    /// The piece that the straight member from `a` to `b` runs at, carried on past both its ends.
    fn run_at(&self, [_, now]: &Seen, (a, b): (Vec3, Vec3)) -> Option<&str> {
        let (from, to) = (a.lerp(b, -1000.0), a.lerp(b, 1000.0));
        let off = |id: &str| {
            line_of(now, id).map_or(f64::INFINITY, |(c, d)| {
                let (p, q) = solidcraft_geom::mesh_distance::closest_on_segments(from, to, c, d);
                p.dist(q)
            })
        };
        self.cut.pieces.iter().min_by(|a, b| off(a).total_cmp(&off(b))).map(String::as_str)
    }

    /// The piece whose end a Trim/Extend moves, and that end, given the ends it `moved` before the cut and
    /// the `end` it asks for. `None` when one step can't say it any more: where it takes the end nearer each
    /// target, a piece's cut end may be the nearer one.
    fn trimmed_piece(&self, moved: [Option<Plane>; 2], end: TrimEnd, alone: bool) -> Option<(String, TrimEnd)> {
        let (side, plane) = match (end, moved) {
            (TrimEnd::Start, [plane, _]) => (TrimEnd::Start, plane),
            (TrimEnd::End, [_, plane]) => (TrimEnd::End, plane),
            (TrimEnd::Auto, [Some(plane), None]) => (TrimEnd::Start, Some(plane)),
            (TrimEnd::Auto, [None, Some(plane)]) => (TrimEnd::End, Some(plane)),
            (TrimEnd::Auto, _) => return None,
        };
        let Some(plane) = plane else {
            let outer = if side == TrimEnd::Start { self.cut.pieces.first() } else { self.cut.pieces.last() };
            return Some((outer?.clone(), side));
        };
        // Where the end is now, on the line that was cut.
        let [before, now] = self.seen?;
        let (a, b) = line_of(before, &self.cut.line)?;
        let at = plane.intersect_ray(a, b - a)?;
        let piece = self.nearest(now, at)?;
        if !alone && end.is_auto() {
            let (a, b) = line_of(now, piece)?;
            let (near, far) = if side == TrimEnd::Start { (a, b) } else { (b, a) };
            if near.dist(at) >= far.dist(at) {
                return None;
            }
        }
        Some((piece.to_string(), side))
    }
}

/// Whether `kind` is a Frame Member of separate members on sketch `sketch`: a continuous one keeps its
/// run by its list of curves ([`Document::follow_split_curve`]).
fn on_sketch(kind: &FeatureKind, sketch: u64) -> bool {
    matches!(kind, FeatureKind::FrameMember { path_sketch: Some(s), continuous: false, .. } if s.0 == sketch)
}

/// Whether the frame `kind` has a member on `line` of its sketch `sk`.
fn lays_on(kind: &FeatureKind, sk: &Sketch, line: &str) -> bool {
    let groups = frame::member_groups(kind);
    if groups.iter().any(|g| !g.lines.is_empty()) {
        return groups.iter().any(|g| g.lines.iter().any(|l| l == line));
    }
    match sk.wire_index(line) {
        Some(wire) => frame::is_member_wire(sk, wire),
        None => sk.curve_index(line).is_some_and(|curve| frame::is_member_line(sk, curve)),
    }
}

/// Whether `kind` is a step on the member of the cut line, other than a Rotate step.
fn names_member(kind: &FeatureKind, on: &OnFrame<'_>) -> bool {
    match kind {
        FeatureKind::FrameEndCap { ends, .. } => ends.iter().any(|e| on.is(e.member.feature, &e.member.line)),
        FeatureKind::FrameEndPlate { ends, .. } => ends.iter().any(|e| on.is(e.member.feature, &e.member.line)),
        FeatureKind::FramePlate { member: Some(m), .. } => on.is(m.feature, &m.line),
        FeatureKind::FrameGusset { supports, .. } => supports.iter().filter_map(|s| s.member.as_ref()).any(|m| on.is(m.feature, &m.line)),
        FeatureKind::FrameJointPlate { joints, .. } => {
            joints.iter().any(|j| on.on_member(&j.plane) || j.members.iter().any(|m| on.is(m.member.feature, &m.member.line)))
        }
        FeatureKind::FrameTrim { members, to, .. } => {
            members.iter().any(|m| on.is(m.feature, &m.line))
                || to.iter().any(|t| matches!(t, TrimTarget::Member { member, .. } if on.is(member.feature, &member.line)))
        }
        FeatureKind::FrameCope { member, .. } => on.whole == Some(member.0.as_str()),
        _ => false,
    }
}

/// The lines `cuts` cut, each with the pieces left of it: a stroke of Trim can cut a piece again. A line
/// left as one piece with its id is none of them.
fn cut_lines(before: &Sketch, after: &Sketch, cuts: &[(String, Vec<String>)]) -> Vec<CutLine> {
    let mut lines: Vec<CutLine> = Vec::new();
    for (curve, pieces) in cuts {
        let new = pieces.iter().filter(|p| *p != curve).cloned();
        let known = lines.iter().position(|l| l.line == *curve || l.pieces.contains(curve));
        match known.and_then(|at| lines.get_mut(at)) {
            Some(l) => l.pieces.extend(new),
            None => lines.push(CutLine { line: curve.clone(), pieces: std::iter::once(curve.clone()).chain(new).collect() }),
        }
    }
    for l in &mut lines {
        l.pieces.retain(|p| after.curve_index(p).is_some() || after.wire_index(p).is_some());
        let mut placed: Vec<(f64, String)> = l.pieces.drain(..).map(|p| (place(before, &l.line, after, &p).unwrap_or(f64::INFINITY), p)).collect();
        placed.sort_by(|a, b| a.0.total_cmp(&b.0));
        l.pieces = placed.into_iter().map(|(_, p)| p).collect();
    }
    lines.retain(|l| !l.pieces.is_empty() && l.pieces.iter().any(|p| *p != l.line));
    lines
}

/// [`cut_lines`] as each line with its pieces, for what stands on a line beside frames.
pub fn line_pieces_cut(before: &Sketch, after: &Sketch, cuts: &[(String, Vec<String>)]) -> Vec<(String, Vec<String>)> {
    cut_lines(before, after, cuts).into_iter().map(|cut| (cut.line, cut.pieces)).collect()
}

/// How far along `line` the middle of `piece` lies.
fn place(before: &Sketch, line: &str, after: &Sketch, piece: &str) -> Option<f64> {
    if let (Some(line), Some(piece)) = (before.curve_index(line), after.curve_index(piece)) {
        let piece = after.shape(piece)?;
        let (a, b) = piece.range();
        return Some(before.shape(line)?.param(piece.point((a + b) * 0.5)));
    }
    let wire = |sk: &Sketch, id: &str| wire_line(sk.wires.get(sk.wire_index(id)?)?).ok().flatten();
    let ((a, b), (c, d)) = (wire(before, line)?, wire(after, piece)?);
    Some(cad_geom::vector::distance_along(((c + d) * 0.5).into(), a.into(), (b - a).into()))
}

/// The ends of straight curve `id`, planar or in 3D.
fn line_of(ss: &SolvedSketch, id: &str) -> Option<(Vec3, Vec3)> {
    match ss.sketch.wire_index(id) {
        Some(wire) => wire_line(ss.sketch.wires.get(wire)?).ok().flatten(),
        None => planar_line(ss, ss.sketch.curve_index(id)?),
    }
}

/// How far `at` is from curve `id`.
fn away(ss: &SolvedSketch, id: &str, at: Vec3) -> Option<f64> {
    if let Some((a, b)) = line_of(ss, id) {
        return Some(at.dist_to_segment(a, b));
    }
    let shape = ss.sketch.shape(ss.sketch.curve_index(id)?)?;
    Some(shape.dist(ss.plane.to_local(at)))
}

/// The ids of the members of `f` with its sketch as `ss` has it, in the order their bodies are made.
fn member_ids(st: &ModelState, ss: &SolvedSketch, f: &Feature) -> Option<Vec<String>> {
    let mut st = st.clone();
    *st.sketches.iter_mut().find(|s| s.feature == ss.feature)? = Arc::new(ss.clone());
    frame::member_line_ids(&st, &f.kind).ok()
}

/// The names of a copy's bodies, by place, for the members it has now.
fn name_by_place(f: &mut Feature, st: &ModelState, now: &SolvedSketch, names: &BTreeMap<String, String>, taken: &mut BTreeSet<String>) {
    let Some(ids) = member_ids(st, now, f) else { return };
    let base = f.body_names.first().cloned().unwrap_or_default();
    f.body_names = ids.iter().map(|id| names.get(id).cloned().unwrap_or_else(|| free_name(&base, taken))).collect();
}

/// Each Rotate step on the cut line's member turns the piece that goes on as it, and a copy of the step right
/// after it each other piece.
fn turn_each_piece(doc: &mut Document, on: &OnFrame<'_>, out: &mut Followed) {
    let is_on = |f: &Feature| matches!(&f.kind, FeatureKind::FrameMemberTurn { member, .. } if on.is(member.feature, &member.line));
    let steps: Vec<u64> = doc.features.iter().filter(|f| is_on(f)).map(|f| f.id).collect();
    let set = |f: &mut Feature, piece: &str| {
        if let FeatureKind::FrameMemberTurn { member, .. } = &mut f.kind {
            member.line = piece.to_string();
        }
    };
    let kept = on.cut.kept();
    for step in steps {
        let Some(f) = doc.feature_mut(step) else { continue };
        set(f, kept);
        let label = f.name.clone();
        let blank = Feature { id: 0, name: String::new(), param_names: Vec::new(), ..f.clone() };
        for piece in on.cut.pieces.iter().rev().filter(|p| *p != kept) {
            let mut copy = blank.clone();
            set(&mut copy, piece);
            let Some(at) = doc.feature_index(step).map(|at| at.saturating_add(1)) else { continue };
            let marker = doc.marker.replace(at);
            let added = doc.insert_feature(copy, Vec::new());
            doc.marker = marker.map(|m| if added.is_ok() && m >= at { m.saturating_add(1) } else { m });
            match added {
                Ok(id) => {
                    // The configurations switch it with the step: by a column, and by the rules that drive it.
                    let maps = ConfigCloneMaps { features: BTreeMap::from([(step, id)]), ..ConfigCloneMaps::default() };
                    if let Err(e) = doc.configs.clone_targets(&maps) {
                        out.lost.push(format!("the configurations do not switch the copy of `{label}` that turns `{piece}`: {e}"));
                    }
                }
                Err(e) => out.lost.push(format!("`{label}` turns only `{kept}`: {e}")),
            }
        }
    }
}

/// Every body name the design or its model has: a new member takes none of them.
fn names_taken(doc: &Document, st: &ModelState) -> BTreeSet<String> {
    let mut taken: BTreeSet<String> = st.bodies.iter().map(|b| b.name.clone()).collect();
    taken.extend(doc.reserved_body_names.iter().chain(doc.materials.keys()).chain(doc.appearances.bodies.keys()).cloned());
    for f in &doc.features {
        taken.extend(f.body_names.iter().chain(&f.kept_names).chain(&f.split_names).cloned());
        if let FeatureKind::FrameMember { names, .. } = &f.kind {
            taken.extend(names.values().cloned());
        }
    }
    taken
}

/// The next free name after `whole`, a member's: `Post (3)` for a piece of `Post (2)`.
fn free_name(whole: &str, taken: &mut BTreeSet<String>) -> String {
    let base = crate::eval::disambiguated_body_name_base(whole).unwrap_or(whole);
    let name = (2usize..).map(|n| format!("{base} ({n})")).find(|n| !taken.contains(n)).unwrap_or_default();
    taken.insert(name.clone());
    name
}

/// The configurations' own material and appearance of body `from`, for body `to` as well. `false` when the table has
/// no room for one of them.
#[must_use]
pub fn copy_body_columns(configs: &mut ConfigTable, from: &str, to: &str) -> bool {
    let material = copy_column(configs, &Column::Material(from.to_string()), Column::Material(to.to_string()));
    copy_column(configs, &Column::Appearance(from.to_string()), Column::Appearance(to.to_string())) && material
}

/// Column `to` with the cells of `from`, where the table has that one. `false` when it has no room for it.
fn copy_column(configs: &mut ConfigTable, from: &Column, to: Column) -> bool {
    let Some(at) = configs.columns.iter().position(|c| c == from) else { return true };
    if configs.columns.contains(&to) {
        return true;
    }
    if configs.columns.len() >= MAX_COLUMNS {
        return false;
    }
    configs.columns.push(to);
    for row in &mut configs.rows {
        let cell = row.cells.get(at).cloned().unwrap_or_default();
        Arc::make_mut(row).cells.push(cell);
    }
    true
}

/// The picked face `plane` is on.
fn face_of(plane: &PlaneRef) -> Option<&PlaneRef> {
    match plane {
        PlaneRef::Face { .. } => Some(plane),
        PlaneRef::Offset { base, .. }
        | PlaneRef::Attached { base, .. }
        | PlaneRef::ThroughPoint { base, .. }
        | PlaneRef::AtAngle { base, .. }
        | PlaneRef::Flipped { base, .. } => face_of(base),
        _ => None,
    }
}

fn face_of_mut(plane: &mut PlaneRef) -> Option<&mut PlaneRef> {
    match plane {
        PlaneRef::Face { .. } => Some(plane),
        PlaneRef::Offset { base, .. }
        | PlaneRef::Attached { base, .. }
        | PlaneRef::ThroughPoint { base, .. }
        | PlaneRef::AtAngle { base, .. }
        | PlaneRef::Flipped { base, .. } => face_of_mut(base),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table with room for one more column takes the material's, and says that the appearance's did not fit.
    #[test]
    fn a_full_configuration_table_says_that_a_piece_has_no_column() {
        let mut configs = ConfigTable { columns: vec![Column::Material("Post".into()), Column::Appearance("Post".into())], ..Default::default() };
        configs.columns.extend((3..MAX_COLUMNS).map(|n| Column::Param(format!("p{n}"))));
        assert_eq!(configs.columns.len(), MAX_COLUMNS - 1);
        assert!(!copy_body_columns(&mut configs, "Post", "Post (2)"));
        assert_eq!((configs.columns.len(), configs.columns.last()), (MAX_COLUMNS, Some(&Column::Material("Post (2)".into()))));
        // A body without columns needs none, and the ones there are not made twice.
        assert!(copy_body_columns(&mut configs, "Rail", "Rail (2)"));
    }
}
