//! The plan of a convex blend whose bands swallow small faces whole: for an application that
//! builds it as the blend of the part with those faces taken out and their neighbours extended
//! to meet (solidcore-ops `blend::consume`).
//!
//! Not upstream (solidcore's). Where a round or chamfer is asked on two or more edges of one face
//! (a narrow strip between two picked edges, a small corner cut whose top and both uprights are
//! picked) and is wider than that face, the face lies wholly in what the blend takes off: the
//! ball rolls off it onto the faces beyond. [`plan`] names those faces, the faces across their
//! picked edges (whose new edges the application blends once the faces are taken out), a point on
//! each other picked edge (to find it again), and the tolerances the application tests the
//! result to: within the part as it was, up to what a boolean of coincident faces leaves.
//!
//! A narrow flat face beside one edge of a chain is swallowed too, where the ball rolls wholly
//! past it on to a face that turns little from it (`passed_side`).
//!
//! The concave case is narrower (tangency-labs/solidcraft#22150): a flat strip whose two long
//! edges are both picked, parallel and concave, such as the floor of a V groove. A ball too
//! large to touch the strip touches both sides instead, on the part with the strip taken out,
//! where the sides meet behind it. [`plan`] decides that from the planes (`groove`). The
//! result holds the whole of the part as it was, the other way round from the convex case.

use std::collections::BTreeSet;

use crate::blend::carried_face::{plane_normal, SQUARE};
use crate::blend::contact_crossings::ROLL_TANGENCY_DEG;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::blend::run_out::{bars, holds_contact_line, loops_in_box, RunOut, RunOutKind};
use crate::blend::straight_wedge::{flat_wedge, straight_wedge, StraightWedge, CORNER};
use crate::math::{det, Vec2};
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::p5::remove_topological_edges_and_vertices;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, vertex, EdgeId, FaceId};
use crate::{Brep, Kernel, Point3, Result, Vec3};

/// A swallowed-faces plan ([`plan`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Consume {
    /// The faces with two or more picked edges, and those a chain's ball rolls past: taken out.
    pub swallowed: Vec<FaceId>,
    /// The faces across picked edges of those, and the face a ball rolls on to past one: their
    /// new edges are blended.
    pub beyond: Vec<FaceId>,
    /// Where a ball rolls past a face: the two faces it touches instead, for each such edge. Only
    /// the new edges between two of these are blended then, not one where two faces rolled on to
    /// meet each other. Empty where the faces are swallowed between their picked edges.
    pub meet: Vec<[FaceId; 2]>,
    /// Those of `beyond` across a picked edge that no other picked edge runs on from, on that face,
    /// at both its ends: such a pick is answered only by a new edge of the face. One that others
    /// run on from (the top of a corner cut between two picked rims) is answered by their meeting.
    /// With each such pick, what its own round takes over its own length, where that is known: a
    /// pick the blend leaves nothing of there is gone with its face, and needs no answer.
    pub answer: Vec<(FaceId, Option<RunOut>)>,
    /// A point on each picked edge not on a swallowed face, its middle: found again on the part
    /// with the faces taken out.
    pub kept: Vec<Point3>,
    /// The middles of the edges nobody picked that lie on the line of a picked edge of a swallowed
    /// face, past an opening that cuts that line: the healed part's edge has no edge on its own
    /// line there to stop its round, so these must still be edges of the result.
    pub sharp: Vec<Point3>,
    /// The distance points are found within: a billionth of the part's size.
    pub tolerance: f64,
    /// The volume of the blend outside the part as it was below which it lies within it: a
    /// trillionth of the cube of the part's size. Where the edges are concave, the volume of
    /// the part as it was outside the blend below which the blend holds it.
    pub outside: f64,
    /// Whether the edges are concave: the two sides of a strip, rounded over it ([`plan`]).
    pub concave: bool,
}

/// The plan for the blend of size `size` (radius or distance) of `picked` of `b`: `None` where
/// no face is swallowed, where convex and concave edges are mixed, or where the edges are
/// concave and are not the two sides of one strip that a round of radius `size` uses up (the
/// module's concave case, for rounds only). A face is taken as swallowed (a candidate the application's test of the result
/// settles) where two or more of its edges are picked, every vertex of it ends a picked edge of
/// it, and each of its other edges is no longer than [`ACROSS`] sizes: a strip between two
/// picked edges, or a small cut whose sides are picked, not a face the blend runs round. A flat
/// four-sided face beside one edge of a chain is taken too, where the ball rolls wholly past it on
/// to the next face.
///
/// # Errors
/// The kernel's errors from the topology walks, the edges' curves and the bounding box.
pub fn plan(k: &Kernel, b: &mut Brep, picked: &[EdgeId], size: f64) -> Result<Option<Consume>> {
    let mut concave_edges = 0usize;
    for &e in picked {
        if is_concave_edge(k, b, e)? {
            concave_edges += 1;
        }
    }
    let concave = concave_edges > 0;
    if concave && (concave_edges != picked.len() || picked.len() != 2) {
        return Ok(None);
    }
    let mut swallowed = BTreeSet::new();
    for &e in picked {
        for f in edge::faces(b, e, None)? {
            if swallowed.contains(&f) || !is_swallowed(b, f, picked, size)? {
                continue;
            }
            swallowed.insert(f);
        }
    }
    let mut beyond = BTreeSet::new();
    let mut meet = Vec::new();
    // Only without a face swallowed between its picked edges: such a pick keeps its result.
    if swallowed.is_empty() {
        let part_tol = b.tolerance();
        for &e in picked {
            if let Some(past) = passed_side(k, b, e, picked, size, part_tol)? {
                swallowed.insert(past.side);
                beyond.insert(past.next);
                meet.push([past.other, past.next]);
            }
        }
    }
    if swallowed.is_empty() {
        return Ok(None);
    }
    let mut answer = Vec::new();
    let mut kept = Vec::new();
    let mut lines = Vec::new();
    for &e in picked {
        let faces = edge::faces(b, e, None)?;
        if faces.iter().any(|f| swallowed.contains(f)) {
            lines.extend(points_on(k, b, e)?);
            for f in faces.into_iter().filter(|f| !swallowed.contains(f)) {
                beyond.insert(f);
                if !runs_on(b, e, f, picked, &swallowed)? {
                    answer.push((f, own_round(k, b, e, size)?));
                }
            }
            continue;
        }
        let Some(curve) = edge::curve(b, e)? else {
            return Ok(None);
        };
        let interval = edge::interval(b, e)?;
        kept.push(curve.evaluate_point(k, interval.evaluate(0.5))?);
    }
    let Some((part, tolerance)) = sizes(k, b)? else {
        return Ok(None);
    };
    if concave {
        let (Some(&strip), 1, &[first, second]) = (swallowed.first(), swallowed.len(), picked)
        else {
            return Ok(None);
        };
        if !groove(k, b, strip, [first, second], size, tolerance)? {
            return Ok(None);
        }
    }
    let mut sharp = Vec::new();
    for e in b.edge_list().to_vec() {
        if picked.contains(&e) || lines.is_empty() {
            continue;
        }
        let Some(on) = points_on(k, b, e)? else {
            continue;
        };
        let along = |&[start, _, end]: &[Point3; 3]| {
            (end - start).length_and_unit().is_some_and(|(_, u)| {
                on.iter()
                    .all(|&p| (p - start).cross(u).length() <= tolerance)
            })
        };
        if lines.iter().any(along) {
            sharp.push(on[1]);
        }
    }
    Ok(Some(Consume {
        swallowed: swallowed.into_iter().collect(),
        beyond: beyond.into_iter().collect(),
        meet,
        answer,
        kept,
        sharp,
        tolerance,
        outside: nothing_of(part),
        concave,
    }))
}

/// A narrow face a ball rolls wholly past ([`passed_side`]).
struct Past {
    /// The narrow face.
    side: FaceId,
    /// The face across the narrow face's far edge, which the ball touches instead.
    next: FaceId,
    /// The picked edge's other face.
    other: FaceId,
}

/// The flat face beside the convex edge `e` that the ball of radius `size` rolls wholly past, and
/// the flat face across its far edge that the ball touches instead. `None` where neither face of
/// `e` is one, or where `e` meets no other of `picked`: a lone round past a narrow face is built
/// another way.
///
/// The ball on both faces of `e` touches them `size tan(a / 2)` from it, where they turn by `a`.
/// Where the whole far edge is nearer than that, the ball would touch the narrow face's plane
/// past the far edge. That edge is convex, so this point is outside the plane beyond it. The ball
/// that touches that plane and `e`'s other face is therefore further in, clear of the narrow face.
/// The ball rolls on only where the far edge turns by no more than [`ROLL_TANGENCY_DEG`], as a
/// lone round does; past a sharper edge a round is trimmed at its crease, which this is not.
fn passed_side(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    picked: &[EdgeId],
    size: f64,
    tol: f64,
) -> Result<Option<Past>> {
    let Some(w) = flat_wedge(k, b, e, tol)?.filter(|w| !w.concave) else {
        return Ok(None);
    };
    let mut chained = false;
    for v in w.vertices {
        chained |= vertex::edges(b, v, None)?
            .iter()
            .any(|x| *x != e && picked.contains(x));
    }
    if !chained {
        return Ok(None);
    }
    let [n0, n1] = w.normals;
    let contact = size * det::tan(0.5 * det::atan2(n0.cross(n1).length(), n0.dot(n1)));
    let [f0, f1] = w.faces;
    for (face, other, into) in [(f0, f1, w.into[0]), (f1, f0, w.into[1])] {
        let around = face_edges(b, face)?;
        if around.len() != 4 || around.iter().any(|x| *x != e && picked.contains(x)) {
            continue;
        }
        for far in around {
            let (Some(s), Some(t)) = (edge::start_vertex(b, far)?, edge::end_vertex(b, far)?)
            else {
                continue;
            };
            if far == e || w.vertices.contains(&s) || w.vertices.contains(&t) {
                continue;
            }
            let mut nearer = true;
            for v in [s, t] {
                nearer &= (vertex::point(b, v)? - w.start).dot(into) < contact;
            }
            if !nearer {
                continue;
            }
            let Some(over) = flat_wedge(k, b, far, tol)?.filter(|x| !x.concave) else {
                continue;
            };
            let [m0, m1] = over.normals;
            let turn = det::atan2(m0.cross(m1).length(), m0.dot(m1));
            if turn > ROLL_TANGENCY_DEG.to_radians() {
                continue;
            }
            let next = over.faces.into_iter().find(|f| *f != face);
            if let Some(next) = next.filter(|f| !w.faces.contains(f)) {
                return Ok(Some(Past {
                    side: face,
                    next,
                    other,
                }));
            }
        }
    }
    Ok(None)
}

/// Takes the slits out of the flat faces of `b`: the lines with one face on both sides that end within
/// it. The heal leaves one of a line that split a neighbour of a swallowed face: the neighbour runs
/// on past where the line stopped, at the edge that is gone, and its two pieces are one face.
///
/// # Errors
/// The kernel's, reading the edges and taking them out.
pub fn take_slits_out(k: &mut Kernel, b: &mut Brep) -> Result<()> {
    let mut keep = Vec::new();
    let mut slits = false;
    for e in b.edge_list().to_vec() {
        if is_slit(b, e)? {
            slits = true;
        } else {
            keep.push(e);
        }
    }
    if !slits {
        return Ok(());
    }
    let mut ends = Vec::new();
    for &e in &keep {
        ends.extend(edge::start_vertex(b, e)?);
        ends.extend(edge::end_vertex(b, e)?);
    }
    remove_topological_edges_and_vertices(k, b, Some(&keep), Some(&ends))?;
    b.refresh_cached_topology();
    Ok(())
}

/// Whether `e` has one flat face on both sides and an end where no other edge is.
fn is_slit(b: &mut Brep, e: EdgeId) -> Result<bool> {
    let faces = edge::faces(b, e, None)?;
    let Some(&face) = faces.first() else {
        return Ok(false);
    };
    let flat = b
        .face(face)?
        .surface
        .as_ref()
        .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)));
    if !flat || faces.iter().any(|&f| f != face) {
        return Ok(false);
    }
    for v in [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?] {
        let Some(v) = v else {
            return Ok(false);
        };
        if vertex::edges(b, v, None)?.iter().all(|&x| x == e) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The size of `b`, its box's diagonal; `None` where it has none.
///
/// # Errors
/// The kernel's errors from the bounding box.
pub fn part_size(k: &Kernel, b: &mut Brep) -> Result<Option<f64>> {
    let part = calculate_bounding_box(k, b, BoundingBoxOptions::default())?
        .size()
        .length();
    Ok((part > 0.0 && part.is_finite()).then_some(part))
}

/// The volume read as none on a part of size `part` ([`part_size`]): a trillionth of its cube.
#[must_use]
pub fn nothing_of(part: f64) -> f64 {
    part * part * part * 1e-12
}

/// What the round of radius `size` of `e` takes off, from where the edge starts to where it ends;
/// `None` where that is no prism ([`bars`]).
///
/// # Errors
/// The kernel's errors from the edge's curve, its faces and its ends.
pub fn own_round(k: &Kernel, b: &mut Brep, e: EdgeId, size: f64) -> Result<Option<RunOut>> {
    let Some([start, _, end]) = points_on(k, b, e)? else {
        return Ok(None);
    };
    let Some(mut p) = bars(k, b, &[e], RunOutKind::Round, &[size])?.and_then(|mut p| p.pop())
    else {
        return Ok(None);
    };
    let along = p.x.cross(p.y);
    let [a, z] = [start, end].map(|q| (q - p.origin).dot(along));
    [p.from, p.to] = [a.min(z), a.max(z)];
    Ok(Some(p))
}

/// Where `e` starts, its middle and where it ends; `None` without a curve or an end vertex.
fn points_on(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<Option<[Point3; 3]>> {
    let (Some(s), Some(t)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
        return Ok(None);
    };
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let middle = curve.evaluate_point(k, edge::interval(b, e)?.evaluate(0.5))?;
    Ok(Some([vertex::point(b, s)?, middle, vertex::point(b, t)?]))
}

/// Whether at each end of `e` another of `picked`, on no swallowed face, bounds `face` too.
fn runs_on(
    b: &mut Brep,
    e: EdgeId,
    face: FaceId,
    picked: &[EdgeId],
    swallowed: &BTreeSet<FaceId>,
) -> Result<bool> {
    let ends = [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?];
    for v in ends {
        let Some(v) = v else {
            return Ok(false);
        };
        let mut on = false;
        for x in vertex::edges(b, v, None)? {
            if x == e || !picked.contains(&x) {
                continue;
            }
            let faces = edge::faces(b, x, None)?;
            on |= faces.contains(&face) && !faces.iter().any(|f| swallowed.contains(f));
        }
        if !on {
            return Ok(false);
        }
    }
    Ok(true)
}

/// How long, in blend sizes, an edge of a swallowed face that is not picked may be ([`plan`]):
/// the strip's ends, the cut's foot.
pub const ACROSS: f64 = 4.0;

/// Whether face `f` is taken as swallowed by the blend of size `size` of `picked` ([`plan`]).
fn is_swallowed(b: &mut Brep, f: FaceId, picked: &[EdgeId], size: f64) -> Result<bool> {
    let all = face_edges(b, f)?;
    let on: Vec<EdgeId> = all.iter().copied().filter(|x| picked.contains(x)).collect();
    if on.len() < 2 {
        return Ok(false);
    }
    let mut ends = BTreeSet::new();
    for &e in &on {
        ends.extend(edge::start_vertex(b, e)?);
        ends.extend(edge::end_vertex(b, e)?);
    }
    for &e in all.iter().filter(|x| !on.contains(x)) {
        let (Some(s), Some(t)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
            return Ok(false);
        };
        if !(ends.contains(&s) && ends.contains(&t)) {
            return Ok(false);
        }
        // the chord: a candidate's filter, the result's test settles it
        let across = (vertex::point(b, t)? - vertex::point(b, s)?).length();
        if across > ACROSS * size || across.is_nan() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The size of `b` (its bounding box's diagonal) and the distance points of it are found
/// within, a billionth of that. `None` for a part with no size.
fn sizes(k: &Kernel, b: &mut Brep) -> Result<Option<(f64, f64)>> {
    Ok(part_size(k, b)?.map(|part| (part, (part * 1e-9).max(1e-9))))
}

/// A side of a groove under a round over its floor ([`measure`]).
struct Side {
    /// The floor's edge on this side.
    wedge: StraightWedge,
    /// The side face.
    face: FaceId,
    /// The direction into the side face, square to the edge.
    into: Vec3,
    /// How far up the side the round's contact line lies.
    reach: f64,
}

/// A groove under a round over its floor ([`measure`]).
struct Groove {
    /// The two sides.
    sides: [Side; 2],
    /// The direction into the floor from the first side's edge, square to it.
    floor: Vec3,
    /// The floor's width.
    width: f64,
}

/// The groove of the concave `edges`, both on the flat face `strip`, under a round of radius `r`
/// that uses the strip up: `None` unless all of [`groove`]'s conditions hold but those on what
/// the side faces hold.
fn measure(
    k: &Kernel,
    b: &mut Brep,
    strip: FaceId,
    edges: [EdgeId; 2],
    r: f64,
    tolerance: f64,
) -> Result<Option<Groove>> {
    let [first, second] = edges;
    let (Some(one), Some(two)) = (
        straight_wedge(k, b, first, tolerance)?,
        straight_wedge(k, b, second, tolerance)?,
    ) else {
        return Ok(None);
    };
    // the face of each edge that is not the strip, and the direction into it
    let side = |one: &StraightWedge| match one.faces {
        [f, g] if f == strip => Some((g, one.into[1])),
        [g, f] if f == strip => Some((g, one.into[0])),
        _ => None,
    };
    let (Some((face_one, up_one)), Some((face_two, up_two))) = (side(&one), side(&two)) else {
        return Ok(None);
    };
    let along = one.along;
    let length = (one.end - one.start).length();
    if along.cross(two.along).length() > SQUARE {
        return Ok(None);
    }
    let levels = [two.start, two.end].map(|p| (p - one.start).dot(along));
    let level = |low: f64, high: f64| low.abs() <= tolerance && (high - length).abs() <= tolerance;
    if !(level(levels[0], levels[1]) || level(levels[1], levels[0])) {
        return Ok(None);
    }
    for wedge in [&one, &two] {
        if !square_ends(k, b, wedge, tolerance)? {
            return Ok(None);
        }
    }
    // the second edge from the first, square to them: across the strip
    let across = two.start - one.start;
    let across = across - along * across.dot(along);
    let width = across.length();
    // the sides' planes meet at `-up_one * deep_one`, which is also `across - up_two * deep_two`
    let cos = up_one.dot(up_two);
    let sin2 = 1.0 - cos * cos;
    if !(width > tolerance && sin2 > CORNER) {
        return Ok(None);
    }
    let (on_one, on_two) = (across.dot(up_one), across.dot(up_two));
    let deep_one = (on_two * cos - on_one) / sin2;
    let deep_two = on_two + deep_one * cos;
    if !(deep_one > tolerance && deep_two > tolerance) {
        return Ok(None);
    }
    // the ball's centre, from the first edge, and its tangent length from where the planes meet
    let sin = det::sqrt(sin2);
    let centre = (up_one + up_two) * (r / sin) - up_one * deep_one;
    let tangent = r * (1.0 + cos) / sin;
    let nearest = (centre.dot(across) / (width * width)).clamp(0.0, 1.0);
    let clear = (centre - across * nearest).length();
    if clear.is_nan() || clear <= r + tolerance {
        return Ok(None);
    }
    let (reach_one, reach_two) = (tangent - deep_one, tangent - deep_two);
    if !(reach_one > tolerance && reach_two > tolerance) {
        return Ok(None);
    }
    let floor = match one.faces {
        [f, _] if f == strip => one.into[0],
        _ => one.into[1],
    };
    Ok(Some(Groove {
        sides: [
            Side {
                wedge: one,
                face: face_one,
                into: up_one,
                reach: reach_one,
            },
            Side {
                wedge: two,
                face: face_two,
                into: up_two,
                reach: reach_two,
            },
        ],
        floor,
        width,
    }))
}

/// Whether a round of radius `r` on the concave `edges`, both on the flat face `strip`, uses the
/// strip up as one ball touching the two other faces. All of:
///
/// - both edges are straight between flat faces ([`straight_wedge`]), parallel, end to end
///   level, and at each end every other face at their vertices is flat and square to them;
/// - the other two faces' planes meet behind the strip, where the ball's centre line is the
///   crossing of those planes each moved out by `r`;
/// - each contact line lies beyond its edge, on its face;
/// - every point of the strip is more than `r` from the centre line: it lies behind the round;
/// - what the round covers of each side face, from its edge to its contact line, is plain: no
///   hole, boss, slot or other edge of the face comes into it.
///
/// A ball that reaches the strip leaves some of it, and is the ordinary blend's to build.
fn groove(
    k: &Kernel,
    b: &mut Brep,
    strip: FaceId,
    edges: [EdgeId; 2],
    r: f64,
    tolerance: f64,
) -> Result<bool> {
    let Some(Groove { sides, .. }) = measure(k, b, strip, edges, r, tolerance)? else {
        return Ok(false);
    };
    for Side {
        wedge,
        face,
        into,
        reach,
    } in &sides
    {
        let (face, into, reach) = (*face, *into, *reach);
        let run = (wedge.end - wedge.start).length();
        // the whole line, but for its two ends on the end faces' edges: the ends are square
        // ([`square_ends`]), so nothing of the line is left to them
        let inset = (2.0 * tolerance).min(run * 0.5);
        if !holds_contact_line(
            k,
            b,
            wedge,
            face,
            into,
            [inset, run - inset],
            reach,
            tolerance,
        )? {
            return Ok(false);
        }
        // the face between the edge and that line, but for the edge and the two ends
        let low = Vec2::new(inset, tolerance);
        let high = Vec2::new(run - inset, reach - tolerance);
        let met = loops_in_box(k, b, wedge, face, into, low, high, tolerance)?;
        if met.is_none_or(|m| m.outer || !m.holes.is_empty()) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether a round of radius `size` over both floor edges of a groove, `picked`, would cover a
/// hole or a boss: one with its rim in the floor, or in a side face between the floor and the
/// round's contact line. `Some(true)` for a boss, `Some(false)` for a hole, `None` for neither,
/// or where the edges are no such pair. For the refusal's words: [`plan`] gives no plan for
/// such a part.
///
/// # Errors
/// The kernel's errors from the topology walks, the edges' curves and the bounding box.
pub fn covered_in_groove(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    size: f64,
) -> Result<Option<bool>> {
    let &[first, second] = picked else {
        return Ok(None);
    };
    if !(is_concave_edge(k, b, first)? && is_concave_edge(k, b, second)?) {
        return Ok(None);
    }
    let beside = edge::faces(b, second, None)?;
    let Some(strip) = edge::faces(b, first, None)?
        .into_iter()
        .find(|f| beside.contains(f))
    else {
        return Ok(None);
    };
    let Some((_, tolerance)) = sizes(k, b)? else {
        return Ok(None);
    };
    let Some(Groove {
        sides,
        floor,
        width,
    }) = measure(k, b, strip, [first, second], size, tolerance)?
    else {
        return Ok(None);
    };
    let [one, two] = &sides;
    // the floor, the whole width of it, and each side up to its contact line
    for (wedge, face, into, reach) in [
        (&one.wedge, strip, floor, width),
        (&one.wedge, one.face, one.into, one.reach),
        (&two.wedge, two.face, two.into, two.reach),
    ] {
        let run = (wedge.end - wedge.start).length();
        let inset = (2.0 * tolerance).min(run * 0.5);
        let low = Vec2::new(inset, tolerance);
        let high = Vec2::new(run - inset, reach - tolerance);
        let Some(met) = loops_in_box(k, b, wedge, face, into, low, high, tolerance)? else {
            continue;
        };
        let Some(&(least, most)) = met.holes.first() else {
            continue;
        };
        // a boss rises from the face at an inside corner, a hole drops from it at an outside one
        for e in face_edges(b, face)? {
            let Some(curve) = edge::curve(b, e)? else {
                continue;
            };
            let middle = curve.evaluate_point(k, edge::interval(b, e)?.evaluate(0.5))?;
            let at = middle - wedge.start;
            let (x, y) = (at.dot(wedge.along), at.dot(into));
            if x >= least.x - tolerance
                && x <= most.x + tolerance
                && y >= least.y - tolerance
                && y <= most.y + tolerance
            {
                return Ok(Some(is_concave_edge(k, b, e)?));
            }
        }
    }
    Ok(None)
}

/// Whether, at both ends of `w`'s edge, every face at the vertex other than the edge's two is
/// flat and square to the edge.
fn square_ends(k: &Kernel, b: &mut Brep, w: &StraightWedge, tolerance: f64) -> Result<bool> {
    for v in w.vertices {
        for e in vertex::edges(b, v, None)? {
            for f in edge::faces(b, e, None)? {
                if w.faces.contains(&f) {
                    continue;
                }
                let Some(normal) = plane_normal(k, b, f, tolerance)? else {
                    return Ok(false);
                };
                if normal.cross(w.along).length() > SQUARE {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}
