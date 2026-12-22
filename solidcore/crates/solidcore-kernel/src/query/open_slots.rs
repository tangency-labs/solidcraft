//! Not upstream: the narrow slots a sewn sheet body leaves open between the sheets it was sewn
//! from, where a free side of one stops short of another along the line they were to meet on.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`open_slots`], [`OpenSlot`], [`ShortSide`] | none |
//!
//! **What a slot is.** Two faces `F` and `G` of different members (the sheets sewn), and a free
//! edge `e` of `F` that stops short of `G`. Something of the body must wait where `F` would have
//! met `G`; it is one of two things:
//!
//! - *an edge*: a free edge of `G` lies on `F`'s surface continued, beyond `e` and along it. `G`
//!   was cut there by `F`'s surface, and `F` does not reach the cut;
//! - *a corner*: a free vertex lies on both surfaces continued, `F` stops short of it by an edge
//!   that runs along the line the surfaces meet on, and `G` holds the vertex or stops short of
//!   it in the same way.
//!
//! A rim with nothing waiting beyond it is open on purpose, and is no slot: an outer side, a
//! sheet narrower or lower than the other, two sheets that only lie near each other. Nor is a
//! window: where the waiting edge is joined to `F` at both its ends, `F` reaches `G` on either
//! side of the opening, which is a hole or a notch cut in `F` ([`is_window`]). A side that bows
//! away from `G` between two ends that reach it looks the same, and is passed over with them.
//!
//! **No length is assumed.** A point is on a surface or a face within the tolerance of the pair:
//! the distance the sheets were sewn at, or the two entities' own tolerances together where that
//! is more. A slot is wider than that tolerance and no wider than the short edge is long: past
//! it the sheets stand apart, with no gap *along* a side. An edge runs along another, or across
//! it, by the half right angle between the two. The gap must leave `G`'s surface
//! ([`LEAVES_SURFACE`]), or the two faces only go on in each other.
//!
//! The points are samples ([`STATIONS`]) and the feet are solves: this finds slots to tell a
//! person of, and proves nothing.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use std::collections::BTreeMap;
use std::f64::consts::FRAC_1_SQRT_2;

use crate::curve::curve::CurveKind;
use crate::error::query::QueryFailure;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve::p2::BoundingBoxRequest;
use crate::query::api_queries::{faces_closest_distances_within, get_edges, get_faces};
use crate::query::edge::{calculate_bounding_box, closest_point};
use crate::query::face_surface::{face_surface_heights, SurfaceHeight};
use crate::topology::edgeuse::p1::edge_is_lamina;
use crate::topology::{edge, vertex, Brep, BrepId, EdgeId, FaceId, VertexId};
use crate::{Point3, Result, SolidError, Vec3};

const OP: &str = "query::open_slots";

/// Where an edge is sampled, as fractions of its interval: the middles of nine equal parts, so
/// that no sample is an end, where other edges meet it.
const STATIONS: [f64; 9] = [
    1.0 / 18.0,
    3.0 / 18.0,
    5.0 / 18.0,
    7.0 / 18.0,
    9.0 / 18.0,
    11.0 / 18.0,
    13.0 / 18.0,
    15.0 / 18.0,
    17.0 / 18.0,
];

/// The least slope at which a gap leaves the other face's surface: a thousandth of its width.
/// Under it the two faces go on in each other, side by side in one surface.
const LEAVES_SURFACE: f64 = 1e-3;

/// A side that stops short.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShortSide {
    /// The free edge.
    pub edge: EdgeId,
    /// Its face.
    pub face: FaceId,
    /// A point of the edge at the gap.
    pub at: Point3,
}

/// A slot left open between two faces ([`open_slots`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpenSlot {
    /// The side that stops short of `other`.
    pub short: ShortSide,
    /// The face it stops short of.
    pub other: FaceId,
    /// That face's own side, where it stops short of the first as well.
    pub other_short: Option<ShortSide>,
    /// The widest gap found.
    pub gap: f64,
}

/// A free edge, sampled.
struct Rim {
    edge: EdgeId,
    face: FaceId,
    member: usize,
    tolerance: f64,
    ends: [Option<VertexId>; 2],
    /// Its two ends.
    tips: [Point3; 2],
    /// Its points at [`STATIONS`], each with the unit tangent.
    stations: Vec<(Point3, Vec3)>,
    length: f64,
    /// A box holding it.
    holds: Extent3d,
}

/// The point of an edge nearest a point.
struct Foot {
    at: Point3,
    tangent: Vec3,
    distance: f64,
}

/// A place where a rim stops short: `at` on it, `to` what waits beyond it.
#[derive(Clone, Copy)]
struct Place {
    at: Point3,
    to: Point3,
    gap: f64,
}

/// An edge waiting beyond a rim, before the places are known to be free.
struct Waiting {
    /// Positions in the rims: the short one and the waiting one.
    short: usize,
    waits: usize,
    places: Vec<Place>,
    /// The widest gap at the waiting edge's ends, which may lie on other faces.
    at_ends: f64,
    tolerance: f64,
}

/// A rim short of a free vertex, before the vertex's faces are known.
struct ShortOf {
    rim: usize,
    vertex: VertexId,
    place: Place,
    tangent: Vec3,
    /// The unit normal of the rim's surface at the vertex.
    normal: Vec3,
    /// The rim's middle.
    middle: Point3,
    tolerance: f64,
}

/// The slots left open in `brep` between faces of different members. `members` names the faces to
/// look at, each with its member; a face not named is only something that may fill a gap.
/// `reach` is the distance the body was sewn at. One slot for each gap ([`one_per_gap`]), in the
/// order of the short edge. Missing UV trims may be created on `brep`, as a face classification does.
///
/// A curve or a surface the kernel has no answer for is passed over: the slot is not told of.
///
/// # Errors
/// [`QueryFailure::InvalidReach`] for a `reach` that is not finite and at least zero; a dangling
/// id; a cancellation.
pub fn open_slots(
    k: &mut Kernel,
    brep: &mut Brep,
    members: &[(FaceId, usize)],
    reach: f64,
) -> Result<Vec<OpenSlot>> {
    if !reach.is_finite() || reach < 0.0 {
        return Err(SolidError::query(OP, QueryFailure::InvalidReach));
    }
    let member: BTreeMap<FaceId, usize> = members.iter().copied().collect();
    let (rims, edges_of) = rims(k, brep, &member)?;
    let edges = waiting_edges(k, brep, &rims, &edges_of, reach)?;
    let corners = short_of_corners(k, brep, &rims, &edges_of, reach)?;
    if edges.is_empty() && corners.is_empty() {
        return Ok(Vec::new());
    }
    let near = Near::of(k, brep, &edges, &corners)?;
    let mut found = Vec::new();
    for w in &edges {
        found.extend(edge_slot(&rims, w, &near));
    }
    corner_slots(k, brep, &rims, &corners, &near, &member, &mut found)?;
    one_per_gap(brep, &member, found)
}

/// `answer`, or `None` where the kernel has none; a cancellation is passed on.
fn known<T>(answer: Result<T>) -> Result<Option<T>> {
    match answer {
        Ok(answer) => Ok(Some(answer)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The free edges of the faces in `member`, and every edge of each of those faces.
fn rims(
    k: &Kernel,
    brep: &Brep,
    member: &BTreeMap<FaceId, usize>,
) -> Result<(Vec<Rim>, BTreeMap<FaceId, Vec<EdgeId>>)> {
    let mut rims = Vec::new();
    let mut edges_of: BTreeMap<FaceId, Vec<EdgeId>> = BTreeMap::new();
    // A body without edges has no side to stop short: no answer, not a failure.
    for id in known(get_edges(brep))?.unwrap_or_default() {
        let faces = edge::faces(brep, id, None)?;
        for f in &faces {
            if member.contains_key(f) {
                edges_of.entry(*f).or_default().push(id);
            }
        }
        let [face] = faces.as_slice() else { continue };
        let Some(&member) = member.get(face) else {
            continue;
        };
        if !edge_is_lamina(brep, id)? {
            continue;
        }
        if let Some(rim) = known(rim(k, brep, id, *face, member))?.flatten() {
            rims.push(rim);
        }
    }
    Ok((rims, edges_of))
}

/// One free edge sampled; `None` for one with no curve of its own to evaluate, or no length.
fn rim(k: &Kernel, brep: &Brep, id: EdgeId, face: FaceId, member: usize) -> Result<Option<Rim>> {
    let Some(curve) = edge::curve(brep, id)? else {
        return Ok(None);
    };
    if matches!(curve.kind(), CurveKind::Composite(_)) {
        return Ok(None);
    }
    let interval = edge::interval(brep, id)?;
    let first = curve.evaluate_point(k, interval.min())?;
    let end = curve.evaluate_point(k, interval.max())?;
    let mut stations = Vec::new();
    let (mut length, mut last) = (0.0, first);
    for s in STATIONS {
        let (at, tangent) = point_and_tangent(k, brep, id, interval.evaluate(s))?;
        length += last.distance(at);
        last = at;
        stations.push((at, tangent));
    }
    length += last.distance(end);
    let request = BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    let Some(holds) = calculate_bounding_box(k, brep, id, request, false)?.normal else {
        return Ok(None);
    };
    let tolerance = edge::tolerance(brep, id)?;
    if !length.is_finite() || length <= tolerance {
        return Ok(None);
    }
    let (from, to) = edge::start_end_vertices(brep, id)?;
    Ok(Some(Rim {
        edge: id,
        face,
        member,
        tolerance,
        ends: [from, to],
        tips: [first, end],
        stations,
        length,
        holds,
    }))
}

/// The point of edge `id` at `t` and its unit tangent there.
fn point_and_tangent(k: &Kernel, brep: &Brep, id: EdgeId, t: f64) -> Result<(Point3, Vec3)> {
    let curve = edge::curve(brep, id)?
        .ok_or_else(|| SolidError::invalid_input(OP, "an edge without a curve"))?;
    let values = curve.evaluate(k, t, 1, true, true)?;
    match values.as_slice() {
        [at, tangent, ..] => Ok((*at, tangent.unitize()?)),
        _ => Err(SolidError::invalid_input(OP, "a curve without a tangent")),
    }
}

/// The point of edge `id` nearest `p`; `None` where the kernel finds none.
fn foot(k: &Kernel, brep: &Brep, id: EdgeId, p: Point3) -> Result<Option<Foot>> {
    let Some(c) = known(closest_point(k, brep, id, p))?.flatten() else {
        return Ok(None);
    };
    Ok(
        known(point_and_tangent(k, brep, id, c.parameter))?.map(|(at, tangent)| Foot {
            at,
            tangent,
            distance: p.distance(at),
        }),
    )
}

/// Whether no edge in `edges` comes nearer `p` than `distance`, by more than `tolerance`.
fn is_nearest(
    k: &Kernel,
    brep: &Brep,
    edges: Option<&Vec<EdgeId>>,
    p: Point3,
    distance: f64,
    tolerance: f64,
) -> Result<bool> {
    for &other in edges.into_iter().flatten() {
        if let Some(c) = known(closest_point(k, brep, other, p))?.flatten() {
            if c.distance + tolerance < distance {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Whether two directions run along each other: nearer parallel than square.
fn along(a: Vec3, b: Vec3) -> bool {
    a.direction_cosine(b, 0.0)
        .is_some_and(|c| c.abs() > FRAC_1_SQRT_2)
}

/// The height of each of `points` over face `f`'s surface continued; no answers where the
/// surface has none.
fn heights(
    k: &Kernel,
    brep: &Brep,
    f: FaceId,
    points: &[Point3],
) -> Result<Vec<Option<SurfaceHeight>>> {
    Ok(known(face_surface_heights(k, brep, f, points))?.unwrap_or_default())
}

/// Whether the point a height was taken of lies off the surface by more than a gap that runs in
/// the surface would.
fn leaves(height: &SurfaceHeight, gap: f64, tolerance: f64) -> bool {
    height.distance > tolerance.max(LEAVES_SURFACE * gap)
}

/// Whether a waiting edge between the vertices `ends` closes off an opening of the face `edges`
/// bound: both ends are the face's own vertices, two different ones.
fn is_window(
    brep: &Brep,
    ends: [Option<VertexId>; 2],
    edges: Option<&Vec<EdgeId>>,
) -> Result<bool> {
    let [Some(from), Some(to)] = ends else {
        return Ok(false);
    };
    if from == to {
        return Ok(false);
    }
    let (mut at_from, mut at_to) = (false, false);
    for &e in edges.into_iter().flatten() {
        let (start, end) = edge::start_end_vertices(brep, e)?;
        for v in start.into_iter().chain(end) {
            at_from |= v == from;
            at_to |= v == to;
        }
    }
    Ok(at_from && at_to)
}

/// The free edges that wait beyond a rim of another member, on its surface and along it.
fn waiting_edges(
    k: &Kernel,
    brep: &Brep,
    rims: &[Rim],
    edges_of: &BTreeMap<FaceId, Vec<EdgeId>>,
    reach: f64,
) -> Result<Vec<Waiting>> {
    let mut order: Vec<(usize, &Rim)> = rims.iter().enumerate().collect();
    order.sort_by(|a, b| a.1.holds.min.x.total_cmp(&b.1.holds.min.x));
    let mut out = Vec::new();
    for (short, e) in rims.iter().enumerate() {
        k.check_cancelled(OP)?;
        let mut within = e.holds;
        within.expand_absolute(e.length);
        for &(waits, g) in &order {
            if g.holds.min.x > within.max.x {
                break;
            }
            if g.member == e.member || g.holds.are_disjoint(&within, 0.0) {
                continue;
            }
            let tolerance = reach.max(e.tolerance + g.tolerance);
            let mut places = Vec::new();
            for &(to, direction) in &g.stations {
                // The samples of `e` bound its distance from above; no foot is solved for a
                // point its box already puts too far.
                if !within.contains_point(to, 0.0) {
                    continue;
                }
                let Some(f) = foot(k, brep, e.edge, to)? else {
                    continue;
                };
                if f.distance > tolerance
                    && f.distance <= e.length
                    && along(f.tangent, direction)
                    && !along(to - f.at, f.tangent)
                {
                    places.push(Place {
                        at: f.at,
                        to,
                        gap: f.distance,
                    });
                }
            }
            if places.is_empty() || is_window(brep, g.ends, edges_of.get(&e.face))? {
                continue;
            }
            let tos: Vec<Point3> = places.iter().map(|p| p.to).collect();
            let ats: Vec<Point3> = places.iter().map(|p| p.at).collect();
            let over_short = heights(k, brep, e.face, &tos)?;
            let over_other = heights(k, brep, g.face, &ats)?;
            let mut kept = Vec::new();
            for ((p, over), other) in places.into_iter().zip(over_short).zip(over_other) {
                let (Some(over), Some(other)) = (over, other) else {
                    continue;
                };
                if over.height <= tolerance
                    && leaves(&other, p.gap, tolerance)
                    && is_nearest(k, brep, edges_of.get(&e.face), p.to, p.gap, tolerance)?
                {
                    kept.push(p);
                }
            }
            if kept.is_empty() {
                continue;
            }
            let mut at_ends = 0.0_f64;
            for tip in g.tips {
                let Some(f) = foot(k, brep, e.edge, tip)? else {
                    continue;
                };
                // Past the end of `e` only the part across it is the gap's.
                let off = tip - f.at;
                let across = (off - f.tangent * off.dot(f.tangent)).length();
                if across <= e.length
                    && is_nearest(k, brep, edges_of.get(&e.face), tip, f.distance, tolerance)?
                {
                    at_ends = at_ends.max(across);
                }
            }
            out.push(Waiting {
                short,
                waits,
                places: kept,
                at_ends,
                tolerance,
            });
        }
    }
    Ok(out)
}

/// The free vertices a rim stops short of, each on the rim's surface continued.
fn short_of_corners(
    k: &Kernel,
    brep: &Brep,
    rims: &[Rim],
    edges_of: &BTreeMap<FaceId, Vec<EdgeId>>,
    reach: f64,
) -> Result<Vec<ShortOf>> {
    let mut corners: BTreeMap<VertexId, Point3> = BTreeMap::new();
    for r in rims {
        for v in r.ends.into_iter().flatten() {
            corners.insert(v, vertex::point(brep, v)?);
        }
    }
    let mut out = Vec::new();
    for (i, e) in rims.iter().enumerate() {
        k.check_cancelled(OP)?;
        let mut within = e.holds;
        within.expand_absolute(e.length);
        let mut places = Vec::new();
        for (&v, &to) in &corners {
            if !within.contains_point(to, 0.0) {
                continue;
            }
            let tolerance = reach.max(e.tolerance + vertex::tolerance(brep, v)?);
            let Some(f) = foot(k, brep, e.edge, to)? else {
                continue;
            };
            if f.distance > tolerance
                && f.distance <= e.length
                && !along(to - f.at, f.tangent)
                && is_nearest(k, brep, edges_of.get(&e.face), to, f.distance, tolerance)?
            {
                let gap = f.distance;
                places.push((v, Place { at: f.at, to, gap }, f.tangent, tolerance));
            }
        }
        let tos: Vec<Point3> = places.iter().map(|p| p.1.to).collect();
        if tos.is_empty() {
            continue;
        }
        let Some(&(middle, _)) = e.stations.get(4) else {
            continue;
        };
        let over = heights(k, brep, e.face, &tos)?;
        for ((vertex, place, tangent, tolerance), over) in places.into_iter().zip(over) {
            let Some(over) = over.filter(|o| o.height <= tolerance) else {
                continue;
            };
            out.push(ShortOf {
                rim: i,
                vertex,
                place,
                tangent,
                normal: over.normal,
                middle,
                tolerance,
            });
        }
    }
    Ok(out)
}

/// The faces of the body near the points the candidates name.
struct Near {
    faces: Vec<FaceId>,
    /// Row per face, in `faces`' order; an entry per point, in the order they were given.
    rows: Vec<Vec<Option<f64>>>,
    /// The points, by their coordinates' bits.
    at: BTreeMap<[u64; 3], usize>,
}

fn bits(p: Point3) -> [u64; 3] {
    [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]
}

impl Near {
    /// Measured once, for every point of every candidate together.
    fn of(k: &mut Kernel, brep: &mut Brep, edges: &[Waiting], corners: &[ShortOf]) -> Result<Self> {
        let faces = known(get_faces(brep))?.unwrap_or_default();
        let mut at = BTreeMap::new();
        let mut points = Vec::new();
        let named = edges
            .iter()
            .flat_map(|w| w.places.iter().flat_map(|p| [p.at, p.to]))
            .chain(corners.iter().flat_map(|c| [c.place.to, c.middle]));
        for p in named {
            at.entry(bits(p)).or_insert_with(|| {
                points.push(p);
                points.len() - 1
            });
        }
        let widest = edges
            .iter()
            .map(|w| w.tolerance)
            .chain(corners.iter().map(|c| c.tolerance))
            .fold(0.0, f64::max);
        let id = BrepId::from_index(0);
        let rows = known(faces_closest_distances_within(
            k, brep, id, &faces, &points, widest,
        ))?
        .unwrap_or_default();
        Ok(Self { faces, rows, at })
    }

    /// The faces within `tolerance` of `p`; `None` where that was not measured.
    fn on(&self, p: Point3, tolerance: f64) -> Option<Vec<FaceId>> {
        let j = *self.at.get(&bits(p))?;
        if self.rows.len() != self.faces.len() {
            return None;
        }
        let near = self.faces.iter().zip(&self.rows).filter(|(_, row)| {
            row.get(j)
                .copied()
                .flatten()
                .is_some_and(|d| d <= tolerance)
        });
        Some(near.map(|(f, _)| *f).collect())
    }

    /// Whether `p`, a point of `own`, lies on no other face.
    fn free(&self, p: Point3, own: FaceId, tolerance: f64) -> bool {
        self.on(p, tolerance)
            .is_some_and(|on| on.iter().all(|f| *f == own))
    }
}

/// The slot at a waiting edge: its widest place that is free on both sides.
fn edge_slot(rims: &[Rim], w: &Waiting, near: &Near) -> Option<OpenSlot> {
    let (e, g) = (rims.get(w.short)?, rims.get(w.waits)?);
    let widest = w
        .places
        .iter()
        .filter(|p| near.free(p.to, g.face, w.tolerance) && near.free(p.at, e.face, w.tolerance))
        .max_by(|a, b| a.gap.total_cmp(&b.gap))?;
    Some(OpenSlot {
        short: ShortSide {
            edge: e.edge,
            face: e.face,
            at: widest.at,
        },
        other: g.face,
        other_short: None,
        gap: widest.gap.max(w.at_ends),
    })
}

/// The slots at a waiting corner, for the pairs of faces `found` has none for.
fn corner_slots(
    k: &Kernel,
    brep: &Brep,
    rims: &[Rim],
    corners: &[ShortOf],
    near: &Near,
    member: &BTreeMap<FaceId, usize>,
    found: &mut Vec<OpenSlot>,
) -> Result<()> {
    for c in corners {
        let Some(e) = rims.get(c.rim) else { continue };
        let Some(on) = near.on(c.place.to, c.tolerance) else {
            continue;
        };
        if on.contains(&e.face) || !near.free(c.middle, e.face, c.tolerance) {
            continue;
        }
        // What the corner belongs to, and what stops short of it as this rim does.
        let mut others: Vec<(FaceId, Option<&ShortOf>)> = on.iter().map(|f| (*f, None)).collect();
        for d in corners.iter().filter(|d| d.vertex == c.vertex) {
            let Some(r) = rims.get(d.rim) else { continue };
            if !on.contains(&r.face) && near.free(d.middle, r.face, d.tolerance) {
                others.push((r.face, Some(d)));
            }
        }
        for (other, too) in others {
            if member.get(&other).is_none_or(|m| *m == e.member) {
                continue;
            }
            let pair = |s: &OpenSlot| {
                (s.short.face, s.other) == (e.face, other)
                    || (s.short.face, s.other) == (other, e.face)
            };
            if found.iter().any(pair) {
                continue;
            }
            let over = heights(k, brep, other, &[c.place.to, c.place.at])?;
            let [Some(corner), Some(rim)] = over.as_slice() else {
                continue;
            };
            if corner.height > c.tolerance || !leaves(rim, c.place.gap, c.tolerance) {
                continue;
            }
            // The line the two surfaces meet on.
            let line = c.normal.cross(corner.normal);
            if line.length() <= LEAVES_SURFACE
                || !along(line, c.tangent)
                || too.is_some_and(|d| !along(line, d.tangent))
            {
                continue;
            }
            let side = |s: &ShortOf| {
                rims.get(s.rim).map(|r| ShortSide {
                    edge: r.edge,
                    face: r.face,
                    at: s.middle,
                })
            };
            let Some(short) = side(c) else { continue };
            found.push(OpenSlot {
                short,
                other,
                other_short: too.and_then(side),
                gap: too.map_or(c.place.gap, |d| c.place.gap.max(d.place.gap)),
            });
        }
    }
    Ok(())
}

/// A gap while [`one_per_gap`] gathers the slots found at it.
struct Gap {
    members: [Option<usize>; 2],
    /// Its short edges, and their vertices.
    edges: Vec<EdgeId>,
    vertices: Vec<VertexId>,
    /// The widest slot found at it.
    widest: OpenSlot,
}

/// `found` with one slot per gap, the widest: slots with a short edge in common are one (a side
/// short of the line where two others meet is short of both), and so are those between the same
/// two members whose short edges meet at a vertex (a gap that runs on across several faces).
fn one_per_gap(
    brep: &Brep,
    member: &BTreeMap<FaceId, usize>,
    mut found: Vec<OpenSlot>,
) -> Result<Vec<OpenSlot>> {
    // A gap both sides are short at is told with both, so it goes before one as wide with one.
    found.sort_by(|a, b| {
        b.gap
            .total_cmp(&a.gap)
            .then(b.other_short.is_some().cmp(&a.other_short.is_some()))
            .then(a.short.edge.cmp(&b.short.edge))
            .then(a.other.cmp(&b.other))
    });
    let mut gaps: Vec<Gap> = Vec::new();
    for s in found {
        let mut members = [
            member.get(&s.short.face).copied(),
            member.get(&s.other).copied(),
        ];
        members.sort_unstable();
        let mut edges = Vec::new();
        let mut vertices = Vec::new();
        for side in std::iter::once(&s.short).chain(s.other_short.as_ref()) {
            let (start, end) = edge::start_end_vertices(brep, side.edge)?;
            edges.push(side.edge);
            vertices.extend(start.into_iter().chain(end));
        }
        let same = gaps.iter_mut().find(|g| {
            g.edges.iter().any(|e| edges.contains(e))
                || (g.members == members && g.vertices.iter().any(|v| vertices.contains(v)))
        });
        match same {
            Some(g) => {
                g.edges.extend(edges);
                g.vertices.extend(vertices);
            }
            None => gaps.push(Gap {
                members,
                edges,
                vertices,
                widest: s,
            }),
        }
    }
    let mut out: Vec<OpenSlot> = gaps.into_iter().map(|g| g.widest).collect();
    out.sort_by(|a, b| a.short.edge.cmp(&b.short.edge).then(a.other.cmp(&b.other)));
    Ok(out)
}
