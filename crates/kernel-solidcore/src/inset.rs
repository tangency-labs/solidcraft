//! Inset Surface: a face trimmed back from its edges by a distance measured along it, the
//! surface itself unchanged. What is kept is the region of the face at least that distance from
//! every one of its edges (a point picked in it says which, where there are several), as the
//! offset of a sketch's outline inwards: each edge's offset along the face, and round each
//! corner where the face turns in (a re-entrant corner) the arc of points that distance from
//! the corner.
//!
//! The cut lines are dropped onto the face and the face is cut along them, keeping the regions
//! the points pick (`surface_trim::trim_faces_by_curves`, solidcore's own). A line that bounds nothing (one in
//! the band, ending nowhere) is left out there; what is kept is then checked to lie the distance
//! from the edges all along its boundary ([`lies_the_distance_inside`]).
//! Each edge's offset is the kernel's geodesic offset (`offset_curve`), cut where it leaves the
//! face. So that every cut line ends on the face's boundary, each offset is joined back to the
//! corners at its ends by a spoke: the straight run from the corner to the offset's end, within
//! the distance of the corner, so it lies in the band that is trimmed away and never crosses the
//! region kept. On a curved face an offset that ends at the next edge, or close by it, is joined to
//! that edge's nearest point instead: the straight run to the corner would leave a bent edge, and
//! on a twisted face it drops beside it. Offsets of edges that meet tangent (a smooth corner, as a line runs into its
//! fillet) meet end to end: they go to the cut as one chain, in the loop's order, closed where
//! every corner of the loop is smooth (a rounded rectangle, a slot). At a re-entrant corner the gap between the two offsets' ends is closed by the
//! arc about the corner: on a plane the circle's arc of that radius; on a curved face the
//! geodesic circle (each point the end of the geodesic of that length leaving the corner),
//! solidcore's `curve::geodesic_offset::geodesic_arc`.
//!
//! A seam (an edge the face's loop runs along both ways, as a full tube's) is no boundary: it
//! is neither offset nor kept clear of.
//!
//! Where the kept region would reach an edge (the distance is past half the face's width there,
//! or the point picked lies in the band), the inset is refused, never a band kept instead.

use solidcore_record::Vec3;
use solidcore_record::brep;
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::{KernelError, Result};

type Curve = solidcraft_smlib::sweeps::Curve;

/// Two edge directions within this angle (radians) of each other at a corner are one smooth
/// run: their offsets meet end to end.
const SMOOTH: f64 = 1e-4;

/// The most edges of a face an inset offsets.
const MAX_EDGES: usize = 256;

/// One use of an edge by the face's loop: the edge and whether the loop runs along it.
#[derive(Clone, Copy)]
struct Use {
    edge: usize,
    forward: bool,
}

/// An edge use's offset into the face: its pieces and the corners at the use's start and end,
/// each with the offset's own end nearest it (none where the offset is cut short of it).
struct Offset {
    pieces: Vec<(brep::Curve, [f64; 2])>,
    start: Option<(Vec3, Vec3)>,
    end: Option<(Vec3, Vec3)>,
    /// Where the spokes from the offset's start and end meet the face's boundary: the corner, or
    /// the nearest point of the next edge; none where the offset ends on that edge.
    feet: [Option<Vec3>; 2],
    /// The edge's unit direction of travel (the loop's) at its start and end.
    tangents: [Vec3; 2],
    /// The loop runs along the edge's curve (and its offset) the way they run.
    forward: bool,
    /// The vertices the use starts and ends at, in the loop's direction: two uses meet at a
    /// corner only where one ends at the vertex the next starts at (not across a seam left out).
    vertices: [u32; 2],
    /// The use itself.
    of: Use,
}

impl Offset {
    /// Whether the offset's first piece starts (`end` 0) or its last ends (1), in the loop's
    /// direction, at `spoke`'s far end, the offset's own end by the corner: the boundary may have
    /// cut that end off.
    fn reaches(&self, end: usize, spoke: Option<(Vec3, Vec3)>) -> Result<bool> {
        let Some((_, at)) = spoke else { return Ok(false) };
        // The pieces run the way of the edge's curve: the loop's first is the last of them where
        // the loop runs against it.
        let at_low = (end == 0) == self.forward;
        let Some((c, [lo, hi])) = (if at_low { self.pieces.first() } else { self.pieces.last() }) else { return Ok(false) };
        let c = solidcore_ops::eval_curve::ExactCurve::read(c).map_err(|e| KernelError::Failed(format!("inset surface: {e}")))?;
        Ok(c.point(if at_low { *lo } else { *hi }).is_some_and(|p| p.dist(at) <= f64::EPSILON * 64.0 * (1.0 + at.len())))
    }
}

/// Face `face` of the one-face sheet `body` trimmed back from its edges by `distance` (mm, > 0)
/// measured along the face, keeping the regions of what is left that `keep` (points on the
/// face) lie in; `tolerance` (mm) the offsets' fit. See the module notes.
///
/// # Errors
/// [`KernelError::Invalid`] for a body that is not a one-face sheet, a face with no edges to
/// inset from, a distance or tolerance that is not a positive number, no point to keep, an
/// offset the kernel refuses (it folds over itself, it leaves the surface), and a kept region
/// that would reach the face's edges (the distance too large for the face, or a point picked
/// within the distance of an edge). [`KernelError::Failed`] where that can't be measured, and
/// [`KernelError::Stopped`] for work that was cancelled: neither is a face kept unchecked.
pub fn inset_face(body: &Body, face: usize, distance: f64, keep: &[Vec3], tolerance: f64) -> Result<Body> {
    let made = inset_unless_stopped(body, face, distance, keep, tolerance);
    // Work stopped part way is a cancel whatever the step under way made of it: some take another
    // branch (which side of an edge the face is on, say), some fail with an error of their own.
    if solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) {
        return Err(KernelError::Stopped("inset surface: cancelled".into()));
    }
    made
}

/// [`inset_face`], where a stop part way may come back as another error or as a face.
fn inset_unless_stopped(body: &Body, face: usize, distance: f64, keep: &[Vec3], tolerance: f64) -> Result<Body> {
    const NAME: &str = "inset surface";
    body.require_brep(NAME)?;
    if !(distance.is_finite() && distance > 0.0) {
        return Err(KernelError::Invalid(format!("{NAME}: the distance must be a positive number")));
    }
    if !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(KernelError::Invalid(format!("{NAME}: the tolerance must be a positive number")));
    }
    if keep.is_empty() {
        return Err(KernelError::Invalid(format!("{NAME}: pick a point on the part of the face to keep")));
    }
    let r = body.record();
    if r.faces.len() != 1 || face != 0 {
        return Err(KernelError::Invalid(format!(
            "{NAME}: not supported yet: a surface body of {} faces; inset works on a surface of one face",
            r.faces.len()
        )));
    }
    let f = r.faces.first().ok_or_else(|| KernelError::Invalid(format!("{NAME}: the body has no face")))?;
    let planar = matches!(f.surface, brep::Surface::Plane { .. });
    let seams = seams(f);
    let size = body.size().max(1e-9);
    let sheet = if planar { None } else { Some(crate::surfaces::face_sheet(body, face)?) };
    let chains = cut_lines(body, face, f, planar, distance, tolerance)?;
    keeps_inside(r, size, keep, distance, sheet.as_ref().map(Body::record), &seams)?;
    let cut_along = |chains: &[Vec<Curve>]| -> Result<Body> {
        let chains: Vec<(usize, Vec<Curve>)> = chains.iter().map(|c| (face, c.clone())).collect();
        let cut = crate::surface_trim::trim_faces_by_curves(NAME, body, &chains, keep, refusal)?;
        lies_the_distance_inside(r, size, cut.record(), distance, tolerance, &seams, sheet.as_ref().map(Body::record))?;
        Ok(cut)
    };
    let mut made = cut_along(&chains);
    let mut fit = tolerance;
    for _ in 0..CLOSER_FITS {
        if !made.as_ref().is_err_and(|e| misses(e, distance)) {
            break;
        }
        fit *= CLOSER;
        match cut_lines(body, face, f, planar, distance, fit).and_then(|chains| cut_along(&chains)) {
            // An offset that can't be fitted so closely: the refusal stands.
            Err(e) if !matches!(e, KernelError::Stopped(_)) && !misses(&e, distance) => break,
            again => made = again,
        }
    }
    made
}

/// How many times, and how much closer each time, the offsets are fitted again where the cut along
/// them divides nothing, or leaves a strip along an edge on: the kernel does not always cut a ring
/// off a tube, or a strip off a wall, along a line close to the edge whose spans are long beside
/// that distance, and a closer fit has shorter ones. (A fit [`CLOSER`] times closer has about twice the spans.)
const CLOSER_FITS: usize = 2;
const CLOSER: f64 = 1.0 / 16.0;

/// The cut lines of every loop of face `f` (`face` of `body`), the offsets fitted within
/// `tolerance` ([`loop_chains`]).
fn cut_lines(body: &Body, face: usize, f: &brep::Face, planar: bool, distance: f64, tolerance: f64) -> Result<Vec<Vec<Curve>>> {
    const NAME: &str = "inset surface";
    let mut chains: Vec<Vec<Curve>> = Vec::new();
    let mut edges = 0usize;
    for wire in &f.loops {
        let brep::Loop::Edges { edges: uses } = wire else { continue };
        // A seam (an edge the loop runs along both ways) is not a boundary.
        let uses: Vec<Use> = uses
            .iter()
            .filter(|u| uses.iter().filter(|o| o.edge == u.edge).count() == 1)
            .map(|u| Use { edge: u.edge as usize, forward: u.forward })
            .collect();
        edges += uses.len();
        if edges > MAX_EDGES {
            return Err(KernelError::Invalid(format!("{NAME}: not supported yet: a face of more than {MAX_EDGES} edges")));
        }
        chains.extend(crate::watch::under_stop(|| {
            let offsets = uses.iter().map(|u| offset_of(body, face, *u, distance, tolerance)).collect::<Result<Vec<_>>>()?;
            loop_chains(body, face, planar, &offsets, distance, tolerance)
        })?);
    }
    if chains.is_empty() {
        return Err(KernelError::Invalid(format!("{NAME}: the face has no edges to inset from")));
    }
    Ok(chains)
}

/// The face's seams: the edges one of its loops runs along both ways.
fn seams(f: &brep::Face) -> Vec<usize> {
    let mut out = Vec::new();
    for wire in &f.loops {
        let brep::Loop::Edges { edges: uses } = wire else { continue };
        for u in uses {
            if uses.iter().filter(|o| o.edge == u.edge).count() > 1 && !out.contains(&(u.edge as usize)) {
                out.push(u.edge as usize);
            }
        }
    }
    out
}

/// The cut lines of one loop of the face, whose edge uses' offsets are `offsets` (in the loop's
/// order). Each use's offset runs in the loop's direction, with a spoke from the corner at each
/// end that is sharp; the offsets of uses that meet at a smooth corner are one chain (closed
/// where every corner is smooth); the arc about each re-entrant corner is a chain of its own,
/// as is each piece of an offset the face's boundary cut short.
fn loop_chains(body: &Body, face: usize, planar: bool, offsets: &[Offset], distance: f64, tolerance: f64) -> Result<Vec<Vec<Curve>>> {
    let n = offsets.len();
    if n == 0 {
        return Ok(Vec::new());
    }
    let next = |i: usize| (i + 1) % n;
    let before = |i: usize| (i + n - 1) % n;
    // Whether the use ends where the next one starts (a corner), and whether that corner is
    // smooth: there the two offsets meet end to end and need no spokes.
    let corner: Vec<bool> = (0..n).map(|i| offsets[i].vertices[1] == offsets[next(i)].vertices[0]).collect();
    let smooth: Vec<bool> = (0..n)
        .map(|i| corner[i] && solidcore_ops::curve::runs_straight_on(arr(offsets[i].tangents[1]), arr(offsets[next(i)].tangents[0]), SMOOTH))
        .collect();
    let sharp = |i: usize| corner[i] && !smooth[i];
    let mut chains: Vec<Vec<Curve>> = Vec::new();
    // Each use's runs in the loop's direction, one for each piece the face's boundary left of its
    // offset, and whether the first and the last still reach the offset's own ends.
    let mut runs: Vec<Vec<Vec<Curve>>> = Vec::with_capacity(n);
    let mut whole: Vec<[bool; 2]> = Vec::with_capacity(n);
    for (i, o) in offsets.iter().enumerate() {
        let into = o.start.filter(|_| sharp(before(i))).and_then(|(_, end)| Some(Curve::Line { start: arr(o.feet[0]?), end: arr(end) }));
        let out_of = o.end.filter(|_| sharp(i)).and_then(|(_, end)| Some(Curve::Line { start: arr(end), end: arr(o.feet[1]?) }));
        let mut pieces = Vec::with_capacity(o.pieces.len());
        for (c, range) in &o.pieces {
            let c = crate::smlib_sweeps::edge_curve(c, *range)?;
            pieces.push(if o.forward { c } else { reversed(c) });
        }
        if !o.forward {
            pieces.reverse();
        }
        // A spoke goes on from the piece that reaches the offset's end there, if one does.
        let one = pieces.len() == 1;
        let ends = [o.reaches(0, o.start)?, o.reaches(1, o.end)?];
        let mut of: Vec<Vec<Curve>> = pieces.into_iter().map(|c| vec![c]).collect();
        if let (Some(run), Some(spoke)) = (of.first_mut().filter(|_| one || ends[0]), into) {
            run.insert(0, spoke);
        }
        if let (Some(run), Some(spoke)) = (of.last_mut().filter(|_| one || ends[1]), out_of) {
            run.push(spoke);
        }
        runs.push(of);
        whole.push([one || ends[0], one || ends[1]]);
        // The corner at this use's end, shared with the next use in the loop.
        if sharp(i) {
            chains.extend(corner_arc(body, face, planar, o, &offsets[next(i)], distance, tolerance)?.into_iter().map(|arc| vec![arc]));
        }
    }
    // A use's last run goes on into the next use's first across a smooth corner they both reach.
    let joins: Vec<bool> =
        (0..n).map(|i| smooth[i] && whole[i][1] && whole[next(i)][0] && !runs[i].is_empty() && !runs[next(i)].is_empty()).collect();
    match (0..n).find(|&i| !joins[i] || runs[i].len() > 1) {
        None => chains.push(runs.into_iter().flatten().flatten().collect()),
        Some(last) => {
            // From past a break: a corner not joined, or the last of several pieces of one use.
            let split = joins[last];
            let mut chain: Vec<Curve> = if split { runs[last].pop().unwrap_or_default() } else { Vec::new() };
            for k in 1..=n {
                let i = (last + k) % n;
                let of = std::mem::take(&mut runs[i]);
                let count = of.len();
                for (piece, run) in of.into_iter().enumerate() {
                    chain.extend(run);
                    let goes_on = piece + 1 == count && joins[i] && !(split && k == n);
                    if !goes_on {
                        chains.push(std::mem::take(&mut chain));
                    }
                }
            }
        }
    }
    Ok(chains)
}

/// `c` run the other way.
fn reversed(c: Curve) -> Curve {
    match c {
        Curve::Line { start, end } => Curve::Line { start: end, end: start },
        // Angle t about the axis is angle -t about the axis turned over.
        Curve::Arc { center, axis, reference, radius, start, end } => {
            Curve::Arc { center, axis: [-axis[0], -axis[1], -axis[2]], reference, radius, start: -end, end: -start }
        }
        Curve::Nurbs { degree, mut points, knots } => {
            points.reverse();
            let (a, b) = (knots.first().copied().unwrap_or(0.0), knots.last().copied().unwrap_or(1.0));
            let knots = knots.iter().rev().map(|k| a + b - k).collect();
            Curve::Nurbs { degree, points, knots }
        }
    }
}

/// The offset of edge use `u` into the face, with the corners at its ends and their spokes'
/// far ends: the offset's end nearest each corner, where it lies within a little past the
/// distance of it (an offset cut short of the corner by the face's boundary has no spoke there).
fn offset_of(body: &Body, face: usize, u: Use, distance: f64, tolerance: f64) -> Result<Offset> {
    let r = body.record();
    let e = r.edges.get(u.edge).ok_or_else(|| KernelError::Invalid("inset surface: a loop names a missing edge".into()))?;
    let vertex = |k: usize| -> Result<Vec3> {
        let v = e
            .vertices
            .get(k)
            .and_then(|&v| r.vertices.get(v as usize))
            .ok_or_else(|| KernelError::Invalid("inset surface: an edge names a missing vertex".into()))?;
        Ok(Vec3::from(v.point))
    };
    // In the loop's direction of travel.
    let (first, last) = if u.forward { (vertex(0)?, vertex(1)?) } else { (vertex(1)?, vertex(0)?) };
    let ids = |k: usize| e.vertices.get(k).copied().unwrap_or(u32::MAX);
    let vertices = if u.forward { [ids(0), ids(1)] } else { [ids(1), ids(0)] };
    let curve = solidcore_ops::eval_curve::ExactCurve::read(e.parameters()).map_err(|e| KernelError::Failed(format!("inset surface: {e}")))?;
    let [a, b] = e.interval;
    let tangent = |t: f64| -> Result<Vec3> {
        let d = curve
            .derivative(t)
            .map(Vec3::from)
            .and_then(Vec3::normalized)
            .ok_or_else(|| KernelError::Invalid("inset surface: an edge with no direction at its end".into()))?;
        Ok(if u.forward { d } else { -d })
    };
    let tangents = if u.forward { [tangent(a)?, tangent(b)?] } else { [tangent(b)?, tangent(a)?] };
    let made = crate::offset_curve::offset_edge_into_face(body, face, u.edge, u.forward, distance, tolerance)?;
    let ends: Vec<Vec3> = made
        .curves
        .iter()
        .filter_map(|(c, [lo, hi])| {
            let c = solidcore_ops::eval_curve::ExactCurve::read(c).ok()?;
            Some([c.point(*lo)?, c.point(*hi)?])
        })
        .flatten()
        .collect();
    // The spoke's far end: the offset's end nearest the corner, if it is about the distance away
    // (a geodesic of that length is no longer than it, and on a face curved within reason not
    // much shorter).
    let spoke = |corner: Vec3| -> Option<(Vec3, Vec3)> {
        let near = ends.iter().copied().min_by(|p, q| p.dist(corner).total_cmp(&q.dist(corner)))?;
        let d = near.dist(corner);
        (d <= distance * (1.0 + 1e-6) + tolerance && d >= 0.5 * distance).then_some((corner, near))
    };
    let (start, end) = (spoke(first), spoke(last));
    let feet = [spoke_foot(body, face, u.edge, start, distance)?, spoke_foot(body, face, u.edge, end, distance)?];
    Ok(Offset { start, end, feet, pieces: made.curves, tangents, forward: u.forward, vertices, of: u })
}

/// How near the next edge, of the distance, an offset ends to be joined to that edge rather than to
/// the corner.
const BESIDE: f64 = 0.1;

/// Where the spoke of an offset of edge `edge` that ends as `spoke` says (the corner and the
/// offset's end) meets the boundary of the face: the corner; none where the offset ends on another
/// edge; on a curved face, where it ends close by one ([`BESIDE`]), that edge's nearest point.
fn spoke_foot(body: &Body, face: usize, edge: usize, spoke: Option<(Vec3, Vec3)>, distance: f64) -> Result<Option<Vec3>> {
    let Some((corner, end)) = spoke else { return Ok(None) };
    let r = body.record();
    let Some(f) = r.faces.get(face) else { return Ok(Some(corner)) };
    let seams = seams(f);
    let size = body.size().max(1e-9);
    // The offset is cut within a millionth of the size of the boundary ([`crate::offset_curve`]).
    let on = 2.0 * (size * 1e-6 + 1e-7);
    // On a plane the corner, whatever edge is near.
    let beside = if matches!(f.surface, brep::Surface::Plane { .. }) { on } else { BESIDE * distance };
    let mut best = (beside, corner);
    for (_, e) in r.edges.iter().enumerate().filter(|(i, _)| *i != edge && !seams.contains(i)) {
        let near = nearest_on_edge(e, end, size)?;
        if near.0 < best.0 {
            best = near;
        }
    }
    Ok((best.1 == corner || best.0 > on).then_some(best.1))
}

/// The arc about the corner where edge use `a` ends and `b` starts, where the face turns in there,
/// `distance` from the corner along the face: from the end of `a`'s offset to the start of `b`'s.
/// Its parts on the face, each cut where it crosses the boundary: either offset may lie off the
/// face there (the side of a notch near an edge) while the arc does not. None where the corner is
/// convex (the offsets cross there) or smooth (they meet end to end).
fn corner_arc(body: &Body, face: usize, planar: bool, a: &Offset, b: &Offset, distance: f64, tolerance: f64) -> Result<Vec<Curve>> {
    let Some(corner) = body.record().vertices.get(a.vertices[1] as usize).map(|v| Vec3::from(v.point)) else { return Ok(Vec::new()) };
    // A point on the face's side of one of the two edges by the corner says which way the loop runs.
    let turn = |inward: Vec3, [incoming, outgoing]: [Vec3; 2]| {
        solidcore_ops::curve::reentrant_corner_turn(arr(corner), arr(inward), arr(incoming), arr(outgoing), SMOOTH)
    };
    let along = [a.tangents[1], b.tangents[0]];
    let turn = match (a.end, b.start) {
        (Some((_, p)), _) => turn(p, along),
        // The loop run the other way, into the corner along `b`: the same arc from its other end.
        (None, Some((_, q))) => turn(q, [-along[1], -along[0]]),
        (None, None) => match just_inside(body, face, a, corner, distance)? {
            Some(p) => turn(p, along),
            None => None,
        },
    };
    let Some(turn) = turn else { return Ok(Vec::new()) };
    let (n, from, to, sweep) = (turn.normal, turn.from, turn.to, turn.sweep);
    if planar {
        let circle = brep::Curve::Circle { frame: brep::Frame { origin: arr(corner), x_axis: from, y_axis: turn.toward }, radius: distance };
        let parts = crate::offset_curve::parts_on_face(body, face, &circle, [0.0, sweep], tolerance)?;
        let axis = [-n[0], -n[1], -n[2]];
        return Ok(parts
            .into_iter()
            .map(|[start, end]| Curve::Arc { center: arr(corner), axis, reference: from, radius: distance, start, end })
            .collect());
    }
    let sheet = crate::surfaces::face_sheet(body, face)?;
    let arc = match solidcore_ops::curve::geodesic_arc_on(sheet.record(), arr(corner), from, to, distance, tolerance) {
        Ok(arc) => arc.curve,
        Err(e) if crate::body::ops_stopped(&e) => return Err(crate::body::ops_failure("inset surface", e)),
        // An arc that runs off the surface where an offset beside it does: left out, and the cut
        // is refused if it needed one ([`lies_the_distance_inside`]).
        Err(_) if a.end.is_none() || b.start.is_none() => return Ok(Vec::new()),
        Err(e) => return Err(KernelError::Invalid(format!("inset surface: the arc round a re-entrant corner: {e}"))),
    };
    let range = match &arc {
        brep::Curve::Spline { knots, .. } | brep::Curve::RationalSpline { knots, .. } => [
            *knots.first().ok_or_else(|| KernelError::Failed("inset surface: an arc with no knots".into()))?,
            *knots.last().ok_or_else(|| KernelError::Failed("inset surface: an arc with no knots".into()))?,
        ],
        _ => return Err(KernelError::Failed("inset surface: the arc round a corner is not a spline".into())),
    };
    crate::offset_curve::parts_on_face(body, face, &arc, range, tolerance)?
        .into_iter()
        .map(|part| crate::smlib_sweeps::edge_curve(&arc, part))
        .collect()
}

/// A point on the face's side of edge use `a` by its end, `corner`, where the inset's own offset of
/// it does not reach the corner: the end of an offset by a sliver. None where that has none either.
fn just_inside(body: &Body, face: usize, a: &Offset, corner: Vec3, distance: f64) -> Result<Option<Vec3>> {
    let sliver = (body.size() * 1e-3).min(0.1 * distance);
    let made = match crate::offset_curve::offset_edge_into_face(body, face, a.of.edge, a.of.forward, sliver, sliver * 1e-2) {
        Ok(made) => made,
        Err(e @ KernelError::Stopped(_)) => return Err(e),
        Err(_) => return Ok(None),
    };
    let mut best: Option<Vec3> = None;
    for (c, [lo, hi]) in &made.curves {
        let Ok(c) = solidcore_ops::eval_curve::ExactCurve::read(c) else { continue };
        for p in [c.point(*lo), c.point(*hi)].into_iter().flatten() {
            if best.is_none_or(|b| p.dist(corner) < b.dist(corner)) {
                best = Some(p);
            }
        }
    }
    Ok(best.filter(|p| p.dist(corner) <= 2.0 * sliver))
}

/// How many spans of each edge of the cut [`lies_the_distance_inside`] measures the ends of.
const SPANS: usize = 8;

/// How far the cut's boundary may lie from where it belongs, in fits of the offsets and in sizes of
/// the sheet.
const STRAY: [f64; 2] = [3.0, 1e-5];

/// Refused unless the boundary of `cut` (what the inset kept of the sheet `r`, `size` across) lies
/// `distance` from the nearest of `r`'s edges (`seams`, no boundary, left out) all along, within a
/// few times `fit`: no nearer to any (a cut line was missed) and no further from all of them (the
/// cut went where no line belongs). Measured at points along each edge of the cut from every edge
/// of `r`, and from the corners of `r` to every edge of the cut, which between straight edges finds
/// the least distance there is.
///
/// In space, where the distance is never longer than along the face: too far there is too far. Too
/// near there is so on a plane, within half the distance on any face (nearer only on one folded
/// tighter than any inset reaches), and otherwise on the curved one-face `sheet` where a geodesic
/// and the gap it leaves to the edge are together so short ([`along_face`]), or none can be
/// measured. An edge that can't be measured fails the check
/// ([`nearest_on_edge`]).
pub(crate) fn lies_the_distance_inside(
    r: &brep::Brep,
    size: f64,
    cut: &brep::Brep,
    distance: f64,
    fit: f64,
    seams: &[usize],
    sheet: Option<&brep::Brep>,
) -> Result<()> {
    let stray = STRAY[0] * fit + STRAY[1] * size;
    let least = (distance - stray).max(0.5 * distance);
    let too_near = |e: &brep::Edge, p: Vec3, (apart, nearest): (f64, Vec3)| -> Result<bool> {
        if apart >= least {
            return Ok(false);
        }
        let Some(sheet) = sheet.filter(|_| apart >= 0.5 * distance) else { return Ok(true) };
        match along_face(sheet, e, p, nearest, distance, size) {
            Ok((along, off)) => Ok(along + off < least),
            Err(e @ KernelError::Stopped(_)) => Err(e),
            Err(_) => Ok(true),
        }
    };
    let own_seams: Vec<usize> = cut.faces.iter().flat_map(self::seams).collect();
    let outline: Vec<&brep::Edge> = r.edges.iter().enumerate().filter(|(i, _)| !seams.contains(i)).map(|(_, e)| e).collect();
    let corners: Vec<Vec3> = outline.iter().flat_map(|e| &e.vertices).filter_map(|&v| r.vertices.get(v as usize)).map(|v| v.point.into()).collect();
    for (_, e) in cut.edges.iter().enumerate().filter(|(i, _)| !own_seams.contains(i)) {
        let curve = solidcore_ops::eval_curve::ExactCurve::read(e.parameters()).map_err(|e| KernelError::Failed(format!("{UNMEASURED}: {e}")))?;
        let [a, b] = e.interval;
        for k in 0..=SPANS {
            let p = curve
                .point(a + (b - a) * k as f64 / SPANS as f64)
                .ok_or_else(|| KernelError::Failed(format!("{UNMEASURED}: an edge of the cut has no point part way along")))?;
            let mut nearest = f64::INFINITY;
            for o in &outline {
                let near = nearest_or_any(o, p, size)?;
                nearest = nearest.min(near.0);
                if too_near(o, p, near)? {
                    return Err(KernelError::Invalid(misplaced(distance)));
                }
            }
            if nearest > distance + stray {
                return Err(KernelError::Invalid(misplaced(distance)));
            }
        }
        for &p in &corners {
            if too_near(e, p, nearest_or_any(e, p, size)?)? {
                return Err(KernelError::Invalid(misplaced(distance)));
            }
        }
    }
    Ok(())
}

/// The refusal of a cut whose boundary is not the distance from the face's edges.
fn misplaced(distance: f64) -> String {
    format!(
        "inset surface: not supported yet: this face at {distance} mm, the cut does not come out that far from its edges everywhere; try another distance"
    )
}

/// Refused when a point to keep lies within `distance` of one of the edges of the sheet `r`,
/// `size` across (`seams` left out): it is in the band the inset trims away, and where the face
/// is narrower than twice the distance the offsets of facing edges cross and bound a piece of
/// that band too, which the cut would keep. Measured in space, where on a plane the distance is
/// the one along the face. On a curved face (`curved`, the face as a sheet of its own) the
/// distance along it is never shorter, so a point at least `distance` away in space is clear; one
/// up to a thousandth nearer (as far as the two differ where the surface turns about 0.15 rad
/// along it) is measured along the face ([`along_face`]), and a nearer one is refused. An edge
/// that can't be measured fails the check ([`nearest_on_edge`]).
pub(crate) fn keeps_inside(r: &brep::Brep, size: f64, keep: &[Vec3], distance: f64, curved: Option<&brep::Brep>, seams: &[usize]) -> Result<()> {
    let least = distance * (1.0 - 1e-9);
    for k in keep {
        for (_, e) in r.edges.iter().enumerate().filter(|(i, _)| !seams.contains(i)) {
            let (apart, nearest) = nearest_on_edge(e, *k, size)?;
            if apart >= least {
                continue;
            }
            let clear = match curved {
                Some(sheet) if apart >= distance * (1.0 - 1e-3) => along_face(sheet, e, *k, nearest, distance, size)?.0 >= least,
                _ => false,
            };
            if !clear {
                return Err(too_far(distance));
            }
        }
    }
    Ok(())
}

/// How many times [`along_face`] aims again.
const AIMS: usize = 8;

/// How far the edge `e` lies from `p` along the one-face `sheet`, `nearest` its point nearest `p`
/// in space: the length of the geodesic from `p` to where it meets the edge, aimed at `nearest`
/// and then at the edge's point nearest to where it passed. Where the two distances differ by a
/// thousandth at most, the geodesic so aimed is the shortest to within about a millionth. Also how
/// far from the edge the last one still passes: nothing where it meets it, a hair where the point
/// aimed at is the edge's end, more where the face ends on the way.
fn along_face(sheet: &brep::Brep, e: &brep::Edge, p: Vec3, nearest: Vec3, distance: f64, size: f64) -> Result<(f64, f64)> {
    let fine = size * 1e-9;
    let unmeasured = |e| crate::body::ops_failure(UNMEASURED, e);
    crate::watch::under_stop(|| {
        let (mut aim, mut along, mut gap) = (nearest, 0.0, f64::INFINITY);
        for _ in 0..AIMS {
            let line = solidcore_ops::curve::geodesic_toward(sheet, p.into(), aim.into(), 1.01 * distance, size * 1e-7).map_err(unmeasured)?;
            let passes = solidcore_ops::curve::closest_point(&line.curve, aim.into(), fine)
                .map_err(unmeasured)?
                .ok_or_else(|| KernelError::Failed(format!("{UNMEASURED}: no point of it is nearest")))?;
            along = passes.parameter;
            let (off, next) = nearest_on_edge(e, Vec3::from(passes.point), size)?;
            gap = off;
            if off <= size * 1e-7 {
                break;
            }
            aim = next;
        }
        Ok((along, gap))
    })
}

/// What the checks say of an edge they could not measure.
const UNMEASURED: &str = "inset surface: could not measure the distance to an edge of the face";

/// How far `p` lies from the edge `e` of a sheet `size` across, and the edge's point nearest it.
/// An edge the kernel does not measure is an error, never one far enough away, and a cancel is
/// passed on as one.
fn nearest_on_edge(e: &brep::Edge, p: Vec3, size: f64) -> Result<(f64, Vec3)> {
    crate::watch::under_stop(|| solidcore_ops::curve::closest_point_over(e.parameters(), e.interval, p.into(), size * 1e-9))
        .map_err(|e| crate::body::ops_failure(UNMEASURED, e))?
        .map(|near| (near.distance, Vec3::from(near.point)))
        .ok_or_else(|| KernelError::Failed(format!("{UNMEASURED}: no point of it is nearest")))
}

/// [`nearest_on_edge`], and where no one point of the edge is nearest (a whole circle about `p`, an
/// edge that is one point, as at a sphere's pole) the nearest of points along it.
fn nearest_or_any(e: &brep::Edge, p: Vec3, size: f64) -> Result<(f64, Vec3)> {
    const ALONG: usize = 64;
    let unmeasured = match nearest_on_edge(e, p, size) {
        Err(KernelError::Failed(why)) => KernelError::Failed(why),
        made => return made,
    };
    let [a, b] = e.interval;
    let Some(curve) = solidcore_ops::eval_curve::ExactCurve::read(e.parameters()).ok().filter(|_| b > a) else { return Err(unmeasured) };
    let points = (0..=ALONG).map(|k| curve.point(a + (b - a) * k as f64 / ALONG as f64));
    let nearest = points.flatten().map(|q| (q.dist(p), q)).min_by(|x, y| x.0.total_cmp(&y.0));
    nearest.ok_or(unmeasured)
}

fn too_far(distance: f64) -> KernelError {
    KernelError::Invalid(format!(
        "inset surface: at {distance} mm what is kept would reach the face's edges: pick a point at least that far inside the face, or use a smaller distance"
    ))
}

/// The refusal of a cut whose lines divide nothing.
const DIVIDES_NOTHING: &str = "inset surface: the offset of the face's edges doesn't divide the face; use a smaller distance";

/// Whether `e` is the refusal of a cut at `distance` that missed one of its lines: it divided
/// nothing, or its boundary is not that far from the edges ([`lies_the_distance_inside`]).
fn misses(e: &KernelError, distance: f64) -> bool {
    matches!(e, KernelError::Invalid(why) if why == DIVIDES_NOTHING || *why == misplaced(distance))
}

/// A cut's refusal in the user's words.
fn refusal(e: solidcraft_smlib::Error) -> KernelError {
    use solidcore_ops::Error as Ops;
    match e {
        solidcraft_smlib::Error::Refused(Ops::CurveDoesNotCut) => KernelError::Invalid(DIVIDES_NOTHING.into()),
        solidcraft_smlib::Error::Refused(Ops::Unsupported(why)) => KernelError::Invalid(format!("inset surface: {why}")),
        e => crate::smlib_error("SMLib trim", e),
    }
}

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}
