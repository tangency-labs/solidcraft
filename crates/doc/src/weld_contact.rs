//! Fillet welds along the line where one part rests on another (pg-test-frame): a round post
//! coped under a tube, a tube's end against another tube's rounded side, a member's foot on a
//! curved cut-out.
//!
//! The joint is read from the resting part's own faces and edges. An edge on the other part is
//! the bead's root where exactly one of its two faces lies on that part (its seat) and the other
//! rises off it (its wall); an edge with both faces on the other part lies inside the contact and
//! carries no bead. Roots that meet end to end are one run, also across pairs of parts (Q3). All
//! around keeps the runs round the outside of the seat and drops those round a bore: a run whose
//! bead faces the middle of the footprint.
//!
//! Along a root, stations are laid from the edge's exact curve where it turns. At each, one leg
//! runs along the part below and one up the wall, both square to the root (`n × t` of each
//! face's normal), and each toe is put on its part's surface at the leg's length from the root,
//! so a leg over a rounded corner follows it round (Q2). Where two edges meet at a corner the
//! section is the mitre: the point where the toe lines of both sides cross. Each leg is laid
//! through points on its part, so it follows a part that curves rather than cutting through it,
//! and is cut back where its part curves away so far that the face would run through it. The
//! application path (`display_fillets`) sews the outside faces of each supported stretch with
//! shared rails and no internal caps. A symmetric flush mitre uses a separate analytic runout.
//! The older loft and boolean builders remain available to the local comparison probes.

use solidcraft_geom::Vec3Geom;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::bead::End;
use solidcraft_kernel::{
    Body, BoolOp, ChamferSide, EdgeCurve, EdgeCurveKind, EdgeSpec, FaceSpec, LoftPoint, LoftShape, PointClass, SurfSpec, boolean, box_solid, chamfer_sides,
    check_kept, loft_regions, loft_regions_shaped, sew_touching_traced,
};

use crate::weld_build::faced_section;
use crate::weld_fillet::{FilletFace, FilletSize};

/// An edge `edge` of part `part` lying on part `on` along all its length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContactEdge {
    pub part: usize,
    pub edge: usize,
    pub on: usize,
}

/// How near the other part a point lies on it (mm).
const TOUCH: f64 = 0.05;

/// How far in from an edge's end, along the edge, the face under its end station is asked for
/// (mm): under [`TOUCH`], so the point is still on the part below.
const END_INSET: f64 = 0.02;

/// How far into a face from its edge's middle the face is asked for the other part under it
/// (mm): a wall rising at 6° or more is off the other part there.
const STEP_IN: f64 = 0.5;

/// The steps a curved edge is read in along its parameter, before thinning.
const CURVE_STEPS: usize = 24;

/// The farthest apart two stations may be (mm): the bead between them still follows the faces.
const MAX_GAP: f64 = 8.0;

/// How far a root may turn (radians, about 10°) from the last station before another is laid.
const TURN: f64 = 0.17;

/// The most sections one loft takes: a longer edge is several lofts, each starting on the last
/// one's end section (a smooth loft through many sections costs more and swings more).
const MAX_SECTIONS: usize = 12;

/// The least cosine of half the turn at a corner that is mitred (a turn of about 140°): sharper,
/// the mitre would run far out, and the runs end at the corner instead.
const MITRE_FLOOR: f64 = 0.34;

/// How far a side's way at a joint may lean out of the other side's face (the sine, about 6°)
/// and the two faces still count as one there.
const SAME_FACE: f64 = 0.1;

/// Discovery window for a potential root, including curved runouts.
const ANGLE_RANGE: [f64; 2] = [0.17, 3.054];

// Requested limit for a sized fillet (AWS D1.1:2000 §2.4.1.1 / Annex II,
// project standards index). Retain the wider discovery range to find a
// tangent runout. A supported All around run may continue through a
// wider opening for display, with a joint classification warning.
const MAX_FILLET_OPENING: f64 = 3.0 * std::f64::consts::FRAC_PI_4;

/// Why a section whose chord's middle lies in a part is left out.
const OUTSIDE_CORNER: &str = "an outside corner: the bead would lie inside the part";

/// The least angle a flat-faced bead's face leaves each part at, at its toe (radians, 22.5°): what
/// a flat face between equal legs has in a corner of 135°, the widest a fillet is sized for
/// ([`ANGLE_RANGE`]). A face that would lie flatter on a part (a wider corner, a leg cut back to
/// where the face touches a corner radius) is crowned to it: a face lying down on a part sinks
/// into it at the least chord (round 59: 0.1 to 0.29 deep, the toe line ragged).
const MIN_TOE: f64 = std::f64::consts::FRAC_PI_8;

/// The most a crowned face turns out from the chord between its toes, at each toe (radians, 80°).
const MAX_CROWN: f64 = 1.4;

/// The pieces a crowned face is laid in between its toes.
const FACE_PIECES: usize = 4;

/// How far the way from a toe to the point it was aimed at may lean off its face's normal (the
/// sine, about 6°) before the toe counts as stopped on the face's edge: the part ends there.
const EDGE_LEAN: f64 = 0.1;

/// The least share of a step along the root that a toe on its part's edge follows for the toe to
/// be moved to where the leg itself crosses the edge: less, the edge runs along the leg (the end
/// of the part along the root), and the toe stays put on the part's corner.
const MIN_GAIN: f64 = 0.2;

/// The shortest stretch of a run that is laid, in its legs: AWS D1.1:2000 2.4.2.3 takes a fillet
/// as at least four times its size long (shorter, its size counts as no more than a quarter of its
/// length). A shorter piece beside a longer bead of the same weld is a lump, not a weld, and is
/// left out with a notice; a weld with no stretch that long keeps its pieces.
const MIN_RUN_LEGS: f64 = 4.0;

/// The smallest share of its size a tapered or rounded end's last section keeps: a loft cannot
/// close to a point, so the bead ends on a sliver a twentieth of its size.
const END_FLOOR: f64 = 0.05;

/// The pieces each leg of a section is laid in, so a leg over a part that curves follows it
/// rather than cutting through it as one straight chord (a leg of 4.24 round a corner radius of 6
/// cuts in 0.37 straight, 0.04 in three).
const LEG_PIECES: usize = 3;

/// How near a leg's end lies on a face to be on it outright (mm): a flat face under a straight leg.
const ON_FACE: f64 = 1e-3;

/// The smallest share of its leg a toe put on its part may give, and of its legs a section is
/// narrowed to where a part ends under it ([`fitted`]): shorter, the leg has no part to lie on.
const MIN_SHARE: f64 = 0.1;

/// The share of its leg a toe counts as the whole leg from.
const FULL_SHARE: f64 = 0.9;

/// How far a toe put on its part may turn off the leg's way: the cosine of 60°.
const TOE_ALONG: f64 = 0.5;

/// The cosine of the largest angle between two faces at an edge (about 5°) a toe is moved
/// across: a corner radius running on from a flat, not a sharp edge.
const SMOOTH_SEAM: f64 = 0.996;

/// The most steps a toe is moved round a face that curves away before the nearest is taken: a
/// leg over a tube's corner radius takes 4 or 5.
const TOE_STEPS: usize = 8;

/// How far along the root (a share of the leg) a toe may be moved onto its part before it counts
/// as put on the part's corner: a toe moved round a face that curves away moves square to the
/// root instead.
const SLID: f64 = 0.05;

/// How deep the bead between two sections may dip into a part (mm), its chord from one's root or
/// toe to the next's: deeper, a section is put in halfway. Two sections 3.7 apart round a
/// tube's corner radius dipped 0.22, 9 apart along a bent member 0.39 (round 56).
const DIP: f64 = 0.01;

/// The nearest two sections are put in to each other for [`DIP`] (mm).
const MIN_STEP: f64 = 0.1;

/// The most sections the dip check puts in one loft.
const MAX_PUT_IN: usize = 64;

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: [f64; 3], k: f64) -> [f64; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn length(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

fn unit(a: [f64; 3]) -> Option<[f64; 3]> {
    let len = length(a);
    (len > 1e-9).then(|| scale(a, 1.0 / len))
}

/// `a` with its part along unit `n` taken out.
fn across(a: [f64; 3], n: [f64; 3]) -> [f64; 3] {
    sub(a, scale(n, dot(a, n)))
}

fn close(a: [f64; 3], b: [f64; 3]) -> bool {
    let d = sub(a, b);
    dot(d, d) <= TOUCH * TOUCH
}

/// The angle between `a` and `b` (radians); none where either has no length.
fn turn(a: [f64; 3], b: [f64; 3]) -> f64 {
    match (unit(a), unit(b)) {
        (Some(a), Some(b)) => dot(a, b).clamp(-1.0, 1.0).acos(),
        _ => 0.0,
    }
}

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// The normal of face `face` of `body` at `p`; none where `p` is off the face.
fn normal(body: &Body, face: usize, p: [f64; 3]) -> Option<[f64; 3]> {
    unit(arr(body.face_normal_at(face, p.into()).ok().flatten()?))
}

/// Why a section, an edge or the whole weld laid no bead: for the user's notice and the tests.
pub type Why = String;

/// One root: an edge of the resting part with its seat on the part below and its wall rising
/// off it, read along the edge.
#[derive(Debug, Clone)]
struct Line {
    rest: usize,
    below: usize,
    support_face: usize,
    wall: usize,
    /// The resting part's edge the root runs along: a section put in between two stations is
    /// laid on it ([`lay`]).
    edge: usize,
    /// Points of the edge in order, each with the edge's unit tangent there.
    at: Vec<([f64; 3], [f64; 3])>,
    /// The legs' ways from a face's normal `n` and the tangent `t`: on the part below
    /// `sign[0] · (n × t)`, up the wall `sign[1] · (n × t)`.
    sign: [f64; 2],
    /// The edge's middle and the way out from under the seat there, where the bead lies: away
    /// from the footprint's middle round its outside, towards it round a bore ([`bores`]).
    out: ([f64; 3], [f64; 3]),
}

impl Line {
    /// The same root run the other way.
    fn reversed(mut self) -> Line {
        self.at.reverse();
        for (_, t) in &mut self.at {
            *t = scale(*t, -1.0);
        }
        self.sign = [-self.sign[0], -self.sign[1]];
        self
    }

    fn ends(&self) -> Option<[[f64; 3]; 2]> {
        Some([self.at.first()?.0, self.at.last()?.0])
    }
}

/// The edge's points and tangents: a straight edge's two ends, a curved one's where it has
/// turned by [`TURN`] or run [`MAX_GAP`] since the last, its ends always.
fn stations(curve: &EdgeCurve) -> Option<Vec<([f64; 3], [f64; 3])>> {
    let [a, b] = curve.interval();
    // A straight edge can cross the seam between two supports as well.
    // Retain intermediate samples there so a missing seat breaks the run.
    let steps = if matches!(curve.kind(), EdgeCurveKind::Line) {
        let span = length(sub(arr(curve.point(b)?), arr(curve.point(a)?)));
        (span / MAX_GAP).ceil().clamp(1.0, CURVE_STEPS as f64) as usize
    } else {
        CURVE_STEPS
    };
    let read: Vec<([f64; 3], [f64; 3])> = (0..=steps)
        .map(|i| {
            let t = a + (b - a) * i as f64 / steps as f64;
            Some((arr(curve.point(t)?), arr(curve.tangent(t)?)))
        })
        .collect::<Option<_>>()?;
    let mut kept: Vec<([f64; 3], [f64; 3])> = Vec::new();
    for (i, &(p, t)) in read.iter().enumerate() {
        // the tangent along the way the points run
        let along = sub(read[(i + 1).min(steps)].0, read[i.saturating_sub(1)].0);
        let t = if dot(t, along) < 0.0 { scale(t, -1.0) } else { t };
        match kept.last() {
            // A shallow, long bend can have a small tangent change yet
            // miss the chord substantially. Bound the circular sagitta
            // estimate as well as turn and span, even on concave stock
            // where the inside-only refinement sees no penetration.
            Some(&(q, u)) if i < steps && turn(u, t) <= TURN && length(sub(p, q)) < MAX_GAP
                && 0.5 * length(sub(p, q)) * (0.25 * turn(u, t)).tan() <= DIP => {}
            _ => kept.push((p, t)),
        }
    }
    Some(kept)
}

/// The root along contact edge `e`: `Ok(None)` for an edge inside the contact (both its faces
/// lie on the part below, or one on it and the other on another of the parts `also` rested on:
/// the seam under a post that stands on two tubes), `Err` for one that is no root of a fillet.
fn resolve(parts: &[&Body], touches: &[crate::weld_touch::Touch<'_>], e: ContactEdge, also: &[usize]) -> Result<Option<Line>, Why> {
    let (Some(&rest), Some(&below), Some(under)) = (parts.get(e.part), parts.get(e.on), touches.get(e.on)) else {
        return Err(format!("no part {} or {}", e.part, e.on));
    };
    let name = format!("edge {} of part {}", e.edge, e.part);
    let Some([f, g]) = rest.topology().edge_face_pair(e.edge) else {
        return Err(format!("{name} is not between two faces"));
    };
    let curve = rest.edge_curve(e.edge).ok_or_else(|| format!("{name} has no curve"))?;
    let [a, b] = curve.interval();
    let middle = 0.5 * (a + b);
    let (Some(mid), Some(t)) = (curve.point(middle).map(arr), curve.tangent(middle).map(arr)) else {
        return Err(format!("{name} has no middle"));
    };
    // the tangent along the way the edge's points run, as its stations' are
    let step = 0.01 * (b - a);
    let t = match (curve.point(middle - step), curve.point(middle + step)) {
        (Some(p), Some(q)) if dot(t, sub(arr(q), arr(p))) < 0.0 => scale(t, -1.0),
        _ => t,
    };
    // each face a little in from the edge: on the part below, or risen off it
    let asked = |face: u32| -> Result<(bool, [f64; 3], [f64; 3]), Why> {
        let inward = rest.edge_inward(e.edge, face as usize).map_err(|err| format!("{name}: {err}"))?;
        let q = add(mid, scale(inward, STEP_IN));
        let q = rest.point_lies_on_face(face as usize, q.into(), STEP_IN).ok().flatten().map_or(q, arr);
        Ok((under.near(q.into(), TOUCH).is_some(), inward, q))
    };
    let ((on_f, in_f, at_f), (on_g, in_g, at_g)) = (asked(f)?, asked(g)?);
    // the seat's way in from the edge, and the wall
    let (wall, in_seat, in_wall, at_wall) = match (on_f, on_g) {
        (true, false) => (g, in_f, in_g, at_g),
        (false, true) => (f, in_g, in_f, at_f),
        (true, true) => return Ok(None),
        (false, false) => return Err(format!("{name} touches part {} along a line only", e.on)),
    };
    // A transfer between two seats has no rising wall. A third part
    // sitting across the middle of a real wall only obstructs a length
    // of the weld. Keep that rim intact until the crossing is trimmed.
    let covered = |body: &crate::weld_touch::Touch<'_>, p: [f64;3]| body.near(p.into(),TOUCH).is_some();
    if also.iter().any(|&o| o != e.on && o != e.part && touches.get(o).is_some_and(|body| {
        covered(body,at_wall) && covered_along(rest, &curve, wall as usize, in_wall, |p| covered(body,arr(p)))
    })) {
        return Ok(None);
    }
    // At a mitre the buried cut face and the exposed wall are both at zero
    // distance. The cut face also contains the point inside the seat. Prefer
    // the exposed face, independent of the kernel's ordering of tied hits.
    let inside = if on_f { at_f } else { at_g };
    let (support_face, nb, _) = below.faces_within(mid.into(), TOUCH).map_err(|e| e.to_string())?
        .into_iter().filter_map(|(face, distance)| {
            let n = normal(below, face, mid)?;
            if dot(n, t).abs() > SAME_FACE { return None; }
            let buried = below.point_lies_on_face(face, inside.into(), TOUCH).ok().flatten().is_some();
            Some((face, n, (buried, distance)))
        })
        .min_by(|a, b| a.2.0.cmp(&b.2.0).then_with(|| a.2.1.total_cmp(&b.2.1)))
        .ok_or_else(|| format!("{name}: no face under it"))?;
    let nw = normal(rest, wall as usize, mid).ok_or_else(|| format!("{name}: no normal on its wall"))?;
    let (Some(d1), Some(d2)) = (unit(cross(nb, t)), unit(cross(nw, t))) else {
        return Err(format!("{name}: its faces do not cross its line"));
    };
    // out from under the seat along the part below, and up the wall
    let sign = [if dot(d1, in_seat) < 0.0 { 1.0 } else { -1.0 }, if dot(d2, in_wall) > 0.0 { 1.0 } else { -1.0 }];
    // Both legs must leave the material of the opposite member. The unsigned
    // opening alone is identical on the inside and outside of a mitre.
    if sign[0] * dot(d1, nw) < 0.0 || sign[1] * dot(d2, nb) < 0.0 {
        return Err(format!("{name}: {OUTSIDE_CORNER}"));
    }
    let angle = (sign[0] * sign[1] * dot(d1, d2)).clamp(-1.0, 1.0).acos();
    if !(ANGLE_RANGE[0]..=ANGLE_RANGE[1]).contains(&angle) {
        return Err(format!("{name}: no corner, the faces open at {:.0} degrees", angle.to_degrees()));
    }
    let at = stations(&curve).filter(|at| at.len() >= 2).ok_or_else(|| format!("{name} does not evaluate"))?;
    Ok(Some(Line { rest: e.part, below: e.on, support_face, wall: wall as usize, edge: e.edge, at, sign, out: (mid, scale(in_seat, -1.0)) }))
}

/// Whether `body`'s face `face` is `covered` all along its edge `curve`, a little in from it.
/// `inward`: the way into the face at the edge's middle.
fn covered_along(body: &Body, curve: &EdgeCurve, face: usize, inward: [f64; 3], covered: impl Fn(Vec3) -> bool) -> bool {
    let [a, b] = curve.interval();
    let way = |s: f64| {
        let u = a + s * (b - a);
        let (p, v) = (curve.point(u)?, arr(curve.tangent(u)?));
        Some((p, cross(normal(body, face, arr(p))?, v)))
    };
    let Some((_, middle)) = way(0.5) else { return false };
    let side = dot(middle, inward).signum();
    [0.0625, 0.25, 0.75, 0.9375].into_iter().all(|s| {
        let Some((p, dir)) = way(s).and_then(|(p, d)| Some((p, unit(d)?))) else { return false };
        let q = p + Vec3::from(dir) * (side * STEP_IN);
        body.point_lies_on_face(face, q, STEP_IN).ok().flatten().is_some_and(&covered)
    })
}

/// Whether `edge` of `body` lies inside a contact, with no wall for a bead on either side of it:
/// both its faces are `covered` by other parts, or it is the seam of one face (as in the wall of
/// the hole a post goes through).
pub(crate) fn inside_contact(body: &Body, edge: usize, covered: impl Fn(Vec3) -> bool) -> bool {
    let (Some([f, g]), Some(curve)) = (body.topology().edge_face_pair(edge), body.edge_curve(edge)) else { return false };
    f == g
        || [f, g].into_iter().all(|face| {
            body.edge_inward(edge, face as usize).is_ok_and(|inward| covered_along(body, &curve, face as usize, inward, &covered))
        })
}

/// Whether the bead of `line` lies in a hollow of its own part: up the wall from the root the part
/// stands across from the wall, and on both sides half way there, as a tube's walls do. A hole
/// through a plate or a beam's flange opens to the outside.
fn in_own_hollow(body: &Body, line: &Line) -> bool {
    // up the wall by these (mm): past the end of a tube cut at a slant, whose far wall stops short
    const UP: [f64; 5] = [1.0, 5.0, 20.0, 60.0, 120.0];
    let p = line.out.0;
    let off = |q: [f64; 3]| length(sub(q, p));
    let Some(&(_, t)) = line.at.iter().min_by(|a, b| off(a.0).total_cmp(&off(b.0))) else { return false };
    let Some(up) = normal(body, line.wall, p).and_then(|n| unit(cross(n, t))).map(|d| scale(d, line.sign[1])) else { return false };
    let hit = |from: [f64; 3], way: [f64; 3]| {
        body.face_hits_by_ray(from, way).ok()?.into_iter().map(|h| h.distance).filter(|&d| d > TOUCH).min_by(f64::total_cmp)
    };
    UP.into_iter().any(|rise| {
        let Some(q) = body.point_lies_on_face(line.wall, add(p, scale(up, rise)).into(), STEP_IN).ok().flatten().map(arr) else { return false };
        let Some(n) = normal(body, line.wall, q) else { return false };
        let Some(across) = hit(q, n) else { return false };
        let middle = add(q, scale(n, 0.5 * across));
        [t, scale(t, -1.0)].into_iter().all(|way| hit(middle, way).is_some())
    })
}

/// Which of `lines` go round a bore (All around leaves them out): a root whose bead lies towards
/// the middle of its footprint (the box of every root between the same two parts), as round the
/// inside of a tube's end, rather than away from it. Asked root by root, so it holds where the
/// outside is broken into pieces, where an end only partly rests on the other part and its bore
/// and outside meet at the end's edge, and for sides of a member on a flat (both face out).
fn bores(lines: &[Line]) -> Vec<bool> {
    let middle = |pair: (usize, usize)| {
        let mut bx = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
        for &(q, _) in lines.iter().filter(|l| (l.rest, l.below) == pair).flat_map(|l| &l.at) {
            for k in 0..3 {
                bx[0][k] = bx[0][k].min(q[k]);
                bx[1][k] = bx[1][k].max(q[k]);
            }
        }
        [0, 1, 2].map(|k| 0.5 * (bx[0][k] + bx[1][k]))
    };
    lines
        .iter()
        .map(|l| {
            let (m, out) = l.out;
            dot(out, sub(m, middle((l.rest, l.below)))) < 0.0
        })
        .collect()
}

// A support can see just a sliver of the inside of a tube, with the
// rest of the rim on another member. The centre of that support's
// footprint then says nothing about which skin the sliver belongs to.
// Match the two opposed skins on the same part across support changes.
// A concave saddle alone is not evidence of a bore.
fn exterior_bores(parts: &[&Body], lines: &[Line]) -> Vec<bool> {
    // Round a slanted hole the beads of the far side lie towards the footprint's middle too.
    let mut hidden: Vec<bool> = bores(lines).into_iter().zip(lines)
        .map(|(towards, line)| towards && parts.get(line.rest).is_some_and(|body| in_own_hollow(body, line)))
        .collect();
    let walls: Vec<_> = lines.iter().map(|line| {
        let body = *parts.get(line.rest)?;
        let wall = BraceWall::at_face(body, line.wall)?;
        let p = line.out.0;
        let radial = wall.radial(p.into());
        if (radial.len() - wall.radius).abs() > ON_FACE { return None; }
        let facing = radial.dot(Vec3::from(normal(body, line.wall, p)?));
        Some((line.rest, wall, facing))
    }).collect();
    for (flag, skin) in hidden.iter_mut().zip(&walls) {
        let Some((owner, wall, facing)) = *skin else { continue };
        if facing > 0.0 && walls.iter().flatten().any(|&(other, inner, sign)| {
            owner == other && sign < 0.0 && wall.encloses(inner)
        }) {
            *flag = false;
        } else if facing < 0.0 && walls.iter().flatten().any(|&(other, outer, sign)| {
            owner == other && sign > 0.0 && outer.encloses(wall)
        }) {
            *flag = true;
        }
    }
    hidden
}

/// The roots chained end to end (each turned as it needs), whichever parts they lie between, and
/// whether each run closes on itself.
fn runs(mut lines: Vec<Line>) -> Vec<(Vec<Line>, bool)> {
    let mut out = Vec::new();
    while !lines.is_empty() {
        // Prefer a through edge over a dangling branch, even when the branch
        // was selected last. A closed single edge already has both ends.
        let start = lines.iter().enumerate().rposition(|(i, line)| {
            line.ends().is_some_and(|[a, b]| close(a, b) || [a, b].into_iter().all(|p| {
                lines.iter().enumerate().any(|(j, other)| i != j
                    && other.ends().is_some_and(|ends| ends.into_iter().any(|q| close(p, q))))
            }))
        }).unwrap_or(lines.len() - 1);
        let first = lines.swap_remove(start);
        let mut run = vec![first];
        while let (Some([head, _]), Some([_, tail])) = (run.first().and_then(Line::ends), run.last().and_then(Line::ends)) {
            // A branch touching a completed rim must not reopen it.
            if close(head, tail) { break; }
            // Follow the same wall owner through support changes first. At a fork
            // continue along the smoothest tangent, independent of edge order.
            let continuation = |l: &Line| {
                let [a, b] = l.ends()?;
                let incoming = run.last()?.at.last()?.1;
                let outgoing = run.first()?.at.first()?.1;
                let (owner, turn) = if close(a, tail) {
                    (run.last()?.rest, dot(incoming, l.at.first()?.1))
                } else if close(b, tail) {
                    (run.last()?.rest, -dot(incoming, l.at.last()?.1))
                } else if close(b, head) {
                    (run.first()?.rest, dot(outgoing, l.at.last()?.1))
                } else if close(a, head) {
                    (run.first()?.rest, -dot(outgoing, l.at.first()?.1))
                } else { return None };
                Some((owner == l.rest, turn))
            };
            let Some((i, _)) = lines.iter().enumerate().filter_map(|(i, l)| Some((i, continuation(l)?)))
                .max_by(|(_, a), (_, b)| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1))) else {
                break;
            };
            let next = lines.swap_remove(i);
            let Some([a, b]) = next.ends() else { break };
            if close(a, tail) {
                run.push(next);
            } else if close(b, tail) {
                run.push(next.reversed());
            } else if close(b, head) {
                run.insert(0, next);
            } else {
                run.insert(0, next.reversed());
            }
        }
        let points: usize = run.iter().map(|l| l.at.len()).sum();
        let closed = points > 3 && matches!((run.first().and_then(Line::ends), run.last().and_then(Line::ends)), (Some([head, _]), Some([_, tail])) if close(head, tail));
        out.push((run, closed));
    }
    out
}

/// One station of a run: where it is, the root's way there, its parts and faces, and its legs.
#[derive(Debug, Clone)]
struct Node {
    p: [f64; 3],
    t: [f64; 3],
    /// The run's line the station is on (a joint: the first of its two).
    line: usize,
    rest: usize,
    below: usize,
    /// The wall before and after the station: two faces at a joint of two edges.
    walls: [usize; 2],
    /// The face of the part below under the station.
    under: Option<usize>,
    /// The two legs' ways (on the part below, up the wall), each as long as its leg is stretched
    /// there: 1 along an edge, longer in a mitre.
    legs: Result<[[f64; 3]; 2], Why>,
    /// A joint of two edges: lofts break here, both taking this section.
    joint: bool,
    /// The run ends after this station (a corner too sharp for a mitre).
    stop: bool,
}

/// The part under the root at `p` (the root's way `t`), its face there and that face's normal:
/// `line`'s own part below or, where the root has run on off it, another of the parts `also`
/// rested on (one rim edge of a post crossing the seam between two tubes). Asked `inset` along
/// the root from `p`, then a little each way: on a part's own edge its end face is as near as
/// the face the bead lies on, and a face square to the root carries no leg.
fn seat(parts: &[&Body], line: &Line, also: &[usize], p: [f64; 3], t: [f64; 3], inset: f64) -> Option<(usize, usize, [f64; 3])> {
    if let Some(n) = normal(parts.get(line.below)?, line.support_face, p)
        && dot(n, t).abs() <= SAME_FACE
        && parts[line.below].point_lies_on_face(line.support_face, p.into(), ON_FACE).ok().flatten().is_some()
    {
        return Some((line.below, line.support_face, n));
    }
    std::iter::once(line.below).chain(also.iter().copied().filter(|&o| o != line.below && o != line.rest)).find_map(|o| {
        let body = *parts.get(o)?;
        [inset, END_INSET, -END_INSET].into_iter().find_map(|s| {
            let under = body.face_within(add(p, scale(t, s)).into(), TOUCH).ok().flatten()?;
            let n = normal(body, under, p).filter(|&n| unit(cross(n, t)).is_some())?;
            Some((o, under, n))
        })
    })
}

/// The station of `line` at `p` with the root's way `t`. The part below and its face are asked
/// afresh at each station ([`seat`]): a run wraps from a flat on round a corner radius and onto
/// the next flat or the next part, and a face kept from the station before still gives a normal
/// past its own edge (its surface's, a radius's all along the flat after it). `inset`:
/// [`END_INSET`] in from an edge's end, 0 elsewhere.
fn node(parts: &[&Body], line: &Line, also: &[usize], p: [f64; 3], t: [f64; 3], inset: f64, wrap: Option<&std::cell::Cell<f64>>) -> Node {
    node_on_seat(parts, line, p, t, seat(parts, line, also, p, t, inset), wrap)
}

fn node_on_seat(parts: &[&Body], line: &Line, p: [f64; 3], t: [f64; 3], found: Option<(usize, usize, [f64; 3])>, wrap: Option<&std::cell::Cell<f64>>) -> Node {
    let legs = || -> Result<[[f64; 3]; 2], Why> {
        let Some(&rest) = parts.get(line.rest) else {
            return Err(format!("no part {}", line.rest));
        };
        let (_, _, nb) = found.ok_or("no face under the line")?;
        let nw = normal(rest, line.wall, p).ok_or("no normal on the wall")?;
        let d1 = scale(unit(cross(nb, t)).ok_or("the face below does not cross the line")?, line.sign[0]);
        let d2 = scale(unit(cross(nw, t)).ok_or("the wall does not cross the line")?, line.sign[1]);
        let angle = dot(d1, d2).clamp(-1.0, 1.0).acos();
        if !(ANGLE_RANGE[0]..=ANGLE_RANGE[1]).contains(&angle) {
            return Err(format!("no corner: the faces open at {:.2} degrees", angle.to_degrees()));
        }
        if angle > MAX_FILLET_OPENING {
            let Some(peak) = wrap else {
                return Err(format!("opening {:.2} degrees exceeds the 135 degree fillet limit", angle.to_degrees()));
            };
            peak.set(peak.get().max(angle.to_degrees()));
        }
        Ok([d1, d2])
    };
    let legs = legs();
    Node { p, t, line: 0, rest: line.rest, below: found.map_or(line.below, |f| f.0), walls: [line.wall; 2], under: found.map(|f| f.1), legs, joint: false, stop: false }
}

/// The one station where edge `a` ends and edge `b` starts: each leg to the point where its toe
/// lines on both sides cross (the mitre; along a smooth joint, the leg itself). `None` where a
/// side lays no section or the corner is too sharp: the runs end there.
fn joined(a: &Node, b: &Node) -> Option<Node> {
    joined_section(a, b, false)
}

fn joined_section(a: &Node, b: &Node, wrap: bool) -> Option<Node> {
    let (Ok(la), Ok(lb)) = (&a.legs, &b.legs) else { return None };
    // the section lies square to the middle of the two ways
    let t = unit(add(a.t, b.t))?;
    let (ca, cb) = (dot(a.t, t), dot(b.t, t));
    if ca < MITRE_FLOOR || cb < MITRE_FLOOR {
        return None;
    }
    // a side's toe line (`leg + s · along`) where it meets the other side's face (two walls at a
    // post's corner: on the corner's edge), or the section's plane where the two faces are one
    let cut = |leg: [f64; 3], along: [f64; 3], other_leg: [f64; 3], other_along: [f64; 3]| match unit(cross(other_leg, other_along)) {
        Some(n) if dot(along, n).abs() > SAME_FACE => sub(leg, scale(along, dot(leg, n) / dot(along, n))),
        _ => sub(leg, scale(along, dot(leg, t) / dot(along, t))),
    };
    let mut legs = [[0.0; 3]; 2];
    for k in 0..2 {
        // on flat faces the two sides' lines meet in one point; where a face curves they pass
        // close by each other, and the toe is between them
        legs[k] = scale(add(cut(la[k], a.t, lb[k], b.t), cut(lb[k], b.t, la[k], a.t)), 0.5);
        if length(legs[k]) * MITRE_FLOOR > 1.0 {
            if !wrap { return None; }
            // Nearly parallel tangent planes on different members can
            // intersect far outside the joint. Intersect each toe path
            // with the bisector instead and let fitted() verify support.
            let left = sub(la[k], scale(a.t, dot(la[k], t) / ca));
            let right = sub(lb[k], scale(b.t, dot(lb[k], t) / cb));
            if dot(left, right) <= 0.0 { return None; }
            legs[k] = scale(add(left, right), 0.5);
            if length(legs[k]) * MITRE_FLOOR > 1.0 { return None; }
        }
    }
    // the part below and its face from the same side: the root may run on onto another part here
    let (below, under) = if b.under.is_some() { (b.below, b.under) } else { (a.below, a.under) };
    // lofts break at a corner only: edges that run on smoothly (a rim in many short pieces) are one
    // loft, not a crumb each
    Some(Node { t, below, under, walls: [a.walls[0], b.walls[1]], legs: Ok(legs), joint: ca.min(cb) < SMOOTH_SEAM, stop: false, ..a.clone() })
}

/// A leg's end put on its part ([`toe`]).
#[derive(Debug, Clone)]
struct Toe {
    at: [f64; 3],
    /// The share of the leg it reaches: under 1 where the part ends first (a thin sheet's edge).
    share: f64,
    /// The unrounded share at an actual trim boundary. A toe can hit the edge even when
    /// the fit's ordinary allowance would count it as a full leg.
    trim_share: f64,
    /// Moved along the root onto the part's corner: the leg ran past the end of its part.
    slid: bool,
    /// The faces the leg lies on, from the root out.
    faces: Vec<usize>,
    /// The leg lies on its face as a straight line (a flat face, or along a round one's axis).
    straight: bool,
}

/// The point of `body` a leg from `p` along unit `dir` ends on, `leg` from `p`, and the share of
/// the leg it reaches: on one of the faces `hints` outright where the leg's end lies on it (a
/// flat face), else on the face nearest, moved along it until it is the leg's length from `p`
/// (round a face that curves away, Q2). Under 1 where the part ends first (a thin sheet's edge);
/// `None` where it has no part to lie on. Also whether the toe was moved along the root's way
/// `t`: the leg ran past the end of its part (up a post's side under a sloping root) and was put
/// on the part's corner instead.
fn toe(body: &Body, hints: &[usize], p: [f64; 3], dir: [f64; 3], leg: f64, t: [f64; 3]) -> Option<Toe> {
    let mut aim = add(p, scale(dir, leg));
    if hints.iter().any(|&f| body.point_lies_on_face(f, aim.into(), ON_FACE).ok().flatten().is_some()) {
        return Some(Toe { at: aim, share: 1.0, trim_share: 1.0, slid: false, faces: hints.to_vec(), straight: true });
    }
    // how far a point lies along the root from the leg
    let beside = unit(across(t, dir)).unwrap_or(t);
    let lean = |v: [f64; 3]| dot(sub(v, p), beside);
    // the nearest point of faces as trimmed
    let nearest = |on: &[usize], q: [f64; 3]| body.closest_to_point(on, &[], q).ok().flatten().map(|c| c.to);
    let mut best: Option<([f64; 3], f64)> = None;
    // the faces the toe has followed: from the leg's own face on across smooth seams only (round
    // a corner radius, Q2); a sharp edge is where the part ends (a sheet's edge), the toe there
    let mut followed: Vec<usize> = hints.to_vec();
    let mut ended = false;
    for _ in 0..TOE_STEPS {
        let Some(f) = body.face_within(aim.into(), leg).ok().flatten() else { break };
        let ends = !followed.is_empty() && !followed.contains(&f) && !followed.iter().any(|&g| smooth(body, g, f));
        if !ends && !followed.contains(&f) {
            followed.push(f);
        }
        let on: &[usize] = if ends { &followed } else { std::slice::from_ref(&f) };
        let Some(mut v) = nearest(on, aim) else { break };
        // the part ends under the leg: at a sharp edge, or where the nearest point is on the
        // face's edge (the way to the aim leans off the face's normal there; the face itself is
        // still the nearest where another face is as near)
        let off = sub(aim, v);
        ended = ends || normal(body, f, v).is_some_and(|n| length(across(off, n)) > ON_FACE.max(EDGE_LEAN * length(off)));
        if ended {
            // the toe goes where the leg itself crosses the edge. The edge's point nearest the
            // aim lies along the edge from there, along the root where the edge runs askew to
            // the leg (a post's rim near a tube's end): the aim is moved back along the root by
            // what the toe leans, then by what that step shows the toe follows
            let o0 = lean(v);
            if o0.abs() > ON_FACE
                && let Some(v1) = nearest(on, sub(aim, scale(beside, o0)))
            {
                let gain = (o0 - lean(v1)) / o0;
                let v2 = if lean(v1).abs() > ON_FACE && gain > MIN_GAIN { nearest(on, sub(aim, scale(beside, o0 / gain))) } else { None };
                v = [Some(v1), v2].into_iter().flatten().fold(v, |a, b| if lean(b).abs() < lean(a).abs() { b } else { a });
            }
        }
        let reach = sub(v, p);
        let len = length(reach);
        if len < MIN_SHARE * leg || dot(reach, dir) < TOE_ALONG * len {
            break;
        }
        let settled = best.is_some_and(|(w, _)| close(w, v));
        best = Some((v, (len / leg).min(1.0)));
        if ended || settled || (len - leg).abs() <= 0.02 * leg {
            break;
        }
        aim = add(p, scale(reach, leg / len));
    }
    // pushed onto the corner only where it stopped at an edge and could not be moved back to the
    // leg: a toe wrapped round a corner radius under a curved root moves along the root too, and
    // is laid
    best.map(|(v, share)| Toe {
        at: v,
        share: if share >= FULL_SHARE { 1.0 } else { share },
        trim_share: if ended && length(sub(v, p)) + ON_FACE < leg { share } else { 1.0 },
        slid: ended && lean(v).abs() > SLID * leg,
        faces: followed,
        straight: false,
    })
}

/// The points a leg from root `p` to its toe lies through, the toe last: [`LEG_PIECES`] of it,
/// each put on the faces the leg lies on (a straight leg's on its chord).
fn leg_points(body: &Body, toe: &Toe, p: [f64; 3]) -> Vec<[f64; 3]> {
    let chord: Vec<[f64; 3]> = (1..=LEG_PIECES).map(|i| add(p, scale(sub(toe.at, p), i as f64 / LEG_PIECES as f64))).collect();
    if toe.straight {
        return chord;
    }
    let on: Vec<[f64; 3]> = chord
        .iter()
        .enumerate()
        .map(|(i, &c)| if i + 1 == LEG_PIECES { toe.at } else { body.closest_to_point(&toe.faces, &[], c).ok().flatten().map_or(c, |m| m.to) })
        .collect();
    // points that fold back on each other (a face's query gone astray): the chord, as before
    let mut last = p;
    let onward = on.iter().all(|&q| {
        let ok = length(sub(q, last)) > 1e-6 && dot(sub(q, last), sub(toe.at, p)) > 0.0;
        last = q;
        ok
    });
    if onward { on } else { chord }
}

/// `(b - from) × (c - from)`.
fn cross2(from: Vec2, b: Vec2, c: Vec2) -> f64 {
    (b.x - from.x) * (c.y - from.y) - (b.y - from.y) * (c.x - from.x)
}

/// How far along `path` (the root first) a face from `from` may end and still pass outside all
/// of it: the point seen farthest round from the root. Past it the part curves away under the
/// face, and a face to a point there would cut through the part between.
fn face_reach(path: &[Vec2], from: Vec2) -> usize {
    let mut k = path.len().saturating_sub(1).min(1);
    for (i, &q) in path.iter().enumerate().skip(k + 1) {
        if cross2(from, path[k], q) * cross2(from, path[k], path[0]) <= 0.0 {
            k = i;
        }
    }
    k
}

/// `path` (the root first) cut at `k`, then at `share` of its length along itself, and laid again
/// in `n` even pieces from the root, the root left out.
fn resampled(path: &[Vec2], k: usize, n: usize, share: f64) -> Vec<Vec2> {
    let line = &path[..=k.min(path.len() - 1)];
    let lens: Vec<f64> = line.windows(2).map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y)).collect();
    let total: f64 = share * lens.iter().sum::<f64>();
    (1..=n)
        .map(|i| {
            let mut want = total * i as f64 / n as f64;
            for (w, &len) in line.windows(2).zip(&lens) {
                if want <= len && len > 0.0 {
                    let s = want / len;
                    return Vec2::new(w[0].x + (w[1].x - w[0].x) * s, w[0].y + (w[1].y - w[0].y) * s);
                }
                want -= len;
            }
            line[line.len() - 1]
        })
        .collect()
}

/// The two legs (each from the root out, the root left out) cut back where a part curves away so
/// far that the face from toe to toe would run through it: the toe goes where the face just
/// touches the part instead (a leg wrapped round a corner radius).
fn trimmed(legs: [Vec<Vec2>; 2]) -> [Vec<Vec2>; 2] {
    let root = Vec2::new(0.0, 0.0);
    let [b, w] = legs.map(|l| std::iter::once(root).chain(l).collect::<Vec<Vec2>>());
    // each toe cut back as the other's face sees it, twice: the second cut moves the face again
    let mut kb = face_reach(&b, w[w.len() - 1]);
    let mut kw = face_reach(&w, b[kb]);
    kb = face_reach(&b, w[kw]);
    kw = face_reach(&w, b[kb]);
    [(b, kb), (w, kw)].map(|(path, k)| if k + 1 < path.len() { resampled(&path, k, path.len() - 1, 1.0) } else { path[1..].to_vec() })
}

/// Whether faces `f` and `g` of `body` meet along an edge where they carry on smoothly (a flat
/// running into a corner radius), not at a sharp edge.
fn smooth(body: &Body, f: usize, g: usize) -> bool {
    let topology = body.topology();
    topology.face_edge_loops(f).into_iter().flatten().flatten().any(|(e, _)| {
        let shared = topology.edge_face_pair(e as usize).is_some_and(|pair| pair.contains(&(g as u32)));
        shared
            && body.edge_curve(e as usize).is_some_and(|curve| {
                let [s, t] = curve.interval();
                let Some(mid) = curve.point(0.5 * (s + t)).map(arr) else { return false };
                matches!((normal(body, f, mid), normal(body, g, mid)), (Some(n), Some(m)) if dot(n, m) >= SMOOTH_SEAM)
            })
    })
}

/// A section: its root, its two toes (on the part below, on the wall), its plane, and its legs
/// in the plane from the root out (the root left out, the toe last).
#[derive(Debug, Clone)]
struct Tri {
    p: [f64; 3],
    toes: [[f64; 3]; 2],
    plane: Plane,
    legs: [Vec<Vec2>; 2],
    /// The station it was laid at (one put in between two: the later of the two).
    node: usize,
    /// The leg on the part below, then the one up the wall, run counter-clockwise round the
    /// section in its plane; the other way round otherwise. From the station's own legs, not
    /// from the section as laid: where both parts curve away its toes can lie past 180° apart,
    /// and a section taken the other way round than its neighbours twists the loft.
    turn: bool,
    /// How far a flat face turns out from the chord between the toes, at each toe (radians), to
    /// leave both parts at [`MIN_TOE`] or more ([`face_turn`]): 0 for a face that does as it is.
    crown: f64,
}

/// How far the face between the toes of legs `out` and `back` (each from the root out, the root
/// left out; `out`, the face, then `back` run counter-clockwise round the section) must turn out
/// from the chord at each toe to leave both parts at [`MIN_TOE`] or more: 0 where the flat face
/// does, never more than [`MAX_CROWN`].
fn face_turn(out: &[Vec2], back: &[Vec2]) -> f64 {
    let root = Vec2::new(0.0, 0.0);
    let (Some(&a), Some(&b)) = (out.last(), back.last()) else { return 0.0 };
    // the leg's point before its toe: the way the part runs there
    let before = |leg: &[Vec2]| leg.iter().rev().nth(1).copied().unwrap_or(root);
    let dot2 = |from: Vec2, p: Vec2, q: Vec2| (p.x - from.x) * (q.x - from.x) + (p.y - from.y) * (q.y - from.y);
    // the flat face's angle with each part at its toe: under 0 where the part rises past the chord
    let at_a = cross2(a, b, before(out)).atan2(dot2(a, b, before(out)));
    let at_b = cross2(b, before(back), a).atan2(dot2(b, before(back), a));
    (MIN_TOE - at_a.min(at_b)).clamp(0.0, MAX_CROWN)
}

/// The point a share `s` of the way along the face from toe `a` to toe `b` (counter-clockwise
/// round the section): on the chord for a face that turns out by no `turn`, else on the circle's
/// arc that leaves the chord by `turn` at each toe, to the right of the way from `a` to `b`.
fn face_at([a, b]: [Vec2; 2], turn: f64, s: f64) -> Vec2 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let chord = dx.hypot(dy);
    if chord < 1e-9 {
        return a;
    }
    // along the chord from `a`, and out from it
    let (along, rise) = if turn > 1e-6 {
        let r = 0.5 * chord / turn.sin();
        let angle = turn * (2.0 * s - 1.0);
        (0.5 * chord + r * angle.sin(), r * (angle.cos() - turn.cos()))
    } else {
        (chord * s, 0.0)
    };
    Vec2::new(a.x + (dx * along + dy * rise) / chord, a.y + (dy * along - dx * rise) / chord)
}

/// The section at `at` with legs `z`, the share of the legs it was made with, and whether a toe
/// was moved along the root onto its part's corner ([`toe`]). Its plane: x to the toe on the
/// part below, y towards the wall's toe, its normal along the root's way. A leg that runs off the
/// part below lies on whichever of the parts `also` rested on carries on beside it (a post on
/// the corner of two tubes, beside their seam).
fn section(parts: &[&Body], at: &Node, z: [f64; 2], also: &[usize]) -> Result<(Tri, f64, bool, bool), Why> {
    let (Some(&rest), Some(&below)) = (parts.get(at.rest), parts.get(at.below)) else {
        return Err(format!("no part {} or {}", at.rest, at.below));
    };
    let legs = at.legs.clone()?;
    let turn = dot(cross(legs[0], legs[1]), at.t) > 0.0;
    let way = |k: usize| unit(legs[k]).map(|d| (d, z[k] * length(legs[k]))).ok_or("a leg has no way");
    let ((d1, z1), (d2, z2)) = (way(0)?, way(1)?);
    let under: Vec<usize> = at.under.into_iter().collect();
    let whole = |toe: &Toe| !toe.slid && toe.share >= 1.0;
    let mut on_below = (below, toe(below, &under, at.p, d1, z1, at.t));
    if !on_below.1.as_ref().is_some_and(whole) {
        let mut beside = also.iter().filter(|&&o| o != at.below && o != at.rest).filter_map(|&o| parts.get(o).copied());
        if let Some(found) = beside.find_map(|body| toe(body, &[], at.p, d1, z1, at.t).filter(whole).map(|toe| (body, Some(toe)))) {
            on_below = found;
        }
    }
    let (below, on_below) = (on_below.0, on_below.1.ok_or("the leg on the face below runs off its part")?);
    let on_wall = toe(rest, &at.walls, at.p, d2, z2, at.t).ok_or("the leg up the wall runs off its part")?;
    let x = unit(sub(on_below.at, at.p)).ok_or("the toe on the face below is at the root")?;
    let mut y = unit(across(sub(on_wall.at, at.p), x)).ok_or("the two toes lie in line with the root")?;
    if dot(cross(x, y), at.t) < 0.0 {
        y = scale(y, -1.0);
    }
    let flat = |v: [f64; 3]| Vec2::new(dot(sub(v, at.p), x), dot(sub(v, at.p), y));
    let lift = |v: Vec2| add(at.p, add(scale(x, v.x), scale(y, v.y)));
    // each leg along its part, and cut back where the part curves away under the face
    let mut legs = trimmed([leg_points(below, &on_below, at.p), leg_points(rest, &on_wall, at.p)].map(|l| l.into_iter().map(&flat).collect()));
    // Projecting a curved leg into the section plane, or interpolating a
    // shorter leg after trimming, can put it back under the stock. Alternate
    // the two projections, staying on the smooth faces the toe actually used.
    for (points, (body, foot)) in legs.iter_mut().zip([(below, &on_below), (rest, &on_wall)]) {
        if foot.straight || foot.faces.is_empty() { continue; }
        for q in points {
            if length(sub(lift(*q), foot.at)) <= ON_FACE { continue; }
            for _ in 0..TOE_STEPS {
                let Some(hit) = body.closest_to_point(&foot.faces, &[], lift(*q)).ok().flatten() else { break };
                if hit.distance < ON_FACE { break; }
                *q = flat(hit.to);
            }
        }
    }
    let (Some(&tb), Some(&tw)) = (legs[0].last(), legs[1].last()) else {
        return Err("a leg has no points".into());
    };
    let toes = [lift(tb), lift(tw)];
    let rail_limited = on_below.trim_share < 1.0 && whole(&on_wall) && !on_below.slid;
    let (mut crown, across_face) = if turn { (face_turn(&legs[0], &legs[1]), [tb, tw]) } else { (face_turn(&legs[1], &legs[0]), [tw, tb]) };
    // A flat chord between two straight legs stays clear even when
    // the rail is much shorter than the wall leg. Avoid a local bulge.
    if rail_limited && legs.iter().zip([tb, tw]).all(|(path, toe)| {
        path.iter().all(|&q| (q.x * toe.y - q.y * toe.x).abs() <= ON_FACE * toe.x.hypot(toe.y))
    }) {
        crown = 0.0;
    }
    // the angle between the legs cannot tell a corner from an outside edge: a section whose
    // middle (two thirds of the way from the root to its face's middle) is in a part's material
    // is no fillet
    let apex = face_at(across_face, crown, 0.5);
    let middle = Vec3::from(lift(Vec2::new(apex.x * 2.0 / 3.0, apex.y * 2.0 / 3.0)));
    if [rest, below].iter().any(|b| matches!(b.classify_point(middle), Ok(PointClass::Inside))) {
        return Err(OUTSIDE_CORNER.into());
    }
    let plane = Plane { origin: Vec3::from(at.p), x: Vec3::from(x), y: Vec3::from(y) };
    let share = on_below.share.min(on_wall.share).min(on_below.trim_share);
    Ok((Tri { p: at.p, toes, plane, legs, node: 0, turn, crown }, share, on_below.slid || on_wall.slid, rail_limited))
}

/// At a trimmed rail edge the foot stops at the edge while the wall leg
/// keeps its requested height. Report the shorter leg's actual fraction.
/// Retain the proportional fit when the wall itself cannot carry its toe.
fn fitted(parts: &[&Body], at: &Node, z: [f64; 2], also: &[usize]) -> Result<(Tri, f64, bool), Why> {
    let mut share = 1.0;
    for _ in 0..3 {
        let (tri, k, slid, rail_limited) = section(parts, at, [z[0] * share, z[1] * share], also)?;
        if rail_limited && share * k >= MIN_SHARE {
            return Ok((tri, share * k, false));
        }
        if slid || k >= 1.0 {
            return Ok((tri, share, slid));
        }
        share *= k;
        if share < MIN_SHARE {
            break;
        }
    }
    Err("the leg runs off its part".into())
}

/// The section's plane and region: the root, each leg along its part, the face between the toes.
/// `crowned`: a flat face is laid through [`FACE_PIECES`] pieces, turned out as the section
/// needs ([`Tri::crown`]; on the chord where it needs none). One run's sections are all laid the
/// same way, so each corner pairs with the same corner of the next ([`loft_pinned`]).
fn region(tri: &Tri, face: FilletFace, crowned: bool) -> Result<(Plane, Region2), Why> {
    let root = Vec2::new(0.0, 0.0);
    let [b, w] = &tri.legs;
    let (Some(&tb), Some(&tw)) = (b.last(), w.last()) else {
        return Err("a leg has no points".into());
    };
    let region = if matches!(face, FilletFace::Flat) {
        // counter-clockwise: the root, one leg out, the face, the other leg back
        let (out, back, toes) = if tri.turn { (b, w, [tb, tw]) } else { (w, b, [tw, tb]) };
        let between = (1..FACE_PIECES).filter(|_| crowned).map(|i| face_at(toes, tri.crown, i as f64 / FACE_PIECES as f64));
        let corners: Vec<Vec2> = std::iter::once(root).chain(out.iter().copied()).chain(between).chain(back.iter().rev().copied()).collect();
        let twice_area: f64 = (0..corners.len()).map(|i| cross2(root, corners[i], corners[(i + 1) % corners.len()])).sum();
        if twice_area < 1e-6 {
            return Err("the bead's section has no area".into());
        }
        Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() }
    } else {
        // each leg from its toe down to the root
        let chain = |leg: &[Vec2]| -> Vec<Seg2> {
            let points: Vec<Vec2> = leg.iter().rev().copied().chain(std::iter::once(root)).collect();
            points.windows(2).map(|s| Seg2::Line { a: s[0], b: s[1] }).collect()
        };
        faced_section(root, [tb, tw], [chain(b), chain(w)], face).ok_or("the bead's face does not fit its legs")?
    };
    Ok((tri.plane, region))
}

// Keep the fitted root and both toe paths. At a tight shoulder reduce only
// the arc rise, using the same trimmed wall chains as the final section.
fn fitted_wrap_profile(tri: &Tri, face: FilletFace, crowned: bool, limited: &std::cell::Cell<bool>) -> Result<(Plane, Region2), Why> {
    let original = match region(tri, face, crowned) {
        Ok(section) => return Ok(section),
        Err(why) => why,
    };
    let requested = match face {
        FilletFace::Concave { depth } => depth,
        FilletFace::Convex { height } => height,
        FilletFace::Flat => return Err(original),
    };
    if !requested.is_finite() || requested <= 0.0 { return Err(original); }
    let fit = |h| {
        let shape = match face {
            FilletFace::Concave { .. } => FilletFace::Concave { depth: h },
            _ => FilletFace::Convex { height: h },
        };
        region(tri, shape, crowned)
    };
    let (mut lo, mut hi) = (0.0, requested);
    for _ in 0..16 {
        let mid = 0.5 * (lo + hi);
        if fit(mid).is_ok() { lo = mid; } else { hi = mid; }
    }
    if lo <= ON_FACE { return Err(original); }
    // Leave clearance to the wall at tangency. Never substitute a flat
    // section: the next station needs the same arc and column ordering.
    let section = fit(lo * 0.98)?;
    limited.set(true);
    Ok(section)
}

/// What [`contact_fillets`] made: the beads, the smallest share of the legs used (under 1 where
/// a leg was shortened to stay on its part), and why each stretch left out was.
#[derive(Debug, Default)]
pub struct ContactBeads {
    pub beads: Vec<Body>,
    pub share: f64,
    /// Largest sampled opening on a displayed continuation beyond 135 degrees.
    pub wide_opening_deg: Option<f64>,
    pub post_profile_limited: bool,
    /// Stretches with no corner to lay a fillet in (the parts flush, a leg off its part, an edge
    /// touching the other part along a line only), one reason each: the bead stops there and
    /// carries on past (Q7).
    pub left_out: Vec<Why>,
    /// Each bead's sections, as `beads` holds them: the root and the two toes (on the part below,
    /// up the wall), for checks of where the bead lies.
    pub laid: Vec<Vec<[[f64; 3]; 3]>>,
    /// Refusals recorded by earlier probe rounds.
    pub fell_back: Vec<Why>,
    /// What each step of [`weld_solids`] took, for the probe.
    pub log: Vec<String>,
}

/// Whether `body` stays within `reach` of the box of `tris`' points: a loft through sections
/// that swung wide of them does not.
fn stays(body: &Body, tris: &[Tri], reach: f64) -> bool {
    let Ok(bounds) = body.exact_bounds() else { return false };
    let (lo, hi) = (arr(bounds.min), arr(bounds.max));
    (0..3).all(|k| {
        let (min, max) = tris.iter().flat_map(|t| [t.p, t.toes[0], t.toes[1]]).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p[k]), b.max(p[k])));
        lo[k] >= min - reach && hi[k] <= max + reach
    })
}

/// The loft through `sections`, each corner joined to the same corner of the next. Left to
/// itself the loft pairs corners by where they lie round the section, and where a leg's points
/// shift along it from one section to the next (a toe cut back) it pairs them across the corners
/// and twists the bead. Sections that are not all polygons of one count (a convex or concave
/// face) are lofted as they are.
fn loft_pinned(sections: &[(Plane, Region2)]) -> solidcraft_kernel::Result<Body> {
    let corners = sections.first().map_or(0, |(_, r)| r.outer.segs.len());
    let polygons = sections.iter().all(|(_, r)| r.outer.segs.len() == corners && r.outer.segs.iter().all(|s| matches!(s, Seg2::Line { .. })));
    if !polygons {
        return loft_regions(sections);
    }
    let shape = LoftShape { connectors: (0..corners).map(|piece| vec![LoftPoint { piece, fraction: 0.0 }; sections.len()]).collect(), ..LoftShape::default() };
    loft_regions_shaped(sections, &vec![false; corners * sections.len()], &shape)
}

/// Each of `tris` as its root and two toes.
fn corners(tris: &[Tri]) -> Vec<[[f64; 3]; 3]> {
    tris.iter().map(|t| [t.p, t.toes[0], t.toes[1]]).collect()
}

/// The lofts through `sections` (their `tris` beside them), into `made`: at most
/// [`MAX_SECTIONS`] a loft, each starting on the last one's end section. A loft that fails or
/// swings wide of its sections is laid again as straight pieces from each section to the next.
fn loft(sections: &[(Plane, Region2)], tris: &[Tri], reach: f64, made: &mut ContactBeads) {
    let n = sections.len();
    if n < 2 {
        return;
    }
    let pieces = (n - 1).div_ceil(MAX_SECTIONS - 1);
    let ends: Vec<usize> = (0..=pieces).map(|k| k * (n - 1) / pieces).collect();
    for w in ends.windows(2) {
        let (from, to) = (w[0], w[1]);
        if to > from + 1
            && let Ok(body) = loft_pinned(&sections[from..=to])
            && stays(&body, &tris[from..=to], reach)
        {
            made.beads.push(body);
            made.laid.push(corners(&tris[from..=to]));
            continue;
        }
        for (pair, tri) in sections[from..=to].windows(2).zip(tris[from..=to].windows(2)) {
            match loft_pinned(pair) {
                Ok(body) => {
                    made.beads.push(body);
                    made.laid.push(corners(tri));
                }
                Err(e) => made.left_out.push(format!("the bead from {:.2?} to {:.2?}: {e}", tri[0].p, tri[1].p)),
            }
        }
    }
}

/// The share of its full size a shaped end's section keeps at `u` of the way in from the end (0
/// at the end, 1 where the end's shape is done): a tapered end a straight 45° ramp, a rounded one
/// a quarter circle. Never under [`END_FLOOR`]: a loft does not close to a point.
fn end_share(end: End, u: f64) -> f64 {
    let u = u.clamp(0.0, 1.0);
    let k = match end {
        End::Taper => u,
        End::Round => (1.0 - (1.0 - u).powi(2)).sqrt(),
        _ => 1.0,
    };
    k.max(END_FLOOR)
}

/// The section a share `s` of the way from `a` to `b`: its plane between theirs, its corners
/// between theirs where both are polygons of one count, else the nearer one's shape.
fn between(a: &(Plane, Region2), b: &(Plane, Region2), s: f64) -> (Plane, Region2) {
    let mix = |p: [f64; 3], q: [f64; 3]| add(scale(p, 1.0 - s), scale(q, s));
    let x = unit(mix(arr(a.0.x), arr(b.0.x))).unwrap_or(arr(a.0.x));
    let y = unit(across(mix(arr(a.0.y), arr(b.0.y)), x)).unwrap_or(arr(a.0.y));
    let plane = Plane { origin: Vec3::from(mix(arr(a.0.origin), arr(b.0.origin))), x: Vec3::from(x), y: Vec3::from(y) };
    let corners = |r: &Region2| -> Option<Vec<Vec2>> { r.outer.segs.iter().map(|g| if let Seg2::Line { a, .. } = g { Some(*a) } else { None }).collect() };
    let region = match (corners(&a.1), corners(&b.1)) {
        (Some(p), Some(q)) if p.len() == q.len() => {
            let mixed: Vec<Vec2> = p.iter().zip(&q).map(|(p, q)| Vec2::new(p.x + s * (q.x - p.x), p.y + s * (q.y - p.y))).collect();
            Region2 { outer: Loop2::polygon(&mixed), holes: Vec::new() }
        }
        _ if s < 0.5 => a.1.clone(),
        _ => b.1.clone(),
    };
    (plane, region)
}

/// `r` shrunk by `k` towards its root (the plane's origin). A flat-faced section ([`region`]: the
/// root, one leg out, the other leg back) keeps its legs on their parts: each leg cut back to `k`
/// of its length along itself. Scaled instead, a leg round a part that curves away dips into it
/// (round 54: tapered and rounded ends 2–12 % inside the parts).
fn shrunk(r: &Region2, k: f64) -> Region2 {
    let corners: Option<Vec<Vec2>> = r.outer.segs.iter().map(|g| if let Seg2::Line { a, .. } = g { Some(*a) } else { None }).collect();
    // with or without the points of a crowned face between the two legs
    if let Some(c) = corners.filter(|c| (c.len() == 1 + 2 * LEG_PIECES || c.len() == 2 * LEG_PIECES + FACE_PIECES) && r.holes.is_empty() && c[0].x.hypot(c[0].y) < 1e-9) {
        let (root, n) = (c[0], c.len());
        let (a, b) = (c[LEG_PIECES], c[n - LEG_PIECES]);
        let out: Vec<Vec2> = std::iter::once(root).chain(c[1..=LEG_PIECES].iter().copied()).collect();
        let back: Vec<Vec2> = std::iter::once(root).chain(c[n - LEG_PIECES..].iter().rev().copied()).collect();
        let [out, back] = [out, back].map(|leg| resampled(&leg, LEG_PIECES, LEG_PIECES, k));
        let (a2, b2) = (out[LEG_PIECES - 1], back[LEG_PIECES - 1]);
        // the face's points keep their places along the chord between the toes and their rise
        // over it as a share of its length: the same face, as small as the chord now is
        let (d, d2) = ((b.x - a.x, b.y - a.y), (b2.x - a2.x, b2.y - a2.y));
        let chord2 = (d.0 * d.0 + d.1 * d.1).max(1e-18);
        let face: Vec<Vec2> = c[LEG_PIECES + 1..n - LEG_PIECES]
            .iter()
            .map(|q| {
                let (qx, qy) = (q.x - a.x, q.y - a.y);
                let (along, rise) = ((qx * d.0 + qy * d.1) / chord2, (qx * d.1 - qy * d.0) / chord2);
                Vec2::new(a2.x + along * d2.0 + rise * d2.1, a2.y + along * d2.1 - rise * d2.0)
            })
            .collect();
        let corners: Vec<Vec2> = std::iter::once(root).chain(out).chain(face).chain(back.into_iter().rev()).collect();
        return Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() };
    }
    let v = |p: Vec2| Vec2::new(p.x * k, p.y * k);
    let seg = |g: &Seg2| match *g {
        Seg2::Line { a, b } => Seg2::Line { a: v(a), b: v(b) },
        Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center: v(center), radius: radius * k, start, sweep },
        Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic { p0: v(p0), p1: v(p1), p2: v(p2), p3: v(p3) },
        Seg2::Conic { a, apex, b, w } => Seg2::Conic { a: v(a), apex: v(apex), b: v(b), w },
        Seg2::Bezier { n, p } => Seg2::Bezier { n, p: p.map(&v) },
    };
    let shrink = |l: &Loop2| Loop2 { segs: l.segs.iter().map(seg).collect() };
    Region2 { outer: shrink(&r.outer), holes: r.holes.iter().map(shrink).collect() }
}

/// A section laid afresh between two, a share of the way from the first ([`lay`]), or `None`.
type PutIn<'a> = dyn Fn(&Tri, &Tri, f64) -> Option<((Plane, Region2), Tri)> + 'a;
type RefitEnd<'a> = dyn Fn(&Tri, f64) -> Option<((Plane, Region2), Tri)> + 'a;

/// The start of a loft shaped as `end` over `zone` along its root: sections put in where the
/// shape needs them (one where a taper's ramp ends, four along a rounded end's quarter circle),
/// laid by `put_in` or, where it lays none, mixed from their neighbours ([`between`]), and each
/// section within the zone shrunk towards its root ([`end_share`]).
/// Gives the index of the section where the zone ends.
fn shape_start(lofted: &mut Lofted, end: End, zone: f64, put_in: &PutIn<'_>, refit: &RefitEnd<'_>, radial: bool) -> usize {
    let (planes, tris) = lofted;
    if planes.len() < 2 || zone <= 0.0 {
        return 0;
    }
    let along = |planes: &[(Plane, Region2)]| -> Vec<f64> {
        let mut d = vec![0.0];
        for w in planes.windows(2) {
            d.push(d.last().copied().unwrap_or(0.0) + length(sub(arr(w[1].0.origin), arr(w[0].0.origin))));
        }
        d
    };
    let steps: &[f64] = if radial { &[0.08, 0.2, 0.4, 0.6, 0.8, 1.0] }
        else if matches!(end, End::Round) { &[0.25, 0.5, 0.75, 1.0] } else { &[1.0] };
    for &f in steps {
        let d = f * zone;
        let at = along(planes);
        let Some(i) = at.windows(2).position(|w| w[0] < d && d < w[1]) else { continue };
        if (d - at[i]).min(at[i + 1] - d) < 0.05 * zone {
            continue;
        }
        let s = (d - at[i]) / (at[i + 1] - at[i]);
        let (section, tri) = put_in(&tris[i], &tris[i + 1], s).unwrap_or_else(|| {
            let section = between(&planes[i], &planes[i + 1], s);
            let tri = Tri { p: arr(section.0.origin), ..tris[if s < 0.5 { i } else { i + 1 }].clone() };
            (section, tri)
        });
        planes.insert(i + 1, section);
        tris.insert(i + 1, tri);
    }
    let at = along(planes);
    for (k, &d) in at.iter().enumerate() {
        if d < zone {
            let u = d / zone;
            let share = if radial && matches!(end, End::Taper) {
                // Ease into full size with zero first and second derivatives.
                END_FLOOR + (1.0 - END_FLOOR) * (2.0 * u - 2.0 * u.powi(3) + u.powi(4))
            } else { end_share(end, u) };
            if let Some((plane, tri)) = refit(&tris[k], share) {
                planes[k] = plane;
                tris[k] = tri;
            } else {
                planes[k].1 = shrunk(&planes[k].1, share);
            }
        }
    }
    at.iter().position(|&d| d >= zone - 1e-9).unwrap_or(at.len() - 1)
}

/// A stretch's two ends shaped as `end` ([`shape_start`]), each over a leg (`reach`), or half
/// the loft where it is shorter than two. A stretch round to its own start has no ends.
#[cfg(test)]
fn shape_ends(s: &mut Stretch, end: End, reach: f64, put_in: &PutIn<'_>) {
    shape_supported_ends(s, end, reach, put_in, &|_, _| None);
}

fn shape_supported_ends(s: &mut Stretch, end: End, reach: f64, put_in: &PutIn<'_>, refit: &RefitEnd<'_>) {
    if matches!(end, End::Square) || length(sub(s.ends[0], s.ends[1])) < TOUCH || s.lofts.iter().any(|l| l.0.len() < 2) {
        return;
    }
    let long = |l: &Lofted| l.0.windows(2).map(|w| length(sub(arr(w[1].0.origin), arr(w[0].0.origin)))).sum::<f64>();
    let half = if s.lofts.len() == 1 { 0.5 } else { 1.0 };
    let radial = s.post.is_some();
    let start = s.lofts.first_mut().map(|first| {
        let zone = reach.min(half * long(first));
        shape_start(first, end, zone, put_in, refit, radial)
    });
    let finish = s.lofts.last_mut().map(|last| {
        let zone = reach.min(half * long(last));
        last.0.reverse();
        last.1.reverse();
        let k = shape_start(last, end, zone, put_in, refit, radial);
        last.0.reverse();
        last.1.reverse();
        k
    });
    // each shaped end a loft of its own: one smooth loft through a ramp and the bead's middle
    // swings out past the bead's full size beside the ramp (83 for a bead of 80, round 53)
    let cut = |l: &Lofted, from: usize, to: usize| -> Lofted { (l.0[from..=to].to_vec(), l.1[from..=to].to_vec()) };
    if let (Some(k), Some(last)) = (finish, s.lofts.pop()) {
        let n = last.0.len();
        let at = n - 1 - k.min(n - 1);
        s.lofts.extend([cut(&last, 0, at), cut(&last, at, n - 1)]);
    }
    if let Some(k) = start
        && !s.lofts.is_empty()
    {
        let first = s.lofts.remove(0);
        let k = k.min(first.0.len() - 1);
        s.lofts.splice(0..0, [cut(&first, 0, k), cut(&first, k, first.0.len() - 1)]);
    }
}

// Only a cylindrical post bearing squarely on a seat has a common axial
// direction. Detect it before splitting the ring into intermittent lengths.
fn upright(parts: &[&Body], run: &[Line]) -> Option<Vec3> {
    let first = run.first()?;
    let wall = *parts.get(first.rest)?;
    let solidcraft_kernel::FaceSurface::Cylinder { origin, axis, radius } =
        solidcraft_kernel::face_surface(wall, first.wall)? else { return None };
    let axis = axis.vec();
    let mut up = None;
    for line in run {
        if line.rest != first.rest || line.at.iter().any(|&(p, _)| {
            ((Vec3::from(p) - origin).cross(axis).len() - radius).abs() > ON_FACE
        }) { return None; }
        if let Some(solidcraft_kernel::FaceSurface::Plane { normal, .. }) =
            solidcraft_kernel::face_surface(parts.get(line.below)?, line.support_face)
        {
            let d = normal.vec().dot(axis);
            if d.abs() < 0.999999 { return None; }
            up = Some(axis * d.signum());
        }
    }
    up
}

// Keep both toes at the root's azimuth. A nearest-point search in 3D
// can jump sideways to the next rail and reverse the exposed surface.
fn post_section(parts: &[&Body], at: &Node, z: [f64; 2], also: &[usize], up: Vec3, max_radius: f64, trim: bool) -> Result<(Tri, f64, bool), Why> {
    let legs = at.legs.clone()?;
    let wall = parts[at.rest];
    let p = Vec3::from(at.p);
    let n = Vec3::from(normal(wall, at.walls[0], at.p).ok_or("missing post normal")?);
    let x = (n - up * n.dot(up)).normalized().ok_or("missing post radius")?;
    let top = p + up * z[1];
    if x.dot(legs[0]) <= 0.0 || up.dot(legs[1]) <= 0.0 ||
        wall.point_lies_on_face(at.walls[0], top, ON_FACE).ok().flatten().is_none()
    { return Err("unsupported post wall toe".into()); }
    let turn = x.cross(up).dot(at.t) > 0.0;
    let sign = if turn { 1.0 } else { -1.0 };
    let mut seats = vec![at.below];
    for &i in also {
        if i != at.rest && !seats.contains(&i) { seats.push(i); }
    }
    let hit = |u: f64| {
        let from = top + x * u;
        seats.iter().filter_map(|&i| parts[i].fire_ray(from, -up).ok().flatten())
            .filter(|h| h.normal.dot(up) > 0.0)
            .min_by(|a, b| a.depth.total_cmp(&b.depth))
    };
    // Find the last supported toe before the rail ends or the chord
    // grazes a radius. Leave a small positive departure angle on rolls.
    let fit = |u: f64| {
        let h = hit(u)?;
        let chord = top - h.point;
        // Trim at the supporting face, not with a plane through the solid.
        // On a steep roll the toe must stay close to the actual root.
        if trim && (p - h.point).dot(up) > 0.13 * z[0] { return None; }
        (h.point.dist(p) <= z[0] + 1e-8 && h.normal.dot(chord) >= 0.12 * chord.len())
            .then_some((h.point - p).dot(up))
    };
    let mut u = z[0].min(max_radius);
    if fit(u).is_none() {
        let mut hi = u;
        u = 0.0;
        for _ in 0..17 {
            let mid = (u + hi) * 0.5;
            if fit(mid).is_some() { u = mid; } else { hi = mid; }
        }
    }
    let mut foot = Vec::new();
    for i in 1..=8 {
        let r = u * f64::from(i) / 8.0;
        let h = fit(r).ok_or("gap under radial leg")?;
        foot.push(Vec2::new(r, h * sign));
    }
    let toe = p + x * u + up * (foot[7].y * sign);
    let share = (toe.dist(p) / z[0]).min(1.0);
    if share < MIN_SHARE { return Err("post toe too short".into()); }
    let plane = Plane { origin: p, x, y: up * sign };
    let legs = [foot, vec![Vec2::new(0.0, sign * z[1])]];
    Ok((Tri { p: at.p, toes: [arr(toe), arr(top)], plane, legs, node: 0, turn, crown: 0.0 }, share, false))
}

// A single arc between the supported toes. Bound its end tangent by
// both available angles so a narrow rail cannot produce an overhang
// or let a concave face cut through the wall.
fn post_profile(tri: &Tri, face: FilletFace, limited: &std::cell::Cell<bool>) -> Result<(Plane, Region2), Why> {
    let requested = match face {
        FilletFace::Flat => return region(tri, face, false),
        FilletFace::Convex { height } => height,
        FilletFace::Concave { depth } => -depth,
    };
    if requested == 0.0 { return region(tri, FilletFace::Flat, false); }
    let [foot, wall] = &tri.legs;
    let (b, w) = (*foot.last().ok_or("missing foot")?, *wall.last().ok_or("missing wall")?);
    let sign = if tri.turn { 1.0 } else { -1.0 };
    let rise = (w.y - b.y) * sign;
    let chord = b.x.hypot(rise);
    let prev = foot[foot.len() - 2];
    let roll = ((prev.y - b.y) * sign).atan2(b.x - prev.x);
    let clearance = b.x.atan2(rise).min(rise.atan2(b.x) - roll);
    if clearance <= 0.0 { return Err("post profile would cross the support".into()); }
    let limit = 0.45 * chord * (0.5 * clearance).tan();
    let h = requested.signum() * smooth_bound(requested.abs(), limit, limit * 0.3);
    if h != requested { limited.set(true); }
    let (out, back, a, end) = if tri.turn { (foot, wall, b, w) } else { (wall, foot, w, b) };
    let root = Vec2::new(0.0, 0.0);
    let mut segs = Vec::new();
    let mut p = root;
    for &q in out {
        segs.push(Seg2::Line { a: p, b: q });
        p = q;
    }
    let r = chord * chord / (8.0 * h) + 0.5 * h;
    let k = (r - h) / chord;
    let center = Vec2::new((a.x + end.x) * 0.5 - k * (end.y - a.y), (a.y + end.y) * 0.5 + k * (end.x - a.x));
    let start = (a.y - center.y).atan2(a.x - center.x);
    let sweep = 4.0 * (2.0 * h / chord).atan();
    segs.push(Seg2::Arc { center, radius: r.abs(), start, sweep });
    p = end;
    for q in back.iter().rev().skip(1).copied().chain(std::iter::once(root)) {
        segs.push(Seg2::Line { a: p, b: q });
        p = q;
    }
    Ok((tri.plane, Region2 { outer: Loop2 { segs }, holes: vec![] }))
}

// C2 blend below the smaller of two constraints. Outside the transition
// the active bound is exact, including the narrowest point on a rail.
fn smooth_bound(a: f64, b: f64, band: f64) -> f64 {
    let u = ((a - b).abs() / band).min(1.0);
    a.min(b) - band * (1.0 - u).powi(3) * (3.0 + u) / 16.0
}

// Average a piecewise linear width function in millimetres of travel,
// not in station indices. A cosine window has zero slope at both ends.
// The constraint is one-sided: take material off shoulders only.
fn fair_widths(samples: &[(Vec3, f64)], ring: bool, reach: f64) -> Vec<f64> {
    let n = samples.len();
    let mut widths: Vec<_> = samples.iter().map(|s| s.1).collect();
    if n < 3 || reach <= 0.0 { return widths; }
    let radius = reach * 1.35;
    for _ in 0..2 {
        let old = widths.clone();
        for i in 0..n {
            let mut total = 0.0;
            for forward in [false, true] {
                let mut j = i;
                let mut d = 0.0;
                for k in 1..=16 {
                    let t = radius * f64::from(k) / 16.0;
                    let v = loop {
                        if !ring && ((!forward && j == 0) || (forward && j + 1 == n)) { break old[j]; }
                        let next = if forward { (j + 1) % n } else { (j + n - 1) % n };
                        let step = samples[j].0.dist(samples[next].0);
                        if step < 1e-8 { break old[j]; }
                        if d + step >= t { break old[j] + (old[next] - old[j]) * ((t - d) / step); }
                        d += step;
                        j = next;
                        if j == i { break old[j]; }
                    };
                    total += (v - old[i]) * (1.0 + (std::f64::consts::PI * t / radius).cos());
                }
            }
            widths[i] = old[i] + total.min(0.0) / 32.0;
        }
    }
    widths
}

// Where two coped rails meet, the highest support switches between
// two different radii. Following that valley gives the toe a cusp even
// when the nominal leg length is constant. Locate the last common flat
// at the transfer itself, then ease away in both directions.
fn rail_transfers(parts: &[&Body], run: &[Line], closed: bool, up: Vec3, leg: f64) -> Vec<(Vec3, f64)> {
    let mut limits = Vec::new();
    for (i, line) in run.iter().enumerate() {
        if !closed && i + 1 == run.len() { break; }
        let next = &run[(i + 1) % run.len()];
        if line.below == next.below { continue; }
        let Some([_, end]) = line.ends() else { continue };
        let Some([start, _]) = next.ends() else { continue };
        let p = Vec3::from(end);
        if p.dist(Vec3::from(start)) > ON_FACE { continue; }
        let Some(n) = normal(parts[line.rest], line.wall, end).map(Vec3::from) else { continue };
        let Some(x) = (n - up * n.dot(up)).normalized() else { continue };
        let Some(solidcraft_kernel::FaceSurface::Cylinder { radius, .. }) =
            solidcraft_kernel::face_surface(parts[line.rest], line.wall) else { continue };
        let centre = p - x * radius;
        let radial = |angle: f64| x * angle.cos() + up.cross(x) * angle.sin();
        let height = |angle: f64, r: f64| {
            let from = centre + radial(angle) * (radius + r) + up * leg;
            // Rays exactly on a shared trim can miss both faces. Sample
            // either side within the contact tolerance.
            let lateral = up.cross(x) * (0.25 * ON_FACE);
            [line.below, next.below].into_iter()
                .flat_map(|j| [from - lateral, from + lateral].map(|o| parts[j].fire_ray(o, -up).ok().flatten()))
                .flatten()
                .filter(|h| h.normal.dot(up) > 0.0)
                .map(|h| (h.point - p).dot(up))
                .max_by(f64::total_cmp)
        };
        // A trimmed edge endpoint need not be at the bottom of the
        // groove between the two rails. Bracket it on the actual cylinder.
        let step = (leg / radius).min(0.35) / 8.0;
        let depth_at = |angle| height(angle, leg).unwrap_or(f64::INFINITY);
        let Some((k, depth)) = (-8..=8).map(|k| (k, depth_at(f64::from(k) * step)))
            .min_by(|a, b| a.1.total_cmp(&b.1)) else { continue };
        if depth >= -DIP || k == -8 || k == 8 { continue; }
        let mut angle = f64::from(k) * step;
        let mut delta = step;
        for _ in 0..8 {
            delta *= 0.5;
            let left = depth_at(angle - delta);
            let right = depth_at(angle + delta);
            if left.min(right) < depth_at(angle) {
                angle += if left < right { -delta } else { delta };
            }
        }
        let (mut lo, mut hi) = (leg * MIN_SHARE, leg);
        let flat = |r| height(angle, r).is_some_and(|h| h.abs() < 1e-5);
        if !flat(lo) { continue; }
        for _ in 0..16 {
            let mid = 0.5 * (lo + hi);
            if flat(mid) { lo = mid; } else { hi = mid; }
        }
        limits.push((centre + radial(angle) * radius, lo));
    }
    limits
}

// A local dip over a fixed number of leg lengths can turn the outline
// inward. Limit the rate of recovery by the curvature of the post.
// For angular travel t this adds 0.68 R (1-cos t), so the second
// derivative of width stays below R on each active constraint.
fn transfer_width(p: Vec3, width: f64, radius: f64, limits: &[(Vec3, f64)]) -> f64 {
    limits.iter().fold(width, |current, &(centre, flat)| {
        let d = p - centre;
        current.min(flat + 0.34 * d.dot(d) / radius)
    })
}

// The display bead has a level upper toe on an upright cylinder. Take
// the datum from the whole seat before splitting intermittent lengths.
// Only the wall height changes. The root remains on the original edge.
fn post_datum(run: &[Line], up: Vec3) -> Option<f64> {
    run.iter().flat_map(|line| &line.at).map(|&(p, _)| up.dot(p)).max_by(f64::total_cmp)
}

// Keep the narrow edge intact, but let the width recover slowly around
// the post. This is a second, shallower bound on the display silhouette.
fn taut_width(p: Vec3, supported: f64, radius: f64, limits: &[(Vec3, f64)]) -> f64 {
    limits.iter().fold(supported, |w, &(q, limit)| {
        let d = p - q;
        w.min(limit + 0.075 * d.dot(d) / radius)
    })
}

// At an opening shoulder a level upper toe makes the exposed leg
// longer by the full fall of the root. Standard eases towards a low
// reinforcing cap instead. The contact curve and stock are unchanged.
fn shoulder_cap(leg: f64, fall: f64, standard: bool) -> (f64, f64) {
    if !standard { return (leg + fall, 1.0); }
    let u = (fall / (0.6 * leg)).clamp(0.0, 1.0);
    let blend = u*u*u * (10.0 + u * (6.0*u - 15.0));
    let fraction = 1.0 - 0.65 * blend;
    (leg * fraction, fraction)
}

// On an inside bend a toe can overtake the next root section even when
// both sections fit separately. Bound the reach by the intersection with
// the neighbouring section plane, leaving room for the guide to turn.
fn wrap_reach(tri: &Tri, neighbour: &Tri) -> f64 {
    let normal = arr(neighbour.plane.x.cross(neighbour.plane.y));
    let gap = dot(sub(neighbour.p, tri.p), normal);
    if gap.abs() <= ON_FACE { return 1.0; }
    let advance = tri.toes.iter().map(|&toe| dot(sub(toe, tri.p), normal) / gap).fold(0.0, f64::max);
    if advance > 0.85 { 0.85 / advance } else { 1.0 }
}

/// The stretches along one run whose stations all lay a section, one loft from corner to corner,
/// each with its ends shaped as `end` ([`shape_ends`]), and the gaps' reasons into `made`. A closed run starts
/// at its first gap, so no stretch is cut at the run's start.
fn lay(parts: &[&Body], also: &[usize], (run, closed, wraps, post, transfers, datum): (&[Line], bool, bool, Option<Vec3>, &[(Vec3, f64)], Option<f64>), z: [f64; 2], face: FilletFace, standard: bool, end: End, made: &mut ContactBeads) -> Vec<Stretch> {
    let brace = wraps && closed && post.is_none();
    let solve = |at: &Node, size: [f64; 2]| match post {
        Some(up) => post_section(parts, at, size, also, up, size[0], datum.is_some()),
        None if brace => {
            let first = fitted(parts, at, size, also);
            if matches!(&first, Ok((_, _, true))) {
                // A toe slipped along a trim boundary. Re-solve on the
                // actual faces, never scale the 3D toe through the stock.
                for fraction in [0.85, 0.65, 0.45, 0.30, 0.20, MIN_SHARE] {
                    if let Ok((tri, k, false)) = fitted(parts, at, size.map(|z| z * fraction), also)
                        && fraction * k >= MIN_SHARE
                    {
                        return Ok((tri, fraction * k, false));
                    }
                }
            }
            first
        }
        None => fitted(parts, at, size, also),
    };
    if post.is_some() { made.log.push("radial post sections".into()); }
    // Intermediate sections and shaped ends must use the same opening
    // policy as the original stations, even after splitting a row.
    let peak = std::cell::Cell::new(0.0_f64);
    let wrap = wraps.then_some(&peak);
    let mut nodes: Vec<Node> = Vec::new();
    for (k, line) in run.iter().enumerate() {
        for (i, &(p, t)) in line.at.iter().enumerate() {
            let inset = if i == 0 { END_INSET } else if i + 1 == line.at.len() { -END_INSET } else { 0.0 };
            let next = Node { line: k, ..node(parts, line, also, p, t, inset, wrap) };
            // a joint of two edges: one station for both, or the run ends on the first's
            let both = if i == 0 { nodes.last().map(|last| joined_section(last, &next, brace)) } else { None };
            match both {
                Some(Some(both)) => {
                    nodes.pop();
                    nodes.push(both);
                }
                Some(None) => {
                    if let Some(last) = nodes.last_mut() {
                        last.stop = true;
                    }
                    nodes.push(next);
                }
                None => nodes.push(next),
            }
        }
    }
    // a closed run's last station is its first again
    let mut closed = closed && nodes.len() > 3;
    if closed && let Some(last) = nodes.pop() {
        match joined_section(&last, &nodes[0], brace) {
            Some(both) => nodes[0] = both,
            None => {
                closed = false;
                nodes.push(Node { stop: true, ..last });
            }
        }
    }
    let m = nodes.len();
    // every station that has a corner lays its section: the run wraps on round the part below's
    // corner radius (a post's rim, a tube's corner up a groove) rather than stopping at the end
    // of the flat, as a welder runs it (10 Dec 2026, taking back the stop decided that morning)
    let reach = z[0].max(z[1]);
    // each station with the legs its parts carry there ([`fitted`]): the bead narrows where a part
    // ends under it and runs on (a toe pushed onto a corner along the root sizes nothing: that
    // station is left out below)
    // The first pass is independent per station. Preserve station order
    // for the neighbour-dependent bend and end corrections below.
    let workers = contact_workers();
    let mut laid: Vec<_> = if wraps && m >= 16 && workers > 1 {
        solidcraft_kernel::map_on_threads(&nodes, workers, |n| solve(n, z))
            .into_iter().zip(&nodes)
            .map(|(result,n)| result.unwrap_or_else(|| solve(n,z))).collect()
    } else {
        nodes.iter().map(|n| solve(n,z)).collect()
    };
    if brace {
        for (i, station) in nodes.iter().enumerate() {
            if station.stop {
                made.left_out.push(format!("cannot mitre at station {i} at {:.3?}", station.p));
            }
        }
        // Work from a common snapshot so reversing the seam cannot
        // change which end of a folding interval gets shortened.
        for _ in 0..3 {
            let mut changes = Vec::new();
            for (i, section) in laid.iter().enumerate() {
                let Ok((tri, share, false)) = section else { continue };
                let factor = [(i + m - 1) % m, (i + 1) % m].into_iter()
                    .filter_map(|j| laid[j].as_ref().ok().map(|other| wrap_reach(tri, &other.0)))
                    .fold(1.0, f64::min);
                if factor >= 1.0 { continue; }
                let target = (factor * *share).max(MIN_SHARE);
                if let Ok((next, k, false)) = solve(&nodes[i], z.map(|leg| leg * target))
                    && target * k >= MIN_SHARE && target * k < *share
                {
                    changes.push((i, (next, target * k, false)));
                }
            }
            if changes.is_empty() { break; }
            made.log.push(format!("refitted {} inside bend sections", changes.len()));
            for (i, section) in changes { laid[i] = Ok(section); }
        }
    }
    made.share = laid.iter().filter_map(|s| s.as_ref().ok()).filter(|s| !s.2).map(|s| s.1).fold(made.share, f64::min);
    // one layout for all the run's sections: with a crowned face's points where any needs them
    let crowned = laid.iter().any(|s| matches!(s, Ok((tri, _, _)) if tri.crown > 1e-6));
    let limited = std::cell::Cell::new(false);
    let profile_at = |tri: &Tri, shape| if post.is_some() {
        post_profile(tri, shape, &limited)
    } else if wraps {
        fitted_wrap_profile(tri, shape, crowned, &limited)
    } else { region(tri, shape, crowned) };
    // a toe put on its part's corner: the section there lies past the end of the part (a post's
    // side running out under a sloping root), so the bead stops square at the station before
    // (Q6), with no notice: nothing was left out that the part carries
    let slid: Vec<bool> = laid.iter().map(|s| matches!(s, Ok((_, _, true)))).collect();
    // On the inside of a roll the straight toe chord itself can cross
    // a leg. Reducing the sagitta alone can never solve that section.
    // Refit both toes on real stock before splitting a continuous run.
    let fit_section = |at: &Node, original: Result<(Tri,f64,bool),Why>| {
        let check = |(tri,k,slid): (Tri,f64,bool)| {
            if slid { return Err("past the end of its part".to_string()); }
            let profile = profile_at(&tri,face)?;
            Ok((tri,profile,k))
        };
        let first = original.and_then(check);
        if first.is_ok() || !wraps || post.is_some() { return first; }
        for i in (1..10).rev() {
            let fraction = f64::from(i)/10.0;
            if let Ok((tri,profile,k)) = solve(at,z.map(|v| v*fraction)).and_then(check)
                && k*fraction >= MIN_SHARE {
                limited.set(true);
                return Ok((tri,profile,k*fraction));
            }
        }
        first
    };
    let sections: Vec<Result<(Tri, (Plane, Region2)), Why>> = laid.into_iter().zip(&nodes)
        .enumerate()
        .map(|(i, (s, n))| {
            fit_section(n,s).map(|(tri,profile,share)| {
                    made.share = made.share.min(share);
                    (Tri { node:i, ..tri },profile)
                })
                .map_err(|e| format!("station {i} of {m} at {:.2?}: {e}", n.p))
        })
        .collect();
    // a closed run from where a stretch without a section starts, round to it again
    let order: Vec<usize> = if closed {
        let start = (0..m).find(|&i| sections[i].is_err() && sections[(i + m - 1) % m].is_ok()).or_else(|| sections.iter().position(Result::is_err)).unwrap_or(0);
        (0..=m).map(|k| (start + k) % m).collect()
    } else {
        (0..m).collect()
    };
    let flush = |stretch: &mut Vec<usize>, lofts: &mut Vec<Lofted>| {
        // a stretch back at its own start (a closed edge): two lofts, not one closed on itself
        let middle = stretch.len() / 2;
        let halves: Vec<&[usize]> = if stretch.len() > 2 && stretch.first() == stretch.last() { vec![&stretch[..=middle], &stretch[middle..]] } else { vec![&stretch[..]] };
        for half in halves {
            let (tris, planes): (Vec<Tri>, Vec<(Plane, Region2)>) = half.iter().filter_map(|&i| sections[i].as_ref().ok().cloned()).unzip();
            lofts.push((planes, tris));
        }
        stretch.clear();
    };
    // the stretches between the gaps and the stops, each the stations it runs through
    let mut stretches: Vec<Vec<usize>> = vec![Vec::new()];
    let mut gap = false;
    for (k, &i) in order.iter().enumerate() {
        match &sections[i] {
            Ok(_) => {
                gap = false;
                if let Some(s) = stretches.last_mut() {
                    s.push(i);
                }
                if nodes[i].stop {
                    stretches.push(Vec::new());
                }
            }
            Err(e) => {
                // a closed run's start and end are the same gap: counted once; past the part's
                // end is no gap the user is told of
                if !gap && (!slid[i] || brace) && !(closed && k == order.len() - 1) {
                    made.left_out.push(e.clone());
                }
                gap = true;
                stretches.push(Vec::new());
            }
        }
    }
    stretches.retain(|s| s.len() >= 2);
    let mut out = Vec::new();
    let mut stretch: Vec<usize> = Vec::new();
    for s in &stretches {
        let long = s.windows(2).map(|w| length(sub(nodes[w[1]].p, nodes[w[0]].p))).sum::<f64>();
        let mut lofts = Vec::new();
        // Separate a long straight from its neighbouring curves at the actual
        // edge junction, not at its intermediate support samples.
        let straight = |index: usize| {
            let Some(line) = run.get(index) else { return false };
            let Some([a, b]) = line.ends() else { return false };
            length(sub(b, a)) > MAX_GAP && parts.get(line.rest).and_then(|p| p.edge_curve(line.edge))
                .is_some_and(|curve| matches!(curve.kind(), EdgeCurveKind::Line))
        };
        for (k, &i) in s.iter().enumerate() {
            stretch.push(i);
            let boundary = s.get(k + 1).is_some_and(|&j| {
                nodes[i].line != nodes[j].line && (straight(nodes[i].line) || straight(nodes[j].line))
            });
            if (nodes[i].joint || boundary) && stretch.len() >= 2 {
                flush(&mut stretch, &mut lofts);
                stretch.push(i);
            }
        }
        flush(&mut stretch, &mut lofts);
        // a stretch that stops on a joint leaves that station alone as a loft of its own: no
        // bead, and it kept the stretch's ends from being shaped (round 54: tube corner)
        lofts.retain(|l| l.0.len() >= 2);
        let ring = closed && s.len() > 2 && s.first() == s.last();
        out.push(Stretch { long, ends: [nodes[s[0]].p, nodes[s[s.len() - 1]].p], lofts, closed: ring, post,
            arc_pieces: if post.is_some() { 32 } else { 24 } });
    }
    // a section a shaped end puts in between two stations, laid afresh on the root as the
    // stations are: one mixed from its neighbours lies on their chord, in a part that curves
    // (round 55: 0.38 into the part below at long-run's tapered end)
    let put_in = |a: &Tri, b: &Tri, s: f64| -> Option<((Plane, Region2), Tri)> {
        // The last interval of a closed run ends at node zero. A joined
        // station belongs to the incoming edge, including that closing edge.
        let later = if b.node == 0 && closed { 0 } else { a.node.max(b.node) };
        let line = run.get(nodes.get(later)?.line)?;
        let guess = add(scale(a.p, 1.0 - s), scale(b.p, s));
        let p = parts.get(line.rest)?.closest_to_point(&[], &[line.edge], guess).ok().flatten()?.to;
        let way = |t: &Tri| unit(cross(arr(t.plane.x), arr(t.plane.y)));
        let mut t = unit(add(scale(way(a)?, 1.0 - s), scale(way(b)?, s)))?;
        if brace {
            // A corner bisector is only valid at the corner itself. At an
            // inserted station take the tangent from the actual trim.
            let curve = parts.get(line.rest)?.edge_curve(line.edge)?;
            let [lo, hi] = curve.interval();
            let mut l = lo;
            let mut h = hi;
            let distance = |u| curve.point(u).map(|q| length(sub(arr(q), p)));
            for _ in 0..32 {
                let u = (2.0*l+h)/3.0;
                let v = (l+2.0*h)/3.0;
                if distance(u)? <= distance(v)? { h = v; } else { l = u; }
            }
            let u = 0.5*(l+h);
            if distance(u)? <= ON_FACE {
                let tangent = unit(arr(curve.tangent(u)?))?;
                t = if dot(tangent, sub(b.p, a.p)) < 0.0 { scale(tangent, -1.0) } else { tangent };
            }
        }
        let station = node(parts, line, also, p, t, 0.0, wrap);
        let (mut tri, mut profile, _) = fit_section(&station,solve(&station,z)).ok()?;
        if brace {
            let factor = wrap_reach(&tri, a).min(wrap_reach(&tri, b));
            if factor < 1.0 {
                let (smaller, k, slid) = solve(&station, z.map(|leg| leg * factor)).ok()?;
                if slid || factor * k < MIN_SHARE { return None; }
                tri = smaller;
                profile = profile_at(&tri,face).ok()?;
            }
        }
        let tri = Tri { node: later, ..tri };
        Some((profile,tri))
    };
    // how deep the bead between two sections dips into a part: the middle of the chord from one's
    // root to the next's (on both parts), and of each toe's (on its own part)
    // (asked inside first: a face's own normal tells the side wrongly beside the edge the root
    // runs along)
    let depth = |part: usize, x: [f64; 3]| -> f64 {
        let Some(body) = parts.get(part) else { return 0.0 };
        if !matches!(body.classify_point(x.into()), Ok(PointClass::Inside)) {
            return 0.0;
        }
        let Some(u) = body.face_within(x.into(), reach).ok().flatten() else { return 0.0 };
        body.closest_to_point(&[u], &[], x).ok().flatten().map_or(0.0, |c| c.distance)
    };
    let dip = |a: &Tri, b: &Tri| -> f64 {
        let Some(n) = nodes.get(if b.node == 0 && closed { 0 } else { a.node.max(b.node) }) else { return 0.0 };
        let mid = |p: [f64; 3], q: [f64; 3]| scale(add(p, q), 0.5);
        let root = mid(a.p, b.p);
        let deviation = if brace {
            // Measure in both directions. An outside chord can float above
            // the stock and pass every penetration-only check.
            run.get(n.line).and_then(|line| parts[line.rest].closest_to_point(&[], &[line.edge], root).ok().flatten())
                .map_or(f64::INFINITY, |hit| hit.distance)
        } else { 0.0 };
        [depth(n.rest, root), depth(n.below, root), depth(n.below, mid(a.toes[0], b.toes[0])), depth(n.rest, mid(a.toes[1], b.toes[1]))].into_iter().fold(deviation, f64::max)
    };
    // A point scaled along a chord of a convex wall goes inside the
    // wall. Solve the shorter legs on the trimmed faces, then rebuild
    // the profile between the new toes, including at inserted stations.
    let refit = |tri: &Tri, share: f64| -> Option<((Plane, Region2), Tri)> {
        let station = nodes.get(tri.node)?;
        let inserted;
        let at = if length(sub(station.p, tri.p)) <= ON_FACE {
            station
        } else {
            let line = run.get(station.line)?;
            let t = unit(cross(arr(tri.plane.x), arr(tri.plane.y)))?;
            inserted = node(parts, line, also, tri.p, t, 0.0, wrap);
            &inserted
        };
        let directions = at.legs.as_ref().ok()?;
        let mut target = [0.0; 2];
        for i in 0..2 {
            target[i] = length(sub(tri.toes[i], tri.p)) * share / length(directions[i]);
            if !target[i].is_finite() || target[i] <= 0.0 { return None; }
        }
        let (mut smaller, _, slid) = solve(at, target).ok()?;
        if slid { return None; }
        smaller.node = tri.node;
        let profile = match face {
            FilletFace::Flat => FilletFace::Flat,
            FilletFace::Convex { height } => FilletFace::Convex { height: height * share },
            FilletFace::Concave { depth } => FilletFace::Concave { depth: depth * share },
        };
        Some((profile_at(&smaller, profile).ok()?, smaller))
    };
    for s in &mut out {
        for lofted in &mut s.lofts {
            densified(lofted, &put_in, &dip);
        }
        shape_supported_ends(s, end, reach, &put_in, &refit);
        if wraps && post.is_none() && (s.closed || !closed)
            && let Err(why) = fit_wrap_path(s, &refit, made) {
            made.left_out.push(why);
            return Vec::new();
        }
        if let Some(up) = post {
            // Work across the artificial loft breaks, including the ring seam.
            // Factor out the end ramp before smoothing the supported width.
            let mut samples = Vec::new();
            let mut indices = Vec::new();
            for (_, tris) in &s.lofts {
                for tri in tris {
                    let p = tri.plane.origin;
                    let ratio = (Vec3::from(tri.toes[1]) - p).dot(up) / z[1];
                    let width = (Vec3::from(tri.toes[0]) - p).dot(tri.plane.x) / ratio;
                    if samples.last().is_none_or(|&(q, _)| p != q) {
                        samples.push((p, width));
                    }
                    indices.push((samples.len() - 1, ratio));
                }
            }
            if s.closed && samples.len() > 1 && samples[0].0 == samples[samples.len()-1].0 {
                samples.pop();
            }
            if !transfers.is_empty() { made.log.push(format!("rail transfer flat limits {transfers:.4?}")); }
            let mut envelope = samples.clone();
            if let Some(first) = run.first()
                && let Some(solidcraft_kernel::FaceSurface::Cylinder { origin, radius, .. }) =
                    solidcraft_kernel::face_surface(parts[first.rest], first.wall)
            {
                // Project to the cylinder's transverse plane. A change in
                // root elevation must not change the outline's curvature.
                let project = |p: Vec3| p - up * (p - origin).dot(up);
                let constraints: Vec<_> = samples.iter().chain(transfers.iter())
                    .map(|&(p, w)| (project(p), w)).collect();
                for (p, w) in &mut envelope {
                    *w = transfer_width(project(*p), *w, radius, &constraints);
                    if datum.is_some() {
                        *w = taut_width(project(*p), *w, radius, &constraints);
                    }
                }
            }
            let fair = fair_widths(&envelope, s.closed, reach);
            let mut replacements = Vec::new();
            for (tri, (index, ratio)) in s.lofts.iter().flat_map(|l| &l.1).zip(indices) {
                let i = index % samples.len();
                let lift = datum.map_or(0.0, |h| (h - up.dot(tri.p)).max(0.0));
                if samples[i].1 - fair[i] < 1e-6 && lift < 1e-7 {
                    replacements.push(None);
                    continue;
                }
                let station = Node { p: tri.p, t: arr(tri.plane.x.cross(tri.plane.y)), ..nodes[tri.node].clone() };
                let (wall_height, crown_scale) = shoulder_cap(z[1], lift, standard);
                let target = [z[0] * ratio, wall_height * ratio];
                let Ok((mut adjusted, share, _)) = post_section(parts, &station, target, also, up, fair[i] * ratio, datum.is_some()) else {
                    made.left_out.push("cannot support smoothed post toe".into());
                    return Vec::new();
                };
                adjusted.node = tri.node;
                let shape = match face {
                    FilletFace::Flat => face,
                    FilletFace::Convex { height } => FilletFace::Convex { height: height * ratio * crown_scale },
                    FilletFace::Concave { depth } => FilletFace::Concave { depth: depth * ratio },
                };
                let Ok(section) = profile_at(&adjusted, shape) else {
                    made.left_out.push("smoothed post profile crosses stock".into());
                    return Vec::new();
                };
                made.share = made.share.min(share).min(wall_height / z[1]);
                replacements.push(Some((section, adjusted)));
            }
            let mut changed = 0;
            for ((section, tri), replacement) in s.lofts.iter_mut().flat_map(|l| l.0.iter_mut().zip(&mut l.1)).zip(replacements) {
                if let Some((new_section, new_tri)) = replacement {
                    *section = new_section;
                    *tri = new_tri;
                    changed += 1;
                }
            }
            made.log.push(format!("post toe smoothed at {changed} stations"));
            if s.closed && datum.is_some() {
                let mut top = (f64::INFINITY, f64::NEG_INFINITY);
                let mut width = (f64::INFINITY, f64::NEG_INFINITY);
                for tri in s.lofts.iter().flat_map(|l| &l.1) {
                    let h = up.dot(tri.toes[1]);
                    let w = (Vec3::from(tri.toes[0]) - tri.plane.origin).dot(tri.plane.x);
                    top = (top.0.min(h), top.1.max(h));
                    width = (width.0.min(w), width.1.max(w));
                }
                made.log.insert(0, format!("upper toe variation {:.5} mm, radial width {:.3}..{:.3} mm", top.1 - top.0, width.0, width.1));
            }
            if s.closed && std::env::var_os("PG_FRAME_TRACE").is_some() {
                // Compare each projected toe to the chord across its two
                // neighbours. A turn opposite the cylinder is an inward dent.
                let mut row: Vec<_> = s.lofts.iter().flat_map(|l| &l.1).collect();
                row.dedup_by(|a, b| a.p == b.p);
                if row.len() > 1 && row[0].p == row[row.len()-1].p { row.pop(); }
                let mut worst = 0.0_f64;
                let mut count = 0;
                for i in 0..row.len() {
                    let a = Vec3::from(row[i].toes[0]);
                    let b = row[(i + 1) % row.len()];
                    let c = Vec3::from(row[(i + 2) % row.len()].toes[0]);
                    let Some(mut out) = (c - a).cross(up).normalized() else { continue };
                    if out.dot(b.plane.x) < 0.0 { out = -out; }
                    let dent = (a - Vec3::from(b.toes[0])).dot(out);
                    worst = worst.max(dent);
                    if dent > DIP { count += 1; }
                }
                made.log.push(format!("toe inward chords over {DIP} mm: {count}, max {worst:.5} mm"));
            }
        }
    }
    made.post_profile_limited |= limited.get();
    if !out.is_empty() && peak.get() > 0.0 {
        made.wide_opening_deg = Some(made.wide_opening_deg.unwrap_or_default().max(peak.get()));
    }
    out
}

/// `lofted` with a section put in halfway (`put_in`) between each two whose bead `dip`s deeper
/// than [`DIP`] into a part, until none does, they are [`MIN_STEP`] apart, or [`MAX_PUT_IN`] are
/// put in. Stations are laid where the root turns; a part's face can curve along the root more.
fn densified(lofted: &mut Lofted, put_in: &PutIn<'_>, dip: &dyn Fn(&Tri, &Tri) -> f64) {
    let (planes, tris) = lofted;
    let mut i = 0;
    let mut added = 0;
    while i + 1 < tris.len() {
        let (a, b) = (&tris[i], &tris[i + 1]);
        if added < MAX_PUT_IN
            && length(sub(b.p, a.p)) > 2.0 * MIN_STEP
            && dip(a, b) > DIP
            && let Some((section, tri)) = put_in(a, b, 0.5)
        {
            planes.insert(i + 1, section);
            tris.insert(i + 1, tri);
            added += 1;
            continue;
        }
        i += 1;
    }
}

/// One loft's sections and the sections' roots and toes.
type Lofted = (Vec<(Plane, Region2)>, Vec<Tri>);

/// A stretch of a run between its gaps, laid out but not yet lofted: how long it runs along its
/// root, where it starts and ends, and its lofts.
struct Stretch {
    arc_pieces: i32,
    post: Option<Vec3>,
    long: f64,
    ends: [[f64; 3]; 2],
    lofts: Vec<Lofted>,
    /// Round its whole run, back to its start.
    closed: bool,
}

/// The runs along `edges` among `parts` and their stretches, each with the index of its run:
/// each edge that is a root ([`resolve`]) chained end to end with the others, across pairs of
/// parts where one pair's run carries on from another's (Q3), and each run laid through its
/// corners ([`lay`]). `outside_only` (All around): roots round a bore of the resting part are
/// left out. A stretch with no corner, or shorter than four legs beside a longer one, is left out
/// into `made` with its reason. Also the legs.
#[allow(clippy::type_complexity)]
fn planned(
    parts: &[&Body],
    edges: &[ContactEdge],
    size: FilletSize,
    face: FilletFace,
    outside_only: bool,
    end: End,
    made: &mut ContactBeads,
) -> (Vec<(Vec<Line>, bool)>, Vec<(usize, Stretch)>, [f64; 2]) {
    let (all, rested_on, refused) = root_runs(parts, edges, outside_only);
    made.left_out.extend(refused);
    let z = fillet_legs(size, face);
    let stretches = supported_stretches(parts, &all, &rested_on, z, face, false, end, outside_only, false, made);
    (all, stretches, z)
}

fn supported_stretches(
    parts: &[&Body], all: &[(Vec<Line>, bool)], rested_on: &[usize], z: [f64; 2],
    face: FilletFace, standard: bool, end: End, all_around: bool, display: bool, made: &mut ContactBeads,
) -> Vec<(usize, Stretch)> {
    let mut stretches = Vec::new();
    for (k, (run, closed)) in all.iter().enumerate() {
        let post = if all_around && *closed { upright(parts, run) } else { None };
        let limits = post.map(|up| rail_transfers(parts, run, *closed, up, z[0])).unwrap_or_default();
        let datum = if display { post.and_then(|up| post_datum(run, up)) } else { None };
        // Permit a wide transition on a supported open branch only when
        // it actually continues a sized fillet. Never start one on a
        // wholly over-limit edge or change the sizing path.
        let wraps = all_around && (*closed || (display && run.iter().any(|line| {
            line.at.iter().any(|&(p, t)| node(parts, line, rested_on, p, t, 0.0, None).legs.is_ok())
        })));
        stretches.extend(lay(parts, rested_on, (&run[..], *closed, wraps, post, &limits, datum), z, face, standard, end, made).into_iter().map(|s| (k, s)));
    }
    // a piece shorter than four legs beside a longer bead of the same weld (between the gaps of
    // its run, or a run of its own): a lump, not a weld
    let shortest = MIN_RUN_LEGS * z[0].max(z[1]);
    let any_whole = stretches.iter().any(|(_, s)| s.long >= shortest);
    stretches.retain(|(_, s)| {
        let keep = !any_whole || s.long >= shortest;
        if !keep {
            let ([a, b], long) = (s.ends, s.long);
            made.left_out.push(format!("the bead from {a:.2?} to {b:.2?}: {long:.1} long, under four times its size (AWS D1.1:2000 2.4.2.3)"));
        }
        keep
    });
    stretches
}

/// The fillet beads along `edges` among `parts`, each stretch lofted through its sections
/// ([`planned`]). Each bead's ends are shaped as `end` ([`shape_ends`]); a run round to its own
/// start has none. `Err` with the first reason only when nothing is made, for the other builders
/// to try.
pub fn contact_fillets(parts: &[&Body], edges: &[ContactEdge], size: FilletSize, face: FilletFace, outside_only: bool, end: End) -> Result<ContactBeads, Why> {
    let _span = solidcraft_profile::span("weld", "contact_fillets");
    let mut made = ContactBeads { share: 1.0, ..ContactBeads::default() };
    let (_, stretches, z) = planned(parts, edges, size, face, outside_only, end, &mut made);
    let reach = z[0].max(z[1]);
    for (_, s) in &stretches {
        for (planes, tris) in &s.lofts {
            loft(planes, tris, reach, &mut made);
        }
    }
    if made.beads.is_empty() {
        return Err(made.left_out.first().cloned().unwrap_or_else(|| "no edges".into()));
    }
    Ok(made)
}

// The outer wall of a coped tube. Only use this constraint when the
// complete run is on one outward-facing cylinder, never on a bore or
// a free-standing cylindrical extension of a different member.
#[derive(Clone, Copy, PartialEq)]
struct BraceWall {
    origin: Vec3,
    axis: Vec3,
    radius: f64,
}

impl BraceWall {
    fn at_face(body: &Body, face: usize) -> Option<Self> {
        let solidcraft_kernel::FaceSurface::Cylinder { origin, axis, radius } =
            solidcraft_kernel::face_surface(body, face)? else { return None };
        Some(Self { origin, axis: axis.vec(), radius })
    }

    fn encloses(self, other: Self) -> bool {
        self.radius > other.radius + ON_FACE && self.axis.cross(other.axis).len() < 1e-8
            && self.radial(other.origin).len() <= ON_FACE
    }

    fn from_run(parts: &[&Body], run: &[Line]) -> Option<Self> {
        let first = run.first()?;
        let body = *parts.get(first.rest)?;
        let wall = Self::at_face(body, first.wall)?;
        for line in run {
            if line.rest != first.rest || line.at.iter().any(|&(p, _)|
                (wall.radial(p.into()).len() - wall.radius).abs() > ON_FACE) { return None; }
            let n = normal(body, line.wall, line.out.0)?;
            if wall.radial(line.out.0.into()).dot(Vec3::from(n)) <= 0.0 { return None; }
        }
        Some(wall)
    }

    fn radial(self, p: Vec3) -> Vec3 {
        let v = p-self.origin;
        v-self.axis*v.dot(self.axis)
    }

    fn outside(self, p: Vec3) -> Result<Vec3, Why> {
        let v = self.radial(p);
        let r = v.len();
        if r >= self.radius { return Ok(p); }
        if r <= ON_FACE { return Err("brace section crosses the tube axis".into()); }
        Ok(p+v*((self.radius-r)/r))
    }

    // Minimize squared radial distance over the entire edge. Looking
    // only at the two ends misses the sagitta of every cylinder chord.
    fn penetration(self, a: Vec3, b: Vec3) -> f64 {
        let p = self.radial(a);
        let d = self.radial(b)-p;
        let t = if d.dot(d) > 0.0 { (-p.dot(d)/d.dot(d)).clamp(0.0,1.0) } else { 0.0 };
        self.radius-(p+d*t).len()
    }

}

// A planar wrap and the inscribed bore prism can be intersected without
// asking the Boolean kernel to match two independently traced curves.
// Each split edge has one vertex shared by its two faces and the cap.
struct BoreClip {
    points: Vec<Vec3>,
    faces: Vec<BoreFace>,
}

// Keep all loops from one plane together until the last cut. A hole
// can open into a notch and an outline can separate into two islands.
struct BoreFace {
    normal: Vec3,
    loops: Vec<Vec<usize>>,
}

impl BoreFace {
    // Drop the dominant normal coordinate for a nonsingular projection.
    // Each closed section is simple and disjoint from the other rings,
    // so one vertex establishes containment. The solid check follows.
    fn encloses(&self, points: &[Vec3], ring: &[usize], p: Vec3) -> bool {
        let n = self.normal;
        let project = |q: Vec3| {
            let d = q-p;
            if n.x.abs() >= n.y.abs() && n.x.abs() >= n.z.abs() {
                (d.y,d.z)
            } else if n.y.abs() >= n.z.abs() {
                (d.z,d.x)
            } else {
                (d.x,d.y)
            }
        };
        let mut inside = false;
        let (mut x,mut y) = project(points[ring[ring.len()-1]]);
        for &id in ring {
            let (u,v) = project(points[id]);
            if (y>0.0) != (v>0.0) && x-y*(u-x)/(v-y)>0.0 {
                inside = !inside;
            }
            (x,y) = (u,v);
        }
        inside
    }

    fn append_faces(&self, points: &[Vec3], faces: &mut Vec<FaceSpec>) -> Result<(),Why> {
        let edges = |ring: &[usize]| {
            ring.iter().zip(ring.iter().cycle().skip(1)).map(|(&a,&b)| {
                EdgeSpec::Line { a:points[a], b:points[b] }
            }).collect::<Vec<_>>()
        };
        if self.loops.len()==1 {
            let ring = &self.loops[0];
            if BoreClip::area(points,ring).dot(self.normal)<=0.0 {
                return Err(format!("invalid single bore outline near {:.6?}, {} edges",points[ring[0]],ring.len()));
            }
            faces.push(FaceSpec { loops:vec![edges(ring)], surface:SurfSpec::Plane, probe:None });
            return Ok(());
        }
        // The immediate enclosing ring must have opposite orientation.
        // An island within a hole gets its own face.
        let areas: Vec<_> = self.loops.iter().map(|r| BoreClip::area(points,r).dot(self.normal)).collect();
        let mut holes = vec![Vec::new(); self.loops.len()];
        for (i,ring) in self.loops.iter().enumerate() {
            let p = points[ring[0]];
            let parent = (0..self.loops.len()).filter(|&j| {
                areas[j].abs()>areas[i].abs() && self.encloses(points,&self.loops[j],p)
            }).min_by(|&a,&b| areas[a].abs().total_cmp(&areas[b].abs()));
            match parent {
                Some(j) if areas[i]<0.0 && areas[j]>0.0 => holes[j].push(i),
                _ if areas[i]>0.0 && parent.is_none_or(|j| areas[j]<0.0) => {}
                _ => return Err(format!("invalid bore nesting at {p:.6?}, loop {i}, parent {parent:?}, signed double areas {areas:?}")),
            }
        }
        for (i,ring) in self.loops.iter().enumerate() {
            if areas[i]<0.0 { continue; }
            let mut loops = vec![edges(ring)];
            loops.extend(holes[i].iter().map(|&j| edges(&self.loops[j])));
            faces.push(FaceSpec { loops, surface:SurfSpec::Plane, probe:None });
        }
        Ok(())
    }
}

impl BoreClip {
    fn area(points: &[Vec3], ring: &[usize]) -> Vec3 {
        let origin = points[ring[0]];
        ring.windows(2).fold(Vec3::ZERO, |sum, edge| {
            sum + (points[edge[0]]-origin).cross(points[edge[1]]-origin)
        })
    }

    fn read(body: &Body) -> Result<Self, Why> {
        let top = body.topology();
        let points = (0..top.vertex_count()).map(|i| body.vertex_point(i).ok_or("missing wrap vertex"))
            .collect::<Result<Vec<_>,_>>()?;
        if !(0..body.edge_count()).all(|i| body.edge_curve(i).is_some_and(|c| matches!(c.kind(),EdgeCurveKind::Line))) {
            return Err("bore clip requires straight edges".into());
        }
        let mut faces = Vec::new();
        for i in 0..body.face_count() {
            let Some(solidcraft_kernel::FaceSurface::Plane { normal,.. }) = solidcraft_kernel::face_surface(body,i)
                else { return Err("bore clip requires planar faces".into()) };
            let normal = normal.vec();
            let mut loops = Vec::new();
            let mut largest = 0.0_f64;
            for edges in top.face_edge_loops(i).ok_or("missing wrap boundary")? {
                let mut ring = Vec::new();
                for (edge,forward) in edges {
                    let [a,b] = top.edge_vertices(edge as usize).ok_or("missing wrap edge")?;
                    ring.push((if forward { a } else { b }) as usize);
                }
                if ring.len()<3 { return Err("short wrap boundary".into()); }
                let area = Self::area(&points,&ring).dot(normal);
                if area.abs() > largest.abs() { largest = area; }
                loops.push(ring);
            }
            if largest == 0.0 { return Err("empty wrap face".into()); }
            if largest < 0.0 {
                for ring in &mut loops { ring.reverse(); }
            }
            faces.push(BoreFace { normal, loops });
        }
        Ok(Self { points, faces })
    }

    fn rings(edges: Vec<(usize,usize)>) -> Result<Vec<Vec<usize>>,Why> {
        let mut next = std::collections::BTreeMap::new();
        for (a,b) in edges {
            if a!=b && next.insert(a,b).is_some() { return Err("branched bore section".into()); }
        }
        let mut rings = Vec::new();
        while let Some((&start,_)) = next.first_key_value() {
            let mut ring = Vec::new();
            let mut v = start;
            loop {
                ring.push(v);
                v = next.remove(&v).ok_or("open bore section")?;
                if v == start { break; }
            }
            if ring.len()<3 { return Err("collapsed bore section".into()); }
            rings.push(ring);
        }
        Ok(rings)
    }

    fn clip(&mut self, origin: Vec3, normal: Vec3) -> Result<(),Why> {
        let distance: Vec<_> = self.points.iter().map(|&p| (p-origin).dot(normal)).collect();
        let mut splits = std::collections::HashMap::new();
        let mut kept = Vec::new();
        let mut cap = Vec::new();
        for face in self.faces.drain(..) {
            if face.loops.iter().flatten().all(|&i| distance[i]<=0.0) { kept.push(face); continue; }
            if face.loops.iter().flatten().all(|&i| distance[i]>=0.0) { continue; }
            let mut edges = Vec::new();
            let mut cuts = Vec::new();
            for (&a,&b) in face.loops.iter().flat_map(|ring| ring.iter().zip(ring.iter().cycle().skip(1))) {
                let (da,db) = (distance[a],distance[b]);
                if da<=0.0 && db<=0.0 { edges.push((a,b)); continue; }
                if da>0.0 && db>0.0 { continue; }
                let v = *splits.entry((a.min(b),a.max(b))).or_insert_with(|| {
                    if da==0.0 { return a; }
                    if db==0.0 { return b; }
                    let p = self.points[a]+(self.points[b]-self.points[a])*(da/(da-db));
                    self.points.push(p);
                    self.points.len()-1
                });
                let exiting = da<=0.0;
                edges.push(if exiting { (a,v) } else { (v,b) });
                cuts.push((v,exiting));
            }
            // Pair hits across ALL loops, so no edge bridges a void.
            let line = face.normal.cross(normal);
            let position = |id: usize| (self.points[id]-origin).dot(line);
            cuts.sort_by(|a,b| position(a.0).total_cmp(&position(b.0)));
            if cuts.len()%2!=0 { return Err("unpaired bore intersection".into()); }
            for pair in cuts.chunks_exact(2) {
                let [(a,out),(b,other)] = [pair[0],pair[1]];
                if a==b { continue; }
                if out==other { return Err("inconsistent bore crossing".into()); }
                let (from,to) = if out { (a,b) } else { (b,a) };
                edges.push((from,to));
                cap.push((to,from));
            }
            let loops = Self::rings(edges)?;
            if !loops.is_empty() { kept.push(BoreFace { normal:face.normal, loops }); }
        }
        if !cap.is_empty() {
            kept.push(BoreFace { normal, loops:Self::rings(cap)? });
        }
        self.faces = kept;
        Ok(())
    }

    fn intersect(bead: &Body, prism: &Body) -> Result<Option<Body>,Why> {
        let mut clip = Self::read(bead)?;
        for i in 0..prism.face_count() {
            let Some(solidcraft_kernel::FaceSurface::Plane { point,normal }) = solidcraft_kernel::face_surface(prism,i)
                else { return Err("expected planar bore tool".into()) };
            clip.clip(point,normal.vec()).map_err(|why| format!("prism face {i} at {point:.5?}: {why}"))?;
            if clip.faces.is_empty() { return Ok(None); }
        }
        let mut faces = Vec::new();
        for face in &clip.faces {
            face.append_faces(&clip.points, &mut faces)?;
        }
        if std::env::var_os("PG_FRAME_TRACE").is_some() {
            let holes: usize = faces.iter().map(|f| f.loops.len()-1).sum();
            eprintln!("FRAME bore sewing {} faces with {holes} holes",faces.len());
        }
        let (body,_) = sew_touching_traced(&faces).map_err(|e| format!("sewing bore: {e}"))?;
        check_kept(&body).map_err(|e| format!("checking bore: {e}"))?;
        Ok(Some(body))
    }
}

// Where a coped tube seats on both sides of another seam, the cutter's
// end faces coincide with the two backs of the bead. Use only its two
// cylindrical skins through the crossing. Never fill the bore, or infer
// a tube from the rolled corner of a rectangular rail.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct CrossingTube {
    outer: BraceWall,
    inner: f64,
}

impl CrossingTube {
    pub(crate) fn at_rim(stock: &Body, rim: &[Root]) -> Option<Self> {
        let first = rim.first()?;
        let outer = BraceWall::at_face(stock, first.wall)?;
        let mut turn = 0.0;
        for root in rim {
            let p = root.out.0;
            let n = Vec3::from(normal(stock,root.wall,p)?);
            if outer.radial(p.into()).dot(n) < outer.radius - ON_FACE { return None; }
            let curve = stock.edge_curve(root.edge)?;
            let mut path = stations(&curve)?;
            if !close(path.first()?.0, root.start) { path.reverse(); }
            for pair in path.windows(2) {
                let [a,b] = [0,1].map(|i| outer.radial(pair[i].0.into()));
                if (a.len()-outer.radius).abs() > ON_FACE || (b.len()-outer.radius).abs() > ON_FACE {
                    return None;
                }
                turn += a.cross(b).dot(outer.axis).atan2(a.dot(b));
            }
        }
        if (turn.abs()-std::f64::consts::TAU).abs() > TOUCH / outer.radius { return None; }
        let inner = (0..stock.face_count()).filter_map(|face| {
            let wall = BraceWall::at_face(stock,face)?;
            if !outer.encloses(wall) { return None; }
            let inward = stock.topology().face_edge_loops(face).into_iter().flatten().flatten().any(|(e,_)| {
                let Some(curve) = stock.edge_curve(e as usize) else { return false };
                let [a,b] = curve.interval();
                let Some(p) = curve.point((a+b)*0.5) else { return false };
                normal(stock,face,arr(p)).is_some_and(|n| wall.radial(p).dot(Vec3::from(n)) < 0.0)
            });
            inward.then_some(wall.radius)
        }).max_by(f64::total_cmp)?;
        Some(Self { outer, inner })
    }

    fn depth(self, p: Vec3) -> f64 {
        let r = self.outer.radial(p).len();
        (self.outer.radius-r).min(r-self.inner)
    }

    // Keep the entire cylinder wall inside a prismatic cutting tool.
    // The outer polygon is tangent, the bore polygon inscribed. Both
    // errors are bounded by half the existing contact error budget.
    // This is a closed B-rep fallback for a failed curved intersection.
    fn faceted_tool(self, origin: Vec3, half: f64, skin: Option<BoolOp>) -> Result<Body, Why> {
        let axis = self.outer.axis;
        let seed = if axis.x.abs()<0.8 { Vec3::new(1.0,0.0,0.0) } else { Vec3::new(0.0,1.0,0.0) };
        let x = axis.cross(seed).normalized().ok_or("missing tube frame")?;
        let plane = Plane { origin, x, y:axis.cross(x) };
        let mut count = 16;
        let radius = self.outer.radius;
        let outer = loop {
            let r = radius/(std::f64::consts::PI/f64::from(count)).cos();
            if r-radius <= DIP*0.5 { break r; }
            if count >= 1024 { return Err("tube exceeds polygon error budget".into()); }
            count *= 2;
        };
        let ring = |r:f64, sign:f64| {
            let points: Vec<_> = (0..count).map(|k| {
                let angle = sign*std::f64::consts::TAU*(f64::from(k)+0.5)/f64::from(count);
                Vec2::new(r*angle.cos(),r*angle.sin())
            }).collect();
            Loop2::polygon(&points)
        };
        let region = match skin {
            Some(BoolOp::Cut) => Region2 { outer:ring(outer,1.0), holes:vec![] },
            Some(BoolOp::Intersect) => Region2 { outer:ring(self.inner,1.0), holes:vec![] },
            Some(_) => return Err("unsupported tube trim".into()),
            None => Region2 { outer:ring(outer,1.0), holes:vec![ring(self.inner,-1.0)] },
        };
        let mut bodies = solidcraft_kernel::extrude(&plane,&[region],-half,half).map_err(|e| e.to_string())?;
        if bodies.len()!=1 { return Err("invalid prismatic tube tool".into()); }
        bodies.pop().ok_or_else(|| "empty tube tool".into())
    }

    // For an uninterrupted wall the two retained regions are disjoint:
    // bead outside the outer cylinder, and bead inside the bore. Both
    // operations read the original bead. An empty result on either side
    // is legitimate only when that side has no surviving material.
    fn separate_skins(self, bead: &Body, origin: Vec3, half: f64,
        outer: &Body, bore: &Body) -> Result<(Option<Body>,Vec<Body>), Why> {
        let trim = |tool: &Body, op: BoolOp, label: &str| -> Result<(Option<Body>,Body), Why> {
            match boolean(bead,tool,op) {
                Ok(body) => Ok((body,tool.clone())),
                Err(error) => {
                    if std::env::var_os("PG_FRAME_TRACE").is_some() {
                        eprintln!("FRAME {label} failed, trying planar faces: {error}");
                    }
                    let prism = self.faceted_tool(origin,half,Some(op))?;
                    if op == BoolOp::Intersect {
                        match BoreClip::intersect(bead,&prism) {
                            Ok(body) => {
                                if std::env::var_os("PG_FRAME_TRACE").is_some() {
                                    eprintln!("FRAME bore clipped by shared edges");
                                }
                                return Ok((body,prism));
                            }
                            Err(e) if std::env::var_os("PG_FRAME_TRACE").is_some() => {
                                eprintln!("FRAME bore clip rejected: {e}");
                            }
                            Err(_) => {}
                        }
                    }
                    let body = boolean(bead,&prism,op).map_err(|e| format!("{label}: {e}"))?;
                    Ok((body,prism))
                }
            }
        };
        let (outside,outer_tool) = trim(outer,BoolOp::Cut,"outer tube cut")?;
        let (inside,bore_tool) = trim(bore,BoolOp::Intersect,"tube bore intersection")?;
        if outside.is_none() || inside.is_none() {
            for p in crate::weld_build::boundary_points(bead) {
                let r = self.outer.radial(p).len();
                if (outside.is_none() && r > self.outer.radius+DIP)
                    || (inside.is_none() && r < self.inner-DIP) {
                    return Err(format!("tube trim lost material at {p:.5?}"));
                }
            }
        }
        let kept = match (outside,inside) {
            (Some(a),Some(b)) => {
                let joined = solidcraft_kernel::join_apart(&[a,b]).map_err(|e| e.to_string())?;
                Some(joined.ok_or("could not assemble separated tube regions")?)
            }
            (a,b) => a.or(b),
        };
        Ok((kept,vec![outer_tool,bore_tool]))
    }

    // The error budget around an ideal cylinder also contains original
    // bead vertices and edge midpoints. A disputed sample only belongs to
    // a cut if it lies on a tool actually used, including the planar bore.
    fn check_cut_points(self, points: &[Vec3], stock: &Body, tools: &[Body]) -> Result<(),Why> {
        let seated = stock.points_within_faces(points,DIP).map_err(|e| e.to_string())?;
        let disputed: Vec<_> = points.iter().copied().zip(seated)
            .filter_map(|(p,near)| (!near).then_some(p)).collect();
        for tool in tools {
            let on_tool = tool.points_within_faces(&disputed,ON_FACE).map_err(|e| e.to_string())?;
            if let Some(i) = on_tool.iter().position(|&near| near) {
                let p = disputed[i];
                let gap = stock.nearest_face(p).map(|(d,_)| d);
                return Err(format!("cut edge misses actual tube at {p:.6?}, stock gap {gap:.6?}, wall depth {:.6}",self.depth(p)));
            }
        }
        Ok(())
    }

    pub(crate) fn cut(self, bead: &Body, stock: &Body, seats: &[Self]) -> Result<Body, Why> {
        let wall = self.outer;
        let bounds = bead.exact_bounds().map_err(|e| e.to_string())?;
        let centre = (bounds.min+bounds.max)*0.5;
        let origin = centre-wall.radial(centre);
        // Both caps lie strictly beyond the bounding sphere. The bore
        // tool runs past both caps to avoid a second coincident cut.
        let half = (bounds.max-bounds.min).len()*0.5 + wall.radius;
        let cylinder = |r: f64, h: f64| solidcraft_kernel::cylinder(origin-wall.axis*h,wall.axis,r,2.0*h)
            .map_err(|e| e.to_string());
        // Check the removal against the real cope before the Boolean.
        // A bead left inside a previous tube's bore is on the other
        // side of that cope. Only protect it for a proven seating tube.
        let mut guards = Vec::new();
        let removed: Vec<_> = crate::weld_build::boundary_points(bead).filter(|&p| self.depth(p)>DIP).collect();
        for batch in removed.chunks(2048) {
            let classes = stock.classify_points(batch).map_err(|e| e.to_string())?;
            let outside: Vec<_> = batch.iter().copied().zip(classes)
                .filter_map(|(p,class)| (class != PointClass::Inside).then_some(p)).collect();
            let seated = stock.points_within_faces(&outside,DIP).map_err(|e| e.to_string())?;
            for (p,near) in outside.into_iter().zip(seated) {
                if !near {
                    let Some(&seat) = seats.iter().find(|s| s.outer.radial(p).len() <= s.inner+DIP) else {
                        return Err(format!("extension runs beyond stock at {p:.5?}"));
                    };
                    if !guards.contains(&seat) {
                        if std::env::var_os("PG_FRAME_TRACE").is_some() {
                            eprintln!("FRAME protected bore at {p:.5?}");
                        }
                        guards.push(seat);
                    }
                }
            }
        }
        // Terminate the tool in the middle of the already cleared wall.
        // Neither the inner nor the outer skin can coincide with this cut.
        let mid = |seat: &Self| 0.5*(seat.outer.radius+seat.inner);
        let apply = |mut sleeve: Body| -> Result<(Option<Body>,Vec<Body>),Why> {
            for seat in &guards {
                let seat_origin = centre-seat.outer.radial(centre);
                let axis = seat.outer.axis;
                // Clear the whole tool as well as the bead, even for
                // nearly parallel axes with offset centres.
                let span = half+(origin-seat_origin).len()+2.0*wall.radius;
                let shield = solidcraft_kernel::cylinder(seat_origin-axis*span,axis,mid(seat),2.0*span)
                    .map_err(|e| e.to_string())?;
                sleeve = boolean(&sleeve,&shield,BoolOp::Cut)
                    .map_err(|e| e.to_string())?.ok_or("cope consumes tube tool")?;
            }
            let body = boolean(bead,&sleeve,BoolOp::Cut).map_err(|e| e.to_string())?;
            Ok((body,vec![sleeve]))
        };
        let outer = cylinder(wall.radius,half)?;
        let bore = cylinder(self.inner,half+wall.radius)?;
        let sleeve = boolean(&outer,&bore,BoolOp::Cut)
            .map_err(|e| e.to_string())?.ok_or("empty tube wall")?;
        let (trimmed,tools) = match apply(sleeve) {
            Ok(result) => result,
            Err(error) if guards.is_empty() => {
                if std::env::var_os("PG_FRAME_TRACE").is_some() {
                    eprintln!("FRAME separating outer and bore cuts: {error}");
                }
                self.separate_skins(bead,origin,half,&outer,&bore)?
            }
            Err(error) => {
                if std::env::var_os("PG_FRAME_TRACE").is_some() {
                    eprintln!("FRAME tube intersection failed, trying bounded planar faces: {error}");
                }
                apply(self.faceted_tool(origin,half,None)?)?
            }
        };
        let trimmed = trimmed.ok_or("tube wall consumes branch")?;
        // Check both the new sleeve edges and any unexpected contact
        // with a guard against the original, trimmed member.
        let rim: Vec<_> = crate::weld_build::boundary_points(&trimmed).filter(|&p| {
            let d = self.depth(p);
            let on_wall = d.abs() <= DIP || (d > DIP && guards.iter().any(|s| (s.outer.radial(p).len()-mid(s)).abs() <= ON_FACE));
            on_wall && !guards.iter().any(|s| s.outer.radial(p).len() < mid(s)-ON_FACE)
        }).collect();
        self.check_cut_points(&rim,stock,&tools)?;
        Ok(trimmed)
    }
}

// The brace can simultaneously touch a post and several rail shoulders.
// Correct a support only over its trimmed face. Extending an entire rail
// cylinder would round off the adjacent flat or cross a mitre.
struct FlatSeat<'a> {
    body: &'a Body,
    face: usize,
    point: Vec3,
    normal: Vec3,
    bounds: [Vec3; 2],
}

impl<'a> FlatSeat<'a> {
    fn new(body: &'a Body, face: usize, point: Vec3, normal: Vec3) -> Option<Self> {
        let b = body.exact_bounds().ok()?;
        Some(Self { body, face, point, normal, bounds: [b.min, b.max] })
    }

    fn depth(&self, p: Vec3) -> f64 {
        (self.point-p).dot(self.normal)
    }

    fn correction(&self, p: Vec3) -> Result<Option<Vec3>, Why> {
        let d = self.depth(p);
        let [lo, hi] = self.bounds;
        if d <= ON_FACE || p.x < lo.x || p.y < lo.y || p.z < lo.z
            || p.x > hi.x || p.y > hi.y || p.z > hi.z { return Ok(None); }
        let foot = p+self.normal*d;
        // The infinite plane extends across the roll and past the mitre.
        // Only move the point when the actual trimmed face carries it
        // and no other skin (including the bore) lies closer.
        if self.body.point_lies_on_face(self.face,foot,ON_FACE).map_err(|e| e.to_string())?.is_none()
            || self.body.face_within(p,d-ON_FACE).map_err(|e| e.to_string())?.is_some() {
            return Ok(None);
        }
        Ok(Some(foot))
    }
}

// A joint already runs up to two branches in parallel. Split the core
// budget between them and cap the number of simultaneous kernel copies.
pub(crate) fn contact_workers() -> usize {
    std::thread::available_parallelism().map_or(1, |n| (n.get()/2).clamp(1, 8))
}

#[derive(Default)]
struct Refinement {
    gaps: std::collections::HashMap<[[u64;3];2], f64>,
    midpoints: std::collections::HashMap<[[u64;3];2], Vec3>,
}

impl Refinement {
    fn key(a: Vec3, b: Vec3) -> [[u64;3];2] {
        let mut key = [arr(a).map(f64::to_bits), arr(b).map(f64::to_bits)];
        if key[0] > key[1] { key.swap(0,1); }
        key
    }
}

struct WrapStock<'a> {
    brace: Option<BraceWall>,
    supports: Vec<(BraceWall, &'a Body, usize)>,
    flats: Vec<FlatSeat<'a>>,
}

impl<'a> WrapStock<'a> {
    fn from_run(parts: &[&'a Body], run: &[Line]) -> Option<Self> {
        let brace = BraceWall::from_run(parts, run);
        let mut supports = Vec::new();
        let mut flats = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for line in run {
            // A coped plate or web can change wall faces during a
            // run. Constrain those individual faces by their trims.
            if brace.is_none() && !seen.contains(&(line.rest,line.wall)) {
                let owner = *parts.get(line.rest)?;
                if let Some(solidcraft_kernel::FaceSurface::Plane { point, normal }) =
                    solidcraft_kernel::face_surface(owner,line.wall) {
                    flats.push(FlatSeat::new(owner,line.wall,point,normal.vec())?);
                    seen.insert((line.rest,line.wall));
                } else if let Some(wall) = BraceWall::at_face(owner,line.wall)
                    && let Some(n) = normal(owner,line.wall,line.out.0)
                    && wall.radial(line.out.0.into()).dot(Vec3::from(n)) > 0.0 {
                    supports.push((wall,owner,line.wall));
                    seen.insert((line.rest,line.wall));
                }
            }
            let body = *parts.get(line.below)?;
            for &(p, _) in &line.at {
                let mut ids = vec![line.support_face];
                if let Some((_, f)) = body.face_and_dist_at(p.into(), TOUCH) { ids.push(f); }
                for face in ids {
                    if seen.contains(&(line.below,face)) { continue; }
                    let Some(surface) = solidcraft_kernel::face_surface(body,face) else { continue };
                    if let solidcraft_kernel::FaceSurface::Plane { point, normal } = surface {
                        if let Some(flat) = FlatSeat::new(body,face,point,normal.vec()) {
                            seen.insert((line.below,face));
                            flats.push(flat);
                        }
                        continue;
                    }
                    let Some(wall) = BraceWall::at_face(body,face) else { continue };
                    let radial = wall.radial(p.into());
                    if (radial.len()-wall.radius).abs() > TOUCH { continue; }
                    if let Some(n) = normal(body,face,p)
                        && radial.dot(Vec3::from(n)) > 0.0 && seen.insert((line.below,face)) {
                        supports.push((wall,body,face));
                    }
                }
            }
        }
        // A toe can cross the tangent edge before the root does. Include
        // the adjacent trimmed sheet even when no root station is on it.
        // Stop at sharp edges, and never grow the search around the tube.
        let carriers: Vec<_> = seen.iter().copied().collect();
        for (id, carrier) in carriers {
            let body = parts[id];
            let top = body.topology();
            for (edge, _) in top.face_edge_loops(carrier).into_iter().flatten().flatten() {
                let Some(pair) = top.edge_face_pair(edge as usize) else { continue };
                let Some(face) = pair.into_iter().map(|f| f as usize).find(|&f| f != carrier) else { continue };
                if seen.contains(&(id,face)) { continue; }
                let Some(curve) = body.edge_curve(edge as usize) else { continue };
                let [a,b] = curve.interval();
                let Some(p) = curve.point((a+b)*0.5) else { continue };
                let (Some(n), Some(m)) = (normal(body, carrier, arr(p)), normal(body, face, arr(p))) else { continue };
                if dot(n,m) < SMOOTH_SEAM { continue; }
                if let Some(wall) = BraceWall::at_face(body,face) {
                    if wall.radial(p).dot(Vec3::from(m)) <= 0.0 { continue; }
                    supports.push((wall,body,face));
                } else if body.planar_face(face).is_some()
                    && let Some(flat) = FlatSeat::new(body,face,p,m.into()) {
                    flats.push(flat);
                } else { continue; }
                seen.insert((id,face));
            }
        }
        (brace.is_some() || !supports.is_empty()).then_some(Self { brace, supports, flats })
    }

    fn active(wall: BraceWall, body: &Body, face: usize, p: Vec3) -> Result<bool, Why> {
        let v = wall.radial(p);
        if v.len() <= ON_FACE || v.len() >= wall.radius { return Ok(false); }
        let q = wall.outside(p)?;
        Ok(body.point_lies_on_face(face,q,ON_FACE).map_err(|e| e.to_string())?.is_some())
    }

    fn outside(&self, mut p: Vec3) -> Result<Vec3, Why> {
        // Recheck the brace after moving a shared root on a support.
        for _ in 0..32 {
            let start = p;
            if let Some(wall) = self.brace { p = wall.outside(p)?; }
            for &(wall, body, face) in &self.supports {
                if Self::active(wall,body,face,p)? { p = wall.outside(p)?; }
            }
            for flat in &self.flats {
                if let Some(foot) = flat.correction(p)? { p = foot; }
            }
            if (start-p).len() < ON_FACE && self.brace.is_none_or(|wall| wall.penetration(p,p)<ON_FACE) { return Ok(p); }
        }
        Err(format!("incompatible stock constraints near {p:.5?}"))
    }

    fn gap(&self, a: Vec3, b: Vec3) -> Result<f64, Why> {
        let mut gap = self.brace.map_or(0.0,|wall| wall.penetration(a,b));
        // A chord between two corrected points on a flat stays on it.
        // Across a trim, though, one end may lie beyond that face.
        for flat in &self.flats {
            let m = (a+b)*0.5;
            let depth = flat.depth(m);
            if depth > gap.max(DIP*0.5) && flat.correction(m)?.is_some() { gap = depth; }
        }
        for &(wall, body, face) in &self.supports {
            let depth = wall.penetration(a,b);
            if depth <= gap.max(DIP*0.5) { continue; }
            let p = wall.radial(a);
            let d = wall.radial(b)-p;
            let t = if d.dot(d) > 0.0 { (-p.dot(d)/d.dot(d)).clamp(0.0,1.0) } else { 0.5 };
            if Self::active(wall,body,face,a+(b-a)*t)? {
                gap = depth;
            } else {
                // The deepest point on the *infinite* cylinder can be
                // beyond the trim while the edge midpoint is on the roll.
                let m = (a+b)*0.5;
                let dip = wall.radius-wall.radial(m).len();
                if dip > gap.max(DIP*0.5) && Self::active(wall,body,face,m)? { gap = dip; }
            }
        }
        Ok(gap)
    }

    fn refine(&self, tri: [Vec3;3], depth: usize, out: &mut Vec<FaceSpec>,
        cache: &mut Refinement) -> Result<(), Why> {
        let [a,b,c] = tri;
        let mut measure = |a,b| -> Result<f64,Why> {
            let key = Refinement::key(a,b);
            if let Some(&v) = cache.gaps.get(&key) { return Ok(v); }
            let v = self.gap(a,b)?;
            cache.gaps.insert(key,v);
            Ok(v)
        };
        let gaps = [measure(a,b)?,measure(b,c)?,measure(c,a)?];
        let mut i = 0;
        for j in 1..3 { if gaps[j] > gaps[i] { i = j; } }
        if gaps[i] > DIP * 0.5 {
            if depth >= 20 { return Err(format!("brace contact did not converge near {:.5?}", tri[i])); }
            let (a,b,c) = (tri[i],tri[(i+1)%3],tri[(i+2)%3]);
            // Same split in either direction on the two incident faces.
            let key = Refinement::key(a,b);
            let m = if let Some(&m) = cache.midpoints.get(&key) { m } else {
                let m = self.outside((a+b)*0.5)?;
                cache.midpoints.insert(key,m);
                m
            };
            self.refine([a,m,c],depth+1,out,cache)?;
            return self.refine([m,b,c],depth+1,out,cache);
        }
        let [a,b,c] = tri;
        out.push(FaceSpec {
            loops: vec![vec![EdgeSpec::Line { a,b }, EdgeSpec::Line { a:b,b:c }, EdgeSpec::Line { a:c,b:a }]],
            surface: SurfSpec::Plane, probe: None,
        });
        Ok(())
    }

    fn conform(&self, faces: &[FaceSpec]) -> Result<Vec<FaceSpec>, Why> {
        let mut out = Vec::with_capacity(faces.len());
        let mut cache = Refinement::default();
        // Project unique vertices independently. Keep the face and edge
        // ordering stable for sewing regardless of worker completion order.
        let mut vertices = std::collections::HashMap::new();
        let mut points = Vec::new();
        let mut triangles = Vec::with_capacity(faces.len());
        for face in faces {
            let [EdgeSpec::Line { a, b }, EdgeSpec::Line { b:c, .. }, EdgeSpec::Line { .. }] =
                face.loops[0].as_slice() else { return Err("expected triangular brace patches".into()) };
            triangles.push([*a,*b,*c].map(|p| {
                *vertices.entry(arr(p).map(f64::to_bits)).or_insert_with(|| {
                    points.push(p);
                    points.len()-1
                })
            }));
        }
        let workers = if points.len()>=128 { contact_workers() } else { 1 };
        let projected = solidcraft_kernel::map_on_threads(&points, workers, |&p| self.outside(p));
        for (point,result) in points.iter_mut().zip(projected) {
            *point = result.ok_or("stock projection worker failed")??;
        }
        for indices in triangles {
            self.refine(indices.map(|i| points[i]),0,&mut out,&mut cache)?;
        }
        Ok(out)
    }
}

/// Sew the actual perimeter of the deposit. Consecutive spans share their
/// transverse edges, never a pair of coincident end faces. A ring has no caps.
/// The sections from region() are CCW when viewed along the direction of travel
/// towards the viewer. Keep the root and both toes at fixed column indices.
fn deposit(stretch: &Stretch, wall: Option<WrapStock<'_>>, log: &mut Vec<String>) -> Result<Body, Why> {
    if wall.is_some() {
        return deposit_with_guides(stretch, true, wall)
            .inspect(|_| log.push("stock-conforming contact wrap".into()));
    }
    deposit_with_guides(stretch, false, None).inspect(|_| log.push("cubic guides".into())).or_else(|original| {
        // The boundary of a ruled patch is its guide by construction,
        // yet inverse projection can fail on narrow, twisting patches.
        // Rebuild both the 3D edges and surfaces from a common chord fit.
        deposit_with_guides(stretch, true, None)
            .inspect(|_| log.push("adaptive planar spans after cubic rejection".into()))
            .map_err(|retry| format!("cubic guides: {}; chord guides: {}", compact_check(&original), compact_check(&retry)))
    })
}

fn compact_check(message: &str) -> String {
    message.lines().take(3).collect::<Vec<_>>().join(" ")
}

/// Sample a family of cubic rails at identical parameters. For a cubic
/// the linear interpolation error on an interval of length h is at most
/// h² max|C''| / 8. C'' is linear, so the two ends bound the entire span.
/// The same bound applies to every ruling between two sampled guides.
fn chord_guides(rails: &mut [EdgeSpec]) -> Result<(), Why> {
    let mut rows: Vec<&[Vec3]> = Vec::new();
    for rail in rails.iter() {
        let EdgeSpec::Chain { degree: 3, ctrl } = rail else { return Err("expected cubic guide".into()) };
        rows.push(ctrl.as_ref());
    }
    let n = rows.first().ok_or("no guide")?.len();
    if n < 4 || (n - 1) % 3 != 0 || rows.iter().any(|r| r.len() != n) {
        return Err("incompatible guide intervals".into());
    }
    let mut samples: Vec<Vec<Vec3>> = rows.iter().map(|r| vec![r[0]]).collect();
    for i in (0..n-1).step_by(3) {
        let bound = rows.iter().map(|r| {
            let a = r[i + 2] - r[i + 1] * 2.0 + r[i];
            let b = r[i + 3] - r[i + 2] * 2.0 + r[i + 1];
            6.0 * a.len().max(b.len())
        }).fold(0.0, f64::max);
        let count = (bound / (8.0 * DIP * 0.5)).sqrt().ceil().max(1.0);
        if !count.is_finite() || count > 256.0 { return Err("unbounded guide curvature".into()); }
        for (r, output) in rows.iter().zip(&mut samples) {
            for k in 1..=count as usize {
                let t = k as f64 / count;
                let u = 1.0 - t;
                output.push(r[i] * (u*u*u) + r[i+1] * (3.0*u*u*t) + r[i+2] * (3.0*u*t*t) + r[i+3] * (t*t*t));
            }
        }
    }
    for (rail, points) in rails.iter_mut().zip(samples) {
        *rail = EdgeSpec::Chain { degree: 1, ctrl: points.into() };
    }
    Ok(())
}

// The oriented area vector of a bilinear strip is affine in its two
// parameters. If its four corner values point into one open hemisphere,
// no interior ruling can reverse or collapse. The diagonal cross product
// is proportional to the area vector at the centre.
fn strip_forward(p: Vec3, q: Vec3, r: Vec3, s: Vec3) -> bool {
    let axis = (r-p).cross(s-q);
    [(q-p).cross(s-p), (q-p).cross(r-q), (r-s).cross(r-q), (r-s).cross(s-p)]
        .iter().all(|n| n.dot(axis) > 0.0)
}

fn folded_strip(a: &[Vec3], b: &[Vec3]) -> Option<usize> {
    if a.len() != b.len() || a.len() < 3 { return Some(0); }
    (0..a.len()).find(|&i| {
        let j = (i+1) % a.len();
        !strip_forward(a[i], a[j], b[j], b[i])
    })
}

struct WrapFit {
    tri: Tri,
    section: (Plane, Region2),
    row: Vec<Vec3>,
    share: f64,
}

// Minimize lost leg length around the entire cycle. A state represents
// one section, so the two intervals at a corner cannot choose different
// toes. Rotate to a station with few choices to bound the outer loop.
fn wrap_path(options: &[Vec<WrapFit>], closed: bool) -> Result<Vec<usize>, usize> {
    let n = options.len();
    if n < 2 { return Err(0); }
    let start = if closed { (0..n).min_by_key(|&i| options[i].len()).ok_or(0_usize)? } else { 0 };
    let steps = if closed { n } else { n-1 };
    let mut best = f64::INFINITY;
    let mut answer = Vec::new();
    let mut furthest = 0;
    for seed in 0..options[start].len() {
        let mut cost = vec![f64::INFINITY; options[start].len()];
        cost[seed] = if closed { 0.0 } else { (1.0-options[start][seed].share).powi(2) };
        let mut back = Vec::new();
        for step in 1..=steps {
            let i = (start+step-1)%n;
            let j = (i+1)%n;
            let mut next = vec![f64::INFINITY; options[j].len()];
            let mut prev = vec![0; next.len()];
            for (to, b) in options[j].iter().enumerate() {
                if j == start && to != seed { continue; }
                for (from, a) in options[i].iter().enumerate() {
                    let loss = cost[from] + (1.0-b.share).powi(2) + (a.share-b.share).powi(2);
                    if loss < next[to] && folded_strip(&a.row, &b.row).is_none() {
                        next[to] = loss;
                        prev[to] = from;
                    }
                }
            }
            if next.iter().all(|v| !v.is_finite()) { break; }
            back.push(prev);
            cost = next;
        }
        furthest = furthest.max(back.len());
        if back.len() != steps { continue; }
        let last = if closed { seed } else {
            (0..cost.len()).min_by(|&a,&b| cost[a].total_cmp(&cost[b])).ok_or(n-2)?
        };
        if cost[last] < best {
            best = cost[last];
            answer = vec![0; n];
            let mut choice = last;
            answer[(start+steps)%n] = last;
            for step in (0..steps).rev() {
                choice = back[step][choice];
                answer[(start+step)%n] = choice;
            }
        }
    }
    if answer.is_empty() { Err((start+furthest)%n) } else { Ok(answer) }
}

fn fit_wrap_path(stretch: &mut Stretch, refit: &RefitEnd<'_>, made: &mut ContactBeads) -> Result<(), Why> {
    // Choose once across all spans before checking folds. Smaller
    // crowns need fewer strips. Keep the same columns during refitting
    // and sewing, reserving half the error budget for the guide.
    let mut pieces = 4;
    for (sections,_) in &stretch.lofts {
        for (_,region) in sections {
            for segment in &region.outer.segs {
                if let Seg2::Arc { radius,sweep,.. } = *segment {
                    while pieces<24 && radius*(1.0-(0.5*sweep/f64::from(pieces)).cos())>DIP*0.5 {
                        pieces+=2;
                    }
                }
            }
        }
    }
    stretch.arc_pieces = pieces;
    let mut options: Vec<Vec<WrapFit>> = Vec::new();
    let mut slots = Vec::new();
    for (sections, tris) in &stretch.lofts {
        if sections.len() != tris.len() { return Err("unpaired contact sections".into()); }
        for (section, tri) in sections.iter().zip(tris) {
            if options.last().is_none_or(|o| o[0].tri.p != tri.p) {
                let row = contact_row(&section.0, &section.1, false,pieces)?;
                options.push(vec![WrapFit { tri: tri.clone(), section: section.clone(), row, share: 1.0 }]);
            }
            slots.push(options.len()-1);
        }
    }
    if stretch.closed {
        if options.len() < 4 || options[0][0].tri.p != options[options.len()-1][0].tri.p {
            return Err("missing closing section on brace".into());
        }
        options.pop();
    }
    let n = options.len();
    if n<2 { return Err("missing contact sections".into()); }
    let mut expanded = vec![false; n];
    let mut pending = Vec::new();
    let steps = if stretch.closed { n } else { n-1 };
    for i in 0..steps {
        let j = (i+1)%n;
        if let Some(strip) = folded_strip(&options[i][0].row, &options[j][0].row) {
            if pending.is_empty() && std::env::var_os("PG_FRAME_TRACE").is_some() {
                eprintln!("FRAME fold before guides strip {strip}, root {:.4?} to {:.4?}", options[i][0].tri.p, options[j][0].tri.p);
            }
            pending.extend([i,j]);
        }
    }
    if pending.is_empty() { return Ok(()); }
    let chosen = loop {
        for i in pending.drain(..) {
            if std::mem::replace(&mut expanded[i], true) { continue; }
            let original = options[i][0].tri.clone();
            for step in (1..10).rev() {
                let share = f64::from(step)/10.0;
                if let Some((section, tri)) = refit(&original, share)
                    && tri.p == original.p && tri.turn == original.turn
                    && let Ok(row) = contact_row(&section.0, &section.1, false,pieces)
                    && row.len() == options[i][0].row.len()
                {
                    options[i].push(WrapFit { tri, section, row, share });
                }
            }
        }
        match wrap_path(&options,stretch.closed) {
            Ok(path) => break path,
            Err(i) => {
                let j = (i+1)%n;
                pending.extend([i,j].into_iter().filter(|&k| !expanded[k]));
                if pending.is_empty() && !options[i].iter().any(|a| options[j].iter().any(|b| folded_strip(&a.row, &b.row).is_none())) {
                    return Err(format!("no compatible sections at {:.4?} to {:.4?}, first strip {:?}",
                        options[i][0].tri.p, options[j][0].tri.p, folded_strip(&options[i][0].row, &options[j][0].row)));
                }
                if pending.is_empty() {
                    // A fixed section farther up the run may have constrained
                    // the incoming choices. Expand the connected neighbourhood.
                    for k in 0..n {
                        if !expanded[k] && (expanded[(k+n-1)%n] || expanded[(k+1)%n]) { pending.push(k); }
                    }
                }
                if pending.is_empty() {
                    return Err(format!("no nonfolding supported wrap at {:.4?} to {:.4?}", options[i][0].tri.p, options[j][0].tri.p));
                }
            }
        }
    };
    for ((section, tri), index) in stretch.lofts.iter_mut().flat_map(|l| l.0.iter_mut().zip(&mut l.1)).zip(slots) {
        let i = index%n;
        let fit = &options[i][chosen[i]];
        *section = fit.section.clone();
        *tri = fit.tri.clone();
        made.share = made.share.min(fit.share);
    }
    made.log.push(format!("path fit changed {} of {n} supported sections", chosen.iter().filter(|&&k| k != 0).count()));
    Ok(())
}

fn planar_strip([p, q, r, s]: [Vec3; 4], axis: Vec3) -> Option<[[Vec3; 3]; 2]> {
    let split = |a: Vec3, b: Vec3, c: Vec3, d: Vec3| {
        let u = (b-a).cross(c-a);
        let v = (c-a).cross(d-a);
        let (h, k) = (u.dot(axis), v.dot(axis));
        if h <= 0.0 || k <= 0.0 { return None; }
        // For a bilinear patch the deviation from linear interpolation on
        // either parameter triangle is at most 1/4 of its mixed difference.
        // A planar trapezoid can have a large *in-plane* difference. For
        // a convex projection, also bound the height along the mean normal.
        // The two plane errors are the opposite heights times (1-x)y
        // and x(1-y). The nearer plane is the one over the projected
        // triangle, and the smaller weight is at most 1/4.
        let mut error = ((a-b) + (c-d)).len() * 0.25;
        if (c-b).cross(d-b).dot(axis) >= 0.0 && (d-b).cross(a-b).dot(axis) >= 0.0 {
            error = error.min(0.25 * u.dot(d-a).abs() / h.min(k));
        }
        if error > DIP * 0.5 { return None; }
        let score = h.min(k) / (c-a).len();
        Some((score, [[a,b,c], [a,c,d]]))
    };
    [split(p,q,r,s), split(q,r,s,p)].into_iter().flatten()
        .max_by(|a,b| a.0.total_cmp(&b.0)).map(|(_, pair)| pair)
}

// Bisect a complete interval together. Neighbouring strips must use
// identical vertices on their common rail, including the closing seam.
// Never pass a singular strip back to the spline builder.
fn planar_interval(start: &[Vec3], end: &[Vec3], depth: usize, faces: &mut Vec<FaceSpec>) -> Result<(), Why> {
    // Keep the projection that certified this strip. A child's own centre
    // normal can reject its other end even for a regular parent surface.
    // The original projected Jacobian stays positive on every subinterval.
    let axes = (0..start.len()).map(|i| {
        let j = (i+1)%start.len();
        (end[j]-start[i]).cross(end[i]-start[j]).normalized().ok_or("collapsed wrap strip")
    }).collect::<Result<Vec<_>, _>>()?;
    split_interval(start, end, &axes, depth, faces)
}

fn split_interval(start: &[Vec3], end: &[Vec3], axes: &[Vec3], depth: usize, faces: &mut Vec<FaceSpec>) -> Result<(), Why> {
    let mut pairs = Vec::with_capacity(start.len());
    for i in 0..start.len() {
        let j = (i + 1) % start.len();
        let quad = [start[i], start[j], end[j], end[i]];
        if let Some(pair) = planar_strip(quad, axes[i]) {
            pairs.push(pair);
        } else {
            if depth >= 10 {
                return Err(format!("unresolved wrap strip {i} near {:.5?}, corners {quad:.5?}", start[0]));
            }
            let mid: Vec<_> = start.iter().zip(end).map(|(&a, &b)| (a+b)*0.5).collect();
            split_interval(start, &mid, axes, depth+1, faces)?;
            return split_interval(&mid, end, axes, depth+1, faces);
        }
    }
    for [a,b,c] in pairs.into_iter().flatten() {
        faces.push(FaceSpec {
            loops: vec![vec![EdgeSpec::Line { a, b }, EdgeSpec::Line { a: b, b: c }, EdgeSpec::Line { a: c, b: a }]],
            surface: SurfSpec::Plane,
            probe: None,
        });
    }
    Ok(())
}

fn regular_chords(rails: &[EdgeSpec]) -> bool {
    (0..rails.len()).all(|i| {
        let (EdgeSpec::Chain { ctrl: a, .. }, EdgeSpec::Chain { ctrl: b, .. }) =
            (&rails[i], &rails[(i+1)%rails.len()]) else { return false };
        a.len() == b.len() && a.windows(2).zip(b.windows(2))
            .all(|(u,v)| strip_forward(u[0], v[0], v[1], u[1]))
    })
}

fn chord_patches(rails: &[EdgeSpec], faces: &mut Vec<FaceSpec>) -> Result<(), Why> {
    let columns = rails.iter().map(|rail| match rail {
        EdgeSpec::Chain { degree: 1, ctrl } => Ok(ctrl.as_ref()),
        _ => Err("expected linear contact guides".to_string()),
    }).collect::<Result<Vec<&[Vec3]>, Why>>()?;
    let n = columns.first().ok_or("missing contact guides")?.len();
    if n < 2 || columns.len() < 3 || columns.iter().any(|column| column.len() != n) {
        return Err("incompatible contact samples".into());
    }
    let row = |k: usize| columns.iter().map(|column| column[k]).collect::<Vec<_>>();
    let mut start = row(0);
    for k in 1..n {
        let end = row(k);
        planar_interval(&start, &end, 0, faces)?;
        start = end;
    }
    Ok(())
}

// At a point between two cubic rails the across vector is a convex
// combination of their control-point differences. The along vector is
// a convex combination of derivative controls on the two rails. Testing
// every product certifies the whole strip, not just its end sections.
fn regular_guides(rails: &[EdgeSpec]) -> bool {
    (0..rails.len()).all(|i| {
        let (EdgeSpec::Chain { degree: 3, ctrl: a }, EdgeSpec::Chain { degree: 3, ctrl: b }) =
            (&rails[i], &rails[(i+1)%rails.len()]) else { return false };
        if a.len() != 4 || b.len() != 4 { return false; }
        let axis = (b[3]-a[0]).cross(a[3]-b[0]);
        (0..4).all(|k| {
            let across = b[k]-a[k];
            a.windows(2).chain(b.windows(2)).all(|w| across.cross(w[1]-w[0]).dot(axis) > 0.0)
        })
    })
}

fn post_slope(a: f64, b: f64, left: f64, right: f64) -> f64 {
    if a * b <= 0.0 { return 0.0; }
    // Differentiate the local parabola even when neighbouring spans
    // have unequal lengths. Limit both handles near a turning point.
    let d = (right * a + left * b) / (left + right);
    d.signum() * d.abs().min(2.0 * a.abs().min(b.abs()))
}

// Use common azimuth on all columns. Limit width and height independently
// so the guide cannot acquire a new extremum on an end ramp.
fn post_guide(points: &[Vec3], planes: &[(Plane, Region2)], up: Vec3, closed: bool, k: usize) -> Result<EdgeSpec, Why> {
    let n = points.len() - usize::from(closed);
    if n < 2 { return Err("short radial guide".into()); }
    let angle = |i: usize, j: usize| {
        let (a, b) = (planes[i].0.x, planes[j].0.x);
        up.dot(a.cross(b)).atan2(a.dot(b))
    };
    let offset = |i: usize| (points[i] - planes[i].0.origin).dot(planes[i].0.x);
    let (a, b) = (k % n, (k + 1) % n);
    let h = angle(a, b);
    if !h.is_finite() || h.abs() < 1e-8 { return Err("duplicate radial station".into()); }
    let delta = planes[b].0.origin - planes[a].0.origin;
    let radius = delta.cross(up).len() / (2.0 * (0.5 * h).sin().abs());
    let derivative = |i: usize| {
        let slope = |j: usize| {
            let step = angle(i, j);
            ((offset(j) - offset(i)) / step, (points[j] - points[i]).dot(up) / step)
        };
        let (dr, dh) = if !closed && i == 0 { slope(1) }
            else if !closed && i + 1 == n { slope(i - 1) }
            else {
                let prev = slope((i + n - 1) % n);
                let next = slope((i + 1) % n);
                let left = angle(i, (i + n - 1) % n).abs();
                let right = angle(i, (i + 1) % n).abs();
                (post_slope(prev.0, next.0, left, right), post_slope(prev.1, next.1, left, right))
            };
        let x = planes[i].0.x;
        up.cross(x) * (radius + offset(i)) + x * dr + up * dh
    };
    let ctrl = vec![points[a], points[a] + derivative(a) * (h / 3.0),
        points[b] - derivative(b) * (h / 3.0), points[b]];
    // The projected derivative is a quadratic Bezier. Positive control
    // differences on every guide keep every intervening ruling advancing
    // in the span's circumferential direction, even between stations.
    let forward = (planes[b].0.x - planes[a].0.x).normalized().ok_or("no post advance")?;
    if ctrl.windows(2).any(|p| (p[1] - p[0]).dot(forward) <= 0.0) {
        return Err(format!("post guide reverses at span {k}"));
    }
    Ok(EdgeSpec::Chain { degree: 3, ctrl: ctrl.into() })
}

// Keep correspondence by physical landmark, independent of which wall
// the channel builder puts first in the loop.
fn contact_row(plane: &Plane, section: &Region2, post: bool, pieces:i32) -> Result<Vec<Vec3>, Why> {
    let mut row = Vec::new();
    let mut push = |p: Vec2| row.push(plane.origin + plane.x * p.x + plane.y * p.y);
    for seg in &section.outer.segs {
        match *seg {
            Seg2::Line { a, .. } => push(a),
            Seg2::Arc { center, radius, start, sweep } => {
                // Keep the same column count as the arc changes along
                // a saddle. Refuse a chord error over the fit budget.
                let step = sweep / f64::from(pieces);
                if radius * (1.0 - (step * 0.5).cos()) > DIP { return Err("profile needs finer arcs".into()); }
                for i in 0..pieces {
                    let (s, c) = (start + step * f64::from(i)).sin_cos();
                    push(Vec2::new(center.x + radius * c, center.y + radius * s));
                }
            }
            _ => return Err("unsupported profile segment".into()),
        }
    }
    if !post {
        let start = row.iter().position(|&q| (q-plane.origin).len() < 1e-7)
            .ok_or("contact section does not contain its root")?;
        row.rotate_left(start);
    }
    Ok(row)
}

// Triangulate before projecting the cap. A fan from the root loses
// collinear leg vertices and can cross a concave face. Clip ears on
// the original section plane, keeping every shared boundary edge.
fn contact_cap(row: &[Vec3], reverse: bool, faces: &mut Vec<FaceSpec>) -> Result<(),Why> {
    let mut ring = row.to_vec();
    if reverse { ring.reverse(); }
    if ring.len()<3 { return Err("missing cap boundary".into()); }
    let p = ring[0];
    let n = ring.windows(2).fold(Vec3::ZERO,|sum,w| sum+(w[0]-p).cross(w[1]-p))
        .normalized().ok_or("collapsed cap")?;
    let side = |a:Vec3,b:Vec3,c:Vec3| (b-a).cross(c-a).dot(n);
    while ring.len()>=3 {
        let count = ring.len();
        let mut ear = None;
        let mut largest = 0.0;
        for i in 0..count {
            let prev = (i+count-1)%count;
            let next = (i+1)%count;
            let [a,b,c] = [ring[prev],ring[i],ring[next]];
            let area = side(a,b,c);
            if area<=largest || ring.iter().enumerate().any(|(j,&q)| {
                ![prev,i,next].contains(&j) && side(a,b,q)>=-1e-12
                    && side(b,c,q)>=-1e-12 && side(c,a,q)>=-1e-12
            }) { continue; }
            ear = Some((i,a,b,c));
            largest = area;
        }
        let (i,a,b,c) = ear.ok_or("no simple triangulation of contact cap")?;
        faces.push(FaceSpec {
            loops:vec![vec![EdgeSpec::Line { a,b },EdgeSpec::Line { a:b,b:c },EdgeSpec::Line { a:c,b:a }]],
            surface:SurfSpec::Plane, probe:None,
        });
        ring.remove(i);
    }
    Ok(())
}

fn deposit_with_guides(stretch: &Stretch, chords: bool, wall: Option<WrapStock<'_>>) -> Result<Body, Why> {
    let mut faces = Vec::new();
    let line = |a, b| EdgeSpec::Line { a, b };
    let mut first: Option<Vec<Vec3>> = None;
    let mut last: Option<Vec<Vec3>> = None;
    // A post's split and its end ramps are only construction boundaries.
    let mut joined: Vec<(Plane, Region2)> = Vec::new();
    let groups: Vec<_> = if stretch.post.is_some() {
        for (planes, _) in &stretch.lofts {
            if planes.len() < 2 { continue; }
            if joined.last().is_some_and(|p| p.0.origin != planes[0].0.origin) {
                return Err("gap in post path".into());
            }
            joined.extend(planes.iter().skip(usize::from(!joined.is_empty())).cloned());
        }
        vec![&joined]
    } else {
        stretch.lofts.iter().map(|(planes, _)| planes).collect()
    };
    for planes in groups {
        if planes.len() < 2 { continue; }
        let rows: Vec<_> = planes.iter().map(|(p, region)| contact_row(p, region, stretch.post.is_some(),stretch.arc_pieces))
            .collect::<Result<_, Why>>()?;
        let start = rows.first().ok_or("missing start section")?;
        let end = rows.last().ok_or("missing end section")?;
        let sides = start.len();
        if rows.len() < 2 || sides < 3 || rows.iter().any(|r| r.len() != sides) {
            return Err("inconsistent section boundaries".into());
        }
        if last.as_ref().is_some_and(|r| r != start) {
            return Err("disconnected section boundaries".into());
        }
        first.get_or_insert_with(|| start.clone());
        last = Some(end.clone());
        // A break here is a physical corner or the start/end of a straight.
        // One-sided derivatives keep a sharp corner from bowing the next rail.
        let columns: Vec<Vec<Vec3>> = (0..sides).map(|k| rows.iter().map(|row| row[k]).collect()).collect();
        // A narrowing arc has many very close rails. Keep each span on
        // a single Bezier patch so edge projection cannot jump across a
        // knot into another span. Take tangents from the original chain.
        let curved_profile = planes.iter().any(|(_, r)| r.outer.segs.iter().any(|s| matches!(s, Seg2::Arc { .. })));
        let brace = (stretch.closed || wall.is_some()) && stretch.post.is_none();
        let stride = if curved_profile || chords || brace || stretch.post.is_some() { 1 } else { rows.len() - 1 };
        for i in (0..rows.len()-1).step_by(stride) {
            let j = i + stride;
            let mut rails: Vec<_> = columns.iter().map(|points| match stretch.post {
                Some(up) => post_guide(points, planes, up, stretch.closed, i),
                None => Ok(guide(points, |_| false, i, j, false)),
            }).collect::<Result<_, Why>>()?;
            let regular = !brace || regular_guides(&rails);
            if chords && regular { chord_guides(&mut rails)?; }
            if !regular || (brace && chords && !regular_chords(&rails)) {
                if !chords {
                    return Err(format!("uncertified guide interval at {:.4?}", planes[i].0.origin));
                }
                // Use the supported stations directly. Resampling the same
                // reversing cubic would reproduce the fold at every scale.
                if let Some(k) = folded_strip(&rows[i], &rows[j]) {
                    return Err(format!("reversed station strip {k} at {:.4?}", planes[i].0.origin));
                }
                planar_interval(&rows[i], &rows[j], 0, &mut faces)?;
                continue;
            }
            if chords {
                chord_patches(&rails, &mut faces)?;
                continue;
            }
            for a in 0..sides {
                let b = (a + 1) % sides;
                faces.push(FaceSpec {
                    loops: vec![vec![line(rows[i][a], rows[i][b]), rails[b].clone(), line(rows[j][b], rows[j][a]), rails[a].reversed()]],
                    // u travels along the root, v goes from b to a. Thus
                    // du x dv points outwards without a surface projection.
                    surface: SurfSpec::Ruled { a: rails[b].clone(), b: rails[a].clone() },
                    probe: None,
                });
            }
        }
    }
    let (first, last) = (first.ok_or("missing first boundary")?, last.ok_or("missing last boundary")?);
    if stretch.closed {
        if first != last {
            return Err("the two ends of the ring disagree".into());
        }
    } else {
        for (row, reverse) in [(&first, true), (&last, false)] {
            if wall.is_some() {
                contact_cap(row,reverse,&mut faces)?;
                continue;
            }
            let mut edges: Vec<_> = (0..row.len()).map(|i| line(row[i], row[(i + 1) % row.len()])).collect();
            if reverse {
                edges = edges.iter().rev().map(EdgeSpec::reversed).collect();
            }
            faces.push(FaceSpec { loops: vec![edges], surface: SurfSpec::Plane, probe: None });
        }
    }
    if let Some(wall) = wall { faces = wall.conform(&faces)?; }
    checked_deposit(&faces)
}

fn checked_deposit(faces: &[FaceSpec]) -> Result<Body, Why> {
    let (body, _) = sew_touching_traced(faces).map_err(|e| format!("contact boundary: {e}"))?;
    check_kept(&body).map_err(|e| format!("contact solid: {e}"))?;
    if body.lumps().map_err(|e| e.to_string())?.len() != 1 || !body.volume_at(1e-6).is_some_and(|v| v.is_finite() && v > 0.0) {
        return Err("the contact boundary does not enclose one solid".into());
    }
    Ok(body)
}

/// Display-only weld lines shared by the viewport and frame renders.
/// Keep open edges, toes and end boundaries. Neighbouring ruling strips
/// on an approximated crown can differ by a few degrees even when the
/// intended section is one arc. Leave their topology and picking intact.
pub fn shaded_bead_edges(mesh: &solidcraft_geom::Mesh) -> Vec<bool> {
    let key = |p: Vec3| [p.x, p.y, p.z].map(|x| (x * 1e6).round() as i64);
    let mut normals = std::collections::HashMap::new();
    for (tri, &face) in mesh.triangles.iter().zip(&mesh.tri_face) {
        for &idx in tri {
            let i = idx as usize;
            if let (Some(&p), Some(&n)) = (mesh.positions.get(i), mesh.normals.get(i)) {
                normals.insert((face, key(p)), n);
            }
        }
    }
    let cosine = 6.0_f64.to_radians().cos();
    mesh.edges.iter().enumerate().map(|(i, line)| {
        if !mesh.shaded_edge_visible(i) { return false; }
        // (a line across a bead, as `bead_mesh` marks it)
        if mesh.sharp_edges.get(i) == Some(&true) { return true; }
        let Some(&[a, b]) = mesh.edge_faces.get(i).map(Vec::as_slice) else { return true };
        let mut measured = false;
        for &p in line {
            let k = key(p);
            if let (Some(&na), Some(&nb)) = (normals.get(&(a, k)), normals.get(&(b, k))) {
                if na.dot(nb) < cosine { return true; }
                measured = true;
            }
        }
        !measured
    }).collect()
}

/// `mesh` as a weld's bead is shown: one smooth skin with lines round it, at its toes and ends, and
/// across it from toe to toe where one section of it ends and the next begins. Where
/// two faces meet at less than 20 degrees (the strips a proud or hollow face is built of, and the
/// pieces along a root) their normals are made one, so the shading runs over the join. The lines
/// along the bead between its strips go, and without `sections` those across it too. Display only: the solid keeps its faces and edges.
pub fn bead_mesh(mesh: &solidcraft_geom::Mesh, sections: bool) -> solidcraft_geom::Mesh {
    use std::collections::HashMap;
    let _span = solidcraft_profile::span("weld", "bead drawn as one skin");
    let key = |p: Vec3| [p.x, p.y, p.z].map(|x| (x * 1e6).round() as i64);
    let mut face_of = vec![None; mesh.positions.len()];
    let mut normals: HashMap<(u32, [i64; 3]), Vec3> = HashMap::new();
    for (tri, &face) in mesh.triangles.iter().zip(&mesh.tri_face) {
        for &idx in tri {
            let i = idx as usize;
            if let (Some(&p), Some(&n), Some(slot)) = (mesh.positions.get(i), mesh.normals.get(i), face_of.get_mut(i)) {
                *slot = Some(face);
                normals.insert((face, key(p)), n);
            }
        }
    }
    let cosine = 20.0_f64.to_radians().cos();
    // (a crease within the bead's face turns less than this; a toe and an end turn more)
    let within = 60.0_f64.to_radians().cos();
    let mut joins: HashMap<[i64; 3], Vec<[u32; 2]>> = HashMap::new();
    let mut smooth = vec![false; mesh.edges.len()];
    for (i, (line, faces)) in mesh.edges.iter().zip(&mesh.edge_faces).enumerate() {
        let &[a, b] = faces.as_slice() else { continue };
        let (mut measured, mut turns) = (false, false);
        for k in line.iter().map(|&p| key(p)) {
            let (Some(na), Some(nb)) = (normals.get(&(a, k)), normals.get(&(b, k))) else { continue };
            if na.dot(*nb) >= cosine {
                joins.entry(k).or_default().push([a, b]);
            }
            measured = true;
            turns |= na.dot(*nb) < within;
        }
        if let Some(slot) = smooth.get_mut(i) {
            *slot = measured && !turns;
        }
    }
    let across = if sections { lines_across(mesh, &smooth) } else { Vec::new() };
    let mut out = mesh.clone();
    for flags in [&mut out.seams, &mut out.smooth_edges, &mut out.sharp_edges] {
        flags.resize(mesh.edges.len(), false);
    }
    for (i, _) in smooth.iter().enumerate().filter(|(_, smooth)| **smooth) {
        let across = across.get(i) == Some(&true);
        if let (Some(seam), Some(joined), Some(sharp)) = (out.seams.get_mut(i), out.smooth_edges.get_mut(i), out.sharp_edges.get_mut(i)) {
            (*seam, *joined, *sharp) = (!across, false, across);
        }
    }
    for ((p, normal), face) in mesh.positions.iter().zip(&mut out.normals).zip(face_of) {
        let k = key(*p);
        let (Some(face), Some(joined)) = (face, joins.get(&k)) else { continue };
        // every face the joins at this point lead to from this one
        let mut skin = vec![face];
        let mut next = 0;
        while let Some(&f) = skin.get(next) {
            next += 1;
            for &[a, b] in joined {
                let other = if a == f { b } else if b == f { a } else { continue };
                if !skin.contains(&other) {
                    skin.push(other);
                }
            }
        }
        let sum = skin.iter().filter_map(|f| normals.get(&(*f, k))).fold(Vec3::ZERO, |sum, n| sum + *n);
        if let Some(n) = sum.normalized() {
            *normal = n;
        }
    }
    out
}

/// Which of a bead's `smooth` edges run across it. The bead's faces lie in a grid, so at a corner
/// four edges meet, and the one straight on shares no face with the one before it. A line across
/// goes on over the toe, into the line between the legs' pieces; a line along the bead stops at
/// its end, where three edges meet. From the toes inwards the lines across are followed straight on.
fn lines_across(mesh: &solidcraft_geom::Mesh, smooth: &[bool]) -> Vec<bool> {
    // (the sewing joins ends a micrometre apart)
    const SAME: f64 = 1e-4;
    let mut corners: Vec<(Vec3, Vec<usize>)> = Vec::new();
    for (i, line) in mesh.edges.iter().enumerate() {
        for &p in [line.first(), line.last()].into_iter().flatten() {
            if let Some((_, met)) = corners.iter_mut().find(|(q, _)| (p - *q).len() <= SAME) {
                met.push(i);
            } else {
                corners.push((p, vec![i]));
            }
        }
    }
    let is_smooth = |i: usize| smooth.get(i) == Some(&true);
    let apart = |a: usize, b: usize| mesh.edge_faces.get(a).zip(mesh.edge_faces.get(b)).is_some_and(|(a, b)| !a.iter().any(|f| b.contains(f)));
    let mut across = vec![false; mesh.edges.len()];
    let mut next: Vec<usize> = Vec::new();
    for (_, met) in corners.iter().filter(|(_, met)| met.iter().any(|&i| !is_smooth(i))) {
        next.extend(met.iter().copied().filter(|&i| is_smooth(i) && met.iter().any(|&j| is_smooth(j) && apart(i, j))));
    }
    while let Some(i) = next.pop() {
        let Some(slot) = across.get_mut(i) else { continue };
        if std::mem::replace(slot, true) {
            continue;
        }
        for (_, met) in corners.iter().filter(|(_, met)| met.contains(&i)) {
            next.extend(met.iter().copied().filter(|&j| is_smooth(j) && apart(i, j)));
        }
    }
    across
}

/// A symmetric RHS mitre has two cylindrical shoulders joined by a
/// straight. At angle phi the root moves R*(cos(phi)-1) on both walls,
/// R*sin(phi) along the straight. Each toe advances d*cos(phi) on its
/// cylinder. No tangent-plane intersection is needed at the common apex.
// The intersection of equal rolls is an ellipse in an oblique plane.
// Take horizontal sections along the two cylinder axes. On each roll a
// toe then stays on a generator of the cylinder, including at a skew
// mitre. The sections are translations and uniform scalings of one
// polygon, so their corresponding sides bound planar trapezoids.
fn rolled_profile(x: Vec3, y: Vec3, axis: Vec3, legs: [f64;2], face: FilletFace) -> Option<Vec<Vec3>> {
    let c = x.dot(y);
    let u = (x-y*c).normalized()?;
    let v = (y-x*c).normalized()?;
    let across = (v-u*u.dot(v)).normalized()?;
    let a = Vec2::new(legs[0],0.0);
    let b = Vec2::new(legs[1]*u.dot(v),legs[1]*across.dot(v));
    let chord = (a.x-b.x).hypot(b.y);
    let mut offsets = vec![Vec3::ZERO, u*legs[0]];
    let h = match face {
        FilletFace::Flat => 0.0,
        FilletFace::Convex { height } => height,
        FilletFace::Concave { depth } => -depth,
    };
    if h.abs() > 0.0 {
        // Keep the arc inside both toe tangents. Use one column count
        // over the run, including through the straight and both tips.
        let limit = if h < 0.0 {
            b.y.atan2(a.x-b.x).min((a.x*b.y).atan2(legs[1]*legs[1]-a.x*b.x))
        } else { std::f64::consts::FRAC_PI_2 };
        let turn = (2.0*(2.0*h.abs()/chord).atan()).min(0.9*limit);
        if !turn.is_finite() || turn <= 0.0 { return None; }
        let radius = chord/(2.0*turn.sin());
        let mut pieces = 4;
        while radius*(1.0-(turn/f64::from(pieces)).cos()) > DIP*0.5 {
            if pieces >= 256 { return None; }
            pieces *= 2;
        }
        for i in 1..pieces {
            let t = f64::from(i)/f64::from(pieces);
            let q = if h > 0.0 { face_at([a,b],turn,t) } else { face_at([b,a],turn,1.0-t) };
            offsets.push(u*q.x+across*q.y);
        }
    }
    offsets.push(v*legs[1]);
    if u.cross(v).dot(axis) < 0.0 { offsets[1..].reverse(); }
    Some(offsets)
}

// An inscribed polygon leaves a separate lens of material under
// each chord when a third member seats on the two rolls. Keep the
// intermediate chords outside both cylinders. For step d the tangent
// polygon needs sec(d/2), while sec(d) would flatten the tip. Split
// the radial rise between the unit circle and that limiting value.
fn roll_sampling(bound: f64) -> Option<(i32,f64)> {
    let mut count = 16;
    loop {
        let d = std::f64::consts::FRAC_PI_2/f64::from(count);
        let rise = 0.5*(1.0/d.cos()-1.0);
        // Budget both the lift and the interpolation error.
        if bound*(rise+1.0-(0.5*d).cos()) <= DIP {
            return Some((count,rise));
        }
        if count >= 512 { return None; }
        count *= 2;
    }
}

fn rolled_mitre(parts: &[&Body], run: &[Line], legs: [f64;2], face: FilletFace) -> Option<Result<Body,Why>> {
    let first = run.first()?;
    if run.iter().any(|r| r.rest != first.rest || r.below != first.below) { return None; }
    let wall = *parts.get(first.rest)?;
    let base = *parts.get(first.below)?;
    let (a,b,axis,x,y,arcs) = match run {
        [lower,stem,upper] if matches!(wall.edge_curve(stem.edge)?.kind(), EdgeCurveKind::Line) => {
            let [a,b] = stem.ends()?.map(Vec3::from);
            let axis = (b-a).normalized()?;
            let x = Vec3::from(normal(wall,stem.wall,stem.out.0)?);
            let y = Vec3::from(normal(base,stem.support_face,stem.out.0)?);
            (a,b,axis,x,y,vec![(lower,a,Vec3::from(lower.ends()?[0]),true),
                                (upper,b,Vec3::from(upper.ends()?[1]),false)])
        }
        [arc] => {
            let w = BraceWall::at_face(wall,arc.wall)?;
            let s = BraceWall::at_face(base,arc.support_face)?;
            let [mut a,mut tip] = arc.ends()?.map(Vec3::from);
            let alignment = |p| w.radial(p).dot(s.radial(p));
            if alignment(a) > alignment(tip) { std::mem::swap(&mut a,&mut tip); }
            let axis = w.radial(tip).normalized()?;
            let x = w.radial(a).normalized()?;
            let y = s.radial(a).normalized()?;
            (a,a,axis,x,y,vec![(arc,a,tip,false)])
        }
        _ => return None,
    };
    let c = x.dot(y);
    if c.abs() >= 0.999 || x.dot(axis).abs() > 1e-6 || y.dot(axis).abs() > 1e-6 { return None; }
    let u = (x-y*c).normalized()?;
    let v = (y-x*c).normalized()?;
    let offsets = rolled_profile(x,y,axis,legs,face)?;
    let sides = offsets.len();
    let line = |a,b| EdgeSpec::Line { a,b };
    let mut faces = Vec::new();
    let mut polygon = |mut points: Vec<Vec3>, reverse: bool| {
        points.dedup();
        if points.len()>1 && points.first()==points.last() { points.pop(); }
        if points.len()<3 { return; }
        if reverse { points.reverse(); }
        let edges = (0..points.len()).map(|i| line(points[i],points[(i+1)%points.len()])).collect();
        faces.push(FaceSpec { loops:vec![edges],surface:SurfSpec::Plane,probe:None });
    };
    let row = |root: Vec3, width: f64| offsets.iter().map(|&q| root+q*width).collect::<Vec<_>>();
    if run.len()==3 {
        let start = row(a,1.0);
        let end = row(b,1.0);
        for i in 0..sides {
            let j = (i+1)%sides;
            polygon(vec![start[i],start[j],end[j],end[i]],false);
        }
    }
    for (arc,origin,tip,reverse) in arcs {
        let along = if reverse { -axis } else { axis };
        let radius = (tip-origin).dot(along);
        let radial = (x+y)*(radius/(1.0+c));
        if radius <= TOUCH || (origin-radial+along*radius).dist(tip)>ON_FACE { return None; }
        for (body,f) in [(wall,arc.wall),(base,arc.support_face)] {
            let cylinder = BraceWall::at_face(body,f)?;
            let p = arc.out.0;
            if (cylinder.radius-radius).abs()>ON_FACE ||
                cylinder.radial(p.into()).dot(Vec3::from(normal(body,f,p)?))<=0.0 { return None; }
        }
        let bound = radial.len()+radius+offsets.iter().map(|v| v.len()).fold(0.0,f64::max);
        let (count,rise) = roll_sampling(bound)?;
        let mut previous = Vec::new();
        for k in 0..=count {
            let phi = std::f64::consts::FRAC_PI_2*f64::from(k)/f64::from(count);
            let root = if k==count { tip } else { origin+radial*(phi.cos()-1.0)+along*(radius*phi.sin()) };
            if wall.closest_to_point(&[],&[arc.edge],arr(root)).ok()??.distance > ON_FACE { return None; }
            let fits = |scale: f64| {
                base.point_lies_on_face(arc.support_face,root+u*(legs[0]*scale),ON_FACE).ok().flatten().is_some()
                    && wall.point_lies_on_face(arc.wall,root+v*(legs[1]*scale),ON_FACE).ok().flatten().is_some()
            };
            let mut width = if k==count { 0.0 } else { phi.cos() };
            if !fits(width) {
                if !fits(0.0) || (k==0 && run.len()==3) { return None; }
                let mut lo = 0.0;
                for _ in 0..20 {
                    let mid = (lo+width)*0.5;
                    if fits(mid) { lo=mid; } else { width=mid; }
                }
                width = lo;
                if k==0 && width*legs[0].min(legs[1]) <= 2.0*ON_FACE { width=0.0; }
                if k>0 && k<count && width==0.0 { return None; }
            }
            // Test the actual trim above, then move the whole section
            // together so its shape and the planar rulings are preserved.
            let centre = if k==0 || k==count { root } else {
                root + (radial*phi.cos()+along*(radius*phi.sin()))*rise
            };
            let current = row(centre,width);
            if k==0 {
                if run.len()==1 && width>0.0 { polygon(current.clone(),true); }
            } else {
                for i in 0..sides {
                    let j = (i+1)%sides;
                    polygon(vec![previous[i],previous[j],current[j],current[i]],reverse);
                }
            }
            previous = current;
        }
    }
    Some(checked_deposit(&faces))
}

fn flush_mitre(parts: &[&Body], run: &[Line], legs: [f64; 2], face: FilletFace, log: &mut Vec<String>) -> Option<Result<Body, Why>> {
    let original = mitre_boundary(parts, run, legs, face, 1.0, log)?;
    let mut reason = match original {
        Ok(body) => return Some(Ok(body)),
        Err(e) => e,
    };
    // Vary the length of the converging cap, never its endpoint.
    for angle in [2.5, 0.5] {
        match mitre_boundary(parts, run, legs, face, angle, log) {
            Some(Ok(body)) => return Some(Ok(body)),
            Some(Err(e)) => reason.push_str(&format!("; {angle} degree cap: {e}")),
            None => continue,
        }
    }
    Some(Err(reason))
}

// The whole cross-section, including the crown, scales with cos(phi).
// That makes every longitudinal rail terminate at the same flush vertex.
fn mitre_profile(legs: [f64; 2], face: FilletFace) -> Result<Vec<Vec2>, Why> {
    let h = match face {
        FilletFace::Flat => 0.0,
        FilletFace::Convex { height } => height,
        FilletFace::Concave { depth } => -depth,
    };
    let (a, b) = (Vec2::new(legs[0], 0.0), Vec2::new(0.0, legs[1]));
    let mut profile = vec![Vec2::new(0.0, 0.0), a];
    if h.abs() > 1e-8 {
        let chord = legs[0].hypot(legs[1]);
        let turn = 2.0 * (2.0 * h.abs() / chord).atan();
        let available = if h < 0.0 { legs[0].min(legs[1]).atan2(legs[0].max(legs[1])) }
            else { std::f64::consts::FRAC_PI_2 };
        if !turn.is_finite() || turn >= available {
            return Err("mitre contour exceeds the angle available at the toe".into());
        }
        let radius = chord / (2.0 * turn.sin());
        let mut pieces = 24;
        while radius * (1.0 - (turn / f64::from(pieces)).cos()) > DIP * 0.5 {
            if pieces >= 256 { return Err("mitre profile exceeds fit budget".into()); }
            pieces *= 2;
        }
        for i in 1..pieces {
            let t = f64::from(i) / f64::from(pieces);
            profile.push(if h > 0.0 { face_at([a, b], turn, t) } else { face_at([b, a], turn, 1.0 - t) });
        }
    }
    profile.push(b);
    Ok(profile)
}

fn mitre_boundary(parts: &[&Body], run: &[Line], legs: [f64; 2], face: FilletFace, cap_deg: f64, log: &mut Vec<String>) -> Option<Result<Body, Why>> {
    let [lower, stem, upper] = run else { return None };
    let wall = *parts.get(stem.rest)?;
    let base = *parts.get(stem.below)?;
    if !matches!(wall.edge_curve(stem.edge)?.kind(), EdgeCurveKind::Line)
        || [lower, upper].iter().any(|l| (l.rest, l.below) != (stem.rest, stem.below))
    { return None; }
    let [a, b] = stem.ends()?.map(Vec3::from);
    let axis = (b - a).normalized()?;
    let x = Vec3::from(normal(wall, stem.wall, stem.out.0)?);
    let y = Vec3::from(normal(base, stem.support_face, stem.out.0)?);
    if x.dot(y).abs() > 1e-6 || axis.dot(x).abs() > 1e-6 || axis.dot(y).abs() > 1e-6 { return None; }
    let profile = match mitre_profile(legs, face) {
        Ok(p) => p,
        Err(e) => return Some(Err(e)),
    };
    let mut offsets: Vec<Vec3> = profile.iter().map(|q| x * q.x + y * q.y).collect();
    if x.cross(y).dot(axis) < 0.0 { offsets[1..].reverse(); }
    let sides = offsets.len();
    let mut faces = Vec::new();
    let line = |a, b| EdgeSpec::Line { a, b };
    for i in 0..sides {
        let j = (i + 1) % sides;
        let (p, q) = (a + offsets[i], a + offsets[j]);
        let (r, s) = (b + offsets[i], b + offsets[j]);
        faces.push(FaceSpec { loops: vec![vec![line(p, q), line(q, s), line(s, r), line(r, p)]], surface: SurfSpec::Plane, probe: None });
    }
    for (arc, origin, along, tip, reverse) in [
        (lower, a, axis * -1.0, Vec3::from(lower.ends()?[0]), true),
        (upper, b, axis, Vec3::from(upper.ends()?[1]), false),
    ] {
        let radius = (tip - origin).dot(along);
        let center = origin - (x + y) * radius;
        if radius <= TOUCH || (center + along * radius).dist(tip) > ON_FACE { return None; }
        let radial = (x + y) * radius;
        let point = |v: Vec3, phi: f64| center + (radial + v) * phi.cos() + along * (radius * phi.sin());
        // Verify the actual trimmed walls, not just the endpoint dimensions.
        for k in 0..=16 {
            let phi = std::f64::consts::FRAC_PI_2 * f64::from(k) / 16.0;
            let p = point(Vec3::ZERO, phi);
            if wall.closest_to_point(&[], &[arc.edge], arr(p)).ok()??.distance > DIP { return None; }
            base.point_lies_on_face(arc.support_face, point(x * legs[0], phi), DIP).ok()??;
            wall.point_lies_on_face(arc.wall, point(y * legs[1], phi), DIP).ok()??;
        }
        // Finish with triangles sharing the exact tip. The final
        // short chord avoids a zero-width edge and singular UV boundary.
        let end = (90.0 - cap_deg).to_radians();
        if (radial.len() + legs[0].max(legs[1])) * (1.0 - (cap_deg * 0.5).to_radians().cos()) > DIP { return None; }
        let step = end / 8.0;
        let h = 4.0 / 3.0 * (step / 4.0).tan();
        let orient = |edges: Vec<EdgeSpec>| if reverse { edges.iter().rev().map(EdgeSpec::reversed).collect() } else { edges };
        // Localise the narrowing tip to one patch. All neighbouring
        // patches share a ruling, with the same analytic tangent on both sides.
        let mut start: Vec<_> = offsets.iter().map(|&v| origin + v).collect();
        for k in 0..8 {
            let u = f64::from(k) * step;
            let w = f64::from(k + 1) * step;
            let finish: Vec<_> = offsets.iter().map(|&v| point(v, w)).collect();
            let rails: Vec<_> = (0..sides).map(|i| {
                let tangent = |phi: f64| along * (radius * phi.cos()) - (radial + offsets[i]) * phi.sin();
                let ctrl = vec![start[i], start[i] + tangent(u) * h, finish[i] - tangent(w) * h, finish[i]];
                EdgeSpec::Chain { degree: 3, ctrl: ctrl.into() }
            }).collect();
            for i in 0..sides {
                let j = (i + 1) % sides;
                let (left, right) = if reverse { (i, j) } else { (j, i) };
                faces.push(FaceSpec {
                    loops: vec![orient(vec![line(start[i], start[j]), rails[j].clone(), line(finish[j], finish[i]), rails[i].reversed()])],
                    surface: SurfSpec::Ruled { a: rails[left].clone(), b: rails[right].clone() },
                    probe: None,
                });
            }
            start = finish;
        }
        for i in 0..sides {
            let j = (i + 1) % sides;
            let cap = FaceSpec {
                loops: vec![orient(vec![line(start[i], start[j]), line(start[j], tip), line(tip, start[i])])],
                surface: SurfSpec::Plane, probe: None,
            };
            faces.push(cap);
        }
    }
    let direct = match checked_deposit(&faces) {
        Ok(body) => {
            log.push(format!("mitre cubic patches, {cap_deg} degree cap"));
            return Some(Ok(body));
        }
        Err(e) => e,
    };
    // Rebuild in a right-handed joint frame. Use the same mapping for
    // surface control points and loop edges so the rulings stay coincident.
    let u = (x - y).normalized()?;
    let v = axis.cross(u).normalized()?;
    let point = |p: Vec3| {
        let q = p - a;
        Vec3::new(q.dot(u), q.dot(v), q.dot(axis))
    };
    let edge = |e: &EdgeSpec| match e {
        EdgeSpec::Line { a, b } => EdgeSpec::Line { a: point(*a), b: point(*b) },
        EdgeSpec::Arc { a, b, mid } => EdgeSpec::Arc { a: point(*a), b: point(*b), mid: point(*mid) },
        EdgeSpec::Chain { degree, ctrl } => EdgeSpec::Chain {
            degree: *degree, ctrl: ctrl.iter().copied().map(point).collect::<Vec<_>>().into(),
        },
    };
    for f in &mut faces {
        for e in f.loops.iter_mut().flatten() { *e = edge(e); }
        if let SurfSpec::Ruled { a, b } = &mut f.surface {
            *a = edge(a);
            *b = edge(b);
        }
    }
    let place = [[u.x, u.y, u.z, 0.0], [v.x, v.y, v.z, 0.0],
        [axis.x, axis.y, axis.z, 0.0], [a.x, a.y, a.z, 1.0]];
    let placed = checked_deposit(&faces).and_then(|local| {
        let body = solidcraft_kernel::transform_matrix(&local, place).map_err(|e| e.to_string())?;
        check_kept(&body).map_err(|e| format!("placed solid: {e}"))?;
        if body.lumps().map_err(|e| e.to_string())?.len() != 1 ||
            !body.volume_at(1e-6).is_some_and(|vol| vol.is_finite() && vol > 0.0) {
            return Err("placed mitre is not one positive solid".into());
        }
        Ok(body)
    });
    Some(placed.inspect(|_| log.push(format!("joint-frame mitre, {cap_deg} degree cap")))
        .map_err(|e| format!("mitre patches: {direct}; joint frame: {e}")))
}

/// Lay a single row along the connected run. Use a cumulative distance table
/// on the exact edge curves, then evaluate each cut on its original curve.
/// The row starts from the endpoint nearest the saved start on an open seam.
fn interrupted(
    parts: &[&Body], mut run: Vec<Line>, closed: bool, spans: &crate::weld::WeldSpans, anchor: Option<[f64; 3]>,
) -> Result<(Vec<Vec<Line>>, bool), Why> {
    spans.validate()?;
    if spans.pitch_mm < spans.length_mm { return Err("the pitch is shorter than the weld length".into()); }
    if !closed && let (Some(q), Some(a), Some(b)) = (anchor, run.first().and_then(Line::ends), run.last().and_then(Line::ends))
        && length(sub(b[1], q)) < length(sub(a[0], q))
    {
        run = run.into_iter().rev().map(Line::reversed).collect();
    }
    let mut path = Vec::new();
    let mut total = 0.0;
    let mut start = (f64::INFINITY, 0.0);
    for line in run {
        let curve = parts.get(line.rest).and_then(|p| p.edge_curve(line.edge)).ok_or("missing seam curve")?;
        let [mut a, mut b] = curve.interval();
        let point = |u| curve.point(u).map(arr).ok_or("missing point on seam");
        let &(head, t) = line.at.first().ok_or("empty seam")?;
        let n = if matches!(curve.kind(), EdgeCurveKind::Line) { 1 } else { 256 };
        if !close(point(a)?, head) || (close(point(b)?, head) && dot(t, sub(point(a + (b-a)/f64::from(n))?, head)) < 0.0) {
            std::mem::swap(&mut a, &mut b);
        }
        let mut table = vec![(total, a)];
        let mut prev = point(a)?;
        for i in 1..=n {
            let u = a + (b - a) * f64::from(i) / f64::from(n);
            let p = point(u)?;
            let delta = sub(p, prev);
            let d = length(delta);
            if closed && let Some(q) = anchor && d > 0.0 {
                let f = (dot(sub(q, prev), delta) / (d * d)).clamp(0.0, 1.0);
                let error = length(sub(add(prev, scale(delta, f)), q));
                if error < start.0 { start = (error, total + d * f); }
            }
            total += d;
            table.push((total, u));
            prev = p;
        }
        path.push((line, curve, table));
    }
    let mut pieces = Vec::new();
    let mut clipped = false;
    for k in 0..spans.count {
        let from = f64::from(k) * spans.pitch_mm;
        let to = (from + spans.length_mm).min(total);
        if from >= total { clipped = true; break; }
        clipped |= to + ON_FACE < from + spans.length_mm;
        let mut piece = Vec::new();
        for lap in 0..=usize::from(closed) {
            let shift = start.1 - lap as f64 * total;
            for (line, curve, table) in &path {
                let lo = (from + shift).max(table.first().ok_or("missing row start")?.0);
                let hi = (to + shift).min(table.last().ok_or("missing row end")?.0);
                if hi - lo <= ON_FACE { continue; }
                let mut segment = line.clone();
                segment.at.clear();
                let steps = ((hi - lo) / MAX_GAP).ceil().clamp(1.0, CURVE_STEPS as f64).max((line.at.len() - 1) as f64) as usize;
                for j in 0..=steps {
                    let d = lo + (hi - lo) * j as f64 / steps as f64;
                    let i = table.partition_point(|&(s, _)| s < d).clamp(1, table.len() - 1);
                    let ((s, u), (e, v)) = (table[i - 1], table[i]);
                    let parameter = u + (v - u) * ((d - s) / (e - s)).clamp(0.0, 1.0);
                    let p = arr(curve.point(parameter).ok_or("missing span endpoint")?);
                    let t = arr(curve.tangent(parameter).ok_or("missing span tangent")?);
                    let along = sub(arr(curve.point(v).ok_or("missing seam end")?), arr(curve.point(u).ok_or("missing seam start")?));
                    segment.at.push((p, if dot(t, along) < 0.0 { scale(t, -1.0) } else { t }));
                }
                piece.push(segment);
            }
        }
        if !piece.is_empty() { pieces.push(piece); }
    }
    Ok((pieces, clipped))
}

/// The display bead follows the supported section paths without extending a
/// cutting tool into thin walls. Never substitute an incomplete closed ring.
pub(crate) fn display_fillets(
    parts: &[&Body], edges: &[ContactEdge], size: FilletSize, face: FilletFace, standard: bool, outside_only: bool, end: End,
    row: Option<(&crate::weld::WeldSpans, Option<[f64; 3]>)>,
    exterior_run: bool,
) -> Result<ContactBeads, Why> {
    let mut made = ContactBeads { share: 1.0, ..ContactBeads::default() };
    if !fillet_legs(size, face).iter().all(|z| z.is_finite() && *z > 0.0) {
        return Err("a contact fillet needs finite positive legs".into());
    }
    if let Some((spans, anchor)) = row {
        let (runs, supports, refused) = root_runs(parts, edges, outside_only);
        made.left_out = refused;
        for (run, closed) in runs {
            let post = if outside_only && closed { upright(parts, &run) } else { None };
            let limits = post.map(|up| rail_transfers(parts, &run, closed, up, fillet_legs(size, face)[0])).unwrap_or_default();
            let datum = post.and_then(|up| post_datum(&run, up));
            let (pieces, clipped) = interrupted(parts, run, closed, spans, anchor)?;
            if clipped { made.left_out.push("row clipped at end of seam".into()); }
            for piece in pieces {
                let stretches = lay(parts, &supports, (&piece, false, outside_only && closed, post, &limits, datum), fillet_legs(size, face), face, standard, end, &mut made);
                if stretches.is_empty() { return Err("no supported section in an intermittent length".into()); }
                for s in stretches {
                    made.beads.push(deposit(&s, None, &mut made.log)?);
                    made.laid.push(s.lofts.iter().flat_map(|(_, tris)| corners(tris)).collect());
                }
            }
        }
        if made.beads.is_empty() { return Err("no supported lengths on this contact".into()); }
        return Ok(made);
    }
    // Bore detection needs the complete footprint. Repeating it on just
    // one exterior branch can mistake its concave trim for an inner wall.
    let (all, supports, refused) = root_runs(parts, edges, outside_only && !exterior_run);
    made.left_out = refused;
    let mut runs = Vec::new();
    for (run, closed) in all {
        if exterior_run && !closed && matches!(end,End::Square)
            && let Some(result) = rolled_mitre(parts,&run,fillet_legs(size,face),face) {
            match result {
                Ok(body) => {
                    made.log.push("matched rolled rail surfaces".into());
                    made.beads.push(body);
                    made.laid.push(Vec::new());
                    continue;
                }
                Err(why) => {
                    if std::env::var_os("PG_FRAME_TRACE").is_some() { eprintln!("FRAME roll rejected {why}"); }
                }
            }
        }
        if !closed && matches!(end, End::Square)
            && let Some(result) = flush_mitre(parts, &run, fillet_legs(size, face), face, &mut made.log)
        {
            made.beads.push(result?);
            made.laid.push(Vec::new());
        } else {
            runs.push((run, closed));
        }
    }
    let has_mitre = !made.beads.is_empty();
    if runs.is_empty() && has_mitre { return Ok(made); }
    let stretches = supported_stretches(parts, &runs, &supports, fillet_legs(size, face), face, standard, end, outside_only, true, &mut made);
    let broken_ring = runs.iter().enumerate().any(|(i, (_, closed))| {
        *closed && !stretches.iter().any(|(k, s)| *k == i && s.closed)
    });
    if broken_ring {
        return Err(format!("incomplete exterior ring: {}", made.left_out.first().map_or("missing section", String::as_str)));
    }
    if stretches.is_empty() && made.beads.is_empty() {
        return Err(made.left_out.first().cloned().unwrap_or_else(|| "no supported inside corner".into()));
    }
    for (run_id, stretch) in stretches {
        // Residual fragments beside a completed mitre are subject to the
        // same sliver rule as fragments beside a full ordinary stretch.
        if has_mitre && !stretch.closed && stretch.long < MIN_RUN_LEGS * fillet_legs(size, face).into_iter().fold(0.0, f64::max) {
            made.left_out.push(format!("short contact beside a complete mitre ({:.2} mm)", stretch.long));
            continue;
        }
        let wall = if (stretch.closed || exterior_run) && stretch.post.is_none() {
            WrapStock::from_run(parts, &runs[run_id].0)
        } else { None };
        made.beads.push(deposit(&stretch, wall, &mut made.log)?);
        made.laid.push(stretch.lofts.iter().flat_map(|(_, tris)| corners(tris)).collect());
    }
    Ok(made)
}

/// The plain-profile construction uses one closed tool along an entire supported stretch. The
/// exposed side is the ruled surface between the two toe curves, extended into each parent
/// body. The other three sides are construction faces. After trimming, none may bound the weld.
pub fn weld_solids(parts: &[&Body], edges: &[ContactEdge], size: FilletSize, face: FilletFace, outside_only: bool, end: End) -> Result<ContactBeads, Why> {
    let _span = solidcraft_profile::span("weld", "weld_solids");
    if !matches!((face, end), (FilletFace::Flat, End::Square)) {
        return contact_fillets(parts, edges, size, face, outside_only, end);
    }
    let mut made = ContactBeads { share: 1.0, ..ContactBeads::default() };
    let t = std::time::Instant::now();
    let (all, supports, refused) = root_runs(parts, edges, outside_only);
    made.left_out = refused;
    let legs = fillet_legs(size, face);
    for (run, closed) in all {
        let started = std::time::Instant::now();
        match chamfered_run(parts, &run, legs) {
            Ok(bead) => {
                made.log.push(format!("kernel chamfer, {} edges, {:.3}s", run.len(), started.elapsed().as_secs_f64()));
                // the kernel's blend lays no sections of its own
                made.laid.push(Vec::new());
                made.beads.push(bead);
                continue;
            }
            Err(why) => made.log.push(format!("kernel chamfer refused after {:.3}s: {why}", started.elapsed().as_secs_f64())),
        }
        let stretches = weld_stretches(parts, &run, &supports, closed, legs, &mut made.left_out).map_err(|why| format!("{why}; made so far: {}", made.log.join("; ")))?;
        for stretch in stretches {
            let first = stretch.sections.first().ok_or("the weld has no first section")?.root;
            let last = stretch.sections.last().ok_or("the weld has no last section")?.root;
            let started = std::time::Instant::now();
            let (body, fitted, tool) = trim_weld(parts, &stretch)
                .map_err(|why| format!("curved weld from {:.2?} to {:.2?}: {why}; made so far: {}", arr(first), arr(last), made.log.join("; ")))?;
            made.log.push(format!(
                "curved weld from {:.2?} to {:.2?}, {} sections, {tool}, construction and trim {:.3}s",
                arr(first), arr(last), stretch.sections.len(), started.elapsed().as_secs_f64()
            ));
            made.share = fitted.iter().map(|s| s.share).fold(made.share, f64::min);
            made.laid.push(fitted.iter().map(|s| [arr(s.root), arr(s.plate_toe), arr(s.wall_toe)]).collect());
            made.beads.push(body);
        }
    }
    if made.beads.is_empty() {
        return Err(made.left_out.first().cloned().unwrap_or_else(|| "the selected contact has no exterior fillet run".into()));
    }
    made.log.push(format!("curved weld total {:.3}s", t.elapsed().as_secs_f64()));
    Ok(made)
}

/// The kernel's own chamfer of a run, where it fits: unite the run's parts, chamfer its root
/// edges with both legs, and keep what the chamfer added. Exact and fast (round 65: 0.03 s for a
/// straight upright, 0.2 s round a slanted bar, both one valid lump on every root point). The
/// kernel's blend keeps each leg on the face beside the edge, so a leg that runs on round a
/// tube's corner radius, or a corner on a curved seat, is refused and the section builder takes
/// the run.
// shortcut: equal legs only, since chamfer_sides names its sides by face, not by part; unequal
// legs go to the section builder until the sides are mapped to the parts.
fn chamfered_run(parts: &[&Body], run: &[Line], legs: [f64; 2]) -> Result<Body, Why> {
    if (legs[0] - legs[1]).abs() > 1e-9 {
        return Err("unequal legs".into());
    }
    let mut ids: Vec<usize> = run.iter().flat_map(|l| [l.rest, l.below]).collect();
    ids.sort_unstable();
    ids.dedup();
    let part = |i: usize| parts.get(i).copied().ok_or_else(|| format!("no part {i}"));
    let (&first, rest) = ids.split_first().ok_or("the run has no parts")?;
    let mut union = part(first)?.clone();
    for &i in rest {
        union = boolean(&union, part(i)?, BoolOp::Union).map_err(|e| format!("union: {e}"))?.ok_or("the union is empty")?;
    }
    if union.lumps().map_err(|e| format!("union: {e}"))?.len() != 1 {
        return Err("the parts do not unite into one body".into());
    }
    let picks: Vec<Vec3> = run.iter().map(|l| Vec3::from(l.out.0)).collect();
    let chamfered = chamfer_sides(&union, &picks, legs[0], ChamferSide::Distance(legs[1]), false).map_err(|e| format!("chamfer: {e}"))?;
    let bead = boolean(&chamfered, &union, BoolOp::Cut).map_err(|e| format!("chamfer less the parts: {e}"))?.ok_or("the chamfer added nothing")?;
    if bead.lumps().map_err(|e| format!("bead pieces: {e}"))?.len() != 1 {
        return Err("the chamfer added more than one piece".into());
    }
    check_kept(&bead).map_err(|e| format!("the chamfered bead: {e}"))?;
    if !bead.volume_at(1e-6).is_some_and(|v| v > 0.0) {
        return Err("the chamfered bead has no volume".into());
    }
    if let Some((p, _)) = run.iter().flat_map(|l| &l.at).find(|(p, _)| bead.face_within(Vec3::from(*p), TOUCH).ok().flatten().is_none()) {
        return Err(format!("the chamfer misses the root at {p:.2?}"));
    }
    Ok(bead)
}

#[derive(Clone, Copy)]
struct WeldSection {
    root: Vec3,
    tangent: Vec3,
    joint: bool,
    plate_toe: Vec3,
    wall_toe: Vec3,
    wall: usize,
    wall_face: usize,
    plate: usize,
    plate_face: Option<usize>,
    root_support: usize,
    root_face: Option<usize>,
    share: f64,
}

struct WeldStretch {
    sections: Vec<WeldSection>,
    roots: Vec<Vec3>,
    closed: bool,
}

impl WeldStretch {
    fn open(sections: Vec<WeldSection>) -> Self {
        Self { roots: sections.iter().map(|s| s.root).collect(), sections, closed: false }
    }
}

/// Walk the two toe curves on the trimmed bodies. A support handoff may put the plate toe on
/// the next body before the root crosses the same join, so include the other contact supports.
fn weld_section(parts: &[&Body], at: &Node, supports: &[usize], legs: [f64; 2]) -> Result<WeldSection, Why> {
    let [plate_dir, wall_dir] = at.legs.clone()?;
    let (plate_z, wall_z) = (legs[0] * length(plate_dir), legs[1] * length(wall_dir));
    let (plate_dir, wall_dir) = (unit(plate_dir).ok_or("the plate leg has no direction")?, unit(wall_dir).ok_or("the wall leg has no direction")?);
    let wall = parts.get(at.rest).ok_or("the resting part is missing")?;
    let known: Vec<_> = at.under.into_iter().collect();
    let available = |toe: &Toe| toe.share.min(toe.trim_share);
    let plate_toe = |share: f64| {
        let mut best = None::<(usize, Toe)>;
        for part in std::iter::once(at.below).chain(supports.iter().copied().filter(|&p| p != at.below && p != at.rest)) {
            let Some(body) = parts.get(part) else { continue };
            let hints = if part == at.below { &known[..] } else { &[] };
            let Some(q) = toe(body, hints, at.p, plate_dir, plate_z * share, at.t).filter(|t| !t.slid) else { continue };
            if best.as_ref().is_none_or(|(_, old)| available(&q) > available(old)) {
                best = Some((part, q));
            }
            if best.as_ref().is_some_and(|(_, q)| available(q) >= 1.0) {
                break;
            }
        }
        best.ok_or("the toe runs past the support")
    };
    // Keep the requested ratio when either foot reaches a trimmed stock edge. Solve both
    // feet again at the reduced size, since an interpolated toe would leave a curved face.
    let mut share = 1.0;
    for _ in 0..3 {
        let w = toe(wall, &at.walls, at.p, wall_dir, wall_z * share, at.t).filter(|t| !t.slid).ok_or("the toe runs past the wall")?;
        let (plate, p) = plate_toe(share)?;
        let allowed = available(&p).min(available(&w));
        if allowed >= 1.0 {
            let chord = sub(w.at, p.at);
            let height = length(cross(sub(at.p, p.at), chord)) / length(chord);
            let tolerance = wall.tolerance().max(parts.get(plate).ok_or("the weld support is missing")?.tolerance());
            if !height.is_finite() || height <= tolerance {
                return Err("the two supports close to a flush join with no weld section".into());
            }
            // [`section`]'s check: the leg angle cannot tell a corner from an outside edge (a
            // mitre's outside corner), but a chord whose middle is in a part is no fillet
            let middle = Vec3::from(add(at.p, scale(sub(scale(add(p.at, w.at), 0.5), at.p), 2.0 / 3.0)));
            if [at.rest, plate, at.below].iter().filter_map(|&i| parts.get(i)).any(|b| matches!(b.classify_point(middle), Ok(PointClass::Inside))) {
                return Err(OUTSIDE_CORNER.into());
            }
            return Ok(WeldSection {
                root: at.p.into(),
                tangent: at.t.into(),
                joint: at.joint,
                plate_toe: p.at.into(),
                wall_toe: w.at.into(),
                wall: at.rest,
                wall_face: at.walls[0],
                plate,
                plate_face: p.faces.last().copied(),
                root_support: at.below,
                root_face: at.under,
                share,
            });
        }
        share *= allowed;
        if share < MIN_SHARE {
            break;
        }
    }
    Err("the two supports could not carry the same share of the requested legs".into())
}

/// A point near a trim edge may be equally close to the support and its end face. If the
/// nearest choice rejects the section, try the other faces carrying the same root station.
fn weld_station(parts: &[&Body], line: &Line, supports: &[usize], current: &Node, inset: f64, legs: [f64; 2]) -> Result<WeldSection, Why> {
    let why = match weld_section(parts, current, supports, legs) {
        Ok(section) => return Ok(section),
        Err(why) => why,
    };
    let q = Vec3::from(add(current.p, scale(current.t, inset)));
    for part in std::iter::once(current.below).chain(supports.iter().copied().filter(|&p| p != current.below && p != current.rest)) {
        let Some(body) = parts.get(part) else { continue };
        let Ok(neighbors) = body.faces_within(q, TOUCH) else { continue };
        for (face, _) in neighbors {
            if part == current.below && current.under == Some(face) {
                continue;
            }
            let Some(n) = normal(body, face, current.p).filter(|&n| dot(n, current.t).abs() <= SAME_FACE) else { continue };
            let candidate = node_on_seat(parts, line, current.p, current.t, Some((part, face, n)), None);
            if let Ok(section) = weld_section(parts, &candidate, supports, legs) {
                return Ok(section);
            }
        }
    }
    Err(why)
}

/// Read the seam at actual points on the input edge; even a straight edge may cross a support
/// transition. Keep the end of a supported interval wherever it occurs along that edge.
/// An outside corner is left out with a notice in `left_out`, once per gap.
fn weld_stretches(parts: &[&Body], run: &[Line], supports: &[usize], closed: bool, legs: [f64; 2], left_out: &mut Vec<Why>) -> Result<Vec<WeldStretch>, Why> {
    let mut sections = Vec::new();
    let mut pending = Vec::new();
    let mut loop_roots = Vec::new();
    let mut previous_end = None::<Node>;
    let mut first_start = None::<Node>;
    for line in run {
        let rest = parts.get(line.rest).ok_or("the weld's resting part is missing")?;
        let curve = rest.edge_curve(line.edge).ok_or("the weld edge no longer exists")?;
        let [a, b] = curve.interval();
        let &(head, t0) = line.at.first().ok_or("the weld edge has no start")?;
        let pa = curve.point(a).ok_or("the root curve has no start")?;
        let pb = curve.point(b).ok_or("the root curve has no end")?;
        let near_a = pa.dist(Vec3::from(head));
        let near_b = pb.dist(Vec3::from(head));
        let forward = if (near_a - near_b).abs() > 1e-6 {
            near_a < near_b
        } else {
            curve.point(a + (b - a) * 0.001).is_some_and(|p| dot(arr(p - pa), t0) >= 0.0)
        };
        let [start, end] = if forward { [a, b] } else { [b, a] };
        let length = line.at.windows(2).map(|w| length(sub(w[1].0, w[0].0))).sum::<f64>();
        let count = ((length / 1.25).ceil() as usize).max(line.at.len().saturating_sub(1)).clamp(2, 128);
        let at = |u: f64| -> Result<(Node, f64), Why> {
            let param = start + (end - start) * u;
            let point = curve.point(param).map(arr).ok_or("the root curve does not evaluate")?;
            let direction = curve.tangent(param).map(arr).ok_or("the root curve has no tangent")?;
            let before = curve.point(start + (end - start) * (u - 0.001).max(0.0)).ok_or("the root curve does not evaluate before its station")?;
            let after = curve.point(start + (end - start) * (u + 0.001).min(1.0)).ok_or("the root curve does not evaluate after its station")?;
            let direction = if dot(direction, arr(after - before)) >= 0.0 { direction } else { scale(direction, -1.0) };
            let inset = if u <= 0.0 { END_INSET } else if u >= 1.0 { -END_INSET } else { 0.0 };
            Ok((node(parts, line, supports, if u == 0.0 { head } else { point }, direction, inset, None), inset))
        };
        let sample = |u| at(u).and_then(|(n, inset)| weld_station(parts, line, supports, &n, inset, legs));
        let mut last = None::<(f64, bool)>;
        for i in 0..=count {
            let u = i as f64 / count as f64;
            let (current, inset) = at(u)?;
            if closed { loop_roots.push(Vec3::from(current.p)); }
            let mitre = if i == 0 {
                if first_start.is_none() {
                    first_start = Some(current.clone());
                }
                previous_end.as_ref()
                    .filter(|last| close(last.p, current.p))
                    .and_then(|last| joined(last, &current))
                    .filter(|join| join.joint)
                    .and_then(|join| weld_section(parts, &join, supports, legs).ok())
            } else {
                None
            };
            if i == count {
                previous_end = Some(current.clone());
            }
            let here = mitre.map_or_else(|| weld_station(parts, line, supports, &current, inset, legs), Ok);
            if let Err(why) = &here && why == OUTSIDE_CORNER && last.is_none_or(|(_, had)| had) {
                left_out.push(format!("the bead at {:.2?}: {why}", current.p));
            }
            if let Some((prev, had_toes)) = last && had_toes != here.is_ok() && !closed {
                // Refine from the supported side. The cap uses this section, not the next vertex.
                let (mut inside, mut outside) = if had_toes { (prev, u) } else { (u, prev) };
                for _ in 0..8 {
                    let mid = 0.5 * (inside + outside);
                    if sample(mid).is_ok() { inside = mid; } else { outside = mid; }
                }
                if had_toes && inside > prev + 1e-6 {
                    if let Ok(end) = sample(inside) { put_section(&mut pending, end); }
                } else if !had_toes && inside < u - 1e-6 {
                    if let Ok(start) = sample(inside) {
                        if prev == 0.0 && start.root.dist(Vec3::from(head)) > TOUCH {
                            finish_weld_stretch(&mut sections, &mut pending);
                        }
                        put_section(&mut pending, start);
                    }
                }
            }
            last = Some((u, here.is_ok()));
            // A joint vertex has two incident supports. Let the next edge try the same point
            // before splitting the run on a missing end section.
            if let Ok(section) = here {
                put_section(&mut pending, section);
            } else if !closed && i > 0 && (i < count || pending.last().is_some_and(|s| s.root.dist(Vec3::from(current.p)) > TOUCH)) {
                finish_weld_stretch(&mut sections, &mut pending);
            }
        }
    }
    if closed {
        if let (Some(a), Some(b), Some(start)) = (&previous_end, &first_start, pending.first_mut())
            && close(a.p, b.p) && close(arr(start.root), b.p)
            && let Some(mut join) = joined(a, b).filter(|join| join.joint)
        {
            join.p = b.p;
            if let Ok(section) = weld_section(parts, &join, supports, legs) {
                *start = section;
            }
        }
        if pending.len() > 2 && pending.first().zip(pending.last()).is_some_and(|(a, b)| a.root.dist(b.root) < 1e-5) {
            pending.pop();
        }
        if pending.len() < 3 {
            return Err("the curved loop has fewer than three supported sections".into());
        }
    }
    if pending.len() >= 2 {
        sections.push(if closed { WeldStretch { sections: pending, roots: loop_roots, closed } } else { WeldStretch::open(pending) });
    }
    Ok(sections)
}

fn finish_weld_stretch(stretches: &mut Vec<WeldStretch>, pending: &mut Vec<WeldSection>) {
    let sections = std::mem::take(pending);
    if sections.len() >= 2 { stretches.push(WeldStretch::open(sections)); }
}

fn put_section(sections: &mut Vec<WeldSection>, section: WeldSection) {
    if let Some(last) = sections.last_mut() && (last.root.dist(section.root) < 1e-5 || (section.joint && close(arr(last.root), arr(section.root)))) {
        if section.joint || section.share > last.share { *last = section; }
    } else {
        sections.push(section);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WeldFace {
    Exposed,
    End,
    /// A construction face, by its side of the section row (1 = the side after the exposed chord).
    Tool(u8),
    Part { body: usize, face: usize },
    Unknown,
}

/// Cubic guides with one tangent at each station. Limit the handle length to the neighbouring
/// chords, so a short change of support cannot double the control polygon back on itself.
fn guide(points: &[Vec3], sharp_at: impl Fn(usize) -> bool, start: usize, end: usize, closed: bool) -> EdgeSpec {
    let n = points.len();
    let tangent = |i: usize, outgoing: bool| {
        let p = points[i];
        let sharp = sharp_at(i);
        let before = i.checked_sub(1).or_else(|| closed.then_some(n - 1)).filter(|_| !sharp || !outgoing).map(|k| p - points[k]);
        let after = (i + 1 < n).then_some(i + 1).or_else(|| closed.then_some(0)).filter(|_| !sharp || outgoing).map(|k| points[k] - p);
        match (before, after) {
            (Some(a), Some(b)) => (a.normalized().zip(b.normalized()).and_then(|(a, b)| (a + b).normalized()).unwrap_or(Vec3::ZERO), a.len().min(b.len())),
            (Some(a), None) | (None, Some(a)) => (a.normalized().unwrap_or(Vec3::ZERO), a.len()),
            (None, None) => (Vec3::ZERO, 0.0),
        }
    };
    let mut ctrl = vec![points[start % n]];
    for i in start..end {
        let (a, b) = (i % n, (i + 1) % n);
        let ((da, la), (db, lb)) = (tangent(a, true), tangent(b, false));
        ctrl.extend([points[a] + da * (la / 3.0), points[b] - db * (lb / 3.0), points[b]]);
    }
    EdgeSpec::Chain { degree: 3, ctrl: ctrl.into() }
}

/// A tool with the same exposed chord as the wide tool, but with all four longitudinal
/// guides inside the nearby material at each solved section. A wide rear profile can cross
/// a hollow tube's wall and leave its sacrificial skin in the bore.
fn material_weld_row(parts: &[&Body], s: &WeldSection) -> Result<[Vec3; 4], Why> {
    let along = (s.wall_toe - s.plate_toe).normalized().ok_or("the toes have no separation")?;
    backed_row(parts, s, [along * -1.0, along])
}

/// [`material_weld_row`] with the way the face is carried past each toe (the plate's, then the
/// wall's): along the chord for a flat face, along a crowned face's end piece otherwise.
fn backed_row(parts: &[&Body], s: &WeldSection, past: [Vec3; 2]) -> Result<[Vec3; 4], Why> {
    let span = s.wall_toe - s.plate_toe;
    let plate = (s.plate_toe - s.root).normalized().ok_or("the support leg has no direction")?;
    let wall = (s.wall_toe - s.root).normalized().ok_or("the wall leg has no direction")?;
    let reach = (span.len() * 0.1).min(0.65);
    let material = |p: Vec3, owners: &[usize]| {
        let classes: Vec<_> = owners.iter().filter_map(|&i| parts.get(i)?.classify_point(p).ok()).collect();
        if classes.contains(&PointClass::Inside) { PointClass::Inside }
        else if classes.contains(&PointClass::OnBoundary) { PointClass::OnBoundary }
        else { PointClass::Outside }
    };
    // Test a short contiguous interval next to the requested point. This avoids jumping
    // across a thin cavity to a remote face of the same stock body. The first steps may still
    // be on the toe's own face (0.016 mm at 22.5° is 0.006 mm deep, within tolerance): they are
    // passed over until the first one inside.
    let buried = |from: Vec3, direction: Vec3, owners: &[usize]| {
        let direction = direction.normalized()?;
        let mut last = None;
        for step in [0.025, 0.05, 0.1, 0.2, 0.35, 0.55, 0.75, 1.0] {
            let p = from + direction * (reach * step);
            match material(p, owners) {
                PointClass::Inside => last = Some(p),
                PointClass::OnBoundary if last.is_none() => {}
                _ => break,
            }
        }
        last
    };
    let seat = [s.plate, s.root_support];
    let standing = [s.wall];
    let a = buried(s.plate_toe, past[0], &seat).ok_or("the exposed chord leaves the support beyond its toe")?;
    let b = buried(s.wall_toe, past[1], &standing).ok_or("the exposed chord leaves the wall beyond its toe")?;
    let c = buried(s.root, wall - plate * 2.0, &standing).ok_or("no wall material backs the weld root")?;
    let d = buried(s.root, plate - wall * 2.0, &seat).ok_or("no support material backs the weld root")?;
    Ok([a, b, c, d])
}

/// A toe at the edge of a bounded face may have no material past it on the chord. Try
/// preserving the ratio while finding the greatest nearby section whose tool can be buried.
/// The solved toes and reduction are reported with the shape that actually gets built.
fn backed_weld_section(parts: &[&Body], s: &WeldSection) -> Result<([Vec3; 4], WeldSection), Why> {
    let why = match material_weld_row(parts, s) {
        Ok(row) => return Ok((row, *s)),
        Err(why) => why,
    };
    if s.share >= 1.0 {
        return Err(why);
    }
    let plate = *parts.get(s.plate).ok_or("the weld support is missing")?;
    let wall = *parts.get(s.wall).ok_or("the weld wall is missing")?;
    let plate_hints: Vec<_> = s.plate_face.into_iter().collect();
    let plate_leg = s.plate_toe - s.root;
    let wall_leg = s.wall_toe - s.root;
    let plate_dir = unit(arr(plate_leg)).ok_or("the support leg has no direction")?;
    let wall_dir = unit(arr(wall_leg)).ok_or("the wall leg has no direction")?;
    for scale in [0.995, 0.98, 0.95, 0.9] {
        let share = s.share * scale;
        let Some(p) = toe(plate, &plate_hints, arr(s.root), plate_dir, plate_leg.len() * scale, arr(s.tangent)).filter(|toe| !toe.slid) else { continue };
        let Some(w) = toe(wall, &[s.wall_face], arr(s.root), wall_dir, wall_leg.len() * scale, arr(s.tangent)).filter(|toe| !toe.slid) else { continue };
        if p.trim_share < 1.0 || w.trim_share < 1.0 {
            continue;
        }
        let adjusted = WeldSection { plate_toe: p.at.into(), wall_toe: w.at.into(), share, ..*s };
        if let Ok(row) = material_weld_row(parts, &adjusted) {
            return Ok((row, adjusted));
        }
    }
    Err(why)
}

/// Keep the exposed face between the actual toes. The extension turns into the donor at each
/// toe, so a rounded face or a stock boundary cannot force the exposed chord out into air.
fn folded_weld_row(parts: &[&Body], s: &WeldSection, shared_back: bool, supports: &[usize]) -> Result<Vec<Vec3>, Why> {
    let reach = (s.plate_toe.dist(s.wall_toe) * 0.1).min(0.65);
    // Build every point in the plane of the root and both toes. A mitre or an end station
    // solves its toes off the plane normal to the root tangent: a tangent-normal row is then
    // not planar (the end cap will not sew) and its winding about the root is distorted.
    let plane = section_normal(s).ok_or("the toes and root do not span a section")?;
    let bury = |at: Vec3, face_point: Vec3, bias: Vec3, owners: &[usize]| {
        owners.iter().find_map(|&owner| {
            let body = *parts.get(owner)?;
            let toward_root = bias.normalized()?;
            let nearby = body.faces_within(face_point, TOUCH).ok()?;
            nearby.iter().find_map(|&(face, _)| {
                let n = body.face_normal_at(face, face_point).ok().flatten()?;
                [0.25, 0.8, 1.5].into_iter().find_map(|lean| {
                    // Keep the extension in the plane of this section, including at a mitre.
                    let inward = toward_root * lean - n;
                    let direction = (inward - plane * inward.dot(plane)).normalized()?;
                    [1.0, 0.5, 0.25, 0.125].into_iter().find_map(|scale| {
                        let step = direction * (reach * scale);
                        let inside = |p| matches!(body.classify_point(p), Ok(PointClass::Inside));
                        (inside(at + step * 0.5) && inside(at + step)).then_some(at + step)
                    })
                })
            })
        })
    };
    let seat = [s.plate, s.root_support];
    let wall = [s.wall];
    let floor_direction = s.plate_toe - s.root;
    let wall_direction = s.wall_toe - s.root;
    // Carry the exposed chord a little past each toe into the stock, as the wide tool does, so
    // the chord face crosses the support there. A toe rail lying on the support's surface
    // leaves the cut an edge on a face: SMLib then refuses the radial order, leaves the
    // intersection loop open or keeps void faces. Keep the toe itself where the chord leaves
    // the stock at once (a support's end, a strongly convex toe).
    let along = (s.wall_toe - s.plate_toe).normalized().ok_or("the toes have no separation")?;
    let past = |toe: Vec3, direction: Vec3, owners: &[usize]| {
        let inside = |p| owners.iter().any(|&i| parts.get(i).is_some_and(|body| matches!(body.classify_point(p), Ok(PointClass::Inside))));
        [0.5, 0.25, 0.1].into_iter().map(|k| reach * k).find(|&e| inside(toe + direction * (e * 0.5)) && inside(toe + direction * e)).map_or(toe, |e| toe + direction * e)
    };
    let plate_end = past(s.plate_toe, along * -1.0, &seat);
    let wall_end = past(s.wall_toe, along, &wall);
    let a = bury(plate_end, s.plate_toe, floor_direction * -1.0, &seat).ok_or("cannot turn the toe into the supporting stock")?;
    let b = bury(wall_end, s.wall_toe, wall_direction * -1.0, &wall).ok_or("cannot turn the toe into the wall stock")?;
    if shared_back {
        // The root can straddle two trimmed faces, with no room for one rear rail in each
        // stock independently. Instead close both sides on a common rail behind the root.
        // Check actual material at the station and require that the section encloses the root.
        // Start behind the toes and sweep the whole section plane. Near a flush join or where a
        // buried toe point leans past the root, the toes say little about where the stock lies;
        // material and the winding about the root decide.
        let back = (s.root * 2.0 - a - b).normalized().ok_or("the root has no rear direction")?;
        let side = plane.cross(back);
        // Any support of the stretch can hold the rail: at a handoff the stock behind the root
        // may belong to the next tube rather than to this section's own pair.
        let center = |p| {
            [s.root_support, s.plate, s.wall].into_iter().chain(supports.iter().copied()).any(|i| parts.get(i).is_some_and(|body| {
                matches!(body.classify_point(p), Ok(PointClass::Inside))
            }))
        };
        let (mut in_air, mut open) = (0, 0);
        for k in std::iter::once(0).chain((1..12).flat_map(|k| [k, -k])).chain(std::iter::once(12)) {
            let turn = (k as f64 * 15.0).to_radians();
            let Some(direction) = (back * turn.cos() + side * turn.sin()).normalized() else { continue };
            for scale in [0.20, 0.40, 0.70, 1.0, 0.10, 0.05] {
                let rear = s.root + direction * (reach * scale);
                let row = vec![plate_end, wall_end, b, rear, a];
                if !(center(rear) && center((rear + s.root) * 0.5)) {
                    in_air += 1;
                } else if !section_encloses_root(&row, s) {
                    open += 1;
                } else {
                    return Ok(row);
                }
            }
        }
        return Err(format!("no material-backed common rail encloses the root ({in_air} rear points outside the stock, {open} sections not enclosing the root)"));
    }
    // At the root, use the normal of the face a little out along the leg. The root itself
    // belongs to multiple faces and their normals can point into the wrong side of the joint.
    let floor_probe = s.root + floor_direction * 0.04;
    let wall_probe = s.root + wall_direction * 0.04;
    let c = bury(s.root, wall_probe, wall_direction, &wall).ok_or("cannot back the wall at the root")?;
    let d = bury(s.root, floor_probe, floor_direction, &seat).ok_or("cannot back the support at the root")?;
    Ok(vec![plate_end, wall_end, b, c, d, a])
}

/// How far a section's flat face must turn out from its chord at each toe to leave both parts at
/// [`MIN_TOE`] or more: [`face_turn`]'s rule for the cut bead, read from each part's normal at
/// its toe. 0 where the flat face does as it is. Past a corner of 135°, and where both toes have
/// run on over a corner radius onto flush flats (two tubes' corners at a mitre), the flat face
/// lies down on the parts: there its plane is the parts' own, the tool's edges lie in their faces
/// and the cut leaves slivers of the tool along them (round 64: 0.0069 mm² at each run end).
fn section_crown(parts: &[&Body], s: &WeldSection) -> f64 {
    let (Some(plane), Some(along)) = (section_normal(s), (s.wall_toe - s.plate_toe).normalized()) else { return 0.0 };
    // the angle the face leaves a part at, at its toe: the steepest of the faces the toe lies on,
    // so a toe on a sharp edge reads its own face and not the part's end
    let leaves = |part: usize, toe: Vec3, way: Vec3| {
        let body = *parts.get(part)?;
        body.faces_within(toe, TOUCH).ok()?.into_iter().filter_map(|(face, _)| {
            let n = body.face_normal_at(face, toe).ok().flatten()?;
            let n = (n - plane * n.dot(plane)).normalized()?;
            Some(way.dot(n).clamp(-1.0, 1.0).asin())
        }).max_by(f64::total_cmp)
    };
    match (leaves(s.plate, s.plate_toe, along), leaves(s.wall, s.wall_toe, along * -1.0)) {
        (Some(a), Some(b)) => (MIN_TOE - a.min(b)).clamp(0.0, MAX_CROWN),
        _ => 0.0,
    }
}

/// A section's face laid in [`FACE_PIECES`] between its toes ([`face_at`]'s arc, in space).
struct CrownFace {
    /// The face's points between the toes, from the plate's toe to the wall's.
    inner: Vec<Vec3>,
    /// Its middle.
    apex: Vec3,
    /// From each toe (the plate's, the wall's) along the face's end piece into the face.
    from: [Vec3; 2],
}

fn crown_face(s: &WeldSection, turn: f64) -> Option<CrownFace> {
    let plane = section_normal(s)?;
    let span = s.wall_toe - s.plate_toe;
    let along = span.normalized()?;
    let chord = span.len();
    // out from the chord, away from the root
    let out = plane.cross(along);
    let out = if out.dot((s.plate_toe + s.wall_toe) * 0.5 - s.root) < 0.0 { out * -1.0 } else { out };
    let at = |share: f64| {
        if turn <= 1e-6 {
            return s.plate_toe + along * (chord * share);
        }
        let r = 0.5 * chord / turn.sin();
        let angle = turn * (2.0 * share - 1.0);
        s.plate_toe + along * (0.5 * chord + r * angle.sin()) + out * (r * (angle.cos() - turn.cos()))
    };
    let inner: Vec<Vec3> = (1..FACE_PIECES).map(|i| at(i as f64 / FACE_PIECES as f64)).collect();
    let from = [(*inner.first()? - s.plate_toe).normalized()?, (*inner.last()? - s.wall_toe).normalized()?];
    Some(CrownFace { inner, apex: at(0.5), from })
}

/// The unit normal of the plane through the root and both toes, on the root tangent's side.
fn section_normal(s: &WeldSection) -> Option<Vec3> {
    let n = (s.plate_toe - s.root).cross(s.wall_toe - s.root);
    (n * n.dot(s.tangent).signum()).normalized()
}

fn section_encloses_root(row: &[Vec3], s: &WeldSection) -> bool {
    // Signed winding about the root, measured in the section's own plane. Reject a boundary
    // hit and a folded or inverted section.
    let Some(n) = section_normal(s) else { return false };
    let mut winding = 0.0;
    for (a, b) in row.iter().zip(row.iter().cycle().skip(1)) {
        let (a, b) = (*a - s.root, *b - s.root);
        let (a, b) = (a - n * a.dot(n), b - n * b.dot(n));
        let cross = a.cross(b).dot(n);
        let dot = a.dot(b);
        if a.len() <= 1e-8 || b.len() <= 1e-8 || (cross.abs() <= 1e-12 && dot <= 0.0) {
            return false;
        }
        winding += cross.atan2(dot);
    }
    (winding.abs() - std::f64::consts::TAU).abs() < 1e-3
}

#[derive(Clone, Copy)]
enum WeldToolProfile { SharedBack, Folded, Backed, Wide }

/// `crowns`: each section's [`section_crown`], for a tool whose face is laid crowned in
/// [`FACE_PIECES`] (every row then has that many face sides, flat where its crown is 0); `None`
/// for the flat face on its one chord.
fn weld_tool(parts: &[&Body], stretch: &WeldStretch, profile: WeldToolProfile, crowns: Option<&[f64]>) -> Result<(Body, Vec<Vec<WeldFace>>, Vec<WeldSection>), Why> {
    let supports: Vec<_> = stretch.sections.iter().flat_map(|s| [s.plate, s.wall, s.root_support]).collect();
    let fitted = stretch.sections.iter().enumerate().map(|(i, s)| {
        // The crowned face runs on past each toe along its own end piece, so it crosses the part
        // there at an angle (17° or more) instead of lying in the part's face.
        let crowned = |turn: f64| -> Result<(Vec<Vec3>, WeldSection), Why> {
            let face = crown_face(s, turn).ok_or("the toes and root do not span a crowned face")?;
            let (ends, back) = match profile {
                WeldToolProfile::Wide => {
                    let reach = s.plate_toe.dist(s.wall_toe) * 0.65;
                    let inward = (s.root - face.apex) * 2.5;
                    let a = s.plate_toe - face.from[0] * reach;
                    let b = s.wall_toe - face.from[1] * reach;
                    ([a, b], vec![b + inward, a + inward])
                }
                WeldToolProfile::Backed => {
                    let [a, b, c, d] = backed_row(parts, s, [face.from[0] * -1.0, face.from[1] * -1.0])?;
                    ([a, b], vec![c, d])
                }
                _ => return Err("this tool has no crowned face".into()),
            };
            let mut row = vec![ends[0]];
            row.extend(face.inner);
            row.push(ends[1]);
            row.extend(back);
            Ok((row, *s))
        };
        let row = match (crowns, profile) {
            (Some(turns), _) => crowned(turns.get(i).copied().unwrap_or(0.0)),
            (None, profile) => match profile {
            WeldToolProfile::SharedBack => folded_weld_row(parts, s, true, &supports).map(|row| (row, *s)),
            WeldToolProfile::Folded => folded_weld_row(parts, s, false, &supports).map(|row| (row, *s)),
            WeldToolProfile::Backed => backed_weld_section(parts, s).map(|(row, section)| (row.to_vec(), section)),
            WeldToolProfile::Wide => {
                let span = s.wall_toe - s.plate_toe;
                let inward = (s.root - (s.plate_toe + s.wall_toe) * 0.5) * 2.5;
                let a = s.plate_toe - span * 0.65;
                let b = s.wall_toe + span * 0.65;
                Ok((vec![a, b, b + inward, a + inward], *s))
            }
            },
        };
        row.map_err(|why| format!("tool profile at {:.2?}: {why}", arr(s.root)))
    }).collect::<Result<Vec<_>, Why>>()?;
    let (rows, sections): (Vec<_>, Vec<_>) = fitted.into_iter().unzip();
    let first = rows.first().ok_or("the weld has no section")?;
    let n = rows.len();
    let sides = first.len();
    // The full polygon gives the winding even where a folded lip lies nearly along the roof.
    let signed: f64 = (1..sides - 1).map(|i| (first[i] - first[0]).cross(first[i + 1] - first[0]).dot(stretch.sections[0].tangent)).sum();
    if !signed.is_finite() || signed.abs() < 1e-9 {
        return Err("the toes and root do not enclose a weld section".into());
    }
    let orient = signed.signum();
    let rail: Vec<Vec<Vec3>> = (0..sides).map(|k| rows.iter().map(|r| r[k]).collect()).collect();
    let end = if stretch.closed { n } else { n - 1 };
    let mut breaks = vec![0];
    breaks.extend((1..end).filter(|&i| stretch.sections[i].joint));
    if stretch.closed && breaks.len() == 1 {
        breaks.push(n / 2);
    }
    breaks.push(end);
    let mut faces = Vec::new();
    let mut roles = Vec::new();
    let line = |a, b| EdgeSpec::Line { a, b };
    let orient_loop = |mut edges: Vec<EdgeSpec>, sign: f64| {
        if sign < 0.0 { edges = edges.iter().rev().map(EdgeSpec::reversed).collect(); }
        vec![edges]
    };
    for span in breaks.windows(2) {
        let (i, j) = (span[0], span[1]);
        let guides: Vec<_> = rail.iter().map(|points| guide(points, |k| sections[k].joint, i, j, stretch.closed)).collect();
        for a in 0..sides {
            let b = (a + 1) % sides;
            let u = (i + j) / 2;
            let middle = &rows[u % n];
            let normal = (middle[b] - middle[a]).cross(stretch.sections[u % n].tangent) * orient;
            faces.push(FaceSpec {
                loops: orient_loop(vec![line(rows[i][a], rows[i][b]), guides[b].clone(), line(rows[j % n][b], rows[j % n][a]), guides[a].reversed()], orient),
                surface: SurfSpec::Ruled { a: guides[a].clone(), b: guides[b].clone() },
                probe: Some(((middle[a] + middle[b]) * 0.5, normal)),
            });
            let face_sides = if crowns.is_some() { FACE_PIECES } else { 1 };
            roles.push(if a < face_sides { WeldFace::Exposed } else { WeldFace::Tool(a as u8) });
        }
    }
    if !stretch.closed {
        for (row, sign) in [(first, -orient), (&rows[n - 1], orient)] {
            let edges = (0..sides).map(|i| line(row[i], row[(i + 1) % sides])).collect();
            faces.push(FaceSpec { loops: orient_loop(edges, sign), surface: SurfSpec::Plane, probe: None });
            roles.push(WeldFace::End);
        }
    }
    let (tool, order) = sew_touching_traced(&faces).map_err(|e| format!("the tool's paired guides do not close: {e}"))?;
    let order = order.ok_or("the tool has no face history")?;
    Ok((tool, order.iter().map(|&i| vec![roles.get(i).copied().unwrap_or(WeldFace::Unknown)]).collect(), sections))
}

fn weld_face_history(body: &Body, previous: &[Vec<WeldFace>], stock: &[Vec<WeldFace>]) -> Result<Vec<Vec<WeldFace>>, Why> {
    use solidcraft_kernel::history::FaceOrigin;
    let history = body.history().ok_or("the trimmed solid has no face history")?;
    Ok(history.faces.iter().map(|f| {
        let mut roles = Vec::new();
        for origin in &f.origins {
            let source = match *origin {
                FaceOrigin::Face { operand: 0, face } => previous.get(face),
                FaceOrigin::Face { operand: 1, face } => stock.get(face),
                _ => None,
            };
            if let Some(source) = source {
                roles.extend(source.iter().copied());
            } else {
                roles.push(WeldFace::Unknown);
            }
        }
        if roles.is_empty() { roles.push(WeldFace::Unknown); }
        roles
    }).collect())
}

fn cut_weld_tool(
    parts: &[&Body], mut body: Body, mut faces: Vec<Vec<WeldFace>>, order: impl IntoIterator<Item = usize>,
    window: Option<(&Body, [Vec3; 2])>,
) -> Result<(Body, Vec<Vec<WeldFace>>), Why> {
    let mut localized = false;
    for part in order {
        let stock = *parts.get(part).ok_or("the weld support is missing")?;
        let mut stock_roles: Vec<_> = (0..stock.face_count()).map(|face| vec![WeldFace::Part { body: part, face }]).collect();
        let clipped;
        let stock = if let Some((clip, [lo, hi])) = window {
            let bounds = stock.exact_bounds().map_err(|e| format!("support {part} bounds: {e}"))?;
            if bounds.min.min(lo) != lo || bounds.max.max(hi) != hi {
                clipped = boolean(stock, clip, BoolOp::Intersect).map_err(|e| format!("localize support {part}: {e}"))?
                    .ok_or_else(|| format!("support {part} is outside the weld window"))?;
                // Window caps have no stock role and cannot be accepted as attachment faces.
                stock_roles = weld_face_history(&clipped, &stock_roles, &[])?;
                localized = true;
                &clipped
            } else {
                stock
            }
        } else {
            stock
        };
        let cut = boolean(&body, stock, BoolOp::Cut).map_err(|e| format!("cut by support {part}: {e}"))?.ok_or_else(|| format!("support {part} consumed the entire weld"))?;
        faces = weld_face_history(&cut, &faces, &stock_roles)?;
        body = cut;
    }
    if window.is_some() && !localized {
        return Err("the complete supports already fit in the weld window".into());
    }
    Ok((body, faces))
}

fn trim_weld(parts: &[&Body], stretch: &WeldStretch) -> Result<(Body, Vec<WeldSection>, &'static str), Why> {
    let mut support_ids: Vec<_> = stretch.sections.iter().flat_map(|s| [s.plate, s.wall, s.root_support]).collect();
    support_ids.sort_unstable();
    support_ids.dedup();
    let accepted = |(body, faces)| select_weld_solid(body, faces, stretch, &support_ids);
    // Every tool gets the same three cuts: a buried-rail tool can meet the same open
    // intersection loop at a shared root as the wide one.
    let cuts = |tool: Body, sources: Vec<Vec<WeldFace>>| -> Result<Body, Why> {
        let first = match cut_weld_tool(parts, tool.clone(), sources.clone(), support_ids.iter().copied(), None).and_then(accepted) {
            Ok(bead) => return Ok(bead),
            Err(why) => why,
        };
        // At a shared root, order can change how SMLib imprints a coincident boundary. A candidate
        // refusal also gets the retry, since a successful cut alone proves little about the bead.
        let second = match cut_weld_tool(parts, tool.clone(), sources.clone(), support_ids.iter().rev().copied(), None).and_then(accepted) {
            Ok(bead) => return Ok(bead),
            Err(why) => why,
        };
        // Restrict long stock to a window strictly larger than the entire tool. Its artificial
        // faces cannot intersect the tool, so the exact material within it is unchanged.
        let bounds = tool.exact_bounds().map_err(|e| format!("tool bounds: {e}"))?;
        let padding = (bounds.max.dist(bounds.min) * 0.02).max(10.0 * tool.tolerance()).max(0.5);
        let margin = Vec3::new(padding, padding, padding);
        let lo = bounds.min - margin;
        let hi = bounds.max + margin;
        let window = box_solid(lo, hi).map_err(|e| format!("weld window: {e}"))?;
        cut_weld_tool(parts, tool, sources, support_ids.iter().copied(), Some((&window, [lo, hi])))
            .and_then(accepted)
            .map_err(|third| format!("{first}; reverse cut: {second}; local supports: {third}"))
    };
    // A stretch whose flat face would lie down on a part somewhere ([`section_crown`]) gets the
    // crowned tools first; the flat ones stay as the fallback they were.
    let turns: Vec<f64> = stretch.sections.iter().map(|s| section_crown(parts, s)).collect();
    let crowned = turns.iter().any(|&turn| turn > 1e-6);
    let mut tools = Vec::new();
    if crowned {
        tools.extend([("crowned material-backed tool", WeldToolProfile::Backed, true), ("crowned wide tool", WeldToolProfile::Wide, true)]);
    }
    tools.extend([
        ("shared rear rail", WeldToolProfile::SharedBack, false),
        ("folded tool", WeldToolProfile::Folded, false),
        ("material-backed tool", WeldToolProfile::Backed, false),
        ("wide tool", WeldToolProfile::Wide, false),
    ]);
    let mut failures = Vec::new();
    for (name, profile, crown) in tools {
        match weld_tool(parts, stretch, profile, crown.then_some(&turns[..])).and_then(|(tool, sources, sections)| cuts(tool, sources).map(|body| (body, sections, name))) {
            Ok(bead) => return Ok(bead),
            Err(why) => failures.push(format!("{name}: {why}")),
        }
    }
    Err(failures.join("; "))
}

fn select_weld_solid(body: Body, faces: Vec<Vec<WeldFace>>, stretch: &WeldStretch, support_ids: &[usize]) -> Result<Body, Why> {
    let lumps = body.lumps().map_err(|e| format!("weld components: {e}"))?;
    let candidates = if lumps.len() == 1 { vec![(body, faces)] } else {
        lumps.into_iter().map(|lump| weld_face_history(&lump, &faces, &[]).map(|f| (lump, f))).collect::<Result<Vec<_>, _>>()?
    };
    let mut accepted = None;
    let mut rejected = Vec::new();
    for (i, (candidate, faces)) in candidates.into_iter().enumerate() {
        let attaches = |body, face| faces.iter().flatten().any(|f| *f == WeldFace::Part { body, face });
        let missing: Vec<_> = support_ids.iter().copied().filter(|&part| !stretch.sections.iter().any(|s| {
                (s.wall == part && attaches(part, s.wall_face))
                    || (s.plate == part && s.plate_face.is_some_and(|face| attaches(part, face)))
                    || (s.root_support == part && s.root_face.is_some_and(|face| attaches(part, face)))
        })).collect();
        let no_face = !faces.iter().flatten().any(|f| *f == WeldFace::Exposed);
        let tool_faces = faces.iter().filter(|f| f.iter().any(|r| matches!(r, WeldFace::Tool(_)))).count();
        let unknown_faces = faces.iter().filter(|f| f.contains(&WeldFace::Unknown)).count();
        let on_root: Vec<_> = stretch.roots.iter().map(|&p| candidate.face_within(p, TOUCH).ok().flatten().is_some()).collect();
        let missed_root = stretch.roots.iter().zip(&on_root).enumerate().find(|(_, (_, on))| !**on).map(|(j, (p, _))| (j, p));
        if no_face || tool_faces != 0 || unknown_faces != 0 || !missing.is_empty() || missed_root.is_some() {
            let first_miss = missed_root.map_or_else(|| "none".into(), |(j, &p)| format!("{} at {:.2?}", j + 1, arr(p)));
            // Where each leftover construction face lies, and which side of the section row it
            // came from, so a surviving face can be traced to the rail that left the stock.
            let leftovers: Vec<String> = faces.iter().enumerate().filter_map(|(face, roles)| {
                let side = roles.iter().find_map(|r| if let WeldFace::Tool(k) = r { Some(*k) } else { None })?;
                let points: Vec<Vec3> = candidate.face_edge_polylines(face).into_iter().flatten().collect();
                let first = *points.first()?;
                let (lo, hi) = points.iter().fold((first, first), |(lo, hi), &p| (lo.min(p), hi.max(p)));
                let area = candidate.face_area(face).ok().flatten().unwrap_or(f64::NAN);
                // Probe only (local branch): the witness for sorting a sliver as crossing,
                // contact or unresolved: its plane, its exact z span and how many faces it merged.
                let n = candidate.face_normal_at(face, first).ok().flatten().map_or([f64::NAN; 3], arr);
                Some(format!("side {side} area {area:.4} from {:.2?} to {:.2?} z {:.4}..{:.4} normal {n:.3?} origins {}", arr(lo), arr(hi), lo.z, hi.z, roles.len()))
            }).take(6).collect();
            let volume = candidate.volume_at(1e-6).unwrap_or(f64::NAN);
            rejected.push(format!(
                "piece {}: exposed face {}, {tool_faces} construction faces, {unknown_faces} untracked faces, unattached supports {missing:?}, first missed root {first_miss}, roots on it {}/{}, volume {volume:.4}, construction [{}]",
                i + 1, !no_face, on_root.iter().filter(|&&on| on).count(), on_root.len(), leftovers.join(", ")
            ));
            continue;
        }
        if accepted.replace(candidate).is_some() {
            return Err("more than one solid follows the same weld root".into());
        }
    }
    accepted.ok_or_else(|| format!("no solid follows the entire root with an exposed bead face and both attached supports ({})", rejected.join("; ")))
}

/// One root of a run, for a builder that cuts the bead from the parts ([`contact_roots`]).
#[derive(Debug, Clone, Copy)]
pub struct Root {
    pub rest: usize,
    pub below: usize,
    /// The exposed face under the middle of the root, excluding buried cuts.
    pub support_face: usize,
    /// The resting part's face that rises off the part below along `edge`.
    pub wall: usize,
    pub edge: usize,
    /// Where the run enters the edge.
    pub start: [f64; 3],
    /// The edge's middle, and the way out from under the seat there.
    pub out: ([f64; 3], [f64; 3]),
}

/// The roots [`contact_fillets`] lays its beads along, chained into runs (each with whether it
/// closes on itself), and why each edge that is no root is left out.
// shortcut: reads the roots as contact_fillets' first lines do; one shared reader when the cut
// builder (pg-test-frame 6) replaces the lofts
pub fn contact_roots(parts: &[&Body], edges: &[ContactEdge], outside_only: bool) -> (Vec<(Vec<Root>, bool)>, Vec<Why>) {
    let (all, _, left_out) = root_runs(parts, edges, outside_only);
    let root = |l: &Line| Some(Root { rest: l.rest, below: l.below, support_face: l.support_face, wall: l.wall, edge: l.edge, start: l.at.first()?.0, out: l.out });
    (all.into_iter().map(|(run, closed)| (run.iter().filter_map(root).collect(), closed)).collect(), left_out)
}

#[allow(clippy::type_complexity)]
fn root_runs(parts: &[&Body], edges: &[ContactEdge], outside_only: bool) -> (Vec<(Vec<Line>, bool)>, Vec<usize>, Vec<Why>) {
    let mut rested_on: Vec<usize> = edges.iter().map(|e| e.on).collect();
    // The owner at the midpoint need not carry both ends. Include the other
    // member even when it has no edge midpoint of its own in this selection.
    let touches: Vec<_> = parts.iter().map(|body| crate::weld_touch::Touch::new(body)).collect();
    for e in edges {
        let Some(curve) = parts.get(e.part).and_then(|p| p.edge_curve(e.edge)) else { continue };
        let [a, b] = curve.interval();
        for s in [0.25, 0.75] {
            let Some(q) = curve.point(a + s * (b - a)) else { continue };
            if touches.get(e.on).is_some_and(|body| body.near(q, TOUCH).is_some()) {
                continue;
            }
            if let Some((_, id)) = touches.iter().enumerate().filter(|(id, _)| *id != e.part)
                .filter_map(|(id, p)| p.near(q, TOUCH).map(|(d, _)| (d, id)))
                .min_by(|x, y| x.0.total_cmp(&y.0))
            {
                rested_on.push(id);
            }
        }
    }
    rested_on.sort_unstable();
    rested_on.dedup();
    let mut lines = Vec::new();
    let mut left_out = Vec::new();
    // (each edge on a thread of its own: what is left to the kernel is asked of different parts)
    let resolved = solidcraft_kernel::map_on_threads(edges, usize::MAX, |&e| resolve(parts, &touches, e, &rested_on));
    for (found, &e) in resolved.into_iter().zip(edges) {
        match found.unwrap_or_else(|| resolve(parts, &touches, e, &rested_on)) {
            Ok(Some(line)) if !lines.iter().any(|other: &Line| (other.rest, other.edge) == (line.rest, line.edge)) => lines.push(line),
            Ok(_) => {}
            Err(why) => left_out.push(why),
        }
    }
    if outside_only {
        let mut bore = exterior_bores(parts, &lines).into_iter();
        lines.retain(|_| !bore.next().unwrap_or(false));
    }
    (runs(lines), rested_on, left_out)
}

// A disposable strip for the editor. Its stations follow the selected
// trims. Only the exact builder fits the legs to the stock and handles
// intersections. Keep the samples across slider edits, never the mesh.
#[derive(Default)]
pub(crate) struct DraftPath(Vec<Vec<[Vec3;3]>>);

impl DraftPath {
    pub(crate) fn read(parts: &[&Body], edges: &[ContactEdge], around: bool) -> Self {
        let groups: Vec<_> = edges.chunk_by(|a,b| a.part==b.part).collect();
        let paths = solidcraft_kernel::map_on_threads(&groups, contact_workers(), |group| {
            Self::read_group(parts,group,around)
        });
        let mut spans = Vec::new();
        for (group,path) in groups.into_iter().zip(paths) {
            spans.extend(path.unwrap_or_else(|| Self::read_group(parts,group,around)).0);
        }
        Self(spans)
    }

    fn read_group(parts: &[&Body], group: &[ContactEdge], around: bool) -> Self {
        let mut spans = Vec::new();
        let peak = std::cell::Cell::new(0.0);
        let (runs,_,_) = root_runs(parts,group,around);
            for (run,_) in runs {
                for line in run {
                    let mut span = Vec::new();
                    for &(p,t) in &line.at {
                        let found = normal(parts[line.below],line.support_face,p)
                            .map(|n| (line.below,line.support_face,n));
                        let station = node_on_seat(parts,&line,p,t,found,Some(&peak));
                        if let Ok([a,b]) = station.legs {
                            span.push([p.into(),a.into(),b.into()]);
                        } else if !span.is_empty() {
                            spans.push(std::mem::take(&mut span));
                        }
                    }
                    if span.len()>=2 { spans.push(span); }
                }
            }
        Self(spans)
    }

    pub(crate) fn mesh(&self, size: FilletSize, face: FilletFace) -> Option<Body> {
        let [a,b] = fillet_legs(size,face);
        if !a.is_finite() || !b.is_finite() || a<=0.0 || b<=0.0 { return None; }
        let h = match face {
            FilletFace::Flat => 0.0,
            FilletFace::Concave { depth } => -depth,
            FilletFace::Convex { height } => height,
        };
        let mut points = Vec::new();
        let mut triangles = Vec::new();
        for span in &self.0 {
            if span.len()<2 { continue; }
            let reverse = span[0][1].cross(span[0][2]).dot(span[1][0]-span[0][0])<0.0;
            for (i,&[p,u,v]) in span.iter().enumerate() {
                let left = u*a;
                let right = v*b;
                let chord = (right-left).normalized()?;
                let foot = left-chord*left.dot(chord);
                let rise = foot.normalized()?*h.clamp(-0.9*foot.len(),0.45*(right-left).len());
                let index = u32::try_from(points.len()).ok()?;
                points.extend([p,p+left,p+(left+right)*0.5+rise,p+right]);
                if i==0 { continue; }
                for k in 0..4 {
                    let x = index+k;
                    let y = index+(k+1)%4;
                    let mut pair = [[x-4,y-4,y],[x-4,y,x]];
                    if reverse { for tri in &mut pair { tri.swap(1,2); } }
                    triangles.extend(pair);
                }
            }
        }
        if triangles.is_empty() { return None; }
        solidcraft_kernel::mesh_body(&points,&triangles).ok()
    }
}

/// A fillet's two legs: along the part below, then up the resting part's wall.
pub(crate) fn fillet_legs(size: FilletSize, face: FilletFace) -> [f64; 2] {
    let dip = if let FilletFace::Concave { depth } = face { depth } else { 0.0 };
    match size {
        FilletSize::Legs(legs) => legs,
        // A throat keeps its nominal right-angle legs as the joint opens and closes.
        FilletSize::Throat(a) => [(a + dip) * std::f64::consts::SQRT_2; 2],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mitre_contours_keep_the_toes_and_requested_midpoint() {
        for (face, h) in [(FilletFace::Flat, 0.0), (FilletFace::Convex { height: 0.5 }, 0.5),
            (FilletFace::Concave { depth: 0.5 }, -0.5)] {
            let p = mitre_profile([4.0, 4.0], face).unwrap();
            assert_eq!(p[1], Vec2::new(4.0, 0.0));
            assert_eq!(p.last(), Some(&Vec2::new(0.0, 4.0)));
            if h == 0.0 { assert_eq!(p.len(), 3); continue; }
            let mid = p[p.len()/2];
            assert!(((mid.x + mid.y - 4.0) / std::f64::consts::SQRT_2 - h).abs() < 1e-9);
        }
    }

    #[test]
    fn radial_post_standard_eases_down_while_flat_stays_level() {
        let mut previous = 4.0;
        for i in 0..=32 {
            let drop = f64::from(i) / 10.0;
            let (wall, scale) = shoulder_cap(4.0, drop, true);
            assert!(wall <= previous + 1e-10 && wall >= 1.4 - 1e-10);
            assert!((wall - scale * 4.0).abs() < 1e-10);
            assert_eq!(shoulder_cap(4.0, drop, false), (4.0 + drop, 1.0));
            previous = wall;
        }
        assert!((previous - 1.4).abs() < 1e-10);
    }

    #[test]
    fn radial_post_tension_keeps_the_ledge_and_reduces_the_bulge() {
        let r = 19.0;
        let edge = Vec3::new(r, 0.0, 0.0);
        let limits = [(edge, 1.0)];
        assert_eq!(taut_width(edge, 4.0, r, &limits), 1.0);
        let side = Vec3::new(r * 0.8, r * 0.6, 0.0);
        let old = transfer_width(side, 4.0, r, &limits);
        let new = taut_width(side, old, r, &limits);
        assert!(new > 1.0 && new - 1.0 < (old - 1.0) * 0.25);
        assert_eq!(taut_width(side, 0.8, r, &limits), 0.8);
    }

    #[test]
    fn radial_post_outline_turns_outward_at_both_sizes() {
        let r = 19.0;
        let limits = [(Vec3::new(r, 0.0, 0.0), 0.8)];
        for throat in [2.0, 3.0] {
            let point = |k: i32| {
                let angle = f64::from(k) * 0.01;
                let dir = Vec3::new(angle.cos(), angle.sin(), 0.0);
                dir * (r + transfer_width(dir * r, throat * std::f64::consts::SQRT_2, r, &limits))
            };
            for i in -120..=120 {
                let a = point(i) - point(i - 1);
                let b = point(i + 1) - point(i);
                assert!(a.cross(b).z > 0.0, "inward turn at {i} for throat {throat}");
            }
        }
    }

    #[test]
    fn radial_post_transfer_has_no_shoulder_or_reversal() {
        let limits = [(Vec3::ZERO, 0.8)];
        let width = |d: f64| transfer_width(Vec3::new(d, 0.0, 0.0), 4.0, 4.0, &limits);
        assert!((width(0.0) - 0.8).abs() < 1e-12);
        assert!(width(0.001) - width(0.0) < 1e-6);
        for k in 1..=100 {
            let d = f64::from(k) * 0.1;
            assert!(width(d) >= width(d - 0.1) && width(d) <= 4.0);
            assert_eq!(width(d), width(-d));
        }
        assert_eq!(width(10.0), 4.0);
    }

    #[test]
    fn radial_post_fairing_preserves_the_ledge_and_wraps_across_the_seam() {
        let samples: Vec<_> = (0..96).map(|i| {
            let a = f64::from(i) * std::f64::consts::TAU / 96.0;
            (Vec3::new(a.cos() * 19.0, a.sin() * 19.0, 0.0), if i == 0 { 1.0 } else { 4.0 })
        }).collect();
        let fair = fair_widths(&samples, true, 4.0);
        assert_eq!(fair[0], 1.0);
        assert!(fair[1] > 1.0 && fair[1] < fair[2] && fair[2] < 4.0);
        assert!((fair[1] - fair[95]).abs() < 1e-10);
        assert_eq!(fair[48], 4.0);
        for (v, s) in fair.iter().zip(samples) { assert!(*v <= s.1); }
    }

    #[test]
    fn radial_post_guides_close_tangentially_without_an_extra_peak() {
        let up = Vec3::new(0.0, 0.0, 1.0);
        let mut planes = Vec::new();
        let mut points = Vec::new();
        for i in 0..=48 {
            let t = f64::from(i % 48) * std::f64::consts::TAU / 48.0;
            let x = Vec3::new(t.cos(), t.sin(), 0.0);
            let plane = Plane { origin: x * 19.0, x, y: up };
            planes.push((plane, Region2 { outer: Loop2 { segs: vec![] }, holes: vec![] }));
            points.push(x * (21.0 + t.cos()) + up * (2.0 + t.sin()));
        }
        let tangent = |i| {
            let EdgeSpec::Chain { ctrl, .. } = post_guide(&points, &planes, up, true, i).unwrap() else { panic!("expected cubic") };
            let lo = ctrl[0].z.min(ctrl[3].z);
            let hi = ctrl[0].z.max(ctrl[3].z);
            assert!(ctrl.iter().all(|q| q.z >= lo - 1e-10 && q.z <= hi + 1e-10));
            ((ctrl[1] - ctrl[0]).normalized().unwrap(), (ctrl[3] - ctrl[2]).normalized().unwrap())
        };
        for i in 0..48 {
            assert!(tangent(i).1.dot(tangent((i + 1) % 48).0) > 1.0 - 1e-10);
        }
    }

    #[test]
    fn contact_wrap_measured_brace_clearance_and_chord_interior() {
        let wall = BraceWall {
            origin: Vec3::new(-583.392593234796, 161.650689102572, 1.72131879490865),
            axis: Vec3::new(0.781245429600387, -0.351648355444813, 0.515750921319065),
            radius: 19.0,
        };
        let hit = Vec3::new(57.49367, -116.92293, 441.81290);
        assert!((wall.penetration(hit,hit)-0.05203546).abs() < 1e-6);
        let a = wall.outside(hit).unwrap();
        assert!(wall.penetration(a,a).abs() < 1e-9);
        let tangent = wall.axis.cross(wall.radial(a)).normalized().unwrap();
        let b = wall.outside(a + tangent*3.0 - wall.radial(a)*0.02).unwrap();
        let c = a + wall.axis * 2.0;
        assert!(wall.penetration(a,b) > DIP);
        let mut faces = Vec::new();
        WrapStock { brace: Some(wall), supports: vec![], flats: vec![] }
            .refine([a,b,c], 0, &mut faces, &mut Default::default()).unwrap();
        assert!(faces.len() > 1);
        for edge in faces.iter().flat_map(|f| &f.loops[0]) {
            let EdgeSpec::Line { a,b } = edge else { panic!("expected chord") };
            assert!(wall.penetration(*a,*b) <= DIP * 0.5);
        }
    }

    #[test]
    fn contact_wrap_child_keeps_its_parent_projection() {
        let p = Vec3::ZERO;
        let q = Vec3::new(1.0,0.0,0.0);
        let r = Vec3::new(1.0,2.0,-2.0);
        let s = Vec3::new(1.0,0.0,-1.0);
        let axis = (r-p).cross(s-q).normalized().unwrap();
        assert!(strip_forward(p,q,r,s));
        assert!(!strip_forward(p,q,(q+r)*0.5,(p+s)*0.5));
        let mut a = s;
        let mut b = r;
        for _ in 0..10 {
            a = (a+p)*0.5;
            b = (b+q)*0.5;
        }
        assert!(planar_strip([p,q,b,a],axis).is_some());
    }

    #[test]
    fn contact_wrap_separates_a_bore_across_two_seats() {
        let axis = Vec3::new(0.0,0.0,1.0);
        let outer = solidcraft_kernel::cylinder(Vec3::ZERO,axis,19.0,10.0).unwrap();
        let hole = solidcraft_kernel::cylinder(axis * -1.0,axis,15.8,12.0).unwrap();
        let tube = boolean(&outer,&hole,BoolOp::Cut).unwrap().unwrap();
        // Each support sees only one short arc. Even when both
        // footprints are inconclusive the inside wall faces the axis.
        let skin = |r: f64, below| {
            let p = [0.0,r,5.0];
            let wall = tube.face_within(p.into(),ON_FACE).unwrap().unwrap();
            let t = [1.0,0.0,0.0];
            Line { rest:0, below, wall, edge:0, support_face:0, sign:[1.0,1.0],
                at:vec![(p,t)], out:(p,[0.0,1.0,0.0]) }
        };
        let lines = [skin(19.0,1),skin(15.8,2)];
        assert_eq!(bores(&lines),[false,false]);
        assert_eq!(exterior_bores(&[&tube],&lines),[false,true]);
        assert_eq!(exterior_bores(&[&tube],&lines[1..]),[false]);
    }

    #[test]
    fn contact_wrap_crossing_wall_keeps_every_clear_piece() {
        let axis = Vec3::new(0.0,0.0,1.0);
        let outside = solidcraft_kernel::cylinder(Vec3::ZERO,axis,19.0,10.0).unwrap();
        let inside = solidcraft_kernel::cylinder(axis * -1.0,axis,15.8,12.0).unwrap();
        let tube = boolean(&outside,&inside,BoolOp::Cut).unwrap().unwrap();
        let plate = box_solid([-30.0,-30.0,-2.0].into(),[30.0,30.0,0.0].into()).unwrap();
        let contacts: Vec<_> = (0..tube.edge_count()).map(|edge| ContactEdge { part:0,edge,on:1 }).collect();
        let (runs,_) = contact_roots(&[&tube,&plate],&contacts,true);
        let wall = runs.iter().find_map(|(rim,closed)| if *closed {
            CrossingTube::at_rim(&tube,rim)
        } else { None }).expect("complete outer rim with an opposed bore");
        // No endpoint or midpoint inside the tube wall, but the
        // through seam crosses it twice. Keep both ends and the centre.
        let bead = box_solid([-25.0,2.0,0.0].into(),[25.0,3.0,1.0].into()).unwrap();
        let cut = wall.cut(&bead,&tube,&[]).unwrap();
        check_kept(&cut).unwrap();
        assert_eq!(cut.lumps().unwrap().len(),3);
        for x in [-22.0,-17.0,0.0,17.0,22.0] {
            let p = Vec3::new(x,2.5,0.5);
            assert_eq!(cut.classify_point(p).unwrap() == PointClass::Inside, wall.depth(p) < 0.0);
        }
        let beyond = box_solid([-25.0,2.0,12.0].into(),[25.0,3.0,13.0].into()).unwrap();
        assert!(wall.cut(&beyond,&tube,&[]).is_err());
    }

    #[test]
    fn crossing_tube_preserves_a_previous_bore_and_cuts_the_exposed_span() {
        let axis = Vec3::new(0.0,0.0,1.0);
        let wall = CrossingTube { outer:BraceWall { origin:Vec3::ZERO,axis,radius:19.0 },inner:15.8 };
        let outer = solidcraft_kernel::cylinder(Vec3::ZERO,axis,19.0,10.0).unwrap();
        let inner = solidcraft_kernel::cylinder(-axis,axis,15.8,12.0).unwrap();
        let tube = boolean(&outer,&inner,BoolOp::Cut).unwrap().unwrap();
        let x = Vec3::new(1.0,0.0,0.0);
        let seat = CrossingTube { outer:BraceWall { origin:axis*5.0,axis:x,radius:3.0 },inner:2.0 };
        let cope = solidcraft_kernel::cylinder(axis*5.0,x,3.0,25.0).unwrap();
        let stock = boolean(&tube,&cope,BoolOp::Cut).unwrap().unwrap();
        // After the first wall cut one piece lives entirely inside its
        // bore. A second piece still crosses the actual upright tube.
        let protected = box_solid([16.5,0.5,4.5].into(),[17.5,1.0,5.5].into()).unwrap();
        let exposed = box_solid([14.0,0.5,9.0].into(),[21.0,1.0,9.5].into()).unwrap();
        let bead = solidcraft_kernel::join_apart(&[protected,exposed]).unwrap().unwrap();
        assert!(wall.cut(&bead,&stock,&[]).is_err());
        let trimmed = wall.cut(&bead,&stock,&[seat]).unwrap();
        check_kept(&trimmed).unwrap();
        assert_eq!(trimmed.lumps().unwrap().len(),3);
        for (x,z,inside) in [(17.0,5.0,true),(17.0,9.25,false),(15.0,9.25,true),(20.0,9.25,true)] {
            assert_eq!(trimmed.classify_point(Vec3::new(x,0.75,z)).unwrap()==PointClass::Inside,inside);
        }
    }

    #[test]
    fn crossing_tube_bore_clip_keeps_a_hole_until_it_opens_into_a_notch() {
        let block = box_solid([-2.0,-2.0,-2.0].into(), [2.0,2.0,2.0].into()).unwrap();
        let hole = box_solid([-1.0,-1.0,-3.0].into(), [1.0,1.0,3.0].into()).unwrap();
        let tube = boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap();
        let slab = box_solid([-3.0,-3.0,-1.0].into(), [3.0,3.0,1.0].into()).unwrap();
        let ring = BoreClip::intersect(&tube, &slab).unwrap().unwrap();
        assert!((ring.volume_at(1e-6).unwrap()-24.0).abs()<1e-6);
        assert_eq!(ring.classify_point(Vec3::ZERO).unwrap(), PointClass::Outside);
        assert_eq!(ring.classify_point(Vec3::new(1.5,0.0,0.0)).unwrap(), PointClass::Inside);

        // This plane cuts the inner and outer loops of both new caps.
        // Four hits must give two edges, leaving the central slot open.
        let side = box_solid([-3.0,-3.0,-3.0].into(), [0.5,3.0,3.0].into()).unwrap();
        let notch = BoreClip::intersect(&ring, &side).unwrap().unwrap();
        assert!((notch.volume_at(1e-6).unwrap()-14.0).abs()<1e-6);
        assert_eq!(notch.classify_point(Vec3::ZERO).unwrap(), PointClass::Outside);
        for y in [-1.5,1.5] {
            assert_eq!(notch.classify_point(Vec3::new(0.25,y,0.0)).unwrap(), PointClass::Inside);
        }
    }

    #[test]
    fn crossing_tube_bore_clip_rejects_an_unenclosed_reverse_loop() {
        let points = [
            (0.0,0.0),(2.0,0.0),(2.0,2.0),(0.0,2.0),
            (3.0,0.0),(3.0,1.0),(4.0,1.0),(4.0,0.0),
        ].map(|(x,y)| Vec3::new(x,y,0.0));
        let face = BoreFace {
            normal: Vec3::new(0.0,0.0,1.0),
            loops: vec![vec![0,1,2,3], vec![4,5,6,7]],
        };
        assert!(face.append_faces(&points, &mut Vec::new()).is_err());
    }

    #[test]
    fn crossing_tube_bore_clip_preserves_disconnected_arms() {
        let axis = Vec3::new(0.0,0.0,1.0);
        let wall = CrossingTube { outer:BraceWall { origin:Vec3::ZERO,axis,radius:19.0 },inner:15.8 };
        let prism = wall.faceted_tool(Vec3::ZERO,10.0,Some(BoolOp::Intersect)).unwrap();
        // The connecting web of this U lies entirely outside the bore.
        let points = [
            (-4.0,0.0),(-2.0,0.0),(-2.0,18.0),(2.0,18.0),
            (2.0,0.0),(4.0,0.0),(4.0,20.0),(-4.0,20.0),
        ].map(|(x,y)| Vec2::new(x,y));
        let region = Region2 { outer:Loop2::polygon(&points),holes:vec![] };
        let plane = Plane { origin:Vec3::ZERO,x:Vec3::new(1.0,0.0,0.0),y:Vec3::new(0.0,1.0,0.0) };
        let bead = solidcraft_kernel::extrude(&plane,&[region],0.0,1.0).unwrap().pop().unwrap();
        let clipped = BoreClip::intersect(&bead,&prism).unwrap().unwrap();
        assert_eq!(clipped.lumps().unwrap().len(),2);
        for x in [-3.0,3.0] {
            assert_eq!(clipped.classify_point(Vec3::new(x,15.0,0.5)).unwrap(),PointClass::Inside);
            assert_ne!(clipped.classify_point(Vec3::new(x,16.0,0.5)).unwrap(),PointClass::Inside);
        }
        assert_ne!(clipped.classify_point(Vec3::new(0.0,10.0,0.5)).unwrap(),PointClass::Inside);
        for p in crate::weld_build::boundary_points(&clipped) {
            assert!(wall.outer.radial(p).len()<=wall.inner+1e-8);
        }
    }

    #[test]
    fn crossing_tube_distinguishes_existing_bore_points_from_cut_edges() {
        let axis = Vec3::new(0.0,0.0,1.0);
        let wall = CrossingTube { outer:BraceWall { origin:Vec3::ZERO,axis,radius:19.0 },inner:15.8 };
        let outside = solidcraft_kernel::cylinder(Vec3::ZERO,axis,19.0,10.0).unwrap();
        let hole = solidcraft_kernel::cylinder(-axis,axis,15.8,12.0).unwrap();
        let stock = boolean(&outside,&hole,BoolOp::Cut).unwrap().unwrap();
        let prism = wall.faceted_tool(Vec3::ZERO,20.0,Some(BoolOp::Intersect)).unwrap();
        let outer = solidcraft_kernel::cylinder(axis * -20.0,axis,19.0,40.0).unwrap();

        // A midpoint of a bore facet differs from the ideal cylinder.
        // It must still be checked where the tool extends past the tube.
        let facet = crate::weld_build::boundary_points(&prism)
            .map(|p| wall.outer.radial(p))
            .min_by(|a,b| a.len().total_cmp(&b.len())).unwrap();
        let tools = [outer,prism];
        let past_end = axis * -0.1;
        // Run 26 reported a point at r=15.79103 in a 15.8 mm bore.
        // It is inside the old search band but clear of both tools' skins.
        let inherited = Vec3::new(15.79103,0.0,0.0)+past_end;
        assert!(wall.depth(inherited).abs()<DIP);
        assert!(stock.face_within(inherited,DIP).unwrap().is_none());
        wall.check_cut_points(&[inherited],&stock,&tools).unwrap();
        for edge in [facet,Vec3::new(19.0,0.0,0.0)] {
            wall.check_cut_points(&[inherited,edge+axis],&stock,&tools).unwrap();
            let error = wall.check_cut_points(&[inherited,edge+axis,edge+past_end],&stock,&tools).unwrap_err();
            assert!(error.contains("cut edge misses actual tube"),"{error}");
        }
    }

    #[test]
    fn crossing_tube_separate_skins_keep_both_ends_and_the_bore() {
        let axis = Vec3::new(0.0,0.0,1.0);
        let wall = CrossingTube { outer:BraceWall { origin:Vec3::ZERO,axis,radius:19.0 },inner:15.8 };
        let span = box_solid([-24.0,2.0,0.0].into(),[24.0,3.0,1.0].into()).unwrap();
        let cylinder = |r| solidcraft_kernel::cylinder(axis * -10.0,axis,r,20.0).unwrap();
        for (outer,bore) in [
            (cylinder(19.0),cylinder(15.8)),
            (wall.faceted_tool(Vec3::ZERO,10.0,Some(BoolOp::Cut)).unwrap(),
             wall.faceted_tool(Vec3::ZERO,10.0,Some(BoolOp::Intersect)).unwrap()),
        ] {
            let (result,_) = wall.separate_skins(&span,Vec3::ZERO,10.0,&outer,&bore).unwrap();
            let body = result.unwrap();
            check_kept(&body).unwrap();
            assert_eq!(body.lumps().unwrap().len(),3);
            for x in [-22.0,-17.0,0.0,17.0,22.0] {
                let p = Vec3::new(x,2.5,0.5);
                assert_eq!(body.classify_point(p).unwrap()==PointClass::Inside,wall.depth(p)<0.0);
            }
        }
    }

    #[test]
    fn crossing_tube_planar_tool_respects_both_cylinder_radii() {
        let axis = Vec3::new(0.0,0.0,1.0);
        let wall = CrossingTube { outer:BraceWall { origin:Vec3::ZERO,axis,radius:19.0 },inner:15.8 };
        let tool = wall.faceted_tool(Vec3::ZERO,10.0,None).unwrap();
        check_kept(&tool).unwrap();
        for p in crate::weld_build::boundary_points(&tool) {
            let d = wall.depth(p);
            assert!(d <= 1e-8 && d >= -DIP*0.5-1e-8,"depth {d} at {p:?}");
        }
        let span = box_solid([-24.0,2.0,0.0].into(),[24.0,3.0,1.0].into()).unwrap();
        let trimmed = boolean(&span,&tool,BoolOp::Cut).unwrap().unwrap();
        check_kept(&trimmed).unwrap();
        assert_eq!(trimmed.lumps().unwrap().len(),3);
        assert!(trimmed.classify_point(Vec3::new(0.0,2.5,0.5)).unwrap()==PointClass::Inside);
    }

    #[test]
    fn contact_wrap_checks_the_roll_beyond_the_flat() {
        let carrier = BraceWall { origin:Vec3::new(0.0,-151.17568444635,426.0),
            axis:Vec3::new(1.0,0.0,0.0), radius:6.0 };
        let hit = Vec3::new(59.27921,-151.20436,420.01017);
        let body = solidcraft_kernel::cylinder(carrier.origin,carrier.axis,carrier.radius,80.0).unwrap();
        let foot = carrier.outside(hit).unwrap();
        let face = body.face_within(foot,ON_FACE).unwrap().unwrap();
        let brace = BraceWall { origin:Vec3::new(-583.392593234796,161.650689102572,1.72131879490865),
            axis:Vec3::new(0.781245429600387,-0.351648355444813,0.515750921319065),radius:19.0 };
        let stock = WrapStock { brace:Some(brace), supports:vec![(carrier,&body,face)], flats:vec![] };
        assert!(carrier.penetration(hit,hit) > DIP);
        assert!((stock.outside(hit).unwrap()-foot).len() < ON_FACE);
    }

    #[test]
    fn contact_wrap_corrects_four_rail_hits_without_extending_a_flat() {
        let y = 142.82431555365;
        for (p,foot,n) in [
            ([66.55575,-109.68019,420.01207],[66.55575,-109.68019,420.0],[0.0,0.0,-1.0]),
            ([-508.29550,142.83968,426.03105],[-508.29550,y,426.03105],[0.0,-1.0,0.0]),
            ([-530.87329,-151.16559,19.98536],[-530.87329,-151.16559,20.0],[0.0,0.0,1.0]),
            ([-529.13577,142.83765,13.94259],[-529.13577,y,13.94259],[0.0,-1.0,0.0]),
        ] {
            let (p,foot,n) = (Vec3::from(p), Vec3::from(foot), Vec3::from(n));
            let centre = foot-n*1.5;
            let half = Vec3::new(1.5,1.5,1.5);
            let body = box_solid(centre-half,centre+half).unwrap();
            let face = body.face_within(foot, ON_FACE).unwrap().unwrap();
            let flat = FlatSeat::new(&body, face, foot, n).unwrap();
            assert!(flat.depth(p) > DIP);
            assert!((flat.correction(p).unwrap().unwrap()-foot).len() < ON_FACE);
            assert!(flat.correction(foot+n).unwrap().is_none());
            assert!(flat.correction(p+Vec3::new(2.0,0.0,0.0)).unwrap().is_none());
            assert!(flat.correction(foot-n*2.9).unwrap().is_none());
        }
    }

    #[test]
    fn contact_wrap_honours_the_end_of_a_second_cylinder() {
        let axis = Vec3::new(0.0,0.0,1.0);
        let post = BraceWall { origin: Vec3::new(-586.0,162.82431555365,20.0), axis, radius: 19.0 };
        let brace = BraceWall {
            origin: Vec3::new(-583.392593234796,161.650689102572,1.72131879490865),
            axis: Vec3::new(0.781245429600387,-0.351648355444813,0.515750921319065),
            radius: 19.0,
        };
        let body = solidcraft_kernel::cylinder(post.origin, axis, post.radius, 400.0).unwrap();
        let hit = Vec3::new(-583.57115,144.00775,23.65123);
        let foot = post.outside(hit).unwrap();
        let face = body.face_within(foot, ON_FACE).unwrap().unwrap();
        let stock = WrapStock { brace:Some(brace), supports: vec![(post,&body,face)], flats: vec![] };
        assert!(post.penetration(hit,hit) > 0.027);
        assert!((stock.outside(hit).unwrap()-foot).len() < ON_FACE);
        assert!(!WrapStock::active(post,&body,face,hit-axis*5.0).unwrap());
        assert!(!crate::weld_build::confirmed_exterior(&body,hit).unwrap());
        assert!(crate::weld_build::confirmed_exterior(&body,foot+post.radial(foot)*0.1).unwrap());
    }

    #[test]
    fn contact_wrap_checks_stock_between_clear_vertices() {
        use crate::weld_build::buried_weld_point;
        let stock = box_solid([-1.0,-1.0,-1.0].into(), [1.0,1.0,1.0].into()).unwrap();
        let crossing = box_solid([-2.0,-0.2,-0.2].into(), [2.0,0.2,0.2].into()).unwrap();
        let touching = box_solid([-2.0,-0.2,1.0].into(), [2.0,0.2,1.4].into()).unwrap();
        assert!(buried_weld_point(&crossing, &stock).unwrap().is_some());
        assert!(buried_weld_point(&touching, &stock).unwrap().is_none());
    }

    #[test]
    fn contact_wrap_rejects_reversals_before_subdivision() {
        // Test_Frame, upper brace 17, strip 5. Even the last subdivision
        // has opposite signed areas on the same planar supporting wall.
        let p = Vec3::new(60.5, -114.12179, 444.68175);
        let q = Vec3::new(60.5, -112.94434, 445.89189);
        let r = Vec3::new(60.5, -112.94446, 445.89176);
        let s = Vec3::new(60.5, -114.12187, 444.68167);
        assert!(!strip_forward(p,q,r,s));
        assert!(!strip_forward(s,r,q,p));
        // Identical end sections can hide a guide that doubles back.
        let rail = |x, y, z| EdgeSpec::Chain { degree: 3, ctrl: vec![
            Vec3::new(x,y,0.0), Vec3::new(x,y,1.0), Vec3::new(x,y,z), Vec3::new(x,y,3.0),
        ].into() };
        let mut rails = [rail(0.0,0.0,2.0), rail(1.0,0.0,2.0), rail(0.0,1.0,2.0)];
        assert!(regular_guides(&rails));
        rails[1] = rail(1.0,0.0,-2.0);
        assert!(!regular_guides(&rails));
    }

    #[test]
    fn contact_wrap_rolled_chords_clear_the_seated_member() {
        for bound in [18.75,22.0,33.0] {
            let (n,rise) = roll_sampling(bound).unwrap();
            let d = std::f64::consts::FRAC_PI_2/f64::from(n);
            assert!((1.0+rise)*(0.5*d).cos()>1.0);
            assert!((1.0+rise)*d.cos()<1.0);
            assert!(bound*(rise+1.0-(0.5*d).cos())<=DIP);
        }
    }

    #[test]
    fn contact_wrap_rolled_sections_follow_both_rail_axes() {
        let axis = Vec3::new(0.0,0.0,1.0);
        let x = Vec3::new(1.0,0.0,0.0);
        for angle in [32.74_f64,57.26,90.0] {
            let (s,c) = angle.to_radians().sin_cos();
            let y = Vec3::new(-c,s,0.0);
            for face in [FilletFace::Flat,FilletFace::Concave { depth:1.0 },FilletFace::Convex { height:1.0 }] {
                let row = rolled_profile(x,y,axis,[4.0,4.0],face).unwrap();
                let a = row[1];
                let b = *row.last().unwrap();
                assert!(a.cross(b).dot(axis)>0.0);
                assert!((a.len()-4.0).abs()<1e-9 && (b.len()-4.0).abs()<1e-9);
                assert!(a.dot(x).abs().min(a.dot(y).abs())<1e-9);
                assert!(b.dot(x).abs().min(b.dot(y).abs())<1e-9);
                for p in &row[1..] {
                    assert!(p.dot(x)>=-1e-9 && p.dot(y)>=-1e-9);
                }
                for pair in row[1..].windows(2) {
                    assert!(pair[0].cross(pair[1]).dot(axis)>0.0);
                }
            }
        }
    }

    #[test]
    fn contact_wrap_open_cap_preserves_concavity_and_leg_vertices() {
        let ring = [[0.0,0.0],[1.0,0.0],[2.0,0.0],[0.6,0.6],[0.0,2.0],[0.0,1.0]]
            .map(|[x,y]| Vec3::new(x,y,0.0));
        for reverse in [true,false] {
            let mut faces = Vec::new();
            contact_cap(&ring,reverse,&mut faces).unwrap();
            assert_eq!(faces.len(),ring.len()-2);
            let mut area = 0.0;
            for f in faces {
                let [EdgeSpec::Line { a,b }, EdgeSpec::Line { b:c,.. }, _] = f.loops[0].as_slice()
                    else { panic!("expected triangular cap") };
                let z = (*b-*a).cross(*c-*a).z;
                assert!(if reverse { z<0.0 } else { z>0.0 });
                area += z.abs()*0.5;
            }
            assert!((area-1.2).abs()<1e-9);
        }
    }

    #[test]
    fn contact_wrap_keeps_the_same_fit_on_both_sides_of_the_seam() {
        let prism = prism_stretch(1.0, &[0.0,1.0]);
        let candidate = |x: f64, y: f64, share: f64| {
            let p = Vec3::new(x,y,0.0);
            let row = vec![p, p * (1.0-1.2*share), p+Vec3::new(0.0,0.0,share)];
            WrapFit { row, share, tri: prism.lofts[0].1[0].clone(), section: prism.lofts[0].0[0].clone() }
        };
        let mut choices = vec![
            vec![candidate(1.0,0.0,1.0), candidate(1.0,0.0,0.5)],
            vec![candidate(0.0,1.0,0.5)], vec![candidate(-1.0,0.0,0.5)], vec![candidate(0.0,-1.0,0.5)],
        ];
        assert_eq!(wrap_path(&choices,true).unwrap(), [1,0,0,0]);
        choices.rotate_left(1);
        assert_eq!(wrap_path(&choices,true).unwrap(), [0,0,0,1]);
        choices[3].pop();
        assert!(wrap_path(&choices,true).is_err());
        // A straight run is not required to turn back to its start.
        let mut path = vec![vec![candidate(1.0,0.0,0.5)],vec![candidate(0.0,1.0,0.5)],vec![candidate(-1.0,0.0,0.5)]];
        assert_eq!(wrap_path(&path,false).unwrap(),[0,0,0]);
        assert!(wrap_path(&path,true).is_err());
        path.reverse();
        assert_eq!(wrap_path(&path,false).unwrap(),[0,0,0]);
    }

    #[test]
    fn contact_wrap_limits_reach_only_on_the_inside_of_a_bend() {
        let stretch = prism_stretch(2.0, &[0.0, 2.0]);
        let row = &stretch.lofts[0].1;
        let mut next = row[1].clone();
        assert_eq!(wrap_reach(&row[0], &next), 1.0);
        let k = std::f64::consts::FRAC_1_SQRT_2;
        next.plane.x = Vec3::new(k, 0.0, -k);
        assert!((wrap_reach(&row[0], &next) - 0.425).abs() < 1e-10);
        next.plane.x = Vec3::new(k, 0.0, k);
        assert_eq!(wrap_reach(&row[0], &next), 1.0);
    }

    #[test]
    fn contact_wrap_splits_a_flat_corner_and_refines_a_twisted_strip() {
        let p = Vec3::ZERO;
        let q = Vec3::new(1.0, 0.0, 0.0);
        let r = Vec3::new(2.0, 0.0, 0.0);
        let s = Vec3::new(0.0, 1.0, 0.0);
        let axis = Vec3::new(0.0,0.0,1.0);
        let pair = planar_strip([p,q,r,s], axis).unwrap();
        assert_eq!(pair, [[q,r,s], [q,s,p]]);
        assert!(planar_strip([p,q,Vec3::new(1.0, 1.0, 0.25),s], axis).is_none());
        let start = [p, Vec3::new(0.0, 0.0, 1.0), q];
        let end = [s, Vec3::new(0.0, 1.0, 1.0), Vec3::new(1.0, 1.0, 0.25)];
        let mut faces = Vec::new();
        planar_interval(&start, &end, 0, &mut faces).expect("adaptive split");
        assert!(faces.len() > 6 && faces.len() % 6 == 0);
        assert!(faces.iter().all(|face| matches!(face.surface, SurfSpec::Plane)
            && face.loops[0].iter().all(|edge| matches!(edge, EdgeSpec::Line { .. }))));
        // The three rails run in +Y. Cap the two triangles and check
        // that refinement left no unmatched edges along the shared rails.
        for [a,b,c] in [[start[2],start[1],start[0]], end] {
            faces.push(FaceSpec {
                loops: vec![vec![EdgeSpec::Line { a, b }, EdgeSpec::Line { a: b, b: c }, EdgeSpec::Line { a: c, b: a }]],
                surface: SurfSpec::Plane,
                probe: None,
            });
        }
        checked_deposit(&faces).expect("one closed twisted solid");
    }

    #[test]
    fn contact_wrap_limits_only_the_arc_that_reaches_a_wall() {
        let stretch = prism_stretch(10.0, &[0.0, 10.0]);
        let tri = &stretch.lofts[0].1[0];
        let limited = std::cell::Cell::new(false);
        let shallow = FilletFace::Concave { depth: 0.3 };
        let (_, original) = region(tri, shallow, false).unwrap();
        let (_, fitted) = fitted_wrap_profile(tri, shallow, false, &limited).unwrap();
        assert_eq!(original.outer.segs, fitted.outer.segs);
        assert!(!limited.get());
        let deep = FilletFace::Concave { depth: 3.0 };
        let (_, adjusted) = fitted_wrap_profile(tri, deep, false, &limited).unwrap();
        assert!(limited.get());
        assert!(adjusted.outer.segs.iter().any(|s| matches!(s, Seg2::Arc { .. })));
        for toe in [Vec2::new(4.0, 0.0), Vec2::new(0.0, 4.0)] {
            assert!(adjusted.outer.segs.iter().any(|s| matches!(s, Seg2::Line { a, b } if *a == toe || *b == toe)));
        }
    }

    #[test]
    fn contact_wrap_sews_a_bent_guide_as_one_solid() {
        let mut stretch = prism_stretch(10.0, &[0.0, 5.0, 10.0]);
        // Translate the middle section. All three guides have the same
        // curvature, so every horizontal section must still have area 8.
        stretch.lofts[0].0[1].0.origin = Vec3::new(0.5, 0.0, 5.0);
        let bead = deposit_with_guides(&stretch, true, None).expect("sewn chord spans");
        assert!((bead.volume_at(1e-6).unwrap() - 80.0).abs() < 0.01);
    }

    #[test]
    fn contact_chord_fit_preserves_common_rulings_and_error_budget() {
        let rail = |height: f64| EdgeSpec::Chain {
            degree: 3,
            ctrl: vec![
                Vec3::ZERO, Vec3::new(1.0, height, 0.0),
                Vec3::new(2.0, height, 0.0), Vec3::new(3.0, 0.0, 0.0),
            ].into(),
        };
        let mut rails = [rail(0.0), rail(2.0)];
        chord_guides(&mut rails).unwrap();
        let [EdgeSpec::Chain { degree: 1, ctrl: a }, EdgeSpec::Chain { degree: 1, ctrl: b }] = &rails else {
            panic!("expected matching linear chains");
        };
        assert_eq!(a.len(), b.len());
        assert!(a.len() > 2);
        for (p, q) in a.iter().zip(b.iter()) {
            assert_eq!(p.x, q.x);
        }
        for pair in b.windows(2) {
            let mid = (pair[0] + pair[1]) * 0.5;
            let t = mid.x / 3.0;
            assert!((mid.y - 6.0 * t * (1.0 - t)).abs() <= DIP * 0.5 + 1e-12);
        }
    }

    #[test]
    fn a_weld_tool_does_not_extend_through_a_thin_support_wall() {
        let wall = box_solid([-5.0, -1.0, 0.0].into(), [5.0, 0.0, 10.0].into()).expect("wall");
        let plate = box_solid([-5.0, -3.0, -1.0].into(), [5.0, 10.0, 0.0].into()).expect("plate");
        let mut station = at([1.0, 0.0, 0.0], [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        station.walls = [wall.face_within([0.0, 0.0, 1.0].into(), ON_FACE).expect("wall faces").expect("weld face"); 2];
        station.under = plate.face_within([0.0, 1.0, 0.0].into(), ON_FACE).expect("plate face");
        let section = weld_section(&[&wall, &plate], &station, &[1], [4.0, 4.0]).expect("section");
        let [a, b, c, d] = material_weld_row(&[&wall, &plate], &section).expect("tool backed by the local walls");
        for (donor, from, to) in [(&plate, a, d), (&wall, b, c)] {
            for f in [0.0, 0.25, 0.5, 0.75, 1.0] {
                assert!(matches!(donor.classify_point(from + (to - from) * f), Ok(PointClass::Inside)), "{from:?} to {to:?}, {f}");
            }
        }
        let folded = folded_weld_row(&[&wall, &plate], &section, false, &[]).expect("tool with buried toe extensions");
        // the chord runs on past both toes into the stock, so no toe rail lies on a support face
        for (toe, end) in [(section.plate_toe, folded[0]), (section.wall_toe, folded[1])] {
            assert!(toe.dist(end) > 1e-3 && (end - toe).cross(section.wall_toe - section.plate_toe).len() < 1e-9, "{toe:?} to {end:?}");
        }
        for (donor, i) in [(&plate, 0), (&wall, 1), (&wall, 2), (&wall, 3), (&plate, 4), (&plate, 5)] {
            assert!(matches!(donor.classify_point(folded[i]), Ok(PointClass::Inside)), "{:?}", folded[i]);
        }
        let shared = folded_weld_row(&[&wall, &plate], &section, true, &[]).expect("common rear rail");
        assert_eq!(&shared[..2], &folded[..2]);
        assert!(section_encloses_root(&shared, &section));
        // a mitre or end station whose tangent leans off the toes' plane still gets a flat row
        let tilted = WeldSection { tangent: Vec3::new(1.0, 0.3, 0.2), ..section };
        let row = folded_weld_row(&[&wall, &plate], &tilted, true, &[]).expect("common rear rail on a leaning tangent");
        let n = section_normal(&tilted).expect("section plane");
        assert!(row.iter().all(|p| (*p - tilted.root).dot(n).abs() < 1e-9), "{row:?}");
        assert!(section_encloses_root(&row, &tilted));
    }

    #[test]
    fn an_upright_welded_all_round_is_the_kernel_chamfer_of_its_foot() {
        // an upright 10 by 60 on a plate, throat 3 (legs 3·√2, 9 mm² a mm), its four foot edges
        let plate = box_solid([-50.0, -20.0, 0.0].into(), [50.0, 80.0, 10.0].into()).expect("plate");
        let upright = box_solid([-5.0, 0.0, 10.0].into(), [5.0, 60.0, 60.0].into()).expect("upright");
        let edges: Vec<ContactEdge> = upright
            .edge_faces_and_points()
            .iter()
            .enumerate()
            .filter(|(_, (_, pts))| pts.iter().all(|p| (p.z - 10.0).abs() < 1e-9))
            .map(|(edge, _)| ContactEdge { part: 0, edge, on: 1 })
            .collect();
        assert_eq!(edges.len(), 4);
        let made = weld_solids(&[&upright, &plate], &edges, FilletSize::Throat(3.0), FilletFace::Flat, true, End::Square).expect("weld");
        assert_eq!(made.beads.len(), 1, "{:?}", made.log);
        assert!(made.log.iter().any(|l| l.starts_with("kernel chamfer,")), "{:?}", made.log);
        // a mitred ring: the section times its centroid's path, 140 round the foot + 8·√2 at the corners
        let volume = made.beads[0].volume_at(1e-6).expect("volume");
        let want = 9.0 * (140.0 + 8.0 * std::f64::consts::SQRT_2);
        assert!((volume - want).abs() < 1e-3 * want, "{volume} against {want}");
    }

    #[test]
    fn a_trimmed_wall_scales_both_legs_of_the_solid_weld() {
        use solidcraft_kernel::box_solid;

        let wall = box_solid([-5.0, -2.0, 0.0].into(), [5.0, 0.0, 2.0].into()).expect("wall");
        let plate = box_solid([-6.0, -5.0, -2.0].into(), [6.0, 10.0, 0.0].into()).expect("plate");
        let mut station = at([1.0, 0.0, 0.0], [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        station.walls = [wall.face_within([0.0, 0.0, 1.0].into(), ON_FACE).expect("wall faces").expect("weld face"); 2];
        station.under = plate.face_within([0.0, 1.0, 0.0].into(), ON_FACE).expect("plate faces");
        let got = weld_section(&[&wall, &plate], &station, &[1], [4.0, 4.0]).expect("two scaled legs");
        // The root-to-top wall distance is 2 mm. The common share makes both toes 2 mm away.
        assert!((got.share - 0.5).abs() < 1e-6, "{}", got.share);
        assert!(got.plate_toe.dist([0.0, 2.0, 0.0].into()) < 1e-6, "{:?}", got.plate_toe);
        assert!(got.wall_toe.dist([0.0, 0.0, 2.0].into()) < 1e-6, "{:?}", got.wall_toe);
    }

    fn at(t: [f64; 3], legs: [[f64; 3]; 2]) -> Node {
        Node { p: [0.0; 3], t, line: 0, rest: 0, below: 1, walls: [0; 2], under: None, legs: Ok(legs), joint: false, stop: false }
    }

    #[test]
    fn a_square_corner_is_mitred_where_the_toe_lines_cross() {
        // round a post's corner on a plate: the root turns from +y to -x, the leg on the plate
        // from +x to +y, the leg up the post stays +z
        let a = at([0.0, 1.0, 0.0], [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]);
        let b = at([-1.0, 0.0, 0.0], [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        let both = joined(&a, &b).expect("a mitre");
        assert!(both.joint && !both.stop);
        let legs = both.legs.expect("legs");
        assert!(close(legs[0], [1.0, 1.0, 0.0]), "{legs:?}");
        assert!(close(legs[1], [0.0, 0.0, 1.0]), "{legs:?}");
    }

    #[test]
    fn a_corner_too_sharp_for_a_mitre_ends_the_runs() {
        let a = at([0.0, 1.0, 0.0], [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]);
        let b = at([0.0, -1.0, 0.0], [[-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]);
        assert!(joined(&a, &b).is_none());
    }

    #[test]
    fn a_leg_wrapped_round_a_corner_radius_ends_where_the_face_clears_the_part() {
        let v = |x: f64, y: f64| Vec2::new(x, y);
        // the leg up a wall straight; the leg on the part below over its flat, then round a
        // corner radius curving down so far that a face to its end would cut the radius
        let wall = vec![v(0.0, 1.4), v(0.0, 2.8), v(0.0, 4.2)];
        let below = vec![v(1.4, 0.0), v(2.6, -0.4), v(3.2, -1.6)];
        let [b, w] = trimmed([below, wall.clone()]);
        assert_eq!((b.len(), w.len()), (3, 3));
        let (tb, tw) = (b[2], w[2]);
        assert!((tb.x - 2.6).abs() < 1e-9 && (tb.y + 0.4).abs() < 1e-9, "{b:?}");
        assert!((tw.y - 4.2).abs() < 1e-9, "{w:?}");
        // no point of either leg, nor the part past the new toe's corner, lies outside the face
        let root = v(0.0, 0.0);
        let inside = cross2(tw, tb, root);
        for q in b.iter().chain(&w).chain(&[v(2.0, 0.0)]) {
            assert!(cross2(tw, tb, *q) * inside >= -1e-9, "{q:?} outside the face");
        }
        // two straight legs stay as they are
        let straight = vec![v(1.4, 0.0), v(2.8, 0.0), v(4.2, 0.0)];
        assert_eq!(trimmed([straight.clone(), wall.clone()]), [straight, wall]);
    }

    #[test]
    fn a_face_that_would_lie_down_on_a_part_is_crowned_to_leave_it_at_22_5_degrees() {
        let v = |x: f64, y: f64| Vec2::new(x, y);
        let straight = |to: Vec2| -> Vec<Vec2> { (1..=LEG_PIECES).map(|i| v(to.x * i as f64 / LEG_PIECES as f64, to.y * i as f64 / LEG_PIECES as f64)).collect() };
        // a square corner: the flat face leaves each part at 45°, and stays flat
        assert!(face_turn(&straight(v(4.0, 0.0)), &straight(v(0.0, 4.0))).abs() < 1e-12);
        // a corner of 170°: the flat face would leave each part at 5°, so it turns out by 17.5°
        let wide = v(4.0 * f64::cos(170_f64.to_radians()), 4.0 * f64::sin(170_f64.to_radians()));
        let (out, back) = (straight(v(4.0, 0.0)), straight(wide));
        let turn = face_turn(&out, &back);
        assert!((turn - 17.5_f64.to_radians()).abs() < 1e-9, "{}", turn.to_degrees());
        // its section: the root, a leg, three points of the face over the chord, the other leg
        // back; counter-clockwise, and both toes where they were
        let plane = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 1.0, 0.0) };
        let tri = Tri { p: [0.0; 3], toes: [[4.0, 0.0, 0.0], [wide.x, wide.y, 0.0]], plane, legs: [out, back], node: 0, turn: true, crown: turn };
        let (_, crowned) = region(&tri, FilletFace::Flat, true).expect("a section");
        let corners: Vec<Vec2> = crowned.outer.segs.iter().filter_map(|g| if let Seg2::Line { a, .. } = g { Some(*a) } else { None }).collect();
        assert_eq!(corners.len(), 2 * LEG_PIECES + FACE_PIECES);
        assert!((corners[LEG_PIECES].x - 4.0).abs() < 1e-12 && (corners[LEG_PIECES + FACE_PIECES].x - wide.x).abs() < 1e-12, "{corners:?}");
        // the face's middle: over the chord's middle by half the chord times tan(turn / 2)
        let half = 0.5 * (wide.x - 4.0).hypot(wide.y);
        let (mid, top) = (v(0.5 * (4.0 + wide.x), 0.5 * wide.y), corners[LEG_PIECES + FACE_PIECES / 2]);
        let rise = (top.x - mid.x).hypot(top.y - mid.y);
        assert!((rise - half * (0.5 * turn).tan()).abs() < 1e-9 && top.y > mid.y, "{top:?} over {mid:?}");
        // without the face's points the same section is the flat one, and a section laid the
        // other way round than its legs run has no area
        let (_, flat) = region(&tri, FilletFace::Flat, false).expect("a section");
        assert_eq!(flat.outer.segs.len(), 1 + 2 * LEG_PIECES);
        assert!(region(&Tri { turn: false, ..tri }, FilletFace::Flat, false).is_err());
        // a crowned section shrunk keeps its count, its root and its face's shape
        let small = shrunk(&crowned, 0.5);
        let got: Vec<Vec2> = small.outer.segs.iter().filter_map(|g| if let Seg2::Line { a, .. } = g { Some(*a) } else { None }).collect();
        assert_eq!(got.len(), corners.len());
        assert!((got[LEG_PIECES].x - 2.0).abs() < 1e-9, "{got:?}");
        let (mid, top) = (v(0.5 * (got[LEG_PIECES].x + got[LEG_PIECES + FACE_PIECES].x), 0.5 * (got[LEG_PIECES].y + got[LEG_PIECES + FACE_PIECES].y)), got[LEG_PIECES + FACE_PIECES / 2]);
        assert!(((top.x - mid.x).hypot(top.y - mid.y) - 0.5 * rise).abs() < 1e-9, "{top:?} over {mid:?}");
    }

    #[test]
    fn a_bead_whose_leg_points_shift_lofts_straight_corner_to_corner() {
        // one triangle 4 by 4 at z 0 and z 10, its legs' points spread unlike: paired corner to
        // corner the bead is the straight prism, 8 · 10
        let v = |x: f64, y: f64| Vec2::new(x, y);
        let section = |z: f64, b: [f64; 2], w: [f64; 2]| {
            let corners = [v(0.0, 0.0), v(b[0], 0.0), v(b[1], 0.0), v(4.0, 0.0), v(0.0, 4.0), v(0.0, w[1]), v(0.0, w[0])];
            let plane = Plane { origin: Vec3::new(0.0, 0.0, z), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 1.0, 0.0) };
            (plane, Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() })
        };
        let bead = loft_pinned(&[section(0.0, [1.33, 2.67], [1.33, 2.67]), section(10.0, [0.5, 1.0], [3.0, 3.5])]).expect("a loft");
        let volume = bead.volume_at(1e-6).expect("a volume");
        assert!((volume - 80.0).abs() < 1e-3, "{volume}");
    }

    /// A straight stretch from z 0 to `long` whose sections are a triangle 4 by 4 at each z of
    /// `at`, its root on the z axis, as one loft.
    fn prism_stretch(long: f64, at: &[f64]) -> Stretch {
        let corners = [Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0), Vec2::new(0.0, 4.0)];
        let section = |z: f64| {
            let plane = Plane { origin: Vec3::new(0.0, 0.0, z), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 1.0, 0.0) };
            let tri = Tri { p: [0.0, 0.0, z], toes: [[4.0, 0.0, z], [0.0, 4.0, z]], plane, legs: [vec![corners[1]], vec![corners[2]]], node: 0, turn: true, crown: 0.0 };
            ((plane, Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() }), tri)
        };
        Stretch { long, ends: [[0.0, 0.0, 0.0], [0.0, 0.0, long]], lofts: vec![at.iter().map(|&z| section(z)).unzip()], closed: false, post: None, arc_pieces:24 }
    }

    /// Each section's z and how far its toe below lies from the root (4 at full size), along all
    /// the stretch's lofts (a section two lofts share once).
    fn sizes(s: &Stretch) -> Vec<(f64, f64)> {
        let mut out: Vec<(f64, f64)> = Vec::new();
        for (plane, r) in s.lofts.iter().flat_map(|l| &l.0) {
            let toe = r.outer.segs.iter().filter_map(|g| if let Seg2::Line { a, .. } = g { Some(a.x.abs().max(a.y.abs())) } else { None }).fold(0.0, f64::max);
            if out.last().is_none_or(|last| (last.0 - plane.origin.z).abs() > 1e-9) {
                out.push((plane.origin.z, toe));
            }
        }
        out
    }

    /// The volume of the stretch's lofts, each lofted on its own.
    fn volume(s: &Stretch) -> f64 {
        s.lofts.iter().filter(|l| l.0.len() >= 2).map(|l| loft_pinned(&l.0).expect("a loft").volume_at(1e-6).expect("a volume")).sum()
    }

    fn near(got: &[(f64, f64)], want: &[(f64, f64)]) -> bool {
        got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g.0 - w.0).abs() < 1e-9 && (g.1 - w.1).abs() < 1e-9)
    }

    #[test]
    fn a_tapered_end_ramps_over_a_leg_and_a_rounded_one_curves_down() {
        for (end, u, want) in [
            (End::Taper, 0.0, END_FLOOR),
            (End::Taper, 0.5, 0.5),
            (End::Taper, 1.0, 1.0),
            (End::Taper, 2.0, 1.0),
            (End::Round, 0.0, END_FLOOR),
            (End::Round, 0.5, 0.75_f64.sqrt()),
            (End::Round, 1.0, 1.0),
            (End::Square, 0.0, 1.0),
        ] {
            assert!((end_share(end, u) - want).abs() < 1e-12, "{end:?} at {u}: {}", end_share(end, u));
        }
    }

    #[test]
    fn a_tapered_bead_ramps_down_a_leg_long_at_both_ends() {
        let mut s = prism_stretch(10.0, &[0.0, 10.0]);
        shape_ends(&mut s, End::Taper, 2.0, &|_, _, _| None);
        let floor = 4.0 * END_FLOOR;
        assert!(near(&sizes(&s), &[(0.0, floor), (2.0, 4.0), (8.0, 4.0), (10.0, floor)]), "{:?}", sizes(&s));
        // each ramp a loft of its own, straight: the middle 8 · 6, each ramp a frustum of the
        // triangle from 0.05 to 1 of its size, 8 · 2 · (0.05² + 0.05 + 1) / 3
        assert_eq!(s.lofts.len(), 3);
        let ramp = 8.0 * 2.0 * (END_FLOOR * END_FLOOR + END_FLOOR + 1.0) / 3.0;
        let got = volume(&s);
        assert!((got - (48.0 + 2.0 * ramp)).abs() < 1e-3, "{got}");
    }

    #[test]
    fn a_rounded_bead_curves_down_through_four_sections_at_each_end() {
        let mut s = prism_stretch(10.0, &[0.0, 5.0, 10.0]);
        shape_ends(&mut s, End::Round, 2.0, &|_, _, _| None);
        let k = |u: f64| 4.0 * (1.0 - (1.0 - u).powi(2)).sqrt();
        let want = [(0.0, 4.0 * END_FLOOR), (0.5, k(0.25)), (1.0, k(0.5)), (1.5, k(0.75)), (2.0, 4.0), (5.0, 4.0), (8.0, 4.0), (8.5, k(0.75)), (9.0, k(0.5)), (9.5, k(0.25)), (10.0, 4.0 * END_FLOOR)];
        assert!(near(&sizes(&s), &want), "{:?}", sizes(&s));
        // never past the square bead's size (8 · 10) beside the rounded ends
        let got = volume(&s);
        assert!(got > 48.0 && got < 80.0, "{got}");
    }

    #[test]
    fn a_bead_shorter_than_two_legs_shapes_each_half() {
        // 3 long with legs of 2: each end over 1.5, meeting in the middle at full size
        let mut s = prism_stretch(3.0, &[0.0, 3.0]);
        shape_ends(&mut s, End::Taper, 2.0, &|_, _, _| None);
        let floor = 4.0 * END_FLOOR;
        assert!(near(&sizes(&s), &[(0.0, floor), (1.5, 4.0), (3.0, floor)]), "{:?}", sizes(&s));
    }

    #[test]
    fn a_shaped_end_takes_the_section_laid_afresh_on_the_root() {
        // a layer whose sections are 5 by 5 (the stretch's are 4 by 4), so they can be told
        // apart, told the share of the way and the station it was asked between
        let asked = std::cell::RefCell::new(Vec::new());
        let put_in = |a: &Tri, b: &Tri, s: f64| -> Option<((Plane, Region2), Tri)> {
            asked.borrow_mut().push((a.node.max(b.node), s));
            let z = a.p[2] + s * (b.p[2] - a.p[2]);
            let plane = Plane { origin: Vec3::new(0.0, 0.0, z), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 1.0, 0.0) };
            let corners = [Vec2::new(0.0, 0.0), Vec2::new(5.0, 0.0), Vec2::new(0.0, 5.0)];
            let tri = Tri { p: [0.0, 0.0, z], toes: [[5.0, 0.0, z], [0.0, 5.0, z]], plane, legs: [vec![corners[1]], vec![corners[2]]], node: a.node.max(b.node), turn: true, crown: 0.0 };
            Some(((plane, Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() }), tri))
        };
        let mut s = prism_stretch(10.0, &[0.0, 10.0]);
        s.lofts[0].1[1].node = 1;
        shape_ends(&mut s, End::Taper, 2.0, &put_in);
        // one section put in a leg from each end, both laid afresh, between stations 0 and 1: the
        // first at 2 of 0 to 10, the second (from the far end) at 2 of 10 to the first's 2
        assert_eq!(asked.borrow().len(), 2, "{:?}", asked.borrow());
        assert!(asked.borrow().iter().zip([0.2, 0.25]).all(|(&(node, s), want)| node == 1 && (s - want).abs() < 1e-9), "{:?}", asked.borrow());
        let got = sizes(&s);
        assert!(got.iter().any(|&(z, toe)| (z - 2.0).abs() < 1e-9 && (toe - 5.0).abs() < 1e-9), "{got:?}");
        assert!(got.iter().any(|&(z, toe)| (z - 8.0).abs() < 1e-9 && (toe - 5.0).abs() < 1e-9), "{got:?}");
    }

    #[test]
    fn sections_are_put_in_halfway_until_the_bead_between_dips_no_more_than_allowed() {
        // the chord over a face of radius 6 dips gap² / 48: 8 apart 1.33, 2 apart 0.083, 1 apart
        // 0.021, so halved down to 1 apart
        let mut s = prism_stretch(8.0, &[0.0, 8.0]);
        let put_in = |a: &Tri, b: &Tri, h: f64| -> Option<((Plane, Region2), Tri)> {
            let z = a.p[2] + h * (b.p[2] - a.p[2]);
            let mut one = prism_stretch(0.0, &[z]);
            Some((one.lofts[0].0.remove(0), one.lofts[0].1.remove(0)))
        };
        let dip = |a: &Tri, b: &Tri| (b.p[2] - a.p[2]).powi(2) / 48.0;
        densified(&mut s.lofts[0], &put_in, &dip);
        let at: Vec<f64> = s.lofts[0].1.iter().map(|t| t.p[2]).collect();
        assert!(at.len() == 9 && at.iter().enumerate().all(|(k, z)| (z - k as f64).abs() < 1e-12), "{at:?}");
        // a layer that lays none leaves the loft as it was
        let mut kept = prism_stretch(8.0, &[0.0, 8.0]);
        densified(&mut kept.lofts[0], &|_, _, _| None, &dip);
        assert_eq!(kept.lofts[0].1.len(), 2);
    }

    #[test]
    fn square_ends_and_a_ring_round_to_its_start_are_left_as_they_are() {
        let mut square = prism_stretch(10.0, &[0.0, 10.0]);
        shape_ends(&mut square, End::Square, 2.0, &|_, _, _| None);
        assert!(near(&sizes(&square), &[(0.0, 4.0), (10.0, 4.0)]));
        let mut ring = prism_stretch(10.0, &[0.0, 10.0]);
        ring.ends[1] = ring.ends[0];
        shape_ends(&mut ring, End::Round, 2.0, &|_, _, _| None);
        assert!(near(&sizes(&ring), &[(0.0, 4.0), (10.0, 4.0)]));
    }

    #[test]
    fn a_section_between_two_lies_between_their_planes_and_corners() {
        let at = |z: f64, size: f64| {
            let plane = Plane { origin: Vec3::new(0.0, 0.0, z), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 1.0, 0.0) };
            (plane, Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(size, 0.0), Vec2::new(0.0, size)]), holes: Vec::new() })
        };
        let (plane, region) = between(&at(0.0, 2.0), &at(4.0, 6.0), 0.25);
        assert!((plane.origin.z - 1.0).abs() < 1e-12);
        let Some(Seg2::Line { a, .. }) = region.outer.segs.get(1) else { panic!("a polygon") };
        assert!((a.x - 3.0).abs() < 1e-12, "{a:?}");
        // shrunk towards the root: the root stays, the toes move in
        let small = shrunk(&region, 0.5);
        let Some(Seg2::Line { a, b }) = small.outer.segs.first() else { panic!("a polygon") };
        assert!(a.x.abs() < 1e-12 && (b.x - 1.5).abs() < 1e-12, "{a:?} {b:?}");
    }

    #[test]
    fn a_shrunk_leg_round_a_curved_part_stays_on_it() {
        // one leg round a part of radius 6 about (0, -6) that curves away under the bead, the
        // other straight up; scaled to a half, the round leg's toe would dip 0.36 into the part
        let r = 6.0;
        let round: Vec<Vec2> = (1..=LEG_PIECES).map(|i| (i as f64 / LEG_PIECES as f64) * 0.7).map(|a| Vec2::new(r * f64::sin(a), r * f64::cos(a) - r)).collect();
        let up: Vec<Vec2> = (1..=LEG_PIECES).map(|i| Vec2::new(0.0, 4.0 * i as f64 / LEG_PIECES as f64)).collect();
        let corners: Vec<Vec2> = std::iter::once(Vec2::new(0.0, 0.0)).chain(round.iter().copied()).chain(up.iter().rev().copied()).collect();
        let small = shrunk(&Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() }, 0.5);
        let got: Vec<Vec2> = small.outer.segs.iter().filter_map(|g| if let Seg2::Line { a, .. } = g { Some(*a) } else { None }).collect();
        assert_eq!(got.len(), corners.len());
        // the round leg's points on its chords: in the part by at most a chord's sagitta (0.041)
        for p in &got[1..=LEG_PIECES] {
            let off = p.x.hypot(p.y + r) - r;
            assert!((-0.045..1e-9).contains(&off), "{p:?} {off}");
        }
        // half the straight leg
        assert!((got[LEG_PIECES + 1].y - 2.0).abs() < 1e-9, "{:?}", got[LEG_PIECES + 1]);
    }

    #[test]
    fn a_root_whose_bead_faces_the_footprint_s_middle_is_a_bore() {
        // a root from p to q whose bead lies the way `out`
        let line = |p: [f64; 3], q: [f64; 3], out: [f64; 3]| Line {
            rest: 0,
            below: 1,
            support_face: 0,
            wall: 0,
            edge: 0,
            at: vec![(p, [1.0, 0.0, 0.0]), (q, [1.0, 0.0, 0.0])],
            sign: [1.0, 1.0],
            out: ([0, 1, 2].map(|k| 0.5 * (p[k] + q[k])), out),
        };
        let (west, east, north, south) = ([-1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0]);
        // a tube's end overhanging the other part: an open U outside, a smaller one inside, the
        // wall's end edge joining them where the end leaves the other part
        let lines = [
            line([0.0, 0.0, 0.0], [0.0, 40.0, 0.0], west),
            line([0.0, 40.0, 0.0], [40.0, 40.0, 0.0], north),
            line([0.0, 0.0, 0.0], [3.0, 0.0, 0.0], south),
            line([3.0, 0.0, 0.0], [3.0, 37.0, 0.0], east),
            line([3.0, 37.0, 0.0], [40.0, 37.0, 0.0], south),
        ];
        assert_eq!(bores(&lines), [false, false, false, true, true]);
        // two sides of a member on a flat, a flush stretch between
        let sides = [line([0.0, 0.0, 0.0], [0.0, 10.0, 0.0], west), line([20.0, 0.0, 0.0], [20.0, 10.0, 0.0], east)];
        assert_eq!(bores(&sides), [false, false]);
    }

    #[test]
    fn roots_that_meet_chain_into_one_closed_run() {
        let line = |a: [f64; 3], b: [f64; 3], edge: usize| {
            let t = unit(sub(b, a)).expect("a line");
            Line { rest: 0, below: 1, support_face: 0, wall: edge, edge, at: vec![(a, t), (b, t)], sign: [1.0, 1.0], out: (a, t) }
        };
        let (p, q, r, s) = ([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0]);
        // given out of order and one the other way round
        let found = runs(vec![line(p, q, 0), line(r, s, 2), line(r, q, 1), line(s, p, 3)]);
        assert_eq!(found.len(), 1);
        let (run, closed) = &found[0];
        assert!(closed);
        assert_eq!(run.len(), 4);
        for pair in run.windows(2) {
            assert!(close(pair[0].ends().expect("ends")[1], pair[1].ends().expect("ends")[0]));
        }
        let mut branch = line(q, [10.0, 0.0, 8.0], 4);
        branch.rest = 2;
        let mut fork = vec![line(p, q, 0), line(r, s, 2), line(r, q, 1), line(s, p, 3), branch];
        for _ in 0..fork.len() {
            fork.rotate_left(1);
            let paths = runs(fork.clone());
            assert_eq!(paths.len(), 2);
            assert!(paths.iter().any(|(rim, closed)| *closed && rim.len() == 4));
            assert!(paths.iter().any(|(spur, closed)| !closed && spur.len() == 1 && spur[0].edge == 4));
        }
    }
}
