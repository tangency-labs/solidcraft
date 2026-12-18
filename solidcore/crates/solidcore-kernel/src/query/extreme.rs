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
//! [`farthest`] and [`nearest`] answer the same of the greatest and the least distance from a
//! point or a line (module `distance`), its parts and points in the same terms.
//!
//! Where several parts reach the top, [`refine`] keeps those that reach farthest along a further
//! direction, and [`extreme`] asks up to three directions in turn, each one the earlier ones do
//! not span: after three, the parts left meet in one point. A part that reached a top offers
//! itself to the next direction as it is: a point its own level, a whole edge the points its
//! tight box takes its top from, a whole face its boundary edges and the places inside it
//! that may be its top, a ring its point farthest along the new direction.
//!
//! Known limit: on a surface that is none of the analytic kinds above, two equal peaks inside
//! one face are told apart only by the surface solve, which may return one of them (#20438).
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`support`], [`Support`], [`Touch`], [`refine`], [`extreme`], [`Extreme`], [`Measure`] | (none) |
//! | [`farthest`], [`nearest`], [`Centre`] | (none) |
//!
//! Deviations: no upstream counterpart.

use crate::curve::curve::Curve;
use crate::curve::ellipse::Ellipse;
use crate::error::query::QueryFailure;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::intersect::api_intersectors::curve_crossings;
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

/// How many points of a level ring are tried for lying in its face before the stretches its
/// edges cut it into are.
const RING_TRIES: u32 = 8;

/// The direction a body is turned to: +z.
const UP: Vec3 = Vec3::new(0.0, 0.0, 1.0);

mod distance;

pub use distance::{farthest, nearest, Centre};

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
        one_point(&self.touches)
    }
}

/// Where `scope`'s parts of `b` (the whole body for an empty scope) reach farthest along
/// `direction`, and which of them reach it within `tol` (module notes). `b` is the caller's copy: it is turned rigidly so `direction` becomes +z,
/// then turned back; the points returned are in the frame `b` was given in, and the ids are
/// `b`'s.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a direction of no length or not finite, or a tolerance
/// that is not finite or finer than [`EFF_ZERO_SQRT`]; [`QueryFailure::ExtremeUnsettled`] where the points found
/// do not reach the proved top, or a face or edge that reaches it holds none of them; those
/// of the transform, the tight boxes, the curve and surface solves and the face
/// classification.
pub fn support(
    k: &mut Kernel,
    b: &mut Brep,
    scope: &Scope,
    direction: Vec3,
    tol: f64,
) -> Result<Support> {
    check_tolerance(tol)?;
    let up = unit_direction(direction)?;
    let parts = Parts::of(b, scope)?;
    turned(k, b, up, |k, b, _, back| {
        top_turned(k, b, &parts, tol, back)
    })
}

/// The parts of a body a query asks about: some of its faces and edges, with the edges and
/// vertices that bound them; or, both empty, the whole body.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scope {
    /// The faces asked about.
    pub faces: Vec<FaceId>,
    /// The edges asked about, besides the faces' own.
    pub edges: Vec<EdgeId>,
}

/// A [`Scope`]'s parts, each once: its faces; its edges, then its faces' edges; the vertices
/// of those edges.
struct Parts {
    faces: Vec<FaceId>,
    edges: Vec<EdgeId>,
    vertices: Vec<VertexId>,
}

impl Parts {
    /// `scope`'s parts of `b`; the whole body for an empty scope.
    fn of(b: &Brep, scope: &Scope) -> Result<Self> {
        if scope.faces.is_empty() && scope.edges.is_empty() {
            return Ok(Self {
                faces: b.face_list().to_vec(),
                edges: b.edge_list().to_vec(),
                vertices: b.vertex_list().to_vec(),
            });
        }
        let mut faces: Vec<FaceId> = Vec::new();
        for &f in &scope.faces {
            b.face(f)?;
            if !faces.contains(&f) {
                faces.push(f);
            }
        }
        let mut edges: Vec<EdgeId> = Vec::new();
        for &e in &scope.edges {
            b.edge(e)?;
            if !edges.contains(&e) {
                edges.push(e);
            }
        }
        for &f in &faces {
            for e in face_edges(b, f)? {
                if !edges.contains(&e) {
                    edges.push(e);
                }
            }
        }
        let mut vertices: Vec<VertexId> = Vec::new();
        for &e in &edges {
            for &v in &b.edge(e)?.vertices {
                if !vertices.contains(&v) {
                    vertices.push(v);
                }
            }
        }
        Ok(Self {
            faces,
            edges,
            vertices,
        })
    }
}

/// [`support`] in the frame `b` is turned to, its direction +z; the touches are taken back to
/// the caller's frame by `back`.
fn top_turned(
    k: &Kernel,
    b: &mut Brep,
    parts: &Parts,
    tol: f64,
    back: &Transform,
) -> Result<Support> {
    // The tops and bottoms of the parts, in the turned frame.
    let faces: Vec<(FaceId, Extent3d)> = parts
        .faces
        .iter()
        .map(|&f| {
            Ok((
                f,
                crate::query::face::p3::calculate_tight_bounding_box(k, &*b, f)?,
            ))
        })
        .collect::<Result<_>>()?;
    let edges: Vec<(EdgeId, Extent3d)> = parts
        .edges
        .iter()
        .filter_map(
            |&e| match crate::query::edge::calculate_tight_bounding_box(k, b, e) {
                Ok(Some(x)) => Some(Ok((e, x))),
                Ok(None) => None,
                Err(err) => Some(Err(err)),
            },
        )
        .collect::<Result<_>>()?;
    let vertices: Vec<(VertexId, Point3)> = parts
        .vertices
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
    // A whole part ties only where all of it is at the top: its lowest point is too.
    let flat = |x: &Extent3d| at_top(x.min().z);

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
        for p in Curve::top_candidates(curve, k, &edge.interval, UP)? {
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
        for inside in inside_tops(k, &surface, &uv_domain, UP, tol)? {
            match inside {
                Inside::Point(p) if finite3(p) && at_top(p.z) => {
                    if face_parameters_at_point(k, b, f, p, zone)?.is_some() {
                        found.point(Touch::FacePoint { face: f, point: p });
                    }
                }
                Inside::Ring { centre, radius } if at_top(centre.z) => {
                    if ring_meets_face(k, b, f, centre, UP, radius, zone)? {
                        found.touches.push(Touch::Ring {
                            face: f,
                            centre,
                            axis: UP,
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
    let touches = found.touches.into_iter().map(|t| placed(back, t)).collect();
    Ok(Support { level, touches })
}

/// Where a body reaches farthest along up to three directions, one after another
/// ([`extreme`]): its top along each, and the parts that reach the last.
#[derive(Clone, Debug, PartialEq)]
pub struct Extreme {
    /// The top along each direction in turn, among the parts that reached the top along the
    /// directions before it.
    pub levels: Vec<f64>,
    /// The parts that reach every top in turn, in the caller's frame.
    pub touches: Vec<Touch>,
}

impl Extreme {
    /// Whether the last top is reached at exactly one point.
    #[must_use]
    pub fn is_one_point(&self) -> bool {
        one_point(&self.touches)
    }
}

/// How close to parallel (as the sine of the angle between them) two directions may come
/// before the later one is refused: it would separate nothing the earlier one left tied.
const PARALLEL: f64 = 1e-6;

/// The most directions [`extreme`] takes: after three independent ones one point is left.
const MOST_DIRECTIONS: usize = 3;

/// What [`extreme`] asks first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Measure {
    /// The top along a direction ([`support`]): a linear extremum.
    Along(Vec3),
    /// The greatest distance from a point or a line ([`farthest`]): a spherical or a
    /// cylindrical extremum.
    Farthest(Centre),
    /// The least distance from a point or a line ([`nearest`]).
    Nearest(Centre),
}

/// Where `scope`'s parts of `b` (the whole body for an empty scope) reach the `first`
/// measure's best: its top along a direction ([`support`]), or
/// its greatest or least distance from a point or a line ([`farthest`], [`nearest`]). Then, among the parts that
/// reach it, farthest along `then[0]`, then `then[1]`, then `then[2]` ([`refine`]). Each
/// direction must add one the earlier ones do not span, the measure's own direction counted
/// first: the second is not parallel to the first, and the third does not lie in their
/// plane. After three such directions the parts left meet in one point, so a direction
/// takes at most two more and a distance at most three.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for more directions than that, a direction of no length or
/// not finite, a second direction parallel to the first or a third in their plane (within
/// [`PARALLEL`]), a centre not finite, or a tolerance that is not finite or finer than
/// [`EFF_ZERO_SQRT`]; those
/// of [`support`], [`farthest`], [`nearest`] and [`refine`].
pub fn extreme(
    k: &mut Kernel,
    b: &mut Brep,
    scope: &Scope,
    first: Measure,
    then: &[Vec3],
    tol: f64,
) -> Result<Extreme> {
    check_tolerance(tol)?;
    let (s, rest) = match first {
        Measure::Along(direction) => {
            let mut all = vec![direction];
            all.extend_from_slice(then);
            let ups = independent(&all)?;
            let rest = ups.get(1..).map(<[Vec3]>::to_vec).unwrap_or_default();
            (support(k, b, scope, direction, tol)?, rest)
        }
        Measure::Farthest(centre) => {
            let rest = independent(then)?;
            (farthest(k, b, scope, centre, tol)?, rest)
        }
        Measure::Nearest(centre) => {
            let rest = independent(then)?;
            (nearest(k, b, scope, centre, tol)?, rest)
        }
    };
    let mut levels = vec![s.level];
    let mut touches = s.touches;
    for up in rest {
        let s = refine(k, b, &touches, up, tol)?;
        levels.push(s.level);
        touches = s.touches;
    }
    Ok(Extreme { levels, touches })
}

/// `directions` made unit, each checked to add a direction the earlier ones do not span.
fn independent(directions: &[Vec3]) -> Result<Vec<Vec3>> {
    if directions.len() > MOST_DIRECTIONS {
        return Err(SolidError::invalid_input(OP, "at most three directions"));
    }
    let ups = directions
        .iter()
        .map(|&d| unit_direction(d))
        .collect::<Result<Vec<_>>>()?;
    if let [a, b, ..] = ups.as_slice() {
        if a.cross(*b).length() <= PARALLEL {
            return Err(SolidError::invalid_input(
                OP,
                "the second direction is parallel to the first",
            ));
        }
    }
    if let [a, b, c] = ups.as_slice() {
        let normal = a.cross(*b).unitize().map_err(|_| {
            SolidError::invalid_input(OP, "the second direction is parallel to the first")
        })?;
        if c.dot(normal).abs() <= PARALLEL {
            return Err(SolidError::invalid_input(
                OP,
                "the third direction lies in the plane of the first two",
            ));
        }
    }
    Ok(ups)
}

/// Among `touches`, the parts of `b` that reached a top (in the caller's frame, as [`support`]
/// or an earlier [`refine`] gave them), those that reach farthest along `direction`, within
/// `tol`:
/// - a point keeps its own level;
/// - a whole edge offers the points its tight box takes its top from along `direction`, and
///   stays whole where it is level along `direction` too;
/// - a whole face offers its boundary edges as a whole edge does, and the places inside it
///   that may be its top along `direction` (a sphere's top, say), and stays whole only where
///   it is level along `direction` too;
/// - a ring offers its point farthest along `direction` where that lies in its face (the ends
///   of a ring's part inside its face lie on the face's edges, which reached the top too).
///
/// `b` is turned so `direction` becomes +z, then turned back.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a direction of no length or not finite, or a tolerance
/// that is not finite or finer than [`EFF_ZERO_SQRT`]; [`QueryFailure::ExtremeUnsettled`] where no touch is
/// given, or none found reaches the proved top; those of the transform, the tight boxes, the curve solves and the face
/// classification.
pub fn refine(
    k: &mut Kernel,
    b: &mut Brep,
    touches: &[Touch],
    direction: Vec3,
    tol: f64,
) -> Result<Support> {
    check_tolerance(tol)?;
    let up = unit_direction(direction)?;
    turned(k, b, up, |k, b, to_up, back| {
        refine_turned(k, b, touches, tol, to_up, back)
    })
}

/// A part offered to [`refine`], in the turned frame, with its level there.
struct Offer {
    touch: Touch,
    level: f64,
    /// The level of its lowest point, its own for a touch at one point: a whole part is kept
    /// only where all of it reaches the top, so no later direction takes it out of the band.
    low: f64,
}

impl Offer {
    /// A touch at one level all over.
    const fn level(touch: Touch, level: f64) -> Self {
        Self {
            touch,
            level,
            low: level,
        }
    }
}

/// [`refine`] in the frame `b` is turned to (`to_up` from the caller's, `back` to it).
fn refine_turned(
    k: &Kernel,
    b: &mut Brep,
    touches: &[Touch],
    tol: f64,
    to_up: &Transform,
    back: &Transform,
) -> Result<Support> {
    let mut offers: Vec<Offer> = Vec::new();
    let mut seen_edges: Vec<EdgeId> = Vec::new();
    for t in touches {
        match *t {
            Touch::Vertex { vertex, .. } => {
                let point = b.vertex(vertex)?.point;
                offers.push(Offer::level(Touch::Vertex { vertex, point }, point.z));
            }
            Touch::EdgePoint { edge, point } => {
                let point = to_up.transform_point(point);
                offers.push(Offer::level(Touch::EdgePoint { edge, point }, point.z));
            }
            Touch::FacePoint { face, point } => {
                let point = to_up.transform_point(point);
                offers.push(Offer::level(Touch::FacePoint { face, point }, point.z));
            }
            Touch::Edge { edge } => offer_edge(k, b, edge, &mut seen_edges, &mut offers)?,
            Touch::Face { face } => {
                for edge in face_edges(b, face)? {
                    offer_edge(k, b, edge, &mut seen_edges, &mut offers)?;
                }
                offer_inside(k, b, face, tol, &mut offers)?;
                let x = crate::query::face::p3::calculate_tight_bounding_box(k, &*b, face)?;
                offers.push(Offer {
                    touch: Touch::Face { face },
                    level: x.max().z,
                    low: x.min().z,
                });
            }
            Touch::Ring {
                face,
                centre,
                axis,
                radius,
            } => {
                let c = to_up.transform_point(centre);
                let a = to_up.transform_point(centre + axis) - c;
                let z = Vec3::new(0.0, 0.0, 1.0);
                let across = z - a * z.dot(a);
                let reach = across.length();
                // Its heights range over twice `radius * reach`, however small the turn.
                if radius * reach * 2.0 <= tol {
                    let zone = b.face(face)?.tolerance.max(EFF_ZERO_SQRT);
                    let (low, high) = ring_heights(k, b, face, c, a, radius, zone)?;
                    offers.push(Offer {
                        touch: Touch::Ring {
                            face,
                            centre: c,
                            axis: a,
                            radius,
                        },
                        level: c.z + high,
                        low: c.z + low,
                    });
                } else {
                    let point = c + across * (radius / reach);
                    let zone = b.face(face)?.tolerance.max(EFF_ZERO_SQRT);
                    if face_parameters_at_point(k, b, face, point, zone)?.is_some() {
                        offers.push(Offer::level(Touch::FacePoint { face, point }, point.z));
                    }
                }
            }
        }
    }
    let level = offers
        .iter()
        .map(|o| o.level)
        .filter(|z| z.is_finite())
        .fold(f64::NEG_INFINITY, f64::max);
    if !level.is_finite() {
        return Err(SolidError::query(OP, QueryFailure::ExtremeUnsettled));
    }
    let mut found = Found {
        touches: Vec::new(),
        tol,
    };
    for o in offers {
        if o.low < level - tol {
            continue;
        }
        if o.touch.point().is_some() {
            found.point(o.touch);
        } else if !found.touches.contains(&o.touch) {
            found.touches.push(o.touch);
        }
    }
    // A part's box proves how high it reaches: where no point found does, its top is unknown.
    if found.touches.is_empty() {
        return Err(SolidError::query(OP, QueryFailure::ExtremeUnsettled));
    }
    let touches = found.touches.into_iter().map(|t| placed(back, t)).collect();
    Ok(Support { level, touches })
}

/// What a whole edge offers [`refine`] in the turned frame: its ends, the points its tight box
/// takes its top from, and the edge itself, kept where it is level. An edge already offered (two
/// level faces share it) is offered once.
fn offer_edge(
    k: &Kernel,
    b: &Brep,
    edge: EdgeId,
    seen: &mut Vec<EdgeId>,
    offers: &mut Vec<Offer>,
) -> Result<()> {
    if seen.contains(&edge) {
        return Ok(());
    }
    seen.push(edge);
    let e = b.edge(edge)?;
    for &vertex in &e.vertices {
        let point = b.vertex(vertex)?.point;
        offers.push(Offer::level(Touch::Vertex { vertex, point }, point.z));
    }
    let Some(curve) = e.curve.as_ref() else {
        return Ok(());
    };
    for point in Curve::top_candidates(curve, k, &e.interval, UP)? {
        if finite3(point) {
            offers.push(Offer::level(Touch::EdgePoint { edge, point }, point.z));
        }
    }
    if let Some(x) = crate::query::edge::calculate_tight_bounding_box(k, b, edge)? {
        offers.push(Offer {
            touch: Touch::Edge { edge },
            level: x.max().z,
            low: x.min().z,
        });
    }
    Ok(())
}

/// What a whole face offers [`refine`] inside it, in the turned frame: the places inside its
/// surface that may be its top ([`inside_tops`]) and lie in the face. A curved face's top
/// can be inside it, as a sphere's is.
fn offer_inside(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    tol: f64,
    offers: &mut Vec<Offer>,
) -> Result<()> {
    let f = b.face(face)?;
    let zone = f.tolerance.max(EFF_ZERO_SQRT);
    let uv_domain = f.uv_domain;
    let Some(surface) = f.surface.clone() else {
        return Ok(());
    };
    for inside in inside_tops(k, &surface, &uv_domain, UP, tol)? {
        match inside {
            Inside::Point(point) if finite3(point) => {
                if face_parameters_at_point(k, b, face, point, zone)?.is_some() {
                    offers.push(Offer::level(Touch::FacePoint { face, point }, point.z));
                }
            }
            Inside::Ring { centre, radius } => {
                if ring_meets_face(k, b, face, centre, UP, radius, zone)? {
                    offers.push(Offer {
                        touch: Touch::Ring {
                            face,
                            centre,
                            axis: UP,
                            radius,
                        },
                        level: centre.z,
                        low: centre.z,
                    });
                }
            }
            Inside::Point(_) => {}
        }
    }
    Ok(())
}

/// Whether `touches` meet in exactly one point: no whole part, and one point.
fn one_point(touches: &[Touch]) -> bool {
    !touches.iter().any(Touch::is_continuum) && touches.iter().filter_map(Touch::point).count() == 1
}

/// A tolerance that is finite and no finer than [`EFF_ZERO_SQRT`], else the refusal: the tight
/// boxes and tops the searches rest on leave out a rise smaller than that.
fn check_tolerance(tol: f64) -> Result<()> {
    if tol.is_finite() && tol >= EFF_ZERO_SQRT {
        Ok(())
    } else if tol.is_finite() && tol > 0.0 {
        Err(SolidError::invalid_input(
            OP,
            "the tolerance is finer than a body's tops are found to",
        ))
    } else {
        Err(SolidError::invalid_input(
            OP,
            "the tolerance must be finite and positive",
        ))
    }
}

/// `direction` made unit, else the refusal: one not finite or of no length.
fn unit_direction(direction: Vec3) -> Result<Vec3> {
    if !finite3(direction) {
        return Err(SolidError::invalid_input(OP, "the direction is not finite"));
    }
    // However long or short it is: its squared length may not be a number.
    direction
        .length_and_unit()
        .map(|(_, unit)| unit)
        .ok_or_else(|| SolidError::invalid_input(OP, "the direction has no length"))
}

/// Runs `f` on `b` turned rigidly so the unit `up` becomes +z ([`frame_up`]), with the map
/// into that frame and the one back, then turns `b` back. `f`'s error comes first; else the
/// error of turning back.
fn turned<T>(
    k: &mut Kernel,
    b: &mut Brep,
    up: Vec3,
    f: impl FnOnce(&Kernel, &mut Brep, &Transform, &Transform) -> Result<T>,
) -> Result<T> {
    let to_up = frame_up(up)?;
    let back = to_up.inverse()?;
    transform_matrix(k, b, &to_up.m, true)?;
    b.refresh_cached_topology();
    let found = f(&*k, b, &to_up, &back);
    let restored = transform_matrix(k, b, &back.m, true);
    b.refresh_cached_topology();
    let found = found?;
    restored?;
    Ok(found)
}

/// The rigid map that turns the unit `up` into +z, about the origin: a point's z after it is
/// `p . up`.
fn frame_up(up: Vec3) -> Result<Transform> {
    let (x, y) = square_pair(up)?;
    // `into_plane_frame`'s normal is `x × y`, which is `up`.
    Transform::into_plane_frame(Vec3::ZERO, x, y)
}

/// Two unit vectors square to the unit `up` and to each other, `x × y = up`: `x` across the
/// axis `up` is least along.
fn square_pair(up: Vec3) -> Result<(Vec3, Vec3)> {
    let across = if up.x.abs() <= up.y.abs() && up.x.abs() <= up.z.abs() {
        Vec3::new(1.0, 0.0, 0.0)
    } else if up.y.abs() <= up.z.abs() {
        Vec3::new(0.0, 1.0, 0.0)
    } else {
        Vec3::new(0.0, 0.0, 1.0)
    };
    let x = up.cross(across).unitize()?;
    Ok((x, up.cross(x)))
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

/// The places inside `surface` over `uv_domain` that may be its top along the unit `up`
/// (module notes): none for a plane or a cylinder, a cone's apex, a sphere's top, a torus's
/// top point or top ring (square to `up`), and the points of the surface's directed
/// maximising solve for any other surface.
fn inside_tops(
    k: &Kernel,
    surface: &Surface,
    uv_domain: &Extent2d,
    up: Vec3,
    tol: f64,
) -> Result<Vec<Inside>> {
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
            if t.major_radius * reach * 2.0 <= tol {
                // The axis runs along `up`, so near that the ring at the tube's top is level
                // within `tol`: the top is the ring.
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

/// Whether the ring about `centre` of `radius`, square to the unit `axis`, lies in face `f`
/// anywhere: any of [`RING_TRIES`] points spread round it does, or the middle of any stretch
/// of it between the places it meets the face's edges, as a stretch in the face ends there.
fn ring_meets_face(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    centre: Point3,
    axis: Vec3,
    radius: f64,
    zone: f64,
) -> Result<bool> {
    let (x, y) = square_pair(axis)?;
    let at = |angle: f64| centre + (x * det::cos(angle) + y * det::sin(angle)) * radius;
    let step = std::f64::consts::TAU / f64::from(RING_TRIES);
    for i in 0..RING_TRIES {
        if face_parameters_at_point(k, b, f, at(step * f64::from(i)), zone)?.is_some() {
            return Ok(true);
        }
    }
    for (start, end) in ring_stretches(k, b, f, centre, (x, y), radius, zone)? {
        if face_parameters_at_point(k, b, f, at((start + end) * 0.5), zone)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The lowest and the highest of the ring about `centre` of `radius`, square to the unit `axis`,
/// along z from its centre: over its stretches in face `f` where the face holds only a part of
/// it, else all round.
fn ring_heights(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    centre: Point3,
    axis: Vec3,
    radius: f64,
    zone: f64,
) -> Result<(f64, f64)> {
    use std::f64::consts::{PI, TAU};
    let (x, y) = square_pair(axis)?;
    let reach = radius * (x.z * x.z + y.z * y.z).sqrt();
    let height = |angle: f64| (x.z * det::cos(angle) + y.z * det::sin(angle)) * radius;
    let top = det::atan2(y.z, x.z);
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for (start, end) in ring_stretches(k, b, f, centre, (x, y), radius, zone)? {
        let middle = (start + end) * 0.5;
        let at = centre + (x * det::cos(middle) + y * det::sin(middle)) * radius;
        if face_parameters_at_point(k, b, f, at, zone)?.is_none() {
            continue;
        }
        // Whether the stretch passes `angle`, however many turns from it.
        let passes = |angle: f64| start + (angle - start).rem_euclid(TAU) <= end;
        let ends = (height(start), height(end));
        high = high.max(if passes(top) {
            reach
        } else {
            ends.0.max(ends.1)
        });
        low = low.min(if passes(top + PI) {
            -reach
        } else {
            ends.0.min(ends.1)
        });
    }
    Ok(if low <= high {
        (low, high)
    } else {
        (-reach, reach)
    })
}

/// The stretches of the ring about `centre` of `radius`, in the plane of the square units `x`
/// and `y`, between the places it meets face `f`'s edges, each from one angle from `x` toward
/// `y` to the next. Each is in the face all along or not at all; none where it meets no edge.
fn ring_stretches(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    centre: Point3,
    (x, y): (Vec3, Vec3),
    radius: f64,
    zone: f64,
) -> Result<Vec<(f64, f64)>> {
    if radius <= zone {
        return Ok(Vec::new());
    }
    let placement = Axis2Placement::new(centre, x, y);
    let ring = Curve::from(Ellipse::create_canonical_circle(
        k, &placement, radius, None, None,
    )?);
    let round = ring.natural_interval();
    let mut angles: Vec<f64> = Vec::new();
    for e in face_edges(b, f)? {
        let edge = b.edge(e)?;
        let Some(curve) = edge.curve.as_ref() else {
            continue;
        };
        for (t, _) in curve_crossings(k, &ring, &round, curve, &edge.interval, None, zone)? {
            let v = ring.evaluate_point(k, t)? - centre;
            angles.push(det::atan2(v.dot(y), v.dot(x)));
        }
    }
    angles.sort_by(f64::total_cmp);
    let Some(&first) = angles.first() else {
        return Ok(Vec::new());
    };
    let ends = angles
        .iter()
        .skip(1)
        .copied()
        .chain([first + std::f64::consts::TAU]);
    Ok(angles.iter().copied().zip(ends).collect())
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
        support(k, &mut b, &Scope::default(), d, tol)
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

    /// The equator of the torus of radii 10 and 2 and a point 0.8e-6 under it, along a direction
    /// leaning so that the equator rises 0.4e-6 at its highest: the point is 1.2e-6 under that,
    /// more than the tolerance, so only the equator, level within 0.8e-6, is left.
    #[test]
    fn a_ring_is_as_high_as_its_highest_point() {
        let mut k = kernel();
        let mut b = create_torus(&mut k, p(0.0, 0.0, 0.0), 10.0, 2.0).unwrap();
        let face = b.face_list()[0];
        let ring = Touch::Ring {
            face,
            centre: p(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius: 12.0,
        };
        let point = Touch::FacePoint {
            face,
            point: p(0.0, 12.0, -0.8e-6),
        };
        let lean = Vec3::new(0.4e-6 / 12.0, 0.0, 1.0);
        let s = refine(&mut k, &mut b, &[ring, point], lean, TOL).unwrap();
        assert!((s.level - 0.4e-6).abs() <= 1e-12, "{s:?}");
        assert!(matches!(*s.touches, [Touch::Ring { .. }]), "{s:?}");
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

    /// [`extreme`] of a body `make` builds afresh, along `directions` in turn.
    fn tops(
        k: &mut Kernel,
        make: impl Fn(&mut Kernel) -> Result<Brep>,
        directions: &[Vec3],
    ) -> Result<Extreme> {
        let mut b = make(k).unwrap();
        let (&first, then) = directions.split_first().unwrap();
        extreme(
            k,
            &mut b,
            &Scope::default(),
            Measure::Along(first),
            then,
            TOL,
        )
    }

    const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
    const Y: Vec3 = Vec3::new(0.0, 1.0, 0.0);
    const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);

    /// The 10 x 20 x 30 box's top face along z (level 30); along x its edge at x = 10 is left
    /// whole (level 10), with its ends (10, 0, 30) and (10, 20, 30); along y that edge's end
    /// (10, 20, 30) is the one point left (level 20). Along (1, 1, 0) after z the corner is
    /// left at once, level 30 / sqrt 2.
    #[test]
    fn further_directions_take_a_box_from_its_top_face_to_one_corner() {
        let mut k = kernel();
        let body = |k: &mut Kernel| create_box(k, p(0.0, 0.0, 0.0), 10.0, 20.0, 30.0);

        let e = tops(&mut k, body, &[Z, X]).unwrap();
        assert_eq!(e.levels.len(), 2);
        assert!(
            (e.levels[0] - 30.0).abs() <= 1e-9 && (e.levels[1] - 10.0).abs() <= 1e-9,
            "{e:?}"
        );
        assert!(!e.is_one_point(), "{e:?}");
        assert_eq!(
            e.touches
                .iter()
                .filter(|t| matches!(t, Touch::Edge { .. }))
                .count(),
            1,
            "{e:?}"
        );
        let pts: Vec<Point3> = e.touches.iter().filter_map(Touch::point).collect();
        assert!(
            pts.iter().any(|q| near(*q, p(10.0, 0.0, 30.0)))
                && pts.iter().any(|q| near(*q, p(10.0, 20.0, 30.0))),
            "{e:?}"
        );

        let e = tops(&mut k, body, &[Z, X, Y]).unwrap();
        assert!((e.levels[2] - 20.0).abs() <= 1e-9, "{e:?}");
        assert!(e.is_one_point(), "{e:?}");
        assert!(
            near(
                e.touches.iter().find_map(Touch::point).unwrap(),
                p(10.0, 20.0, 30.0)
            ),
            "{e:?}"
        );

        let e = tops(&mut k, body, &[Z, Vec3::new(1.0, 1.0, 0.0)]).unwrap();
        assert!((e.levels[1] - 30.0 / 2f64.sqrt()).abs() <= 1e-9, "{e:?}");
        assert!(e.is_one_point(), "{e:?}");
        assert!(
            near(
                e.touches.iter().find_map(Touch::point).unwrap(),
                p(10.0, 20.0, 30.0)
            ),
            "{e:?}"
        );
    }

    /// The upright cylinder (radius 2, height 10): along x its side line, then along z its top
    /// end (2, 0, 10), level 10. Along z its top disc, then along x the same point, level 2. A
    /// torus (ring 10, tube 2) along z its top ring, then along x the ring's point (10, 0, 2),
    /// level 10.
    #[test]
    fn further_directions_take_a_line_a_disc_or_a_ring_to_one_point() {
        let mut k = kernel();
        let cylinder = |k: &mut Kernel| create_cylinder(k, p(0.0, 0.0, 0.0), 2.0, 10.0);
        let torus = |k: &mut Kernel| create_torus(k, p(0.0, 0.0, 0.0), 10.0, 2.0);
        for (make, directions, end, level) in [
            (
                cylinder as fn(&mut Kernel) -> Result<Brep>,
                [X, Z],
                p(2.0, 0.0, 10.0),
                10.0,
            ),
            (cylinder, [Z, X], p(2.0, 0.0, 10.0), 2.0),
            (torus, [Z, X], p(10.0, 0.0, 2.0), 10.0),
        ] {
            let e = tops(&mut k, make, &directions).unwrap();
            assert!((e.levels[1] - level).abs() <= 1e-6, "{directions:?}: {e:?}");
            assert!(e.is_one_point(), "{directions:?}: {e:?}");
            assert!(
                near(e.touches.iter().find_map(Touch::point).unwrap(), end),
                "{directions:?}: {e:?}"
            );
        }
    }

    /// A second direction parallel to the first (either way round), a third in the plane of the
    /// first two, and four directions are refused as input: none could leave one point the
    /// earlier ones did not. After a distance the directions count from the first.
    #[test]
    fn directions_that_cannot_separate_a_tie_are_refused() {
        let mut k = kernel();
        let body = |k: &mut Kernel| create_box(k, p(0.0, 0.0, 0.0), 1.0, 1.0, 1.0);
        let diagonal = Vec3::new(1.0, 1.0, 0.0);
        let cases: [&[Vec3]; 4] = [
            &[Z, Z * -2.0],
            &[Z, X, X + Z * 2.0],
            &[X, Y, X + Y * 3.0],
            &[Z, X, Y, diagonal],
        ];
        for directions in cases {
            let e = tops(&mut k, body, directions).unwrap_err();
            assert_eq!(
                e.kind(),
                crate::error::ErrorKind::InvalidInput,
                "{directions:?}: {e}"
            );
            let mut b = body(&mut k).unwrap();
            let centre = Measure::Farthest(Centre::Point(p(0.5, 0.5, 0.5)));
            let e =
                extreme(&mut k, &mut b, &Scope::default(), centre, directions, TOL).unwrap_err();
            assert_eq!(
                e.kind(),
                crate::error::ErrorKind::InvalidInput,
                "{directions:?} after a distance: {e}"
            );
        }
    }

    /// The 10 x 20 x 30 box's side x = 0 alone: along z its top is its top edge, at 30, which y
    /// narrows to (0, 20, 30); along x it is level, all at 0; its far corner along (1, 1, 1)
    /// is (0, 20, 30), as the whole box's is (10, 20, 30).
    #[test]
    fn a_scope_asks_about_its_own_parts() {
        let mut k = kernel();
        let mut b = create_box(&mut k, p(0.0, 0.0, 0.0), 10.0, 20.0, 30.0).unwrap();
        let side = b
            .face_list()
            .to_vec()
            .into_iter()
            .find(|&f| {
                let x = crate::query::face::p3::calculate_tight_bounding_box(&k, &b, f).unwrap();
                x.max().x <= 1e-9
            })
            .unwrap();
        let scope = Scope {
            faces: vec![side],
            edges: Vec::new(),
        };
        let e = extreme(&mut k, &mut b, &scope, Measure::Along(Z), &[], TOL).unwrap();
        assert!((e.levels[0] - 30.0).abs() <= 1e-9, "{e:?}");
        assert!(
            e.touches.iter().any(|t| matches!(t, Touch::Edge { .. })),
            "{e:?}"
        );
        let e = extreme(&mut k, &mut b, &scope, Measure::Along(Z), &[Y], TOL).unwrap();
        assert!(e.is_one_point(), "{e:?}");
        let corner = e.touches.iter().find_map(Touch::point).unwrap();
        assert!(near(corner, p(0.0, 20.0, 30.0)), "{e:?}");

        let s = support(&mut k, &mut b, &scope, X, TOL).unwrap();
        assert!(s.level.abs() <= 1e-9, "{s:?}");
        assert!(
            s.touches
                .iter()
                .any(|t| matches!(t, Touch::Face { face } if *face == side)),
            "{s:?}"
        );

        let diagonal = Measure::Along(Vec3::new(1.0, 1.0, 1.0));
        let e = extreme(&mut k, &mut b, &scope, diagonal, &[], TOL).unwrap();
        assert!(e.is_one_point(), "{e:?}");
        let corner = e.touches.iter().find_map(Touch::point).unwrap();
        assert!(near(corner, p(0.0, 20.0, 30.0)), "{e:?}");
    }

    /// Two edges of a 10 mm cube along x, at y = 10 and z = 0 and z = 10, along
    /// (7.5e-8, 1, 5e-8): the upper rises 0.75e-6 to the top, the lower as much to 0.5e-6 below
    /// it, so its low end is 1.25e-6 below, outside the tolerance, and only its other end
    /// ties. Then -x leaves the upper edge's end at x = 0, never the lower's.
    #[test]
    fn a_further_direction_stays_within_the_first_tops_tolerance() {
        let mut k = kernel();
        let mut b = create_box(&mut k, p(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let edges: Vec<EdgeId> = b
            .edge_list()
            .iter()
            .copied()
            .filter(|&e| {
                let ends = b.edge(e).unwrap().vertices;
                ends.iter()
                    .all(|&v| (b.vertex(v).unwrap().point.y - 10.0).abs() < 1e-9)
                    && ends
                        .iter()
                        .map(|&v| b.vertex(v).unwrap().point.x)
                        .sum::<f64>()
                        == 10.0
            })
            .collect();
        assert_eq!(edges.len(), 2);
        let scope = Scope {
            edges,
            ..Scope::default()
        };
        let first = Measure::Along(Vec3::new(7.5e-8, 1.0, 5e-8));
        let then = [Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, -1.0)];
        let e = extreme(&mut k, &mut b, &scope, first, &then, TOL).unwrap();
        assert!(e.is_one_point(), "{e:?}");
        assert!(
            near(e.touches[0].point().unwrap(), p(0.0, 10.0, 10.0)),
            "{e:?}"
        );
    }

    /// A direction of no length or not finite, and a tolerance not finite or too fine, are
    /// refused as input, the body untouched.
    #[test]
    fn a_bad_direction_or_tolerance_is_refused() {
        let mut k = kernel();
        let body = |k: &mut Kernel| create_box(k, p(0.0, 0.0, 0.0), 1.0, 1.0, 1.0);
        for (d, tol) in [
            (Vec3::new(0.0, 0.0, 0.0), TOL),
            (Vec3::new(f64::NAN, 0.0, 1.0), TOL),
            (Vec3::new(0.0, 0.0, 1.0), 0.0),
            (Vec3::new(0.0, 0.0, 1.0), 1e-8),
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
