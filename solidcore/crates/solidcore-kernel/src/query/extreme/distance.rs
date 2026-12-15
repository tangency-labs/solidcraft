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
//! cell's size. A face's top may leave out a rise of [`EFF_ZERO_SQRT`], so its bound adds that
//! to the corners' greatest, and a tolerance no greater is refused. Cells are halved until none can beat the greatest reach found by more than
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
//! Where a body is nearest ([`nearest`]): a line that passes through the body is nearest
//! wherever it does, at the points where it meets the faces ([`crate::query::face_line_hits`]),
//! along the straight edges that lie on it and at the vertices on it. Otherwise a part is
//! nearest on its boundary or inside it, where the way to the centre is square to it: in
//! closed form for the same kinds as above (`edge_nearest`, `face_nearest`), else where the
//! kernel's closest solve on the exact geometry finds it
//! ([`crate::query::api_queries::closest_to_members`]). A part is solved only where its box
//! may come nearer than the least distance found, plus the tolerance.
//!
//! Known limits: two farthest points of one searched part that its directions do not tell
//! apart (closer than the search's last cells) are followed to one of them; a solved face's
//! nearest points inside it are found as one, the one its solve answers (#20438). A solved
//! edge's are all found, solving what is left of the edge again (`edge_closest`), where the
//! distance rises by more than the tolerance between them: two that it does not are one place,
//! as all between them is as near. That it does not rise is proved on the edge's spline
//! (`Course`); an edge that is no spline is refused where only samples say so. A searched face's
//! tops are the ones its tight box takes: on a surface without control points the solve behind
//! them may miss a higher place, as the box would.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap};

use super::{
    check_tolerance, finite3, inside_tops, ring_meets_face, square_pair, unit_direction, Found,
    Inside, Parts, Scope, Support, Touch, OP, PARALLEL,
};
use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::p2::CurveKind;
use crate::curve::curve::Curve;
use crate::curve::ellipse::Ellipse;
use crate::error::query::QueryFailure;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::solution_array::OperandObject;
use crate::math::{det, Point3, Vec3, EFF_ZERO_SQRT};
use crate::query::api_queries::face_parameters_at_point;
use crate::query::face::p3::face_top_along;
use crate::surface::surface::SurfaceKind;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{Brep, EdgeId, FaceId};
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
    /// through the point, or the line itself, [`one_place`] within `tol`, for a circle of
    /// `radius` about it. A circle leaning by the sine `s` from square to the line measured
    /// from has distances from `radius` down to `radius * sqrt(1 - s^2)`, no less than
    /// `radius * (1 - s^2)`, and a centre `e` off the line moves each by up to `e` either way:
    /// together they range over no more than `2 e + radius s^2`, and the rounding of `e` and
    /// `s`, which a large radius magnifies. With neither the line is the circle's own axis, and
    /// every radius is one distance.
    fn about(&self, at: Point3, axis: Vec3, radius: f64, tol: f64) -> bool {
        match self.axis {
            None => {
                let v = self.at - at;
                one_place((v - axis * v.dot(axis)).length(), tol)
            }
            Some(a) => {
                let lean = a.cross(axis).length();
                let apart = self.distance(at);
                let rounding = 8.0 * f64::EPSILON * radius;
                (lean == 0.0 && apart == 0.0)
                    || (lean <= PARALLEL && one_place(apart, tol - radius * lean * lean - rounding))
            }
        }
    }

    /// Whether the line measured from runs along the line through `at` along the unit `axis`
    /// all the way past box `x`, [`one_place`] within `tol` there: two lines a little out of
    /// parallel part with their length.
    fn along(&self, at: Point3, axis: Vec3, x: &Extent3d, tol: f64) -> bool {
        let middle = (x.min() + x.max()) * 0.5;
        let half = axis * ((x.max() - x.min()).length() * 0.5);
        let by = foot(middle, at, axis);
        self.axis.is_some()
            && one_place(self.distance(by - half), tol)
            && one_place(self.distance(by + half), tol)
    }

    /// The least and the greatest distance over the straight segment from `start` to `end`,
    /// with the share of the way along it where it is least.
    fn over_segment(&self, start: Point3, end: Point3) -> (f64, f64, f64) {
        // The squared distance along it is a convex quadratic in the share t: its least is at
        // t = -(o . u) / (u . u), o and u the offsets of the start and of the segment's run
        // square to the line (or whole, from a point).
        let o = self.offset(start);
        let u = self.offset(end) - o;
        let uu = u.length_squared();
        let t = if uu > 0.0 {
            (-o.dot(u) / uu).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let most = o.length().max((o + u).length());
        ((o + u * t).length(), most, t)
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

/// Whether an offset of `apart` between what is measured from and the centre or axis a part
/// turns about leaves the part at one distance: the distance over it ranges by twice the
/// offset, which must stay within `tol`.
fn one_place(apart: f64, tol: f64) -> bool {
    apart * 2.0 <= tol
}

/// The circle `curve` lies on, its centre, unit axis and radius: a circle, or a spline that is
/// one, as an imported circle may be. `None` for any other curve.
fn circle_of(k: &Kernel, curve: &Curve) -> Result<Option<(Point3, Vec3, f64)>> {
    let of = |el: &Ellipse| {
        let c = el.canonical();
        (c.position.origin(), c.position.z_axis(), c.radius_x.abs())
    };
    Ok(match curve.kind() {
        CurveKind::Ellipse(el) if el.is_circle() => Some(of(el)),
        CurveKind::BSpline(_) => Ellipse::is_nurb_curve_circle(k, curve, None)?
            .as_ref()
            .map(of),
        _ => None,
    })
}

/// Where `scope`'s parts of `b` (the whole body for an empty scope) are farthest from
/// `centre`, and which of them reach that distance within `tol` (module notes): [`Support::level`] is the distance, the touches are as
/// [`super::support`]'s. `b` is the caller's copy: a point classification may add its UV
/// trims.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a centre or a line's direction that is not finite, a
/// line's direction of no length, or a tolerance that is not finite, finer than
/// [`EFF_ZERO_SQRT`], or no greater than it where a face is searched;
/// [`QueryFailure::ExtremeUnsettled`] where a part's search does not end, or finds a reach
/// no point found explains; those of the tight boxes, the curve and surface solves and the
/// face classification.
pub fn farthest(
    k: &mut Kernel,
    b: &mut Brep,
    scope: &Scope,
    centre: Centre,
    tol: f64,
) -> Result<Support> {
    check_tolerance(tol)?;
    let c = Measured::new(centre)?;
    let Parts {
        faces,
        edges,
        vertices,
    } = Parts::of(b, scope)?;
    let k = &*k;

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
    if matches!(curve.kind(), CurveKind::Line(_)) {
        let start = curve.evaluate_point(k, edge.interval.min())?;
        let end = curve.evaluate_point(k, edge.interval.max())?;
        // All of it where its whole range of distances is one within the tolerance, at the
        // least of them, so it is kept only where all of it is farthest.
        let (least, most, _) = c.over_segment(start, end);
        let level = c.axis.is_some() && most - least <= tol;
        return Ok(Some(if level {
            vec![(Touch::Edge { edge: e }, least)]
        } else {
            Vec::new()
        }));
    }
    let Some((m, n, radius)) = circle_of(k, curve)? else {
        return Ok(None);
    };
    if c.about(m, n, radius, tol) {
        let on = curve.evaluate_point(k, edge.interval.min())?;
        return Ok(Some(vec![(Touch::Edge { edge: e }, c.distance(on))]));
    }
    if c.axis.is_some() {
        return Ok(None);
    }
    // From a point off its axis: the circle's farthest point is across its centre from the
    // point's foot in its plane, where its tangent is square to the way from the point.
    let v = c.at - m;
    let Ok(toward) = (v - n * v.dot(n)).unitize() else {
        return Ok(None);
    };
    let far = m - toward * radius;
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
                if c.axis.is_some() {
                    let x = crate::query::face::p3::calculate_tight_bounding_box(k, &*b, f)?;
                    if c.along(o, a, &x, tol) {
                        out.push((Touch::Face { face: f }, cone.base_radius().abs()));
                    }
                }
            } else if in_face(k, b, f, apex.point, zone)? {
                out.push(point(apex.point));
            }
        }
        SurfaceKind::Sphere(s) => {
            let (o, r) = (s.base.position.origin(), s.radius.abs());
            match c.axis {
                None if one_place(o.distance(c.at), tol) => out.push((Touch::Face { face: f }, r)),
                Some(a) if one_place(c.distance(o), tol) => {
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
                    if one_place(across.length(), tol) {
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
                Some(_) if !c.about(o, a, ring + tube, tol) => return Ok(None),
                Some(_) => {
                    let radius = ring + tube;
                    if ring_meets_face(k, b, f, o, a, radius, zone)? {
                        let touch = Touch::Ring {
                            face: f,
                            centre: o,
                            axis: a,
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

impl Part {
    /// How far above its top as found ([`part_top`]) the part may still reach: a face's search
    /// sets aside a cell that rises no more than [`EFF_ZERO_SQRT`] above the greatest found.
    const fn left_out(self) -> f64 {
        match self {
            Part::Edge(_) => 0.0,
            Part::Face(_) => EFF_ZERO_SQRT,
        }
    }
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
            for inside in inside_tops(k, &surface, &uv_domain, d, tol)? {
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

    /// A cell over `corners` with its bound: the greatest reach at its corners, with what the
    /// part's tops may leave out ([`Part::left_out`]), divided by the least length of a point
    /// of the flat segment or triangle they span where that reach is positive (module notes).
    fn cell(&self, corners: Vec<usize>) -> Result<Cell> {
        let most = greatest(corners.iter().filter_map(|&i| self.reach.get(i).copied()))
            + self.part.left_out();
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
/// `tol`. A tolerance no greater than what the part's tops may leave out ([`Part::left_out`])
/// is refused: no cell's bound could come within it.
fn search(
    k: &Kernel,
    b: &mut Brep,
    part: Part,
    c: &Measured,
    tol: f64,
) -> Result<(Vec<(Touch, f64)>, f64)> {
    if tol <= part.left_out() {
        return Err(SolidError::invalid_input(
            OP,
            "the tolerance is finer than a face's farthest point is found to",
        ));
    }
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
            let j = round
                .get(n + 1)
                .or_else(|| round.first())
                .copied()
                .unwrap_or(i);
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
    let mut open: Vec<Cell> = Vec::new();
    while let Some(cell) = cells.pop() {
        if cell.bound <= best + tol {
            open.push(cell);
            break;
        }
        for child in sky.split(k, b, &cell)? {
            cells.push(child);
        }
        best = greatest(sky.reach.iter().copied());
    }
    open.extend(cells);
    // Follow every direction that reached the greatest, and the highest corner of every cell
    // left that may hold one that does: where a part is sharp about its farthest point, its
    // reach falls off faster than the cells' size, so a second farthest point can lie in a
    // cell none of whose corners reach it. The highest first; a follow that comes to a point
    // already found is the same farthest point.
    let height = |i: usize| sky.reach.get(i).copied().unwrap_or(f64::NEG_INFINITY);
    let mut order: Vec<usize> = (0..sky.dirs.len())
        .filter(|&i| height(i) >= best - tol)
        .chain(
            open.iter()
                .filter(|cell| cell.bound >= best - tol)
                .filter_map(|cell| {
                    let by_height = |&&i: &&usize, &&j: &&usize| height(i).total_cmp(&height(j));
                    cell.corners.iter().max_by(by_height).copied()
                }),
        )
        .collect();
    order.sort_unstable();
    order.dedup();
    order.sort_by(|&i, &j| height(j).total_cmp(&height(i)));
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

/// Where `scope`'s parts of `b` (the whole body for an empty scope) are nearest to `centre`,
/// and which of them reach that distance within `tol` (module notes, "Nearest"): [`Support::level`] is the distance, the touches are as
/// [`super::support`]'s. `b` is the caller's copy: a solve or a point classification may add
/// its UV trims.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a centre or a line's direction that is not finite, a
/// line's direction of no length, or a tolerance that is not finite or finer than
/// [`EFF_ZERO_SQRT`];
/// [`QueryFailure::ExtremeUnsettled`] for a body with no point; those of the tight boxes,
/// the line intersections, the closest solves and the face classification.
pub fn nearest(
    k: &mut Kernel,
    b: &mut Brep,
    scope: &Scope,
    centre: Centre,
    tol: f64,
) -> Result<Support> {
    check_tolerance(tol)?;
    let c = Measured::new(centre)?;
    let Parts {
        faces,
        edges,
        vertices,
    } = Parts::of(b, scope)?;

    let mut found: Vec<(Touch, f64)> = Vec::new();
    for &v in &vertices {
        let point = b.vertex(v)?.point;
        found.push((Touch::Vertex { vertex: v, point }, c.distance(point)));
    }
    // A straight edge that ties whole is given the greatest of its distances, so it is kept only
    // where all of it is nearest: the least, and where it is, are measured beside it.
    let mut lowest = f64::INFINITY;
    let mut feet: Vec<(EdgeId, Point3, f64)> = Vec::new();
    for &e in &edges {
        let edge = b.edge(e)?;
        if let Some(curve) = edge.curve.as_ref() {
            if matches!(curve.kind(), CurveKind::Line(_)) {
                let start = curve.evaluate_point(&*k, edge.interval.min())?;
                let end = curve.evaluate_point(&*k, edge.interval.max())?;
                let (least, _, t) = c.over_segment(start, end);
                lowest = lowest.min(least);
                if t > 0.0 && t < 1.0 {
                    feet.push((e, start + (end - start) * t, least));
                }
            }
        }
    }
    // A line through the body is nearest where it passes through, all of it.
    if let Some(a) = c.axis {
        let mut through = found.clone();
        let mut missed: Vec<FaceId> = Vec::new();
        let mut searched: Vec<(EdgeId, Extent3d)> = Vec::new();
        // Every edge it meets too, not only where a face asked about holds the place.
        for &e in &edges {
            if let Some(t) = edge_along(&*k, b, e, &c, tol)? {
                through.push(t);
            } else if let Some(touches) = edge_nearest(&*k, b, e, &c, tol)? {
                through.extend(touches);
            } else if let Some(x) = crate::query::edge::calculate_tight_bounding_box(&*k, b, e)? {
                // (twice: an edge a tolerance farther than the nearest place ties with it)
                if c.box_least(&x) <= tol * 2.0 {
                    through.extend(edge_closest(&*k, b, e, &x, &c, f64::INFINITY, tol)?);
                    searched.push((e, x));
                }
            }
        }
        for &f in &faces {
            let Some(surface) = b.face(f)?.surface.clone() else {
                continue;
            };
            let hits = crate::query::face_line_hits(&*k, b, f, c.at, a)?;
            if hits.is_empty() {
                missed.push(f);
            }
            for hit in hits {
                // The face's own point: a line within its tolerance of it meets it too.
                let point = surface.evaluate_point(&*k, hit.uv)?;
                through.push((Touch::FacePoint { face: f, point }, c.distance(point)));
            }
        }
        // (the distance measured, not 0: a line may pass within the tolerance and touch nothing)
        let best = least(through.iter().map(|(_, d)| *d)).min(lowest);
        if best <= tol {
            // A face it misses may come as near as what it passes within the tolerance of.
            for f in missed {
                if let Some(touches) = face_nearest(&*k, b, f, &c, tol)? {
                    through.extend(touches);
                    continue;
                }
                let x = crate::query::face::p3::calculate_tight_bounding_box(&*k, &*b, f)?;
                if c.box_least(&x) <= best + tol {
                    through.push(face_closest(k, b, f, &x, &c)?);
                }
            }
            let best = least(through.iter().map(|(_, d)| *d)).min(lowest);
            let mut through = with_feet(through, &feet, best + tol);
            search_again(&*k, b, &mut through, &searched, &c, best, tol)?;
            return Ok(settled(through, best, tol, |d| d <= best + tol));
        }
    }
    let mut solved: Vec<(Part, Extent3d)> = Vec::new();
    for &e in &edges {
        if let Some(touches) = edge_nearest(&*k, b, e, &c, tol)? {
            found.extend(touches);
        } else if let Some(x) = crate::query::edge::calculate_tight_bounding_box(&*k, b, e)? {
            solved.push((Part::Edge(e), x));
        }
    }
    for &f in &faces {
        if let Some(touches) = face_nearest(&*k, b, f, &c, tol)? {
            found.extend(touches);
        } else {
            let x = crate::query::face::p3::calculate_tight_bounding_box(&*k, &*b, f)?;
            solved.push((Part::Face(f), x));
        }
    }
    let mut best = least(found.iter().map(|(_, d)| *d)).min(lowest);
    let mut searched: Vec<(EdgeId, Extent3d)> = Vec::new();
    for (part, x) in solved {
        if c.box_least(&x) > best + tol {
            continue;
        }
        let touches = match part {
            Part::Edge(e) => {
                searched.push((e, x));
                edge_closest(&*k, b, e, &x, &c, best, tol)?
            }
            Part::Face(f) => vec![face_closest(k, b, f, &x, &c)?],
        };
        best = best.min(least(touches.iter().map(|(_, d)| *d)));
        found.extend(touches);
    }
    if !best.is_finite() {
        return Err(SolidError::query(OP, QueryFailure::ExtremeUnsettled));
    }
    let mut found = with_feet(found, &feet, best + tol);
    search_again(&*k, b, &mut found, &searched, &c, best, tol)?;
    Ok(settled(found, best, tol, |d| d <= best + tol))
}

/// Searches again each edge of `searched` that comes within `tol` of the least distance `best`
/// but not to it, as its places were told apart by the least known when it was searched: what
/// rises clear of `best` is no part of a place.
fn search_again(
    k: &Kernel,
    b: &Brep,
    found: &mut Vec<(Touch, f64)>,
    searched: &[(EdgeId, Extent3d)],
    c: &Measured,
    best: f64,
    tol: f64,
) -> Result<()> {
    for (e, x) in searched {
        let on = |t: &Touch| match t {
            Touch::Edge { edge } | Touch::EdgePoint { edge, .. } => edge == e,
            _ => false,
        };
        let own = least(found.iter().filter(|(t, _)| on(t)).map(|(_, d)| *d));
        if own > best && own <= best + tol {
            found.retain(|(t, _)| !on(t));
            found.extend(edge_closest(k, b, *e, x, c, best, tol)?);
        }
    }
    Ok(())
}

/// `found` with the foot of each straight edge offered whole that does not tie whole, as it is
/// farther than `most` somewhere: its nearest point, one of `feet`, ties for it where it is
/// within `most`.
fn with_feet(
    mut found: Vec<(Touch, f64)>,
    feet: &[(EdgeId, Point3, f64)],
    most: f64,
) -> Vec<(Touch, f64)> {
    for &(edge, point, least) in feet {
        let dropped = |(t, d): &(Touch, f64)| *t == Touch::Edge { edge } && *d > most;
        if least <= most && found.iter().any(dropped) {
            found.push((Touch::EdgePoint { edge, point }, least));
        }
    }
    found
}

/// The touches of `found` whose distance `keep` holds, each point once ([`Found::point`]),
/// with `level`.
fn settled(found: Vec<(Touch, f64)>, level: f64, tol: f64, keep: impl Fn(f64) -> bool) -> Support {
    let mut kept = Found {
        touches: Vec::new(),
        tol,
    };
    for (t, d) in found {
        if !keep(d) {
            continue;
        }
        if t.point().is_some() {
            kept.point(t);
        } else if !kept.touches.contains(&t) {
            kept.touches.push(t);
        }
    }
    Support {
        level,
        touches: kept.touches,
    }
}

/// The least finite value of `values`, or infinity.
fn least(values: impl Iterator<Item = f64>) -> f64 {
    values
        .filter(|v| v.is_finite())
        .fold(f64::INFINITY, f64::min)
}

/// Edge `e` whole where it is a straight edge on the line `c` names, within `tol`.
fn edge_along(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    c: &Measured,
    tol: f64,
) -> Result<Option<(Touch, f64)>> {
    let edge = b.edge(e)?;
    let Some(curve) = edge.curve.as_ref() else {
        return Ok(None);
    };
    if !matches!(curve.kind(), CurveKind::Line(_)) {
        return Ok(None);
    }
    let start = curve.evaluate_point(k, edge.interval.min())?;
    let end = curve.evaluate_point(k, edge.interval.max())?;
    let on = c.distance(start) <= tol && c.distance(end) <= tol;
    Ok(on.then(|| {
        (
            Touch::Edge { edge: e },
            c.distance(start).max(c.distance(end)),
        )
    }))
}

/// Where edge `e` is nearest to `c` in closed form, each touch with its distance; `None`
/// for an edge to solve. A straight edge at the foot of the centre on it, where that is
/// inside it, or all along it where it runs along the line; a circle all round it where it
/// turns about the centre, or from a point at its points whose tangent is square to the way
/// from the point's foot in its plane (its nearest point is one). An edge without curve holds
/// no point of its own.
fn edge_nearest(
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
    if matches!(curve.kind(), CurveKind::Line(_)) {
        let start = curve.evaluate_point(k, edge.interval.min())?;
        let end = curve.evaluate_point(k, edge.interval.max())?;
        let (least, most, t) = c.over_segment(start, end);
        // All of it where its whole range of distances is one within the tolerance, at the
        // greatest of them, so it is kept only where all of it is nearest.
        if c.axis.is_some() && most - least <= tol {
            return Ok(Some(vec![(Touch::Edge { edge: e }, most)]));
        }
        if t > 0.0 && t < 1.0 {
            let point = start + (end - start) * t;
            return Ok(Some(vec![(
                Touch::EdgePoint { edge: e, point },
                c.distance(point),
            )]));
        }
        return Ok(Some(Vec::new()));
    }
    let Some((m, n, radius)) = circle_of(k, curve)? else {
        return Ok(None);
    };
    if c.about(m, n, radius, tol) {
        let on = curve.evaluate_point(k, edge.interval.min())?;
        return Ok(Some(vec![(Touch::Edge { edge: e }, c.distance(on))]));
    }
    if c.axis.is_some() {
        return Ok(None);
    }
    let v = c.at - m;
    let Ok(toward) = (v - n * v.dot(n)).unitize() else {
        return Ok(None);
    };
    let touches = Curve::top_candidates(curve, k, &edge.interval, toward)?
        .into_iter()
        .filter(|p| finite3(*p))
        .map(|point| (Touch::EdgePoint { edge: e, point }, c.distance(point)))
        .collect();
    Ok(Some(touches))
}

/// The foot of `p` on the line through `q` along the unit `g`.
fn foot(p: Point3, q: Point3, g: Vec3) -> Point3 {
    q + g * (p - q).dot(g)
}

/// Where face `f` is nearest to `c` inside it in closed form, each touch with its distance;
/// the rest of the face is held by its boundary. `None` for a face to solve. Inside a face
/// its nearest point is where the way to the centre is square to it:
/// - a plane: from a point its foot; from a line nowhere (a line crossing it was met
///   before; one along it is nearest along a line that ends on the boundary);
/// - a cylinder: from a point its foot on the nearest ruling, or round the circle at the
///   point's height where the point is on its axis; from its axis all over; from a line
///   along its axis nowhere (the nearest ruling ends on the boundary);
/// - a cone: its apex; from a point the feet on its two rulings in the plane through the
///   point and the axis, or round a circle where the point is on its axis;
/// - a sphere: from a point its nearest point, or all over from its centre; from a line that
///   misses it its point toward the line;
/// - a torus (ring at least as wide as its tube): from a point the nearest points of the two
///   tube circles in the plane through the point and the axis, or round a ring where the
///   point is on its axis; from its own axis round its inner equator.
///
/// A face without surface holds no point of its own.
fn face_nearest(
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
        SurfaceKind::Plane(plane) => {
            if c.axis.is_none() {
                let at = plane.position();
                let n = at.z_axis();
                let p = c.at - n * (c.at - at.origin()).dot(n);
                if in_face(k, b, f, p, zone)? {
                    out.push(point(p));
                }
            }
        }
        SurfaceKind::Cone(cone) => {
            let (o, a) = (cone.rev.position.origin(), cone.rev.position.z_axis());
            let apex = cone.apex(k)?;
            if apex.is_cylinder {
                let r = cone.base_radius().abs();
                let x = crate::query::face::p3::calculate_tight_bounding_box(k, &*b, f)?;
                match c.axis {
                    Some(_) if c.along(o, a, &x, tol) => out.push((Touch::Face { face: f }, r)),
                    Some(line) if line.cross(a).length() <= PARALLEL => {}
                    Some(_) => return Ok(None),
                    None => {
                        let axial = foot(c.at, o, a);
                        let across = c.at - axial;
                        if one_place(across.length(), tol) {
                            if ring_meets_face(k, b, f, axial, a, r, zone)? {
                                let ring = Touch::Ring {
                                    face: f,
                                    centre: axial,
                                    axis: a,
                                    radius: r,
                                };
                                out.push((ring, r));
                            }
                        } else {
                            let p = axial + across * (r / across.length());
                            if in_face(k, b, f, p, zone)? {
                                out.push(point(p));
                            }
                        }
                    }
                }
            } else {
                if in_face(k, b, f, apex.point, zone)? {
                    out.push(point(apex.point));
                }
                if c.axis.is_some() {
                    if !c.about(o, a, 0.0, tol) {
                        return Ok(None);
                    }
                } else {
                    // The rulings in the plane through the point and the axis run from the
                    // apex along a cos s + u sin s and a cos s - u sin s, s the semi-angle.
                    let s = cone.semi_angle_deg * std::f64::consts::PI / 180.0;
                    let across = c.at - foot(c.at, o, a);
                    let on_axis = one_place(across.length(), tol);
                    let u = if on_axis {
                        square_pair(a)?.0
                    } else {
                        across * (1.0 / across.length())
                    };
                    let rulings = [
                        a * det::cos(s) + u * det::sin(s),
                        a * det::cos(s) - u * det::sin(s),
                    ];
                    for g in rulings {
                        let p = foot(c.at, apex.point, g);
                        if on_axis {
                            let centre = foot(p, o, a);
                            let radius = (p - centre).length();
                            if ring_meets_face(k, b, f, centre, a, radius, zone)? {
                                let ring = Touch::Ring {
                                    face: f,
                                    centre,
                                    axis: a,
                                    radius,
                                };
                                out.push((ring, c.distance(p)));
                            }
                            break;
                        }
                        if in_face(k, b, f, p, zone)? {
                            out.push(point(p));
                        }
                    }
                }
            }
        }
        SurfaceKind::Sphere(sphere) => {
            let (o, r) = (sphere.base.position.origin(), sphere.radius.abs());
            match c.axis {
                None if one_place(o.distance(c.at), tol) => out.push((Touch::Face { face: f }, r)),
                None => {
                    if let Ok(toward) = (c.at - o).unitize() {
                        let p = o + toward * r;
                        if in_face(k, b, f, p, zone)? {
                            out.push(point(p));
                        }
                    }
                }
                Some(_) => {
                    let away = c.offset(o);
                    if away.length() <= r {
                        // A line through the sphere: nearest where it passes through, or
                        // inside the face where the face does not hold those points.
                        return Ok(None);
                    }
                    let p = o - away * (r / away.length());
                    if in_face(k, b, f, p, zone)? {
                        out.push(point(p));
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
                    if one_place(across.length(), tol) {
                        // In each half plane through the axis the tube circle about
                        // (ring, 0) is nearest to (0, h) at (ring, 0) + tube (-ring, h) / reach.
                        let reach = det::hypot(ring, h);
                        if reach > 0.0 {
                            let centre = o + a * (tube * h / reach);
                            let radius = ring - tube * ring / reach;
                            if ring_meets_face(k, b, f, centre, a, radius, zone)? {
                                let touch = Touch::Ring {
                                    face: f,
                                    centre,
                                    axis: a,
                                    radius,
                                };
                                out.push((touch, (reach - tube).abs()));
                            }
                        }
                    } else {
                        let u = across * (1.0 / across.length());
                        for m in [o + u * ring, o - u * ring] {
                            if let Ok(toward) = (c.at - m).unitize() {
                                let p = m + toward * tube;
                                if in_face(k, b, f, p, zone)? {
                                    out.push(point(p));
                                }
                            }
                        }
                    }
                }
                Some(_) if !c.about(o, a, ring + tube, tol) => return Ok(None),
                Some(_) => {
                    let radius = ring - tube;
                    if ring_meets_face(k, b, f, o, a, radius, zone)? {
                        let touch = Touch::Ring {
                            face: f,
                            centre: o,
                            axis: a,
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

impl Measured {
    /// A distance no point of box `x` is nearer than: its middle's, less half its diagonal.
    fn box_least(&self, x: &Extent3d) -> f64 {
        let (lo, hi) = (x.min(), x.max());
        let middle = (lo + hi) * 0.5;
        self.distance(middle) - (hi - lo).length() * 0.5
    }
}

/// Where face `f` is nearest to `c` by the kernel's closest solve on its exact geometry
/// ([`crate::query::api_queries::closest_to_members`]): from a point, the point; from a line,
/// the stretch of it the feet of the face's box `x` can take, a little longer. The touch at
/// the face's point, with its distance.
fn face_closest(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    x: &Extent3d,
    c: &Measured,
) -> Result<(Touch, f64)> {
    use crate::query::api_queries::{closest_to_members, Probe};
    let id = crate::topology::BrepId::from_index(0);
    let found = match c.axis {
        None => closest_to_members(k, b, id, &[f], &[], Probe::Point(c.at))?,
        Some(a) => {
            let (from, to) = stretch(c.at, a, x);
            let line = crate::primitive::api_curves::create_line_segment(from, to)?;
            let curve = Curve::from(line);
            let interval = curve.natural_interval();
            let probe = Probe::Curve {
                curve: &curve,
                interval,
            };
            closest_to_members(k, b, id, &[f], &[], probe)?
        }
    };
    let point = found.on_members;
    Ok((Touch::FacePoint { face: f, point }, c.distance(point)))
}

/// The stretch of the line through `at` along the unit `a` that the feet of box `x`'s points
/// lie in, a little longer.
fn stretch(at: Point3, a: Vec3, x: &Extent3d) -> (Point3, Point3) {
    let (lo, hi) = (x.min(), x.max());
    let middle = ((lo + hi) * 0.5 - at).dot(a);
    let half = (hi - lo).length() * 0.5 + 1.0;
    (at + a * (middle - half), at + a * (middle + half))
}

/// The most nearest points one edge is searched for before the answer is left unsettled.
const MOST_NEAREST: usize = 100;

/// Every place edge `e` (its box `x`) is nearest to `c`, within `tol`, each with its
/// distance. The closest solve answers one, so the rest of the edge is solved again: what is
/// left of it on each side once the distance has risen clear of the least, until no stretch
/// holds a place as near. The whole edge where it never rises. `known` is the least distance
/// found elsewhere, infinite for none: nothing farther than `tol` from it is near.
fn edge_closest(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    x: &Extent3d,
    c: &Measured,
    known: f64,
    tol: f64,
) -> Result<Vec<(Touch, f64)>> {
    let unsettled = || SolidError::query(OP, QueryFailure::ExtremeUnsettled);
    let edge = b.edge(e)?;
    let Some(curve) = edge.curve.as_ref() else {
        return Ok(Vec::new());
    };
    let distance = |t: f64| Ok::<f64, SolidError>(c.distance(curve.evaluate_point(k, t)?));
    // The edge's nearest parameter over `over`, by the kernel's closest solve.
    let solve = |over: &Extent1d| -> Result<f64> {
        let found = match c.axis {
            None => curve
                .global_point_solve::<OperandObject>(
                    k,
                    over,
                    SolverOperation::Minimize,
                    c.at,
                    edge.tolerance,
                    SolutionRequested::Single,
                    &GlobalPointSolveOptions::default(),
                )?
                .get(0)
                .map(|s| s.start.param(0))
                .transpose()?,
            Some(a) => {
                let (from, _) = stretch(c.at, a, x);
                crate::query::curve::closest_point_to_ray(k, curve, over, from, a, edge.tolerance)?
                    .map(|near| near.parameter)
            }
        };
        found.ok_or_else(unsettled)
    };
    let course = Course::of(k, curve, &edge.interval, c)?;
    let mut best = known;
    let mut found: Vec<(Touch, f64)> = Vec::new();
    let mut left = vec![edge.interval];
    while let Some(over) = left.pop() {
        if found.len() >= MOST_NEAREST {
            return Err(unsettled());
        }
        let t = solve(&over)?.max(over.min()).min(over.max());
        let point = curve.evaluate_point(k, t)?;
        let d = c.distance(point);
        if !d.is_finite() {
            return Err(unsettled());
        }
        if d > best + tol {
            continue;
        }
        best = best.min(d);
        let before = course.rises(k, t, over.min(), best + tol, distance)?;
        let after = course.rises(k, t, over.max(), best + tol, distance)?;
        if found.is_empty() && before.is_none() && after.is_none() {
            let ends = [over.min(), (over.min() + over.max()) * 0.5, over.max()];
            for at in ends {
                if curve.evaluate_point(k, at)?.distance(point) > tol {
                    return Ok(vec![(Touch::Edge { edge: e }, d)]);
                }
            }
        }
        found.push((Touch::EdgePoint { edge: e, point }, d));
        // (a rise only at the very end leaves nothing past it)
        let past = [
            before.map(|s| (over.min(), s)),
            after.map(|s| (s, over.max())),
        ];
        for (lo, hi) in past.into_iter().flatten().filter(|(lo, hi)| lo < hi) {
            left.push(Extent1d::from_min_max(lo, hi));
        }
    }
    Ok(found)
}

/// A piece of an edge's curve over a stretch of its parameter: the homogeneous Bezier points of
/// its offset from the centre, square to the line for a line, and its weight.
struct Piece {
    over: Extent1d,
    controls: Vec<(Vec3, f64)>,
}

impl Piece {
    /// The piece below and above the parameter `at` in it (de Casteljau).
    fn cut(&self, at: f64) -> (Self, Self) {
        let share = (at - self.over.min()) / (self.over.max() - self.over.min());
        let mut row = self.controls.clone();
        let (mut low, mut high) = (Vec::new(), Vec::new());
        while let (Some(first), Some(last)) = (row.first(), row.last()) {
            low.push(*first);
            high.push(*last);
            row = row
                .iter()
                .zip(row.iter().skip(1))
                .map(|((p, w), (q, v))| (*p + (*q - *p) * share, w + (v - w) * share))
                .collect();
        }
        high.reverse();
        let part = |lo, hi, controls| Self {
            over: Extent1d::from_min_max(lo, hi),
            controls,
        };
        (
            part(self.over.min(), at, low),
            part(at, self.over.max(), high),
        )
    }

    /// Whether no point of the piece is farther than `most`, proved: with offset `P(t) / w(t)`,
    /// `|P|^2 - most^2 w^2` is a polynomial whose Bernstein coefficients bound it, and none is
    /// above 0. `slack` bounds the rounding of each control's coordinates.
    fn within(&self, most: f64, slack: f64) -> bool {
        let n = self.controls.len().saturating_sub(1);
        let binomial =
            |n: usize, i: usize| (0..i).fold(1.0, |b, j| b * (n - j) as f64 / (j + 1) as f64);
        (0..=2 * n).all(|m| {
            // The product's coefficient m: the sum over i + j = m of C(n,i) C(n,j) / C(2n,m)
            // times the factors' coefficients, its weights summing to 1.
            let (mut sum, mut rounding) = (0.0, 0.0_f64);
            for i in m.saturating_sub(n)..=m.min(n) {
                let (Some((p, w)), Some((q, v))) = (self.controls.get(i), self.controls.get(m - i))
                else {
                    return false;
                };
                let share = binomial(n, i) * binomial(n, m - i) / binomial(2 * n, m);
                let (pq, wv) = (p.length() * q.length(), most * most * w * v);
                sum += share * (p.dot(*q) - wv);
                rounding = rounding.max(
                    slack * (p.length() + q.length() + slack) + 64.0 * f64::EPSILON * (pq + wv),
                );
            }
            sum + rounding <= 0.0
        })
    }
}

/// How an edge's distance from a centre is told to stay within a bound over a stretch of it.
enum Course {
    /// By its exact pieces, in order, and the bound of their coordinates' rounding.
    Pieces(Vec<Piece>, f64),
    /// Not at all: a curve that is no spline, whose rises are only sampled.
    Sampled,
}

impl Course {
    /// `curve`'s over `interval`, from `c`.
    fn of(k: &Kernel, curve: &Curve, interval: &Extent1d, c: &Measured) -> Result<Self> {
        let Some(spline) = curve.bspline_part(k)? else {
            return Ok(Self::Sampled);
        };
        let Some(nurb) = spline.gw_nurb() else {
            return Ok(Self::Sampled);
        };
        let mut size = 0.0_f64;
        let controls: Vec<[f64; 4]> = nurb
            .cpts()
            .iter()
            .map(|p| {
                let w = if p.w == crate::nurbs::math::NOW {
                    1.0
                } else {
                    p.w
                };
                let at = Vec3::new(p.x, p.y, p.z);
                size = size.max(at.length() + w.abs() * c.at.length());
                let offset = at - c.at * w;
                let offset = c.axis.map_or(offset, |a| offset - a * offset.dot(a));
                [offset.x, offset.y, offset.z, w]
            })
            .collect();
        let (degree, knots) = (nurb.degree(), nurb.knots());
        let slack = 64.0 * f64::EPSILON * size * (degree + 1) as f64;
        let mut pieces = Vec::new();
        // Each span of the interval by itself, from the controls and knots that shape it.
        for i in degree..controls.len() {
            let (Some(&lo), Some(&hi)) = (knots.get(i), knots.get(i + 1)) else {
                return Ok(Self::Sampled);
            };
            if lo >= hi || hi <= interval.min() || lo >= interval.max() {
                continue;
            }
            k.check_cancelled(OP)?;
            let (Some(near), Some(about)) = (
                knots.get(i - degree..=i + degree + 1),
                controls.get(i - degree..=i),
            ) else {
                return Ok(Self::Sampled);
            };
            // (a weight that is not positive has no such bound)
            let Ok(spans) = crate::curve::spline_projection::bezier_spans(degree, near, about)
            else {
                return Ok(Self::Sampled);
            };
            let [span] = spans.as_slice() else {
                return Ok(Self::Sampled);
            };
            let controls: Vec<(Vec3, f64)> = span
                .iter()
                .map(|[x, y, z, w]| (Vec3::new(*x, *y, *z), *w))
                .collect();
            // The pieces stand for the curve only at its own parameters.
            for (t, end) in [(lo, controls.first()), (hi, controls.last())] {
                let Some((p, w)) = end else {
                    return Ok(Self::Sampled);
                };
                let off = (*p * (1.0 / w) - c.offset(curve.evaluate_point(k, t)?)).length();
                if off.is_nan() || off > 1e-9 * (1.0 + size) {
                    return Ok(Self::Sampled);
                }
            }
            pieces.push(Piece {
                over: Extent1d::from_min_max(lo, hi),
                controls,
            });
        }
        let covered = pieces
            .first()
            .is_some_and(|p| p.over.min() <= interval.min())
            && pieces
                .last()
                .is_some_and(|p| p.over.max() >= interval.max());
        Ok(if covered {
            Self::Pieces(pieces, slack)
        } else {
            Self::Sampled
        })
    }

    /// The first parameter from `from` as far as `to` where `distance` is above `most`, to a
    /// millionth of the way; `None` where none is, proved for a course of pieces. A course only
    /// sampled that finds none over a stretch, or one with a piece that can be neither proved
    /// within `most` nor seen above it, is left unsettled.
    fn rises(
        &self,
        k: &Kernel,
        from: f64,
        to: f64,
        most: f64,
        distance: impl Fn(f64) -> Result<f64>,
    ) -> Result<Option<f64>> {
        let unsettled = || SolidError::query(OP, QueryFailure::ExtremeUnsettled);
        let way = (to - from).abs();
        if way <= 0.0 {
            return Ok(None);
        }
        let Self::Pieces(pieces, slack) = self else {
            let sampled = sampled_rise(from, to, distance, |d| d > most)?;
            return sampled.map_or_else(|| Err(unsettled()), |s| Ok(Some(s)));
        };
        let ahead = to > from;
        let (start, end) = (from.min(to), from.max(to));
        // The pieces still to settle, cut to the way, the nearest to `from` last.
        let mut left: Vec<Piece> = Vec::new();
        for piece in pieces {
            if piece.over.max() <= start || piece.over.min() >= end {
                continue;
            }
            let mut piece = Piece {
                over: piece.over,
                controls: piece.controls.clone(),
            };
            if piece.over.min() < start {
                piece = piece.cut(start).1;
            }
            if piece.over.max() > end {
                piece = piece.cut(end).0;
            }
            left.push(piece);
        }
        if ahead {
            left.reverse();
        }
        let mut tried = 0usize;
        while let Some(piece) = left.pop() {
            k.check_cancelled(OP)?;
            if piece.within(most, *slack) {
                continue;
            }
            tried += 1;
            let (lo, hi) = (piece.over.min(), piece.over.max());
            let middle = (lo + hi) * 0.5;
            if hi - lo <= way * NARROW {
                let (near, far) = if ahead { (lo, hi) } else { (hi, lo) };
                // (as far on as the start is found to: a rise that starts where a piece ends
                // leaves that piece at the bound, neither proved within it nor above it)
                let on = if ahead {
                    (near + way * NARROW).min(to)
                } else {
                    (near - way * NARROW).max(to)
                };
                for t in [near, middle, far, on] {
                    if distance(t)? > most {
                        return Ok(Some(t));
                    }
                }
            }
            if tried > MOST_PIECES || middle <= lo || middle >= hi {
                return Err(unsettled());
            }
            let (low, high) = piece.cut(middle);
            let (first, then) = if ahead { (low, high) } else { (high, low) };
            left.push(then);
            left.push(first);
        }
        Ok(None)
    }
}

/// How closely the start of a rise is found, as a share of the way.
const NARROW: f64 = 1e-6;

/// The most pieces one rise is looked for in.
const MOST_PIECES: usize = 20_000;

/// The first parameter from `from` toward `to` where `distance` is `clear`, to a millionth of
/// the way: steps that double, up to a 256th of the way, until one is, then halved back to it.
/// `None` where none of the steps before `to` is, which proves nothing between them.
fn sampled_rise(
    from: f64,
    to: f64,
    distance: impl Fn(f64) -> Result<f64>,
    clear: impl Fn(f64) -> bool,
) -> Result<Option<f64>> {
    /// The longest step, as a share of the way.
    const MOST_STEP: f64 = 1.0 / 256.0;
    let way = to - from;
    let (mut near, mut share) = (0.0, NARROW);
    loop {
        let at = share.min(1.0);
        if clear(distance(from + way * at)?) {
            let mut far = at;
            while far - near > NARROW {
                let middle = (near + far) * 0.5;
                if clear(distance(from + way * middle)?) {
                    far = middle;
                } else {
                    near = middle;
                }
            }
            return Ok((far < 1.0).then_some(from + way * far));
        }
        if at >= 1.0 {
            return Ok(None);
        }
        near = at;
        share += share.min(MOST_STEP);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::super::{extreme, Extreme, Measure};
    use super::*;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::kernel::UpstreamFixes;
    use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
    use crate::primitive::api_curves::{create_circle, create_line_segment};
    use crate::primitive::api_primitives::{
        create_box, create_cylinder, create_partial_cylinder, create_sphere, create_torus,
    };
    use crate::primitive::api_trim_ops::create_planar_faces;

    const TOL: f64 = 1e-6;
    /// The tolerance a searched face is asked within: its tops may leave out 1e-6, so its
    /// farthest point is not proved to [`TOL`].
    const SEARCHED: f64 = 2e-6;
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
        farthest(k, &mut b, &Scope::default(), centre, TOL).unwrap()
    }

    /// [`far`] of a body with a face to search.
    fn far_searched(
        k: &mut Kernel,
        make: impl Fn(&mut Kernel) -> Result<Brep>,
        centre: Centre,
    ) -> Support {
        let mut b = make(k).unwrap();
        farthest(k, &mut b, &Scope::default(), centre, SEARCHED).unwrap()
    }

    /// [`extreme`] from `centre`'s farthest, then along `then`.
    fn far_then(
        k: &mut Kernel,
        make: impl Fn(&mut Kernel) -> Result<Brep>,
        centre: Centre,
        then: &[Vec3],
    ) -> Extreme {
        let mut b = make(k).unwrap();
        extreme(
            k,
            &mut b,
            &Scope::default(),
            Measure::Farthest(centre),
            then,
            TOL,
        )
        .unwrap()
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
        let s = far_searched(&mut k, body, across);
        assert!((s.level - 12.0).abs() <= 1e-6, "{s:?}");
        let pts = points(&s.touches);
        assert!(
            pts.iter().any(|q| near(*q, p(0.0, 12.0, 0.0)))
                && pts.iter().any(|q| near(*q, p(0.0, -12.0, 0.0))),
            "{s:?}"
        );
        let mut b = body(&mut k).unwrap();
        let e = extreme(
            &mut k,
            &mut b,
            &Scope::default(),
            Measure::Farthest(across),
            &[Y],
            SEARCHED,
        )
        .unwrap();
        assert!(e.is_one_point(), "{e:?}");
        assert!(near(points(&e.touches)[0], p(0.0, 12.0, 0.0)), "{e:?}");

        let s = far_searched(&mut k, body, axis(p(0.0, 1.0, 0.0), X));
        assert!((s.level - 13.0).abs() <= 1e-6, "{s:?}");
        assert!(s.is_one_point(), "{s:?}");
        assert!(near(points(&s.touches)[0], p(0.0, -12.0, 0.0)), "{s:?}");
    }

    /// [`nearest`] of a body `make` builds afresh.
    fn close(
        k: &mut Kernel,
        make: impl Fn(&mut Kernel) -> Result<Brep>,
        centre: Centre,
    ) -> Support {
        let mut b = make(k).unwrap();
        nearest(k, &mut b, &Scope::default(), centre, TOL).unwrap()
    }

    /// [`extreme`] from `centre`'s nearest, then along `then`.
    fn close_then(
        k: &mut Kernel,
        make: impl Fn(&mut Kernel) -> Result<Brep>,
        centre: Centre,
        then: &[Vec3],
    ) -> Extreme {
        let mut b = make(k).unwrap();
        extreme(
            k,
            &mut b,
            &Scope::default(),
            Measure::Nearest(centre),
            then,
            TOL,
        )
        .unwrap()
    }

    /// The 10 x 20 x 30 box from the origin.
    /// - From (5, 10, 40) its nearest point is the foot (5, 10, 30) on its top, at 10.
    /// - From (15, 25, 35) its corner (10, 20, 30), at sqrt 75.
    /// - From its middle (5, 10, 15) the feet on its sides x = 0 and x = 10, at 5; x leaves
    ///   (10, 10, 15).
    /// - The upright line through its middle passes through its bottom and top at
    ///   (5, 10, 0) and (5, 10, 30), at 0; z leaves the top one.
    /// - The upright line through (5, 30, 0) is nearest to its side y = 20 along the line
    ///   (5, 20, z), at 10, which ends at (5, 20, 0) and (5, 20, 30); z leaves the top one.
    #[test]
    fn a_box_is_nearest_at_a_foot_a_corner_or_where_a_line_passes() {
        let mut k = kernel();
        let body = |k: &mut Kernel| create_box(k, p(0.0, 0.0, 0.0), 10.0, 20.0, 30.0);

        let s = close(&mut k, body, Centre::Point(p(5.0, 10.0, 40.0)));
        assert!((s.level - 10.0).abs() <= 1e-9, "{s:?}");
        assert!(s.is_one_point(), "{s:?}");
        assert!(near(points(&s.touches)[0], p(5.0, 10.0, 30.0)), "{s:?}");

        let s = close(&mut k, body, Centre::Point(p(15.0, 25.0, 35.0)));
        assert!((s.level - 75f64.sqrt()).abs() <= 1e-9, "{s:?}");
        assert!(s.is_one_point(), "{s:?}");
        assert!(near(points(&s.touches)[0], p(10.0, 20.0, 30.0)), "{s:?}");

        let middle = Centre::Point(p(5.0, 10.0, 15.0));
        let s = close(&mut k, body, middle);
        assert!((s.level - 5.0).abs() <= 1e-9, "{s:?}");
        assert_eq!(points(&s.touches).len(), 2, "{s:?}");
        let e = close_then(&mut k, body, middle, &[X]);
        assert!(e.is_one_point(), "{e:?}");
        assert!(near(points(&e.touches)[0], p(10.0, 10.0, 15.0)), "{e:?}");

        let through = axis(p(5.0, 10.0, 0.0), Z);
        let s = close(&mut k, body, through);
        assert!(s.level.abs() <= 1e-9, "{s:?}");
        let pts = points(&s.touches);
        assert!(
            pts.len() == 2
                && pts.iter().any(|q| near(*q, p(5.0, 10.0, 0.0)))
                && pts.iter().any(|q| near(*q, p(5.0, 10.0, 30.0))),
            "{s:?}"
        );
        let e = close_then(&mut k, body, through, &[Z]);
        assert!(e.is_one_point(), "{e:?}");
        assert!(near(points(&e.touches)[0], p(5.0, 10.0, 30.0)), "{e:?}");

        let beside = axis(p(5.0, 30.0, 0.0), Z);
        let s = close(&mut k, body, beside);
        assert!((s.level - 10.0).abs() <= 1e-9, "{s:?}");
        let pts = points(&s.touches);
        assert!(
            pts.iter().any(|q| near(*q, p(5.0, 20.0, 0.0)))
                && pts.iter().any(|q| near(*q, p(5.0, 20.0, 30.0))),
            "{s:?}"
        );
        let e = close_then(&mut k, body, beside, &[Z]);
        assert!(e.is_one_point(), "{e:?}");
        assert!(near(points(&e.touches)[0], p(5.0, 20.0, 30.0)), "{e:?}");
    }

    /// The sphere of radius 5 about (1, 2, 3). From (1, 2, 10) its nearest point is
    /// (1, 2, 8), at 2; from its centre it is all at 5. The upright line through its centre
    /// passes through it at (1, 2, 8) and (1, 2, -2); z leaves (1, 2, 8). The line along x
    /// through (0, 2, 10), 7 from the centre, is nearest to (1, 2, 8), at 2.
    #[test]
    fn a_sphere_is_nearest_at_a_point_all_over_or_where_a_line_passes() {
        let mut k = kernel();
        let body = |k: &mut Kernel| create_sphere(k, p(1.0, 2.0, 3.0), 5.0);

        let s = close(&mut k, body, Centre::Point(p(1.0, 2.0, 10.0)));
        assert!((s.level - 2.0).abs() <= 1e-6, "{s:?}");
        assert!(s.is_one_point(), "{s:?}");
        assert!(near(points(&s.touches)[0], p(1.0, 2.0, 8.0)), "{s:?}");

        let s = close(&mut k, body, Centre::Point(p(1.0, 2.0, 3.0)));
        assert!((s.level - 5.0).abs() <= 1e-6, "{s:?}");
        assert!(
            s.touches.iter().any(|t| matches!(t, Touch::Face { .. })),
            "{s:?}"
        );

        let through = axis(p(1.0, 2.0, 0.0), Z);
        let s = close(&mut k, body, through);
        assert!(s.level.abs() <= 1e-9, "{s:?}");
        let pts = points(&s.touches);
        assert!(
            pts.iter().any(|q| near(*q, p(1.0, 2.0, 8.0)))
                && pts.iter().any(|q| near(*q, p(1.0, 2.0, -2.0))),
            "{s:?}"
        );
        let e = close_then(&mut k, body, through, &[Z]);
        assert!(e.is_one_point(), "{e:?}");
        assert!(near(points(&e.touches)[0], p(1.0, 2.0, 8.0)), "{e:?}");

        let s = close(&mut k, body, axis(p(0.0, 2.0, 10.0), X));
        assert!((s.level - 2.0).abs() <= 1e-6, "{s:?}");
        assert!(s.is_one_point(), "{s:?}");
        assert!(near(points(&s.touches)[0], p(1.0, 2.0, 8.0)), "{s:?}");
    }

    /// The upright cylinder of radius 2 and height 10 on the origin. From (0, 0, 5) on its
    /// axis its side is nearest round the circle at height 5, at 2 (its ends are 5 away); x
    /// leaves (2, 0, 5). From (5, 0, 5) its nearest point is (2, 0, 5), at 3. Its own axis
    /// passes through its ends at (0, 0, 0) and (0, 0, 10); z leaves the top one.
    #[test]
    fn a_cylinder_is_nearest_round_a_circle_at_a_point_or_where_its_axis_passes() {
        let mut k = kernel();
        let body = |k: &mut Kernel| create_cylinder(k, p(0.0, 0.0, 0.0), 2.0, 10.0);

        let inside = Centre::Point(p(0.0, 0.0, 5.0));
        let s = close(&mut k, body, inside);
        assert!((s.level - 2.0).abs() <= 1e-6, "{s:?}");
        assert!(!s.is_one_point(), "{s:?}");
        let e = close_then(&mut k, body, inside, &[X]);
        assert!(e.is_one_point(), "{e:?}");
        assert!(near(points(&e.touches)[0], p(2.0, 0.0, 5.0)), "{e:?}");

        let s = close(&mut k, body, Centre::Point(p(5.0, 0.0, 5.0)));
        assert!((s.level - 3.0).abs() <= 1e-6, "{s:?}");
        assert!(s.is_one_point(), "{s:?}");
        assert!(near(points(&s.touches)[0], p(2.0, 0.0, 5.0)), "{s:?}");

        let own = axis(p(0.0, 0.0, 0.0), Z);
        let s = close(&mut k, body, own);
        assert!(s.level.abs() <= 1e-9, "{s:?}");
        let e = close_then(&mut k, body, own, &[Z]);
        assert!(e.is_one_point(), "{e:?}");
        assert!(near(points(&e.touches)[0], p(0.0, 0.0, 10.0)), "{e:?}");
    }

    /// The torus about z (ring 10, tube 2). From the origin, and from its own axis, its inner
    /// equator is nearest, radius 8, at 8. From (20, 0, 0) its point (12, 0, 0) is, at 8. The
    /// line along x through (0, 20, 5), no axis of it, is solved: the tube circle about
    /// (0, 10, 0) in the plane x = 0 is nearest to (y, z) = (20, 5) at
    /// (10, 0) + 2 (10, 5) / sqrt 125, at sqrt 125 - 2; the tube circles of the other planes
    /// through z are farther.
    #[test]
    fn a_torus_is_nearest_round_its_inner_equator_at_a_point_or_as_solved() {
        let mut k = kernel();
        let body = |k: &mut Kernel| create_torus(k, p(0.0, 0.0, 0.0), 10.0, 2.0);
        let ring_of = |s: &Support| {
            s.touches.iter().find_map(|t| match t {
                Touch::Ring { centre, radius, .. } => Some((*centre, *radius)),
                _ => None,
            })
        };
        for centre in [Centre::Point(p(0.0, 0.0, 0.0)), axis(p(0.0, 0.0, 0.0), Z)] {
            let s = close(&mut k, body, centre);
            assert!((s.level - 8.0).abs() <= 1e-6, "{centre:?}: {s:?}");
            let (c, radius) = ring_of(&s).expect("the inner equator");
            assert!(near(c, p(0.0, 0.0, 0.0)) && (radius - 8.0).abs() <= 1e-9);
        }

        let s = close(&mut k, body, Centre::Point(p(20.0, 0.0, 0.0)));
        assert!((s.level - 8.0).abs() <= 1e-6, "{s:?}");
        assert!(s.is_one_point(), "{s:?}");
        assert!(near(points(&s.touches)[0], p(12.0, 0.0, 0.0)), "{s:?}");

        let s = close(&mut k, body, axis(p(0.0, 20.0, 5.0), X));
        let root = 125f64.sqrt();
        assert!((s.level - (root - 2.0)).abs() <= 1e-6, "{s:?}");
        assert!(s.is_one_point(), "{s:?}");
        let want = p(0.0, 10.0 + 20.0 / root, 10.0 / root);
        assert!(points(&s.touches)[0].distance(want) <= 1e-5, "{s:?}");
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
            let e = farthest(&mut k, &mut b, &Scope::default(), centre, TOL).unwrap_err();
            assert_eq!(
                e.kind(),
                crate::error::ErrorKind::InvalidInput,
                "{centre:?}: {e}"
            );
        }
    }

    /// The edge of `b` whose middle is nearest `at`.
    fn edge_at(k: &Kernel, b: &Brep, at: Point3) -> EdgeId {
        let mut best = (f64::INFINITY, b.edge_list()[0]);
        for &e in b.edge_list() {
            let edge = b.edge(e).unwrap();
            let middle = (edge.interval.min() + edge.interval.max()) * 0.5;
            let p = edge.curve.as_ref().unwrap().evaluate_point(k, middle);
            let d = p.unwrap().distance(at);
            if d < best.0 {
                best = (d, e);
            }
        }
        best.1
    }

    /// A scope of `edges` alone.
    fn only(edges: Vec<EdgeId>) -> Scope {
        Scope {
            edges,
            ..Scope::default()
        }
    }

    /// The side of an upright cylinder of radius 2 and height 10 from 10 to 20 degrees, an arc
    /// narrower than the 45 degrees between the points a ring is first tried at. From
    /// (0, 0, 5) its points at z = 5 are nearest, all at 2: the stretch of a circle. The
    /// direction at 15 degrees leaves the point there, inside it, which neither end is.
    #[test]
    fn a_narrow_side_is_nearest_round_its_stretch_of_a_circle() {
        let mut k = kernel();
        let mut b =
            create_partial_cylinder(&mut k, p(0.0, 0.0, 0.0), 2.0, 10.0, 10.0, 20.0).unwrap();
        let side = b
            .face_list()
            .iter()
            .copied()
            .find(|&f| {
                let surface = b.face(f).unwrap().surface.as_ref().unwrap();
                matches!(surface.kind(), SurfaceKind::Cone(_))
            })
            .unwrap();
        let scope = Scope {
            faces: vec![side],
            ..Scope::default()
        };
        let centre = Centre::Point(p(0.0, 0.0, 5.0));
        let s = nearest(&mut k, &mut b, &scope, centre, TOL).unwrap();
        assert!((s.level - 2.0).abs() <= 1e-9, "{}", s.level);
        assert!(
            s.touches.iter().any(|t| matches!(t, Touch::Ring { .. })),
            "{s:?}"
        );
        let (sin, cos) = det::sin_cos(15f64.to_radians());
        let toward = [Vec3::new(cos, sin, 0.0)];
        let e = extreme(
            &mut k,
            &mut b,
            &scope,
            Measure::Nearest(centre),
            &toward,
            TOL,
        )
        .unwrap();
        assert!(e.is_one_point(), "{e:?}");
        assert!(
            near(points(&e.touches)[0], p(2.0 * cos, 2.0 * sin, 5.0)),
            "{e:?}"
        );
        // Along (-2e-7, 0, 1) the arc is highest at 20 degrees, 4e-7 * cos 20 = 0.376e-6 below
        // the ring's centre, not the 0.4e-6 above it that the rest of the circle reaches: a
        // point 0.8e-6 below the centre ties with it.
        let up = Vec3::new(-2e-7, 0.0, 1.0);
        let low = Touch::FacePoint {
            face: side,
            point: p(2.0 * cos, 2.0 * sin, 5.0 - 0.8e-6 + 4e-7 * cos),
        };
        let ring = s
            .touches
            .iter()
            .find(|t| matches!(t, Touch::Ring { .. }))
            .cloned()
            .unwrap();
        let both = super::super::refine(&mut k, &mut b, &[ring, low], up, TOL).unwrap();
        assert!((both.level - (5.0 - 0.3759e-6)).abs() <= 1e-9, "{both:?}");
        assert_eq!(both.touches.len(), 2, "{both:?}");
    }

    /// A flat triangle's long edge, 1000 high and half a thousandth out of upright. From
    /// x = -0.00025 to 0.00025 it crosses the z axis at its middle, its one nearest point, though
    /// both ends are a quarter of a thousandth off. From x = 1 to 1.0005 its top end is
    /// alone farthest from the z axis, at 1.0005.
    #[test]
    fn an_edge_a_little_out_of_parallel_has_one_nearest_and_one_farthest_point() {
        let mut k = kernel();
        let leaning = |k: &mut Kernel, x: f64| {
            let (a, b, c) = (
                p(x, 0.0, 0.0),
                p(x + 0.0005, 0.0, 1000.0),
                p(50.0, 0.0, 500.0),
            );
            let side = |a, b| Curve::from(create_line_segment(a, b).unwrap());
            create_planar_faces(k, &[side(a, b), side(b, c), side(c, a)]).unwrap()
        };
        let z = axis(p(0.0, 0.0, 0.0), Z);

        let mut b = leaning(&mut k, -0.000_25);
        let scope = only(vec![edge_at(&k, &b, p(0.0, 0.0, 500.0))]);
        let s = nearest(&mut k, &mut b, &scope, z, TOL).unwrap();
        assert!(s.is_one_point() && s.level <= TOL, "{s:?}");
        let at = points(&s.touches)[0];
        assert!(at.distance(p(0.0, 0.0, 500.0)) <= 1e-3, "{at:?}");

        let mut b = leaning(&mut k, 1.0);
        let scope = only(vec![edge_at(&k, &b, p(1.0, 0.0, 500.0))]);
        let s = farthest(&mut k, &mut b, &scope, z, TOL).unwrap();
        assert!(s.is_one_point(), "{s:?}");
        assert!((s.level - 1.0005).abs() <= 1e-9, "{}", s.level);
        assert!(near(points(&s.touches)[0], p(1.0005, 0.0, 1000.0)), "{s:?}");
    }

    /// The sphere of radius 5 about the origin, from a point 0.75 of the tolerance along x from
    /// its centre: its distances range over 1.5 of the tolerance, so it does not tie all over.
    /// (-5, 0, 0) is farthest and (5, 0, 0) nearest; the poles of its seam, at 5, are within
    /// the tolerance of both. The other end of x is not, so x leaves the poles.
    #[test]
    fn a_sphere_a_little_off_its_centre_does_not_tie_all_over() {
        let mut k = kernel();
        let body = |k: &mut Kernel| create_sphere(k, p(0.0, 0.0, 0.0), 5.0);
        let at = p(0.75 * TOL, 0.0, 0.0);
        let centre = Centre::Point(at);
        for (s, best) in [
            (far(&mut k, body, centre), p(-5.0, 0.0, 0.0)),
            (close(&mut k, body, centre), p(5.0, 0.0, 0.0)),
        ] {
            assert!(!s.touches.iter().any(Touch::is_continuum), "{s:?}");
            let pts = points(&s.touches);
            assert!(pts.iter().any(|q| near(*q, best)), "{s:?}");
            for q in pts {
                assert!((q.distance(at) - best.distance(at)).abs() <= TOL, "{q:?}");
            }
        }
        let e = far_then(&mut k, body, centre, &[X]);
        assert!(
            points(&e.touches).iter().all(|q| q.x.abs() <= 1e-9),
            "{e:?}"
        );
    }

    /// A face's top may leave out a rise of 1e-6, an edge's none. Over the arc from x to y,
    /// 7 found at x and 3 at y, the flat segment's nearest point is (1/2, 1/2), 1/sqrt 2 from
    /// the origin: an edge reaches no more than 7 sqrt 2 between them, a face 7.000001 sqrt 2.
    #[test]
    fn a_searched_face_is_bounded_with_what_its_tops_leave_out() {
        let mut k = kernel();
        let mut b = create_box(&mut k, p(0.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
        let (e, f) = (b.edge_list()[0], b.face_list()[0]);
        let c = Measured::new(axis(p(0.0, 0.0, 0.0), Z)).unwrap();
        for (part, most) in [(Part::Edge(e), 7.0), (Part::Face(f), 7.000_001)] {
            let sky = Sky {
                part,
                c: &c,
                dirs: vec![X, Y],
                reach: vec![7.0, 3.0],
                mids: BTreeMap::new(),
            };
            let bound = sky.cell(vec![0, 1]).unwrap().bound;
            assert!((bound - most * 2f64.sqrt()).abs() <= 1e-12, "{bound}");
        }
        // So a face's farthest point is refused within 1e-6, and an edge's is not.
        let err = search(&k, &mut b, Part::Face(f), &c, EFF_ZERO_SQRT).unwrap_err();
        assert!(matches!(err, SolidError::InvalidInput { .. }), "{err:?}");
        assert!(search(&k, &mut b, Part::Edge(e), &c, EFF_ZERO_SQRT).is_ok());
    }

    /// The bottom edge of a 10 mm cube along x, from a line along x half the tolerance below
    /// it, and from one that crosses under its middle as far below: the line touches nothing,
    /// and the distance is half the tolerance, not 0.
    #[test]
    fn a_line_within_the_tolerance_of_an_edge_keeps_its_distance() {
        let mut k = kernel();
        let mut b = create_box(&mut k, p(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let scope = only(vec![edge_at(&k, &b, p(5.0, 0.0, 0.0))]);
        let half = TOL * 0.5;
        let s = nearest(&mut k, &mut b, &scope, axis(p(0.0, 0.0, -half), X), TOL).unwrap();
        assert!((s.level - half).abs() <= 1e-12, "{s:?}");
        assert!(s.touches.iter().any(Touch::is_continuum), "{s:?}");
        let s = nearest(&mut k, &mut b, &scope, axis(p(5.0, 0.0, -half), Y), TOL).unwrap();
        assert!((s.level - half).abs() <= 1e-12, "{s:?}");
        assert!(s.is_one_point(), "{s:?}");
        assert!(near(points(&s.touches)[0], p(5.0, 0.0, 0.0)), "{s:?}");
    }

    /// Two bottom edges of a 10 mm cube, along x at y = 0 and at y = 10, and a line that passes
    /// 0.75e-6 under the middle of the first and, rising 0.75e-6 over the 10 mm between them,
    /// 1.5e-6 from the second: the second is within 1e-6 of the first's distance, so both tie,
    /// at the first's.
    #[test]
    fn a_line_that_passes_near_two_edges_ties_at_both() {
        let mut k = kernel();
        let mut b = create_box(&mut k, p(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let scope = only(vec![
            edge_at(&k, &b, p(5.0, 0.0, 0.0)),
            edge_at(&k, &b, p(5.0, 10.0, 0.0)),
        ]);
        let line = axis(p(5.0, 0.0, 0.75e-6), Vec3::new(0.0, 1.0, 0.075e-6));
        let s = nearest(&mut k, &mut b, &scope, line, TOL).unwrap();
        assert!((s.level - 0.75e-6).abs() <= 1e-11, "{s:?}");
        assert_eq!(points(&s.touches).len(), 2, "{s:?}");
    }

    /// Two sides of a flat pentagon beside the z axis, in the plane y = 0.9e-6 z / 105. The lower,
    /// z from 0 to 5, crosses the axis within 0.03e-6 and stays within 0.76e-6 of it: all of it
    /// ties. The upper, z from 100 to 110, leaves it by 1.7e-6 at its ends, so it does not tie
    /// whole, but its foot near z = 105 is 0.9e-6 off and does. There x = 3e-7 (z - 105) and the
    /// squared distance is least at 9e-14 (z - 105) + 7.35e-17 z = 0, z = 104.914.
    #[test]
    fn an_edge_that_does_not_tie_whole_still_ties_at_its_foot() {
        let mut k = kernel();
        let at = |x: f64, z: f64| p(x, 0.9e-6 * z / 105.0, z);
        let corners = [
            at(-0.75e-6, 0.0),
            at(0.75e-6, 5.0),
            at(-1.5e-6, 100.0),
            at(1.5e-6, 110.0),
            at(50.0, 50.0),
        ];
        let sides: Vec<Curve> = (0..5)
            .map(|i| Curve::from(create_line_segment(corners[i], corners[(i + 1) % 5]).unwrap()))
            .collect();
        let mut b = create_planar_faces(&mut k, &sides).unwrap();
        let scope = only(vec![
            edge_at(&k, &b, at(0.0, 2.5)),
            edge_at(&k, &b, at(0.0, 105.0)),
        ]);
        let z = axis(p(0.0, 0.0, 0.0), Z);
        let s = nearest(&mut k, &mut b, &scope, z, TOL).unwrap();
        assert!(s.level <= 0.03e-6, "{s:?}");
        let up = extreme(&mut k, &mut b, &scope, Measure::Nearest(z), &[Z], TOL).unwrap();
        assert!(up.is_one_point(), "{up:?}");
        let top = points(&up.touches)[0];
        assert!((top.z - 104.914).abs() <= 0.01, "{top:?}");
    }

    /// The bottom edge of a 10 mm cube along x, and a line through its middle that leaves it by
    /// 5 * 1.5e-7 = 0.75e-6 at its ends: all of the edge ties, and the least distance is 0, where
    /// they meet, not the 0.75e-6 of the ends.
    #[test]
    fn a_whole_edge_does_not_raise_the_least_distance() {
        let mut k = kernel();
        let mut b = create_box(&mut k, p(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let scope = only(vec![edge_at(&k, &b, p(5.0, 0.0, 0.0))]);
        let line = axis(p(5.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 1.5e-7));
        let s = nearest(&mut k, &mut b, &scope, line, TOL).unwrap();
        assert!(s.level <= 1e-12, "{s:?}");
        assert!(s.touches.iter().any(Touch::is_continuum), "{s:?}");
    }

    /// The sphere of radius 5 about the origin: the line along x half the tolerance past its side
    /// point (0, 5, 0) meets nothing, so that point is nearest, at half the tolerance.
    #[test]
    fn a_line_just_past_a_sphere_is_nearest_beside_it() {
        let mut k = kernel();
        let half = TOL * 0.5;
        let s = close(
            &mut k,
            |k| create_sphere(k, p(0.0, 0.0, 0.0), 5.0),
            axis(p(0.0, 5.0 + half, 0.0), X),
        );
        assert!((s.level - half).abs() <= 1e-9, "{s:?}");
        assert!(s.is_one_point(), "{s:?}");
        assert!(near(points(&s.touches)[0], p(0.0, 5.0, 0.0)), "{s:?}");
    }

    /// A clamped quadratic spline along x at height 1, its 1200 control points 1 mm apart, the
    /// one at 700 lifted to `bump`.
    fn bumped(bump: f64) -> Curve {
        let points: Vec<Point3> = (0..1200)
            .map(|i| p(f64::from(i), 0.0, if i == 700 { bump } else { 1.0 }))
            .collect();
        let knots: Vec<f64> = (0..=1198).map(f64::from).collect();
        let mut multiplicities = vec![1; knots.len()];
        multiplicities[0] = 3;
        multiplicities[1198] = 3;
        Curve::from(
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 2,
                control_points: &points,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &multiplicities,
                knots: &knots,
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })
            .unwrap(),
        )
    }

    /// A rise over 3 of the edge's 1198 spans, narrower than any sampling step, is found where
    /// it starts, and a level edge is proved level. The bump's control point 700 moves the spline over the knots 698 to 701.
    #[test]
    fn a_narrow_rise_is_found_and_a_level_edge_is_proved() {
        let k = kernel();
        let c = Measured::new(axis(p(0.0, 0.0, 0.0), X)).unwrap();
        for (bump, rise) in [(1.0, false), (1.5, true)] {
            let curve = bumped(bump);
            let all = curve.natural_interval();
            let course = Course::of(&k, &curve, &all, &c).unwrap();
            assert!(matches!(course, Course::Pieces(..)));
            let distance = |t: f64| Ok(c.distance(curve.evaluate_point(&k, t)?));
            let up = course
                .rises(&k, 0.0, all.max(), 1.0 + TOL, distance)
                .unwrap();
            let down = course
                .rises(&k, all.max(), 0.0, 1.0 + TOL, distance)
                .unwrap();
            assert_eq!((up.is_some(), down.is_some()), (rise, rise));
            if let (Some(up), Some(down)) = (up, down) {
                // Just past each end of the bump: it starts as a square.
                assert!((698.0..698.01).contains(&up), "{up}");
                assert!((700.99..701.0).contains(&down), "{down}");
            }
        }
    }

    /// A circle of radius 1e8 leaning 9e-7 from square to a line through its centre has distances
    /// that range over 1e8 * 8.1e-13 / 2 = 40e-6: not one within 1e-6. One of radius 12 is.
    #[test]
    fn a_large_leaning_circle_does_not_turn_about_the_line() {
        let c = Measured::new(axis(p(0.0, 0.0, 0.0), Vec3::new(9e-7, 0.0, 1.0))).unwrap();
        assert!(!c.about(p(0.0, 0.0, 0.0), Z, 1e8, TOL));
        assert!(c.about(p(0.0, 0.0, 0.0), Z, 12.0, TOL));
    }

    /// A circle of radius 1.2e6 whose centre is 4.9e-7 off a line leaning 9e-7: the offset alone
    /// ranges over 0.98e-6 and the lean alone over 1.2e6 * 8.1e-13 / 2 = 0.49e-6, each within
    /// 1e-6, but nothing keeps the two from adding up. Without the offset the lean is within it,
    /// and for a radius of 12 the offset is.
    #[test]
    fn an_offset_and_a_lean_count_together() {
        let lean = Vec3::new(9e-7, 0.0, 1.0);
        let off = Measured::new(axis(p(4.9e-7, 0.0, 0.0), lean)).unwrap();
        assert!(!off.about(p(0.0, 0.0, 0.0), Z, 1.2e6, TOL));
        assert!(off.about(p(0.0, 0.0, 0.0), Z, 12.0, TOL));
        let through = Measured::new(axis(p(0.0, 0.0, 0.0), lean)).unwrap();
        assert!(through.about(p(0.0, 0.0, 0.0), Z, 1.2e6, TOL));
        // About its own axis a circle is one distance, however large.
        let own = Measured::new(axis(p(0.0, 0.0, 0.0), Z)).unwrap();
        assert!(own.about(p(0.0, 0.0, 3.0), Z, 1e9, TOL));
    }

    /// A distance that rises as a parabola to 1 + 1e-4 at 1/3 of the way and is above 1 only over
    /// 2e-7 of it, less than a millionth: it is above the bound 1 + 1e-6, so never called level,
    /// though a margin of a thousandth would take it in.
    #[test]
    fn a_rise_between_the_last_samples_is_never_called_level() {
        let k = kernel();
        // y(t) = 1 + h - h ((t - m) / w)^2, over [lo, hi] the quadratic Bezier with the controls
        // y(lo), y(lo) + y'(lo) (hi - lo) / 2 and y(hi).
        let (m, w, h) = (1.0 / 3.0, 1e-7, 1e-4);
        let a = h / (w * w);
        let at = |t: f64| 1.0 + h - a * (t - m) * (t - m);
        // (its ends and its middle, m + 1.5e-7, are all below 1)
        let (lo, hi) = (m - 2e-7, m + 5e-7);
        let slope = -2.0 * a * (lo - m);
        let controls = [at(lo), at(lo) + slope * (hi - lo) * 0.5, at(hi)];
        let piece = |over, ys: [f64; 3]| Piece {
            over,
            controls: ys.iter().map(|y| (Vec3::new(0.0, *y, 0.0), 1.0)).collect(),
        };
        let course = Course::Pieces(
            vec![
                piece(Extent1d::from_min_max(0.0, lo), [at(lo); 3]),
                piece(Extent1d::from_min_max(lo, hi), controls),
                piece(Extent1d::from_min_max(hi, 1.0), [at(hi); 3]),
            ],
            1e-15,
        );
        let distance = |t: f64| Ok(if t > lo && t < hi { at(t) } else { at(lo) });
        for (from, to) in [(0.0, 1.0), (1.0, 0.0)] {
            let up = course.rises(&k, from, to, 1.0 + TOL, distance).unwrap();
            assert!(up.is_some_and(|t| (t - m).abs() <= w), "{up:?}");
        }
    }

    /// Reading an edge's pieces, and proving them level, stop where the kernel is told to.
    #[test]
    fn reading_an_edges_pieces_can_be_cancelled() {
        let mut k = kernel();
        let c = Measured::new(axis(p(0.0, 0.0, 0.0), X)).unwrap();
        let curve = bumped(1.0);
        let all = curve.natural_interval();
        let course = Course::of(&k, &curve, &all, &c).unwrap();
        let token = crate::kernel::CancelToken::new();
        token.cancel();
        k.cancel = Some(token);
        let stopped = Course::of(&k, &curve, &all, &c).err().unwrap();
        assert!(stopped.is_cancelled(), "{stopped:?}");
        // Nor is a level edge proved: each piece is within the bound at once.
        let stopped = course
            .rises(&k, 0.0, all.max(), 1.0 + TOL, |_| Ok(1.0))
            .unwrap_err();
        assert!(stopped.is_cancelled(), "{stopped:?}");
    }

    /// The distance 1 + t passes 1.5 at t = 0.5, just where the first cut is: the piece before it
    /// ends at the bound and the rise is found at the start of the next.
    #[test]
    fn a_rise_that_starts_where_a_piece_ends_is_found() {
        let k = kernel();
        let course = Course::Pieces(
            vec![Piece {
                over: Extent1d::from_min_max(0.0, 1.0),
                controls: vec![(X, 1.0), (X * 2.0, 1.0)],
            }],
            1e-15,
        );
        let up = course.rises(&k, 0.0, 1.0, 1.5, |t| Ok(1.0 + t)).unwrap();
        assert!(up.is_some_and(|t| t > 0.5 && t <= 0.5 + 2e-6), "{up:?}");
        let falling = Course::Pieces(
            vec![Piece {
                over: Extent1d::from_min_max(0.0, 1.0),
                controls: vec![(X * 2.0, 1.0), (X, 1.0)],
            }],
            1e-15,
        );
        let down = falling.rises(&k, 1.0, 0.0, 1.5, |t| Ok(2.0 - t)).unwrap();
        assert!(
            down.is_some_and(|t| (0.5 - 2e-6..0.5).contains(&t)),
            "{down:?}"
        );
    }

    /// A flat face in y = 0 with one side a parabola from (0, 0, 1.5e-6) to (10, 0, 1.5e-6), its
    /// middle at (0 + 2 * 0 + 1.5e-6 * 2) / 4 = 0.75e-6, and a corner on the x axis. The corner is
    /// nearest, at 0, so what is within 1e-6 ties: the middle of the parabola, not its ends.
    #[test]
    fn a_whole_edge_is_held_to_the_nearest_place_of_all() {
        let mut k = kernel();
        let rise = 1.5e-6;
        let arc = Curve::from(
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 2,
                control_points: &[p(0.0, 0.0, rise), p(5.0, 0.0, 0.0), p(10.0, 0.0, rise)],
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[3, 3],
                knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })
            .unwrap(),
        );
        let side = |a, b| Curve::from(create_line_segment(a, b).unwrap());
        let (corner, low) = (p(20.0, 0.0, 0.0), p(10.0, 0.0, -5.0));
        let sides = [
            arc,
            side(p(10.0, 0.0, rise), corner),
            side(corner, low),
            side(low, p(0.0, 0.0, rise)),
        ];
        let mut b = create_planar_faces(&mut k, &sides).unwrap();
        let spline = edge_at(&k, &b, p(5.0, 0.0, rise / 2.0));
        let line = axis(p(0.0, 0.0, 0.0), X);
        // By itself the parabola is one place: it rises by 0.75e-6.
        let alone = nearest(&mut k, &mut b, &only(vec![spline]), line, TOL).unwrap();
        assert!(
            alone.touches.contains(&Touch::Edge { edge: spline }),
            "{alone:?}"
        );
        let scope = only(vec![spline, edge_at(&k, &b, p(15.0, 0.0, -2.5))]);
        let s = nearest(&mut k, &mut b, &scope, line, TOL).unwrap();
        assert!(s.level <= 1e-12, "{s:?}");
        assert!(!s.touches.iter().any(Touch::is_continuum), "{s:?}");
        let mut xs: Vec<f64> = points(&s.touches).iter().map(|q| q.x).collect();
        xs.sort_by(f64::total_cmp);
        assert!(
            xs.len() == 2 && (xs[0] - 5.0).abs() <= 3.0 && near(p(xs[1], 0.0, 0.0), corner),
            "{s:?}"
        );
    }

    /// A stretch whose only rise is at its very end is not level, and one cut off before it is.
    #[test]
    fn a_rise_at_the_end_of_a_stretch_counts() {
        let k = kernel();
        let course = Course::Pieces(
            vec![Piece {
                over: Extent1d::from_min_max(0.0, 1.0),
                controls: vec![(X, 1.0), (X * 2.0, 1.0)],
            }],
            1e-15,
        );
        let distance = |t: f64| Ok(1.0 + t);
        let end = course.rises(&k, 0.0, 0.5, 1.5 - 1e-9, distance).unwrap();
        assert!(end.is_some_and(|t| (t - 0.5).abs() <= 1e-9), "{end:?}");
        assert_eq!(
            course.rises(&k, 0.0, 0.5, 1.5 + 1e-9, distance).unwrap(),
            None
        );
    }

    /// A course with nothing but samples proves nothing: no rise found is no answer.
    #[test]
    fn a_stretch_only_sampled_is_left_unsettled() {
        let k = kernel();
        let e = Course::Sampled
            .rises(&k, 0.0, 1.0, 2.0, |_| Ok(1.0))
            .unwrap_err();
        assert!(format!("{e:?}").contains("ExtremeUnsettled"), "{e:?}");
        let at = Course::Sampled.rises(&k, 0.0, 1.0, 2.0, |t| Ok(if t > 0.6 { 3.0 } else { 1.0 }));
        assert!((at.unwrap().unwrap() - 0.6).abs() <= 2e-6);
    }

    /// The torus of radii 10 and 2 about z, from a line through its centre leaning 9e-7 from z:
    /// its outer equator is farthest, named in the torus's own plane. Along the line's own
    /// direction the equator's heights range over 2 * 12 * 9e-7 = 21.6e-6, more than the
    /// tolerance: only its point toward +x is highest, at height 12 * 9e-7.
    #[test]
    fn a_ring_is_named_in_its_own_plane_and_kept_only_where_it_is_level() {
        let mut k = kernel();
        let body = |k: &mut Kernel| create_torus(k, p(0.0, 0.0, 0.0), 10.0, 2.0);
        let lean = Vec3::new(9e-7, 0.0, 1.0);
        let centre = axis(p(0.0, 0.0, 0.0), lean);
        for (s, radius) in [
            (far(&mut k, body, centre), 12.0),
            (close(&mut k, body, centre), 8.0),
        ] {
            let ring = s.touches.iter().find_map(|t| match t {
                Touch::Ring {
                    axis, radius: r, ..
                } => Some((*axis, *r)),
                _ => None,
            });
            let (way, r) = ring.expect("a ring");
            assert!(way.cross(Z).length() <= 1e-12, "{way:?}");
            assert!((r - radius).abs() <= 1e-9, "{r}");
        }
        let e = far_then(&mut k, body, centre, &[lean]);
        assert!(!e.touches.iter().any(Touch::is_continuum), "{e:?}");
        for q in points(&e.touches) {
            assert!(q.dot(lean) >= 12.0 * 9e-7 - TOL - 1e-12, "{q:?}");
        }
        let straight = far_then(&mut k, body, axis(p(0.0, 0.0, 0.0), Z), &[Z]);
        assert!(
            straight.touches.iter().any(Touch::is_continuum),
            "{straight:?}"
        );
    }

    /// Two bottom edges of a 10 mm cube, along x at y = 0 and at y = 10. The line through
    /// (0, 0, 0) and (5, 10, 0) meets the first at its end and the second in its middle: it
    /// touches both, so both tie.
    #[test]
    fn a_line_that_meets_two_edges_ties_at_both() {
        let mut k = kernel();
        let mut b = create_box(&mut k, p(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let scope = only(vec![
            edge_at(&k, &b, p(5.0, 0.0, 0.0)),
            edge_at(&k, &b, p(5.0, 10.0, 0.0)),
        ]);
        let line = axis(p(0.0, 0.0, 0.0), Vec3::new(5.0, 10.0, 0.0));
        let s = nearest(&mut k, &mut b, &scope, line, TOL).unwrap();
        let pts = points(&s.touches);
        assert_eq!(pts.len(), 2, "{s:?}");
        for q in [p(0.0, 0.0, 0.0), p(5.0, 10.0, 0.0)] {
            assert!(pts.iter().any(|r| near(*r, q)), "{pts:?}");
        }
    }

    /// The rim of a flat ellipse with half axes 20 and 5 about the origin, its long axis turned
    /// 17 degrees from x. From its centre, and from the upright line through it, both ends of
    /// its short axis are nearest, at 5, and both ends of its long axis farthest, at 20.
    #[test]
    fn an_ellipse_is_nearest_and_farthest_at_both_ends_of_an_axis() {
        let mut k = kernel();
        let (sin, cos) = det::sin_cos(17f64.to_radians());
        let (long, short) = (Vec3::new(cos, sin, 0.0), Vec3::new(-sin, cos, 0.0));
        let o = p(0.0, 0.0, 0.0);
        let frame = Axis2Placement::new(o, long, short);
        let rim = Ellipse::create_canonical(&k, &frame, 20.0, 5.0, None, None).unwrap();
        let mut b = create_planar_faces(&mut k, &[Curve::from(rim)]).unwrap();
        let scope = only(b.edge_list().to_vec());
        let both = |s: &Support, level: f64, at: Vec3| {
            assert!((s.level - level).abs() <= 1e-6, "{s:?}");
            let pts = points(&s.touches);
            assert_eq!(pts.len(), 2, "{s:?}");
            for q in [o + at * level, o - at * level] {
                assert!(pts.iter().any(|r| r.distance(q) <= 1e-4), "{pts:?}");
            }
        };
        for centre in [Centre::Point(o), axis(o, Z)] {
            let s = nearest(&mut k, &mut b, &scope, centre, TOL).unwrap();
            both(&s, 5.0, short);
            let s = farthest(&mut k, &mut b, &scope, centre, TOL).unwrap();
            both(&s, 20.0, long);
        }
    }

    /// A flat disc of radius 3 whose rim is stored as a spline, as an imported circle may be:
    /// from its own axis all of the rim is at 3, nearest and farthest.
    #[test]
    fn a_spline_circle_is_at_one_distance_from_its_own_axis() {
        let mut k = kernel();
        let rim = Curve::from(create_circle(p(0.0, 0.0, 0.0), 3.0).unwrap());
        assert!(matches!(rim.kind(), CurveKind::BSpline(_)));
        let mut b = create_planar_faces(&mut k, &[rim]).unwrap();
        let scope = only(b.edge_list().to_vec());
        let z = axis(p(0.0, 0.0, 0.0), Z);
        for s in [
            farthest(&mut k, &mut b, &scope, z, TOL).unwrap(),
            nearest(&mut k, &mut b, &scope, z, TOL).unwrap(),
        ] {
            assert!((s.level - 3.0).abs() <= 1e-9, "{s:?}");
            assert!(
                s.touches.iter().any(|t| matches!(t, Touch::Edge { .. })),
                "{s:?}"
            );
        }
    }

    /// A line's direction may be of any length: one of 1e160, whose squared length is past the
    /// largest number, measures from the same line as a unit one.
    #[test]
    fn a_very_long_axis_direction_is_the_same_line() {
        let mut k = kernel();
        let body = |k: &mut Kernel| create_box(k, p(0.0, 0.0, 0.0), 10.0, 20.0, 30.0);
        let unit = far(&mut k, body, axis(p(0.0, 0.0, 0.0), X));
        let long = far(&mut k, body, axis(p(0.0, 0.0, 0.0), X * 1e160));
        assert!((unit.level - 1300f64.sqrt()).abs() <= 1e-9, "{unit:?}");
        assert_eq!(long, unit);
    }
}
