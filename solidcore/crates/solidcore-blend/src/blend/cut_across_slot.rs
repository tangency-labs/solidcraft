//! Convex rounds or chamfers of two edges in one line, between the same two planes and of one
//! size, with a slot between the edges: the blend carried on across the part above the slot
//! (tangency-labs/solidcraft#42010).
//!
//! Not upstream (solidcore's). Each blend ends on the slot's wall at its edge's end, that wall
//! carried on past the slot's ceiling where the blend is higher than the slot: the part between
//! the two walls keeps its old corner there, a fin no edge of the part bounds. What the two
//! blends leave is their common section along the line between the edges.
//!
//! [`plan`] finds such pairs before the blends are made; the application makes the blends and
//! cuts the section between them, from midway along the one blend to midway along the other, where
//! only the fin is left of it.

use crate::blend::fill_up_rise::{Section, SectionArc};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::blend::run_out::{line_span, one_prism, Span};
use crate::blend::straight_wedge::{flat_wedge, StraightWedge};
use crate::query::api_queries::{closest_on_faces, edge_bounding_box};
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::topology::{edge, vertex, BrepId, EdgeId, FaceId};
use crate::{Brep, Kernel, Point3, Result, Vec3};

const OP: &str = "blend::cut_across_slot::plan";

/// What the blends of two edges in one line leave between them: the prism of `section`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CutAcrossSlot {
    /// The blends' section midway along the first blend: the corner, then its contacts with
    /// the two faces.
    pub section: [Point3; 3],
    /// A round's section from the first contact to the second; `None` for a chamfer's, a line.
    pub arc: Option<SectionArc>,
    /// The unit direction of the edges, from the first to the second.
    pub along: Vec3,
    /// How far along it the prism runs: to midway along the second blend.
    pub length: f64,
    /// Points of the two blends' own faces, on the blended body's boundary.
    pub on_blends: [Point3; 2],
    /// The point of the line midway between the edges, in the slot's open air.
    pub open: Point3,
}

/// The fins that blends of `edges`, rounds of radii `each` (`round`) or equal chamfers of distances
/// `each`, leave above the slots between them; empty where there is none. An edge nobody picked
/// that lies on the line between two picked ones keeps them apart.
///
/// # Errors
/// The kernel's errors from the topology walks and evaluations; a cancel.
pub fn plan(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    each: &[f64],
    round: bool,
) -> Result<Vec<CutAcrossSlot>> {
    let mut found = Vec::new();
    if edges.len() != each.len() || edges.len() < 2 {
        return Ok(found);
    }
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(found);
    }
    let tol = (size * 1e-9).max(1e-9);
    let mut wedges = Vec::new();
    for (&e, &size) in edges.iter().zip(each) {
        k.check_cancelled(OP)?;
        if let Some(w) = flat_wedge(k, b, e, tol)?.filter(|w| !w.concave) {
            wedges.push((w, size));
        }
    }
    let mut rest = wedges.as_slice();
    while let Some((&(a, size), others)) = rest.split_first() {
        rest = others;
        // `a` and the edges that carry its prism on, in their order along its line
        let along = |p: Point3| (p - a.start).dot(a.along);
        let span = |w: &StraightWedge| {
            let (t, u) = (along(w.start), along(w.end));
            ([t.min(u), t.max(u)], w.faces)
        };
        let mut line = vec![span(&a)];
        let mut done = false;
        for (w, other) in &wedges {
            if w.edge == a.edge {
                continue;
            }
            let apart = (w.start - a.start).cross(a.along).length();
            if one_prism([&a, w], [size, *other], apart, tol) {
                line.push(span(w));
                // the first of the edges of a line plans for all of them
                done |= !others.iter().any(|(o, _)| o.edge == w.edge);
            }
        }
        if done {
            continue;
        }
        line.sort_by(|([p, _], _), ([q, _], _)| p.total_cmp(q));
        for pair in line.windows(2) {
            let &[(first, own), (next, others)] = pair else {
                continue;
            };
            if let Some(cut) = between(k, b, &a, ([first, next], [own, others]), size, round, tol)?
            {
                found.push(cut);
            }
        }
    }
    Ok(found)
}

/// The fin between the blends `size` of two edges on the line of `a`, `first` and `next` where they
/// run along it from `a`'s start; `None` where they meet, another edge lies on the line between
/// them, the line runs on over a face there (the wall between two windows, whose tops are two
/// corners and not one a slot parts), something stands in the slot ([`slot_is_clear`]), or the
/// part does not come back above it: neither line the blends end on lies on the part midway
/// between the edges.
fn between(
    k: &mut Kernel,
    b: &mut Brep,
    a: &StraightWedge,
    ([first, next], faces_of): ([[f64; 2]; 2], [[FaceId; 2]; 2]),
    size: f64,
    round: bool,
    tol: f64,
) -> Result<Option<CutAcrossSlot>> {
    let ([begins, from], [to, ends]) = (first, next);
    if to - from <= tol {
        return Ok(None);
    }
    for e in b.edge_list().to_vec() {
        if let Some([t, u]) = line_span(Span::Obstacle, k, b, e, a.start, a.along, tol)? {
            if t.max(u) > from + tol && t.min(u) < to - tol {
                return Ok(None);
            }
        }
    }
    let on_line = |t: f64| a.start + a.along * t;
    let open = on_line((from + to) * 0.5);
    let Some(section) = Section::of(a, open, size, round) else {
        return Ok(None);
    };
    let faces = b.face_list().to_vec();
    let mut on_part = |p: Point3| -> Result<bool> {
        let asked: Vec<_> = faces.iter().map(|&f| (f, p)).collect();
        Ok(closest_on_faces(k, b, BrepId::from_index(0), &asked)?
            .iter()
            .any(|m| m.as_ref().is_ok_and(|m| m.distance <= tol)))
    };
    if on_part(open)? {
        return Ok(None);
    }
    let [one, two] = section.contacts();
    let back = on_part(one)? || on_part(two)?;
    if !back || !slot_is_clear(k, b, a, &section, [from, to], faces_of, tol)? {
        return Ok(None);
    }
    // midway between where the blends end on the slot's walls and the edges' far ends
    let [low, high] = walls_reach(k, b, a, &section, [from, to], tol)?;
    if low - begins <= tol || ends - high <= tol {
        return Ok(None);
    }
    let (starts, stops) = ((begins + low) * 0.5, (high + ends) * 0.5);
    let start = on_line(starts);
    let Some(section) = Section::of(a, start, size, round) else {
        return Ok(None);
    };
    let arc = section.arc(Vec3::new(0.0, 0.0, 0.0));
    if round && arc.is_none() {
        return Ok(None);
    }
    let [one, two] = section.contacts();
    let on = section.face_middle();
    let length = stops - starts;
    Ok(Some(CutAcrossSlot {
        section: [start, one, two],
        arc,
        along: a.along,
        length,
        on_blends: [on, on + a.along * length],
        open,
    }))
}

/// How far the slot's two walls lean over the edges beside it, along `a`'s line: the lowest place of
/// the wall at `from` and the highest of the one at `to`, as deep as the blend of `section` goes. A
/// blend ends on the wall carried on, so a wall is followed along its edges on the two faces.
fn walls_reach(
    k: &mut Kernel,
    b: &mut Brep,
    a: &StraightWedge,
    section: &Section,
    [from, to]: [f64; 2],
    tol: f64,
) -> Result<[f64; 2]> {
    let [mut low, mut high] = [from, to];
    let along = |p: Point3| (p - a.start).dot(a.along);
    let leg = (section.contacts()[0] - section.corner()).length();
    let corners = [from, to].map(|t| a.start + a.along * t);
    for e in b.edge_list().to_vec() {
        k.check_cancelled(OP)?;
        let (Some(v), Some(w)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
            continue;
        };
        let (p, q) = (vertex::point(b, v)?, vertex::point(b, w)?);
        for (side, corner) in corners.into_iter().enumerate() {
            let far = match [p, q].map(|end| (end - corner).length() <= tol) {
                [true, false] => q,
                [false, true] => p,
                _ => continue,
            };
            let run = far - corner;
            let deep = a.into.iter().map(|i| run.dot(*i)).fold(0.0, f64::max);
            if deep <= tol {
                continue;
            }
            let straight = line_span(
                Span::Certified,
                k,
                b,
                e,
                corner,
                run * run.length().recip(),
                tol,
            )?;
            let reached = if straight.is_some() {
                let at = along(corner) + run.dot(a.along) * (leg / deep);
                [at, at]
            } else {
                edge_bounding_box(k, b, e, false)?
                    .corners()
                    .into_iter()
                    .map(along)
                    .fold([f64::INFINITY, f64::NEG_INFINITY], |[l, h], t| {
                        [l.min(t), h.max(t)]
                    })
            };
            if side == 0 {
                low = low.min(reached[0]);
            } else {
                high = high.max(reached[1]);
            }
        }
    }
    Ok([low, high])
}

/// Whether nothing stands in the slot where the blends of `section` run on across it, from `from`
/// to `to` along `a`'s line. The slot's own edges in there are concave, or bound
/// one of the faces `faces_of` the two edges. Any other is an edge of something in it (a
/// rib set back from the front, a pin, a loose solid), which nobody picked. An edge is out of the
/// way where it is known to be: a straight one by its own points, any other by its box.
fn slot_is_clear(
    k: &mut Kernel,
    b: &mut Brep,
    a: &StraightWedge,
    section: &Section,
    [from, to]: [f64; 2],
    faces_of: [[FaceId; 2]; 2],
    tol: f64,
) -> Result<bool> {
    let [i0, i1] = a.into;
    let [n0, n1] = a.normals;
    let [one, _] = section.contacts();
    // the wedge between the two faces up to the chord of the section, as the sides of planes
    let sides = [
        (n0, 0.0),
        (n1, 0.0),
        (i0 + i1, (one - section.corner()).dot(i0 + i1)),
        // (the edges at the slot's ends are the legs' own)
        (a.along, to - 3.0 * tol),
        (-a.along, -(from + 3.0 * tol)),
    ];
    // how far `p` lies out past each side
    let past = |p: Point3| sides.map(|(n, reach)| (p - a.start).dot(n) - reach);
    for e in b.edge_list().to_vec() {
        k.check_cancelled(OP)?;
        let mut mouth = false;
        for f in edge::faces(b, e, None)? {
            mouth |= faces_of.iter().any(|own| own.contains(&f));
        }
        if mouth {
            continue;
        }
        let points = if let Some(w) = flat_wedge(k, b, e, tol)? {
            vec![w.start, w.end]
        } else {
            edge_bounding_box(k, b, e, false)?.corners().to_vec()
        };
        // (a point on a side counts as in: a rib may end in the plane of a blended face)
        let mut out = [true; 5];
        for p in points {
            for (o, d) in out.iter_mut().zip(past(p)) {
                *o &= d > tol;
            }
        }
        if !out.contains(&true) && !is_concave_edge(k, b, e)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The faces of `piece`, `cut`'s piece as a body, that carry the blend on.
///
/// # Errors
/// The kernel's errors from the distances.
pub fn on_blend(k: &mut Kernel, piece: &mut Brep, cut: &CutAcrossSlot) -> Result<Vec<FaceId>> {
    let [from, _] = cut.on_blends;
    let at = from + cut.along * (cut.length * 0.5);
    let faces = piece.face_list().to_vec();
    let asked: Vec<_> = faces.iter().map(|&f| (f, at)).collect();
    let measured = closest_on_faces(k, piece, BrepId::from_index(0), &asked)?;
    let near = 1e-9 * cut.length;
    Ok(faces
        .into_iter()
        .zip(measured)
        .filter(|(_, m)| m.as_ref().is_ok_and(|m| m.distance <= near.max(1e-9)))
        .map(|(f, _)| f)
        .collect())
}
