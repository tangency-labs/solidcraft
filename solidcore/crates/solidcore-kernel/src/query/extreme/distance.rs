//! Where a body is farthest from a point or a line: the greatest distance of its points from
//! the point (a spherical extremum) or from the line (a cylindrical one), and every part of
//! the body that reaches it. [`farthest`] answers as [`super::support`] does, the distance
//! its level, so [`super::refine`] narrows a tie as it narrows a top.
//!
//! The distance from a point or from a line is convex, so over a straight segment it is
//! greatest at an end and over a box at a corner. Where a part is farthest:
//! - a vertex at itself;
//! - a straight edge at its ends (its vertices), or all along it where it runs along the line;
//! - a circular edge all round it where the point is on its axis or the line is its axis;
//!   else, from a point, at the points where its tangent is square to the direction from the
//!   point to the circle's farthest point (that point is one, where it is in the edge);
//! - a plane, a cylinder or a cone face on its boundary, as each of its points lies on a
//!   straight segment in the face whose ends are on the boundary; besides, a cone's apex in
//!   the face, and a cylinder whose axis is the line all over;
//! - a sphere face at the sphere's farthest point, or all over where its centre is the point,
//!   or round its great circle square to the line where its centre is on the line;
//! - a torus face (its ring at least as wide as its tube) from a point at the farthest
//!   points of the two tube circles in the plane through the point and the axis, or round a
//!   ring where the point is on the axis; from its own axis round its outer equator;
//! - any other face or edge as the search below finds it.
//!
//! The search. A distance is the greatest reach along a direction: `|p - c|` is the greatest
//! `(p - c) . d` over unit `d` (square to the line, for a line). So a part's greatest
//! distance is the greatest over the directions of its reach `h(d)`, the greatest
//! `(p - c) . d` over the part: its top along `d` (a face's
//! [`crate::query::face::p3::face_top_along`], the search its tight box makes; an edge's
//! from [`Curve::top_candidates`]). The reach is convex and grows with the length of `d`, so
//! over a cell of directions (an arc, or a spherical triangle) whose corners are `d_i`, it is
//! at most `max h(d_i) / m`, `m` the least length of a point of the flat segment or triangle
//! the corners span: a bound that closes on the corners' greatest with the square of the
//! cell's size. Cells are halved until none can beat the greatest reach found by more than
//! the tolerance. A part is searched only where the corners of its tight box, where the
//! convex distance over the box is greatest, are farther than the greatest distance found
//! less the tolerance.
//!
//! Where the search found its greatest reaches the part's farthest point is followed: the
//! part's top along the direction from the centre to the point found, until it stops
//! moving. A face whose top along that direction is on its boundary has its farthest point
//! there, where its edges hold it. A part whose greatest reach no point found explains, to
//! the tolerance, leaves the answer unsettled ([`QueryFailure::ExtremeUnsettled`]).
//!
//! Known limit: two farthest points of one searched part that its directions do not tell
//! apart (closer than the search's last cells) are followed to one of them.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap};

use super::{
    check_tolerance, finite3, inside_tops, ring_meets_face, square_pair, unit_direction, Found,
    Inside, Support, Touch, OP, PARALLEL,
};
use crate::curve::curve::p2::CurveKind;
use crate::curve::curve::Curve;
use crate::error::query::QueryFailure;
use crate::geom::extent3d::Extent3d;
use crate::math::{det, Point3, Vec3, EFF_ZERO_SQRT};
use crate::query::api_queries::face_parameters_at_point;
use crate::query::face::p3::face_top_along;
use crate::surface::surface::SurfaceKind;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{Brep, EdgeId, FaceId, VertexId};
use crate::{Kernel, Result, SolidError};

/// The most directions one part's search tries before it leaves the answer unsettled.
const MOST_TRIES: usize = 2000;

/// The most steps a farthest point is followed before the answer is left unsettled.
const MOST_STEPS: usize = 200;

/// How many directions round a line the search starts from.
const ROUND: u32 = 16;

/// How far, as a share of the tolerance, a followed point still moves when it has stopped.
const STILL: f64 = 0.1;

/// What a distance is measured from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Centre {
    /// A point: the distance is to it (a spherical extremum).
    Point(Point3),
    /// The line through `origin` along `direction`: the distance is to it (a cylindrical
    /// extremum).
    Axis {
        /// A point of the line.
        origin: Point3,
        /// Its direction, of any length but none.
        direction: Vec3,
    },
}

/// A [`Centre`] checked: its point, and its unit direction for a line.
#[derive(Clone, Copy, Debug)]
struct Measured {
    at: Point3,
    axis: Option<Vec3>,
}

impl Measured {
    fn new(centre: Centre) -> Result<Self> {
        match centre {
            Centre::Point(at) if finite3(at) => Ok(Self { at, axis: None }),
            Centre::Axis { origin, direction } if finite3(origin) => Ok(Self {
                at: origin,
                axis: Some(unit_direction(direction)?),
            }),
            Centre::Point(_) | Centre::Axis { .. } => {
                Err(SolidError::invalid_input(OP, "the centre is not finite"))
            }
        }
    }

    /// `p`'s offset from the centre: `p - c`, or its part square to the line.
    fn offset(&self, p: Point3) -> Vec3 {
        let v = p - self.at;
        match self.axis {
            None => v,
            Some(a) => v - a * v.dot(a),
        }
    }

    /// `p`'s distance from the centre.
    fn distance(&self, p: Point3) -> f64 {
        self.offset(p).length()
    }

    /// Whether the line through `at` along the unit `axis` is one the distance turns about:
    /// through the point, or the line itself, within `tol`.
    fn about(&self, at: Point3, axis: Vec3, tol: f64) -> bool {
        match self.axis {
            None => {
                let v = self.at - at;
                (v - axis * v.dot(axis)).length() <= tol
            }
            Some(a) => a.cross(axis).length() <= PARALLEL && self.distance(at) <= tol,
        }
    }

    /// The greatest distance over box `x`: at one of its corners, as the distance is convex.
    fn box_reach(&self, x: &Extent3d) -> f64 {
        let (lo, hi) = (x.min(), x.max());
        let mut most = f64::NEG_INFINITY;
        for cx in [lo.x, hi.x] {
            for cy in [lo.y, hi.y] {
                for cz in [lo.z, hi.z] {
                    most = most.max(self.distance(Point3::new(cx, cy, cz)));
                }
            }
        }
        most
    }
}

/// Where `b` is farthest from `centre`, and which of its parts reach that distance within
/// `tol` (module notes): [`Support::level`] is the distance, the touches are as
/// [`super::support`]'s. `b` is the caller's copy: a point classification may add its UV
/// trims.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a centre or a line's direction that is not finite, a
/// line's direction of no length, or a tolerance that is not finite and positive;
/// [`QueryFailure::ExtremeUnsettled`] where a part's search does not end, or finds a reach
/// no point found explains; those of the tight boxes, the curve and surface solves and the
/// face classification.
pub fn farthest(k: &mut Kernel, b: &mut Brep, centre: Centre, tol: f64) -> Result<Support> {
    check_tolerance(tol)?;
    let c = Measured::new(centre)?;
    let k = &*k;
    let vertices: Vec<VertexId> = b.vertex_list().to_vec();
    let edges: Vec<EdgeId> = b.edge_list().to_vec();
    let faces: Vec<FaceId> = b.face_list().to_vec();

    let mut found: Vec<(Touch, f64)> = Vec::new();
    for v in vertices {
        let point = b.vertex(v)?.point;
        found.push((Touch::Vertex { vertex: v, point }, c.distance(point)));
    }
    let mut searched: Vec<(Part, f64)> = Vec::new();
    for e in edges {
        match edge_farthest(k, b, e, &c, tol)? {
            Some(touches) => found.extend(touches),
            None => {
                if let Some(x) = crate::query::edge::calculate_tight_bounding_box(k, b, e)? {
                    searched.push((Part::Edge(e), c.box_reach(&x)));
                }
            }
        }
    }
    for f in faces {
        if let Some(touches) = face_farthest(k, b, f, &c, tol)? {
            found.extend(touches);
        } else {
            let x = crate::query::face::p3::calculate_tight_bounding_box(k, &*b, f)?;
            searched.push((Part::Face(f), c.box_reach(&x)));
        }
    }
    let mut best = greatest(found.iter().map(|(_, d)| *d));
    searched.sort_by(|p, q| q.1.total_cmp(&p.1));
    let mut reaches: Vec<f64> = Vec::new();
    for (part, bound) in searched {
        if bound < best - tol {
            continue;
        }
        let (peaks, reach) = search(k, b, part, &c, tol)?;
        reaches.push(reach);
        for (t, d) in peaks {
            best = best.max(d);
            found.push((t, d));
        }
    }
    // Every part's greatest reach is a distance some point of the part has: a point found
    // must be as far, or the part's farthest point was not followed home.
    if !best.is_finite() || reaches.iter().any(|&r| r > best + tol) {
        return Err(SolidError::query(OP, QueryFailure::ExtremeUnsettled));
    }
    let mut kept = Found {
        touches: Vec::new(),
        tol,
    };
    for (t, d) in found {
        if d < best - tol {
            continue;
        }
        if t.point().is_some() {
            kept.point(t);
        } else if !kept.touches.contains(&t) {
            kept.touches.push(t);
        }
    }
    Ok(Support {
        level: best,
        touches: kept.touches,
    })
}

/// The greatest finite value of `values`, or negative infinity.
fn greatest(values: impl Iterator<Item = f64>) -> f64 {
    values
        .filter(|v| v.is_finite())
        .fold(f64::NEG_INFINITY, f64::max)
}

/// Where edge `e` is farthest from `c` in closed form (module notes), each touch with its
/// distance; `None` for an edge to search. An edge without curve holds no point of its own.
fn edge_farthest(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    c: &Measured,
    tol: f64,
) -> Result<Option<Vec<(Touch, f64)>>> {
    let edge = b.edge(e)?;
    let Some(curve) = edge.curve.as_ref() else {
        return Ok(Some(Vec::new()));
    };
    match curve.kind() {
        CurveKind::Line(_) => {
            let start = curve.evaluate_point(k, edge.interval.min())?;
            let end = curve.evaluate_point(k, edge.interval.max())?;
            let along = end - start;
            let level = c.axis.is_some_and(|a| {
                let length = along.length();
                length > 0.0 && along.cross(a).length() <= PARALLEL * length
            });
            Ok(Some(if level {
                vec![(Touch::Edge { edge: e }, c.distance(start))]
            } else {
                Vec::new()
            }))
        }
        CurveKind::Ellipse(el) if el.is_circle() => {
            let m = el.position.origin();
            let n = el.position.z_axis();
            if c.about(m, n, tol) {
                let on = curve.evaluate_point(k, edge.interval.min())?;
                return Ok(Some(vec![(Touch::Edge { edge: e }, c.distance(on))]));
            }
            if c.axis.is_some() {
                return Ok(None);
            }
            // From a point off its axis: the circle's farthest point is across its centre
            // from the point's foot in its plane, where its tangent is square to the way
            // from the point.
            let v = c.at - m;
            let Ok(toward) = (v - n * v.dot(n)).unitize() else {
                return Ok(None);
            };
            let far = m - toward * el.x_radius().abs();
            let Ok(d) = (far - c.at).unitize() else {
                return Ok(None);
            };
            let touches = Curve::top_candidates(curve, k, &edge.interval, d)?
                .into_iter()
                .filter(|p| finite3(*p))
                .map(|point| (Touch::EdgePoint { edge: e, point }, c.distance(point)))
                .collect();
            Ok(Some(touches))
        }
        _ => Ok(None),
    }
}

/// Whether `p` lies in face `f` within `zone`.
fn in_face(k: &Kernel, b: &mut Brep, f: FaceId, p: Point3, zone: f64) -> Result<bool> {
    Ok(finite3(p) && face_parameters_at_point(k, b, f, p, zone)?.is_some())
}

/// Where face `f` is farthest from `c` inside it in closed form (module notes), each touch
/// with its distance; the rest of the face is held by its boundary. `None` for a face to
/// search. A face without surface holds no point of its own.
fn face_farthest(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    c: &Measured,
    tol: f64,
) -> Result<Option<Vec<(Touch, f64)>>> {
    let face = b.face(f)?;
    let zone = face.tolerance.max(EFF_ZERO_SQRT);
    let Some(surface) = face.surface.clone() else {
        return Ok(Some(Vec::new()));
    };
    let mut out: Vec<(Touch, f64)> = Vec::new();
    let point = |p: Point3| (Touch::FacePoint { face: f, point: p }, c.distance(p));
    match surface.kind() {
        SurfaceKind::Plane(_) => {}
        SurfaceKind::Cone(cone) => {
            let apex = cone.apex(k)?;
            if apex.is_cylinder {
                let (o, a) = (cone.rev.position.origin(), cone.rev.position.z_axis());
                if c.axis.is_some() && c.about(o, a, tol) {
                    out.push((Touch::Face { face: f }, cone.base_radius().abs()));
                }
            } else if in_face(k, b, f, apex.point, zone)? {
                out.push(point(apex.point));
            }
        }
        SurfaceKind::Sphere(s) => {
            let (o, r) = (s.base.position.origin(), s.radius.abs());
            match c.axis {
                None if o.distance(c.at) <= tol => out.push((Touch::Face { face: f }, r)),
                Some(a) if c.distance(o) <= tol => {
                    if ring_meets_face(k, b, f, o, a, r, zone)? {
                        let ring = Touch::Ring {
                            face: f,
                            centre: o,
                            axis: a,
                            radius: r,
                        };
                        out.push((ring, r));
                    }
                }
                _ => {
                    if let Ok(away) = c.offset(o).unitize() {
                        let p = o + away * r;
                        if in_face(k, b, f, p, zone)? {
                            out.push(point(p));
                        }
                    }
                }
            }
        }
        SurfaceKind::Torus(t) if t.major_radius >= t.minor_radius => {
            let (o, a) = (t.base.position.origin(), t.base.position.z_axis());
            let (ring, tube) = (t.major_radius, t.minor_radius);
            match c.axis {
                None => {
                    let v = c.at - o;
                    let h = v.dot(a);
                    let across = v - a * h;
                    if across.length() <= tol {
                        // The point on the axis, at height h: in each half plane through the
                        // axis the tube circle about (ring, 0) is farthest from (0, h) at
                        // (ring, 0) + tube (ring, -h) / reach.
                        let reach = det::hypot(ring, h);
                        if reach > 0.0 {
                            let centre = o - a * (tube * h / reach);
                            let radius = ring + tube * ring / reach;
                            if ring_meets_face(k, b, f, centre, a, radius, zone)? {
                                let touch = Touch::Ring {
                                    face: f,
                                    centre,
                                    axis: a,
                                    radius,
                                };
                                out.push((touch, reach + tube));
                            }
                        }
                    } else {
                        // Off the axis: only the tube circles in the plane through the point
                        // and the axis have normals through the point.
                        let u = across * (1.0 / across.length());
                        for m in [o + u * ring, o - u * ring] {
                            if let Ok(away) = (m - c.at).unitize() {
                                let p = m + away * tube;
                                if in_face(k, b, f, p, zone)? {
                                    out.push(point(p));
                                }
                            }
                        }
                    }
                }
                Some(line) => {
                    if !c.about(o, a, tol) {
                        return Ok(None);
                    }
                    let radius = ring + tube;
                    if ring_meets_face(k, b, f, o, a, radius, zone)? {
                        let touch = Touch::Ring {
                            face: f,
                            centre: o,
                            axis: line,
                            radius,
                        };
                        out.push((touch, radius));
                    }
                }
            }
        }
        _ => return Ok(None),
    }
    Ok(Some(out))
}

/// A part of the body searched over directions.
#[derive(Clone, Copy, Debug)]
enum Part {
    Edge(EdgeId),
    Face(FaceId),
}

/// Edge `e`'s top along the unit `d` and a point there, from its candidates
/// ([`Curve::top_candidates`]); `None` for an edge without curve.
fn edge_top(k: &Kernel, b: &Brep, e: EdgeId, d: Vec3) -> Result<Option<(f64, Point3)>> {
    let edge = b.edge(e)?;
    let Some(curve) = edge.curve.as_ref() else {
        return Ok(None);
    };
    let mut top: Option<(f64, Point3)> = None;
    for p in Curve::top_candidates(curve, k, &edge.interval, d)? {
        let h = p.dot(d);
        if finite3(p) && top.is_none_or(|(best, _)| h > best) {
            top = Some((h, p));
        }
    }
    Ok(top)
}

/// The top of face `f`'s boundary along the unit `d`: the greatest of its edges' tops, or
/// `None` for a face with no edge that has a curve.
fn boundary_top(k: &Kernel, b: &Brep, f: FaceId, d: Vec3) -> Result<Option<f64>> {
    let mut top: Option<f64> = None;
    for e in face_edges(b, f)? {
        if let Some((h, _)) = edge_top(k, b, e, d)? {
            top = Some(top.map_or(h, |t| t.max(h)));
        }
    }
    Ok(top)
}

/// `part`'s top along the unit `d`, its greatest `p . d`: an edge's from its candidates, a
/// face's from its boundary and [`face_top_along`]. A part with no edge that has a curve
/// cannot be searched: the answer is left unsettled.
fn part_top(k: &Kernel, b: &mut Brep, part: Part, d: Vec3) -> Result<f64> {
    let unsettled = || SolidError::query(OP, QueryFailure::ExtremeUnsettled);
    match part {
        Part::Edge(e) => Ok(edge_top(k, b, e, d)?.ok_or_else(unsettled)?.0),
        Part::Face(f) => {
            let boundary = boundary_top(k, b, f, d)?.ok_or_else(unsettled)?;
            face_top_along(k, &mut *b, f, d, boundary)
        }
    }
}

/// `part`'s highest point along the unit `d` of its own: an edge's top point, or a face's
/// point inside it ([`inside_tops`]) that is as high as its boundary, less `tol`. `None`
/// for a face whose top along `d` is on its boundary, or a part with nothing found.
fn part_top_point(
    k: &Kernel,
    b: &mut Brep,
    part: Part,
    d: Vec3,
    tol: f64,
) -> Result<Option<Touch>> {
    match part {
        Part::Edge(e) => {
            Ok(edge_top(k, b, e, d)?.map(|(_, point)| Touch::EdgePoint { edge: e, point }))
        }
        Part::Face(f) => {
            let Some(boundary) = boundary_top(k, b, f, d)? else {
                return Ok(None);
            };
            let face = b.face(f)?;
            let zone = face.tolerance.max(EFF_ZERO_SQRT);
            let uv_domain = face.uv_domain;
            let Some(surface) = face.surface.clone() else {
                return Ok(None);
            };
            let mut top: Option<(f64, Point3)> = None;
            for inside in inside_tops(k, &surface, &uv_domain, d)? {
                let Inside::Point(p) = inside else { continue };
                let h = p.dot(d);
                if h >= boundary - tol
                    && top.is_none_or(|(best, _)| h > best)
                    && in_face(k, b, f, p, zone)?
                {
                    top = Some((h, p));
                }
            }
            Ok(top.map(|(_, point)| Touch::FacePoint { face: f, point }))
        }
    }
}

/// A cell of directions: an arc (two corners) or a spherical triangle (three), by their
/// indices in [`Sky::dirs`], with the bound of the reach over it.
#[derive(Debug)]
struct Cell {
    bound: f64,
    corners: Vec<usize>,
}

impl PartialEq for Cell {
    fn eq(&self, o: &Self) -> bool {
        self.bound.total_cmp(&o.bound) == Ordering::Equal
    }
}
impl Eq for Cell {}
impl PartialOrd for Cell {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Cell {
    // the heap pops the greatest bound first
    fn cmp(&self, o: &Self) -> Ordering {
        self.bound.total_cmp(&o.bound)
    }
}

/// The directions one part's search has tried, with the part's reach along each.
struct Sky<'a> {
    part: Part,
    c: &'a Measured,
    dirs: Vec<Vec3>,
    reach: Vec<f64>,
    mids: BTreeMap<(usize, usize), usize>,
}

impl Sky<'_> {
    /// Tries the unit `d`: its index.
    fn add(&mut self, k: &Kernel, b: &mut Brep, d: Vec3) -> Result<usize> {
        if self.dirs.len() >= MOST_TRIES {
            return Err(SolidError::query(OP, QueryFailure::ExtremeUnsettled));
        }
        let h = part_top(k, b, self.part, d)? - self.c.at.dot(d);
        if !h.is_finite() {
            return Err(SolidError::query(OP, QueryFailure::ExtremeUnsettled));
        }
        self.dirs.push(d);
        self.reach.push(h);
        Ok(self.dirs.len() - 1)
    }

    /// The direction halfway between tried directions `i` and `j`, tried once.
    fn mid(&mut self, k: &Kernel, b: &mut Brep, i: usize, j: usize) -> Result<usize> {
        let key = (i.min(j), i.max(j));
        if let Some(&m) = self.mids.get(&key) {
            return Ok(m);
        }
        let d = (self.dir(i)? + self.dir(j)?)
            .unitize()
            .map_err(|_| SolidError::query(OP, QueryFailure::ExtremeUnsettled))?;
        let m = self.add(k, b, d)?;
        self.mids.insert(key, m);
        Ok(m)
    }

    fn dir(&self, i: usize) -> Result<Vec3> {
        self.dirs.get(i).copied().ok_or_else(|| {
            SolidError::query(
                OP,
                QueryFailure::Defect {
                    why: "a cell's corners are directions the search tried",
                },
            )
        })
    }

    /// A cell over `corners` with its bound: the greatest reach at its corners, divided by
    /// the least length of a point of the flat segment or triangle they span where that
    /// reach is positive (module notes).
    fn cell(&self, corners: Vec<usize>) -> Result<Cell> {
        let most = greatest(corners.iter().filter_map(|&i| self.reach.get(i).copied()));
        let bound = if most <= 0.0 {
            most
        } else {
            let points = corners
                .iter()
                .map(|&i| self.dir(i))
                .collect::<Result<Vec<_>>>()?;
            let least = match points.as_slice() {
                [p, q] => ((*p + *q) * 0.5).length(),
                [p, q, r] => nearest_on_triangle(*p, *q, *r).length(),
                _ => 0.0,
            };
            if least > 0.0 {
                most / least
            } else {
                f64::INFINITY
            }
        };
        Ok(Cell { bound, corners })
    }

    /// The cells `cell` is halved into: an arc into two, a triangle into four.
    fn split(&mut self, k: &Kernel, b: &mut Brep, cell: &Cell) -> Result<Vec<Cell>> {
        match *cell.corners.as_slice() {
            [i, j] => {
                let m = self.mid(k, b, i, j)?;
                Ok(vec![self.cell(vec![i, m])?, self.cell(vec![m, j])?])
            }
            [i, j, l] => {
                let ij = self.mid(k, b, i, j)?;
                let jl = self.mid(k, b, j, l)?;
                let li = self.mid(k, b, l, i)?;
                Ok(vec![
                    self.cell(vec![i, ij, li])?,
                    self.cell(vec![ij, j, jl])?,
                    self.cell(vec![li, jl, l])?,
                    self.cell(vec![ij, jl, li])?,
                ])
            }
            _ => Err(SolidError::query(
                OP,
                QueryFailure::Defect {
                    why: "a cell of directions has two corners or three",
                },
            )),
        }
    }
}

/// The point of the flat triangle `p q r` nearest the origin (Ericson, *Real-Time Collision
/// Detection*, §5.1.5, with the origin as the point).
fn nearest_on_triangle(p: Vec3, q: Vec3, r: Vec3) -> Vec3 {
    let (ab, ac, ap) = (q - p, r - p, -p);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return p;
    }
    let bp = -q;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return q;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return p + ab * (d1 / (d1 - d3));
    }
    let cp = -r;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return r;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return p + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return q + (r - q) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let denom = 1.0 / (va + vb + vc);
    p + ab * (vb * denom) + ac * (vc * denom)
}

/// Searches `part` over the directions (module notes): the points where it is farthest from
/// `c`, each with its distance, and its greatest reach, which is its greatest distance to
/// `tol`.
fn search(
    k: &Kernel,
    b: &mut Brep,
    part: Part,
    c: &Measured,
    tol: f64,
) -> Result<(Vec<(Touch, f64)>, f64)> {
    let mut sky = Sky {
        part,
        c,
        dirs: Vec::new(),
        reach: Vec::new(),
        mids: BTreeMap::new(),
    };
    let mut cells = BinaryHeap::new();
    if let Some(a) = c.axis {
        let (x, y) = square_pair(a)?;
        let step = std::f64::consts::TAU / f64::from(ROUND);
        let mut round = Vec::new();
        for i in 0..ROUND {
            let angle = step * f64::from(i);
            round.push(sky.add(k, b, x * det::cos(angle) + y * det::sin(angle))?);
        }
        for (n, &i) in round.iter().enumerate() {
            let j = round.get((n + 1) % round.len()).copied().unwrap_or(i);
            cells.push(sky.cell(vec![i, j])?);
        }
    } else {
        let mut axes = Vec::new();
        for d in [
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(-1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, 0.0, -1.0),
        ] {
            axes.push(sky.add(k, b, d)?);
        }
        if let [px, nx, py, ny, pz, nz] = *axes.as_slice() {
            for x in [px, nx] {
                for y in [py, ny] {
                    for z in [pz, nz] {
                        cells.push(sky.cell(vec![x, y, z])?);
                    }
                }
            }
        }
    }
    let mut best = greatest(sky.reach.iter().copied());
    while let Some(cell) = cells.pop() {
        if cell.bound <= best + tol {
            break;
        }
        for child in sky.split(k, b, &cell)? {
            cells.push(child);
        }
        best = greatest(sky.reach.iter().copied());
    }
    // Follow every direction that reached the greatest, the highest first; a follow that
    // comes to a point already found is the same farthest point.
    let mut order: Vec<usize> = (0..sky.dirs.len())
        .filter(|&i| sky.reach.get(i).is_some_and(|&h| h >= best - tol))
        .collect();
    order.sort_by(|&i, &j| {
        let h = |n: usize| sky.reach.get(n).copied().unwrap_or(f64::NEG_INFINITY);
        h(j).total_cmp(&h(i))
    });
    let mut peaks: Vec<(Touch, f64)> = Vec::new();
    for i in order {
        let start = sky.dir(i)?;
        if let Some(peak) = follow(k, b, part, c, start, tol, &peaks)? {
            peaks.push(peak);
        }
    }
    Ok((peaks, best))
}

/// Follows `part`'s farthest point from `c` from the unit direction `start`: its highest
/// point along the direction, then along the direction from `c` to that point, until it
/// stops moving (within [`STILL`] of `tol`). `None` where the part's top along a direction is
/// on its boundary, the point comes to one of `known`, or it comes to the centre itself.
fn follow(
    k: &Kernel,
    b: &mut Brep,
    part: Part,
    c: &Measured,
    start: Vec3,
    tol: f64,
    known: &[(Touch, f64)],
) -> Result<Option<(Touch, f64)>> {
    let mut d = start;
    let mut last: Option<Point3> = None;
    for _ in 0..MOST_STEPS {
        let Some(touch) = part_top_point(k, b, part, d, tol)? else {
            return Ok(None);
        };
        let Some(p) = touch.point() else {
            return Ok(None);
        };
        if known
            .iter()
            .filter_map(|(t, _)| t.point())
            .any(|q| q.distance(p) <= tol)
        {
            return Ok(None);
        }
        if last.is_some_and(|q| q.distance(p) <= tol * STILL) {
            return Ok(Some((touch, c.distance(p))));
        }
        last = Some(p);
        let Ok(next) = c.offset(p).unitize() else {
            return Ok(None);
        };
        d = next;
    }
    Err(SolidError::query(OP, QueryFailure::ExtremeUnsettled))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::super::{extreme, Extreme, Measure};
    use super::*;
    use crate::kernel::UpstreamFixes;
    use crate::primitive::api_primitives::{
        create_box, create_cylinder, create_sphere, create_torus,
    };

    const TOL: f64 = 1e-6;
    const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
    const Y: Vec3 = Vec3::new(0.0, 1.0, 0.0);
    const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);

    fn kernel() -> Kernel {
        Kernel {
            fixes: UpstreamFixes::all(),
            ..Kernel::default()
        }
    }

    fn p(x: f64, y: f64, z: f64) -> Point3 {
        Point3::new(x, y, z)
    }

    fn near(a: Point3, b: Point3) -> bool {
        a.distance(b) <= 1e-6
    }

    /// [`farthest`] of a body `make` builds afresh.
    fn far(k: &mut Kernel, make: impl Fn(&mut Kernel) -> Result<Brep>, centre: Centre) -> Support {
        let mut b = make(k).unwrap();
        farthest(k, &mut b, centre, TOL).unwrap()
    }

    /// [`extreme`] from `centre`'s farthest, then along `then`.
    fn far_then(
        k: &mut Kernel,
        make: impl Fn(&mut Kernel) -> Result<Brep>,
        centre: Centre,
        then: &[Vec3],
    ) -> Extreme {
        let mut b = make(k).unwrap();
        extreme(k, &mut b, Measure::Farthest(centre), then, TOL).unwrap()
    }

    fn points(touches: &[Touch]) -> Vec<Point3> {
        touches.iter().filter_map(Touch::point).collect()
    }

    fn axis(origin: Point3, direction: Vec3) -> Centre {
        Centre::Axis { origin, direction }
    }

    /// The 10 x 20 x 30 box from the origin. From the origin its far corner (10, 20, 30) is
    /// alone farthest, at sqrt(100 + 400 + 900) = sqrt 1400. From its middle (5, 10, 15) all
    /// eight corners are, at sqrt(25 + 100 + 225) = sqrt 350; along x four are left, along
    /// x then y two, along x, y and z one: (10, 20, 30). From the z axis its farthest are
    /// the points of the upright edge at x = 10, y = 20, at sqrt 500: the whole edge, which
    /// z then narrows to its top end.
    #[test]
    fn a_box_is_farthest_at_a_corner_its_corners_or_an_edge() {
        let mut k = kernel();
        let body = |k: &mut Kernel| create_box(k, p(0.0, 0.0, 0.0), 10.0, 20.0, 30.0);

        let s = far(&mut k, body, Centre::Point(p(0.0, 0.0, 0.0)));
        assert!((s.level - 1400f64.sqrt()).abs() <= 1e-9, "{s:?}");
        assert!(s.is_one_point(), "{s:?}");
        assert!(near(points(&s.touches)[0], p(10.0, 20.0, 30.0)), "{s:?}");

        let middle = Centre::Point(p(5.0, 10.0, 15.0));
        let s = far(&mut k, body, middle);
        assert!((s.level - 350f64.sqrt()).abs() <= 1e-9, "{s:?}");
        assert_eq!(points(&s.touches).len(), 8, "{s:?}");
        for (then, left) in [(&[X][..], 4), (&[X, Y][..], 2), (&[X, Y, Z][..], 1)] {
            let e = far_then(&mut k, body, middle, then);
            assert_eq!(points(&e.touches).len(), left, "{then:?}: {e:?}");
        }
        let e = far_then(&mut k, body, middle, &[X, Y, Z]);
        assert!(e.is_one_point(), "{e:?}");
        assert!(near(points(&e.touches)[0], p(10.0, 20.0, 30.0)), "{e:?}");

        let up = axis(p(0.0, 0.0, 0.0), Z);
        let s = far(&mut k, body, up);
        assert!((s.level - 500f64.sqrt()).abs() <= 1e-9, "{s:?}");
        assert!(
            s.touches.iter().any(|t| matches!(t, Touch::Edge { .. })),
            "{s:?}"
        );
        let e = far_then(&mut k, body, up, &[Z]);
        assert!(e.is_one_point(), "{e:?}");
        assert!(near(points(&e.touches)[0], p(10.0, 20.0, 30.0)), "{e:?}");
    }

    /// A sphere of radius 5 about (1, 2, 3). From (1, 2, 10) its farthest point is
    /// (1, 2, 3) - 5 z = (1, 2, -2), at 7 + 5 = 12. From its centre it is all at 5. From the
    /// upright line through its centre its farthest is its equator at z = 3, radius 5, which
    /// x narrows to (6, 2, 3).
    #[test]
    fn a_sphere_is_farthest_at_a_point_all_over_or_round_its_equator() {
        let mut k = kernel();
        let body = |k: &mut Kernel| create_sphere(k, p(1.0, 2.0, 3.0), 5.0);

        let s = far(&mut k, body, Centre::Point(p(1.0, 2.0, 10.0)));
        assert!((s.level - 12.0).abs() <= 1e-6, "{s:?}");
        assert!(s.is_one_point(), "{s:?}");
        assert!(near(points(&s.touches)[0], p(1.0, 2.0, -2.0)), "{s:?}");

        let s = far(&mut k, body, Centre::Point(p(1.0, 2.0, 3.0)));
        assert!((s.level - 5.0).abs() <= 1e-6, "{s:?}");
        assert!(
            s.touches.iter().any(|t| matches!(t, Touch::Face { .. })),
            "{s:?}"
        );

        let up = axis(p(1.0, 2.0, 0.0), Z);
        let s = far(&mut k, body, up);
        assert!((s.level - 5.0).abs() <= 1e-6, "{s:?}");
        let ring = s.touches.iter().find_map(|t| match t {
            Touch::Ring { centre, radius, .. } => Some((*centre, *radius)),
            _ => None,
        });
        let (centre, radius) = ring.expect("the equator");
        assert!(near(centre, p(1.0, 2.0, 3.0)) && (radius - 5.0).abs() <= 1e-9);
        let e = far_then(&mut k, body, up, &[X]);
        assert!(e.is_one_point(), "{e:?}");
        assert!(near(points(&e.touches)[0], p(6.0, 2.0, 3.0)), "{e:?}");
    }

    /// The upright cylinder of radius 2 and height 10 on the origin. From its axis it is all
    /// at 2; z then x leave (2, 0, 10). From the middle of its bottom, the origin, its top
    /// circle is farthest, all of it at sqrt(4 + 100); x leaves (2, 0, 10).
    #[test]
    fn a_cylinder_is_farthest_all_over_from_its_axis_or_round_its_far_circle() {
        let mut k = kernel();
        let body = |k: &mut Kernel| create_cylinder(k, p(0.0, 0.0, 0.0), 2.0, 10.0);

        let up = axis(p(0.0, 0.0, 0.0), Z);
        let s = far(&mut k, body, up);
        assert!((s.level - 2.0).abs() <= 1e-6, "{s:?}");
        assert!(
            s.touches.iter().any(|t| matches!(t, Touch::Face { .. })),
            "{s:?}"
        );
        let e = far_then(&mut k, body, up, &[Z, X]);
        assert!(e.is_one_point(), "{e:?}");
        assert!(near(points(&e.touches)[0], p(2.0, 0.0, 10.0)), "{e:?}");

        let foot = Centre::Point(p(0.0, 0.0, 0.0));
        let s = far(&mut k, body, foot);
        assert!((s.level - 104f64.sqrt()).abs() <= 1e-6, "{s:?}");
        assert!(!s.is_one_point(), "{s:?}");
        let e = far_then(&mut k, body, foot, &[X]);
        assert!(e.is_one_point(), "{e:?}");
        assert!(near(points(&e.touches)[0], p(2.0, 0.0, 10.0)), "{e:?}");
    }

    /// A torus about z through the origin, ring radius 10, tube radius 2.
    /// - From the origin its outer equator is farthest, at 12.
    /// - From (0, 0, 5) a ring is: in each half plane through z the tube circle about
    ///   (10, 0) is farthest from (0, 5) at (10, 0) + 2 (10, -5) / sqrt 125, so the ring's
    ///   radius is 10 + 20 / sqrt 125, its height -10 / sqrt 125, its distance sqrt 125 + 2.
    /// - From (20, 0, 0) the far side's outer point (-12, 0, 0) is alone farthest, at 32.
    /// - From the x axis, which is no axis of it, it is searched: y^2 + z^2 on it is
    ///   (10 + 2 cos v)^2 sin^2 u + 4 sin^2 v, at most 144, at (0, 12, 0) and (0, -12, 0);
    ///   y leaves (0, 12, 0). From the line along x through (0, 1, 0) the distance is
    ///   greatest at (0, -12, 0), 13, alone.
    #[test]
    fn a_torus_is_farthest_round_a_ring_at_points_or_as_searched() {
        let mut k = kernel();
        let body = |k: &mut Kernel| create_torus(k, p(0.0, 0.0, 0.0), 10.0, 2.0);
        let ring_of = |s: &Support| {
            s.touches.iter().find_map(|t| match t {
                Touch::Ring { centre, radius, .. } => Some((*centre, *radius)),
                _ => None,
            })
        };

        let s = far(&mut k, body, Centre::Point(p(0.0, 0.0, 0.0)));
        assert!((s.level - 12.0).abs() <= 1e-6, "{s:?}");
        let (centre, radius) = ring_of(&s).expect("the outer equator");
        assert!(near(centre, p(0.0, 0.0, 0.0)) && (radius - 12.0).abs() <= 1e-9);

        let s = far(&mut k, body, Centre::Point(p(0.0, 0.0, 5.0)));
        let root = 125f64.sqrt();
        assert!((s.level - (root + 2.0)).abs() <= 1e-6, "{s:?}");
        let (centre, radius) = ring_of(&s).expect("a ring");
        assert!(
            near(centre, p(0.0, 0.0, -10.0 / root))
                && (radius - (10.0 + 20.0 / root)).abs() <= 1e-9,
            "{s:?}"
        );

        let s = far(&mut k, body, Centre::Point(p(20.0, 0.0, 0.0)));
        assert!((s.level - 32.0).abs() <= 1e-6, "{s:?}");
        assert!(s.is_one_point(), "{s:?}");
        assert!(near(points(&s.touches)[0], p(-12.0, 0.0, 0.0)), "{s:?}");

        let across = axis(p(0.0, 0.0, 0.0), X);
        let s = far(&mut k, body, across);
        assert!((s.level - 12.0).abs() <= 1e-6, "{s:?}");
        let pts = points(&s.touches);
        assert!(
            pts.iter().any(|q| near(*q, p(0.0, 12.0, 0.0)))
                && pts.iter().any(|q| near(*q, p(0.0, -12.0, 0.0))),
            "{s:?}"
        );
        let e = far_then(&mut k, body, across, &[Y]);
        assert!(e.is_one_point(), "{e:?}");
        assert!(near(points(&e.touches)[0], p(0.0, 12.0, 0.0)), "{e:?}");

        let s = far(&mut k, body, axis(p(0.0, 1.0, 0.0), X));
        assert!((s.level - 13.0).abs() <= 1e-6, "{s:?}");
        assert!(s.is_one_point(), "{s:?}");
        assert!(near(points(&s.touches)[0], p(0.0, -12.0, 0.0)), "{s:?}");
    }

    /// A centre or a line's direction not finite, or a line's direction of no length, is
    /// refused as input.
    #[test]
    fn a_bad_centre_is_refused() {
        let mut k = kernel();
        for centre in [
            Centre::Point(p(f64::NAN, 0.0, 0.0)),
            axis(p(0.0, f64::INFINITY, 0.0), Z),
            axis(p(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.0)),
            axis(p(0.0, 0.0, 0.0), Vec3::new(f64::NAN, 0.0, 1.0)),
        ] {
            let mut b = create_box(&mut k, p(0.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
            let e = farthest(&mut k, &mut b, centre, TOL).unwrap_err();
            assert_eq!(
                e.kind(),
                crate::error::ErrorKind::InvalidInput,
                "{centre:?}: {e}"
            );
        }
    }
}
