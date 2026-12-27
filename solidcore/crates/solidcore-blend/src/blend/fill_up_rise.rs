//! A concave round or chamfer that ends on a flat face from which another flat face rises within
//! the blend's width: its fill carried on up to that rising face (tangency-labs/solidcraft
//! #41953).
//!
//! Not upstream (solidcore's). The End of a blend lies on the one end face E at the edge's vertex,
//! carried on as far as the rails need. Where E stops at an inside edge N short of a rail, and
//! a face Q rises from there (an arm's top, level beside the corner and then sloping up), the
//! fill stops on E's plane beside Q with an open ledge between them. A top that falls away
//! instead trims the fill already. What is missing is the blend's own section, along the edge,
//! between E's plane and Q's.
//!
//! [`plan`] finds such ends before the blends are made and measures each one's piece; the
//! application makes the blends and joins it on. It is planned only where all the faces are
//! flat, three edges meet at the edge's end and at N's, and the rail meets Q's plane on Q's own
//! edge with the blend's face: a second bend within the width leaves the blend as it is made.

use crate::blend::fill_past_flat::{across, normal_on, of_face_first, others_at};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::blend::straight_wedge::{flat_wedge, StraightWedge, CORNER};
use crate::geom::extent3d::Extent3d;
use crate::math::det;
use crate::query::api_queries::edge_closest_point;
use crate::query::api_queries::{closest_on_faces, face_reach_box};
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::query::face::p1::linear_face_surface_box;
use crate::topology::{BrepId, EdgeId, FaceId};
use crate::{Brep, Kernel, Point3, Result, Vec3};

const OP: &str = "blend::fill_up_rise::plan";

/// How far the piece's wedge between the two planes may open: the least cosine of half its
/// angle. A face that rises back over the end face further than this is not planned.
const OPENS: f64 = 0.1;

/// The arc of a round's section: about `axis` from `reference`, `radius` from `centre`, as far as
/// `end` (radians).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SectionArc {
    /// Its centre.
    pub centre: Point3,
    /// The unit axis it turns about.
    pub axis: Vec3,
    /// The unit direction from the centre to its start.
    pub reference: Vec3,
    /// Its radius.
    pub radius: f64,
    /// How far it turns.
    pub end: f64,
}

/// What a concave blend's fill lacks under a face that rises beside its end: the part of the
/// prism of `section` along `along` that lies in the prism of `wedge` along `crease`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FillUpRise {
    /// The blend's section where its prism starts: the corner, then its contacts with the two
    /// faces.
    pub section: [Point3; 3],
    /// A round's section from the first contact to the second; `None` for a chamfer's, a line.
    pub arc: Option<SectionArc>,
    /// The unit direction of the edge, out past its end.
    pub along: Vec3,
    /// How far along it the section's prism runs.
    pub length: f64,
    /// The section of the wedge between the end face's plane and the rising one's, where its
    /// prism starts: a point on the edge between them, then one on each plane.
    pub wedge: [Point3; 3],
    /// The unit direction of that edge.
    pub crease: Vec3,
    /// How far along it the wedge's prism runs.
    pub width: f64,
    /// Points of the piece's faces on the end face's plane and on the blend's own face, and of
    /// the blend's edge on the end face's plane: on the blended body's boundary.
    pub on_body: [Point3; 3],
    /// A point inside it: open air in the blended body.
    pub inside: Point3,
    /// A point of its face that carries the blend on.
    pub on_blend: Point3,
}

/// The section of a blend of a straight edge between flat faces, at its corner: what a concave
/// one fills and a convex one takes off.
#[derive(Debug, Clone, Copy)]
pub(super) struct Section {
    corner: Point3,
    into: [Vec3; 2],
    /// From the corner to each contact.
    leg: f64,
    /// A round's radius and centre.
    ball: Option<(f64, Point3)>,
}

impl Section {
    /// The section at `corner` of the round of radius `size` in `w`, or of its equal chamfer.
    pub(super) fn of(w: &StraightWedge, corner: Point3, size: f64, round: bool) -> Option<Self> {
        let into = w.into;
        let [i0, i1] = into;
        let cos = i0.dot(i1);
        let (more, less) = (1.0 + cos, 1.0 - cos);
        if !(more > CORNER && less > CORNER) {
            return None;
        }
        let leg = if round {
            size * (more / less).sqrt()
        } else {
            size
        };
        let ball = round.then(|| (size, corner + (i0 + i1) * (leg / more)));
        leg.is_finite().then_some(Self {
            corner,
            into,
            leg,
            ball,
        })
    }

    /// A round's arc from its contact on side 0 to the one on side 1, `by` from the section.
    pub(super) fn arc(&self, by: Vec3) -> Option<SectionArc> {
        let (radius, centre) = self.ball?;
        let [a, b] = self.into.map(|i| self.corner + i * self.leg - centre);
        let turn = a.cross(b);
        let sine = turn.length();
        (sine > 0.0 && radius > 0.0).then(|| SectionArc {
            centre: centre + by,
            axis: turn * (1.0 / sine),
            reference: a * (1.0 / radius),
            radius,
            end: det::atan2(sine, a.dot(b)),
        })
    }

    /// The corner.
    pub(super) fn corner(&self) -> Point3 {
        self.corner
    }

    /// The contacts with the two faces.
    pub(super) fn contacts(&self) -> [Point3; 2] {
        self.into.map(|i| self.corner + i * self.leg)
    }

    /// The middle of the blend's own face in the section.
    pub(super) fn face_middle(&self) -> Point3 {
        let [one, two] = self.contacts();
        let middle = (one + two) * 0.5;
        match self.ball {
            Some((r, centre)) => {
                let out = middle - centre;
                centre + out * (r / out.length())
            }
            None => middle,
        }
    }

    /// How deep the section is at `at` along its leg on side `side`, along its other leg.
    fn depth(&self, side: usize, at: f64) -> Option<f64> {
        let (&along, &across) = (self.into.get(side)?, self.into.get(1 - side)?);
        let Some((r, centre)) = self.ball else {
            return Some(self.leg - at);
        };
        let from = self.corner + along * at - centre;
        let half = from.dot(across);
        let disc = half * half - from.dot(from) + r * r;
        (disc >= 0.0).then(|| -half - disc.sqrt())
    }
}

/// The plane through `at` square to `normal`: how far `p` lies from it along `along`, or `None`
/// where that direction runs in it.
fn up_to(p: Point3, along: Vec3, at: Point3, normal: Vec3) -> Option<f64> {
    let rate = along.dot(normal);
    (rate > CORNER).then(|| (at - p).dot(normal) / rate)
}

/// The pieces the fills of the concave ones of `edges`, rounds of radii `each` (`round`) or equal
/// chamfers of distances `each`, lack under a face that rises beside their ends; empty where
/// there is none.
///
/// # Errors
/// The kernel's errors from the topology walks and evaluations; a cancel.
pub fn plan(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    each: &[f64],
    round: bool,
) -> Result<Vec<FillUpRise>> {
    let mut found = Vec::new();
    if edges.len() != each.len() {
        return Ok(found);
    }
    let mut concave = Vec::new();
    for (&e, &size) in edges.iter().zip(each) {
        k.check_cancelled(OP)?;
        if is_concave_edge(k, b, e)? {
            concave.push((e, size));
        }
    }
    if concave.is_empty() {
        return Ok(found);
    }
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(found);
    }
    let tol = (size * 1e-9).max(1e-9);
    for (e, size) in concave {
        let Some(w) = flat_wedge(k, b, e, tol)? else {
            continue;
        };
        for at_end in [false, true] {
            let corner = if at_end { w.end } else { w.start };
            let Some(section) = Section::of(&w, corner, size, round) else {
                continue;
            };
            for side in [0, 1] {
                if let Some(p) =
                    past_end(k, b, &w, &section, at_end, side, (edges, each, round), tol)?
                {
                    found.push(p);
                }
            }
        }
    }
    Ok(found)
}

/// The piece `w`'s blend of section `section` lacks past its end (`at_end`) or its start, under a
/// face that rises along its face `side`.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one decision, in order
fn past_end(
    k: &mut Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    section: &Section,
    at_end: bool,
    side: usize,
    (edges, each, round): (&[EdgeId], &[f64], bool),
    tol: f64,
) -> Result<Option<FillUpRise>> {
    let [first, last] = w.vertices;
    let (v, along) = if at_end {
        (last, w.along)
    } else {
        (first, -w.along)
    };
    let at = section.corner;
    let (Some(&wall), Some(&other), Some(&into), Some(&across_it)) = (
        w.faces.get(side),
        w.faces.get(1 - side),
        w.into.get(side),
        w.into.get(1 - side),
    ) else {
        return Ok(None);
    };
    // the end face, between the edge's two faces at its vertex
    let Some(others) = others_at(b, v, w.edge)? else {
        return Ok(None);
    };
    let Some([low, beside]) = of_face_first(b, others, wall)? else {
        return Ok(None);
    };
    let Some(end) = across(b, low, wall)? else {
        return Ok(None);
    };
    if end == other || across(b, beside, other)? != Some(end) {
        return Ok(None);
    }
    let Some(wl) = flat_wedge(k, b, low, tol)?.filter(|wl| !wl.concave) else {
        return Ok(None);
    };
    let [low_first, low_last] = wl.vertices;
    let (far, bend) = if low_first == v {
        (low_last, wl.end)
    } else {
        (low_first, wl.start)
    };
    // the end face stops short of the rail
    let bend_at = (bend - at).dot(into);
    if !(bend_at > tol && bend_at < section.leg - tol) {
        return Ok(None);
    }
    // the rising face, across an inside edge from the end face
    let Some(others) = others_at(b, far, low)? else {
        return Ok(None);
    };
    let Some([up, inner]) = of_face_first(b, others, wall)? else {
        return Ok(None);
    };
    let Some(rising) = across(b, up, wall)? else {
        return Ok(None);
    };
    if [end, other].contains(&rising) || across(b, inner, end)? != Some(rising) {
        return Ok(None);
    }
    if [low, beside, up, inner].iter().any(|e| edges.contains(e)) {
        return Ok(None);
    }
    let Some(wn) = flat_wedge(k, b, inner, tol)?.filter(|wn| wn.concave) else {
        return Ok(None);
    };
    let Some(wu) = flat_wedge(k, b, up, tol)?.filter(|wu| !wu.concave) else {
        return Ok(None);
    };
    let (Some(end_normal), Some(rising_normal)) = (normal_on(&wl, end), normal_on(&wn, rising))
    else {
        return Ok(None);
    };
    let carried = |face: FaceId| {
        let faces = wn.faces.iter().zip(&wn.into);
        faces.into_iter().find(|(&f, _)| f == face).map(|(_, &i)| i)
    };
    let (Some(back), Some(rise)) = (carried(end), carried(rising)) else {
        return Ok(None);
    };
    // the heights, from the section, of the two planes over a point of it
    let heights = |p: Point3| {
        Some([
            up_to(p, along, at, end_normal)?,
            up_to(p, along, bend, rising_normal)?,
        ])
    };
    let contact = at + into * section.leg;
    let past = at + across_it * section.leg;
    let (Some([on_end, on_rising]), Some([past_end, past_rising]), Some([_, corner_rising])) =
        (heights(contact), heights(past), heights(at))
    else {
        return Ok(None);
    };
    // the rising face stands over the end face at the contact on this side alone
    if !(on_rising > on_end + tol && past_rising < past_end - tol) {
        return Ok(None);
    }
    // and its edge with the wall runs on past where the rail meets it
    let rail = contact + along * on_rising;
    let top = if wu.vertices.first() == Some(&far) {
        wu.end
    } else {
        wu.start
    };
    if (top - bend).dot(into) <= (rail - bend).dot(into) + tol {
        return Ok(None);
    }
    // a point of the section past the bend, half as deep as it is there
    let middle = (bend_at + section.leg) * 0.5;
    let Some(depth) = section.depth(side, middle) else {
        return Ok(None);
    };
    let within = at + into * middle + across_it * (depth * 0.5);
    let rib = at + into * middle + across_it * depth;
    let (Some([low_in, high_in]), Some([low_rib, high_rib])) = (heights(within), heights(rib))
    else {
        return Ok(None);
    };
    if !(depth > tol && high_in > low_in + tol && high_rib > low_rib + tol) {
        return Ok(None);
    }
    let on_edge = contact + along * on_end;
    // the section's triangle where the rising plane is the higher: cut on the line from contact
    // to contact at the share of it where the two are level; the heights over it run straight
    let (over, under) = (on_rising - on_end, past_end - past_rising);
    let share = over / (over + under);
    let cut = contact + (past - contact) * share;
    let corners = [
        bend,
        on_edge,
        rail,
        cut + along * (on_end + (past_end - on_end) * share),
    ];
    let mut reach = 0.0_f64;
    let mut span = [f64::INFINITY, f64::NEG_INFINITY];
    for (p, h) in [
        (at, 0.0),
        (at, corner_rising),
        (contact, on_end),
        (contact, on_rising),
        (past, past_end),
        (past, past_rising),
    ] {
        reach = reach.max((p + along * h - bend).length());
        let [from, to] = span;
        span = [h.min(from), h.max(to)];
    }
    let open = -back;
    let half = ((1.0 + open.dot(rise)) * 0.5).max(0.0).sqrt();
    if half.is_nan() || half < OPENS || !reach.is_finite() {
        return Ok(None);
    }
    let leg = 2.0 * reach / half;
    let [from, to] = span;
    let inside = within + along * ((low_in + high_in) * 0.5);
    let wide = 2.0 * reach;
    let by = along * (from - reach);
    let arc = section.arc(by);
    if section.ball.is_some() && arc.is_none() {
        return Ok(None);
    }
    let made = FillUpRise {
        section: {
            let [one, two] = section.into.map(|i| at + i * section.leg + by);
            [at + by, one, two]
        },
        arc,
        along,
        length: to - from + 2.0 * reach,
        wedge: [bend, bend + open * leg, bend + rise * leg].map(|p| p - wn.along * wide),
        crease: wn.along,
        width: 2.0 * wide,
        on_body: [
            within + along * low_in,
            (bend + on_edge + rail) * (1.0 / 3.0),
            rib + along * low_rib,
        ],
        inside,
        on_blend: rib + along * ((low_rib + high_rib) * 0.5),
    };
    for (&e, &size) in edges.iter().zip(each) {
        if e != w.edge && !apart(k, b, e, size, round, &corners, tol)? {
            return Ok(None);
        }
    }
    let clear = stands_clear(k, b, corners, [wall, other, end, rising], tol)?;
    Ok(clear.then_some(made))
}

/// Whether the blend `size` of the picked edge `e` keeps off the hull of `corners`. Between flat
/// faces what it takes or fills lies in the prism of its corner and two contacts, run on past the
/// edge's ends by the length of a leg: it keeps off where one side of that prism has all the
/// corners beyond it. Of any other edge, where the edge is further off than four sizes, the
/// contacts of a round between faces 28 degrees apart.
///
/// # Errors
/// The kernel's errors from the topology walks, evaluations and distances.
fn apart(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    size: f64,
    round: bool,
    corners: &[Point3],
    tol: f64,
) -> Result<bool> {
    let flat = flat_wedge(k, b, e, tol)?;
    let Some((w, section)) =
        flat.and_then(|w| Section::of(&w, w.start, size, round).map(|s| (w, s)))
    else {
        for &c in corners {
            let off = edge_closest_point(k, b, e, c)?.closest.distance;
            let spread = corners
                .iter()
                .fold(0.0_f64, |r, &o| r.max((o - c).length()));
            if off <= 4.0 * size + spread {
                return Ok(false);
            }
        }
        return Ok(true);
    };
    let ([i0, i1], [n0, n1]) = (w.into, w.normals);
    let length = (w.end - w.start).length();
    // on the side of each face the blend lies on: out of a concave edge's, into a convex one's
    let side = if w.concave { -1.0 } else { 1.0 };
    let beyond = |direction: Vec3, reach: f64| {
        corners
            .iter()
            .all(|&c| (c - w.start).dot(direction) >= reach - tol)
    };
    Ok(beyond(n0 * side, 0.0)
        || beyond(n1 * side, 0.0)
        || beyond(i0 + i1, section.leg * (1.0 + i0.dot(i1)))
        || beyond(w.along, length + section.leg)
        || beyond(-w.along, section.leg))
}

/// How many times the piece is halved at most, and how many parts of it are measured at once,
/// before [`stands_clear`] leaves the piece out.
const HALVINGS: usize = 24;
const PARTS: usize = 2048;

/// Whether no face of the body but `own` reaches the tetrahedron `corners`, so nothing stands in
/// it and no opening of the four lies beside it. A face is clear of a part of it when it is
/// further from the part's middle than its corners are; a part that is not known to be clear is
/// halved across its longest edge.
///
/// # Errors
/// The kernel's errors from the boxes and the distances; a cancel.
fn stands_clear(
    k: &mut Kernel,
    b: &mut Brep,
    corners: [Point3; 4],
    own: [FaceId; 4],
    tol: f64,
) -> Result<bool> {
    let bounds = corners.iter().fold(Extent3d::new(), |mut all, &c| {
        all.add_point(c);
        all
    });
    let mut parts: Vec<(FaceId, [Point3; 4])> = Vec::new();
    for f in b.face_list().to_vec() {
        k.check_cancelled(OP)?;
        if own.contains(&f) {
            continue;
        }
        let mut reach = face_reach_box(k, b, f)?;
        // a face straight one way can bulge between its edges, out of the box they give
        if let Some(surface) = linear_face_surface_box(k, b, f)? {
            reach = reach.union(&surface);
        }
        if reach.min_distance_squared(&bounds) <= tol * tol {
            parts.push((f, corners));
        }
    }
    for _ in 0..HALVINGS {
        if parts.is_empty() {
            return Ok(true);
        }
        if parts.len() > PARTS {
            return Ok(false);
        }
        k.check_cancelled(OP)?;
        let middle = |[p, q, r, s]: [Point3; 4]| (p + q + r + s) * 0.25;
        let asked: Vec<_> = parts.iter().map(|&(f, part)| (f, middle(part))).collect();
        let measured = closest_on_faces(k, b, BrepId::from_index(0), &asked)?;
        if measured.len() != parts.len() {
            return Ok(false);
        }
        let mut left = Vec::new();
        for (&(f, part), m) in parts.iter().zip(&measured) {
            let Ok(m) = m else {
                return Ok(false);
            };
            if m.distance <= tol {
                return Ok(false);
            }
            let at = middle(part);
            let reach = part.iter().fold(0.0_f64, |r, &c| r.max((c - at).length()));
            if m.distance <= reach + tol {
                left.extend(halves(part).map(|half| (f, half)));
            }
        }
        parts = left;
    }
    Ok(parts.is_empty())
}

/// The tetrahedron cut in two through the middle of its longest edge.
fn halves(part: [Point3; 4]) -> [[Point3; 4]; 2] {
    let [p, q, r, s] = part;
    let turned = [
        [p, q, r, s],
        [p, r, q, s],
        [p, s, q, r],
        [q, r, p, s],
        [q, s, p, r],
        [r, s, p, q],
    ];
    let [mut longest, ..] = turned;
    let length = |[a, b, ..]: [Point3; 4]| (b - a).length();
    for t in turned {
        if length(t) > length(longest) {
            longest = t;
        }
    }
    let [a, b, c, d] = longest;
    let m = (a + b) * 0.5;
    [[a, m, c, d], [m, b, c, d]]
}

/// The faces of `piece`, `fill`'s piece as a body, that carry the blend on.
///
/// # Errors
/// The kernel's errors from the distances.
pub fn on_blend(k: &mut Kernel, piece: &mut Brep, fill: &FillUpRise) -> Result<Vec<FaceId>> {
    let faces = piece.face_list().to_vec();
    let asked: Vec<_> = faces.iter().map(|&f| (f, fill.on_blend)).collect();
    let measured = closest_on_faces(k, piece, BrepId::from_index(0), &asked)?;
    let near = 1e-6 * fill.width;
    Ok(faces
        .into_iter()
        .zip(measured)
        .filter(|(_, m)| m.as_ref().is_ok_and(|m| m.distance <= near))
        .map(|(f, _)| f)
        .collect())
}
