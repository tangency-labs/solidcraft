//! Not upstream: where free edges of a sheet body stand inside faces of other sheets, chained end
//! to end: the lines those faces have to be divided along for the sheets to share edges there.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`foot_lines`], [`Feet`], [`FootLine`] | none |
//!
//! A free edge `e` stands on a face `f` that does not use it where
//!
//! - the whole of `e` lies on `f`'s surface continued: an edge that leaves the surface along its
//!   way crosses the face or turns away from it, and stands on it nowhere;
//! - some of the points of it that are looked at lie on `f` as it is trimmed, and on none of `f`'s
//!   own edges: an edge along a side of `f`, or along a line `f` is already divided on, needs no
//!   new one. The points are at [`STATIONS`] places along it, and in every part of it that `f`'s
//!   edges cut it into ([`curve_contacts`]), so that however long it is no part of `f` is missed;
//! - between the first and the last of the points on `f`, the edge is proved to lie on the surface
//!   ([`curve_closed_face_gap_bound`]). One it can't be proved of is no line, and is named apart.
//!
//! "On" the face is within the distance the sheets are to be sewn at, and no more: an edge farther
//! off, whatever its own tolerance, would have the face divided and then not be sewn to it. An
//! edge is on one of the face's own edges within twice its own tolerance too, where that is more, so
//! that no sliver is cut beside one.
//!
//! A sheet that lies along the face where its edge does (two flat sheets that overlap in one plane)
//! doesn't stand on it: dividing both would leave the overlap doubled. It is not listed.
//!
//! Edges on one face that meet end to end are one line, so that a corner is not divided as two
//! straight cuts through each other. Where more than two meet, the two that go on straightest are
//! joined and the others end there. A face's lines are given longest first: dividing the face along
//! one can put the others on an edge already, so the caller divides it along one and asks again.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use std::collections::{BTreeMap, BTreeSet};

use crate::curve::curve::CurveKind;
use crate::error::query::QueryFailure;
use crate::geom::extent3d::Extent3d;
use crate::intersect::api_intersectors::curve_contacts;
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve::p2::BoundingBoxRequest;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::query::api_queries::{
    face_parameters_at_point, faces_closest_distances_within, get_edges, get_faces, normals_cross,
};
use crate::query::brep::evaluate_surface_normal;
use crate::query::curve_surface_gap::curve_closed_face_gap_bound;
use crate::query::edge::{calculate_bounding_box, closest_point};
use crate::query::face_surface::face_surface_heights;
use crate::topology::edgeuse::p1::edge_is_lamina;
use crate::topology::{edge, Brep, BrepId, EdgeId, FaceId};
use crate::{Point3, Result, SolidError, Vec3};

const OP: &str = "query::foot_lines";

/// How many points of an edge are looked at: the middles of as many equal parts of its interval, so
/// that none is an end, where other edges meet it.
const STATIONS: u32 = 16;

/// Where the parts of an edge between the edges of a face are looked at besides, as fractions of
/// each part.
const PARTS: [f64; 3] = [0.25, 0.5, 0.75];

/// Two directions out of a point nearer each other than this cosine (0.8 degrees) are one line
/// folded back on itself, not a corner.
const FOLDED: f64 = 0.9999;

/// The cosine of the angle (1 degree) up to which a sheet runs along the face its edge is on, as
/// Split Face's sweep does.
const ALONG: f64 = 0.999_847_695;

/// Most proofs asked for one edge: more than halving down to a seam takes on both its sides
/// ([`proved_along`]).
const PROOFS: usize = 160;

/// The part of the tolerance below which a tighter proof changes nothing.
const FLOOR: f64 = 0.01;

/// Free edges that stand inside a face, end to end ([`foot_lines`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FootLine {
    /// The face.
    pub face: FaceId,
    /// The edges in order, each with whether the line runs along its curve.
    pub edges: Vec<(EdgeId, bool)>,
}

/// What [`foot_lines`] finds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Feet {
    /// The lines, in the faces' order, those of one face longest first.
    pub lines: Vec<FootLine>,
    /// Edges that look to stand inside a face and can't be proved to, each once.
    pub unproved: Vec<EdgeId>,
}

/// A free edge, sampled.
struct Free {
    id: EdgeId,
    faces: Vec<FaceId>,
    tolerance: f64,
    /// Its points at the stations, each with its parameter.
    stations: Vec<(f64, Point3)>,
    /// Its start and its end, each with the unit direction into the edge.
    ends: [(Point3, Vec3); 2],
    length: f64,
    holds: Extent3d,
}

/// The lines free edges of `brep` stand on inside faces of others, with the edges that can't be
/// proved to; empty where no edge stands inside a face. `reach` is the distance the
/// sheets are to be sewn at. Missing UV trims may be created on `brep`, as a face classification
/// does.
///
/// # Errors
/// [`QueryFailure::InvalidReach`] for a `reach` that is not finite and at least zero; a dangling
/// id; a cancellation.
pub fn foot_lines(k: &mut Kernel, brep: &mut Brep, reach: f64) -> Result<Feet> {
    if !reach.is_finite() || reach < 0.0 {
        return Err(SolidError::query(OP, QueryFailure::InvalidReach));
    }
    let free = free_edges(k, brep, reach)?;
    let faces = known(get_faces(brep))?.unwrap_or_default();
    if free.is_empty() || faces.is_empty() {
        return Ok(Feet::default());
    }
    let points: Vec<Point3> = free
        .iter()
        .flat_map(|e| e.stations.iter().map(|s| s.1))
        .collect();
    let widest = free.iter().fold(reach, |w, e| w.max(e.tolerance));
    let id = BrepId::from_index(0);
    let rows = faces_closest_distances_within(k, brep, id, &faces, &points, widest)?;
    let own = edges_of_faces(brep)?;
    let mut feet = Feet::default();
    for (&face, row) in faces.iter().zip(&rows) {
        k.check_cancelled(OP)?;
        let sides = own.get(&face).map_or(&[][..], Vec::as_slice);
        let mut on: Vec<&Free> = Vec::new();
        let mut rest = row.as_slice();
        for e in &free {
            let (these, after) = rest
                .split_at_checked(e.stations.len())
                .unwrap_or((&[], &[]));
            rest = after;
            if e.faces.contains(&face) {
                continue;
            }
            let (stands, there) = stands_inside(k, brep, e, (face, sides), these, reach)?;
            if stands != Stands::Not
                && !lies_on_another(k, brep, e, &on)?
                && leaves_the_face(k, brep, e, face, &there)?
            {
                if stands == Stands::Proved {
                    on.push(e);
                } else if !feet.unproved.contains(&e.id) {
                    feet.unproved.push(e.id);
                }
            }
        }
        let lines = lines_of(&on, reach).into_iter();
        feet.lines
            .extend(lines.map(|edges| FootLine { face, edges }));
    }
    Ok(feet)
}

/// `answer`, or `None` where the kernel has none; a cancellation is passed on.
fn known<T>(answer: Result<T>) -> Result<Option<T>> {
    match answer {
        Ok(answer) => Ok(Some(answer)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The edges each face uses.
fn edges_of_faces(brep: &Brep) -> Result<BTreeMap<FaceId, Vec<EdgeId>>> {
    let mut own: BTreeMap<FaceId, Vec<EdgeId>> = BTreeMap::new();
    for e in known(get_edges(brep))?.unwrap_or_default() {
        for f in edge::faces(brep, e, None)? {
            own.entry(f).or_default().push(e);
        }
    }
    Ok(own)
}

/// The free edges of `brep`, sampled; one with no curve of its own to evaluate, or no length, is
/// left out.
fn free_edges(k: &Kernel, brep: &Brep, reach: f64) -> Result<Vec<Free>> {
    let mut out = Vec::new();
    for id in known(get_edges(brep))?.unwrap_or_default() {
        k.check_cancelled(OP)?;
        if edge_is_lamina(brep, id)? {
            out.extend(known(sampled(k, brep, id, reach))?.flatten());
        }
    }
    Ok(out)
}

fn sampled(k: &Kernel, brep: &Brep, id: EdgeId, reach: f64) -> Result<Option<Free>> {
    let Some(curve) = edge::curve(brep, id)? else {
        return Ok(None);
    };
    if matches!(curve.kind(), CurveKind::Composite(_)) {
        return Ok(None);
    }
    let interval = edge::interval(brep, id)?;
    let (first, leaving) = point_and_tangent(k, brep, id, interval.min())?;
    let (last, arriving) = point_and_tangent(k, brep, id, interval.max())?;
    let mut stations = Vec::new();
    let (mut length, mut from) = (0.0, first);
    for i in 0..STATIONS {
        let t = interval.evaluate((f64::from(i) + 0.5) / f64::from(STATIONS));
        let at = curve.evaluate_point(k, t)?;
        length += from.distance(at);
        from = at;
        stations.push((t, at));
    }
    length += from.distance(last);
    let tolerance = reach.max(2.0 * edge::tolerance(brep, id)?);
    let request = BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    let holds = calculate_bounding_box(k, brep, id, request, false)?.normal;
    let Some(holds) = holds.filter(|_| length.is_finite() && length > tolerance) else {
        return Ok(None);
    };
    Ok(Some(Free {
        id,
        faces: edge::faces(brep, id, None)?,
        tolerance,
        stations,
        ends: [(first, leaving), (last, -arriving)],
        length,
        holds,
    }))
}

/// The point of edge `id` at `t` and its unit tangent there.
fn point_and_tangent(k: &Kernel, brep: &Brep, id: EdgeId, t: f64) -> Result<(Point3, Vec3)> {
    let curve = edge::curve(brep, id)?
        .ok_or_else(|| SolidError::invalid_input(OP, "an edge without a curve"))?;
    match curve.evaluate(k, t, 1, true, true)?.as_slice() {
        [at, tangent, ..] => Ok((*at, tangent.unitize()?)),
        _ => Err(SolidError::invalid_input(OP, "a curve without a tangent")),
    }
}

/// Whether an edge stands inside a face ([`stands_inside`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stands {
    Not,
    Proved,
    /// Every point looked at says it does, and the proof was not found.
    Unproved,
}

/// Whether `e` stands inside `face`, whose edges are `sides` and whose distance from each of `e`'s
/// stations is `row` (the module's rule), with the points of `e` found on the face, in order.
fn stands_inside(
    k: &mut Kernel,
    brep: &mut Brep,
    e: &Free,
    (face, sides): (FaceId, &[EdgeId]),
    row: &[Option<f64>],
    reach: f64,
) -> Result<(Stands, Vec<(f64, Point3)>)> {
    let nowhere = Ok((Stands::Not, Vec::new()));
    let mut on: Vec<(f64, Point3)> = e
        .stations
        .iter()
        .zip(row)
        .filter(|(_, d)| d.is_some_and(|d| d <= reach))
        .map(|(s, _)| *s)
        .collect();
    // Only the face's own edges whose box meets this edge's can have one of its points on them.
    let mut near = Vec::new();
    for &side in sides {
        if boxes_meet(k, brep, e, side)? {
            near.push(side);
        }
    }
    if on.is_empty() && near.is_empty() {
        return nowhere;
    }
    let points: Vec<Point3> = e.stations.iter().map(|s| s.1).collect();
    let over = known(face_surface_heights(k, brep, face, &points))?.unwrap_or_default();
    if over.is_empty() || !over.iter().all(|h| h.is_some_and(|h| h.height <= reach)) {
        return nowhere;
    }
    on.extend(on_parts_between(k, brep, e, face, &near, reach)?);
    on.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (Some(&first), Some(&last)) = (on.first(), on.last()) else {
        return nowhere;
    };
    let mut inside = false;
    for (_, p) in &on {
        if !on_an_edge(k, brep, &near, *p, e.tolerance)? {
            inside = true;
            break;
        }
    }
    if !inside {
        return nowhere;
    }
    let whole = edge::interval(brep, e.id)?;
    // One point on the face has the stretch to its neighbours; more have the stretch between them.
    let half = (whole.max() - whole.min()) / f64::from(2 * STATIONS);
    let range = if first.0 < last.0 {
        [first.0, last.0]
    } else {
        [first.0 - half, first.0 + half]
    };
    let Some(curve) = edge::curve(brep, e.id)? else {
        return Ok((Stands::Unproved, on));
    };
    let Some(curve) = known(curve.bspline_part(k))?.flatten() else {
        return Ok((Stands::Unproved, on));
    };
    let proved = proved_along(k, brep, face, &curve, range, reach)?;
    let stands = if proved {
        Stands::Proved
    } else {
        Stands::Unproved
    };
    Ok((stands, on))
}

/// The points of `e` on `face` at [`PARTS`] of each part that the face's edges `sides` cut it into.
/// None where an edge's meeting with it can't be told: the stations are then all there is.
fn on_parts_between(
    k: &mut Kernel,
    brep: &mut Brep,
    e: &Free,
    face: FaceId,
    sides: &[EdgeId],
    reach: f64,
) -> Result<Vec<(f64, Point3)>> {
    let Some(curve) = edge::curve(brep, e.id)?.cloned() else {
        return Ok(Vec::new());
    };
    let interval = edge::interval(brep, e.id)?;
    let mut cuts = vec![interval.min(), interval.max()];
    for &side in sides {
        k.check_cancelled(OP)?;
        let Some(other) = edge::curve(brep, side)? else {
            continue;
        };
        let along = edge::interval(brep, side)?;
        let met = known(curve_contacts(
            k,
            &curve,
            &interval,
            other,
            &along,
            e.tolerance,
        ))?;
        if let Some(met) = met {
            cuts.extend(met.points.iter().map(|p| p.0));
            cuts.extend(met.stretches.iter().flatten().map(|p| p.0));
        }
    }
    cuts.retain(|t| (interval.min()..=interval.max()).contains(t));
    cuts.sort_by(f64::total_cmp);
    let mut found = Vec::new();
    for (from, to) in cuts.iter().zip(cuts.iter().skip(1)) {
        for share in PARTS {
            let t = from + share * (to - from);
            if *from < t && t < *to {
                found.push((t, curve.evaluate_point(k, t)?));
            }
        }
    }
    let points: Vec<Point3> = found.iter().map(|p| p.1).collect();
    let id = BrepId::from_index(0);
    let rows = known(faces_closest_distances_within(
        k,
        brep,
        id,
        &[face],
        &points,
        reach,
    ))?;
    let rows = rows.unwrap_or_default();
    let on = found
        .into_iter()
        .zip(rows.iter().flatten())
        .filter(|(_, d)| d.is_some_and(|d| d <= reach));
    Ok(on.map(|(p, _)| p).collect())
}

/// Whether `e`'s own face stands off `face` somewhere along the part of `e` that is on it, looked at
/// in its points `there`: the two are more than [`ALONG`] apart in direction there. True too where
/// neither normal is known.
fn leaves_the_face(
    k: &mut Kernel,
    brep: &mut Brep,
    e: &Free,
    face: FaceId,
    there: &[(f64, Point3)],
) -> Result<bool> {
    let Some(&own) = e.faces.first() else {
        return Ok(false);
    };
    let mut along = false;
    for (_, p) in there {
        // The point is on both within the edge's tolerance; the parameters are the nearest ones.
        let n = known(normal_there(k, brep, face, *p, e.tolerance))?.flatten();
        let m = known(normal_there(k, brep, own, *p, e.tolerance))?.flatten();
        if let (Some(n), Some(m)) = (n, m) {
            if normals_cross(n, m, ALONG) {
                return Ok(true);
            }
            along = true;
        }
    }
    Ok(!along)
}

/// The unit normal of `face`'s surface at `p`, whichever way the face is used.
fn normal_there(
    k: &Kernel,
    brep: &mut Brep,
    face: FaceId,
    p: Point3,
    tolerance: f64,
) -> Result<Option<Vec3>> {
    let Some(uv) = face_parameters_at_point(k, brep, face, p, tolerance)? else {
        return Ok(None);
    };
    let n = evaluate_surface_normal(k, brep.face(face)?.surface.as_ref(), uv)?;
    Ok(Some(n.unitize()?))
}

/// Whether `curve` is proved to lie within `reach` of `face`'s surface over `range`.
///
/// A curve that runs on across a closed face's seam has no useful bound over the whole of it: the
/// proof reads its points past the seam at the seam ([`curve_closed_face_gap_bound`]). A part that
/// can't be proved is halved, so that the parts on both sides of the seam are proved on their own;
/// the one across it is bounded by its own length, and passes once that is within `reach`. A
/// curve off the face stays unproved, and is given up after [`PROOFS`].
fn proved_along(
    k: &Kernel,
    brep: &Brep,
    face: FaceId,
    curve: &BSplineCurve,
    range: [f64; 2],
    reach: f64,
) -> Result<bool> {
    let mut parts = vec![range];
    let mut asked = 0;
    while let Some([from, to]) = parts.pop() {
        k.check_cancelled(OP)?;
        if asked == PROOFS {
            return Ok(false);
        }
        asked += 1;
        let gap = known(curve_closed_face_gap_bound(
            k,
            brep,
            face,
            curve,
            [from, to],
            FLOOR * reach,
        ))?;
        if gap.flatten().is_some_and(|gap| gap <= reach) {
            continue;
        }
        let middle = 0.5 * (from + to);
        if !(from < middle && middle < to) {
            return Ok(false);
        }
        parts.push([middle, to]);
        parts.push([from, middle]);
    }
    Ok(true)
}

/// Whether the box of edge `side` comes within `e`'s tolerance of `e`'s; true where the kernel has
/// no box for it.
fn boxes_meet(k: &Kernel, brep: &Brep, e: &Free, side: EdgeId) -> Result<bool> {
    let request = BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    let bounds = known(calculate_bounding_box(k, brep, side, request, false))?;
    let Some(mut other) = bounds.and_then(|b| b.normal) else {
        return Ok(true);
    };
    other.expand_absolute(e.tolerance);
    let own = &e.holds;
    Ok(other.min.x <= own.max.x
        && other.max.x >= own.min.x
        && other.min.y <= own.max.y
        && other.max.y >= own.min.y
        && other.min.z <= own.max.z
        && other.max.z >= own.min.z)
}

/// Whether `p` is within `tolerance` of one of `edges`.
fn on_an_edge(
    k: &Kernel,
    brep: &Brep,
    edges: &[EdgeId],
    p: Point3,
    tolerance: f64,
) -> Result<bool> {
    for &e in edges {
        if known(closest_point(k, brep, e, p))?
            .flatten()
            .is_some_and(|c| c.distance <= tolerance)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether every point of `e` looked at lies on one of `others`: a second sheet standing on the
/// same line, which the line of the first is the line of.
fn lies_on_another(k: &Kernel, brep: &Brep, e: &Free, others: &[&Free]) -> Result<bool> {
    let ids: Vec<EdgeId> = others.iter().map(|o| o.id).collect();
    for (_, p) in &e.stations {
        if !on_an_edge(k, brep, &ids, *p, e.tolerance)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// An end of the edge at a place in a list: false its start, true its end.
type End = (usize, bool);

/// The lines of `on`'s edges end to end, longest first, two as long in the edges' order.
fn lines_of(on: &[&Free], reach: f64) -> Vec<Vec<(EdgeId, bool)>> {
    let joined = joined_ends(on, reach);
    let mut seen: BTreeSet<usize> = BTreeSet::new();
    let mut lines: Vec<(f64, Vec<(EdgeId, bool)>)> = Vec::new();
    for i in 0..on.len() {
        if seen.contains(&i) {
            continue;
        }
        // Back to the line's start, or round to this edge again.
        let mut start: End = (i, false);
        for _ in 0..on.len() {
            match joined.get(&start) {
                Some(&(j, end)) if j != i => start = (j, !end),
                _ => break,
            }
        }
        // Then along it: `start` is the end each edge is entered at.
        let (mut line, mut length) = (Vec::new(), 0.0);
        let mut at = Some(start);
        while let Some((j, entered_at_end)) = at {
            if !seen.insert(j) {
                break;
            }
            let Some(e) = on.get(j) else { break };
            line.push((e.id, !entered_at_end));
            length += e.length;
            at = joined.get(&(j, !entered_at_end)).copied();
        }
        lines.push((length, line));
    }
    lines.sort_by(|a, b| b.0.total_cmp(&a.0));
    lines.into_iter().map(|(_, line)| line).collect()
}

/// Which end of `on`'s edges goes on in which: at each point where ends meet, the two that go on
/// straightest.
fn joined_ends(on: &[&Free], reach: f64) -> BTreeMap<End, End> {
    let ends: Vec<(End, Point3, Vec3, f64)> = on
        .iter()
        .enumerate()
        .flat_map(|(i, e)| {
            let [start, end] = e.ends;
            [
                ((i, false), start.0, start.1, e.tolerance),
                ((i, true), end.0, end.1, e.tolerance),
            ]
        })
        .collect();
    // Every pair of ends that meet, straightest first.
    let mut pairs: Vec<(f64, End, End)> = Vec::new();
    for (n, (a, at, into, tolerance)) in ends.iter().enumerate() {
        for (b, other, away, others) in ends.iter().skip(n + 1) {
            let turn = into.dot(*away);
            if at.distance(*other) <= reach.max(*tolerance).max(*others) && turn < FOLDED {
                pairs.push((turn, *a, *b));
            }
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    // An end has one other: where three meet, two are joined and the third ends there.
    let mut joined: BTreeMap<End, End> = BTreeMap::new();
    for (_, a, b) in pairs {
        if !joined.contains_key(&a) && !joined.contains_key(&b) {
            joined.insert(a, b);
            joined.insert(b, a);
        }
    }
    joined
}
