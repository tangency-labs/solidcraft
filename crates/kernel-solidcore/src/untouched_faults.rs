//! The faults a part came in with that a step left as they were: a boolean or a split of such a
//! part is taken where every fault left in the result is one of these, away from what the step
//! did ([`left_alone`]), and refused for any other.
//!
//! An imported part can hold faces no full check passes (two edges drawn over each other, an edge
//! off its face), and the check reads the whole solid, so one such face used to refuse every step
//! on the part, wherever the step was. The rule here never reads a fault as harmless: it shows
//! that the step had no part in it, face by face and edge by edge, from the result's exact
//! history, exact distances to the step's tool, and the volume the step had to give.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cad_geom::det::DetMath;
use solidcore_record::Vec3;
use solidcraft_geom::Aabb3;
use solidcraft_smlib::CheckReport;

use crate::history::{Change, EdgeOrigin, FaceOrigin, History};
use crate::{Body, BoolOp, PointClass, Result};

/// The least clearance, in mm, between a fault left alone and what the step did.
const CLEARANCE: f64 = 0.01;

/// How far, as a share of the volumes compared, a volume may be off for the integration alone.
const VOLUME_SHARE: f64 = 1e-6;

/// The most faces of all the operands looked at in [`faces_where_asked`], and the fewest of one.
const LOOKED_AT: usize = 128;
const LOOKED_AT_LEAST: usize = 4;

/// The most shells of one operand near the step that are looked at one by one ([`looked_at`]).
const SHELLS: usize = 256;

/// A face, an edge or a vertex of a body, by its index in the body's record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Face(usize),
    Edge(usize),
    Vertex(usize),
}

/// How many times each test fails at each place.
type Faults<'a> = BTreeMap<(Place, &'a str), usize>;

/// Whether every fault in `detail`, the check of `body`, is one an operand came in with and the
/// step left alone. `checks` are the operands' own checks and `operands` the bodies, both in the
/// order of `body`'s history. What was left alone is then noted with `body`
/// ([`crate::validation::left_alone_note`]).
///
/// `true` only where all of this is shown, so what cannot be shown refuses the step as before:
/// - no operand has a fault that a step before this one made and no check has judged;
/// - every fault is at a named face, edge or vertex, which came through unchanged from one
///   operand's that fails the same test at least as often. An edge or a vertex held too wide for
///   the part ends the check before most of its tests: the rest are then run too, of the result
///   and of each operand ([`whole`]);
/// - those faces and edges are clear of every other operand (for an intersection, well inside it),
///   and of every face the step made;
/// - no face away from the step went missing or came twice, the faces near it are where the step
///   that was asked for puts them (all of them, or where they are many, some of each operand's),
///   and the volume is one that step can give, for an intersection exactly what is left of the
///   first body when the other is cut from it instead;
/// - the note is kept: a fault is never left without a word.
pub(crate) fn left_alone(body: &Body, detail: &str, checks: &[solidcraft_smlib::Result<CheckReport>], operands: &[&Body], did: Did<'_>) -> bool {
    // (shown before, of the same record)
    if crate::validation::left_alone_note(body).is_some() {
        return true;
    }
    if shown(body, detail, checks, operands, did).is_none() {
        return false;
    }
    // (written before it is kept: writing it may look up what is known of the body)
    let note = note(body, detail);
    crate::validation::known_kept(body, |k| k.left_alone = Some(note.into()))
}

/// The step asked for.
#[derive(Clone, Copy)]
pub(crate) enum Did<'a> {
    /// A boolean: of the first operand and all the others.
    Combined(BoolOp),
    /// A split of the one operand into these parts, all there are.
    Cut(&'a [Body]),
    /// Nothing but to take the body as one of the operand's separate pieces.
    Parted,
}

/// [`left_alone`], `None` at the first thing that is not shown.
fn shown(body: &Body, detail: &str, checks: &[solidcraft_smlib::Result<CheckReport>], operands: &[&Body], did: Did<'_>) -> Option<()> {
    let history = body.history()?;
    if operands.is_empty() || operands.len() != checks.len() || history.operands != operands.len() {
        return None;
    }
    let had = checks.iter().zip(operands);
    let had = had.map(|(check, operand)| whole(operand, &check.as_ref().ok()?.text)).collect::<Option<Vec<_>>>()?;
    let had = had.iter().zip(operands).map(|(text, operand)| self::faults(operand, text)).collect::<Option<Vec<_>>>()?;
    let detail = whole(body, detail)?;
    let faults = faults(body, &detail)?;
    if faults.is_empty() {
        return None;
    }
    came_in_so(operands, &had)?;
    let left = came_through(body, history, &faults, &had, operands)?;
    let boxes = operands.iter().map(|o| o.face_boxes()).collect::<Option<Vec<_>>>()?;
    let kept_where = if matches!(did, Did::Combined(BoolOp::Intersect)) { PointClass::Inside } else { PointClass::Outside };
    clear_of_operands(&left, operands, &boxes, kept_where)?;
    clear_of_made_faces(body, history, &left)?;
    match did {
        Did::Combined(op) => {
            let near = if op == BoolOp::Intersect { faces_shared(history, operands, &boxes)? } else { faces_accounted_for(history, &boxes, op)? };
            faces_where_asked(body, operands, &boxes, &near, op)?;
            volume_fits(body, operands, op)
        }
        Did::Cut(pieces) => pieces_fill(pieces, operands),
        Did::Parted => {
            let [whole] = operands else { return None };
            let (piece, whole) = (body.measured_volume().ok()?, whole.measured_volume().ok()?);
            (piece > 0.0 && piece <= whole * (1.0 + VOLUME_SHARE)).then_some(())
        }
    }
}

/// Shows the faults the operands have to be none a step before this one made: an operand another
/// boolean of the feature made, which no check has judged yet, is judged here the same way.
fn came_in_so(operands: &[&Body], had: &[Faults<'_>]) -> Option<()> {
    use crate::validation::{Keeps, how_kept_as_made, unjudged};
    for (operand, faults) in operands.iter().zip(had) {
        if !faults.is_empty() && unjudged(operand).is_some() {
            (how_kept_as_made(operand).ok()? == Keeps::LeftAlone).then_some(())?;
        }
    }
    Some(())
}

/// `text`, the check of `body`, or all the check finds where it ended early at edges or vertices
/// held too wide and nothing else ([`crate::validation::check_past_widths`]). `None` where the
/// check ended early for anything more, or the rest of it cannot be had.
fn whole<'a>(body: &Body, text: &'a str) -> Option<Cow<'a, str>> {
    use crate::validation::{is_header, is_skipped, is_width, test_name};
    let lines = || text.lines().map(str::trim).filter(|l| !l.is_empty() && !is_header(l));
    if !lines().any(is_skipped) {
        return Some(Cow::Borrowed(text));
    }
    lines().filter(|l| !is_skipped(l)).all(|l| test_name(l).is_some_and(is_width)).then_some(())?;
    crate::validation::check_past_widths(body).map(|text| Cow::Owned(text.to_string()))
}

/// The faults a check's text names, by their place in `body`'s record. `None` where a line says
/// anything but a failed test at a face, an edge or a vertex of the body, or these are not
/// numbered as the record's.
fn faults<'a>(body: &Body, text: &'a str) -> Option<Faults<'a>> {
    let mut out = Faults::new();
    let lines = || text.lines().map(str::trim).filter(|l| !l.is_empty() && !crate::validation::is_header(l));
    if lines().next().is_none() {
        return Some(out);
    }
    let (_, order) = crate::native::smlib_operand_ordered(body).ok()?;
    let order = order?;
    if !order.pieces.is_empty() {
        return None;
    }
    // An empty list says the check's order is the record's.
    let at = |list: &[usize], i: usize| if list.is_empty() { Some(i) } else { list.get(i).copied() };
    for line in lines() {
        // (a part of the check that did not run says nothing of what it would have found)
        let name = crate::validation::test_name(line)?;
        let face = tag(line, " [face ").map(|f| at(&order.faces, f).map(Place::Face));
        let edge = tag(line, " [edge ").map(|e| at(&order.edges, e).map(Place::Edge));
        let vertex = line.contains(" [vertex ").then(|| vertex_at(body, line).map(Place::Vertex));
        if face.is_none() && edge.is_none() && vertex.is_none() {
            return None;
        }
        for place in [face, edge, vertex].into_iter().flatten() {
            *out.entry((place?, name)).or_insert(0) += 1;
        }
    }
    Some(out)
}

/// The most lines of a check a refusal gives one by one; more are gathered by test.
const LINES: usize = 8;

/// The most places a refusal gives for one test.
const PLACES: usize = 4;

/// `detail`, the check of `body`, with where in the model each fault is. A long one is gathered by
/// test: how many times each fails, and the first places. As it is where a line cannot be placed.
pub(crate) fn placed(body: &Body, detail: &str) -> String {
    // (why the rest of the check did not run is no fault to place)
    let (skipped, failed): (Vec<&str>, Vec<&str>) = detail.lines().partition(|l| crate::validation::is_skipped(l.trim()));
    if !skipped.is_empty() {
        return format!("{}\n{}", all_placed(body, &failed.join("\n")), skipped.join("\n"));
    }
    all_placed(body, detail)
}

/// [`placed`] of a text whose every line is a failed test.
fn all_placed(body: &Body, detail: &str) -> String {
    let Some(found) = faults(body, detail).filter(|f| !f.is_empty()) else { return detail.to_string() };
    let lines: Vec<&str> = detail.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let tests = lines.iter().filter(|l| !crate::validation::is_header(l)).count();
    let mut out = String::new();
    if tests <= LINES {
        let places: BTreeSet<Place> = found.keys().map(|(place, _)| *place).collect();
        let places: Vec<String> = places.into_iter().map(|p| described(body, p)).collect();
        return format!("{}\nat {}", detail.trim_end(), places.join(", "));
    }
    out.push_str(&format!("{tests} failed tests:"));
    for (name, times, places) in by_test(&found) {
        out.push_str(&format!("\n{name}: {times} times, at {}", listed(body, &places)));
    }
    out
}

/// What to say of `body`, kept with the faults in `detail` left alone ([`left_alone`]).
fn note(body: &Body, detail: &str) -> String {
    let detail = whole(body, detail).unwrap_or(Cow::Borrowed(detail));
    let places: BTreeSet<Place> = faults(body, &detail).unwrap_or_default().into_keys().map(|(place, _)| place).collect();
    let places: Vec<Place> = places.into_iter().collect();
    format!("the part came in with faults SMLib's check refuses, away from this step; they are left as they were, at {}", listed(body, &places))
}

/// The faults by test: its name, how many times it fails, and where.
fn by_test<'a>(faults: &Faults<'a>) -> Vec<(&'a str, usize, Vec<Place>)> {
    let mut by: BTreeMap<&str, (usize, Vec<Place>)> = BTreeMap::new();
    for ((place, name), times) in faults {
        let (n, places) = by.entry(name).or_default();
        *n += times;
        places.push(*place);
    }
    by.into_iter().map(|(name, (n, places))| (name, n, places)).collect()
}

/// The first of `places` ([`PLACES`]), and how many more there are.
fn listed(body: &Body, places: &[Place]) -> String {
    let first: Vec<String> = places.iter().take(PLACES).map(|p| described(body, *p)).collect();
    match places.len().saturating_sub(PLACES) {
        0 => first.join(", "),
        more => format!("{} and {more} more", first.join(", ")),
    }
}

/// `place` by its number in the body's record and a point of it.
fn described(body: &Body, place: Place) -> String {
    let (name, at) = match place {
        // (a point of its boundary: one inside it takes a look at the whole body, a second of a large part)
        Place::Face(f) => (format!("face {f}"), face_point(body, f)),
        Place::Edge(e) => (format!("edge {e}"), crate::blend::edge_point(body, e)),
        Place::Vertex(v) => (format!("vertex {v}"), body.record().vertices.get(v).map(|v| Vec3::from(v.point))),
    };
    match at {
        Some(p) => format!("{name} near ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z),
        None => name,
    }
}

/// A point of face `f`: the middle of an edge of it, or a point inside where it has none.
fn face_point(body: &Body, f: usize) -> Option<Vec3> {
    let of = body.record().edges.iter().position(|e| e.uses.iter().any(|u| u.face as usize == f));
    of.and_then(|e| crate::blend::edge_point(body, e)).or_else(|| body.point_inside_face(f).ok())
}

/// The one vertex of `body` at the very point a check's line gives (`[vertex 3 at 0 12.5 4]`).
fn vertex_at(body: &Body, line: &str) -> Option<usize> {
    let (_, point) = line.rsplit_once(" [vertex ")?.1.split_once(']')?.0.split_once(" at ")?;
    let point: Vec<f64> = point.split(' ').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let mut there = body.record().vertices.iter().enumerate().filter(|(_, v)| *v.point.as_slice() == *point);
    there.next().filter(|_| there.next().is_none()).map(|(v, _)| v)
}

/// The number a check's line gives after `mark` (`[face 3]`).
fn tag(line: &str, mark: &str) -> Option<usize> {
    let (_, rest) = line.rsplit_once(mark)?;
    rest.split_once(']')?.0.parse().ok()
}

/// What of one operand holds the faults the step left alone: whole faces, and edges with nothing
/// but a warning on their curve.
#[derive(Default)]
struct Left {
    faces: BTreeSet<usize>,
    edges: BTreeSet<usize>,
    /// The largest tolerance of the faulty edges, and of the edges and corners of the faulty faces.
    tolerance: f64,
    /// `faces`, as the result's.
    made: BTreeSet<usize>,
}

/// The faulty faces and edges of the result, operand by operand, where each came through the step
/// unchanged and failed the same test before it.
fn came_through(body: &Body, history: &History, faults: &Faults<'_>, had: &[Faults<'_>], operands: &[&Body]) -> Option<Vec<Left>> {
    let mut left: Vec<Left> = operands.iter().map(|_| Left::default()).collect();
    // A face as it was, and which face that is.
    let kept = |face: usize| {
        let f = history.faces.get(face).filter(|f| f.change == Change::Kept)?;
        let [FaceOrigin::Face { operand, face }] = *f.origins.as_slice() else { return None };
        Some((operand, face))
    };
    for ((place, name), times) in faults {
        let failed = |operand: usize, was: Place| had.get(operand).and_then(|h| h.get(&(was, *name))).is_some_and(|n| n >= times).then_some(());
        match *place {
            Place::Face(face) => {
                let (operand, was) = kept(face)?;
                failed(operand, Place::Face(was))?;
                let left = left.get_mut(operand)?;
                left.faces.insert(was);
                left.made.insert(face);
            }
            Place::Edge(edge) => {
                let [EdgeOrigin::Edge { operand, edge: was }] = *history.edges.get(edge)?.origins.as_slice() else { return None };
                failed(operand, Place::Edge(was))?;
                same_edge(body, edge, operands.get(operand)?, was).then_some(())?;
                let left = left.get_mut(operand)?;
                if crate::validation::is_warning(name) {
                    left.tolerance = held_to(body, body.record().edges.get(edge)?).max(left.tolerance);
                    left.edges.insert(was);
                    continue;
                }
                for used in &body.record().edges.get(edge)?.uses {
                    let face = used.face as usize;
                    let (from, was) = kept(face)?;
                    (from == operand).then_some(())?;
                    left.faces.insert(was);
                    left.made.insert(face);
                }
            }
            Place::Vertex(vertex) => {
                // All the faces round it came through whole, from one operand, and it is there
                // where it was, held no wider.
                let around = body.record().edges.iter().filter(|e| e.vertices.contains(&(vertex as u32))).flat_map(|e| &e.uses);
                let around: BTreeSet<usize> = around.map(|u| u.face as usize).collect();
                let kept = around.iter().map(|f| kept(*f)).collect::<Option<Vec<_>>>()?;
                let (operand, _) = *kept.first()?;
                kept.iter().all(|(from, _)| *from == operand).then_some(())?;
                let now = body.record().vertices.get(vertex)?;
                let same = |v: &solidcore_record::brep::Vertex| v.point == now.point && now.tolerance <= v.tolerance;
                let mut was = operands.get(operand)?.record().vertices.iter().enumerate().filter(|(_, v)| same(v));
                was.find_map(|(was, _)| failed(operand, Place::Vertex(was)))?;
                let left = left.get_mut(operand)?;
                left.faces.extend(kept.into_iter().map(|(_, was)| was));
                left.made.extend(around);
            }
        }
    }
    for (left, operand) in left.iter_mut().zip(operands) {
        let bounds = |e: &&solidcore_record::brep::Edge| e.uses.iter().any(|u| left.faces.contains(&(u.face as usize)));
        let widest = operand.record().edges.iter().filter(bounds).map(|e| held_to(operand, e)).fold(left.tolerance, f64::max);
        left.tolerance = widest;
    }
    Some(left)
}

/// How closely `edge` of `body` and the corners it runs between are held.
fn held_to(body: &Body, edge: &solidcore_record::brep::Edge) -> f64 {
    let corners = edge.vertices.iter().filter_map(|v| body.record().vertices.get(*v as usize)).map(|v| v.tolerance);
    corners.fold(edge.tolerance, f64::max)
}

/// Whether edge `edge` of `body` is edge `was` of `operand` untouched: the same stretch of the same
/// curve between the same points, held as closely.
fn same_edge(body: &Body, edge: usize, operand: &Body, was: usize) -> bool {
    let (now, before) = (body.record(), operand.record());
    let (Some(e), Some(w)) = (now.edges.get(edge), before.edges.get(was)) else { return false };
    let ends = |r: &solidcore_record::brep::Brep, v: [u32; 2]| v.map(|v| r.vertices.get(v as usize).map(|v| v.point));
    let same = e.curve == w.curve && e.interval == w.interval && e.tolerance <= w.tolerance;
    same && ends(now, e.vertices) == ends(before, w.vertices) && ends(now, e.vertices)[0].is_some()
}

/// The gap between two boxes: no point of one is nearer the other.
fn gap(a: &Aabb3, b: &Aabb3) -> f64 {
    let off = |a: [f64; 2], b: [f64; 2]| (b[0] - a[1]).max(a[0] - b[1]).max(0.0);
    let (x, y) = (off([a.min.x, a.max.x], [b.min.x, b.max.x]), off([a.min.y, a.max.y], [b.min.y, b.max.y]));
    x.det_hypot(y).det_hypot(off([a.min.z, a.max.z], [b.min.z, b.max.z]))
}

fn all(boxes: &[Aabb3]) -> Aabb3 {
    boxes.iter().fold(Aabb3::EMPTY, |all, b| all.union(b))
}

fn margin(left: &Left) -> f64 {
    CLEARANCE.max(2.0 * left.tolerance)
}

/// Shows the faults left alone in each operand clear of every other operand: further off its
/// boundary than the margin, and on the side of it that the step keeps (`kept_where`).
fn clear_of_operands(left: &[Left], operands: &[&Body], boxes: &[Vec<Aabb3>], kept_where: PointClass) -> Option<()> {
    for (i, (left, body)) in left.iter().zip(operands).enumerate() {
        let margin = margin(left);
        for (j, (other, theirs)) in operands.iter().zip(boxes).enumerate() {
            if i == j {
                continue;
            }
            let whole = all(theirs);
            for &face in &left.faces {
                let own = boxes.get(i)?.get(face)?;
                if gap(own, &whole) > margin {
                    (kept_where == PointClass::Outside).then_some(())?;
                    continue;
                }
                faces_clear(body, face, own, other, theirs.iter().enumerate(), margin)?;
                let p = body.point_inside_face(face).ok()?;
                (other.classify_point(p).ok()? == kept_where).then_some(())?;
            }
            if !left.edges.is_empty() {
                // (a warning is of the edge's curve alone: only the edge has to be clear)
                let near: Vec<usize> = left.edges.iter().copied().filter(|e| beside(body, *e, boxes.get(i), &whole, margin)).collect();
                (kept_where == PointClass::Outside || near.len() == left.edges.len()).then_some(())?;
                let faces: Vec<usize> = (0..theirs.len()).collect();
                if let Some(d) =
                    (!near.is_empty()).then(|| crate::distance::edges_closest(body, &near, other, crate::distance::Members::Faces(&faces)))
                {
                    let d = d.ok()??;
                    (d.distance - d.unproved > margin).then_some(())?;
                }
                for edge in near {
                    let p = end_of(body, edge)?;
                    (other.classify_point(p).ok()? == kept_where).then_some(())?;
                }
            }
        }
    }
    Some(())
}

/// Whether edge `edge` may come within `margin` of `whole`, by the boxes of the faces it bounds.
fn beside(body: &Body, edge: usize, boxes: Option<&Vec<Aabb3>>, whole: &Aabb3, margin: f64) -> bool {
    let Some(e) = body.record().edges.get(edge) else { return true };
    let clear = |face: u32| boxes.and_then(|b| b.get(face as usize)).is_some_and(|b| gap(b, whole) > margin);
    !e.uses.iter().any(|u| clear(u.face))
}

fn end_of(body: &Body, edge: usize) -> Option<Vec3> {
    let r = body.record();
    let [v, _] = r.edges.get(edge)?.vertices;
    r.vertices.get(v as usize).map(|v| Vec3::from(v.point))
}

/// Shows face `face` of `body`, whose box is `own`, further than `margin` from each of `faces` of
/// `other`: by their boxes, and by the faces themselves where the boxes do not tell.
fn faces_clear<'a>(body: &Body, face: usize, own: &Aabb3, other: &Body, faces: impl Iterator<Item = (usize, &'a Aabb3)>, margin: f64) -> Option<()> {
    let near: Vec<usize> = faces.filter(|(_, b)| gap(own, b) <= margin).map(|(i, _)| i).collect();
    if near.is_empty() {
        return Some(());
    }
    let d = crate::distance::faces_closest(body, &[face], other, &near).ok()??;
    (d.distance - d.unproved > margin).then_some(())
}

/// Shows the faults left alone clear of the faces that come from no operand: a split's section.
fn clear_of_made_faces(body: &Body, history: &History, left: &[Left]) -> Option<()> {
    let from_a_face = |o: &FaceOrigin| matches!(o, FaceOrigin::Face { .. });
    let made: Vec<usize> = history.faces.iter().enumerate().filter(|(_, f)| !f.origins.iter().any(from_a_face)).map(|(i, _)| i).collect();
    if made.is_empty() {
        return Some(());
    }
    let boxes = body.face_boxes()?;
    let made: Vec<(usize, &Aabb3)> = made.into_iter().map(|i| boxes.get(i).map(|b| (i, b))).collect::<Option<_>>()?;
    for left in left {
        for &face in &left.made {
            faces_clear(body, face, boxes.get(face)?, body, made.iter().copied(), margin(left))?;
        }
        // An edge with a warning came through whole ([`same_edge`]), so no section crosses it.
    }
    Some(())
}

/// How many faces of the result each operand's faces are in, operand by operand, and how many of
/// those are the operand's face as it was.
#[allow(clippy::type_complexity)]
fn times_used(history: &History, boxes: &[Vec<Aabb3>]) -> Option<(Vec<Vec<usize>>, Vec<Vec<usize>>)> {
    let mut times: Vec<Vec<usize>> = boxes.iter().map(|b| vec![0; b.len()]).collect();
    let mut whole = times.clone();
    for f in &history.faces {
        for o in &f.origins {
            let FaceOrigin::Face { operand, face } = *o else { continue };
            *times.get_mut(operand)?.get_mut(face)? += 1;
            if f.change == Change::Kept {
                *whole.get_mut(operand)?.get_mut(face)? += 1;
            }
        }
    }
    Some((times, whole))
}

/// Shows that every face away from the step is in the result as `op` leaves it: all of the first
/// body's once, as they were, and of the tools' all so (a join) or none (a cut). The faces near
/// the step, operand by operand, are the answer. For an intersection see [`faces_shared`].
fn faces_accounted_for(history: &History, boxes: &[Vec<Aabb3>], op: BoolOp) -> Option<Vec<Vec<usize>>> {
    let tools_stay = match op {
        BoolOp::Union => true,
        BoolOp::Cut => false,
        BoolOp::Intersect => return None,
    };
    let (times, whole) = times_used(history, boxes)?;
    let wholes: Vec<Aabb3> = boxes.iter().map(|b| all(b)).collect();
    let mut near = vec![Vec::new(); boxes.len()];
    for (i, own) in boxes.iter().enumerate() {
        let want = if i == 0 || tools_stay { (1, 1) } else { (0, 0) };
        for (face, b) in own.iter().enumerate() {
            if wholes.iter().enumerate().any(|(j, w)| j != i && gap(b, w) <= CLEARANCE) {
                near.get_mut(i)?.push(face);
                continue;
            }
            ((*times.get(i)?.get(face)?, *whole.get(i)?.get(face)?) == want).then_some(())?;
        }
    }
    Some(near)
}

/// [`faces_accounted_for`] for an intersection: a face clear of every face of the other operands is
/// in the result once, as it was, where it lies inside them all, and gone where it does not.
fn faces_shared(history: &History, operands: &[&Body], boxes: &[Vec<Aabb3>]) -> Option<Vec<Vec<usize>>> {
    let (times, whole) = times_used(history, boxes)?;
    let wholes: Vec<Aabb3> = boxes.iter().map(|b| all(b)).collect();
    let mut near = vec![Vec::new(); boxes.len()];
    for (i, (operand, own)) in operands.iter().zip(boxes).enumerate() {
        let mut clear = Vec::new();
        for (face, b) in own.iter().enumerate() {
            let meets = |(j, w): (usize, &Aabb3)| {
                j != i && gap(b, w) <= CLEARANCE && boxes.get(j).is_none_or(|theirs| theirs.iter().any(|t| gap(b, t) <= CLEARANCE))
            };
            if wholes.iter().enumerate().any(meets) {
                near.get_mut(i)?.push(face);
            } else {
                clear.push(face);
            }
        }
        // (further than the clearance from every face of the others, so any point of it tells)
        let points = points_on_faces(operand, &clear)?;
        let mut shared = vec![true; clear.len()];
        for (_, other) in operands.iter().enumerate().filter(|(j, _)| *j != i) {
            for (shared, class) in shared.iter_mut().zip(other.classify_points(&points).ok()?) {
                *shared &= class == PointClass::Inside;
            }
        }
        for (face, shared) in clear.into_iter().zip(shared) {
            let want = if shared { (1, 1) } else { (0, 0) };
            ((*times.get(i)?.get(face)?, *whole.get(i)?.get(face)?) == want).then_some(())?;
        }
    }
    Some(near)
}

/// The faces of `near`, faces of `operand`, to look at: about `most` spread over the list, and some
/// of each shell's ([`LOOKED_AT_LEAST`]), so no separate piece of the body goes missing unseen.
/// `None` where there are too many shells for that.
fn looked_at(operand: &Body, near: &[usize], most: usize) -> Option<BTreeSet<usize>> {
    let spread = |faces: &[usize], most: usize| faces.iter().copied().step_by(faces.len().div_ceil(most).max(1)).collect::<Vec<_>>();
    let mut out: BTreeSet<usize> = spread(near, most).into_iter().collect();
    if out.len() == near.len() {
        return Some(out);
    }
    let near: BTreeSet<usize> = near.iter().copied().collect();
    let shells = operand.record().shells.iter().filter_map(|s| match s {
        solidcore_record::brep::Shell::Faces { faces, .. } => Some(faces),
        _ => None,
    });
    let shells = shells.map(|faces| faces.iter().map(|f| f.face as usize).filter(|f| near.contains(f)).collect::<Vec<_>>());
    let shells: Vec<Vec<usize>> = shells.filter(|faces| !faces.is_empty()).collect();
    (shells.len() <= SHELLS).then_some(())?;
    out.extend(shells.iter().flat_map(|faces| spread(faces, LOOKED_AT_LEAST)));
    Some(out)
}

/// A point of each face of `body`, within [`CLEARANCE`] of it: a corner where one is held that
/// closely, which costs no look at the kernel's form, and else a point inside the face.
fn points_on_faces(body: &Body, faces: &[usize]) -> Option<Vec<Vec3>> {
    let r = body.record();
    let mut corner: Vec<Option<Vec3>> = vec![None; r.faces.len()];
    for e in &r.edges {
        let held = |v: &&u32| r.vertices.get(**v as usize).is_some_and(|v| v.tolerance < CLEARANCE);
        let at = e.vertices.iter().find(held).and_then(|v| r.vertices.get(*v as usize)).map(|v| Vec3::from(v.point));
        for u in &e.uses {
            if let Some(c) = corner.get_mut(u.face as usize) {
                *c = c.or(at);
            }
        }
    }
    faces.iter().map(|f| corner.get(*f)?.map_or_else(|| body.point_inside_face(*f).ok(), Some)).collect()
}

/// Shows a point of each of the faces `near` the step to lie where `op` puts it: on the result's
/// boundary, in its material or outside, by where it lies in the other operands. A tool dropped,
/// or joined for cut, is told so. A point on another operand's own boundary tells nothing. Where
/// an operand has many faces near the step, some of them spread over its list are looked at
/// ([`looked_at`]): each point costs a look at the whole of each body.
fn faces_where_asked(body: &Body, operands: &[&Body], boxes: &[Vec<Aabb3>], near: &[Vec<usize>], op: BoolOp) -> Option<()> {
    let wholes: Vec<Aabb3> = boxes.iter().map(|b| all(b)).collect();
    let most = LOOKED_AT.checked_div(operands.len())?.max(LOOKED_AT_LEAST);
    let (mut points, mut want) = (Vec::new(), Vec::new());
    for (i, (operand, near)) in operands.iter().zip(near).enumerate() {
        let on = looked_at(operand, near, most)?.into_iter().map(|f| operand.point_inside_face(f)).collect::<Result<Vec<_>>>().ok()?;
        // Where each point lies in each other operand.
        let mut lies = vec![Vec::new(); on.len()];
        for (j, (other, whole)) in operands.iter().zip(&wholes).enumerate().filter(|(j, _)| *j != i) {
            let within = |p: &Vec3| gap(&Aabb3 { min: *p, max: *p }, whole) <= CLEARANCE;
            let asked: Vec<usize> = on.iter().enumerate().filter(|(_, p)| within(p)).map(|(k, _)| k).collect();
            let at: Vec<Vec3> = asked.iter().filter_map(|k| on.get(*k).copied()).collect();
            for (k, class) in asked.into_iter().zip(other.classify_points(&at).ok()?) {
                lies.get_mut(k)?.push((j, class));
            }
        }
        for (p, lies) in on.into_iter().zip(lies) {
            if lies.iter().any(|(_, c)| *c == PointClass::OnBoundary) {
                continue;
            }
            let inside = |tools: bool| lies.iter().any(|(j, c)| *c == PointClass::Inside && (*j > 0 || !tools));
            points.push(p);
            want.push(match op {
                BoolOp::Union if inside(false) => PointClass::Inside,
                BoolOp::Union => PointClass::OnBoundary,
                BoolOp::Cut if inside(true) => PointClass::Outside,
                BoolOp::Cut if i > 0 && !inside(false) => PointClass::Outside,
                BoolOp::Cut => PointClass::OnBoundary,
                // (a point near no other operand is outside it, so not in the result)
                BoolOp::Intersect if lies.len() + 1 == operands.len() && lies.iter().all(|(_, c)| *c == PointClass::Inside) => PointClass::OnBoundary,
                BoolOp::Intersect => PointClass::Outside,
            });
        }
    }
    (body.classify_points(&points).ok()? == want).then_some(())
}

/// Shows the volume of `body` to be one `op` of `operands` can have. An intersection's is shown
/// whole: with what a cut by the same tool leaves, it is the first body's. So the pieces of a plane
/// split, each an intersection with one side of the plane, sum to the body they came from.
fn volume_fits(body: &Body, operands: &[&Body], op: BoolOp) -> Option<()> {
    let made = body.measured_volume().ok()?;
    let volumes = operands.iter().map(|o| o.measured_volume()).collect::<Result<Vec<_>>>().ok()?;
    let (first, tools) = volumes.split_first()?;
    let tools_sum: f64 = tools.iter().sum();
    let (least, most) = match op {
        BoolOp::Union => (volumes.iter().copied().fold(0.0, f64::max), first + tools_sum),
        BoolOp::Cut => (first - tools_sum, *first),
        BoolOp::Intersect => {
            let [part, tool] = operands else { return None };
            // (unchecked: only its volume is read, and it is dropped here)
            let rest = crate::validation::within(None, || crate::boolean(part, tool, BoolOp::Cut)).ok()?;
            let rest = rest.map_or(Some(0.0), |r| r.measured_volume().ok())?;
            return (made > 0.0 && rest >= 0.0 && (made + rest - first).abs() <= VOLUME_SHARE * first).then_some(());
        }
    };
    let slack = VOLUME_SHARE * (first + tools_sum);
    (made > 0.0 && made >= least - slack && made <= most + slack).then_some(())
}

/// Shows that `pieces` have the volume of the one body they were cut from.
fn pieces_fill(pieces: &[Body], operands: &[&Body]) -> Option<()> {
    let [whole] = operands else { return None };
    let whole = whole.measured_volume().ok()?;
    let volumes = pieces.iter().map(|p| p.measured_volume()).collect::<Result<Vec<_>>>().ok()?;
    let sum: f64 = volumes.iter().sum();
    (volumes.iter().all(|v| *v > 0.0) && (sum - whole).abs() <= VOLUME_SHARE * whole).then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Of a body of many separate pieces, each piece has a face looked at, however few are asked
    /// for: one the step dropped is then seen.
    #[test]
    fn each_separate_piece_near_the_step_is_looked_at() {
        let cube = |i: usize| crate::box_solid(Vec3::new(3.0 * i as f64, 0.0, 0.0), Vec3::new(3.0 * i as f64 + 2.0, 2.0, 2.0)).unwrap();
        let cubes: Vec<Body> = (0..20).map(cube).collect();
        let body = crate::union_all(&cubes.iter().collect::<Vec<_>>()).unwrap();
        let near: Vec<usize> = (0..body.record().faces.len()).collect();
        let seen = points_on_faces(&body, &looked_at(&body, &near, 8).unwrap().into_iter().collect::<Vec<_>>()).unwrap();
        for i in 0..20 {
            let at = 3.0 * f64::from(i);
            assert!(seen.iter().any(|p| p.x >= at - 1e-9 && p.x <= at + 2.0 + 1e-9), "piece {i} is not looked at");
        }
    }
}
