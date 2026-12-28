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
//! window: where `F` is reached at both ends of the waiting edge, or of the run of edges that go
//! on from it in line, `F` meets `G` on either side of the opening, which is a hole or a notch
//! cut in `F` ([`Runs::waiting`]). A side that bows away from `G` between two ends that reach it
//! looks the same, and is passed over with them.
//!
//! **No length is assumed.** A point is on a surface or a face within the tolerance of the pair:
//! the distance the sheets were sewn at, or the two entities' own tolerances together where that
//! is more. A slot is wider than that tolerance. An edge runs along another, or across it, by the
//! half right angle between the two; and a slot is narrow for its length by half of that again
//! ([`NARROW`]): two edges that part from a common end more steeply are a side that turns away (a
//! round or bevelled sheet beside a wider one), not a slot. The gap must leave `G`'s surface
//! ([`LEAVES_SURFACE`]), or the two faces only go on in each other.
//!
//! The points are samples ([`STATIONS`]) and the feet are solves: this finds slots to tell a
//! person of, and proves nothing.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{FRAC_1_SQRT_2, SQRT_2};

use crate::curve::curve::CurveKind;
use crate::error::query::QueryFailure;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve::p2::BoundingBoxRequest;
use crate::query::api_queries::{face_distances_or_beyond, get_edges, get_faces, FaceDistance};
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

/// The widest a slot may be, as a part of the shorter of its two sides: the tangent of 22.5
/// degrees, half the angle that tells along from across.
const NARROW: f64 = SQRT_2 - 1.0;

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

/// An end of a free edge.
struct Tip {
    vertex: Option<VertexId>,
    at: Point3,
    tangent: Vec3,
}

/// A free edge, sampled.
struct Rim {
    edge: EdgeId,
    face: FaceId,
    member: usize,
    tolerance: f64,
    tips: [Tip; 2],
    /// Its points at [`STATIONS`], each with the unit tangent.
    stations: Vec<(Point3, Vec3)>,
    length: f64,
    /// A box holding it.
    holds: Extent3d,
}

impl Rim {
    /// Its end, or its start.
    fn tip(&self, end: bool) -> &Tip {
        let [first, last] = &self.tips;
        if end {
            last
        } else {
            first
        }
    }

    /// Where the far side of a slot along it can lie: its box grown by the widest a slot may be.
    fn within(&self) -> Extent3d {
        let mut within = self.holds;
        within.expand_absolute(self.length * NARROW);
        within
    }
}

/// The free edges of the body.
struct Rims {
    list: Vec<Rim>,
    /// Every edge of each member's face, free or not.
    edges_of: BTreeMap<FaceId, Vec<EdgeId>>,
    /// The rims at each vertex, by position, each with whether that is its end.
    at: BTreeMap<VertexId, Vec<(usize, bool)>>,
    /// The members' faces at each vertex, each after its member.
    faces_at: BTreeMap<VertexId, BTreeSet<(usize, FaceId)>>,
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
    /// The widest gap found, at the waiting edge's ends too, which may lie on other faces.
    widest: f64,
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
    let rims = rims(k, brep, &member)?;
    let edges = waiting_edges(k, brep, &rims, reach)?;
    let corners = short_of_corners(k, brep, &rims, reach)?;
    if edges.is_empty() && corners.is_empty() {
        return Ok(Vec::new());
    }
    let near = Near::of(k, brep, &edges, &corners)?;
    let mut found = Vec::new();
    for w in &edges {
        found.extend(edge_slot(&rims.list, w, &near));
    }
    corner_slots(
        k,
        brep,
        &rims,
        (corners.as_slice(), reach),
        &near,
        &member,
        &mut found,
    )?;
    one_per_gap(brep, &member, found)
}

/// `answer`, or `None` where the kernel has none; a cancellation is passed on.
pub(super) fn known<T>(answer: Result<T>) -> Result<Option<T>> {
    match answer {
        Ok(answer) => Ok(Some(answer)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The free edges of the faces in `member`.
fn rims(k: &Kernel, brep: &Brep, member: &BTreeMap<FaceId, usize>) -> Result<Rims> {
    let mut list: Vec<Rim> = Vec::new();
    let mut edges_of: BTreeMap<FaceId, Vec<EdgeId>> = BTreeMap::new();
    let mut at: BTreeMap<VertexId, Vec<(usize, bool)>> = BTreeMap::new();
    let mut faces_at: BTreeMap<VertexId, BTreeSet<(usize, FaceId)>> = BTreeMap::new();
    // A body without edges has no side to stop short: no answer, not a failure.
    for id in known(get_edges(brep))?.unwrap_or_default() {
        let faces = edge::faces(brep, id, None)?;
        for f in &faces {
            let Some(&of) = member.get(f) else { continue };
            let (start, end) = edge::start_end_vertices(brep, id)?;
            edges_of.entry(*f).or_default().push(id);
            for v in start.into_iter().chain(end) {
                faces_at.entry(v).or_default().insert((of, *f));
            }
        }
        let [face] = faces.as_slice() else { continue };
        let Some(&of) = member.get(face) else {
            continue;
        };
        if !edge_is_lamina(brep, id)? {
            continue;
        }
        let Some(made) = known(rim(k, brep, id, *face, of))?.flatten() else {
            continue;
        };
        for end in [false, true] {
            if let Some(v) = made.tip(end).vertex {
                at.entry(v).or_default().push((list.len(), end));
            }
        }
        list.push(made);
    }
    Ok(Rims {
        list,
        edges_of,
        at,
        faces_at,
    })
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
    let (first, leaving) = point_and_tangent(k, brep, id, interval.min())?;
    let (end, arriving) = point_and_tangent(k, brep, id, interval.max())?;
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
        tips: [
            Tip {
                vertex: from,
                at: first,
                tangent: leaving,
            },
            Tip {
                vertex: to,
                at: end,
                tangent: arriving,
            },
        ],
        stations,
        length,
        holds,
    }))
}

/// The point of edge `id` at `t` and its unit tangent there.
pub(super) fn point_and_tangent(
    k: &Kernel,
    brep: &Brep,
    id: EdgeId,
    t: f64,
) -> Result<(Point3, Vec3)> {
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
pub(super) fn heights(
    k: &Kernel,
    brep: &Brep,
    f: FaceId,
    points: &[Point3],
) -> Result<Vec<Option<SurfaceHeight>>> {
    Ok(known(face_surface_heights(k, brep, f, points))?.unwrap_or_default())
}

/// Whether the point a height was taken of lies off the surface by more than a gap that runs in
/// the surface would. Its distance would not do: past a side of a B-spline, where the surface goes
/// on, that is the distance to the side.
fn leaves(height: &SurfaceHeight, gap: f64, tolerance: f64) -> bool {
    height.height > tolerance.max(LEAVES_SURFACE * gap)
}

/// The runs of waiting rims, with what was already asked of them.
struct Runs<'a> {
    k: &'a Kernel,
    brep: &'a Brep,
    rims: &'a Rims,
    reach: f64,
    /// Whether a rim, by position, lies on a face's surface: asked once.
    on: BTreeMap<(usize, FaceId), bool>,
    /// Whether the first face goes on in the second's surface: asked once.
    goes_on: BTreeMap<(FaceId, FaceId), bool>,
}

impl<'a> Runs<'a> {
    fn new(k: &'a Kernel, brep: &'a Brep, rims: &'a Rims, reach: f64) -> Self {
        Self {
            k,
            brep,
            rims,
            reach,
            on: BTreeMap::new(),
            goes_on: BTreeMap::new(),
        }
    }

    /// Whether the whole of rim `i` lies on face `f`'s surface continued.
    fn lies_on(&mut self, i: usize, f: FaceId) -> Result<bool> {
        if let Some(&known) = self.on.get(&(i, f)) {
            return Ok(known);
        }
        let Some(r) = self.rims.list.get(i) else {
            return Ok(false);
        };
        let points: Vec<Point3> = r.stations.iter().map(|s| s.0).collect();
        let over = heights(self.k, self.brep, f, &points)?;
        let tolerance = self.reach.max(2.0 * r.tolerance);
        let on = !over.is_empty()
            && over
                .iter()
                .all(|h| h.is_some_and(|h| h.height <= tolerance));
        self.on.insert((i, f), on);
        Ok(on)
    }

    /// Whether face `h` goes on in face `f`'s surface: the ends and the middle of each of its
    /// edges lie on it.
    fn goes_on(&mut self, h: FaceId, f: FaceId) -> Result<bool> {
        if let Some(&known) = self.goes_on.get(&(h, f)) {
            return Ok(known);
        }
        let mut points = Vec::new();
        let mut tolerance = self.reach;
        let mut whole = true;
        for &e in self.rims.edges_of.get(&h).into_iter().flatten() {
            tolerance = tolerance.max(2.0 * edge::tolerance(self.brep, e)?);
            let interval = edge::interval(self.brep, e)?;
            for t in [interval.min(), interval.evaluate(0.5), interval.max()] {
                match known(point_and_tangent(self.k, self.brep, e, t))? {
                    Some((at, _)) => points.push(at),
                    None => whole = false,
                }
            }
        }
        let on = whole && !points.is_empty() && {
            let over = heights(self.k, self.brep, f, &points)?;
            !over.is_empty()
                && over
                    .iter()
                    .all(|h| h.is_some_and(|h| h.height <= tolerance))
        };
        self.goes_on.insert((h, f), on);
        Ok(on)
    }

    /// Whether the short rim's face `f`, or a face of its member `m` that goes on in the same
    /// surface, has the vertex `v`.
    fn reaches(&mut self, v: VertexId, f: FaceId, m: usize) -> Result<bool> {
        let rims = self.rims;
        let Some(at) = rims.faces_at.get(&v) else {
            return Ok(false);
        };
        if at.contains(&(m, f)) {
            return Ok(true);
        }
        for &(_, h) in at.iter().filter(|(of, _)| *of == m) {
            if self.goes_on(h, f)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The waiting rim `g` with the free edges that go on from it in line, both ways, on the
    /// surface of the face `f` of the rim `short`, as far as `f` itself: their length together,
    /// and whether `f` is reached at both ends, at two different vertices. Then the run closes
    /// off an opening cut in `f`. The run may go on in another sheet than `g`'s, and the opening
    /// in another face of `f`'s sheet that goes on in its surface. A run that turns off the line,
    /// as at the corner of a floor and a wall, ends there: a side short of such a corner is what
    /// [`open_slots`] looks for.
    fn waiting(&mut self, g: usize, short: usize) -> Result<(f64, bool)> {
        let rims = self.rims;
        let (Some(first), Some(e)) = (rims.list.get(g), rims.list.get(short)) else {
            return Ok((0.0, false));
        };
        let (f, own) = (e.face, e.member);
        let mut length = first.length;
        if !self.lies_on(g, f)? {
            return Ok((length, false));
        }
        let mut seen = BTreeSet::from([g]);
        let mut reached = Vec::new();
        for end in [false, true] {
            let (mut rim, mut side) = (first, end);
            while let Some(v) = rim.tip(side).vertex {
                if self.reaches(v, f, own)? {
                    reached.push(v);
                    break;
                }
                let mut next = None;
                for &(i, at_end) in rims.at.get(&v).into_iter().flatten() {
                    let Some(r) = rims.list.get(i) else { continue };
                    if next.is_none()
                        && !seen.contains(&i)
                        && r.member != own
                        && along(rim.tip(side).tangent, r.tip(at_end).tangent)
                        && self.lies_on(i, f)?
                    {
                        next = Some((i, r, !at_end));
                    }
                }
                let Some((i, on, far)) = next else { break };
                seen.insert(i);
                length += on.length;
                (rim, side) = (on, far);
            }
        }
        Ok((length, matches!(reached.as_slice(), [a, b] if a != b)))
    }
}

/// The pairs of rims, the short one first, of different members, where the second comes near
/// enough the first and lies on its face's surface continued.
fn on_the_same_surface(
    k: &Kernel,
    brep: &Brep,
    rims: &[Rim],
    reach: f64,
) -> Result<Vec<(usize, usize)>> {
    let mut order: Vec<(usize, &Rim)> = rims.iter().enumerate().collect();
    order.sort_by(|a, b| a.1.holds.min.x.total_cmp(&b.1.holds.min.x));
    let mut near: BTreeMap<FaceId, Vec<(usize, usize)>> = BTreeMap::new();
    for (short, e) in rims.iter().enumerate() {
        k.check_cancelled(OP)?;
        let within = e.within();
        for &(waits, g) in &order {
            if g.holds.min.x > within.max.x {
                break;
            }
            if g.member != e.member && !g.holds.are_disjoint(&within, 0.0) {
                near.entry(e.face).or_default().push((short, waits));
            }
        }
    }
    let mut out = Vec::new();
    for (face, pairs) in near {
        k.check_cancelled(OP)?;
        // Each rim is asked about once for the face, at its first, middle and last station.
        let asked: BTreeSet<usize> = pairs.iter().map(|p| p.1).collect();
        let mut points = Vec::new();
        let mut whose = Vec::new();
        for &i in &asked {
            let Some(r) = rims.get(i) else { continue };
            for s in [0, 4, 8] {
                if let Some(&(p, _)) = r.stations.get(s) {
                    points.push(p);
                    whose.push((i, reach.max(2.0 * r.tolerance)));
                }
            }
        }
        let over = heights(k, brep, face, &points)?;
        let on: BTreeSet<usize> = whose
            .iter()
            .zip(&over)
            .filter(|((_, tolerance), h)| h.is_some_and(|h| h.height <= *tolerance))
            .map(|((i, _), _)| *i)
            .collect();
        out.extend(pairs.into_iter().filter(|p| on.contains(&p.1)));
    }
    out.sort_unstable();
    Ok(out)
}

/// The free edges that wait beyond a rim of another member, on its surface and along it, with a
/// narrow gap between.
fn waiting_edges(k: &Kernel, brep: &Brep, rims: &Rims, reach: f64) -> Result<Vec<Waiting>> {
    let mut out = Vec::new();
    let mut runs = Runs::new(k, brep, rims, reach);
    for (short, waits) in on_the_same_surface(k, brep, &rims.list, reach)? {
        k.check_cancelled(OP)?;
        let (Some(e), Some(g)) = (rims.list.get(short), rims.list.get(waits)) else {
            continue;
        };
        let own = rims.edges_of.get(&e.face);
        let tolerance = reach.max(e.tolerance + g.tolerance);
        let mut places = Vec::new();
        for &(to, direction) in &g.stations {
            let Some(f) = foot(k, brep, e.edge, to)? else {
                continue;
            };
            if f.distance > tolerance && along(f.tangent, direction) && !along(to - f.at, f.tangent)
            {
                let gap = f.distance;
                places.push(Place { at: f.at, to, gap });
            }
        }
        if places.is_empty() {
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
                && is_nearest(k, brep, own, p.to, p.gap, tolerance)?
            {
                kept.push(p);
            }
        }
        if kept.is_empty() {
            continue;
        }
        let mut widest = kept.iter().fold(0.0, |w: f64, p| w.max(p.gap));
        for tip in &g.tips {
            let Some(f) = foot(k, brep, e.edge, tip.at)? else {
                continue;
            };
            if is_nearest(k, brep, own, tip.at, f.distance, tolerance)? {
                // Past the end of `e` only the part across it is the gap's.
                let off = tip.at - f.at;
                widest = widest.max((off - f.tangent * off.dot(f.tangent)).length());
            }
        }
        // One place too wide and the two edges part: no slot, however near they come elsewhere.
        let (length, window) = runs.waiting(waits, short)?;
        if window || widest > e.length.min(length) * NARROW {
            continue;
        }
        out.push(Waiting {
            short,
            waits,
            places: kept,
            widest,
            tolerance,
        });
    }
    Ok(out)
}

/// The free vertices a rim stops narrowly short of, each on the rim's surface continued.
fn short_of_corners(k: &Kernel, brep: &Brep, rims: &Rims, reach: f64) -> Result<Vec<ShortOf>> {
    let mut corners = Vec::new();
    for &v in rims.at.keys() {
        corners.push((v, vertex::point(brep, v)?, vertex::tolerance(brep, v)?));
    }
    corners.sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
    let mut out = Vec::new();
    for (i, e) in rims.list.iter().enumerate() {
        k.check_cancelled(OP)?;
        let within = e.within();
        let near: Vec<(VertexId, Point3, f64)> = corners
            .iter()
            .take_while(|c| c.1.x <= within.max.x)
            .filter(|c| within.contains_point(c.1, 0.0))
            .copied()
            .collect();
        let Some(&(middle, _)) = e.stations.get(4) else {
            continue;
        };
        let points: Vec<Point3> = near.iter().map(|c| c.1).collect();
        if points.is_empty() {
            continue;
        }
        let over = heights(k, brep, e.face, &points)?;
        for ((v, to, own), over) in near.into_iter().zip(over) {
            let tolerance = reach.max(e.tolerance + own);
            let Some(over) = over.filter(|o| o.height <= tolerance) else {
                continue;
            };
            let Some(f) = foot(k, brep, e.edge, to)? else {
                continue;
            };
            let gap = f.distance;
            if gap > tolerance
                && gap <= e.length * NARROW
                && !along(to - f.at, f.tangent)
                && is_nearest(k, brep, rims.edges_of.get(&e.face), to, gap, tolerance)?
            {
                out.push(ShortOf {
                    rim: i,
                    vertex: v,
                    place: Place { at: f.at, to, gap },
                    tangent: f.tangent,
                    normal: over.normal,
                    middle,
                    tolerance,
                });
            }
        }
    }
    Ok(out)
}

/// The faces of the body near the points the candidates name.
struct Near {
    faces: Vec<FaceId>,
    /// Row per face, in `faces`' order; an entry per point, in the order they were given.
    rows: Vec<Vec<FaceDistance>>,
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
        let rows = known(face_distances_or_beyond(
            k, brep, id, &faces, &points, widest,
        ))?
        .unwrap_or_default();
        Ok(Self { faces, rows, at })
    }

    /// The faces within `tolerance` of `p`; `None` where that was not measured, of any face that
    /// may be there: a face not measured can cover the gap, so nothing is told of it.
    fn on(&self, p: Point3, tolerance: f64) -> Option<Vec<FaceId>> {
        let j = *self.at.get(&bits(p))?;
        if self.faces.is_empty() || self.rows.len() != self.faces.len() {
            return None;
        }
        let mut on = Vec::new();
        for (f, row) in self.faces.iter().zip(&self.rows) {
            match row.get(j)? {
                FaceDistance::Measured(d) if *d <= tolerance => on.push(*f),
                FaceDistance::Measured(_) | FaceDistance::Beyond => {}
                FaceDistance::NotMeasured => return None,
            }
        }
        Some(on)
    }

    /// Whether `p`, a point of `own`, is known to lie on no other face.
    fn free(&self, p: Point3, own: FaceId, tolerance: f64) -> bool {
        self.on(p, tolerance)
            .is_some_and(|on| on.iter().all(|f| *f == own))
    }
}

/// The least difference in width that tells two places of a slot apart, as a part of the width: a
/// gap as wide all along measures the same at each to rounding only.
const AS_WIDE: f64 = 1e-6;

/// The widest of `places`, which follow one another along an edge; of several as wide
/// ([`AS_WIDE`]) the middle one, and of an even number's two middle ones the one with the lesser x,
/// or y, or z where those are one. So it is the same whichever way the edge runs and however the
/// widths round.
fn widest_place(places: &[&Place]) -> Option<Place> {
    let widest = places.iter().fold(0.0, |w: f64, p| w.max(p.gap));
    let as_wide: Vec<&Place> = places
        .iter()
        .filter(|p| p.gap >= widest * (1.0 - AS_WIDE))
        .copied()
        .collect();
    let a = as_wide.get(as_wide.len().checked_sub(1)? / 2)?;
    let b = as_wide.get(as_wide.len() / 2)?;
    let apart = b.at - a.at;
    let least = apart.length() * AS_WIDE;
    let first = [apart.x, apart.y, apart.z]
        .into_iter()
        .find(|d| d.abs() > least);
    Some(if first.is_some_and(|d| d < 0.0) {
        **b
    } else {
        **a
    })
}

/// The slot at a waiting edge: its widest place that is free on both sides ([`widest_place`]).
fn edge_slot(rims: &[Rim], w: &Waiting, near: &Near) -> Option<OpenSlot> {
    let (e, g) = (rims.get(w.short)?, rims.get(w.waits)?);
    let free: Vec<&Place> = w
        .places
        .iter()
        .filter(|p| near.free(p.to, g.face, w.tolerance) && near.free(p.at, e.face, w.tolerance))
        .collect();
    let widest = widest_place(&free)?;
    Some(OpenSlot {
        short: ShortSide {
            edge: e.edge,
            face: e.face,
            at: widest.at,
        },
        other: g.face,
        other_short: None,
        gap: widest.gap.max(w.widest),
    })
}

/// The slots at a waiting corner, for the pairs of faces `found` has none for.
fn corner_slots(
    k: &Kernel,
    brep: &Brep,
    rims: &Rims,
    (corners, reach): (&[ShortOf], f64),
    near: &Near,
    member: &BTreeMap<FaceId, usize>,
    found: &mut Vec<OpenSlot>,
) -> Result<()> {
    let mut runs = Runs::new(k, brep, rims, reach);
    for c in corners {
        let Some(e) = rims.list.get(c.rim) else {
            continue;
        };
        let Some(on) = near.on(c.place.to, c.tolerance) else {
            continue;
        };
        if on.contains(&e.face) || !near.free(c.middle, e.face, c.tolerance) {
            continue;
        }
        // A vertex on the way across a hole or a notch of this face is no corner.
        let mut opening = false;
        for &(i, _) in rims.at.get(&c.vertex).into_iter().flatten() {
            opening = opening
                || (rims.list.get(i).is_some_and(|g| g.member != e.member)
                    && runs.waiting(i, c.rim)?.1);
        }
        if opening {
            continue;
        }
        // What the corner belongs to, and what stops short of it as this rim does.
        let mut others: Vec<(FaceId, Option<&ShortOf>)> = on.iter().map(|f| (*f, None)).collect();
        for d in corners.iter().filter(|d| d.vertex == c.vertex) {
            let Some(r) = rims.list.get(d.rim) else {
                continue;
            };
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
                rims.list.get(s.rim).map(|r| ShortSide {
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

/// A slot with what tells whether another is at the same gap ([`one_per_gap`]).
struct Found {
    slot: OpenSlot,
    members: [Option<usize>; 2],
    /// Its short edges, and their vertices.
    edges: Vec<EdgeId>,
    vertices: Vec<VertexId>,
}

impl Found {
    /// Whether the two are at one gap: they have a short edge in common (a side short of the line
    /// where two others meet is short of both), or are between the same two members and their
    /// short edges meet at a vertex (a gap that runs on across several faces).
    fn meets(&self, other: &Found) -> bool {
        self.edges.iter().any(|e| other.edges.contains(e))
            || (self.members == other.members
                && self.vertices.iter().any(|v| other.vertices.contains(v)))
    }
}

/// `found` with one slot per gap, the widest: slots that meet ([`Found::meets`]), directly or
/// through others, are at one.
fn one_per_gap(
    brep: &Brep,
    member: &BTreeMap<FaceId, usize>,
    found: Vec<OpenSlot>,
) -> Result<Vec<OpenSlot>> {
    let mut all = Vec::new();
    for slot in found {
        let mut members = [
            member.get(&slot.short.face).copied(),
            member.get(&slot.other).copied(),
        ];
        members.sort_unstable();
        let mut edges = Vec::new();
        let mut vertices = Vec::new();
        for side in std::iter::once(&slot.short).chain(slot.other_short.as_ref()) {
            let (start, end) = edge::start_end_vertices(brep, side.edge)?;
            edges.push(side.edge);
            vertices.extend(start.into_iter().chain(end));
        }
        all.push(Found {
            slot,
            members,
            edges,
            vertices,
        });
    }
    Ok(widest_of_each(all))
}

/// The widest slot of each group of `found` that meet, directly or through others; of several as
/// wide ([`AS_WIDE`]) the one of the first edge.
fn widest_of_each(mut found: Vec<Found>) -> Vec<OpenSlot> {
    found.sort_by(|a, b| b.slot.gap.total_cmp(&a.slot.gap));
    // The first of those as wide (`AS_WIDE`) stands for them, so that rounding does not order them.
    let mut first = f64::INFINITY;
    let mut found: Vec<(f64, Found)> = found
        .into_iter()
        .map(|f| {
            if f.slot.gap < first * (1.0 - AS_WIDE) {
                first = f.slot.gap;
            }
            (first, f)
        })
        .collect();
    // A gap both sides are short at is told with both, so it goes before one as wide with one.
    found.sort_by(|(wa, a), (wb, b)| {
        let (a, b) = (&a.slot, &b.slot);
        wb.total_cmp(wa)
            .then(b.other_short.is_some().cmp(&a.other_short.is_some()))
            .then(a.short.edge.cmp(&b.short.edge))
            .then(a.other.cmp(&b.other))
    });
    // Each group begins with its widest, as the slots come widest first. A slot that meets several
    // makes them one, whose widest is that of the first of them: they stay in that order.
    let mut gaps: Vec<Vec<Found>> = Vec::new();
    for (_, s) in found {
        let mut one = Vec::new();
        let mut place = None;
        let mut apart = Vec::new();
        for g in gaps {
            if g.iter().any(|f| f.meets(&s)) {
                place.get_or_insert(apart.len());
                one.extend(g);
            } else {
                apart.push(g);
            }
        }
        one.push(s);
        apart.insert(place.unwrap_or(apart.len()), one);
        gaps = apart;
    }
    let mut out: Vec<OpenSlot> = gaps
        .iter()
        .filter_map(|g| g.first().map(|f| f.slot))
        .collect();
    out.sort_by(|a, b| a.short.edge.cmp(&b.short.edge).then(a.other.cmp(&b.other)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::api_primitives::{create_box, create_plane};
    use crate::query::api_queries::{face_bounding_box, forced};
    use crate::topology::brep::p7::copy_faces_carrying;

    /// Nine places 2 apart up an edge, z 1 to 17. As wide all along but for rounding, the middle
    /// one, z 9, is named whichever of them rounds widest and whichever way they are listed. Wider
    /// towards the top it is the top one; of the lower four as wide, and the others less, the lower of
    /// the two in the middle, z 3; and where x differs by rounding only, z still decides.
    #[test]
    fn a_gap_as_wide_all_along_is_named_at_its_middle() {
        let named = |gap: &dyn Fn(usize) -> f64| {
            let mut places: Vec<Place> = (0..9)
                .map(|i| {
                    let at =
                        Point3::new(-50.0 + 1e-14 * (i % 3) as f64, -3.0, 1.0 + 2.0 * i as f64);
                    let (to, gap) = (at + Vec3::new(0.0, 3.0, 0.0), gap(i));
                    Place { at, to, gap }
                })
                .collect();
            let up = widest_place(&places.iter().collect::<Vec<_>>()).unwrap();
            places.reverse();
            let down = widest_place(&places.iter().collect::<Vec<_>>()).unwrap();
            assert_eq!(up.at, down.at);
            up.at.z
        };
        for widest in 0..9 {
            let gap = |i: usize| if i == widest { 3.0 + 1e-15 } else { 3.0 };
            assert_eq!(named(&gap), 9.0, "{widest}");
        }
        assert_eq!(named(&|i| 3.0 + 0.01 * i as f64), 17.0);
        assert_eq!(named(&|i| if i < 4 { 3.0 } else { 2.0 }), 3.0);
        assert!(widest_place(&[]).is_none());
    }

    /// A floor 10 x 10 in the plane z = 0 from x = 3, and a wall 10 x 10 in the plane x = 0 on
    /// z = 0: the floor stops 3 short of the wall. A strip `lift` over the floor runs over the
    /// whole gap and past it. At a reach of 1e-3 a strip at 1e-4 covers the gap and one at 50
    /// doesn't. Where the strip over the gap could not be measured, nothing is told of the gap;
    /// where the one out of reach would fail, it is not asked and the gap is told.
    #[test]
    fn a_gap_under_a_face_that_was_not_measured_is_not_told() {
        for (lift, told) in [(50.0, 1), (1e-4, 0)] {
            for fails in [false, true] {
                let mut k = Kernel::default();
                let k = &mut k;
                let mut b = create_plane(k, Point3::new(3.0, 0.0, 0.0), 10.0, 10.0).unwrap();
                let floor = get_faces(&b).unwrap()[0];
                let mut block = create_box(k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
                let mut sides = get_faces(&block).unwrap();
                sides.retain(|f| face_bounding_box(k, &block, *f, true).unwrap().max.x < 1.0);
                assert_eq!(sides.len(), 1);
                copy_faces_carrying(k, &mut block, &sides, &mut b).unwrap();
                let two = get_faces(&b).unwrap();
                let wall = *two.iter().find(|f| **f != floor).unwrap();
                let mut strip = create_plane(k, Point3::new(-1.0, -1.0, lift), 5.0, 12.0).unwrap();
                let over = get_faces(&strip).unwrap();
                copy_faces_carrying(k, &mut strip, &over, &mut b).unwrap();
                let all = get_faces(&b).unwrap();
                assert_eq!((two.len(), all.len()), (2, 3));
                let at = all.iter().position(|f| !two.contains(f)).unwrap();
                let _clear = fails.then(|| forced::shape(at, SolidError::sm_err("forced")));
                let found = open_slots(k, &mut b, &[(floor, 0), (wall, 1)], 1e-3).unwrap();
                assert_eq!(found.len(), told, "{lift}, {fails}: {found:?}");
                for s in found {
                    assert_eq!((s.short.face, s.other), (floor, wall), "{lift}, {fails}");
                    assert!((s.gap - 3.0).abs() < 1e-6, "{lift}, {fails}: {}", s.gap);
                }
            }
        }
    }

    /// Two gaps joined by a narrower slot that meets both are one gap, told at its widest: the
    /// slots of 3 and 2 have no edge or vertex in common, and the one of 1 has a vertex of each.
    /// Between other members a common vertex joins nothing, and a common edge does.
    #[test]
    fn a_slot_that_meets_two_gaps_makes_them_one() {
        let slot = |edge: u32, members: [usize; 2], vertices: [u32; 2], gap: f64| Found {
            slot: OpenSlot {
                short: ShortSide {
                    edge: EdgeId::from_index(edge),
                    face: FaceId::from_index(edge),
                    at: Point3::new(0.0, 0.0, 0.0),
                },
                other: FaceId::from_index(9),
                other_short: None,
                gap,
            },
            members: members.map(Some),
            edges: vec![EdgeId::from_index(edge)],
            vertices: vertices.map(VertexId::from_index).to_vec(),
        };
        let widths = |found: Vec<Found>| -> Vec<f64> {
            widest_of_each(found).iter().map(|s| s.gap).collect()
        };
        let (a, b) = ([0, 1], [0, 2]);
        let ends = || vec![slot(1, a, [1, 2], 2.0), slot(3, a, [3, 4], 3.0)];
        assert_eq!(widths(ends()), [2.0, 3.0]);
        let mut joined = ends();
        joined.push(slot(2, a, [2, 3], 1.0));
        assert_eq!(widths(joined), [3.0]);
        // Joined one after another, from both ends: the widest, 5, is still the one told.
        let chain = [(1, 5.0), (2, 2.0), (3, 1.0), (4, 4.0)];
        let chain = chain.map(|(at, gap)| slot(at, a, [at, at + 1], gap));
        assert_eq!(widths(chain.into()), [5.0]);
        let mut others = ends();
        others.push(slot(2, b, [2, 3], 1.0));
        assert_eq!(widths(others), [2.0, 1.0, 3.0]);
        let mut edge = ends();
        edge.push(slot(1, b, [1, 2], 1.0));
        assert_eq!(widths(edge), [2.0, 3.0]);
        // Of two at one gap as wide but for rounding, the first edge's, whichever rounds wider.
        for (first, second) in [(3.0, 3.0 + 1e-15), (3.0 + 1e-15, 3.0)] {
            let even = vec![slot(2, a, [2, 3], second), slot(1, a, [1, 2], first)];
            let told = widest_of_each(even);
            assert_eq!(told.len(), 1);
            assert_eq!(
                told[0].short.edge,
                EdgeId::from_index(1),
                "{first:e}, {second:e}"
            );
        }
    }
}
