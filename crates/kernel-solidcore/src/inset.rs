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
//! region kept. At a re-entrant corner the gap between the two offsets' ends is closed by the
//! arc about the corner: on a plane the circle's arc of that radius; on a curved face the
//! geodesic circle (each point the end of the geodesic of that length leaving the corner),
//! solidcore's `curve::geodesic_offset::geodesic_arc`.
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
    /// The edge's unit direction of travel (the loop's) at its start and end.
    tangents: [Vec3; 2],
    /// The loop runs along the edge's curve (and its offset) the way they run.
    forward: bool,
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
/// within the distance of an edge).
pub fn inset_face(body: &Body, face: usize, distance: f64, keep: &[Vec3], tolerance: f64) -> Result<Body> {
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
        let offsets = uses.iter().map(|u| offset_of(body, face, *u, distance, tolerance)).collect::<Result<Vec<_>>>()?;
        let n = offsets.len();
        // Whether the corner at the end of each use (where the next one starts) is smooth: there
        // the two offsets meet end to end and need no spokes.
        let smooth: Vec<bool> = (0..n)
            .map(|i| {
                offsets
                    .get((i + 1) % n)
                    .is_some_and(|next| solidcore_ops::curve::runs_straight_on(arr(offsets[i].tangents[1]), arr(next.tangents[0]), SMOOTH))
            })
            .collect();
        for (i, o) in offsets.iter().enumerate() {
            let smooth_before = smooth.get((i + n - 1) % n).copied().unwrap_or(false);
            let smooth_after = smooth.get(i).copied().unwrap_or(false);
            // The offset runs the way its edge's curve does, against the loop on an edge the loop
            // runs backwards along: its spokes go at the ends it runs from and to.
            let into = o.start.filter(|_| !smooth_before).map(|(corner, end)| Curve::Line { start: arr(corner), end: arr(end) });
            let out_of = o.end.filter(|_| !smooth_after).map(|(corner, end)| Curve::Line { start: arr(end), end: arr(corner) });
            let reversed = |c: Option<Curve>| {
                c.map(|c| match c {
                    Curve::Line { start, end } => Curve::Line { start: end, end: start },
                    c => c,
                })
            };
            let (head, tail) = if o.forward { (into, out_of) } else { (reversed(out_of), reversed(into)) };
            let mut chain: Vec<Curve> = head.into_iter().collect();
            for (c, range) in &o.pieces {
                chain.push(crate::smlib_sweeps::edge_curve(c, *range)?);
            }
            chain.extend(tail);
            // The pieces meet end to end only when the offset was not cut: else each its own run.
            if o.pieces.len() == 1 {
                if !chain.is_empty() {
                    chains.push(chain);
                }
            } else {
                chains.extend(chain.into_iter().map(|c| vec![c]));
            }
            // The corner at this use's end, shared with the next use in the loop.
            let Some(next) = offsets.get((i + 1) % n).filter(|_| !smooth_after) else { continue };
            if let (Some((corner, p)), Some(_)) = (o.end, next.start)
                && let Some(arc) = corner_arc(body, face, planar, corner, p, o.tangents[1], next.tangents[0], distance, tolerance)?
            {
                chains.push(vec![arc]);
            }
        }
    }
    if chains.is_empty() {
        return Err(KernelError::Invalid(format!("{NAME}: the face has no edges to inset from")));
    }
    keeps_inside(body, keep, distance, planar)?;
    let cut = crate::surface_trim::trim_dropped_curves(NAME, body, &chains, keep, refusal)?;
    reaches_no_edge(body, &cut, distance)?;
    Ok(cut)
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
    Ok(Offset { start: spoke(first), end: spoke(last), pieces: made.curves, tangents, forward: u.forward })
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
        .map_err(|e| KernelError::Invalid(format!("inset surface: the arc round a re-entrant corner: {e}")))?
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

/// Refused when `cut` (what the inset kept of `body`) still reaches one of `body`'s edges: an
/// edge of it whose middle lies within half the distance of the original boundary. The kept
/// region's own boundary lies the distance from every edge along the face, and nearer than half
/// of it in space only on a face folded tighter than any inset reaches.
fn reaches_no_edge(body: &Body, cut: &Body, distance: f64) -> Result<()> {
    let r = body.record();
    let c = cut.record();
    let size = body.size().max(1e-9);
    for e in &c.edges {
        let Ok(curve) = solidcore_ops::eval_curve::ExactCurve::read(e.parameters()) else { continue };
        let [a, b] = e.interval;
        let Some(mid) = curve.point(0.5 * (a + b)) else { continue };
        for o in &r.edges {
            let Ok(Some(near)) = solidcore_ops::curve::closest_point_over(o.parameters(), o.interval, mid.into(), size * 1e-9) else { continue };
            if near.distance < 0.5 * distance {
                return Err(too_far(distance));
            }
        }
    }
    Ok(())
}

/// Refused when a point to keep lies within `distance` of one of the face's edges: it is in the
/// band the inset trims away, and where the face is narrower than twice the distance the
/// offsets of facing edges cross and bound a piece of that band too, which the cut would keep.
/// Measured in space, where on a plane the distance is the one along the face; on a curved face
/// a chord is a little shorter than the geodesic it spans (a thousandth shorter where the
/// surface turns about 0.15 rad along it), which the check allows.
fn keeps_inside(body: &Body, keep: &[Vec3], distance: f64, planar: bool) -> Result<()> {
    let r = body.record();
    let size = body.size().max(1e-9);
    let slack = if planar { 1e-9 } else { 1e-3 };
    for k in keep {
        for e in &r.edges {
            let Ok(Some(near)) = solidcore_ops::curve::closest_point_over(e.parameters(), e.interval, (*k).into(), size * 1e-9) else { continue };
            if near.distance < distance * (1.0 - slack) {
                return Err(too_far(distance));
            }
        }
    }
    Ok(())
}

fn too_far(distance: f64) -> KernelError {
    KernelError::Invalid(format!(
        "inset surface: at {distance} mm what is kept would reach the face's edges: pick a point at least that far inside the face, or use a smaller distance"
    ))
}

/// A cut's refusal in the user's words.
fn refusal(e: solidcraft_smlib::Error) -> KernelError {
    use solidcore_ops::Error as Ops;
    match e {
        solidcraft_smlib::Error::Refused(Ops::CurveDoesNotCut) => {
            KernelError::Invalid("inset surface: the offset of the face's edges doesn't divide the face; use a smaller distance".into())
        }
        solidcraft_smlib::Error::Refused(Ops::Unsupported(why)) => KernelError::Invalid(format!("inset surface: {why}")),
        e => crate::smlib_error("SMLib trim", e),
    }
}

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}
