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
//! Along a root, stations are laid from the edge's exact curve where it turns.

use cad_geom::about_line::{lean, off_line, same_line};
use cad_geom::corner_section::mean_way;
use cad_geom::det::DetMath;
use solidcraft_geom::Vec3Geom;
use solidcraft_kernel::api::{Plane, Region2, Seg2, Vec3};
use solidcraft_kernel::{Body, EdgeCurve, EdgeCurveKind, LoftPoint, LoftShape, loft_regions, loft_regions_shaped};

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

/// How far into a face from its edge's middle the face is asked for the other part under it
/// (mm): a wall rising at 6° or more is off the other part there.
const STEP_IN: f64 = 0.5;

/// The steps a curved edge is read in along its parameter, before thinning.
const CURVE_STEPS: usize = 24;

/// The farthest apart two stations may be (mm): the bead between them still follows the faces.
const MAX_GAP: f64 = 8.0;

/// How far a root may turn (radians, about 10°) from the last station before another is laid.
const TURN: f64 = 0.17;

/// How far a side's way at a joint may lean out of the other side's face (the sine, about 6°)
/// and the two faces still count as one there.
const SAME_FACE: f64 = 0.1;

/// Discovery window for a potential root, including curved runouts.
const ANGLE_RANGE: [f64; 2] = [0.17, 3.054];

/// Why a section whose chord's middle lies in a part is left out.
const OUTSIDE_CORNER: &str = "an outside corner: the bead would lie inside the part";

/// How near a leg's end lies on a face to be on it outright (mm): a flat face under a straight leg.
const ON_FACE: f64 = 1e-3;

/// How far the chord between two stations may stand off a curved edge (mm): farther, a station is laid between.
const DIP: f64 = 0.01;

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

fn close(a: [f64; 3], b: [f64; 3]) -> bool {
    let d = sub(a, b);
    dot(d, d) <= TOUCH * TOUCH
}

/// The angle between `a` and `b` (radians); none where either has no length.
fn turn(a: [f64; 3], b: [f64; 3]) -> f64 {
    match (unit(a), unit(b)) {
        (Some(a), Some(b)) => dot(a, b).clamp(-1.0, 1.0).det_acos(),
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
    /// The resting part's edge the root runs along.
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
            Some(&(q, u))
                if i < steps
                    && turn(u, t) <= TURN
                    && length(sub(p, q)) < MAX_GAP
                    && 0.5 * length(sub(p, q)) * (0.25 * turn(u, t)).det_tan() <= DIP => {}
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
    // where the edge is read: its middle, or a place beside an open groove, a slot or the part's end there
    let carried = |u: f64| curve.point(u).is_some_and(|p| under.near(p, TOUCH).is_some());
    let half = 0.5 * (a + b);
    let middle =
        if carried(half) { half } else { [0.25, 0.75, 0.02, 0.98].map(|s| a + s * (b - a)).into_iter().find(|&u| carried(u)).unwrap_or(half) };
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
        let inward = way_in(rest, e.edge, &curve, face as usize, middle).map_err(|err| format!("{name}: {err}"))?;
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
    let covered = |body: &crate::weld_touch::Touch<'_>, p: [f64; 3]| body.near(p.into(), TOUCH).is_some();
    if also.iter().any(|&o| {
        o != e.on
            && o != e.part
            && touches
                .get(o)
                .is_some_and(|body| covered(body, at_wall) && covered_along(rest, &curve, wall as usize, in_wall, |p| covered(body, arr(p))))
    }) {
        return Ok(None);
    }
    // At a mitre the buried cut face and the exposed wall are both at zero
    // distance. The cut face also contains the point inside the seat. Prefer
    // the exposed face, independent of the kernel's ordering of tied hits.
    let inside = if on_f { at_f } else { at_g };
    let (support_face, nb, _) = below
        .faces_within(mid.into(), TOUCH)
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter_map(|(face, distance)| {
            let n = normal(below, face, mid)?;
            if dot(n, t).abs() > SAME_FACE {
                return None;
            }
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
    let angle = (sign[0] * sign[1] * dot(d1, d2)).clamp(-1.0, 1.0).det_acos();
    if !(ANGLE_RANGE[0]..=ANGLE_RANGE[1]).contains(&angle) {
        return Err(format!("{name}: no corner, the faces open at {:.0} degrees", angle.to_degrees()));
    }
    let at = stations(&curve).filter(|at| at.len() >= 2).ok_or_else(|| format!("{name} does not evaluate"))?;
    Ok(Some(Line { rest: e.part, below: e.on, support_face, wall: wall as usize, edge: e.edge, at, sign, out: (mid, scale(in_seat, -1.0)) }))
}

/// The way into face `face` of `body`, square to its edge `edge`, at the parameter `u` of that edge's
/// `curve`: the kernel's own at the edge's middle, else turned with the edge from there.
fn way_in(body: &Body, edge: usize, curve: &EdgeCurve, face: usize, u: f64) -> Result<[f64; 3], Why> {
    let inward = body.edge_inward(edge, face).map_err(|e| e.to_string())?;
    let [a, b] = curve.interval();
    let half = 0.5 * (a + b);
    if (u - half).abs() <= 1e-9 * (b - a) {
        return Ok(inward);
    }
    let way = |u: f64| unit(cross(normal(body, face, arr(curve.point(u)?))?, arr(curve.tangent(u)?)));
    let (here, there) = way(u).zip(way(half)).ok_or("no way into its face")?;
    Ok(scale(here, dot(there, inward).signum()))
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
        || [f, g]
            .into_iter()
            .all(|face| body.edge_inward(edge, face as usize).is_ok_and(|inward| covered_along(body, &curve, face as usize, inward, &covered)))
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

/// Whether the wall of `line` is a round one that the bead lies inside of, all the way round its axis. A tube that leans is
/// asked so: [`in_own_hollow`] goes up square to the root, off the wall before it is as high as the far wall's end there (W240).
fn in_round_bore(parts: &[&Body], line: &Line) -> bool {
    let p = line.out.0;
    let [Some(body), Some(below)] = [line.rest, line.below].map(|i| parts.get(i).copied()) else { return false };
    let Some((wall, n)) = BraceWall::at_face(body, line.wall).zip(normal(body, line.wall, p)) else { return false };
    // (on a flat face the section along the foot is whole however short the tube is, one square to the axis of a tube that leans is not)
    let foot = match solidcraft_kernel::face_surface(below, line.support_face) {
        Some(solidcraft_kernel::FaceSurface::Plane { normal, .. }) => normal.vec(),
        _ => wall.axis,
    };
    lean(wall.radial(p.into()), n.into()) < 0.0 && whole_across(body, wall, p, foot)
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

/// Whether the round face `face` of `body`, `p` a point of it, closes on itself, as a pipe's outside
/// does and a bent plate's does not.
pub(crate) fn closes_round(body: &Body, face: usize, p: [f64; 3]) -> bool {
    BraceWall::at_face(body, face).is_some_and(|wall| goes_round(body, wall, p))
}

/// Whether the round face `wall` of `body` closes on itself as a tube's bore does: seen from its
/// axis, somewhere along it from the root at `p`, the wall stands all the way round.
fn goes_round(body: &Body, wall: BraceWall, p: [f64; 3]) -> bool {
    whole_across(body, wall, p, wall.axis)
}

/// Whether the round face `wall` of `body` stands all the way round in a section square to `across`,
/// the one through `p` moved along the wall's axis.
fn whole_across(body: &Body, wall: BraceWall, p: [f64; 3], across: Vec3) -> bool {
    const WAYS: u32 = 12;
    let p = Vec3::from(p);
    let out = wall.radial(p);
    let Some([x, y]) = cad_geom::space_points::spoke(out, wall.axis) else { return false };
    // the place in the section that lies along the axis from `q`
    let section = |q: Vec3, along: f64| Some(cad_geom::axis_geom::travel_along(q, wall.axis, p + wall.axis * along, Some(across))?.0);
    let met = |from: Vec3, to: Vec3| {
        let (way, reach) = (to - from, (to - from).len());
        body.face_hits_by_ray(arr(from), arr(way / reach)).is_ok_and(|hits| hits.iter().any(|h| (h.distance - reach).abs() <= TOUCH))
    };
    // (from just off a square foot to well past a slanted one, whose far wall starts higher up)
    std::iter::once(1.0).chain((1..=16).map(|k| 0.5 * wall.radius * f64::from(k))).flat_map(|h| [h, -h]).any(|along| {
        let Some(middle) = section(p - out, along) else { return false };
        (0..WAYS).all(|k| {
            // (off the quarters, where a round's halves meet)
            let (s, c) = (std::f64::consts::TAU * (f64::from(k) + 0.3) / f64::from(WAYS)).det_sin_cos();
            section(p - out + (x * c + y * s) * wall.radius, along).is_some_and(|wall| met(middle, wall))
        })
    })
}

// A support can see just a sliver of the inside of a tube, with the
// rest of the rim on another member. The centre of that support's
// footprint then says nothing about which skin the sliver belongs to.
// Match the two opposed skins on the same part across support changes.
// A concave saddle alone is not evidence of a bore, nor is the inside
// of a bent sheet, an arc web or a split pipe: that skin is open, and
// a weld all around the part goes on along it.
fn exterior_bores(parts: &[&Body], lines: &[Line]) -> Vec<bool> {
    // Round a slanted hole the beads of the far side lie towards the footprint's middle too.
    let mut hidden: Vec<bool> = bores(lines)
        .into_iter()
        .zip(lines)
        .map(|(towards, line)| towards && parts.get(line.rest).is_some_and(|body| in_own_hollow(body, line) || in_round_bore(parts, line)))
        .collect();
    let walls: Vec<_> = lines
        .iter()
        .map(|line| {
            let body = *parts.get(line.rest)?;
            let wall = BraceWall::at_face(body, line.wall)?;
            let p = line.out.0;
            let radial = wall.radial(p.into());
            if (radial.len() - wall.radius).abs() > ON_FACE {
                return None;
            }
            let facing = lean(radial, normal(body, line.wall, p)?.into());
            Some((line.rest, wall, facing))
        })
        .collect();
    for ((flag, skin), line) in hidden.iter_mut().zip(&walls).zip(lines) {
        let Some((owner, wall, facing)) = *skin else { continue };
        if facing > 0.0 && walls.iter().flatten().any(|&(other, inner, sign)| owner == other && sign < 0.0 && wall.encloses(inner)) {
            *flag = false;
        } else if facing < 0.0
            && walls.iter().flatten().any(|&(other, outer, sign)| owner == other && sign > 0.0 && outer.encloses(wall))
            && parts.get(owner).is_some_and(|body| goes_round(body, wall, line.out.0))
        {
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
        let start = lines
            .iter()
            .enumerate()
            .rposition(|(i, line)| {
                line.ends().is_some_and(|[a, b]| {
                    close(a, b)
                        || [a, b].into_iter().all(|p| {
                            lines
                                .iter()
                                .enumerate()
                                .any(|(j, other)| i != j && other.ends().is_some_and(|ends| ends.into_iter().any(|q| close(p, q))))
                        })
                })
            })
            .unwrap_or(lines.len() - 1);
        let first = lines.swap_remove(start);
        let mut run = vec![first];
        while let (Some([head, _]), Some([_, tail])) = (run.first().and_then(Line::ends), run.last().and_then(Line::ends)) {
            // A branch touching a completed rim must not reopen it.
            if close(head, tail) {
                break;
            }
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
                } else {
                    return None;
                };
                Some((owner == l.rest, turn))
            };
            let Some((i, _)) = lines
                .iter()
                .enumerate()
                .filter_map(|(i, l)| Some((i, continuation(l)?)))
                .max_by(|(_, a), (_, b)| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)))
            else {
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
        let closed = points > 3
            && matches!((run.first().and_then(Line::ends), run.last().and_then(Line::ends)), (Some([head, _]), Some([_, tail])) if close(head, tail));
        out.push((run, closed));
    }
    out
}

/// The loft through `sections`, each corner joined to the same corner of the next. Left to
/// itself the loft pairs corners by where they lie round the section, and where a leg's points
/// shift along it from one section to the next (a toe cut back) it pairs them across the corners
/// and twists the bead. Sections that are not all polygons of one count (a convex or concave
/// face) are lofted as they are.
pub(crate) fn loft_pinned(sections: &[(Plane, Region2)]) -> solidcraft_kernel::Result<Body> {
    let corners = sections.first().map_or(0, |(_, r)| r.outer.segs.len());
    let polygons = sections.iter().all(|(_, r)| r.outer.segs.len() == corners && r.outer.segs.iter().all(|s| matches!(s, Seg2::Line { .. })));
    if polygons { corner_to_corner(sections) } else { loft_regions(sections) }
}

/// The loft through `sections`, all of as many sides, each corner joined to the same corner of the next. Between
/// two sections a side is the ruled face between its two curves. Not quite so for two sides that run on into each
/// other with no corner at both sections: the kernel draws those anew, a few thousandths of a mm off.
pub(crate) fn corner_to_corner(sections: &[(Plane, Region2)]) -> solidcraft_kernel::Result<Body> {
    let corners = sections.first().map_or(0, |(_, r)| r.outer.segs.len());
    let shape = LoftShape {
        connectors: (0..corners).map(|piece| vec![LoftPoint { piece, fraction: 0.0 }; sections.len()]).collect(),
        ..LoftShape::default()
    };
    loft_regions_shaped(sections, &vec![false; corners * sections.len()], &shape)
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
        let solidcraft_kernel::FaceSurface::Cylinder { origin, axis, radius } = solidcraft_kernel::face_surface(body, face)? else { return None };
        Some(Self { origin, axis: axis.vec(), radius })
    }

    fn encloses(self, other: Self) -> bool {
        self.radius > other.radius + ON_FACE && same_line((other.origin, other.axis), (self.origin, self.axis), 1e-8, ON_FACE)
    }

    fn radial(self, p: Vec3) -> Vec3 {
        off_line(p, self.origin, self.axis)
    }
}

// A joint already runs up to two branches in parallel. Split the core
// budget between them and cap the number of simultaneous kernel copies.
pub(crate) fn contact_workers() -> usize {
    std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, 8))
}

/// Display-only weld lines shared by the viewport and frame renders.
/// Keep open edges, toes and end boundaries. Neighbouring ruling strips
/// on an approximated crown can differ by a few degrees even when the
/// intended section is one arc. Leave their topology and picking intact.
pub fn shaded_bead_edges(mesh: &solidcraft_geom::Mesh) -> Vec<bool> {
    let key = |p: Vec3| [p.x, p.y, p.z].map(|x| (x * 1e6).round() as i64);
    let mut normals = std::collections::HashMap::new();
    for (tri, &face) in mesh.triangle_indices().iter().zip(&mesh.tri_face) {
        for &idx in tri {
            let i = idx as usize;
            if let (Some(&p), Some(&n)) = (mesh.positions.get(i), mesh.normals.get(i)) {
                normals.insert((face, key(p)), n);
            }
        }
    }
    let cosine = 6.0_f64.to_radians().det_cos();
    mesh.edges
        .iter()
        .enumerate()
        .map(|(i, line)| {
            if !mesh.shaded_edge_visible(i) {
                return false;
            }
            // (a line across a bead, as `bead_mesh` marks it)
            if mesh.sharp_edges.get(i) == Some(&true) {
                return true;
            }
            let Some(&[a, b]) = mesh.edge_faces.get(i).map(Vec::as_slice) else { return true };
            let mut measured = false;
            for &p in line {
                let k = key(p);
                if let (Some(&na), Some(&nb)) = (normals.get(&(a, k)), normals.get(&(b, k))) {
                    if lean(na, nb) < cosine {
                        return true;
                    }
                    measured = true;
                }
            }
            !measured
        })
        .collect()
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
    for (tri, &face) in mesh.triangle_indices().iter().zip(&mesh.tri_face) {
        for &idx in tri {
            let i = idx as usize;
            if let (Some(&p), Some(&n), Some(slot)) = (mesh.positions.get(i), mesh.normals.get(i), face_of.get_mut(i)) {
                *slot = Some(face);
                normals.insert((face, key(p)), n);
            }
        }
    }
    let cosine = 20.0_f64.to_radians().det_cos();
    // (a crease within the bead's face turns less than this; a toe and an end turn more)
    let within = 60.0_f64.to_radians().det_cos();
    let mut joins: HashMap<[i64; 3], Vec<[u32; 2]>> = HashMap::new();
    let mut smooth = vec![false; mesh.edges.len()];
    for (i, (line, faces)) in mesh.edges.iter().zip(&mesh.edge_faces).enumerate() {
        let &[a, b] = faces.as_slice() else { continue };
        let (mut measured, mut turns) = (false, false);
        for k in line.iter().map(|&p| key(p)) {
            let (Some(na), Some(nb)) = (normals.get(&(a, k)), normals.get(&(b, k))) else { continue };
            if lean(*na, *nb) >= cosine {
                joins.entry(k).or_default().push([a, b]);
            }
            measured = true;
            turns |= lean(*na, *nb) < within;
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
                let other = if a == f {
                    b
                } else if b == f {
                    a
                } else {
                    continue;
                };
                if !skin.contains(&other) {
                    skin.push(other);
                }
            }
        }
        if let Some(n) = mean_way(skin.iter().filter_map(|f| normals.get(&(*f, k)).copied())) {
            *normal = n;
        }
    }
    out
}

/// Which of a bead's `smooth` edges run across it. The bead's faces lie in a grid, so at a corner
/// four edges meet, and the one straight on shares no face with the one before it. A line across
/// goes on over the toe, into the line between the legs' pieces; a line along the bead stops at
/// its end, where three edges meet. From the toes inwards the lines across are followed straight on. Where the face
/// ends in unlike strips on the two sides of a line across (one of a flat side, several round a rounded edge), three
/// edges meet on it too: the line is the one of them that runs on. One that does not come to another toe is no line
/// across: none of it is, so that no short end of it stays. Where the two sections differ a little a thin face stands between them,
/// with hard edges that are drawn as they are: the line goes on from them to the toe.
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
    let at_a_toe = |met: &[usize]| met.iter().any(|&i| !is_smooth(i));
    let apart = |a: usize, b: usize| mesh.edge_faces.get(a).zip(mesh.edge_faces.get(b)).is_some_and(|(a, b)| !a.iter().any(|f| b.contains(f)));
    // the way line `i` goes from its end at `p`
    let way = |i: usize, p: Vec3| {
        let (from, to) = match mesh.edges.get(i)?.as_slice() {
            [a, b, ..] if (p - *a).len() <= SAME => (*a, *b),
            [.., b, a] => (*a, *b),
            _ => return None,
        };
        cad_geom::vector::direction_between(from.into(), to.into())
    };
    // (an arched face's strips turn less than this from one to the next, and a line along the bead goes off square)
    let straight = 30.0_f64.to_radians().det_cos();
    let runs_on = |i: usize, j: usize, p: Vec3| {
        way(i, p).zip(way(j, p)).and_then(|(a, b)| cad_geom::affine::direction_cosine(a, b)).is_some_and(|turn| turn < -straight)
    };
    // the line that starts with edge `i` at the corner `from`, as far as another toe
    let followed = |mut i: usize, mut from: usize| -> Option<Vec<usize>> {
        let mut line = vec![i];
        loop {
            let (far, (p, met)) = corners.iter().enumerate().find(|(k, (_, met))| *k != from && met.contains(&i))?;
            if at_a_toe(met) {
                return Some(line);
            }
            let next = met.iter().copied().filter(|j| !line.contains(j));
            let next = next.clone().find(|&j| apart(i, j)).or_else(|| next.clone().find(|&j| met.len() == 3 && runs_on(i, j, *p)))?;
            line.push(next);
            (i, from) = (next, far);
        }
    };
    let mut across = vec![false; mesh.edges.len()];
    for (k, (p, met)) in corners.iter().enumerate().filter(|(_, (_, met))| at_a_toe(met)) {
        let starts = |i: usize| met.iter().any(|&j| if is_smooth(j) { apart(i, j) } else { runs_on(i, j, *p) });
        for &i in met.iter().filter(|&&i| is_smooth(i) && starts(i)) {
            for edge in followed(i, k).into_iter().flatten() {
                if let Some(slot) = across.get_mut(edge) {
                    *slot = true;
                }
            }
        }
    }
    across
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

/// The roots of a bead along `edges`, chained into runs (each with whether it closes on itself), and why each edge
/// that is no root is left out.
pub fn contact_roots(parts: &[&Body], edges: &[ContactEdge], outside_only: bool) -> (Vec<(Vec<Root>, bool)>, Vec<Why>) {
    let (all, left_out) = root_runs(parts, edges, outside_only);
    let root = |l: &Line| {
        Some(Root { rest: l.rest, below: l.below, support_face: l.support_face, wall: l.wall, edge: l.edge, start: l.at.first()?.0, out: l.out })
    };
    (all.into_iter().map(|(run, closed)| (run.iter().filter_map(root).collect(), closed)).collect(), left_out)
}

#[allow(clippy::type_complexity)]
fn root_runs(parts: &[&Body], edges: &[ContactEdge], outside_only: bool) -> (Vec<(Vec<Line>, bool)>, Vec<Why>) {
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
            if let Some((_, id)) = touches
                .iter()
                .enumerate()
                .filter(|(id, _)| *id != e.part)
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
    (runs(lines), left_out)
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
    use solidcraft_kernel::api::{Loop2, Vec2};
    use solidcraft_kernel::{BoolOp, boolean};

    #[test]
    fn contact_wrap_separates_a_bore_across_two_seats() {
        let axis = Vec3::new(0.0, 0.0, 1.0);
        let outer = solidcraft_kernel::cylinder(Vec3::ZERO, axis, 19.0, 10.0).unwrap();
        let hole = solidcraft_kernel::cylinder(axis * -1.0, axis, 15.8, 12.0).unwrap();
        let tube = boolean(&outer, &hole, BoolOp::Cut).unwrap().unwrap();
        // Each support sees only one short arc. Even when both
        // footprints are inconclusive the inside wall faces the axis.
        let skin = |r: f64, below| {
            let p = [0.0, r, 5.0];
            let wall = tube.face_within(p.into(), ON_FACE).unwrap().unwrap();
            let t = [1.0, 0.0, 0.0];
            Line { rest: 0, below, wall, edge: 0, support_face: 0, sign: [1.0, 1.0], at: vec![(p, t)], out: (p, [0.0, 1.0, 0.0]) }
        };
        let lines = [skin(19.0, 1), skin(15.8, 2)];
        assert_eq!(bores(&lines), [false, false]);
        assert_eq!(exterior_bores(&[&tube], &lines), [false, true]);
        assert_eq!(exterior_bores(&[&tube], &lines[1..]), [false]);
    }

    /// A line across a bead goes from toe to toe, whether as many strips end at it on both sides, or one on the one side and three on the
    /// other, where it stopped after its first stretch from each toe, or unlike many on each, as 13 and 12, with no corner in common. The
    /// lines along the bead between the strips stay out. Where the line has a hole, none of it is left, but for the lines between the legs.
    /// With a thin face between the two sections, whose edges are hard, and the legs in one piece, its first and last stretch are.
    #[test]
    fn a_line_across_a_bead_runs_from_toe_to_toe() {
        let at = |t: f64, z: f64| Vec3::new(3.0 * (1.0 - t), 3.0 * t + 0.9 * t * (1.0 - t), z);
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Middle {
            Whole,
            Hole,
            ThinFace,
        }
        use Middle::{Hole, ThinFace, Whole};
        for ([before, after], kind) in
            [([3, 3], Whole), ([1, 3], Whole), ([3, 1], Whole), ([4, 3], Whole), ([13, 12], Whole), ([13, 12], Hole), ([13, 12], ThinFace)]
        {
            // (the strips by their number from 100 before the line and from 200 after it; the legs' pieces on the floor 1 and 2, on the wall 3 and 4)
            let ends = |strips: usize| (1..strips).map(move |k| k as f64 / strips as f64);
            let strip = |strips: usize, t: f64| (t * strips as f64) as u32;
            let mut stops: Vec<f64> = [0.0, 1.0].into_iter().chain(ends(before)).chain(ends(after)).collect();
            stops.sort_by(f64::total_cmp);
            stops.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
            let (mut edges, mut faces, mut smooth, mut across) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            let mut edge = |line: [Vec3; 2], on: [u32; 2], is_smooth: bool, is_across: bool| {
                edges.push(line.to_vec());
                faces.push(on.to_vec());
                smooth.push(is_smooth);
                across.push(is_across);
            };
            for (k, pair) in stops.windows(2).enumerate() {
                let middle = 0.5 * (pair[0] + pair[1]);
                // (every other stretch the other way round)
                let line = if k % 2 == 1 { [at(pair[1], 0.0), at(pair[0], 0.0)] } else { [at(pair[0], 0.0), at(pair[1], 0.0)] };
                let on = [100 + strip(before, middle), 200 + strip(after, middle)];
                if kind == ThinFace && k > 0 && k + 2 < stops.len() {
                    edge(line, [on[0], 300], false, false);
                    edge(line, [on[1], 300], false, false);
                } else if kind != Hole || k != stops.len() / 2 {
                    edge(line, on, true, kind != Hole);
                }
            }
            for (t, leg, last) in [(0.0, 1, [0, 0]), (1.0, 3, [before as u32 - 1, after as u32 - 1])] {
                edge([at(t, -5.0), at(t, 0.0)], [100 + last[0], leg], false, false);
                edge([at(t, 0.0), at(t, 5.0)], [200 + last[1], if kind == ThinFace { leg } else { leg + 1 }], false, false);
                if kind != ThinFace {
                    edge([at(t, 0.0), Vec3::ZERO], [leg, leg + 1], true, true);
                }
            }
            // (the root, along which the legs' pieces meet square)
            edge([Vec3::new(0.0, 0.0, -5.0), Vec3::ZERO], [1, 3], false, false);
            edge([Vec3::ZERO, Vec3::new(0.0, 0.0, 5.0)], [2, 4], false, false);
            for (strips, first, z) in [(before, 100, -5.0), (after, 200, 5.0)] {
                for (k, t) in ends(strips).enumerate() {
                    edge([at(t, z), at(t, 0.0)], [first + k as u32, first + 1 + k as u32], true, false);
                }
            }
            let mesh = solidcraft_geom::Mesh { edges, edge_faces: faces, ..Default::default() };
            assert_eq!(lines_across(&mesh, &smooth), across, "{before} strips and {after}, {kind:?}");
        }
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
