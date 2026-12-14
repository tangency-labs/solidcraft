//! Where a body reaches farthest along a direction: its top along the direction, proved by the
//! faces' and edges' tight boxes, and the parts of the body that reach it, each with the points
//! where it does. The question an extremum point asks (SolidCraft's Extremum tool): the result
//! names every place the top is reached, so a caller can tell one point from a tie.
//!
//! [`support`] turns the body (the caller's copy) rigidly so the direction becomes +z. Then the
//! top is the greatest z of the tight boxes of its faces, edges and vertices
//! ([`crate::query::face::p3::calculate_tight_bounding_box`],
//! [`crate::query::edge::calculate_tight_bounding_box`]), the certified bound the body's tight
//! box already proves. A part reaches the top when its own box does, within the caller's
//! tolerance. Where it reaches it:
//! - a vertex is its own point;
//! - an edge at the points its tight box takes its top from ([`Curve::top_candidates`]: its ends,
//!   the knots where its tangent breaks, the points where its tangent is level), or the whole
//!   edge when its box has no height;
//! - a face the whole face when its box has no height; else at its boundary (its edges and
//!   vertices) or inside it: a sphere's top point, a torus's top point or its top ring (its axis
//!   along the direction), a cone's apex, and on any other surface the points the surface's
//!   directed maximising solve finds there. A plane and a cylinder have no top inside a face
//!   that is not on its boundary: a level line of a cylinder, a cone or a plane inside a face
//!   ends on the face's boundary, where its edges reach the top too.
//!
//! The top is accepted only when the points found reach it, and every face and edge that
//! reaches it holds one of them (on it, or on its boundary): else where the top is reached is
//! left unsettled and the query refuses ([`QueryFailure::ExtremeUnsettled`]), never naming a
//! point the box does not prove is the top.
//!
//! Known limit: on a surface that is none of the analytic kinds above, two equal peaks inside
//! one face are told apart only by the surface solve, which may return one of them (#20438).
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`support`], [`Support`], [`Touch`] | (none) |
//!
//! Deviations: no upstream counterpart.

use crate::curve::curve::Curve;
use crate::error::query::QueryFailure;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::math::{det, Point2, Point3, Transform, Vec3, EFF_ZERO_SQRT};
use crate::query::api_queries::face_parameters_at_point;
use crate::surface::surface::p4::global_point_solve_starts;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::mirror::transform_matrix;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{Brep, EdgeId, FaceId, VertexId};
use crate::{Kernel, Result, SolidError};

/// The operation name of [`support`]'s refusals.
const OP: &str = "query::extreme";

/// How many points of a level ring are tried for lying in its face.
const RING_TRIES: u32 = 8;

/// A part of the body that reaches its top along the direction, and where.
#[derive(Clone, Debug, PartialEq)]
pub enum Touch {
    /// A vertex at the top.
    Vertex {
        /// The vertex.
        vertex: VertexId,
        /// Its point.
        point: Point3,
    },
    /// A point inside an edge at the top.
    EdgePoint {
        /// The edge.
        edge: EdgeId,
        /// The point.
        point: Point3,
    },
    /// A whole edge at the top: its tight box has no height along the direction.
    Edge {
        /// The edge.
        edge: EdgeId,
    },
    /// A point inside a face at the top.
    FacePoint {
        /// The face.
        face: FaceId,
        /// The point.
        point: Point3,
    },
    /// A whole face at the top: its tight box has no height along the direction.
    Face {
        /// The face.
        face: FaceId,
    },
    /// The top ring of a torus face whose axis runs along the direction, or the part of it
    /// inside the face.
    Ring {
        /// The face.
        face: FaceId,
        /// The ring's centre.
        centre: Point3,
        /// The ring's axis: the direction.
        axis: Vec3,
        /// The ring's radius.
        radius: f64,
    },
}

impl Touch {
    /// Whether this is a part of the body at the top (a whole edge, face or ring) rather than
    /// one point.
    #[must_use]
    pub const fn is_continuum(&self) -> bool {
        matches!(
            self,
            Touch::Edge { .. } | Touch::Face { .. } | Touch::Ring { .. }
        )
    }

    /// The point, for a touch at one point.
    #[must_use]
    pub const fn point(&self) -> Option<Point3> {
        match self {
            Touch::Vertex { point, .. }
            | Touch::EdgePoint { point, .. }
            | Touch::FacePoint { point, .. } => Some(*point),
            Touch::Edge { .. } | Touch::Face { .. } | Touch::Ring { .. } => None,
        }
    }
}

/// Where a body reaches farthest along a direction ([`support`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Support {
    /// The body's top along the unit direction: the greatest `p . direction` of its points, as
    /// its tight box proves it.
    pub level: f64,
    /// Every part of the body that reaches `level`, within the tolerance asked for: the
    /// vertices first, then the edges, then the faces, each in the body's order. A point is
    /// named once, by the lowest kind of part it lies on.
    pub touches: Vec<Touch>,
}

impl Support {
    /// Whether the top is reached at exactly one point.
    #[must_use]
    pub fn is_one_point(&self) -> bool {
        !self.touches.iter().any(Touch::is_continuum)
            && self.touches.iter().filter_map(Touch::point).count() == 1
    }
}

/// Where `b` reaches farthest along `direction`, and which of its parts reach it within `tol`
/// (module notes). `b` is the caller's copy: it is turned rigidly so `direction` becomes +z
/// and left turned; the points returned are in the frame `b` was given in, and the ids are
/// `b`'s.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a direction of no length or not finite, or a tolerance
/// that is not finite and positive; [`QueryFailure::ExtremeUnsettled`] where the points found
/// do not reach the proved top, or a face or edge that reaches it holds none of them; those
/// of the transform, the tight boxes, the curve and surface solves and the face
/// classification.
pub fn support(k: &mut Kernel, b: &mut Brep, direction: Vec3, tol: f64) -> Result<Support> {
    if !(tol.is_finite() && tol > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "the tolerance must be finite and positive",
        ));
    }
    if !finite3(direction) {
        return Err(SolidError::invalid_input(OP, "the direction is not finite"));
    }
    let up = direction
        .unitize()
        .map_err(|_| SolidError::invalid_input(OP, "the direction has no length"))?;
    let to_up = frame_up(up)?;
    let back = to_up.inverse()?;
    transform_matrix(k, b, &to_up.m, true)?;
    b.refresh_cached_topology();
    let k = &*k;

    // The tops and bottoms of the parts, in the turned frame.
    let faces: Vec<(FaceId, Extent3d)> = b
        .face_list()
        .iter()
        .map(|&f| {
            Ok((
                f,
                crate::query::face::p3::calculate_tight_bounding_box(k, &*b, f)?,
            ))
        })
        .collect::<Result<_>>()?;
    let edges: Vec<(EdgeId, Extent3d)> = b
        .edge_list()
        .iter()
        .filter_map(
            |&e| match crate::query::edge::calculate_tight_bounding_box(k, b, e) {
                Ok(Some(x)) => Some(Ok((e, x))),
                Ok(None) => None,
                Err(err) => Some(Err(err)),
            },
        )
        .collect::<Result<_>>()?;
    let vertices: Vec<(VertexId, Point3)> = b
        .vertex_list()
        .iter()
        .map(|&v| Ok((v, b.vertex(v)?.point)))
        .collect::<Result<_>>()?;
    let level = faces
        .iter()
        .map(|(_, x)| x.max().z)
        .chain(edges.iter().map(|(_, x)| x.max().z))
        .chain(vertices.iter().map(|(_, p)| p.z))
        .filter(|z| z.is_finite())
        .fold(f64::NEG_INFINITY, f64::max);
    if !level.is_finite() {
        return Err(SolidError::query(OP, QueryFailure::ExtremeUnsettled));
    }
    let at_top = |z: f64| z >= level - tol;
    let flat = |x: &Extent3d| x.max().z - x.min().z <= tol;

    let mut found = Found {
        touches: Vec::new(),
        tol,
    };
    for &(v, p) in &vertices {
        if at_top(p.z) {
            found.point(Touch::Vertex {
                vertex: v,
                point: p,
            });
        }
    }
    let mut edges_at_top: Vec<EdgeId> = Vec::new();
    for &(e, x) in &edges {
        if !at_top(x.max().z) {
            continue;
        }
        edges_at_top.push(e);
        if flat(&x) {
            found.touches.push(Touch::Edge { edge: e });
            continue;
        }
        let edge = b.edge(e)?;
        let Some(curve) = edge.curve.as_ref() else {
            continue;
        };
        for p in Curve::top_candidates(curve, k, &edge.interval)? {
            if finite3(p) && at_top(p.z) {
                found.point(Touch::EdgePoint { edge: e, point: p });
            }
        }
        if !found.explains_edge(b, e)? {
            return Err(SolidError::query(OP, QueryFailure::ExtremeUnsettled));
        }
    }
    for &(f, x) in &faces {
        if !at_top(x.max().z) {
            continue;
        }
        if flat(&x) {
            found.touches.push(Touch::Face { face: f });
            continue;
        }
        let face = b.face(f)?;
        let zone = face.tolerance.max(EFF_ZERO_SQRT);
        let Some(surface) = face.surface.clone() else {
            continue;
        };
        let uv_domain = face.uv_domain;
        for inside in inside_tops(k, &surface, &uv_domain)? {
            match inside {
                Inside::Point(p) if finite3(p) && at_top(p.z) => {
                    if face_parameters_at_point(k, b, f, p, zone)?.is_some() {
                        found.point(Touch::FacePoint { face: f, point: p });
                    }
                }
                Inside::Ring { centre, radius } if at_top(centre.z) => {
                    if ring_meets_face(k, b, f, centre, radius, zone)? {
                        found.touches.push(Touch::Ring {
                            face: f,
                            centre,
                            axis: Vec3::new(0.0, 0.0, 1.0),
                            radius,
                        });
                    }
                }
                Inside::Point(_) | Inside::Ring { .. } => {}
            }
        }
        if !found.explains_face(b, f, &edges_at_top)? {
            return Err(SolidError::query(OP, QueryFailure::ExtremeUnsettled));
        }
    }
    // A point that reaches the top must be found: the parts at the top hold one, so the top is
    // reached.
    let reached = found
        .touches
        .iter()
        .any(|t| t.point().is_some() || t.is_continuum());
    if !reached {
        return Err(SolidError::query(OP, QueryFailure::ExtremeUnsettled));
    }
    let touches = found
        .touches
        .into_iter()
        .map(|t| placed(&back, t))
        .collect();
    Ok(Support { level, touches })
}

/// The rigid map that turns the unit `up` into +z, about the origin: a point's z after it is
/// `p . up`.
fn frame_up(up: Vec3) -> Result<Transform> {
    // A unit vector square to `up`: across the axis `up` is least along.
    let across = if up.x.abs() <= up.y.abs() && up.x.abs() <= up.z.abs() {
        Vec3::new(1.0, 0.0, 0.0)
    } else if up.y.abs() <= up.z.abs() {
        Vec3::new(0.0, 1.0, 0.0)
    } else {
        Vec3::new(0.0, 0.0, 1.0)
    };
    let x = up.cross(across);
    let y = up.cross(x);
    // `into_plane_frame`'s normal is `unit(x) × y`, which is `up`.
    Transform::into_plane_frame(Vec3::ZERO, x, y)
}

/// `t` taken back from the turned frame by `back`.
fn placed(back: &Transform, t: Touch) -> Touch {
    let point = |p: Point3| back.transform_point(p);
    match t {
        Touch::Vertex { vertex, point: p } => Touch::Vertex {
            vertex,
            point: point(p),
        },
        Touch::EdgePoint { edge, point: p } => Touch::EdgePoint {
            edge,
            point: point(p),
        },
        Touch::FacePoint { face, point: p } => Touch::FacePoint {
            face,
            point: point(p),
        },
        Touch::Ring {
            face,
            centre,
            axis,
            radius,
        } => {
            let c = point(centre);
            Touch::Ring {
                face,
                centre: c,
                axis: point(centre + axis) - c,
                radius,
            }
        }
        whole @ (Touch::Edge { .. } | Touch::Face { .. }) => whole,
    }
}

/// Whether every coordinate of `p` is finite.
fn finite3(p: Point3) -> bool {
    p.x.is_finite() && p.y.is_finite() && p.z.is_finite()
}

/// The touches found so far, and the tolerance two points are one within.
struct Found {
    touches: Vec<Touch>,
    tol: f64,
}

impl Found {
    /// Adds a touch at one point, unless a touch already names that point.
    fn point(&mut self, t: Touch) {
        let Some(p) = t.point() else { return };
        let seen = self
            .touches
            .iter()
            .filter_map(Touch::point)
            .any(|q| q.distance(p) <= self.tol);
        if !seen {
            self.touches.push(t);
        }
    }

    /// Whether edge `e`, which reaches the top, holds a touch: one of its points, or one of its
    /// vertices.
    fn explains_edge(&self, b: &Brep, e: EdgeId) -> Result<bool> {
        let ends = b.edge(e)?.vertices;
        let ends: Vec<Point3> = ends
            .iter()
            .map(|&v| Ok(b.vertex(v)?.point))
            .collect::<Result<_>>()?;
        Ok(self.touches.iter().any(|t| match t {
            Touch::EdgePoint { edge, .. } | Touch::Edge { edge } => *edge == e,
            Touch::Vertex { point, .. } => ends.iter().any(|q| q.distance(*point) <= self.tol),
            _ => false,
        }))
    }

    /// Whether face `f`, which reaches the top, holds a touch: inside it, or on one of its edges
    /// that reach the top (`edges_at_top`, each of which holds one).
    fn explains_face(&self, b: &Brep, f: FaceId, edges_at_top: &[EdgeId]) -> Result<bool> {
        let inside = self.touches.iter().any(|t| match t {
            Touch::FacePoint { face, .. } | Touch::Face { face } | Touch::Ring { face, .. } => {
                *face == f
            }
            _ => false,
        });
        if inside {
            return Ok(true);
        }
        Ok(face_edges(b, f)?.iter().any(|e| edges_at_top.contains(e)))
    }
}

/// A place inside a face's surface that may be its top: a point, or a level ring.
enum Inside {
    Point(Point3),
    Ring { centre: Point3, radius: f64 },
}

/// The places inside `surface` over `uv_domain` that may be its top along +z (module notes):
/// none for a plane or a cylinder, a cone's apex, a sphere's top, a torus's top point or top
/// ring, and the points of the surface's directed maximising solve for any other surface.
fn inside_tops(k: &Kernel, surface: &Surface, uv_domain: &Extent2d) -> Result<Vec<Inside>> {
    let up = Vec3::new(0.0, 0.0, 1.0);
    match surface.kind() {
        SurfaceKind::Plane(_) => Ok(Vec::new()),
        SurfaceKind::Cone(cone) => {
            let apex = cone.apex(k)?;
            Ok(if apex.is_cylinder {
                Vec::new()
            } else {
                vec![Inside::Point(apex.point)]
            })
        }
        SurfaceKind::Sphere(s) => Ok(vec![Inside::Point(
            s.base.position.origin() + up * s.radius,
        )]),
        SurfaceKind::Torus(t) if t.major_radius >= t.minor_radius => {
            let centre = t.base.position.origin();
            let axis = t.base.position.z_axis();
            let across = up - axis * up.dot(axis);
            let reach = across.length();
            if reach <= EFF_ZERO_SQRT {
                // The axis runs along +z: the top is the ring at the tube's top.
                Ok(vec![Inside::Ring {
                    centre: centre + up * t.minor_radius,
                    radius: t.major_radius,
                }])
            } else {
                Ok(vec![Inside::Point(
                    centre + across * (t.major_radius / reach) + up * t.minor_radius,
                )])
            }
        }
        _ => {
            let starts = global_point_solve_starts(
                k,
                surface,
                uv_domain,
                SolverOperation::Signed3dDirectedMaximize,
                up,
                EFF_ZERO_SQRT,
                SolutionRequested::All,
            )?;
            starts
                .iter()
                .map(|s| {
                    let uv = Point2::new(s.param(0)?, s.param(1)?);
                    Ok(Inside::Point(surface.evaluate_point(k, uv)?))
                })
                .collect()
        }
    }
}

/// Whether the level ring about `centre` of `radius` (square to +z) lies in face `f` anywhere:
/// any of [`RING_TRIES`] points spread round it does.
fn ring_meets_face(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    centre: Point3,
    radius: f64,
    zone: f64,
) -> Result<bool> {
    let step = std::f64::consts::TAU / f64::from(RING_TRIES);
    for i in 0..RING_TRIES {
        let angle = step * f64::from(i);
        let p = centre + Vec3::new(det::cos(angle), det::sin(angle), 0.0) * radius;
        if face_parameters_at_point(k, b, f, p, zone)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::kernel::UpstreamFixes;
    use crate::primitive::api_primitives::{
        create_box, create_cylinder, create_sphere, create_torus,
    };

    const TOL: f64 = 1e-6;

    fn kernel() -> Kernel {
        Kernel {
            fixes: UpstreamFixes::all(),
            ..Kernel::default()
        }
    }

    fn p(x: f64, y: f64, z: f64) -> Point3 {
        Point3::new(x, y, z)
    }

    /// The touches' points, and whether any touch is a whole edge, face or ring.
    fn points(s: &Support) -> (Vec<Point3>, bool) {
        (
            s.touches.iter().filter_map(Touch::point).collect(),
            s.touches.iter().any(Touch::is_continuum),
        )
    }

    /// [`support`] of a body `make` builds afresh, along `d`.
    fn top(
        k: &mut Kernel,
        make: impl Fn(&mut Kernel) -> Result<Brep>,
        d: Vec3,
        tol: f64,
    ) -> Result<Support> {
        let mut b = make(k).unwrap();
        support(k, &mut b, d, tol)
    }

    fn near(a: Point3, b: Point3) -> bool {
        a.distance(b) <= 1e-6
    }

    /// A 10 x 20 x 30 box from the origin. Along the diagonal (1, 1, 1) its far corner is its
    /// one top, at level (10 + 20 + 30) / sqrt 3. Along (1, 1, 0) its top is the whole upright
    /// edge at x = 10, y = 20, level 30 / sqrt 2. Along z its top is the whole top face, at 30.
    #[test]
    fn a_box_reaches_its_top_at_a_corner_an_edge_or_a_face() {
        let mut k = kernel();
        let body = |k: &mut Kernel| create_box(k, p(0.0, 0.0, 0.0), 10.0, 20.0, 30.0);

        let s = top(&mut k, body, Vec3::new(1.0, 1.0, 1.0), TOL).unwrap();
        assert!((s.level - 60.0 / 3f64.sqrt()).abs() <= 1e-9, "{}", s.level);
        assert!(s.is_one_point(), "{s:?}");
        let (pts, _) = points(&s);
        assert!(near(pts[0], p(10.0, 20.0, 30.0)), "{pts:?}");

        let s = top(&mut k, body, Vec3::new(1.0, 1.0, 0.0), TOL).unwrap();
        assert!((s.level - 30.0 / 2f64.sqrt()).abs() <= 1e-9, "{}", s.level);
        assert!(!s.is_one_point());
        let (pts, whole) = points(&s);
        assert!(whole, "{s:?}");
        assert!(
            pts.iter().any(|q| near(*q, p(10.0, 20.0, 0.0)))
                && pts.iter().any(|q| near(*q, p(10.0, 20.0, 30.0))),
            "{pts:?}"
        );
        assert_eq!(
            s.touches
                .iter()
                .filter(|t| matches!(t, Touch::Edge { .. }))
                .count(),
            1,
            "{s:?}"
        );

        let s = top(&mut k, body, Vec3::new(0.0, 0.0, 1.0), TOL).unwrap();
        assert!((s.level - 30.0).abs() <= 1e-9, "{}", s.level);
        assert_eq!(
            s.touches
                .iter()
                .filter(|t| matches!(t, Touch::Face { .. }))
                .count(),
            1,
            "{s:?}"
        );
        assert_eq!(points(&s).0.len(), 4, "{s:?}");
    }

    /// A sphere of radius 5 about (1, 2, 3) reaches its top along a unit d at c + 5 d, level
    /// c . d + 5, at that one point; down, at (1, 2, -2), level -2 along -z.
    #[test]
    fn a_sphere_reaches_its_top_at_one_point() {
        let mut k = kernel();
        let body = |k: &mut Kernel| create_sphere(k, p(1.0, 2.0, 3.0), 5.0);
        let d = Vec3::new(0.0, 1.0, 1.0) * (1.0 / 2f64.sqrt());
        let s = top(&mut k, body, d, TOL).unwrap();
        assert!(
            (s.level - (5.0 / 2f64.sqrt() + 5.0)).abs() <= 1e-6,
            "{}",
            s.level
        );
        assert!(s.is_one_point(), "{s:?}");
        assert!(near(points(&s).0[0], p(1.0, 2.0, 3.0) + d * 5.0), "{s:?}");

        let s = top(&mut k, body, Vec3::new(0.0, 0.0, -1.0), TOL).unwrap();
        assert!((s.level - 2.0).abs() <= 1e-6, "{}", s.level);
        assert!(s.is_one_point(), "{s:?}");
        assert!(near(points(&s).0[0], p(1.0, 2.0, -2.0)), "{s:?}");
    }

    /// An upright cylinder of radius 2 and height 10 on the origin. Along x its top is its
    /// whole side line at x = 2, y = 0 (level 2), from (2, 0, 0) to (2, 0, 10); along
    /// (1, 0, 1) / sqrt 2 it is the one point (2, 0, 10), level 12 / sqrt 2; along z its top
    /// is the whole top disc, level 10.
    #[test]
    fn an_upright_cylinder_reaches_its_top_along_a_line_a_point_or_its_end() {
        let mut k = kernel();
        let body = |k: &mut Kernel| create_cylinder(k, p(0.0, 0.0, 0.0), 2.0, 10.0);

        let s = top(&mut k, body, Vec3::new(1.0, 0.0, 0.0), TOL).unwrap();
        assert!((s.level - 2.0).abs() <= 1e-6, "{}", s.level);
        assert!(!s.is_one_point(), "{s:?}");
        let (pts, _) = points(&s);
        assert!(
            pts.iter().any(|q| near(*q, p(2.0, 0.0, 0.0)))
                && pts.iter().any(|q| near(*q, p(2.0, 0.0, 10.0))),
            "{s:?}"
        );

        let s = top(&mut k, body, Vec3::new(1.0, 0.0, 1.0), TOL).unwrap();
        assert!((s.level - 12.0 / 2f64.sqrt()).abs() <= 1e-6, "{}", s.level);
        assert!(s.is_one_point(), "{s:?}");
        assert!(near(points(&s).0[0], p(2.0, 0.0, 10.0)), "{s:?}");

        let s = top(&mut k, body, Vec3::new(0.0, 0.0, 1.0), TOL).unwrap();
        assert!((s.level - 10.0).abs() <= 1e-6, "{}", s.level);
        assert!(
            s.touches.iter().any(|t| matches!(t, Touch::Face { .. })),
            "{s:?}"
        );
    }

    /// A torus about z with ring radius 10 and tube radius 2. Along x its top is the one point
    /// (12, 0, 0), level 12; along z it is the ring of radius 10 about (0, 0, 2), level 2.
    #[test]
    fn a_torus_reaches_its_top_at_a_point_or_round_its_ring() {
        let mut k = kernel();
        let body = |k: &mut Kernel| create_torus(k, p(0.0, 0.0, 0.0), 10.0, 2.0);

        let s = top(&mut k, body, Vec3::new(1.0, 0.0, 0.0), TOL).unwrap();
        assert!((s.level - 12.0).abs() <= 1e-6, "{}", s.level);
        assert!(s.is_one_point(), "{s:?}");
        assert!(near(points(&s).0[0], p(12.0, 0.0, 0.0)), "{s:?}");

        let s = top(&mut k, body, Vec3::new(0.0, 0.0, 1.0), TOL).unwrap();
        assert!((s.level - 2.0).abs() <= 1e-6, "{}", s.level);
        assert!(!s.is_one_point(), "{s:?}");
        let ring = s.touches.iter().find_map(|t| match t {
            Touch::Ring {
                centre,
                axis,
                radius,
                ..
            } => Some((*centre, *axis, *radius)),
            _ => None,
        });
        let (centre, axis, radius) = ring.expect("a ring at the top");
        assert!(
            near(centre, p(0.0, 0.0, 2.0))
                && near(axis, Vec3::new(0.0, 0.0, 1.0))
                && (radius - 10.0).abs() <= 1e-9,
            "{s:?}"
        );
    }

    /// A direction of no length or not finite, and a tolerance not finite and positive, are
    /// refused as input, the body untouched.
    #[test]
    fn a_bad_direction_or_tolerance_is_refused() {
        let mut k = kernel();
        let body = |k: &mut Kernel| create_box(k, p(0.0, 0.0, 0.0), 1.0, 1.0, 1.0);
        for (d, tol) in [
            (Vec3::new(0.0, 0.0, 0.0), TOL),
            (Vec3::new(f64::NAN, 0.0, 1.0), TOL),
            (Vec3::new(0.0, 0.0, 1.0), 0.0),
            (Vec3::new(0.0, 0.0, 1.0), f64::INFINITY),
        ] {
            let e = top(&mut k, body, d, tol).unwrap_err();
            assert_eq!(
                e.kind(),
                crate::error::ErrorKind::InvalidInput,
                "{d:?} {tol}: {e}"
            );
        }
    }
}
