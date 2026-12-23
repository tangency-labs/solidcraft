//! Inset Surface: a face trimmed back from its edges by a distance measured along it, the
//! surface itself unchanged. What is kept is the region of the face at least that distance from
//! every one of its edges (a point picked in it says which, where there are several), as the
//! offset of a sketch's outline inwards: each edge's offset along the face, and round each
//! corner where the face turns in (a re-entrant corner) the arc of points that distance from
//! the corner.
//!
//! The cut lines are dropped onto the face and the face is cut along them, keeping the regions
//! the points pick (`surface_trim::trim_dropped_curves`, solidcore's `trim_by_dropped_curves`).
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
    /// The face the use is on.
    face: usize,
}

/// The sheet `body` trimmed back from its boundary edges by `distance` (mm, > 0) measured along
/// it, keeping the regions of what is left that `keep` (points on the sheet) lie in; `tolerance`
/// (mm) the offsets' fit. `face` is 0: the whole sheet is inset, every face of it. Each boundary
/// edge's offset runs on its own face to where that face ends; on a sheet of several faces the
/// outline must run straight on where it passes from one face to the next (as a line runs into
/// a round's face), so that the offsets on the two faces meet end to end. See the module notes.
///
/// # Errors
/// [`KernelError::Invalid`] for a `face` other than 0, an outline that turns a corner where two
/// faces meet (not supported yet), a sheet with no edges to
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
    if face != 0 {
        return Err(KernelError::Invalid(format!("{NAME}: the whole sheet is inset; name its first face (0)")));
    }
    if r.faces.is_empty() {
        return Err(KernelError::Invalid(format!("{NAME}: the body has no face")));
    }
    // An edge two faces share, or a seam one loop runs along both ways, is no boundary.
    let inner = inner_edges(r);
    let planar = r.faces.iter().all(|f| matches!(f.surface, brep::Surface::Plane { .. }));
    let size = body.size().max(1e-9);
    let chains = cut_lines(body, &inner, distance, tolerance)?;
    keeps_inside(r, size, keep, distance, (!planar).then_some(body), &inner)?;
    let cut_along = |chains: &[Vec<Curve>]| -> Result<Body> {
        let cut = crate::surface_trim::trim_dropped_curves(NAME, body, chains, keep, refusal)?;
        reaches_no_edge(r, size, cut.record(), distance, &inner)?;
        Ok(cut)
    };
    let mut made = cut_along(&chains);
    let mut fit = tolerance;
    for _ in 0..CLOSER_FITS {
        if !made.as_ref().is_err_and(|e| misses(e, distance)) {
            break;
        }
        fit *= CLOSER;
        match cut_lines(body, &inner, distance, fit).and_then(|chains| cut_along(&chains)) {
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

/// The cut lines of every loop of the sheet `body` (`inner` its edges that are no boundary), the
/// offsets fitted within `tolerance` ([`loop_chains`]).
fn cut_lines(body: &Body, inner: &[usize], distance: f64, tolerance: f64) -> Result<Vec<Vec<Curve>>> {
    const NAME: &str = "inset surface";
    let r = body.record();
    let mut chains: Vec<Vec<Curve>> = Vec::new();
    let mut ends: Vec<Offset> = Vec::new();
    let mut edges = 0usize;
    for (fi, f) in r.faces.iter().enumerate() {
        for wire in &f.loops {
            let brep::Loop::Edges { edges: uses } = wire else { continue };
            let uses: Vec<Use> =
                uses.iter().filter(|u| !inner.contains(&(u.edge as usize))).map(|u| Use { edge: u.edge as usize, forward: u.forward }).collect();
            edges += uses.len();
            if edges > MAX_EDGES {
                return Err(KernelError::Invalid(format!("{NAME}: not supported yet: a sheet of more than {MAX_EDGES} edges")));
            }
            let flat = matches!(f.surface, brep::Surface::Plane { .. });
            let (made, offsets) = crate::watch::under_stop(|| -> Result<_> {
                let offsets = uses.iter().map(|u| offset_of(body, fi, *u, distance, tolerance)).collect::<Result<Vec<_>>>()?;
                Ok((loop_chains(body, fi, flat, &offsets, distance, tolerance)?, offsets))
            })?;
            chains.extend(made);
            ends.extend(offsets);
        }
    }
    outline_smooth_where_faces_meet(&ends)?;
    if chains.is_empty() {
        return Err(KernelError::Invalid(format!("{NAME}: the face has no edges to inset from")));
    }
    Ok(chains)
}

/// The sheet's edges that are no boundary: those its faces' loops use more than once (an edge
/// two faces share, or a seam one loop runs along both ways).
fn inner_edges(r: &brep::Brep) -> Vec<usize> {
    let mut count = vec![0usize; r.edges.len()];
    for f in &r.faces {
        for wire in &f.loops {
            let brep::Loop::Edges { edges: uses } = wire else { continue };
            for u in uses {
                if let Some(c) = count.get_mut(u.edge as usize) {
                    *c += 1;
                }
            }
        }
    }
    count.iter().enumerate().filter(|(_, c)| **c > 1).map(|(i, _)| i).collect()
}

/// Where the outline passes from one face to the next (a boundary edge ends on an edge two
/// faces share and the next boundary edge starts there, on the other face), the two offsets
/// meet end to end only if the outline runs straight on: no spoke or corner arc joins offsets
/// on two faces. Refused, as not supported yet, where it turns.
fn outline_smooth_where_faces_meet(uses: &[Offset]) -> Result<()> {
    for a in uses {
        let Some(b) = uses.iter().find(|b| b.vertices[0] == a.vertices[1] && !std::ptr::eq(*b, a)) else { continue };
        if a.face == b.face {
            continue;
        }
        if !solidcore_ops::curve::runs_straight_on(arr(a.tangents[1]), arr(b.tangents[0]), SMOOTH) {
            return Err(KernelError::Invalid(
                "inset surface: not supported yet: the sheet's outline turns a corner where two of its faces meet".into(),
            ));
        }
    }
    Ok(())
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
    // Each use's run in the loop's direction, while its offset is whole (not cut short).
    let mut runs: Vec<Option<Vec<Curve>>> = Vec::with_capacity(n);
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
        if pieces.len() == 1 {
            runs.push(Some(into.into_iter().chain(pieces).chain(out_of).collect()));
        } else {
            // The pieces meet end to end only when the offset was not cut: else each its own run.
            chains.extend(into.into_iter().chain(pieces).chain(out_of).map(|c| vec![c]));
            runs.push(None);
        }
        // The corner at this use's end, shared with the next use in the loop.
        if sharp(i)
            && let (Some((corner, p)), Some(_)) = (o.end, offsets[next(i)].start)
            && let Some(arc) = corner_arc(body, face, planar, corner, p, o.tangents[1], offsets[next(i)].tangents[0], distance, tolerance)?
        {
            chains.push(vec![arc]);
        }
    }
    // A run goes on into the next use's across a smooth corner, both offsets whole.
    let joins: Vec<bool> = (0..n).map(|i| smooth[i] && runs[i].is_some() && runs[next(i)].is_some()).collect();
    match (0..n).find(|&i| !joins[i]) {
        None => chains.push(runs.into_iter().flatten().flatten().collect()),
        Some(last) => {
            let mut chain = Vec::new();
            for k in 1..=n {
                let i = (last + k) % n;
                if let Some(run) = runs[i].take() {
                    chain.extend(run);
                }
                if !joins[i] && !chain.is_empty() {
                    chains.push(std::mem::take(&mut chain));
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
    Ok(Offset { start, end, feet, pieces: made.curves, tangents, forward: u.forward, vertices, face })
}

/// How near the next edge, of the distance, an offset ends to be joined to that edge rather than to
/// the corner.
const BESIDE: f64 = 0.1;

/// Where the spoke of an offset of edge `edge` that ends as `spoke` says (the corner and the
/// offset's end) meets the boundary of the face: the corner; on a curved face, where the offset
/// ends close by another edge ([`BESIDE`]), that edge's nearest point, and none where it ends on it.
fn spoke_foot(body: &Body, face: usize, edge: usize, spoke: Option<(Vec3, Vec3)>, distance: f64) -> Result<Option<Vec3>> {
    let Some((corner, end)) = spoke else { return Ok(None) };
    let r = body.record();
    if r.faces.get(face).is_none_or(|f| matches!(f.surface, brep::Surface::Plane { .. })) {
        return Ok(Some(corner));
    }
    let inner = inner_edges(r);
    let size = body.size().max(1e-9);
    let mut best = (BESIDE * distance, corner);
    for (_, e) in r.edges.iter().enumerate().filter(|(i, _)| *i != edge && !inner.contains(i)) {
        let near = nearest_on_edge(e, end, size)?;
        if near.0 < best.0 {
            best = near;
        }
    }
    // The offset is cut within a millionth of the size of the boundary ([`crate::offset_curve`]).
    Ok((best.0 > 2.0 * (size * 1e-6 + 1e-7)).then_some(best.1))
}

/// The arc that closes the gap between two offsets at a corner where the face turns in, from
/// `p` (the incoming edge's offset's end) to `q` (the outgoing edge's offset's start) about
/// `corner`, `distance` from it along the face; none where the corner is convex (the offsets
/// cross there) or smooth (they meet end to end).
#[allow(clippy::too_many_arguments)]
fn corner_arc(
    body: &Body,
    face: usize,
    planar: bool,
    corner: Vec3,
    p: Vec3,
    incoming: Vec3,
    outgoing: Vec3,
    distance: f64,
    tolerance: f64,
) -> Result<Option<Curve>> {
    // Where the face turns in, the inset rounds about the corner: from the incoming edge's inset
    // end to the outgoing one's, the short way. Where it turns out the offsets cross instead.
    let Some(turn) = solidcore_ops::curve::reentrant_corner_turn(arr(corner), arr(p), arr(incoming), arr(outgoing), SMOOTH) else {
        return Ok(None);
    };
    let (n, from, to, sweep) = (turn.normal, turn.from, turn.to, turn.sweep);
    if planar {
        return Ok(Some(Curve::Arc { center: arr(corner), axis: [-n[0], -n[1], -n[2]], reference: from, radius: distance, start: 0.0, end: sweep }));
    }
    let sheet = crate::surfaces::face_sheet(body, face)?;
    let arc = solidcore_ops::curve::geodesic_arc_on(sheet.record(), arr(corner), from, to, distance, tolerance)
        .map_err(|e| match e {
            e if crate::body::ops_stopped(&e) => crate::body::ops_failure("inset surface", e),
            e => KernelError::Invalid(format!("inset surface: the arc round a re-entrant corner: {e}")),
        })?
        .curve;
    let range = match &arc {
        brep::Curve::Spline { knots, .. } | brep::Curve::RationalSpline { knots, .. } => [
            *knots.first().ok_or_else(|| KernelError::Failed("inset surface: an arc with no knots".into()))?,
            *knots.last().ok_or_else(|| KernelError::Failed("inset surface: an arc with no knots".into()))?,
        ],
        _ => return Err(KernelError::Failed("inset surface: the arc round a corner is not a spline".into())),
    };
    Ok(Some(crate::smlib_sweeps::edge_curve(&arc, range)?))
}

/// Refused when `cut` (what the inset kept of the sheet `r`, `size` across) still reaches one of
/// `r`'s edges: an edge of it whose middle lies within half the distance of the original boundary
/// (`seams`, edges inside the sheet, no boundary, left out). The kept region's own boundary lies the distance from every
/// edge along the face, and nearer than half of it in space only on a face folded tighter than
/// any inset reaches. An edge that can't be measured fails the check ([`edge_distance`]).
pub(crate) fn reaches_no_edge(r: &brep::Brep, size: f64, cut: &brep::Brep, distance: f64, seams: &[usize]) -> Result<()> {
    for e in &cut.edges {
        let curve = solidcore_ops::eval_curve::ExactCurve::read(e.parameters()).map_err(|e| KernelError::Failed(format!("{UNMEASURED}: {e}")))?;
        let [a, b] = e.interval;
        let mid =
            curve.point(0.5 * (a + b)).ok_or_else(|| KernelError::Failed(format!("{UNMEASURED}: an edge of the cut has no point at its middle")))?;
        for (_, o) in r.edges.iter().enumerate().filter(|(i, _)| !seams.contains(i)) {
            if edge_distance(o, mid, size)? < 0.5 * distance {
                return Err(too_far(distance));
            }
        }
    }
    Ok(())
}

/// Refused when a point to keep lies within `distance` of one of the edges of the sheet `r`,
/// `size` across (`seams`, edges inside the sheet, left out): it is in the band the inset trims away, and where the face
/// is narrower than twice the distance the offsets of facing edges cross and bound a piece of
/// that band too, which the cut would keep. Measured in space, where on a plane the distance is
/// the one along the face. On a sheet that is not all flat (`curved`, the sheet) the distance along
/// it is never shorter, so a point at least `distance` away in space is clear; one up to a
/// thousandth nearer (as far as the two differ where the surface turns about 0.15 rad along it) is
/// measured along the face they are both on ([`along_face`]), and a nearer one is refused, as is
/// one on another face than the edge. An edge that can't be measured fails the check
/// ([`edge_distance`]).
pub(crate) fn keeps_inside(r: &brep::Brep, size: f64, keep: &[Vec3], distance: f64, curved: Option<&Body>, seams: &[usize]) -> Result<()> {
    let least = distance * (1.0 - 1e-9);
    for k in keep {
        for (i, e) in r.edges.iter().enumerate().filter(|(i, _)| !seams.contains(i)) {
            let (apart, nearest) = nearest_on_edge(e, *k, size)?;
            if apart >= least {
                continue;
            }
            let clear = match curved {
                Some(sheet) if apart >= distance * (1.0 - 1e-3) => match shared_face(sheet, i, *k, size)? {
                    Some(face) => along_face(crate::surfaces::face_sheet(sheet, face)?.record(), e, *k, nearest, distance, size)? >= least,
                    None => false,
                },
                _ => false,
            };
            if !clear {
                return Err(too_far(distance));
            }
        }
    }
    Ok(())
}

/// The face of `sheet`, `size` across, that `p` lies on and edge `edge` bounds.
fn shared_face(sheet: &Body, edge: usize, p: Vec3, size: f64) -> Result<Option<usize>> {
    let faces = &sheet.record().faces;
    let bounds = |f: usize| {
        faces
            .get(f)
            .is_some_and(|f| f.loops.iter().any(|l| matches!(l, brep::Loop::Edges { edges } if edges.iter().any(|u| u.edge as usize == edge))))
    };
    Ok(sheet.faces_within(p, size * 1e-6)?.into_iter().map(|(f, _)| f).find(|f| bounds(*f)))
}

/// How many times [`along_face`] aims again.
const AIMS: usize = 8;

/// How far the edge `e` lies from `p` along the one-face `sheet`, `nearest` its point nearest `p`
/// in space: the length of the geodesic from `p` to where it meets the edge, aimed at `nearest`
/// and then at the edge's point nearest to where it passed. Where the two distances differ by a
/// thousandth at most, the geodesic so aimed is the shortest to within about a millionth.
fn along_face(sheet: &brep::Brep, e: &brep::Edge, p: Vec3, nearest: Vec3, distance: f64, size: f64) -> Result<f64> {
    let fine = size * 1e-9;
    let unmeasured = |e| crate::body::ops_failure(UNMEASURED, e);
    crate::watch::under_stop(|| {
        let (mut aim, mut along) = (nearest, 0.0);
        for _ in 0..AIMS {
            let line = solidcore_ops::curve::geodesic_toward(sheet, p.into(), aim.into(), 1.01 * distance, size * 1e-7).map_err(unmeasured)?;
            let passes = solidcore_ops::curve::closest_point(&line.curve, aim.into(), fine)
                .map_err(unmeasured)?
                .ok_or_else(|| KernelError::Failed(format!("{UNMEASURED}: no point of it is nearest")))?;
            along = passes.parameter;
            let (off, next) = nearest_on_edge(e, Vec3::from(passes.point), size)?;
            if off <= size * 1e-7 {
                break;
            }
            aim = next;
        }
        Ok(along)
    })
}

/// What the checks say of an edge they could not measure.
const UNMEASURED: &str = "inset surface: could not measure the distance to an edge of the face";

/// How far `p` lies from the edge `e` of a sheet `size` across ([`nearest_on_edge`]).
fn edge_distance(e: &brep::Edge, p: Vec3, size: f64) -> Result<f64> {
    Ok(nearest_on_edge(e, p, size)?.0)
}

/// How far `p` lies from the edge `e` of a sheet `size` across, and the edge's point nearest it.
/// An edge the kernel does not measure is an error, never one far enough away, and a cancel is
/// passed on as one.
fn nearest_on_edge(e: &brep::Edge, p: Vec3, size: f64) -> Result<(f64, Vec3)> {
    crate::watch::under_stop(|| solidcore_ops::curve::closest_point_over(e.parameters(), e.interval, p.into(), size * 1e-9))
        .map_err(|e| crate::body::ops_failure(UNMEASURED, e))?
        .map(|near| (near.distance, Vec3::from(near.point)))
        .ok_or_else(|| KernelError::Failed(format!("{UNMEASURED}: no point of it is nearest")))
}

fn too_far(distance: f64) -> KernelError {
    KernelError::Invalid(too_far_why(distance))
}

fn too_far_why(distance: f64) -> String {
    format!(
        "inset surface: at {distance} mm what is kept would reach the face's edges: pick a point at least that far inside the face, or use a smaller distance"
    )
}

/// The refusal of a cut whose lines divide nothing.
const DIVIDES_NOTHING: &str = "inset surface: the offset of the face's edges doesn't divide the face; use a smaller distance";

/// Whether `e` is the refusal of a cut at `distance` that missed one of its lines: it divided
/// nothing, or what it kept still reaches an edge ([`reaches_no_edge`]).
fn misses(e: &KernelError, distance: f64) -> bool {
    matches!(e, KernelError::Invalid(why) if why == DIVIDES_NOTHING || *why == too_far_why(distance))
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
