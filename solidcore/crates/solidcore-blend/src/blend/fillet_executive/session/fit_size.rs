//! The largest size that builds a blend refused as too large for its faces: the ball
//! through a boundary point, the size at which rails stay on their faces, where two bands
//! on a face meet, and the size that leaves some of a face the blends take whole.
//!
//! Upstream: not in SMLib at the pinned commit. SolidCraft's fork (tangency-labs/smlib#79,
//! merged at 5e8c9c1) adds `sm_BallThrough`, `SmFilletSolver::BallThrough`,
//! `LargestSizeOnItsFaces` and `BandsMeetAt` (`SmFilletSolver.cpp`, `SmFilletSolver.h`) and
//! the executive's `NoteFitOfPolygonsTakenWhole` and the circle-top fit of
//! `CreateFilletBrep` (`SmFilletExecutive.cpp`) in commits a3d6d81 and 49f393d; 5e8c9c1
//! brackets each bound strictly inside its search (twice the blend's own size).
//!
//! | Rust                          | Upstream (fork)                                  |
//! |-------------------------------|--------------------------------------------------|
//! | [`ball_through`]              | `sm_BallThrough`, `SmFilletSolver::BallThrough`  |
//! | [`largest_size_on_its_faces`] | `SmFilletSolver::LargestSizeOnItsFaces`          |
//! | [`bands_meet_at`]             | `SmFilletSolver::BandsMeetAt`                    |
//! | [`polygon_fit`]               | one face of `SmFilletExecutive::NoteFitOfPolygonsTakenWhole` |
//! | [`circle_top_fit`]            | the circle-top fit after `FacesOutlastTheirBlends` in `CreateFilletBrep` |
//! | [`knife_chamfer_keeps_nothing`], [`knife_chamfer_distance_through`] | not the fork's: a knife edge's chamfer that keeps nothing |
//! | [`end_short_of_its_face`]     | not the fork's: an End whose rail stops short of its face |
//!
//! Deviations: the fork's out-params are returned (`None` for not found). The executive's
//! loops over solvers and faces run in the session (`creation_*` in `session.rs`) and hand
//! the executive its candidates in the fork's order; it notes them as the fork does. The
//! fork's map of faces is keyed by face pointer; the port visits faces in id order (the
//! least size is noted either way; ties keep the first face's solver). Every loop is bounded by fixed counts (32 steps, 60 bisections,
//! 60 or 40 golden-section steps, a root search of at most 65 steps, halvings down to a
//! millionth of the radius); there is no
//! recursion. The knife chamfer's limit is a closed form over the body's vertices, line ends
//! and circle points, one pass over its faces and edges.

// the fork's NaN-safe tests (`!(a > b)`) are kept as written
#![allow(clippy::neg_cmp_op_on_partial_ord)]
use crate::blend::blend_corner::end::{ball_touching_with, end_face_runs_on_past_a_side_edge};
use crate::blend::blend_corner::swept::SweptSolvers;
use crate::blend::edge_support::FanParameter;
use crate::blend::fillet_corner::p3::FilletCorner;
use crate::blend::fillet_executive::p3::FaceFit;
use crate::blend::fillet_executive::session::ball_regular::{
    ball_section_at, is_rotationally_invariant, ops_of, rolls_a_ball, set_ball_radius,
};
use crate::blend::fillet_executive::session::tangent_rollover::largest_held_by_rim;
use crate::blend::fillet_executive::session::SolverObject;
use crate::blend::fillet_executive::FitKind;
use crate::blend::fillet_geom::p1::FilletBrep;
use crate::blend::fillet_solver::p1::{
    test_manifold_tangent_rollover, FilletSolverType, FilletSurfaceGeneratorType, RolledEdge,
    SeamDomain,
};
use crate::error::blend::{BlendFailure, SolverFailure};
use crate::error::{EntityRef, Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::zone_tol3d;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::intersect::surface_intersector::p1::{SrfIndex, TsectPnt};
use crate::intersect::topology_solver::p2::face_box_holds_surface;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point2, Point3, Vec3, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQRT, PI};
use crate::nurbs::b_spline_curve::BoundingBoxRequest;
use crate::query::api_queries::edge_bounding_box;
use crate::query::distance_bound::plane_distance_lower_bound;
use crate::query::face::p1::{point_3d_classify, Point3dClassifyOptions};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as eu;
use crate::topology::{edge, Brep, EdgeId, EdgeuseId, FaceId, VertexId};
use solidcore_kernel::{count_apart, work_out_beside, works_alone, Beside};
use std::collections::BTreeMap;
use std::sync::Mutex;

const OP: &str = "blend::fillet_executive::session::fit_size";

/// A constant concave round on a closed perpendicular extrusion loses its wall rail when
/// the radius exceeds the wall's height. The centre is one radius above the base plane,
/// and its wall contact is at the same height because the extrusion's normals are
/// perpendicular to its axis. At equality the rail can use the cap rim, consuming the wall.
/// This is a closed bound. Identify the failed side edge as the wall's axial seam, and
/// require the whole wall to end at one coplanar rim.
pub(super) fn closed_wall_seam_fit(
    k: &Kernel,
    target: &mut Brep,
    solver: &SolverObject,
    seam: EdgeId,
) -> Result<Option<f64>> {
    use crate::curve::curve::CurveKind;
    let base = solver.base();
    if rolls_a_ball(solver) != (true, false)
        || !base.fillet_surface_generator().is_some_and(|generator| {
            generator.fillet_surface_generator_type() == FilletSurfaceGeneratorType::Circular
        })
        || base.rolled_faces.iter().any(Option::is_some)
    {
        return Ok(None);
    }
    let (Some(first), Some(second), Some(offset)) =
        (base.edgeuse(0)?, base.edgeuse(1)?, base.surface(0)?)
    else {
        return Ok(None);
    };
    let (Some(blended), Some(first_face), Some(second_face)) = (
        eu::edge(target, first)?,
        eu::face(target, first)?,
        eu::face(target, second)?,
    ) else {
        return Ok(None);
    };
    if !edge::is_closed(target, blended)? {
        return Ok(None);
    }
    let (Some(first_surface), Some(second_surface)) = (
        crate::topology::face::p2::surface(target, first_face)?,
        crate::topology::face::p2::surface(target, second_face)?,
    ) else {
        return Ok(None);
    };
    let (wall, wall_surface, floor_face, floor) =
        match (first_surface.kind(), second_surface.kind()) {
            (wall, SurfaceKind::Plane(floor)) => (first_face, wall, second_face, floor),
            (SurfaceKind::Plane(floor), wall) => (second_face, wall, first_face, floor),
            _ => return Ok(None),
        };
    // The record adapter can store the extrusion as its exact B-spline net.
    let axis = match wall_surface {
        SurfaceKind::SurfOfExtrusion(extrusion) => extrusion.extrusion_vector(),
        SurfaceKind::BSpline(net) => {
            use crate::surface::surf_of_extrusion::SurfOfExtrusion;
            let Some(extrusion) = SurfOfExtrusion::is_nurb_surface_surf_of_extrusion(k, net, 1.0)?
            else {
                return Ok(None);
            };
            extrusion.extrusion_vector()
        }
        _ => return Ok(None),
    };
    let (floor_point, normal, _) = floor.is_planar();
    let along_normal = |direction: Vec3| {
        let length = direction.length();
        length.is_finite()
            && length > EFF_ZERO
            && direction.cross(normal).length() <= EFF_ZERO * length
    };
    if !along_normal(axis) || !edge::face_on_both_sides(target, seam, wall)? {
        return Ok(None);
    }
    let Some(seam_curve) = edge::evaluation_curve(target, seam)? else {
        return Ok(None);
    };
    // An iso-curve of the extrusion can store the line as a degree-one spline.
    let linear = match seam_curve.kind() {
        CurveKind::Line(_) => true,
        CurveKind::BSpline(curve) => curve.degree()? == 1 && curve.number_control_points()? == 2,
        _ => false,
    };
    let ends = seam_curve.ends(k)?;
    if !linear || !along_normal(ends.end - ends.start) {
        return Ok(None);
    }
    let wall_edges = crate::topology::face::p4::edges(target, wall, None, false, None)?;
    let mut far_edges = wall_edges
        .into_iter()
        .filter(|&e| e != seam && e != blended);
    let Some(rim) = far_edges.next() else {
        return Ok(None);
    };
    if far_edges.next().is_some() || !edge::is_closed(target, rim)? {
        return Ok(None);
    }
    let (Some(foot), Some(top)) = (
        edge::start_vertex(target, blended)?,
        edge::start_vertex(target, rim)?,
    ) else {
        return Ok(None);
    };
    let ends = edge::start_end_vertices(target, seam)?;
    if foot == top || (ends != (Some(foot), Some(top)) && ends != (Some(top), Some(foot))) {
        return Ok(None);
    }
    let mut caps = edge::faces(target, rim, None)?
        .into_iter()
        .filter(|&face| face != wall);
    let Some(cap) = caps.next() else {
        return Ok(None);
    };
    if caps.next().is_some()
        || cap == floor_face
        || crate::topology::face::p4::edges(target, cap, None, false, None)?.as_slice() != [rim]
    {
        return Ok(None);
    }
    let Some(cap_surface) = crate::topology::face::p2::surface(target, cap)? else {
        return Ok(None);
    };
    let SurfaceKind::Plane(cap_plane) = cap_surface.kind() else {
        return Ok(None);
    };
    let (cap_point, cap_normal, _) = cap_plane.is_planar();
    if !along_normal(cap_normal) {
        return Ok(None);
    }
    let height = (cap_point - floor_point).dot(normal).abs();
    let radius = offset.surface.offset_distance().abs();
    if !(height.is_finite() && height > 0.0 && radius > height) {
        return Ok(None);
    }
    // The floor rail is at most one radius from the selected edge. Exclude a nearer
    // floor rim using the exact edge geometry's enclosing boxes, without solving a blend.
    let mut rail_bound = edge_bounding_box(k, target, blended, false)?;
    rail_bound.expand_absolute(height);
    for e in crate::topology::face::p4::edges(target, floor_face, None, false, None)? {
        if e != blended && !rail_bound.are_disjoint(&edge_bounding_box(k, target, e, false)?, 0.0) {
            return Ok(None);
        }
    }
    Ok(crate::blend::fillet_solver::p5::is_concave_edge(k, target, blended)?.then_some(height))
}

/// Why a rail of [`Through`] has its base surface and domain: [`ball_through_at`] refuses a
/// face index past 1, and both arrays hold one entry per face of the solver.
const RAIL_IS_A_FACE: &str =
    "the ball's face index is checked to be 0 or 1, and the bases and domains hold one per face";

/// Why the solver's offset surface is there when [`Through::toward`] reads it:
/// [`ball_through_at`] reads both before it builds a `Through`, and the drops remove neither.
const SURFACES_CHECKED: &str =
    "both offset surfaces of the solver are read before the ball's search starts, and the search removes neither";

/// Why a curve's evaluation holds its tangent: the evaluation asks for the first derivative,
/// and returns the point and each derivative asked for.
const FIRST_DERIVATIVE_ASKED: &str =
    "the curve is evaluated with its first derivative, which the evaluation returns after the point";

/// A reviewed defect, `why` saying why the missing thing is there (status
/// `SM_ERR_NULL_POINTER`, the fork's `NER`, as the phrase cause it replaces had).
fn null_defect(why: &'static str) -> SolidError {
    Failure::new(OP, BlendFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// The caller's solver without an offset surface it reads
/// ([`SolverFailure::OffsetSurfaceMissing`]): the solver is the caller's, built and passed
/// in through the public fits, so its state is the caller's input. Status
/// `SM_ERR_NULL_POINTER`, the fork's `NER`, as the phrase cause it replaces had.
fn offset_surface_missing() -> SolidError {
    Failure::new(
        OP,
        BlendFailure::Solver(SolverFailure::OffsetSurfaceMissing),
    )
    .with_status(SM_ERR_NULL_POINTER)
    .into_error()
}

/// The target's edge use `id` without its edge: caller-body state.
fn edgeuse_without_edge(id: EdgeuseId) -> SolidError {
    SolidError::blend_at(OP, BlendFailure::EdgeUseWithoutEdge, EntityRef::Edgeuse(id))
}

/// The target's edge `id` without a curve: caller-body state.
fn edge_without_curve(id: EdgeId) -> SolidError {
    SolidError::blend_at(OP, BlendFailure::EdgeWithoutCurve, EntityRef::Edge(id))
}

/// `lSteps`: the steps along an edge or the search.
const STEPS: usize = 32;

/// `smos_Max` of two doubles.
fn smos_max(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// `smos_Min` of two doubles.
fn smos_min(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// Radians to degrees factor.
const RAD_TO_DEG: f64 = 180.0 / PI;

/// Degrees to radians factor.
const DEG_TO_RAD: f64 = PI / 180.0;

/// The analytic spine and normal fan of an edge support (`OffsetSurface(-sigma r, pipe)` where
/// the offset collapses `pipe` onto its 1D spine curve, so every point drop onto the collapsed
/// surface is singular across the fan). Evaluating the spine and clamping the direction into
/// the normal fan gives a continuous signed distance `(c - f) . n_fan` in closed form instead
/// of degenerate 2D global point solves on the collapsed offset surface.
#[derive(Debug, Clone, Copy)]
enum EdgeSpine {
    /// Circular spine of a torus pipe (`FanParameter::V`).
    Circle {
        origin: Point3,
        x: Vec3,
        y: Vec3,
        z: Vec3,
        major: f64,
        fan_mid: f64,
        fan_half: f64,
        /// `(cos, sin)` of the lower and upper fan boundary angles in the `(rho, z)` tube plane.
        lo_cs: (f64, f64),
        hi_cs: (f64, f64),
    },
    /// Straight spine segment of a cylindrical pipe (`FanParameter::U`).
    Line {
        origin: Point3,
        x: Vec3,
        y: Vec3,
        z: Vec3,
        z_min: f64,
        z_max: f64,
        fan_mid: f64,
        fan_half: f64,
        /// Unit normals at the lower and upper fan boundaries in the `(x, y)` plane.
        n_lo: Vec3,
        n_hi: Vec3,
    },
}

impl EdgeSpine {
    /// Extracts the collapsed pipe's spine and fan when `base` is an edge support for `fan`.
    fn from_surface(
        base: &Surface,
        fan: FanParameter,
        nat: &Extent2d,
        domain: &Extent2d,
    ) -> Option<Self> {
        let SurfaceKind::OffsetSurface(off) = base.kind() else {
            return None;
        };
        let d = off.offset_distance().abs();
        match (fan, off.base_surface().kind()) {
            (FanParameter::V, SurfaceKind::Torus(torus))
                if !torus.base().swap_uv()
                    && !torus.inside_out()
                    && torus.major_radius() > 0.0
                    && (torus.minor_radius() - d).abs()
                        <= EFF_ZERO_SQRT * (1.0 + torus.minor_radius()) =>
            {
                let pos = torus.base().position();
                let step = torus.base().step_uv_domain();
                let fan_lo = step.min().y;
                let fan_hi = step.max().y;
                let fan_span = fan_hi - fan_lo;
                let major = torus.major_radius();
                if !(major.is_finite()
                    && major > 0.0
                    && fan_span.is_finite()
                    && fan_span > 0.0
                    && fan_span < 360.0)
                {
                    return None;
                }
                let lo_rad = fan_lo * DEG_TO_RAD;
                let hi_rad = fan_hi * DEG_TO_RAD;
                Some(Self::Circle {
                    origin: pos.origin(),
                    x: pos.x_axis(),
                    y: pos.y_axis(),
                    z: pos.z_axis(),
                    major,
                    fan_mid: fan_lo + 0.5 * fan_span,
                    fan_half: 0.5 * fan_span,
                    lo_cs: (det::cos(lo_rad), det::sin(lo_rad)),
                    hi_cs: (det::cos(hi_rad), det::sin(hi_rad)),
                })
            }
            (FanParameter::U, SurfaceKind::Cone(cone))
                if cone.is_cylinder()
                    && !cone.rev().swap_uv()
                    && (cone.base_radius() - d).abs()
                        <= EFF_ZERO_SQRT * (1.0 + cone.base_radius()) =>
            {
                let pos = cone.rev().position();
                let step = cone.rev().step_uv_domain();
                let fan_lo = step.min().x;
                let fan_hi = step.max().x;
                let fan_span = fan_hi - fan_lo;
                if !(fan_span.is_finite() && fan_span > 0.0 && fan_span < 360.0) {
                    return None;
                }
                let v_len = nat.max().y - nat.min().y;
                let (z0, z1) = if v_len > EFF_ZERO {
                    let h = cone.top_height() - cone.bot_height();
                    let map = |v: f64| cone.bot_height() + (v - nat.min().y) / v_len * h;
                    (map(domain.min().y), map(domain.max().y))
                } else {
                    (cone.bot_height(), cone.top_height())
                };
                if !(z0.is_finite() && z1.is_finite()) {
                    return None;
                }
                let (x, y) = (pos.x_axis(), pos.y_axis());
                let lo_rad = fan_lo * DEG_TO_RAD;
                let hi_rad = fan_hi * DEG_TO_RAD;
                Some(Self::Line {
                    origin: pos.origin(),
                    x,
                    y,
                    z: pos.z_axis(),
                    z_min: smos_min(z0, z1),
                    z_max: smos_max(z0, z1),
                    fan_mid: fan_lo + 0.5 * fan_span,
                    fan_half: 0.5 * fan_span,
                    n_lo: x * det::cos(lo_rad) + y * det::sin(lo_rad),
                    n_hi: x * det::cos(hi_rad) + y * det::sin(hi_rad),
                })
            }
            _ => None,
        }
    }

    /// Distance `||c - f||` to the spine and signed distance `(c - f) . nj` along the unit fan
    /// normal `nj` closest in angle to `c - f`: exact Euclidean distance inside the fan and
    /// exact signed distance to the adjacent face's tangent plane outside it. Well-defined even
    /// on a circle's axis (where every spine point is equidistant with `dr = -major`).
    fn distance_and_signed(&self, c: Point3) -> (f64, f64) {
        match *self {
            Self::Circle {
                origin,
                x,
                y,
                z,
                major,
                fan_mid,
                fan_half,
                lo_cs,
                hi_cs,
            } => {
                let w = c - origin;
                let (wx, wy, wz) = (w.dot(x), w.dot(y), w.dot(z));
                let r_c = det::hypot(wx, wy);
                let dr = r_c - major;
                let dist = det::hypot(dr, wz);
                if !(dist > EFF_ZERO) {
                    return (0.0, 0.0);
                }
                let phi = det::atan2(wz, dr) * RAD_TO_DEG;
                let diff = (phi - fan_mid + 180.0).rem_euclid(360.0) - 180.0;
                let signed = if diff.abs() <= fan_half {
                    dist
                } else if diff < 0.0 {
                    dr * lo_cs.0 + wz * lo_cs.1
                } else {
                    dr * hi_cs.0 + wz * hi_cs.1
                };
                (dist, signed)
            }
            Self::Line {
                origin,
                x,
                y,
                z,
                z_min,
                z_max,
                fan_mid,
                fan_half,
                n_lo,
                n_hi,
            } => {
                let w = c - origin;
                let (wx, wy, wz) = (w.dot(x), w.dot(y), w.dot(z));
                let z_clamped = smos_max(z_min, smos_min(z_max, wz));
                let foot = origin + z * z_clamped;
                let d = c - foot;
                let dist = c.distance(foot);
                let r_xy = det::hypot(wx, wy);
                if !(r_xy > EFF_ZERO) {
                    return (dist, 0.0);
                }
                let phi = det::atan2(wy, wx) * RAD_TO_DEG;
                let diff = (phi - fan_mid + 180.0).rem_euclid(360.0) - 180.0;
                let signed = if diff.abs() <= fan_half {
                    r_xy
                } else if diff < 0.0 {
                    d.dot(n_lo)
                } else {
                    d.dot(n_hi)
                };
                (dist, signed)
            }
        }
    }

    /// Unique closest point on the spine to `c`, or `None` on a circle's axis.
    fn foot(&self, c: Point3) -> Option<Point3> {
        match *self {
            Self::Circle {
                origin,
                x,
                y,
                major,
                ..
            } => {
                let w = c - origin;
                let (wx, wy) = (w.dot(x), w.dot(y));
                let r_c = det::hypot(wx, wy);
                if !(r_c > EFF_ZERO) {
                    return None;
                }
                let rho_hat = (x * wx + y * wy) * (1.0 / r_c);
                Some(origin + rho_hat * major)
            }
            Self::Line {
                origin,
                z,
                z_min,
                z_max,
                ..
            } => {
                let wz = (c - origin).dot(z);
                Some(origin + z * smos_max(z_min, smos_min(z_max, wz)))
            }
        }
    }
}

/// Prepared per-solver data reused across repeated [`ball_touching`] / [`ball_through_at`]
/// queries along boundary edges: avoids re-cloning both base surfaces, recomputing their
/// extended domains, and re-fetching the filleted edge's curve on every sample.
pub(super) struct BallSearch {
    bases: [Surface; 2],
    domains: [Extent2d; 2],
    radii: [f64; 2],
    rolled_edges: [Option<RolledEdge>; 2],
    spines: [Option<EdgeSpine>; 2],
    approx_tol_3d: f64,
    edge: Option<(crate::curve::curve::Curve, Extent1d, bool)>,
}

impl BallSearch {
    /// Prepares the solver's base surfaces, extended domains, and analytic edge spines once.
    ///
    /// # Errors
    /// `SM_ERR_NULL_POINTER` without both offset surfaces; those of the domain setup.
    pub(super) fn prepare(k: &Kernel, solver: &mut SolverObject) -> Result<Self> {
        let (bases, radii, rolled_edges, approx_tol_3d) = {
            let base = solver.base();
            let s0 = base.surface(0)?.ok_or_else(offset_surface_missing)?;
            let s1 = base.surface(1)?.ok_or_else(offset_surface_missing)?;
            (
                [
                    s0.surface.base_surface().clone(),
                    s1.surface.base_surface().clone(),
                ],
                [
                    s0.surface.offset_distance().abs(),
                    s1.surface.offset_distance().abs(),
                ],
                base.rolled_edges,
                base.approx_tol_3d,
            )
        };
        let nats = [
            bases[0].natural_uv_domain_with_nurb(k)?,
            bases[1].natural_uv_domain_with_nurb(k)?,
        ];
        let mut domains = nats;
        {
            let ops = ops_of(solver);
            for (base, domain) in bases.iter().zip(domains.iter_mut()) {
                ops.setup_offset_extension(k, base, domain)?;
            }
        }
        let spines = [
            rolled_edges[0]
                .and_then(|r| EdgeSpine::from_surface(&bases[0], r.fan, &nats[0], &domains[0])),
            rolled_edges[1]
                .and_then(|r| EdgeSpine::from_surface(&bases[1], r.fan, &nats[1], &domains[1])),
        ];
        Ok(Self {
            bases,
            domains,
            radii,
            rolled_edges,
            spines,
            approx_tol_3d,
            edge: None,
        })
    }

    /// Prepares [`Self::prepare`] together with the filleted edge's evaluation curve and
    /// interval for [`Self::ball_through_at`].
    ///
    /// # Errors
    /// Those of [`Self::prepare`] and the filleted edge lookups.
    pub(super) fn prepare_with_edge(
        k: &Kernel,
        target: &Brep,
        solver: &mut SolverObject,
    ) -> Result<Self> {
        let mut search = Self::prepare(k, solver)?;
        let edgeuse = solver.base().edgeuse(0)?.ok_or_else(|| {
            SolidError::blend_solver(OP, SolverFailure::SolverEdgeUseMissing { index: 0 })
        })?;
        let e = eu::edge(target, edgeuse)?.ok_or_else(|| edgeuse_without_edge(edgeuse))?;
        let curve = edge::evaluation_curve(target, e)?
            .ok_or_else(|| edge_without_curve(e))?
            .clone();
        let ivl = edge::interval(target, e)?;
        let closed = edge::is_closed(target, e)?;
        search.edge = Some((curve, ivl, closed));
        Ok(search)
    }

    /// `Toward`: the point of face `rail`'s surface at `uv` (past the base's domain, on its
    /// extension) and the normal toward the ball there, `(offset - base) / r`.
    fn toward(
        &self,
        k: &Kernel,
        solver: &mut SolverObject,
        rail: usize,
        uv: Point2,
    ) -> Result<(Point3, Vec3)> {
        let base = self
            .bases
            .get(rail)
            .ok_or_else(|| null_defect(RAIL_IS_A_FACE))?;
        let mut on = base.evaluate_point(k, uv)?;
        let slot = solver
            .base_mut()
            .surface_mut(rail)?
            .ok_or_else(|| null_defect(SURFACES_CHECKED))?;
        let off = slot.surface.surface.evaluate_point_extending(k, uv)?;
        if let Some(extended) = slot.surface.surface.extended_base_surface() {
            if !base.natural_uv_domain_with_nurb(k)?.contains_point(uv, 0.0)
                && extended
                    .natural_uv_domain_with_nurb(k)?
                    .contains_point(uv, 0.0)
            {
                on = extended.evaluate_point(k, uv)?;
            }
        }
        let r = self.radii.get(rail).copied().unwrap_or(0.0);
        Ok((on, (off - on) / r))
    }

    /// [`ball_touching`] reusing this prepared solver state.
    pub(super) fn ball_touching(
        &self,
        k: &Kernel,
        solver: &mut SolverObject,
        lk: usize,
        q: Point3,
        max: f64,
        ratio: Option<[f64; 2]>,
    ) -> Result<Option<(f64, f64, Point3)>> {
        if lk > 1 {
            return Err(SolidError::blend(
                OP,
                BlendFailure::SolverFaceIndexInvalid { index: lk },
            ));
        }
        let ratio = ratio.unwrap_or([1.0, 1.0]);
        let lj = 1 - lk;
        if !(self.radii[0] > EFF_ZERO) || !(self.radii[1] > EFF_ZERO) {
            return Ok(None);
        }
        // A side rolled onto a sharp edge has a fan of normals rather than a single face normal
        // ray from `q`.
        if self.rolled_edges.get(lk).copied().flatten().is_some() {
            return Ok(None);
        }
        let (ratio_k, ratio_j) = (
            ratio.get(lk).copied().unwrap_or(1.0),
            ratio.get(lj).copied().unwrap_or(1.0),
        );
        // A negative ratio is a conic's offset past its face (an acute wedge with unequal
        // setbacks, #31223): the centre lies on the far side of that face from the other one,
        // so the side of it that `h` must start on is the other, and `h` is turned over. Each
        // offset's length is its ratio's size; with both positive nothing changes, bit for bit.
        let side_j = if ratio_j < 0.0 { -1.0 } else { 1.0 };
        let (ratio_k, ratio_j) = (ratio_k.abs(), ratio_j.abs());
        let reach = max * (ratio_k + ratio_j);
        let (Some(base_k), Some(domain_k)) = (self.bases.get(lk), self.domains.get(lk)) else {
            return Err(null_defect(RAIL_IS_A_FACE));
        };

        // When the other side rolled onto a sharp edge, evaluate its collapsed pipe's spine and
        // normal fan in closed form instead of running degenerate 2D global drops.
        if let Some(spine) = self.spines.get(lj).copied().flatten() {
            k.check_cancelled(OP)?;
            let (dist0, signed0) = spine.distance_and_signed(q);
            let h_0 = side_j * signed0;
            if dist0 > 2.0 * reach + self.approx_tol_3d {
                return Ok(None);
            }
            if !(h_0 > 0.0) {
                return Ok(None);
            }
            k.check_cancelled(OP)?;
            let drop =
                base_k.drop_point::<NoObject>(k, q, domain_k, &DropPointOptions::default())?;
            if !drop.success {
                return Ok(None);
            }
            let (_, n) = self.toward(k, solver, lk, drop.result_uv)?;
            if !(n.x.is_finite() && n.y.is_finite() && n.z.is_finite()) {
                return Ok(None);
            }
            let mut h_edge = |rho: f64| -> Result<Option<f64>> {
                let c = q + n * (rho * ratio_k);
                let (_, signed) = spine.distance_and_signed(c);
                Ok(Some(side_j * (signed - rho * ratio_j)))
            };
            let mut lo = 0.0;
            let mut h_lo = h_0;
            for i in 1..=STEPS {
                let hi = max * i as f64 / STEPS as f64;
                let Some(h_hi) = h_edge(hi)? else {
                    break;
                };
                if h_hi > 0.0 {
                    lo = hi;
                    h_lo = h_hi;
                    continue;
                }
                let Some(rho) = root_between(&mut h_edge, (lo, h_lo), (hi, h_hi))? else {
                    break;
                };
                let centre = q + n * (rho * ratio_k);
                let Some(foot) = spine.foot(centre) else {
                    break;
                };
                return Ok(Some((rho, q.distance(foot), centre)));
            }
            return Ok(None);
        }

        let (Some(base_j), Some(domain_j)) = (self.bases.get(lj), self.domains.get(lj)) else {
            return Err(null_defect(RAIL_IS_A_FACE));
        };
        k.check_cancelled(OP)?;
        let foot0 = base_j.drop_point::<NoObject>(k, q, domain_j, &DropPointOptions::default())?;
        if !foot0.success {
            return Ok(None); // as `h` at rho = 0 finds it
        }
        let (f0, nj0) = self.toward(k, solver, lj, foot0.result_uv)?;
        if q.distance(f0) > 2.0 * reach + self.approx_tol_3d {
            return Ok(None);
        }
        // Reuse the rho = 0 drop on `base_j` directly instead of dropping `q` a second time.
        let h_0 = side_j * (q - f0).dot(nj0);
        if !(h_0 > 0.0) {
            return Ok(None); // q not on the ball's side of the other face
        }
        k.check_cancelled(OP)?;
        let drop = base_k.drop_point::<NoObject>(k, q, domain_k, &DropPointOptions::default())?;
        if !drop.success {
            return Ok(None);
        }
        let (_, n) = self.toward(k, solver, lk, drop.result_uv)?;
        if !(n.x.is_finite() && n.y.is_finite() && n.z.is_finite()) {
            return Ok(None);
        }
        let mut guess = Some(foot0.result_uv);
        let mut foot_at = f0;
        // h(rho) = <c - f, n'> - rho: `None` where c drops on no point of the other face
        let mut h = |solver: &mut SolverObject, rho: f64| -> Result<Option<f64>> {
            let c = q + n * (rho * ratio_k);
            k.check_cancelled(OP)?;
            let foot = base_j.drop_point::<NoObject>(
                k,
                c,
                domain_j,
                &DropPointOptions {
                    guess_uv: guess,
                    ..DropPointOptions::default()
                },
            )?;
            if !foot.success {
                return Ok(None);
            }
            guess = Some(foot.result_uv);
            let (f, nj) = self.toward(k, solver, lj, foot.result_uv)?;
            let value = side_j * ((c - f).dot(nj) - rho * ratio_j);
            foot_at = f;
            Ok(Some(value))
        };
        let mut lo = 0.0;
        let mut h_lo = h_0;
        let mut first = 1;
        // over a plane `h` is a line from `h_0`: where it stays above 0 there is no ball, and
        // else the steps before its root are above 0
        if matches!(base_j.kind(), SurfaceKind::Plane(_)) {
            let falls = ratio_j - side_j * ratio_k * n.dot(nj0);
            if h_0 - max * falls > 1.0e-9 * (1.0 + q.max_dimension() + reach) {
                return Ok(None);
            }
            // (a cast of a number out of range is held to the range)
            let before = ((h_0 / falls * STEPS as f64 / max).floor() as usize).min(STEPS);
            if before > 1 {
                let at = max * (before - 1) as f64 / STEPS as f64;
                if let Some(h_at) = h(solver, at)?.filter(|&h_at| h_at > 0.0) {
                    lo = at;
                    h_lo = h_at;
                    first = before;
                }
            }
        }
        for i in first..=STEPS {
            let hi = max * i as f64 / STEPS as f64;
            let Some(h_hi) = h(solver, hi)? else {
                break;
            };
            if h_hi > 0.0 {
                lo = hi;
                h_lo = h_hi;
                continue;
            }
            let Some(rho) = root_between(&mut |rho| h(solver, rho), (lo, h_lo), (hi, h_hi))? else {
                break;
            };
            // the fork's pdChord: h at rho again for its foot
            let _ = h(solver, rho)?;
            let chord = q.distance(foot_at);
            return Ok(Some((rho, chord, q + n * (rho * ratio_k))));
        }
        Ok(None)
    }

    /// [`ball_through_at`] reusing this prepared solver and filleted-edge state.
    pub(super) fn ball_through_at(
        &self,
        k: &Kernel,
        target: &Brep,
        solver: &mut SolverObject,
        lk: usize,
        q: Point3,
        max: f64,
        ratio: Option<[f64; 2]>,
    ) -> Result<Option<(f64, f64, f64)>> {
        let Some((rho, chord, centre)) = self.ball_touching(k, solver, lk, q, max, ratio)? else {
            return Ok(None);
        };
        let on_edge = |curve: &crate::curve::curve::Curve, ivl: Extent1d, closed: bool| {
            let dropped = curve.drop_point(
                k,
                &ivl,
                centre,
                None,
                EFF_ZERO,
                None,
                SolverOperation::Minimize,
            )?;
            let ends = 1.0e-9 * (1.0 + ivl.length());
            let found = dropped.success
                && (closed
                    || (dropped.parameter > ivl.min() + ends
                        && dropped.parameter < ivl.max() - ends));
            Ok(found.then_some((rho, chord, dropped.parameter)))
        };
        if let Some((curve, ivl, closed)) = &self.edge {
            return on_edge(curve, *ivl, *closed);
        }
        let edgeuse = solver.base().edgeuse(0)?.ok_or_else(|| {
            SolidError::blend_solver(OP, SolverFailure::SolverEdgeUseMissing { index: 0 })
        })?;
        let e = eu::edge(target, edgeuse)?.ok_or_else(|| edgeuse_without_edge(edgeuse))?;
        let curve = edge::evaluation_curve(target, e)?.ok_or_else(|| edge_without_curve(e))?;
        let ivl = edge::interval(target, e)?;
        let closed = edge::is_closed(target, e)?;
        on_edge(&curve, ivl, closed)
    }

    /// [`ball_through`] reusing this prepared solver and filleted-edge state.
    pub(super) fn ball_through(
        &self,
        k: &Kernel,
        target: &Brep,
        solver: &mut SolverObject,
        lk: usize,
        q: Point3,
        max: f64,
        ratio: Option<[f64; 2]>,
    ) -> Result<Option<(f64, f64)>> {
        Ok(self
            .ball_through_at(k, target, solver, lk, q, max, ratio)?
            .map(|(rho, chord, _)| (rho, chord)))
    }
}

/// `sm_BallThrough(rSolver, lK, crQ, dMax, ..., pdRatio, pdChord)`: the radius `rho` of the
/// ball of this solver's kind that touches its face `lk` at `q` and its other face, the
/// least in `(0, max]` (the faces' offsets `rho` times `ratio`, both 1 for a ball), with the
/// distance between its two contacts; `None` where none does, or where its centre lies past
/// an end of the filleted edge. The solver's offsets stay at their own distances.
///
/// `target` holds the solver's edge use.
///
/// # Errors
///
/// Those of the drops and evaluations; `SM_ERR_NULL_POINTER` without both offset surfaces
/// ([`SolverFailure::OffsetSurfaceMissing`]), the solver's edge use
/// ([`SolverFailure::SolverEdgeUseMissing`]) or an edge curve;
/// [`BlendFailure::SolverFaceIndexInvalid`](crate::error::blend::BlendFailure::SolverFaceIndexInvalid)
/// for `lk` past 1.
pub fn ball_through(
    k: &Kernel,
    target: &Brep,
    solver: &mut SolverObject,
    lk: usize,
    q: Point3,
    max: f64,
    ratio: Option<[f64; 2]>,
) -> Result<Option<(f64, f64)>> {
    Ok(ball_through_at(k, target, solver, lk, q, max, ratio)?.map(|(rho, chord, _)| (rho, chord)))
}

/// [`ball_through`], with the filleted edge's parameter where the ball's centre lies square
/// to it.
fn ball_through_at(
    k: &Kernel,
    target: &Brep,
    solver: &mut SolverObject,
    lk: usize,
    q: Point3,
    max: f64,
    ratio: Option<[f64; 2]>,
) -> Result<Option<(f64, f64, f64)>> {
    if lk > 1 {
        return Err(SolidError::blend(
            OP,
            BlendFailure::SolverFaceIndexInvalid { index: lk },
        ));
    }
    let search = BallSearch::prepare(k, solver)?;
    search.ball_through_at(k, target, solver, lk, q, max, ratio)
}

/// [`ball_through`]'s ball without its test against the filleted edge's ends: its radius, the
/// distance between its two contacts and its centre, which may lie past an end.
fn ball_touching(
    k: &Kernel,
    solver: &mut SolverObject,
    lk: usize,
    q: Point3,
    max: f64,
    ratio: Option<[f64; 2]>,
) -> Result<Option<(f64, f64, Point3)>> {
    if lk > 1 {
        return Err(SolidError::blend(
            OP,
            BlendFailure::SolverFaceIndexInvalid { index: lk },
        ));
    }
    let search = BallSearch::prepare(k, solver)?;
    search.ball_touching(k, solver, lk, q, max, ratio)
}

/// Not the fork's: the fork's root of `h` between `a` and `b` (`h(a) > 0 >= h(b)`, their values
/// given), found in fewer evaluations. The fork bisected 60 times, one evaluation each (on a
/// pair of planes, a drop and two evaluations), to the resolution of the doubles: halving
/// stalls at adjacent doubles after some 47 of them, and the answer is the middle of the last
/// bracket. Here a bracket `[ra, rb]` of the same sign change is first narrowed to `2 eps`
/// (`eps = 2 EPSILON b`) by regula falsi with the Illinois rule (the value kept at an end the
/// last two steps did not move is halved), each point moved no further from the bracket's
/// middle than leaves it as narrow as halving would after as many steps, plus one (the
/// projection of the ITP search: Oliveira and Takahashi, ACM TOMS 47, 2020), and at least
/// `eps` inside it; that takes a few evaluations where `h` is smooth, never more than halving
/// to `2 eps` plus one. Then the fork's 60 halvings are replayed: a middle at or below `ra`
/// takes `h > 0`, one at or above `rb` takes `h <= 0` (as `h` has them where its sign changes
/// once in `[a, b]`), and only a middle inside `(ra, rb)` is evaluated, narrowing it; inside
/// a bracket of `2 eps`, a handful of doubles, that is a few more. So the answer is the
/// fork's own wherever `h` changes sign once between `a` and `b`, bit for bit, and its
/// refusals name the same sizes. `None` where `h` has no value at a point it is asked at, as
/// for the bisection.
///
/// # Errors
/// Those of `h`.
fn root_between(
    h: &mut dyn FnMut(f64) -> Result<Option<f64>>,
    (a, fa): (f64, f64),
    (b, fb): (f64, f64),
) -> Result<Option<f64>> {
    root_of_halvings(h, (a, fa), (b, fb), 60)
}

/// [`root_between`] for a bisection of `halvings` halvings of `[a, b]` (the fork's 60 there):
/// the bracket is narrowed only as far as those halvings resolve, `2 eps` with `eps` the larger
/// of `2 EPSILON b` and the last halving's half width, then the halvings are replayed, so the
/// answer is that bisection's own, bit for bit, wherever `h` changes sign once in `[a, b]`.
///
/// # Errors
/// Those of `h`.
fn root_of_halvings(
    h: &mut dyn FnMut(f64) -> Result<Option<f64>>,
    (a, fa): (f64, f64),
    (b, fb): (f64, f64),
    halvings: u32,
) -> Result<Option<f64>> {
    let last = (b - a) * det::powi(0.5_f64, i32::try_from(halvings).unwrap_or(i32::MAX)) * 0.5;
    let eps = smos_max(2.0 * f64::EPSILON * b.abs(), last);
    let Some((mut ra, mut rb)) = narrowed(h, (a, fa), (b, fb), eps)? else {
        return Ok(None);
    };
    // the halvings of [a, b], evaluating only inside (ra, rb)
    let (mut lo, mut hi) = (a, b);
    for _ in 0..halvings {
        let mid = 0.5 * (lo + hi);
        let above = if mid <= ra {
            true
        } else if mid >= rb {
            false
        } else {
            let Some(h_mid) = h(mid)? else {
                return Ok(None);
            };
            if h_mid > 0.0 {
                ra = mid;
                true
            } else {
                rb = mid;
                false
            }
        };
        if above {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(Some(0.5 * (lo + hi)))
}

/// [`root_between`]'s first stage: a bracket `[a, b]` of the root of `h` (`h(a) > 0 >= h(b)`)
/// no wider than `2 eps` (`eps = 2 EPSILON b` for [`root_between`]), by Illinois regula falsi
/// with the ITP projection, in at most as many evaluations as halving to that width takes,
/// plus one. `None` where `h` has no value at a point it is asked at.
///
/// # Errors
/// Those of `h`.
fn narrowed(
    h: &mut dyn FnMut(f64) -> Result<Option<f64>>,
    (mut a, mut fa): (f64, f64),
    (mut b, mut fb): (f64, f64),
    eps: f64,
) -> Result<Option<(f64, f64)>> {
    let w0 = b - a;
    // halving's count to a bracket of 2 eps, plus one; `scale` is eps 2^(that count): the
    // projection's radius about the middle is `scale - width / 2`, `scale` halved each step
    let (mut most, mut halved, mut scale) = (1_usize, w0, 2.0 * eps);
    while halved > 2.0 * eps && most <= ITP_MOST {
        halved *= 0.5;
        scale *= 2.0;
        most += 1;
    }
    let mut last = 0_i8;
    for _ in 0..most {
        let width = b - a;
        if !(width > 2.0 * eps) {
            break;
        }
        let middle = 0.5 * (a + b);
        let reach = (scale - 0.5 * width).max(0.0);
        scale *= 0.5;
        let mut x = (fa * b - fb * a) / (fa - fb);
        if !x.is_finite() {
            x = middle;
        }
        // into [middle - reach, middle + reach], then at least eps inside the bracket
        x = x.min(middle + reach).max(middle - reach);
        x = x.min(b - eps).max(a + eps);
        let Some(fx) = h(x)? else {
            return Ok(None);
        };
        if fx > 0.0 {
            a = x;
            fa = fx;
            if last > 0 {
                fb *= 0.5;
            }
            last = 1;
        } else {
            b = x;
            fb = fx;
            if last < 0 {
                fa *= 0.5;
            }
            last = -1;
        }
    }
    Ok(Some((a, b)))
}

/// The most halvings [`root_between`] allows for: a bracket as wide as `b` to `4 EPSILON b`
/// takes 51.
const ITP_MOST: usize = 64;

/// Not the fork's (#20314): the radius at which the corner of two constant balls `a` and `b`
/// that roll on one face, meeting at `corner`, leaves that face: the ball of that radius
/// touching the face at a point of its boundary (an edge not at the corner, nor blended) and
/// the other face of each, `a`'s and `b`'s ([`ball_through`] of each through that point,
/// equal there), the least over the boundary. It is the corner's own contact with the face,
/// placed on the face's boundary; [`largest_size_on_its_faces`] sizes each rail alone and
/// skips the side edges at its ends, which this contact runs onto. `None` where the two do not
/// share a face, or no boundary point holds the two balls as one.
///
/// # Errors
///
/// Those of [`ball_through`] and the topology lookups.
pub fn corner_leaves_face(
    k: &Kernel,
    target: &Brep,
    a: &mut SolverObject,
    b: &mut SolverObject,
    corner: VertexId,
) -> Result<Option<f64>> {
    let faces_of = |s: &SolverObject| -> Result<[Option<FaceId>; 2]> {
        let mut out = [None, None];
        for (rail, slot) in out.iter_mut().enumerate() {
            if let Some(edgeuse) = s.base().edgeuse(rail)? {
                *slot = eu::face(target, edgeuse)?;
            }
        }
        Ok(out)
    };
    let blended_of = |s: &SolverObject| -> Result<Option<EdgeId>> {
        match s.base().edgeuse(0)? {
            Some(edgeuse) => eu::edge(target, edgeuse),
            None => Ok(None),
        }
    };
    let (fa, fb) = (faces_of(a)?, faces_of(b)?);
    let mut shared = None;
    for (ra, f) in fa.iter().enumerate() {
        let Some(f) = f else { continue };
        if let Some(rb) = fb.iter().position(|g| *g == Some(*f)) {
            shared = Some((*f, ra, rb));
            break;
        }
    }
    let Some((face, ra, rb)) = shared else {
        return Ok(None);
    };
    let Some(radius) = a
        .base()
        .surface(0)?
        .map(|s| s.surface.offset_distance().abs())
    else {
        return Ok(None);
    };
    // the bound is looked for up to twice the blend's own size, as for a rail alone
    let max = 2.0 * radius;
    let blended = [blended_of(a)?, blended_of(b)?];
    let search_a = BallSearch::prepare_with_edge(k, target, a)?;
    let search_b = BallSearch::prepare_with_edge(k, target, b)?;
    let mut found: Option<f64> = None;
    for e in crate::topology::face::p4::edges(target, face, None, false, None)? {
        if blended.contains(&Some(e)) {
            continue;
        }
        let p0 = edge::vertex(target, e)?;
        let p1 = edge::other_vertex(target, e, p0)?;
        if p0 == Some(corner) || p1 == Some(corner) {
            continue;
        }
        let Some(curve) = edge::evaluation_curve(target, e)? else {
            continue;
        };
        let curve = curve.clone();
        let ivl = edge::interval(target, e)?;
        // the two balls through the boundary point at t: their radii's difference and mean
        let gap =
            |a: &mut SolverObject, b: &mut SolverObject, t: f64| -> Result<Option<(f64, f64)>> {
                let q = curve.evaluate_point(k, ivl.evaluate(smos_max(0.0, smos_min(1.0, t))))?;
                let x = search_a.ball_through(k, target, a, ra, q, max, None)?;
                let y = search_b.ball_through(k, target, b, rb, q, max, None)?;
                Ok(match (x, y) {
                    (Some((x, _)), Some((y, _))) => Some((x - y, 0.5 * (x + y))),
                    _ => None,
                })
            };
        let mut previous: Option<(f64, f64)> = None;
        for j in 0..=STEPS {
            let t = j as f64 / STEPS as f64;
            let here = gap(a, b, t)?.map(|(d, _)| (t, d));
            if let (Some((t0, d0)), Some((t1, d1))) = (previous, here) {
                if d0 == 0.0 || d0.signum() != d1.signum() {
                    // bisect the sign change of the difference: there the two balls are one
                    let (mut lo, mut hi, mut dlo) = (t0, t1, d0);
                    let mut rho = None;
                    for _ in 0..60 {
                        let mid = 0.5 * (lo + hi);
                        let Some((d, mean)) = gap(a, b, mid)? else {
                            break;
                        };
                        rho = Some(mean);
                        if d == 0.0 {
                            break;
                        }
                        if d.signum() == dlo.signum() {
                            lo = mid;
                            dlo = d;
                        } else {
                            hi = mid;
                        }
                    }
                    if let Some(rho) = rho {
                        if found.is_none_or(|r| rho < r) {
                            found = Some(rho);
                        }
                    }
                }
            }
            previous = here;
        }
    }
    Ok(found)
}

/// How [`largest_size_on_its_faces`] sizes a solver's blend: what the size measures, the
/// ratio of its two offsets to it, the largest size looked for, and its two edge uses (each
/// on the face its rail of that index rolls on).
struct Sizing {
    kind: FitKind,
    ratio: [f64; 2],
    max: f64,
    edgeuses: [EdgeuseId; 2],
    /// Not upstream (T-7073): a chamfer whose equal setback is held at every station, that
    /// setback. Its ball through a boundary point is sized by the setback it holds there
    /// ([`held_setback`]) over this one: a [`FitKind::Scale`] factor.
    station: Option<f64>,
}

/// Not upstream (T-7073): the setback a chamfer held at every station takes where its ball
/// of radius `rho` touches both faces with its feet `chord` apart. The feet's normals turn
/// by the wedge's supplement, so `chord = 2 rho cos(w / 2)` and the setback in both tangent
/// planes is `rho / tan(w / 2)` (`ChamferDefinition::station_offsets` inverted). `None` where
/// the chord is not shorter than the ball's diameter (no wedge).
fn held_setback(rho: f64, chord: f64) -> Option<f64> {
    let c = chord / (2.0 * rho);
    let s2 = 1.0 - c * c;
    (rho > 0.0 && c > 0.0 && s2 > 0.0).then(|| rho * c / s2.sqrt())
}

/// The [`Sizing`] of `solver`'s blend (the head of `SmFilletSolver::LargestSizeOnItsFaces`):
/// a ball by its radius, a chord blend by its chord, two offsets by one factor on both.
/// `None` for a radius law (no single size), a solver of another kind, or one without its
/// edge uses or offset surfaces.
///
/// # Errors
///
/// Those of the solver's lookups.
fn sizing_of(solver: &SolverObject) -> Result<Option<Sizing>> {
    let mut kind = FitKind::Radius;
    let base = solver.base();
    let (Some(eu0), Some(eu1)) = (base.edgeuse(0)?, base.edgeuse(1)?) else {
        return Ok(None);
    };
    let off = match (base.surface(0)?, base.surface(1)?) {
        (Some(a), Some(b)) => [
            a.surface.offset_distance().abs(),
            b.surface.offset_distance().abs(),
        ],
        _ => return Ok(None),
    };
    let mut ratio = [1.0, 1.0];
    // the bound is looked for up to twice the blend's own size (5e8c9c1)
    let mut max = 2.0 * off[0];
    let mut station = None;
    let solver_type = solver.solver_type()?;
    let (rolls, on_edge) = rolls_a_ball(solver);
    if rolls {
        if on_edge {
            return Ok(None); // a radius law: no single size
        }
    } else if solver_type == FilletSolverType::ConstDist && base.station_size().is_none() {
        kind = FitKind::Chord; // a ball of any radius, sized by its chord
        max = 20.0 * smos_max(off[0], off[1]);
    } else if let (FilletSolverType::ConstDist, Some([a, b])) =
        (solver_type, base.station_setbacks())
    {
        // (T-7073) an equal setback held at every station: sized by the setback its ball
        // holds where it touches the boundary, as a factor of its own. Two setbacks that
        // differ are not sized here yet (their ratio of offsets follows the wedge).
        if a != b || !(a > 0.0) {
            return Ok(None);
        }
        kind = FitKind::Scale;
        station = Some(a);
        max = 20.0 * smos_max(off[0], off[1]);
    } else if solver_type == FilletSolverType::ConstRadius && off[0] > 0.0 && off[1] > 0.0 {
        kind = FitKind::Scale; // both offsets scaled together
                               // a conic's offsets signed in its wedge: one past its face is negative (#31223)
        ratio = match &base.chamfer {
            Some(chamfer) => match chamfer.offsets() {
                Ok([a, b]) => [off[0].copysign(a), off[1].copysign(b)],
                Err(_) => off,
            },
            None => off,
        };
        max = 2.0; // the factor, twice the blend's own (1), as for a ball
    } else {
        return Ok(None);
    }
    Ok(Some(Sizing {
        kind,
        ratio,
        max,
        edgeuses: [eu0, eu1],
        station,
    }))
}

/// Not the fork's (SolidCraft #27668): the size at which `solver`'s rail on its face `face`
/// passes through `q`, a point of that face's surface that may lie past an end of the
/// filleted edge (a rail runs on past the edge's ends to the faces that end the blend):
/// sized as [`largest_size_on_its_faces`] sizes a point of the face's boundary, without
/// its test of the ball's centre against the edge's ends. `None` where no ball up to twice
/// the blend's own size touches `q` and the other face, for a blend it does not size, a
/// rail rolled onto another face, or a face the solver does not roll on.
///
/// # Errors
///
/// Those of [`ball_through`]'s search and the topology lookups.
pub fn size_reaching(
    k: &Kernel,
    target: &Brep,
    solver: &mut SolverObject,
    face: FaceId,
    q: Point3,
) -> Result<Option<(f64, FitKind)>> {
    let Some(Sizing {
        kind,
        ratio,
        max,
        edgeuses,
        station,
    }) = sizing_of(solver)?
    else {
        return Ok(None);
    };
    if solver.base().rolled_faces.iter().any(Option::is_some) {
        return Ok(None);
    }
    let mut rail = None;
    for (lk, edgeuse) in edgeuses.into_iter().enumerate() {
        if eu::face(target, edgeuse)? == Some(face) {
            rail = Some(lk);
        }
    }
    let Some(lk) = rail else {
        return Ok(None);
    };
    Ok(
        ball_touching(k, solver, lk, q, max, Some(ratio))?.and_then(|(rho, chord, _)| {
            if let Some(own) = station {
                held_setback(rho, chord).map(|d| (d / own, kind))
            } else if kind == FitKind::Chord {
                Some((chord, kind))
            } else {
                Some((rho, kind))
            }
        }),
    )
}

/// Whether `a` and `b` are one surface, within `tolerance`: their directions within it, and
/// their points and sizes.
fn same_surface(
    a: crate::surface::implicit::Implicit,
    b: crate::surface::implicit::Implicit,
    tolerance: f64,
) -> bool {
    use crate::surface::implicit::Implicit;
    let along = |a: Vec3, b: Vec3| a.cross(b).length() <= tolerance;
    match (a, b) {
        (
            Implicit::Sphere { centre, radius },
            Implicit::Sphere {
                centre: c,
                radius: r,
            },
        ) => (centre - c).length() <= tolerance && (radius - r).abs() <= tolerance,
        (
            Implicit::Plane { origin, normal },
            Implicit::Plane {
                origin: o,
                normal: n,
            },
        ) => along(normal, n) && (origin - o).dot(n).abs() <= tolerance,
        (
            Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            },
            Implicit::Cone {
                origin: o,
                axis: x,
                radius: r,
                tan_angle: t,
            },
        ) => {
            // from `o` along its axis to the foot of `origin`: the axis passes there, and the
            // radius is `origin`'s
            let apart = origin - o;
            let up = apart.dot(x);
            let turned = if axis.dot(x) < 0.0 { -t } else { t };
            along(axis, x)
                && (apart - x * up).length() <= tolerance
                && (r + t * up - radius).abs() <= tolerance
                && (tan_angle - turned).abs() <= tolerance
        }
        (
            Implicit::Torus {
                centre,
                axis,
                major,
                minor,
            },
            Implicit::Torus {
                centre: c,
                axis: x,
                major: m,
                minor: n,
            },
        ) => {
            along(axis, x)
                && (centre - c).length() <= tolerance
                && (major - m).abs() <= tolerance
                && (minor - n).abs() <= tolerance
        }
        _ => false,
    }
}

/// Whether edge `e` only splits a surface: a seam (one face on both its sides), or an edge
/// between two faces of one surface ([`same_surface`]). The shape is smooth across it, and the
/// same shape has it elsewhere, or not at all.
///
/// # Errors
/// Those of the topology lookups and the seam test.
fn splits_one_surface(k: &Kernel, target: &mut Brep, e: EdgeId) -> Result<bool> {
    use crate::surface::implicit::AnalyticSupport;
    let faces = edge::faces(target, e, None)?;
    match faces.as_slice() {
        [_] => edge::is_seam(k, target, e),
        &[f, g] => {
            let implicit = |f: FaceId| -> Result<Option<_>> {
                Ok(crate::topology::face::p2::surface(target, f)?
                    .and_then(AnalyticSupport::of)
                    .map(|a| a.implicit()))
            };
            Ok(match (implicit(f)?, implicit(g)?) {
                (Some(a), Some(b)) => same_surface(a, b, target.tolerance()),
                _ => false,
            })
        }
        _ => Ok(false),
    }
}

/// The pieces of edge `e`'s curve from `e` on past its end `at`, `e` first, and the vertex the
/// last one ends at. At a vertex with one other edge, that edge is `e`'s own curve run on between
/// the same two faces (#37799: a slanted rim is two edges that meet at its highest point). So is
/// the one other edge at a vertex where the second splits a surface ([`splits_one_surface`]),
/// split only by the surface's parameterisation.
///
/// # Errors
/// Those of the topology lookups and the seam test.
fn run_across_splits(
    k: &Kernel,
    target: &mut Brep,
    e: EdgeId,
    at: VertexId,
) -> Result<(Vec<EdgeId>, VertexId)> {
    use crate::blend::blend_corner::end::SIDE_EDGE_CHAIN_STEPS;
    let (mut pieces, mut at) = (vec![e], at);
    for _ in 0..SIDE_EDGE_CHAIN_STEPS {
        let last = pieces.last().copied().unwrap_or(e);
        let mut others = crate::topology::vertex::edges(target, at, None)?;
        others.retain(|&x| x != last);
        let next = match *others.as_slice() {
            [a] => a,
            [a, b] => match (
                splits_one_surface(k, target, a)?,
                splits_one_surface(k, target, b)?,
            ) {
                (true, false) => b,
                (false, true) => a,
                _ => break,
            },
            _ => break,
        };
        let (start, end) = edge::start_end_vertices(target, next)?;
        let far = if start == Some(at) { end } else { start };
        let Some(far) = far.filter(|&far| far != at && !pieces.contains(&next)) else {
            break;
        };
        pieces.push(next);
        at = far;
    }
    Ok((pieces, at))
}

/// Edge `e` with every piece its curve runs on into at either end ([`run_across_splits`]),
/// and the vertices the whole of it ends at (none for a closed
/// edge).
///
/// # Errors
/// Those of [`run_across_splits`].
pub(super) fn whole_edge(
    k: &Kernel,
    target: &mut Brep,
    e: EdgeId,
) -> Result<(Vec<EdgeId>, Vec<VertexId>)> {
    let (start, end) = edge::start_end_vertices(target, e)?;
    let (mut pieces, mut ends) = (vec![e], Vec::new());
    if start != end {
        for at in [start, end].into_iter().flatten() {
            let (run, last) = run_across_splits(k, target, e, at)?;
            pieces.extend(run.into_iter().skip(1));
            ends.push(last);
        }
    }
    Ok((pieces, ends))
}

/// The side edges at the ends of edge `e`: each with the vertex of `e`'s end it leaves, its
/// pieces across splits of its faces' surfaces, and the vertex the last of them ends at. `e`
/// itself is taken whole ([`whole_edge`]), and no edge that splits a surface is a side edge.
///
/// # Errors
/// Those of [`run_across_splits`].
pub(super) fn whole_side_edges(
    k: &Kernel,
    target: &mut Brep,
    e: EdgeId,
) -> Result<Vec<(Vec<EdgeId>, VertexId)>> {
    let (pieces, ends) = whole_edge(k, target, e)?;
    let mut sides = Vec::new();
    for at in ends {
        for side in crate::topology::vertex::edges(target, at, None)? {
            if pieces.contains(&side) || splits_one_surface(k, target, side)? {
                continue;
            }
            let (start, end) = edge::start_end_vertices(target, side)?;
            let far = if start == Some(at) { end } else { start };
            match far {
                Some(far) if far != at => sides.push(run_across_splits(k, target, side, far)?),
                Some(far) => sides.push((vec![side], far)),
                None => {}
            }
        }
    }
    Ok(sides)
}

/// Whether edge `e` of face `face` lies between `face` and the face `other` or another face on
/// `other`'s surface (the same sphere, plane, cylinder or cone, within `tolerance`): a place
/// where `face` meets that surface again.
///
/// # Errors
/// Those of the topology lookups.
fn meets_surface_of(
    target: &Brep,
    e: EdgeId,
    face: FaceId,
    other: FaceId,
    tolerance: f64,
) -> Result<bool> {
    use crate::surface::implicit::AnalyticSupport;
    let implicit = |f: FaceId| -> Result<Option<_>> {
        Ok(crate::topology::face::p2::surface(target, f)?
            .and_then(AnalyticSupport::of)
            .map(|a| a.implicit()))
    };
    let theirs = implicit(other)?;
    for g in edge::faces(target, e, None)? {
        if g == face {
            continue;
        }
        if g == other {
            return Ok(true);
        }
        let same = match (implicit(g)?, theirs) {
            (Some(a), Some(b)) => same_surface(a, b, tolerance),
            _ => false,
        };
        if same {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `SmFilletSolver::LargestSizeOnItsFaces(pOnly, ...)`: the largest size at which this
/// blend's rails stay on the faces it rolls on (`only`: on that face only): the least size
/// of a ball, or of the solver's two offsets, that touches one face at a point of that
/// face's boundary (an edge not the filleted one nor at its ends) and the other face, with
/// what it sizes, and the face and the boundary point where it is least (not the fork's,
/// #24997: a refusal names where its blend runs off the face, not only its edge). `None` where
/// no boundary point bounds it, or for a radius law.
///
/// Not the fork's (solidcore-native, [`crate::blend::fillet_tangent_rollover`]): a rail rolled
/// over a smooth far edge of its face, the whole length, rolls on the face beyond, and its
/// face's boundary is that face's: less the edges it rolled over, and with the edges at their
/// ends taken as the side edges the rail ends on (as those at the filleted edge's ends). The
/// face it rolled off lies inside the band and does not bound it. Each boundary point of a
/// solver with a rolled rail sizes it only where the solver's own ball of that size touches
/// that point, or where that cannot be told ([`rolls_through`]): the ball through it may lie
/// on another sheet of the rolled-onto face's surface (beyond a boss, against the extension
/// of the other face). Such a solver of another kind than a constant ball is not sized.
///
/// Not the fork's: where the least bound is a ledge's rim that holds larger rounds, and the size
/// asked is past those too, the size is the largest the rim holds ([`largest_held_by_rim`]).
///
/// # Errors
///
/// Those of [`ball_through`], [`rolls_through`] and the topology lookups.
pub fn largest_size_on_its_faces(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    only: Option<FaceId>,
) -> Result<Option<FaceFit<FaceId>>> {
    match least_bound_on_its_faces(k, target, solver, only)? {
        Some(bound) => fit_of_bound(k, target, solver, only, bound),
        None => Ok(None),
    }
}

/// The least size [`largest_size_on_its_faces`] finds on the boundary of a blend's faces.
#[derive(Debug, Clone, Copy)]
pub(super) struct LeastBound {
    size: f64,
    kind: FitKind,
    /// The face, the point of its boundary and the edge there.
    face: FaceId,
    at: Option<Point3>,
    edge: EdgeId,
}

/// Whether `solver`'s blend is sized by its radius ([`Sizing::kind`]), and so a size
/// [`largest_size_on_its_faces`] finds is one.
///
/// # Errors
/// Those of the solver's lookups.
pub(super) fn sized_by_radius(solver: &SolverObject) -> Result<bool> {
    Ok(sizing_of(solver)?.is_some_and(|s| s.kind == FitKind::Radius))
}

/// An edge of the blend's faces that can bound its size ([`least_bound_on_its_faces`]).
struct BoundaryEdge {
    rail: usize,
    face: FaceId,
    edge: EdgeId,
    curve: crate::curve::curve::Curve,
    ivl: Extent1d,
    /// The tolerance the curve lies on its face within.
    off: f64,
    /// No ball through a point of the edge is smaller, and none gives a smaller size.
    least_ball: f64,
    least_size: f64,
}

/// [`distance_to_support`] of `edge` from the station before the `j`th of [`STEPS`] to the one
/// after it: all of the edge that a search starting at that station asks.
///
/// # Errors
/// Those of [`distance_to_support`].
fn distance_about_station(
    k: &Kernel,
    solver: &SolverObject,
    edge: &BoundaryEdge,
    j: usize,
) -> Result<f64> {
    let at = |j: usize| edge.ivl.evaluate(j as f64 / STEPS as f64);
    let about = Extent1d::from_min_max(at(j.saturating_sub(1)), at((j + 1).min(STEPS)));
    distance_to_support(k, solver, 1 - edge.rail, &edge.curve, &about, edge.off)
}

/// A lower bound of the distance from `curve` over `ivl` to the whole plane or cone the
/// `solver`'s ball touches on its side `lk`: that from the middle of the curve's box, less the
/// box's half diagonal, ten tolerances and the rounding. 0 or less where none is known.
///
/// # Errors
/// Those of the solver's surfaces.
fn distance_to_support(
    k: &Kernel,
    solver: &SolverObject,
    lk: usize,
    curve: &crate::curve::curve::Curve,
    ivl: &Extent1d,
    tolerance: f64,
) -> Result<f64> {
    // (a side rolled onto a sharp edge: the ball touches the edge, not the pipe about it)
    let rolled = solver.base().rolled_edges.get(lk).copied().flatten();
    if rolled.is_some() {
        return Ok(0.0);
    }
    let Some(slot) = solver.base().surface(lk)? else {
        return Ok(0.0);
    };
    let support = slot.surface.base_surface();
    if !face_box_holds_surface(support) {
        return Ok(0.0);
    }
    let request = BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    let bbox = curve.calculate_bounding_box(k, ivl, request, false);
    let Some(bbox) = bbox.ok().and_then(|b| b.normal) else {
        return Ok(0.0);
    };
    let half = (bbox.max() - bbox.min()) * 0.5;
    let middle = bbox.min() + half;
    let (far, reach) = match support.kind() {
        // (the box reaches this far across a plane, less than its half diagonal)
        SurfaceKind::Plane(plane) => {
            let (_, n, _) = plane.is_planar();
            let across = half.x * n.x.abs() + half.y * n.y.abs() + half.z * n.z.abs();
            (plane_distance_lower_bound(plane, middle), across)
        }
        SurfaceKind::Cone(cone) => (cone.distance_lower_bound(middle), half.length()),
        _ => (None, 0.0),
    };
    let rounding = 1.0e-9 * (1.0 + middle.max_dimension() + half.length());
    Ok(far.map_or(0.0, |d| d - reach - 10.0 * tolerance - rounding))
}

/// Whether every point of `on` gives the `solver`'s blend one size. The filleted edge `blended` is a
/// whole circle, both faces it rolls on are cones or cylinders about its axis, and `on` is a circle
/// about that axis too: turning all of it about the axis changes only which point is asked. (Not
/// beside a plane, which a search at one point extends towards that point only.)
///
/// # Errors
/// Those of the solver's surfaces and the topology lookups.
fn sized_alike_all_round(
    target: &Brep,
    solver: &SolverObject,
    blended: EdgeId,
    on: &BoundaryEdge,
) -> Result<bool> {
    let base = solver.base();
    if base.rolled_faces.iter().any(Option::is_some)
        || base.rolled_edges.iter().any(Option::is_some)
        || !edge::is_closed(target, blended)?
    {
        return Ok(false);
    }
    let (Some((centre, axis, _)), Some((other, along, _))) = (
        edge::curve(target, blended)?.and_then(circle_of),
        circle_of(&on.curve),
    ) else {
        return Ok(false);
    };
    let (Ok(axis), Ok(along)) = (axis.unitize(), along.unitize()) else {
        return Ok(false);
    };
    let off = other - centre;
    if along.cross(axis).length() > EFF_ZERO
        || off.cross(axis).length() > EFF_ZERO * (1.0 + off.length())
    {
        return Ok(false);
    }
    for rail in 0..2 {
        let turns = base.surface(rail)?.is_some_and(|s| {
            let support = s.surface.base_surface();
            matches!(support.kind(), SurfaceKind::Cone(_))
                && is_rotationally_invariant(support, centre, axis)
        });
        if !turns {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The search of [`largest_size_on_its_faces`] over the boundaries of the blend's faces.
///
/// The edges that can hold the least size are searched first, and what cannot hold a smaller one
/// than found is not: the answer is that of searching every edge at every station in turn.
///
/// # Errors
/// Those of [`largest_size_on_its_faces`].
pub(super) fn least_bound_on_its_faces(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    only: Option<FaceId>,
) -> Result<Option<LeastBound>> {
    let Some(Sizing {
        kind,
        ratio,
        max,
        edgeuses: [eu0, eu1],
        station,
    }) = sizing_of(solver)?
    else {
        return Ok(None);
    };
    let blended = eu::edge(target, eu0)?.ok_or_else(|| edgeuse_without_edge(eu0))?;
    let v0 = edge::vertex(target, blended)?;
    let ends = [v0, edge::other_vertex(target, blended, v0)?];
    let rolled = solver.base().rolled_faces;
    let rolled_edges = solver.base().rolled_edges;
    let tangency = solver.base().tangency_tolerance;
    let confirm = rolled.iter().any(Option::is_some);
    if confirm && kind != FitKind::Radius {
        // the confirmation rolls the solver's ball: a rolled rail of another kind is not
        // sized (the rollover rolls only constant balls)
        return Ok(None);
    }
    let search = BallSearch::prepare_with_edge(k, &*target, solver)?;
    // the blend's own two faces: an edge where a face meets the other face's surface again (a
    // bored ball's far rim, where its ball and its bore meet again, or a ball-capped rod's far
    // rim on the other cap of the same ball) holds a ball of size 0 through each of its points,
    // touching both surfaces at that point at once, which bounds nothing the rails reach
    let pair = [eu::face(target, eu0)?, eu::face(target, eu1)?];
    let tolerance = target.tolerance();
    // A ball through a point of an edge touches the other support as well. Its centre is
    // `rho |r0|` from the point and `rho |r1|` from that support, so the support is at most
    // `rho (|r0| + |r1|)` away; it is at most the chord away too, and a setback held at a
    // station is at least half its chord ([`held_setback`]).
    let [r0, r1] = ratio;
    let bounds = |far: f64| -> (f64, f64) {
        let far = far.max(0.0);
        let ball = far / (r0.abs() + r1.abs());
        let size = match station {
            Some(own) => 0.5 * far / own,
            None if kind == FitKind::Chord => far,
            None => ball,
        };
        (ball, size)
    };
    let mut boundary: Vec<BoundaryEdge> = Vec::new();
    // (T-7073, #36895) a chamfer held at every station is refused by this size, so it must be the
    // shape's, wherever its surfaces are split: a split bounds no rail, and a side edge at an end
    // of the filleted edge is one edge past each split of it. Its far piece can come back onto the
    // other face (a cylinder's rim cut by a slanted plane, split by the cylinder's seam), where a
    // ball of size 0 touches both faces
    let mut beside: Vec<EdgeId> = Vec::new();
    if station.is_some() {
        let (pieces, _) = whole_edge(k, target, blended)?;
        beside.extend(pieces);
        for (pieces, _) in whole_side_edges(k, target, blended)? {
            beside.extend(pieces);
        }
    }
    for (rail, edgeuse) in [eu0, eu1].into_iter().enumerate() {
        // A rail rolled onto a sharp edge stays on that edge rather than sweeping a face.
        if rolled_edges.get(rail).copied().flatten().is_some() {
            continue;
        }
        let Some(own) = eu::face(target, edgeuse)? else {
            continue;
        };
        // the face the rail rolls on: its own, or the face beyond the smooth edge it rolled
        // over; that edge, and the vertices it ends the rail at
        let onto = rolled.get(rail).copied().flatten();
        let face = onto.unwrap_or(own);
        if only.is_some_and(|f| f != face) {
            continue;
        }
        let mut over: Vec<EdgeId> = Vec::new();
        let mut rail_ends: Vec<Option<VertexId>> = ends.to_vec();
        if onto.is_some() {
            for e in crate::topology::face::p4::edges(target, face, None, false, None)? {
                if edge::faces(target, e, None)?.contains(&own)
                    && test_manifold_tangent_rollover(k, target, e, tangency)?.0
                {
                    let p0 = edge::vertex(target, e)?;
                    let p1 = edge::other_vertex(target, e, p0)?;
                    rail_ends.extend([p0, p1].into_iter().flatten().map(Some));
                    over.push(e);
                }
            }
        }
        for e in crate::topology::face::p4::edges(target, face, None, false, None)? {
            if e == blended || over.contains(&e) || beside.contains(&e) {
                continue;
            }
            if station.is_some() && splits_one_surface(k, target, e)? {
                continue;
            }
            let other = pair.get(1 - rail).copied().flatten();
            if let Some(other) = other {
                if meets_surface_of(target, e, face, other, tolerance)? {
                    continue;
                }
            }
            let Some(curve) = edge::evaluation_curve(target, e)? else {
                continue;
            };
            let p0 = edge::vertex(target, e)?;
            let p1 = edge::other_vertex(target, e, p0)?;
            if rail_ends.contains(&p0) || rail_ends.contains(&p1) {
                continue; // a side edge at an end of the rail: the rail ends on it
            }
            let ivl = edge::interval(target, e)?;
            let mut on = BoundaryEdge {
                rail,
                face,
                edge: e,
                off: tolerance.max(edge::tolerance(target, e)?),
                curve,
                ivl,
                least_ball: 0.0,
                least_size: 0.0,
            };
            let mut far = distance_to_support(k, solver, 1 - rail, &on.curve, &ivl, on.off)?;
            if !(far > 0.0) {
                // (a long edge's box holds the support where none of its parts' does)
                far = f64::INFINITY;
                for j in 0..=STEPS {
                    far = far.min(distance_about_station(k, solver, &on, j)?);
                    if !(far > 0.0) {
                        break;
                    }
                }
            }
            (on.least_ball, on.least_size) = bounds(far);
            boundary.push(on);
        }
    }
    let mut order: Vec<usize> = (0..boundary.len()).collect();
    order.sort_by(|&a, &b| {
        let low = |i: usize| boundary.get(i).map_or(0.0, |on| on.least_size);
        low(a).total_cmp(&low(b)).then(a.cmp(&b))
    });
    // the least bound, and the place of its edge: of equal ones the first edge's
    let mut found: Option<(LeastBound, usize)> = None;
    for place in order {
        let Some(on) = boundary.get(place) else {
            continue;
        };
        let smallest = found.map(|(least, at)| (least.size, at));
        if on.least_ball > max
            || smallest.is_some_and(|(size, at)| {
                on.least_size > size || (on.least_size >= size && place > at)
            })
        {
            continue;
        }
        let rail = on.rail;
        let alike = sized_alike_all_round(target, solver, blended, on)?;
        let mut rho_at = |solver: &mut SolverObject, t: f64| -> Result<f64> {
            let q = on
                .curve
                .evaluate_point(k, on.ivl.evaluate(smos_max(0.0, smos_min(1.0, t))))?;
            if confirm {
                // a ball of a solver with a rolled rail (a constant ball): no bound where
                // the solver does not roll it, kept where its section is not found
                let through =
                    search.ball_through_at(k, &*target, solver, rail, q, max, Some(ratio))?;
                let Some((rho, _, at)) = through else {
                    return Ok(BIG_DOUBLE);
                };
                return Ok(match rolls_through(k, target, solver, rail, q, rho, at)? {
                    Some(false) => BIG_DOUBLE,
                    Some(true) | None => rho,
                });
            }
            Ok(
                match search.ball_through(k, &*target, solver, rail, q, max, Some(ratio))? {
                    Some((rho, chord)) => match station {
                        // (T-7073) the factor of its own setback it holds there
                        Some(own) => held_setback(rho, chord).map_or(BIG_DOUBLE, |d| d / own),
                        None if kind == FitKind::Chord => chord,
                        None => rho,
                    },
                    None => BIG_DOUBLE,
                },
            )
        };
        if alike {
            // (its middle, the seams being at its ends; where that says nothing, as any other)
            let size = rho_at(solver, 0.5)?;
            if size < BIG_DOUBLE {
                if smallest.is_none_or(|(least, at)| size < least || (size <= least && place < at))
                {
                    found = Some((
                        LeastBound {
                            size,
                            kind,
                            face: on.face,
                            at: Some(on.curve.evaluate_point(k, on.ivl.evaluate(0.5))?),
                            edge: on.edge,
                        },
                        place,
                    ));
                }
                continue;
            }
        }
        let mut least = BIG_DOUBLE;
        let mut least_station = 0;
        // the stations about which no size is as small as the one found, with the least there
        let mut passed: Vec<(usize, f64)> = Vec::new();
        for j in 0..=STEPS {
            let (ball, size) = bounds(distance_about_station(k, solver, on, j)?);
            if ball > max {
                continue; // no ball is looked for that large
            }
            if smallest.is_some_and(|(found, _)| size > found) {
                passed.push((j, size));
                continue;
            }
            let rho = rho_at(solver, j as f64 / STEPS as f64)?;
            if rho < least {
                least = rho;
                least_station = j;
            }
        }
        if !(least < BIG_DOUBLE) {
            continue;
        }
        if smallest.is_some_and(|(found, _)| least > found) {
            // The search goes on about the station of the least size. Where that is one passed,
            // no size about it is as small as the one found.
            let mut from_passed = false;
            for (j, size) in passed {
                if size > least {
                    continue;
                }
                let rho = rho_at(solver, j as f64 / STEPS as f64)?;
                if rho < least || (rho <= least && j < least_station) {
                    from_passed = true;
                    break;
                }
            }
            if from_passed {
                continue;
            }
        }
        let mut least_at = least_station as f64 / STEPS as f64;
        // (no size is below 0)
        if least > 0.0 {
            let step = 1.0 / STEPS as f64;
            let (mut a, mut b) = (
                smos_max(0.0, least_at - step),
                smos_min(1.0, least_at + step),
            );
            let golden = 0.5 * (5.0_f64.sqrt() - 1.0);
            let mut x1 = b - golden * (b - a);
            let mut x2 = a + golden * (b - a);
            let mut f1 = rho_at(solver, x1)?;
            let mut f2 = rho_at(solver, x2)?;
            for _ in 0..60 {
                if f1 < f2 {
                    b = x2;
                    x2 = x1;
                    f2 = f1;
                    x1 = b - golden * (b - a);
                    f1 = rho_at(solver, x1)?;
                } else {
                    a = x1;
                    x1 = x2;
                    f1 = f2;
                    x2 = a + golden * (b - a);
                    f2 = rho_at(solver, x2)?;
                }
            }
            // where it is least: the boundary point of the least of the three
            if f1 < least {
                least = f1;
                least_at = x1;
            }
            if f2 < least {
                least = f2;
                least_at = x2;
            }
        }
        if smallest.is_none_or(|(size, at)| least < size || (least <= size && place < at)) {
            let t = on.ivl.evaluate(smos_max(0.0, smos_min(1.0, least_at)));
            found = Some((
                LeastBound {
                    size: least,
                    kind,
                    face: on.face,
                    at: Some(on.curve.evaluate_point(k, t)?),
                    edge: on.edge,
                },
                place,
            ));
        }
    }
    Ok(found.map(|(bound, _)| bound))
}

/// What [`largest_size_on_its_faces`] says of the least bound its search found.
///
/// # Errors
/// Those of [`largest_size_on_its_faces`].
pub(super) fn fit_of_bound(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    only: Option<FaceId>,
    bound: LeastBound,
) -> Result<Option<FaceFit<FaceId>>> {
    let LeastBound {
        size,
        kind,
        face,
        at,
        edge: bound,
    } = bound;
    let tangency = solver.base().tangency_tolerance;
    let confirm = solver.base().rolled_faces.iter().any(Option::is_some);
    // not the fork's (#26589): whether the rail would roll over that edge (a smooth edge of
    // the face) rather than run off a cliff; an edge it cannot answer for (no radial mate, a
    // sheet's free edge) counts as not smooth, so the fit still returns its size as before
    let smooth_bound =
        test_manifold_tangent_rollover(k, target, bound, tangency).is_ok_and(|(rolls, _)| rolls);
    // not the fork's: that edge, a ledge's rim, can hold larger rounds, though not one as large as
    // asked
    if only.is_none() && kind == FitKind::Radius && !smooth_bound && !confirm {
        if let Some(held) = largest_held_by_rim(k, target, solver, face, bound)? {
            return Ok(Some(held));
        }
    }
    Ok(Some(FaceFit {
        size,
        kind,
        face: Some(face),
        at,
        smooth_bound,
    }))
}

/// The most copies of the target made for one [`bounds_ahead`]: solvers past it share one. A
/// constant, so that the copies do not depend on the machine.
const MOST_SHARES: usize = 8;

/// The most edges of the target a copy may have for each solver bounded on it: copying an edge
/// with its faces takes some 6 to 20 us, bounding a chamfer held at every station milliseconds.
const EDGES_A_SOLVER: usize = 100;

/// [`least_bound_on_its_faces`] worked out by [`bounds_ahead`].
pub(super) type BoundAhead = Beside<Result<Option<LeastBound>>>;

/// [`least_bound_on_its_faces`] of each of `solvers` over all its faces, beside each other, each
/// solver worked on in place as its own call would (a search may extend its offsets), on copies
/// of the target. The caller takes each answer in its turn. One that writes to its copy, which
/// the target must get too, is left out, and so is all that share does after it.
pub(super) fn bounds_ahead<'s>(
    k: &Kernel,
    target: &Brep,
    solvers: impl Iterator<Item = (usize, &'s mut SolverObject)>,
) -> BTreeMap<usize, BoundAhead> {
    let mut found = BTreeMap::new();
    if works_alone(k) {
        return found;
    }
    let solvers: Vec<_> = solvers.collect();
    let count = solvers.len().min(MOST_SHARES);
    // (a few blends on a large part: the copies would take longer than the searches)
    if count < 2 || target.edges().len() > EDGES_A_SOLVER * (solvers.len() / count) {
        return found;
    }
    let mut dealt: Vec<Vec<(usize, &mut SolverObject)>> = Vec::new();
    dealt.resize_with(count, Vec::new);
    for (at, item) in solvers.into_iter().enumerate() {
        if let Some(share) = dealt.get_mut(at % count) {
            share.push(item);
        }
    }
    let shares: Vec<_> = dealt
        .into_iter()
        .filter_map(|share| {
            Some(Mutex::new((
                target.clone_for_trial_keeping_definitions().ok()?,
                share,
            )))
        })
        .collect();
    let made = work_out_beside(k, shares.len(), |wk, i| {
        let mut bounds = Vec::new();
        if let Some(Ok(mut share)) = shares.get(i).map(Mutex::lock) {
            let (copy, solvers) = &mut *share;
            let before = copy.write_stamps();
            for (index, solver) in solvers.iter_mut() {
                let bound = count_apart(wk, |wk| least_bound_on_its_faces(wk, copy, solver, None));
                if copy.write_stamps() != before {
                    break;
                }
                bounds.push((*index, bound));
            }
        }
        bounds
    });
    found.extend(made.into_iter().flatten().flat_map(Beside::uncounted));
    found
}

/// Not the fork's (solidcore-native, [`crate::blend::fillet_tangent_rollover`]): whether the
/// ball of radius `rho` that `solver` rolls, in its section at its filleted edge's `t`,
/// touches its face `rail` at `q`, within the solver's 3D tolerance; `None` where that cannot
/// be told (no single ball, or no section found). A ball through a boundary
/// point that touches the other face's surface ([`ball_through`]) is not always the solver's:
/// past a boss a rail rolled onto, it may touch that surface on the boss's far side and the
/// other face's surface extended beyond the face, where the solver's ball never rolls. The
/// solver's radius is its own again after.
///
/// # Errors
///
/// Those of the section solve and the evaluations.
fn rolls_through(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    rail: usize,
    q: Point3,
    rho: f64,
    t: f64,
) -> Result<Option<bool>> {
    let base = solver.base();
    let tol = base.approx_tol_3d;
    // without its offset surface, edge use or edge curve, it cannot be told
    let Some(own) = base.surface(0)?.map(|s| s.surface.offset_distance().abs()) else {
        return Ok(None);
    };
    let Some(edgeuse) = base.edgeuse(0)? else {
        return Ok(None);
    };
    let Some(e) = eu::edge(target, edgeuse)? else {
        return Ok(None);
    };
    let Some(curve) = edge::evaluation_curve(target, e)? else {
        return Ok(None);
    };
    let side = if rail == 0 {
        SrfIndex::First
    } else {
        SrfIndex::Second
    };
    if !set_ball_radius(solver, rho)? {
        return Ok(None); // no single ball
    }
    let contact = (|| -> Result<Option<Point3>> {
        let Some(pnt) = ball_section_at(k, target, solver, &curve, t, None, SeamDomain::Wrapped)?
        else {
            return Ok(None);
        };
        let Some(slot) = solver.base().surface(rail)? else {
            return Ok(None);
        };
        Ok(Some(
            slot.surface
                .base_surface()
                .evaluate_point(k, pnt.uv_pos(side))?,
        ))
    })();
    set_ball_radius(solver, own)?;
    let contact = contact?;
    Ok(contact.map(|on| on.distance(q) <= tol))
}

/// Where [`bands_meet_at`] looks for two bands' meeting. A place is left out only where none is
/// there, so the answer is that of both.
#[derive(Debug, Clone, Copy)]
pub(super) struct MeetingPlaces {
    /// Abreast of both edges: not where the bands are proved apart
    /// ([`super::band_reach::BandReach::apart_from`]).
    pub(super) along: bool,
    /// Past an end of either edge: not where each edge of the face there is blended too.
    pub(super) past_an_end: bool,
}

/// `SmFilletSolver::BandsMeetAt(rOther, lMine, lTheirs, ...)`: the radius at which this
/// constant ball's rail on its face `mine` first reaches into the band `other` takes off
/// the same face (its face `theirs`), both blends at that radius. `None` where the two do
/// not roll a constant ball of one radius, or no radius below theirs keeps them apart.
/// Both solvers' radii are their own again after. Not the fork's (#21345): the least of that
/// and the radius at which the two rails, run on past an end of either edge, meet on the
/// face's boundary there, which the stations along the edge do not reach, on an edge that none
/// of the call's `blended` edges is. Each of the two is looked for where `places` says it may be.
///
/// # Errors
///
/// Those of the section solves, [`ball_through`] and the evaluations; `SM_ERR_NULL_POINTER` without an offset
/// surface the fit reads ([`SolverFailure::OffsetSurfaceMissing`]).
pub(super) fn bands_meet_at(
    k: &Kernel,
    target: &mut Brep,
    this: &mut SolverObject,
    other: &mut SolverObject,
    [mine, theirs]: [usize; 2],
    blended: &[EdgeId],
    places: MeetingPlaces,
) -> Result<Option<f64>> {
    let (rolls, law) = rolls_a_ball(this);
    let (other_rolls, other_law) = rolls_a_ball(other);
    if !rolls || law || !other_rolls || other_law {
        return Ok(None);
    }
    let Some(edgeuse) = this.base().edgeuse(0)? else {
        return Ok(None);
    };
    let own = this
        .base()
        .surface(0)?
        .ok_or_else(offset_surface_missing)?
        .surface
        .offset_distance()
        .abs();
    let other_own = other
        .base()
        .surface(0)?
        .ok_or_else(offset_surface_missing)?
        .surface
        .offset_distance()
        .abs();
    if !((other_own - own).abs() <= EFF_ZERO * (1.0 + own)) {
        return Ok(None); // no single size: their radii differ
    }
    let e = eu::edge(target, edgeuse)?.ok_or_else(|| edgeuse_without_edge(edgeuse))?;
    let curve = edge::evaluation_curve(target, e)?
        .ok_or_else(|| edge_without_curve(e))?
        .clone();
    let ivl = edge::interval(target, e)?;
    let side = if mine == 0 {
        SrfIndex::First
    } else {
        SrfIndex::Second
    };
    // g at the edge's t, both balls of radius rho (BIG where no point of the rail is in reach)
    let g = |target: &mut Brep,
             this: &mut SolverObject,
             other: &mut SolverObject,
             t: f64,
             rho: f64,
             near: &mut Option<TsectPnt>|
     -> Result<f64> {
        let _ = set_ball_radius(this, rho);
        let _ = set_ball_radius(other, rho);
        let result = (|| -> Result<SectionThrough> {
            let Some(pnt) = ball_section_at(
                k,
                target,
                this,
                &curve,
                t,
                near.as_ref(),
                SeamDomain::Wrapped,
            )?
            else {
                return Ok((None, None));
            };
            let q = this
                .base()
                .surface(mine)?
                .ok_or_else(offset_surface_missing)?
                .surface
                .base_surface()
                .evaluate_point(k, pnt.uv_pos(side))?;
            let through = ball_through(k, target, other, theirs, q, rho, None)?;
            Ok((Some(pnt), through))
        })();
        let _ = set_ball_radius(this, own);
        let _ = set_ball_radius(other, own);
        let (found, through) = result?;
        if let Some(pnt) = found {
            *near = Some(pnt);
        }
        Ok(through.map_or(BIG_DOUBLE, |(through, _)| through - rho))
    };
    // the least of g over the rail at rho; T-5606: the callers ask only whether it is above
    // zero, so a station at or below zero answers (the least is at most its value) without the
    // stations after it or the refinement, which only lower it further
    let least_at = |target: &mut Brep,
                    this: &mut SolverObject,
                    other: &mut SolverObject,
                    rho: f64|
     -> Result<f64> {
        let mut near: Option<TsectPnt> = None;
        let mut least = BIG_DOUBLE;
        let mut at = 0.0;
        for j in 0..STEPS {
            let t = ivl.evaluate((j as f64 + 0.5) / STEPS as f64);
            let value = g(target, this, other, t, rho, &mut near)?;
            if value <= 0.0 {
                return Ok(value);
            }
            if value < least {
                least = value;
                at = t;
            }
        }
        if !(least < BIG_DOUBLE) {
            return Ok(least);
        }
        let step = ivl.length() / STEPS as f64;
        let (mut a, mut b) = (
            smos_max(ivl.min(), at - step),
            smos_min(ivl.max(), at + step),
        );
        let golden = 0.5 * (5.0_f64.sqrt() - 1.0);
        let mut x1 = b - golden * (b - a);
        let mut x2 = a + golden * (b - a);
        let mut f1 = g(target, this, other, x1, rho, &mut near)?;
        let mut f2 = g(target, this, other, x2, rho, &mut near)?;
        for _ in 0..40 {
            if f1 < f2 {
                b = x2;
                x2 = x1;
                f2 = f1;
                x1 = b - golden * (b - a);
                f1 = g(target, this, other, x1, rho, &mut near)?;
            } else {
                a = x1;
                x1 = x2;
                f1 = f2;
                x2 = a + golden * (b - a);
                f2 = g(target, this, other, x2, rho, &mut near)?;
            }
        }
        Ok(smos_min(least, smos_min(f1, f2)))
    };
    let stations = 'stations: {
        if !places.along {
            break 'stations None;
        }
        k.work_counters.add_band_meet_search();
        let (mut hi, mut lo) = (own, 0.0);
        let least = least_at(target, this, other, hi)?;
        if !(least <= 0.0) {
            break 'stations None; // the bands do not overlap at the blends' radius
        }
        let (mut f_hi, mut f_lo) = (least, 0.0);
        let mut tr = 0.5 * own;
        while tr > 1.0e-6 * own {
            let f = least_at(target, this, other, tr)?;
            if f > 0.0 {
                (lo, f_lo) = (tr, f);
                break;
            }
            (hi, f_hi) = (tr, f);
            tr *= 0.5;
        }
        if !(lo > 0.0) {
            break 'stations None;
        }
        // the 40 halvings of [lo, hi], their answer bit for bit (T-5606: a few evaluations
        // where the least changes smoothly with the radius, each of the 32 stations and the
        // refinement where the bands are apart, instead of 40 of them)
        root_of_halvings(
            &mut |rho| least_at(target, this, other, rho).map(Some),
            (lo, f_lo),
            (hi, f_hi),
            40,
        )?
    };
    // the stations lie along the edge: rails that run on past its ends meet beyond them
    let past = if places.past_an_end {
        bands_meet_past_an_end(k, &*target, this, other, [mine, theirs], own, blended)?
    } else {
        None
    };
    Ok(match (stations, past) {
        (Some(s), Some(p)) => Some(smos_min(s, p)),
        (s, p) => s.or(p),
    })
}

/// Not the fork's (#21345): the radius at which the rail of `this` on its face `mine` and the
/// rail of `other` on the same face (its face `theirs`) meet on that face's boundary past an
/// end of either filleted edge: the ball of each that touches the face at a point of a boundary
/// edge at an end of either filleted edge (none of the edges `blended` in the call, whose rails
/// the run-on meets first) and its other face, the two equal
/// there, the least over those edges, each up to `max`. Taken only where a rail runs on to that
/// point ([`runs_on_to`]), which [`bands_meet_at`]'s stations along the edge do not reach.
/// `None` where no such point holds the two balls as one.
///
/// # Errors
///
/// Those of [`ball_touching`], [`runs_on_to`], the evaluations and the topology lookups.
fn bands_meet_past_an_end(
    k: &Kernel,
    target: &Brep,
    this: &mut SolverObject,
    other: &mut SolverObject,
    [mine, theirs]: [usize; 2],
    max: f64,
    blended: &[EdgeId],
) -> Result<Option<f64>> {
    let (Some(this_use), Some(other_use)) =
        (this.base().edgeuse(mine)?, other.base().edgeuse(theirs)?)
    else {
        return Ok(None);
    };
    let face = eu::face(target, this_use)?;
    if face != eu::face(target, other_use)? {
        return Ok(None);
    }
    let Some(face) = face else {
        return Ok(None);
    };
    let blended_of = |s: &SolverObject| -> Result<Option<EdgeId>> {
        match s.base().edgeuse(0)? {
            Some(edgeuse) => eu::edge(target, edgeuse),
            None => Ok(None),
        }
    };
    let (Some(ea), Some(eb)) = (blended_of(this)?, blended_of(other)?) else {
        return Ok(None);
    };
    let (a0, a1) = edge::start_end_vertices(target, ea)?;
    let (b0, b1) = edge::start_end_vertices(target, eb)?;
    let ends = [a0, a1, b0, b1];
    let search_this = BallSearch::prepare(k, this)?;
    let search_other = BallSearch::prepare(k, other)?;
    let mut found: Option<f64> = None;
    for e in crate::topology::face::p4::edges(target, face, None, false, None)? {
        let (p0, p1) = edge::start_end_vertices(target, e)?;
        if ![p0, p1].iter().any(|v| v.is_some() && ends.contains(v)) {
            continue;
        }
        if e == ea || e == eb || blended.contains(&e) {
            continue;
        }
        let Some(curve) = edge::evaluation_curve(target, e)? else {
            continue;
        };
        let curve = curve.clone();
        let ivl = edge::interval(target, e)?;
        let balls = |this: &mut SolverObject,
                     other: &mut SolverObject,
                     t: f64|
         -> Result<Option<(f64, f64, [Point3; 2])>> {
            let q = curve.evaluate_point(k, ivl.evaluate(smos_max(0.0, smos_min(1.0, t))))?;
            let x = search_this.ball_touching(k, this, mine, q, max, None)?;
            let y = search_other.ball_touching(k, other, theirs, q, max, None)?;
            Ok(match (x, y) {
                (Some((x, _, cx)), Some((y, _, cy))) => Some((x - y, 0.5 * (x + y), [cx, cy])),
                _ => None,
            })
        };
        let mut previous: Option<(f64, f64)> = None;
        for j in 0..=STEPS {
            let t = j as f64 / STEPS as f64;
            let here = balls(this, other, t)?.map(|(d, _, _)| (t, d));
            if let (Some((t0, d0)), Some((t1, d1))) = (previous, here) {
                if d0 == 0.0 || d0.signum() != d1.signum() {
                    // bisect the sign change of the difference: there the two balls are one
                    let (mut lo, mut hi, mut dlo) = (t0, t1, d0);
                    let mut met = None;
                    for _ in 0..60 {
                        let mid = 0.5 * (lo + hi);
                        let Some((d, mean, centres)) = balls(this, other, mid)? else {
                            met = None; // a mean of two unequal radii is no meet
                            break;
                        };
                        met = Some((mean, centres));
                        if d == 0.0 {
                            break;
                        }
                        if d.signum() == dlo.signum() {
                            lo = mid;
                            dlo = d;
                        } else {
                            hi = mid;
                        }
                    }
                    if let Some((rho, [ca, cb])) = met {
                        let (ra, rb) = (
                            runs_on_to(k, target, this, ca, [p0, p1])?,
                            runs_on_to(k, target, other, cb, [p0, p1])?,
                        );
                        if let (Some(ra), Some(rb)) = (ra, rb) {
                            if (ra || rb) && found.is_none_or(|r| rho < r) {
                                found = Some(rho);
                            }
                        }
                    }
                }
            }
            previous = here;
        }
    }
    Ok(found)
}

/// Whether the rail of `solver`'s ball with its centre at `c` reaches a point of the boundary
/// edge whose end vertices are `at` by running on past an end of its filleted edge: `Some(true)`
/// where `c` lies past an end at one of `at` by more than the edge's tolerance and the solver
/// extends its rail past that end (no blend meets it there); `Some(false)` where `c` lies between
/// the ends or at one; `None` past any other end, where the rail leaves the face first.
///
/// # Errors
///
/// Those of the drop, the evaluations and the topology lookups; `SM_ERR_NULL_POINTER` without
/// the solver's edge use, the edge's curve or a first derivative.
fn runs_on_to(
    k: &Kernel,
    target: &Brep,
    solver: &SolverObject,
    c: Point3,
    at: [Option<VertexId>; 2],
) -> Result<Option<bool>> {
    let base = solver.base();
    let edgeuse = |index: usize| -> Result<EdgeuseId> {
        base.edgeuse(index)?.ok_or_else(|| {
            SolidError::blend_solver(OP, SolverFailure::SolverEdgeUseMissing { index })
        })
    };
    let (eu0, eu1) = (edgeuse(0)?, edgeuse(1)?);
    let e = eu::edge(target, eu0)?.ok_or_else(|| edgeuse_without_edge(eu0))?;
    if edge::is_closed(target, e)? {
        return Ok(Some(false));
    }
    let curve = edge::evaluation_curve(target, e)?.ok_or_else(|| edge_without_curve(e))?;
    let ivl = edge::interval(target, e)?;
    let dropped = curve.drop_point(k, &ivl, c, None, EFF_ZERO, None, SolverOperation::Minimize)?;
    let ends = 1.0e-9 * (1.0 + ivl.length());
    if dropped.success
        && dropped.parameter > ivl.min() + ends
        && dropped.parameter < ivl.max() - ends
    {
        return Ok(Some(false));
    }
    let tangents = |t: f64, from_left: bool| -> Result<(Point3, Vec3)> {
        let pv = curve.evaluate(k, t, 1, from_left, false)?;
        match (pv.first(), pv.get(1)) {
            (Some(&p), Some(&d)) => Ok((p, d)),
            _ => Err(null_defect(FIRST_DERIVATIVE_ASKED)),
        }
    };
    let (p_min, d_min) = tangents(ivl.min(), false)?;
    let (p_max, d_max) = tangents(ivl.max(), true)?;
    let at_start = if dropped.success {
        dropped.parameter - ivl.min() <= ivl.max() - dropped.parameter
    } else {
        c.distance(p_min) <= c.distance(p_max)
    };
    let (p, leaving) = if at_start {
        (p_min, -d_min)
    } else {
        (p_max, d_max)
    };
    if !((c - p).dot(leaving.unitize()?) > edge::tolerance(target, e)?) {
        return Ok(Some(false));
    }
    // the vertex at that end, and whether the solver's rail runs on past it
    let (v0, v1) = edge::start_end_vertices(target, e)?;
    let point_of = |v: Option<VertexId>| -> Result<Option<Point3>> {
        v.map(|v| crate::topology::vertex::point(target, v))
            .transpose()
    };
    let end = match (point_of(v0)?, point_of(v1)?) {
        (Some(q0), Some(q1)) if q0.distance(p) <= q1.distance(p) => v0,
        (Some(_), Some(_)) => v1,
        _ => None,
    };
    if end.is_none() || !at.contains(&end) {
        return Ok(None);
    }
    let vertex_of = |edgeuse: EdgeuseId| -> Result<Option<VertexId>> {
        match eu::vertexuse(target, edgeuse)? {
            Some(vertexuse) => crate::topology::vertexuse::vertex(target, vertexuse),
            None => Ok(None),
        }
    };
    // as `FilletSolver::set_extension_flags_with_lookup` pairs the flags with the vertices
    let (mut before, mut after) = (vertex_of(eu0)?, vertex_of(eu1)?);
    if eu::orientation(target, eu0)?
        == crate::nurbs::b_spline_surface_n_lib::p2::OrientType::Opposite
    {
        std::mem::swap(&mut before, &mut after);
    }
    let extends = (before == end && base.extend_before) || (after == end && base.extend_after);
    Ok(extends.then_some(true))
}

/// `BandsMeetAt`'s `G`: the section found at a station, and the other's ball through its
/// rail point (radius, chord).
type SectionThrough = (Option<TsectPnt>, Option<(f64, f64)>);

/// A blend on a face, for [`polygon_fit`]: the solver and which of its faces this is.
pub struct OnFace<'s> {
    /// The solver.
    pub solver: &'s mut SolverObject,
    /// Its face index (0 or 1).
    pub rail: usize,
}

/// One face of `SmFilletExecutive::NoteFitOfPolygonsTakenWhole`: where `face` is a plane
/// bounded by straight edges each blended with a constant ball (`on`, the blends on it in
/// the executive's order), the largest radius that leaves some of it, its point deepest in
/// the balls' terms (a linear programme over each triple of edges). `None` where the face
/// is not such a polygon or no vertex of the programme is feasible.
///
/// # Errors
///
/// Those of the evaluations, [`ball_through`] and the topology lookups; `SM_ERR_NULL_POINTER` without an offset
/// surface the fit reads ([`SolverFailure::OffsetSurfaceMissing`]).
pub fn polygon_fit(
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    on: &mut [OnFace<'_>],
) -> Result<Option<f64>> {
    let Some(surface) = crate::topology::face::p2::surface(target, face)? else {
        return Ok(None);
    };
    let planar = surface.is_planar(k, EFF_ZERO)?;
    if !planar.is_planar {
        return Ok(None);
    }
    let at = planar.point;
    let edges = crate::topology::face::p4::edges(target, face, None, false, None)?;
    if edges.len() < 3 || edges.len() != on.len() {
        return Ok(None); // not every edge of the face blended
    }
    // the face's plane frame, and each edge's line: a point and its unit direction
    let normal = planar.normal.unitize()?;
    let x = if normal.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0).cross(normal)
    } else {
        Vec3::new(0.0, 1.0, 0.0).cross(normal)
    };
    let x = x.unitize()?;
    let y = normal.cross(x);
    let mut middle = Point3::new(0.0, 0.0, 0.0);
    let mut ends: Vec<(Point3, Point3)> = Vec::new();
    for &e in &edges {
        let curve = edge::evaluation_curve(target, e)?.ok_or_else(|| edge_without_curve(e))?;
        let ivl = edge::interval(target, e)?;
        let a = curve.evaluate_point(k, ivl.min())?;
        let b = curve.evaluate_point(k, ivl.max())?;
        ends.push((a, b));
        middle += (a + b) * (0.5 / edges.len() as f64);
    }
    // t (ax x + ay y + b) is edge i's ball radius at (x, y)
    let mut lines: Vec<[f64; 4]> = Vec::new();
    for (&e, &(pa, pb)) in edges.iter().zip(&ends) {
        let curve = edge::evaluation_curve(target, e)?.ok_or_else(|| edge_without_curve(e))?;
        let half = curve.evaluate_point(k, edge::interval(target, e)?.evaluate(0.5))?;
        // straight: its middle on the chord
        let chord = pb - pa;
        let length = chord.length();
        if !(length > EFF_ZERO)
            || (half - pa).cross(chord).length() / length > edge::tolerance(target, e)?
        {
            return Ok(None);
        }
        // the in-plane unit normal of the line, toward the face's middle
        let dx = chord.dot(x) / length;
        let dy = chord.dot(y) / length;
        let (mut ax, mut ay) = (-dy, dx);
        let px = (pa - at).dot(x);
        let py = (pa - at).dot(y);
        let mut b = -(ax * px + ay * py);
        let mx = (middle - at).dot(x);
        let my = (middle - at).dot(y);
        if ax * mx + ay * my + b < 0.0 {
            ax = -ax;
            ay = -ay;
            b = -b;
        }
        // t: the blend's ball touching the face a little way in from the edge's middle
        let mut blend: Option<usize> = None;
        for (i, o) in on.iter().enumerate() {
            let Some(edgeuse) = o.solver.base().edgeuse(0)? else {
                continue;
            };
            if eu::edge(target, edgeuse)? == Some(e) {
                blend = Some(i);
            }
        }
        let Some(o) = blend.and_then(|i| on.get_mut(i)) else {
            return Ok(None);
        };
        let d_in = 1.0e-3 * length;
        let q = half + (x * ax + y * ay) * d_in;
        let max = o
            .solver
            .base()
            .surface(0)?
            .ok_or_else(offset_surface_missing)?
            .surface
            .offset_distance()
            .abs();
        let Some((rho, _)) = ball_through(k, target, o.solver, o.rail, q, max, None)? else {
            return Ok(None);
        };
        lines.push([ax, ay, b, rho / d_in]);
    }
    // max rho with rho <= t_i (a_i . q + b_i): the best vertex of the programme
    let det3 = |m: &[[f64; 3]; 3]| -> f64 {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let mut best = -1.0;
    let n = lines.len();
    for i in 0..n {
        for j in i + 1..n {
            for l in j + 1..n {
                let (Some(li), Some(lj), Some(ll)) = (lines.get(i), lines.get(j), lines.get(l))
                else {
                    continue;
                };
                let three = [li, lj, ll];
                let mut m = [[0.0_f64; 3]; 3];
                let mut r = [0.0_f64; 3];
                for (row, (mr, rr)) in three.iter().zip(m.iter_mut().zip(r.iter_mut())) {
                    let [ax, ay, b, t] = **row;
                    *mr = [t * ax, t * ay, -1.0];
                    *rr = -t * b;
                }
                let det = det3(&m);
                if !(det.abs() > EFF_ZERO) {
                    continue;
                }
                let mut sol = [0.0_f64; 3];
                for (c, s) in sol.iter_mut().enumerate() {
                    let mut cm = m;
                    for (row, rr) in cm.iter_mut().zip(r) {
                        if let Some(cell) = row.get_mut(c) {
                            *cell = rr;
                        }
                    }
                    *s = det3(&cm) / det;
                }
                let [qx, qy, rho] = sol;
                let mut feasible = rho > 0.0;
                for &[ax, ay, b, t] in &lines {
                    if !feasible {
                        break;
                    }
                    if rho > t * (ax * qx + ay * qy + b) * (1.0 + 1.0e-12) + 1.0e-12 {
                        feasible = false;
                    }
                }
                if feasible && rho > best {
                    best = rho;
                }
            }
        }
    }
    Ok((best > 0.0).then_some(best))
}

/// The circle-top fit of `CreateFilletBrep` after `FacesOutlastTheirBlends` for one
/// solver: where its closed edge bounds alone a planar face it rolls on (a cylinder's top),
/// the radius of the ball touching that face at the circle's centre, looked for up to twice
/// the blend's radius (5e8c9c1); one per such face, in face-index order, with the edge.
///
/// # Errors
///
/// Those of the evaluations, [`ball_through`] and the topology lookups; `SM_ERR_NULL_POINTER` without an offset
/// surface the fit reads ([`SolverFailure::OffsetSurfaceMissing`]).
pub fn circle_top_fit(
    k: &Kernel,
    target: &Brep,
    solver: &mut SolverObject,
) -> Result<Vec<(f64, EdgeId)>> {
    let mut out = Vec::new();
    let Some(eu0) = solver.base().edgeuse(0)? else {
        return Ok(out);
    };
    let Some(e) = eu::edge(target, eu0)? else {
        return Ok(out);
    };
    let Some(curve) = edge::evaluation_curve(target, e)? else {
        return Ok(out);
    };
    if !edge::is_closed(target, e)? {
        return Ok(out);
    }
    let curve = curve.clone();
    for rail in 0..2 {
        let Some(edgeuse) = solver.base().edgeuse(rail)? else {
            continue;
        };
        let Some(face) = eu::face(target, edgeuse)? else {
            continue;
        };
        let is_plane = crate::topology::face::p2::surface(target, face)?
            .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)));
        if !is_plane {
            continue;
        }
        let own = crate::topology::face::p4::edges(target, face, None, false, None)?;
        if own.len() != 1 || own.first() != Some(&e) {
            continue;
        }
        // the circle's centre from three of its points, a fourth on the same circle
        let ivl = edge::interval(target, e)?;
        let mut p = [Point3::UNDEF; 4];
        for (j, pj) in p.iter_mut().enumerate() {
            *pj = curve.evaluate_point(k, ivl.evaluate(0.125 + 0.25 * j as f64))?;
        }
        let a = p[1] - p[0];
        let b = p[2] - p[0];
        let nrm = a.cross(b);
        let n2 = nrm.length_squared();
        if !(n2 > EFF_ZERO) {
            continue;
        }
        let centre = p[0]
            + (nrm.cross(a) * b.length_squared() + b.cross(nrm) * a.length_squared()) / (2.0 * n2);
        let rad = centre.distance(p[0]);
        if (centre.distance(p[3]) - rad).abs() > edge::tolerance(target, e)? {
            continue; // not a circle
        }
        let max = 2.0
            * solver
                .base()
                .surface(0)?
                .ok_or_else(offset_surface_missing)?
                .surface
                .offset_distance()
                .abs();
        if let Some((rho, _)) = ball_through(k, target, solver, rail, centre, max, None)? {
            out.push((rho, e));
        }
    }
    Ok(out)
}

/// Not upstream (solidcraft#25137): the largest radius that keeps a length of the rail of
/// `solver`, whose ends its corners cut back past each other by `overlap` at its radius, with
/// the edge it blends. Each corner cuts the rail back by a length in proportion to the radius
/// where every face about the corner is a plane and the ball is one radius (a figure of planes
/// scaled about the vertex), so the rail keeps `L - s r` of the edge's length `L`, `s` the two
/// corners' cut per radius: `L - s r = -overlap` at the radius `r`, and the largest radius that
/// keeps any is `L / s = L r / (L + overlap)`, open, so less the fit margin (1000 times the
/// edge's tolerance, as [`corner_takes_per_radius`]'s fit has it). `None` for a ball not of one
/// radius, or a face about either end that is not a plane.
///
/// # Errors
///
/// Those of the topology lookups and the edge's length.
pub fn rail_ends_cross_fit(
    k: &Kernel,
    target: &Brep,
    solver: &SolverObject,
    overlap: f64,
) -> Result<Option<(f64, EdgeId)>> {
    let (rolls, law) = rolls_a_ball(solver);
    if !rolls || law {
        return Ok(None);
    }
    let Some(eu) = solver.base().edgeuse(0)? else {
        return Ok(None);
    };
    let Some(e) = crate::topology::edgeuse::p1::edge(target, eu)? else {
        return Ok(None);
    };
    let radius = solver
        .base()
        .surface(0)?
        .ok_or_else(offset_surface_missing)?
        .surface
        .offset_distance()
        .abs();
    for v in [
        edge::vertex(target, e)?,
        edge::other_vertex(target, e, edge::vertex(target, e)?)?,
    ] {
        let Some(v) = v else {
            return Ok(None);
        };
        for f in crate::topology::vertex::faces(target, v)? {
            let plane = crate::topology::face::p2::surface(target, f)?
                .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)));
            if !plane {
                return Ok(None);
            }
        }
    }
    let Some(curve) = edge::evaluation_curve(target, e)? else {
        return Ok(None);
    };
    let length = curve.length(k, &edge::interval(target, e)?, EFF_ZERO)?;
    if !(length > 0.0 && radius > 0.0 && overlap >= 0.0) {
        return Ok(None);
    }
    let margin = 1000.0 * edge::tolerance(target, e)?;
    let fit = length * radius / (length + overlap) - margin;
    Ok(Some((fit.max(0.0), e)))
}

/// `sm_CornerTakesPerRadius(crV, crEdge, crBlended, ...)` (the fork's, a3d6d81): how far
/// along the blended edge `e`, per unit of radius, the corner at its vertex `v` takes it.
/// A convex corner of three planar faces whose three edges are all in `blended` (blended
/// at one radius) ends its rounds on the plane through the corner's ball centre
/// `c = V + r u` square to each edge, so the edge loses `r <u, e>` there; 0 at any other
/// vertex.
///
/// # Errors
///
/// Those of the evaluations and topology lookups.
pub fn corner_takes_per_radius(
    k: &Kernel,
    target: &Brep,
    v: VertexId,
    e: EdgeId,
    blended: &std::collections::BTreeSet<EdgeId>,
) -> Result<f64> {
    let edges = crate::topology::vertex::edges(target, v, None)?;
    if edges.len() != 3 {
        return Ok(0.0);
    }
    let mut dir = [Vec3::UNDEF; 3];
    let mut this = 3;
    for (i, (&ei, d)) in edges.iter().zip(dir.iter_mut()).enumerate() {
        let Some(curve) = edge::evaluation_curve(target, ei)? else {
            return Ok(0.0);
        };
        if !blended.contains(&ei) {
            return Ok(0.0);
        }
        if ei == e {
            this = i;
        }
        // the edge's direction leaving V
        let ivl = edge::interval(target, ei)?;
        let at_start = edge::vertex(target, ei)? == Some(v);
        let pv = curve.evaluate(
            k,
            if at_start { ivl.min() } else { ivl.max() },
            1,
            at_start,
            false,
        )?;
        let tangent = pv
            .get(1)
            .copied()
            .ok_or_else(|| null_defect(FIRST_DERIVATIVE_ASKED))?;
        *d = (if at_start { tangent } else { -tangent }).unitize()?;
    }
    let Some(&along) = dir.get(this) else {
        return Ok(0.0);
    };
    // each face between two of the edges: its plane's normal, outward (away from the third)
    let mut n = [Vec3::UNDEF; 3];
    for (i, ni) in n.iter_mut().enumerate() {
        let (Some(&a), Some(&b), Some(&c)) =
            (dir.get((i + 1) % 3), dir.get((i + 2) % 3), dir.get(i))
        else {
            return Ok(0.0);
        };
        let s = a.cross(b);
        if !(s.length() > EFF_ZERO) {
            return Ok(0.0);
        }
        let mut s = s.unitize()?;
        if s.dot(c) > 0.0 {
            s = -s;
        }
        *ni = s;
    }
    // the faces at V are planes: each face holding two of the edges
    let faces = crate::topology::vertex::faces(target, v)?;
    if faces.len() != 3 {
        return Ok(0.0);
    }
    for f in faces {
        let plane = crate::topology::face::p2::surface(target, f)?
            .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)));
        if !plane {
            return Ok(0.0);
        }
    }
    // <n_f, u> = -1 for the three planes (Cramer's rule)
    let [a, b, c] = n;
    let det = a.dot(b.cross(c));
    if !(det.abs() > EFF_ZERO) {
        return Ok(0.0);
    }
    let u = (b.cross(c) + c.cross(a) + a.cross(b)) * (-1.0 / det);
    Ok(smos_max(0.0, u.dot(along)))
}

/// Not the fork's (tangency-labs/solidcraft#3462): the size past which `corner`, an End on its
/// end face G that the global merge was left to cut (its end rib deleted, no edges left), ends
/// a rail short of its face. G runs on smoothly past its side edge's far end P into a face H
/// that also bounds the rail's face F
/// ([`crate::blend::blend_corner::end::end_face_runs_on_past_a_side_edge`]). A rail end found
/// on the side edge's line continued past P, strictly inside F, stops short of F's boundary
/// with H, where H rises over the line: the merge then has no cut across F there. Where H falls
/// away from the line (#2364) the rail end lies on or off F's boundary, and the merge cuts it.
/// The bound is the ball touching F at P and the blend's other face, with the blended edge.
/// `None` for any other corner.
///
/// # Errors
///
/// Only an unported operation or a cancellation. Any other failure of the judging is `None`:
/// it runs on every End the global merge cuts, most of which build, as the #3465 refusal and
/// `proven_or_main` read a failed test as no.
pub fn end_short_of_its_face(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &FilletBrep,
    corner: &FilletCorner,
    solvers: &dyn SweptSolvers,
) -> Result<Option<(f64, EdgeId)>> {
    match judge_end_short_of_its_face(k, target, pseudo, corner, solvers) {
        Err(err) if err.is_unported_or_cancelled() => Err(err),
        Err(_) => Ok(None),
        judged => judged,
    }
}

/// [`end_short_of_its_face`], its errors passed on.
fn judge_end_short_of_its_face(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &FilletBrep,
    corner: &FilletCorner,
    solvers: &dyn SweptSolvers,
) -> Result<Option<(f64, EdgeId)>> {
    let (Some(vertex), Some(&[fil_eu])) = (corner.vertex, corner.solver_eus.as_deref()) else {
        return Ok(None);
    };
    if !corner.edges.is_empty() || !end_face_runs_on_past_a_side_edge(k, target, corner)? {
        return Ok(None);
    }
    let faces_of = |b: &Brep, eu: EdgeuseId| -> Result<Option<[FaceId; 2]>> {
        let Some(radial) = eu::radial(b, eu)? else {
            return Ok(None);
        };
        Ok(eu::face(b, eu)?
            .zip(eu::face(b, radial)?)
            .map(|(f, g)| [f, g]))
    };
    let Some(fil_faces) = faces_of(target, fil_eu)? else {
        return Ok(None);
    };
    let fil_edge = eu::edge(target, fil_eu)?.ok_or_else(|| edgeuse_without_edge(fil_eu))?;
    let fs = solvers.solver_of_edgeuse(fil_eu)?;
    let mut least: Option<f64> = None;
    for &fv in &corner.vertices {
        // a vertex the deleted end rib took with it has nothing to judge
        let Ok(record) = pseudo.fillet_vertex(fv) else {
            continue;
        };
        if !record.is_processed() || record.point_class() != PointClassType::Edgeuse {
            continue;
        }
        let Some(EntityRef::Edgeuse(side_eu)) = record.point_class_object() else {
            continue;
        };
        let Some(side_faces) = faces_of(target, side_eu)? else {
            continue;
        };
        let Some(rail_face) = fil_faces.iter().copied().find(|f| side_faces.contains(f)) else {
            continue;
        };
        let other_face = if fil_faces[0] == rail_face {
            fil_faces[1]
        } else {
            fil_faces[0]
        };
        if other_face == rail_face {
            continue;
        }
        let side_edge = eu::edge(target, side_eu)?.ok_or_else(|| edgeuse_without_edge(side_eu))?;
        let point = pseudo.vertex_point(fv)?;
        let on_side = edge::curve(target, side_edge)?
            .ok_or_else(|| edge_without_curve(side_edge))?
            .drop_point(
                k,
                &edge::interval(target, side_edge)?,
                point,
                None,
                BIG_DOUBLE,
                None,
                SolverOperation::Minimize,
            )?;
        if on_side.success && on_side.distance <= corner.approx_tol_3d {
            continue;
        }
        let zone = zone_tol3d(k, target.face(rail_face)?.tolerance);
        let mut class = PointClassification::new(zone);
        point_3d_classify(
            k,
            target,
            rail_face,
            point,
            zone,
            true,
            &mut class,
            Point3dClassifyOptions::default(),
        )?;
        if class.point_class() != PointClassType::Face {
            continue;
        }
        let far = if edge::start_vertex(target, side_edge)? == Some(vertex) {
            edge::end_vertex(target, side_edge)?
        } else {
            edge::start_vertex(target, side_edge)?
        };
        let Some(far) = far else {
            continue;
        };
        let p = crate::topology::vertex::point(target, far)?;
        let (on_g, within, rho) = ball_touching_with(k, target, fs, side_eu, other_face, p, None)?;
        if !on_g && within && least.is_none_or(|l| rho < l) {
            least = Some(rho);
        }
    }
    Ok(least.map(|rho| (rho, fil_edge)))
}

/// The distance `d` of a knife edge's equal chamfer whose chord passes through the profile
/// point `(x, y)` (not the fork's, #15250). The profile frame puts the tip at the origin, the
/// plane along `y = 0` with the body on `x < 0`, and the tangent circle of radius `r` about
/// `(0, -r)`. The chamfer of distance `d` is the chord between the contacts of the ball of
/// radius `d` that touches both faces: with `s = sqrt(r d)` they are `(-2s, 0)` on the plane
/// and `(-2r²s / (r² + s²), -2rs² / (r² + s²))` on the circle. Every such chord passes through
/// `A = (0, -2r)`, the circle's point opposite the tip, so the chord through `(x, y)` (with
/// `y > -2r`) has `s = -r x / (2r + y)`, and `d = s² / r = r (x / (2r + y))²`.
#[must_use]
pub fn knife_chamfer_distance_through(r: f64, x: f64, y: f64) -> f64 {
    let s = x / (2.0 * r + y);
    r * s * s
}

/// A face's surface, as [`knife_chamfer_keeps_nothing`] needs it: a plane (a point and its
/// normal) or a circular cylinder (a point of its axis, the axis and the radius).
#[derive(Clone, Copy)]
pub(crate) enum Support {
    Plane(Point3, Vec3),
    Cylinder(Point3, Vec3, f64),
}

/// A circle's centre, unit normal and radius when `curve` is one (an `SmCircle`, or an
/// ellipse whose radii agree); `None` for any other kind.
pub(crate) fn circle_of(curve: &crate::curve::curve::Curve) -> Option<(Point3, Vec3, f64)> {
    match curve.kind() {
        crate::curve::curve::CurveKind::Ellipse(c) if c.is_circle() => {
            let at = c.position();
            Some((at.origin(), at.z_axis(), c.x_radius()))
        }
        _ => None,
    }
}

/// A convex circular arc on the cap of a perpendicular extrusion has its wall
/// rail one radius axially below the arc and its cap rail one radius radially
/// inward. Certify the wall's height from its two circular rims. The cap's
/// other edges must stay outside the bound swept by its rail, or be straight
/// supporting lines through the arc's endpoints.
pub(super) fn unseeded_wall_fit(
    k: &Kernel,
    target: &mut Brep,
    solver: &SolverObject,
    margin: f64,
) -> Result<Option<FaceFit<FaceId>>> {
    use crate::curve::curve::CurveKind;
    use crate::geom::certified::{next_down, next_up};
    use crate::nurbs::math::gamma;

    let base = solver.base();
    if rolls_a_ball(solver) != (true, false) || base.rolled_faces.iter().any(Option::is_some) {
        return Ok(None);
    }
    let (Some(first), Some(second)) = (base.edgeuse(0)?, base.edgeuse(1)?) else {
        return Ok(None);
    };
    let (Some(edge), Some(a), Some(b)) = (
        eu::edge(target, first)?,
        eu::face(target, first)?,
        eu::face(target, second)?,
    ) else {
        return Ok(None);
    };
    let Some(arc) = edge::evaluation_curve(target, edge)? else {
        return Ok(None);
    };
    let Some((centre, axis, radius)) = circle_of(&arc) else {
        return Ok(None);
    };
    let (wall, wall_origin, wall_axis, wall_radius, cap, cap_origin, cap_normal) =
        match (support_of(target, a)?, support_of(target, b)?) {
            (Some(Support::Cylinder(o, d, r)), Some(Support::Plane(p, n))) => (a, o, d, r, b, p, n),
            (Some(Support::Plane(p, n)), Some(Support::Cylinder(o, d, r))) => (b, o, d, r, a, p, n),
            _ => return Ok(None),
        };
    let roundoff =
        gamma(8) * (1.0 + centre.length() + wall_origin.length() + cap_origin.length() + radius);
    let clearance = 4.0 * roundoff;
    let same_axis = |other: Vec3| axis.cross(other).length() <= gamma(8);
    if !roundoff.is_finite()
        || !same_axis(wall_axis)
        || !same_axis(cap_normal)
        || (centre - wall_origin).cross(axis).length() > roundoff
        || (centre - cap_origin).dot(axis).abs() > roundoff
        || (radius - wall_radius).abs() > roundoff
    {
        return Ok(None);
    }

    let (Some(start), Some(end)) = edge::start_end_vertices(target, edge)? else {
        return Ok(None);
    };
    if start == end {
        return Ok(None);
    }
    let wall_edges = crate::topology::face::p4::edges(target, wall, None, false, None)?;
    if wall_edges.len() != 4 {
        return Ok(None);
    }
    let mut rim = None;
    let mut axial = Vec::new();
    for other in wall_edges.into_iter().filter(|&other| other != edge) {
        let (Some(a), Some(b)) = edge::start_end_vertices(target, other)? else {
            return Ok(None);
        };
        match ([start, end].contains(&a), [start, end].contains(&b)) {
            (false, false) if rim.is_none() => rim = Some((other, [a, b])),
            (true, false) => axial.push((other, a, b)),
            (false, true) => axial.push((other, b, a)),
            _ => return Ok(None),
        }
    }
    let Some((rim, rim_vertices)) = rim else {
        return Ok(None);
    };
    let [(first, top_a, foot_a), (second, top_b, foot_b)] = axial.as_slice() else {
        return Ok(None);
    };
    if top_a == top_b
        || foot_a == foot_b
        || ![foot_a, foot_b]
            .into_iter()
            .all(|v| rim_vertices.contains(v))
    {
        return Ok(None);
    }
    let straight = |curve: &crate::curve::curve::Curve| -> Result<bool> {
        Ok(match curve.kind() {
            CurveKind::Line(_) => true,
            CurveKind::BSpline(spline) => {
                spline.degree()? == 1 && spline.number_control_points()? == 2
            }
            _ => false,
        })
    };
    for seam in [*first, *second] {
        let Some(line) = edge::evaluation_curve(target, seam)? else {
            return Ok(None);
        };
        let ends = line.ends(k)?;
        if !straight(&line)? || !(ends.end - ends.start).unitize().is_ok_and(same_axis) {
            return Ok(None);
        }
    }
    let Some(rim_arc) = edge::evaluation_curve(target, rim)? else {
        return Ok(None);
    };
    let Some((rim_centre, rim_axis, rim_radius)) = circle_of(&rim_arc) else {
        return Ok(None);
    };
    let delta = rim_centre - centre;
    let height = delta.dot(axis).abs();
    if !same_axis(rim_axis)
        || delta.cross(axis).length() > roundoff
        || (radius - rim_radius).abs() > roundoff
        || !(height - margin > 2.0 * clearance && height < 0.5 * radius)
    {
        return Ok(None);
    }
    let midpoint = arc.evaluate_point(k, edge::interval(target, edge)?.evaluate(0.5))?;
    let rim_midpoint = rim_arc.evaluate_point(k, edge::interval(target, rim)?.evaluate(0.5))?;
    if (midpoint + delta - rim_midpoint).length() > roundoff {
        return Ok(None);
    }
    // Certify the orientation: the cap rail of a hole would move outwards
    // instead of inwards. The wall's opposite rim must also be inside the cap.
    let (Ok(radial), Ok(up)) = ((midpoint - centre).unitize(), (-delta).unitize()) else {
        return Ok(None);
    };
    for (face, direction) in [(wall, radial), (cap, up)] {
        let Some(outside) = crate::topology::face::p2::outer_faceuse(target, face)? else {
            return Ok(None);
        };
        let Some(shell) = target.faceuse(outside)?.shell else {
            return Ok(None);
        };
        if target.shell(shell)?.region != target.infinite_region() {
            return Ok(None);
        }
        match crate::query::api_queries::face_normal_at_edge(k, target, edge, face, outside) {
            Ok(frame) if frame.normal.value.dot(direction) > 0.5 + frame.normal.bound => {}
            Err(error) if error.is_unported_or_cancelled() => return Err(error),
            _ => return Ok(None),
        }
    }

    // The cap rail moves at most the wall height from the chosen arc. A
    // straight incident boundary is also safe if it supports the whole circle.
    let mut rail_bound = edge_bounding_box(k, target, edge, false)?;
    rail_bound.expand_absolute(next_up(height + clearance));
    for other in crate::topology::face::p4::edges(target, cap, None, false, None)? {
        if other == edge
            || rail_bound.are_disjoint(&edge_bounding_box(k, target, other, false)?, 0.0)
        {
            continue;
        }
        let ends = edge::start_end_vertices(target, other)?;
        if ![ends.0, ends.1]
            .into_iter()
            .flatten()
            .any(|v| [start, end].contains(&v))
        {
            return Ok(None);
        }
        let Some(curve) = edge::evaluation_curve(target, other)? else {
            return Ok(None);
        };
        let ends = curve.ends(k)?;
        let Ok(direction) = (ends.end - ends.start).unitize() else {
            return Ok(None);
        };
        let distance = (centre - ends.start).cross(direction).length();
        if !straight(&curve)? || !distance.is_finite() || distance < radius - roundoff {
            return Ok(None);
        }
    }
    Ok(Some(FaceFit {
        size: next_down(height - clearance),
        kind: FitKind::Radius,
        face: Some(wall),
        at: Some(rim_midpoint),
        smooth_bound: false,
    }))
}

/// The face's surface when it is a plane or a circular cylinder (a cone that is a cylinder,
/// or a circle extruded along its normal); `None` for any other kind or no surface.
pub(crate) fn support_of(target: &Brep, f: FaceId) -> Result<Option<Support>> {
    let Some(surface) = crate::topology::face::p2::surface(target, f)? else {
        return Ok(None);
    };
    Ok(match surface.kind() {
        SurfaceKind::Plane(p) => {
            let (point, normal, _) = p.is_planar();
            Some(Support::Plane(point, normal))
        }
        SurfaceKind::Cone(c) if c.is_cylinder() => {
            let canonical = c.canonical();
            Some(Support::Cylinder(
                canonical.origin.origin(),
                canonical.origin.z_axis(),
                canonical.radius,
            ))
        }
        SurfaceKind::SurfOfExtrusion(s) => {
            s.gen_curve
                .as_ref()
                .and_then(circle_of)
                .and_then(|(centre, normal, radius)| {
                    let v = s.extrusion_vector();
                    let n = v.length();
                    (n > EFF_ZERO && v.cross(normal).length() <= EFF_ZERO * n)
                        .then_some(Support::Cylinder(centre, normal, radius))
                })
        }
        _ => None,
    })
}

/// The profile frame of a knife edge between a plane and a circular cylinder tangent to it
/// along the edge ([`knife_chamfer_keeps_nothing`]): the tip, the edge's direction and
/// length, the unit vector from the edge toward the cylinder's axis, the radius and the
/// edge's tolerance.
struct KnifeFrame {
    tip: Point3,
    along: Vec3,
    length: f64,
    toward_axis: Vec3,
    radius: f64,
    tol: f64,
}

impl KnifeFrame {
    /// A point's height along the edge from the tip and its two profile components: along
    /// the plane (square to the edge, one way) and up out of the plane, away from the axis.
    fn profile(&self, p: Point3) -> (f64, f64, f64) {
        let q = p - self.tip;
        let up = -self.toward_axis;
        (q.dot(self.along), q.dot(self.along.cross(up)), q.dot(up))
    }

    /// Whether a direction is parallel to the edge, to the edge's tolerance over its length.
    fn parallel(&self, v: Vec3) -> bool {
        let n = v.length();
        n > EFF_ZERO && v.cross(self.along).length() <= n * self.tol / self.length
    }

    /// Whether a direction is square to the edge, to the edge's tolerance over its length.
    fn square(&self, v: Vec3) -> bool {
        let n = v.length();
        n > EFF_ZERO && v.dot(self.along).abs() <= n * self.tol / self.length
    }
}

/// The knife edge `e`'s frame when it lies between a plane and a circular cylinder tangent
/// to the plane along it (the plane parallel to the axis, at the radius from it, the edge on
/// both); `None` otherwise.
fn knife_frame(k: &Kernel, target: &Brep, e: EdgeId) -> Result<Option<KnifeFrame>> {
    let Some(curve) = edge::curve(target, e)? else {
        return Ok(None);
    };
    let ivl = edge::interval(target, e)?;
    let p0 = curve.evaluate_point(k, ivl.min())?;
    let p1 = curve.evaluate_point(k, ivl.max())?;
    let tol = edge::tolerance(target, e)?;
    let faces = edge::faces(target, e, None)?;
    let (Some(&f0), Some(&f1), 2) = (faces.first(), faces.get(1), faces.len()) else {
        return Ok(None);
    };
    let ((plane_point, normal), (axis_point, axis, radius)) =
        match (support_of(target, f0)?, support_of(target, f1)?) {
            (Some(Support::Plane(p, n)), Some(Support::Cylinder(a, t, r)))
            | (Some(Support::Cylinder(a, t, r)), Some(Support::Plane(p, n))) => ((p, n), (a, t, r)),
            _ => return Ok(None),
        };
    let (n, t) = (normal.length(), axis.length());
    if !(n > EFF_ZERO && t > EFF_ZERO && radius > tol) {
        return Ok(None);
    }
    let (normal, mut along) = (normal / n, axis / t);
    let length = (p1 - p0).dot(along);
    if length < 0.0 {
        along = -along;
    }
    let length = length.abs();
    if !(length > tol) {
        return Ok(None);
    }
    // the plane's side the axis lies on, at the radius
    let height = (axis_point - plane_point).dot(normal);
    if (height.abs() - radius).abs() > tol {
        return Ok(None);
    }
    let frame = KnifeFrame {
        tip: p0,
        along,
        length,
        toward_axis: if height > 0.0 { normal } else { -normal },
        radius,
        tol,
    };
    // the plane parallel to the axis; the edge's ends on the plane and on the cylinder
    let off_axis = |p: Point3| {
        let w = p - axis_point;
        (w - along * w.dot(along)).length()
    };
    if !frame.square(normal)
        || [p0, p1].iter().any(|&p| {
            (p - plane_point).dot(normal).abs() > tol || (off_axis(p) - radius).abs() > tol
        })
    {
        return Ok(None);
    }
    Ok(Some(frame))
}

/// The points of an arc of the circle about `(ox, oy)` of radius `radius` in the knife's
/// profile, from `ends[0]` through `ends[1]` to `ends[2]` (profile points), whose
/// components are extreme for the conditions of [`knife_chamfer_keeps_nothing`]: the tangent
/// points from `A` (where the chord's distance is extreme on the circle), the points
/// farthest each way along and out of the plane, and the point nearest the knife's axis;
/// those on the arc.
fn arc_candidates(
    frame: &KnifeFrame,
    (ox, oy): (f64, f64),
    radius: f64,
    ends: [(f64, f64); 3],
) -> Vec<(f64, f64)> {
    let angle = |(x, y): (f64, f64)| det::atan2(y - oy, x - ox);
    let turn = |a: f64, from: f64| (a - from).rem_euclid(crate::math::TWO_PI);
    let [s, m, f] = ends.map(angle);
    let [(sx, sy), _, (fx, fy)] = ends;
    let closed = ((sx - fx) * (sx - fx) + (sy - fy) * (sy - fy)).sqrt() <= frame.tol;
    let (to_mid, to_end) = (turn(m, s), turn(f, s));
    let on_arc = |a: f64| {
        closed || {
            let t = turn(a, s);
            if to_mid <= to_end {
                t <= to_end
            } else {
                t >= to_end || t == 0.0
            }
        }
    };
    let r = frame.radius;
    let mut points = vec![
        (ox + radius, oy),
        (ox - radius, oy),
        (ox, oy + radius),
        (ox, oy - radius),
    ];
    // the point nearest the axis, at (0, -r)
    let (cx, cy) = (-ox, -r - oy);
    let to_axis = (cx * cx + cy * cy).sqrt();
    if to_axis > EFF_ZERO {
        points.push((ox + radius * cx / to_axis, oy + radius * cy / to_axis));
    }
    // the tangent points from A = (0, -2r)
    let (vx, vy) = (-ox, -2.0 * r - oy);
    let l = (vx * vx + vy * vy).sqrt();
    if l > radius {
        let phi = det::acos(radius / l);
        let (ux, uy) = (vx / l, vy / l);
        for sign in [1.0, -1.0] {
            let (sn, cs) = det::sin_cos(sign * phi);
            points.push((
                ox + radius * (ux * cs - uy * sn),
                oy + radius * (ux * sn + uy * cs),
            ));
        }
    }
    points.retain(|&p| on_arc(angle(p)));
    points
}

/// The distance beyond which a knife edge's equal chamfer keeps nothing of the body (not
/// the fork's, #15250), computed from the geometry: `None` unless `e` lies between a plane
/// and a circular cylinder tangent to it along `e` ([`knife_chamfer_distance_through`]'s
/// profile), and the body is one the chord's sweep covers whole. The chord pivots about the
/// cylinder's line opposite the edge, so the largest distance is the largest
/// [`knife_chamfer_distance_through`] over the body, a quotient of linear functions of the
/// profile point: reached on the body's boundary, and on a planar face on its edges.
///
/// Every face must be a plane or a cylinder along the edge. Each edge then lies where its
/// faces' surfaces meet, whatever its curve's representation: between two planes, or a
/// plane along the axis and a cylinder, or two cylinders (or two faces of one cylinder at a
/// seam along its axis), a line, whose extremes are its ends; between a plane square to the
/// axis and a cylinder, or two faces of one cylinder split across its axis, an arc of the
/// cylinder's circle, whose extremes are its ends and its points where the chord through `A` is
/// tangent to it. Any other plane, face or edge gives `None`, never a guess.
///
/// The body must lie within the edge's length along it, on the material side of the plane,
/// outside the cylinder, above `A` and on one side of the edge: then the chord of the
/// largest distance takes all of it. Open: the distance itself keeps a point. The caller
/// notes it less the fit margin.
///
/// # Errors
///
/// Those of the evaluations and topology lookups.
pub fn knife_chamfer_keeps_nothing(k: &Kernel, target: &Brep, e: EdgeId) -> Result<Option<f64>> {
    let Some(frame) = knife_frame(k, target, e)? else {
        return Ok(None);
    };
    let mut supports = BTreeMap::new();
    for &f in target.face_list() {
        let fits = match support_of(target, f)? {
            Some(p @ Support::Plane(..)) => Some(p),
            Some(c @ Support::Cylinder(_, axis, _)) => frame.parallel(axis).then_some(c),
            None => None,
        };
        let Some(support) = fits else {
            return Ok(None);
        };
        supports.insert(f, support);
    }
    let (r, tol) = (frame.radius, frame.tol);
    // profile points (height, x, y) and the profile segments of the line edges
    let mut points: Vec<(f64, f64, f64)> = Vec::new();
    let mut segments: Vec<[(f64, f64); 2]> = Vec::new();
    for &v in target.vertex_list() {
        points.push(frame.profile(crate::topology::vertex::point(target, v)?));
    }
    for &ei in target.edge_list() {
        let Some(curve) = edge::curve(target, ei)? else {
            return Ok(None);
        };
        let ivl = edge::interval(target, ei)?;
        let ends = [
            frame.profile(curve.evaluate_point(k, ivl.min())?),
            frame.profile(curve.evaluate_point(k, ivl.evaluate(0.5))?),
            frame.profile(curve.evaluate_point(k, ivl.max())?),
        ];
        points.extend([ends[0], ends[2]]);
        let mut planes = Vec::new();
        let mut cylinders = Vec::new();
        for f in edge::faces(target, ei, None)? {
            match supports.get(&f) {
                Some(Support::Plane(_, n)) => planes.push(*n),
                Some(&Support::Cylinder(a, _, rho)) => cylinders.push((a, rho)),
                None => return Ok(None),
            }
        }
        // a plane across the axis (its normal along it), or neither along nor across it
        let plane_across = planes.iter().any(|&n| frame.parallel(n));
        let plane_oblique = planes
            .iter()
            .any(|&n| !frame.parallel(n) && !frame.square(n));
        let line = || [(ends[0].1, ends[0].2), (ends[2].1, ends[2].2)];
        match (planes.len(), cylinders.as_slice()) {
            (2, []) => segments.push(line()),
            (1, [_]) if !plane_across && !plane_oblique => segments.push(line()),
            (0, [_, _] | [_]) => {
                let (a, rho) = cylinders.first().copied().unwrap_or((Point3::UNDEF, 0.0));
                let same = cylinders.iter().all(|&(b, s)| {
                    (s - rho).abs() <= tol && {
                        let w = b - a;
                        (w - frame.along * w.dot(frame.along)).length() <= tol
                    }
                });
                // an edge whose three points share one profile point runs along the axis:
                // a seam between two faces of one cylinder split along its length, a line
                let along_axis = ends.iter().all(|&(_, x, y)| {
                    let (dx, dy) = (x - ends[0].1, y - ends[0].2);
                    (dx * dx + dy * dy).sqrt() <= tol
                });
                if same && !along_axis {
                    // on one cylinder, across its axis: an arc of its circle
                    let (_, ox, oy) = frame.profile(a);
                    let arc = ends.map(|(_, x, y)| (x, y));
                    points.extend(
                        arc_candidates(&frame, (ox, oy), rho, arc)
                            .into_iter()
                            .map(|(x, y)| (ends[0].0, x, y)),
                    );
                } else {
                    // two cylinders along the axis meet in lines along it, and so do two
                    // faces of one cylinder at a seam along it
                    segments.push(line());
                }
            }
            (1, [(a, rho)]) if plane_across => {
                let (_, ox, oy) = frame.profile(*a);
                let arc = ends.map(|(_, x, y)| (x, y));
                points.extend(
                    arc_candidates(&frame, (ox, oy), *rho, arc)
                        .into_iter()
                        .map(|(x, y)| (ends[0].0, x, y)),
                );
            }
            _ => return Ok(None),
        }
    }
    // the side of the edge the body lies on
    let sign = if points.iter().all(|&(_, x, _)| x <= tol) {
        1.0
    } else if points.iter().all(|&(_, x, _)| x >= -tol) {
        -1.0
    } else {
        return Ok(None);
    };
    // no line edge runs into the cylinder (an arc's nearest point is among its points)
    for [(x0, y0), (x1, y1)] in segments {
        let (dx, dy) = (x1 - x0, y1 - y0);
        let len2 = dx * dx + dy * dy;
        let t = if len2 > 0.0 {
            smos_max(0.0, smos_min(1.0, (-x0 * dx + (-r - y0) * dy) / len2))
        } else {
            0.0
        };
        let (px, py) = (x0 + t * dx, y0 + t * dy);
        if (px * px + (py + r) * (py + r)).sqrt() < r - tol {
            return Ok(None);
        }
    }
    let mut most = 0.0_f64;
    for &(z, x, y) in &points {
        let off_axis = (x * x + (y + r) * (y + r)).sqrt();
        if z < -tol
            || z > frame.length + tol
            || y > tol
            || !(y + 2.0 * r > tol)
            || off_axis < r - tol
        {
            return Ok(None);
        }
        most = smos_max(most, knife_chamfer_distance_through(r, sign * x, y));
    }
    Ok((most > 0.0).then_some(most))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
    use super::{knife_chamfer_distance_through, root_between, root_of_halvings};

    /// The most points the replay of the halvings evaluates in these cases, inside a bracket
    /// of `4 EPSILON b`: one per halving that still splits its doubles, about `log2` of them.
    const REPLAY_MOST: usize = 8;

    /// The fork's search: 60 halvings of `[a, b]` (`h(a) > 0 >= h(b)`).
    fn bisected(h: impl Fn(f64) -> f64, (mut a, mut b): (f64, f64)) -> f64 {
        for _ in 0..60 {
            let mid = 0.5 * (a + b);
            if h(mid) > 0.0 {
                a = mid;
            } else {
                b = mid;
            }
        }
        0.5 * (a + b)
    }

    /// T-5606: the root of 40 halvings (`bands_meet_at`'s bisection) is that bisection's own,
    /// bit for bit, and takes fewer evaluations than its 40 where `h` is smooth: the bands of
    /// two rims of a 1 mm wall meet at 0.5, the least gap between them `1 - 2 rho`.
    #[test]
    fn forty_halvings_are_replayed_bit_for_bit_in_fewer_evaluations() {
        type Case = (&'static str, fn(f64) -> f64, (f64, f64));
        let cases: [Case; 5] = [
            ("thin wall", |x| 1.0 - 2.0 * x, (0.25, 0.5)),
            ("thin wall, asked 0.501", |x| 1.0 - 2.0 * x, (0.25, 0.501)),
            ("curved", |x| crate::math::det::cos(x) - x, (0.0, 1.0)),
            (
                "kinked",
                |x| if x < 0.3 { 0.3 - x } else { 1e-6 * (0.3 - x) },
                (0.0, 0.5),
            ),
            (
                "root at the top",
                |x| if x < 5.0 { 5.0 - x } else { 0.0 },
                (4.6875, 5.0),
            ),
        ];
        for (what, h, (a, b)) in cases {
            let calls = std::cell::Cell::new(0);
            let mut counted = |x: f64| {
                calls.set(calls.get() + 1);
                Ok(Some(h(x)))
            };
            let found = root_of_halvings(&mut counted, (a, h(a)), (b, h(b)), 40)
                .unwrap()
                .unwrap();
            let (mut lo, mut hi) = (a, b);
            for _ in 0..40 {
                let mid = 0.5 * (lo + hi);
                if h(mid) > 0.0 {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            let halved = 0.5 * (lo + hi);
            assert_eq!(
                found.to_bits(),
                halved.to_bits(),
                "{what}: {found} vs {halved}"
            );
            assert!(
                calls.get() <= 40 + 1 + REPLAY_MOST,
                "{what}: {} evaluations",
                calls.get()
            );
            if what.starts_with("thin wall") {
                assert!(
                    calls.get() <= 1 + REPLAY_MOST,
                    "{what}: {} evaluations",
                    calls.get()
                );
            }
        }
    }

    /// The root search finds the root the 60 halvings find, bit for bit, in a few evaluations
    /// where `h` is smooth (straight, as between two planes, or curved), and never in more
    /// than the halvings to `4 EPSILON b` take, plus one, plus the few the replay of the
    /// halvings evaluates inside that bracket: steep at one end of the bracket, kinked at the
    /// root, or with its root at the top. Where `h` has no value at a point it asks, none.
    #[test]
    fn the_root_search_finds_the_halvings_root_in_a_few_steps() {
        type Case = (&'static str, fn(f64) -> f64, (f64, f64), Option<usize>);
        let cases: [Case; 6] = [
            ("straight", |x| 7.5 - x, (7.265625, 7.5), Some(3)),
            ("straight, inside", |x| 0.09 - x, (0.0, 0.3125), Some(3)),
            (
                "curved",
                |x| crate::math::det::cos(x) - x,
                (0.0, 1.0),
                Some(10),
            ),
            (
                "steep at one end",
                |x| crate::math::det::cbrt(1e-3 - x),
                (0.0, 0.03125),
                None,
            ),
            (
                "kinked",
                |x| if x < 0.3 { 0.3 - x } else { 1e-6 * (0.3 - x) },
                (0.0, 0.5),
                None,
            ),
            (
                "root at the top",
                |x| if x < 5.0 { 5.0 - x } else { 0.0 },
                (4.6875, 5.0),
                None,
            ),
        ];
        for (what, h, (a, b), smooth) in cases {
            let calls = std::cell::Cell::new(0);
            let mut counted = |x: f64| {
                calls.set(calls.get() + 1);
                Ok(Some(h(x)))
            };
            let found = root_between(&mut counted, (a, h(a)), (b, h(b)))
                .unwrap()
                .unwrap();
            let halved = bisected(h, (a, b));
            eprintln!(
                "{what}: {} evaluations, {found:e} vs {halved:e}",
                calls.get()
            );
            assert_eq!(
                found.to_bits(),
                halved.to_bits(),
                "{what}: {found} vs {halved}"
            );
            // the halvings from b - a to 4 EPSILON b, plus one, plus the replay's few
            let (mut halvings, mut w) = (0, b - a);
            while w > 4.0 * f64::EPSILON * b {
                w *= 0.5;
                halvings += 1;
            }
            assert!(
                calls.get() <= halvings + 1 + REPLAY_MOST,
                "{what}: {} evaluations, halving takes {halvings}",
                calls.get()
            );
            // (the narrowing's few where `h` is smooth, plus the replay's)
            if let Some(most) = smooth {
                assert!(
                    calls.get() <= most + REPLAY_MOST,
                    "{what}: {} evaluations",
                    calls.get()
                );
            }
        }
        let mut none = |_: f64| Ok(None);
        assert!(root_between(&mut none, (0.0, 1.0), (1.0, -1.0))
            .unwrap()
            .is_none());
    }

    /// The contacts of the ball of radius `d` touching the plane `y = 0` from below and the
    /// circle of radius `r` about `(0, -r)` from outside: its centre `(-b, -d)` with
    /// `b² + (r - d)² = (r + d)²`, the plane contact above it, the circle contact on the
    /// line between the two centres. Built from the ball, not from the chord's closed form.
    fn contacts(r: f64, d: f64) -> ([f64; 2], [f64; 2]) {
        let b = ((r + d) * (r + d) - (r - d) * (r - d)).sqrt();
        let centre = [-b, -d];
        let to = [centre[0], centre[1] + r];
        let n = (to[0] * to[0] + to[1] * to[1]).sqrt();
        ([-b, 0.0], [r * to[0] / n, -r + r * to[1] / n])
    }

    /// Every chord passes through `A = (0, -2r)`, the circle's point opposite the tip, and
    /// the distance through any point of it, `r (x / (2r + y))²`, is the chord's own.
    #[test]
    fn the_chord_pivots_about_the_point_opposite_the_tip() {
        for r in [0.5, 21.0, 1000.0] {
            for d in [1e-3 * r, 0.3 * r, r, 4.0 * r, 9.0 * r] {
                let (flat, wall) = contacts(r, d);
                let a = [0.0, -2.0 * r];
                let u = [flat[0] - a[0], flat[1] - a[1]];
                let v = [wall[0] - a[0], wall[1] - a[1]];
                let cross = u[0] * v[1] - u[1] * v[0];
                let scale = (u[0] * u[0] + u[1] * u[1]).sqrt() * (v[0] * v[0] + v[1] * v[1]).sqrt();
                assert!(cross.abs() <= 1e-12 * scale, "r {r} d {d}: {cross}");
                // the closed form of the contacts, s = sqrt(r d)
                let s = (r * d).sqrt();
                assert!((flat[0] + 2.0 * s).abs() <= 1e-12 * s);
                let q = r * r + s * s;
                assert!((wall[0] + 2.0 * r * r * s / q).abs() <= 1e-12 * r);
                assert!((wall[1] + 2.0 * r * s * s / q).abs() <= 1e-12 * r);
                for t in [0.0, 0.25, 0.5, 1.0] {
                    let p = [
                        flat[0] + t * (wall[0] - flat[0]),
                        flat[1] + t * (wall[1] - flat[1]),
                    ];
                    let got = knife_chamfer_distance_through(r, p[0], p[1]);
                    assert!((got - d).abs() <= 1e-12 * d, "r {r} d {d} t {t}: {got}");
                }
            }
        }
    }

    /// The issue's part (#15250): R 21, tip 62 1/6 from the far side. Its far bottom corner
    /// is reached at TIP² / R, its far top corner at TIP² / 4R, the arc's foot at R.
    #[test]
    fn the_issue_parts_corners_are_reached_in_closed_form() {
        const R: f64 = 21.0;
        const TIP: f64 = 62.0 + 1.0 / 6.0;
        let at = |x: f64, y: f64| knife_chamfer_distance_through(R, x, y);
        assert!((at(-TIP, -R) - TIP * TIP / R).abs() <= 1e-12 * TIP * TIP / R);
        assert!((at(-TIP, 0.0) - TIP * TIP / (4.0 * R)).abs() <= 1e-12 * TIP * TIP);
        assert!((at(-R, -R) - R).abs() <= 1e-12 * R);
        assert!((at(-TIP, -R) - 184.033_068_783_068_8).abs() < 1e-9);
    }

    /// The sphere's bound of an edge's distance to a support never passes the edge's points'.
    #[test]
    fn the_distance_to_a_support_is_never_past_the_edges_nearest_point() {
        use crate::blend::fillet_executive::session::SolverObject;
        use crate::blend::fillet_geom::p1::{FilletBrep, FilletSolverId};
        use crate::blend::fillet_standard_solver::p1::constant_radius_from_edgeuse;
        use crate::primitive::api_primitives::create_box;
        use crate::surface::surface::SurfaceKind;
        use crate::topology::{edge, edgeuse::p1 as eu};

        let mut k = crate::Kernel::default();
        let mut b = create_box(&mut k, crate::Point3::ZERO, 40.0, 30.0, 10.0).unwrap();
        let edges: Vec<_> = b.edges().ids().collect();
        let edgeuse = eu::primary_edgeuse(&b, edges[0]).unwrap().unwrap();
        let mut pseudo = FilletBrep::new();
        let solver = constant_radius_from_edgeuse(
            &k,
            &mut b,
            &mut pseudo,
            FilletSolverId(0),
            1e-6,
            0.5,
            0.03,
            1.0,
            edgeuse,
            None,
        )
        .unwrap();
        let solver = SolverObject::ConstantRadius(Box::new(solver));
        let mut most = 0.0_f64;
        for lk in 0..2 {
            let slot = solver.base().surface(lk).unwrap().unwrap();
            let SurfaceKind::Plane(plane) = slot.surface.base_surface().kind() else {
                panic!("a box's face is a plane")
            };
            let (at, normal, _) = plane.is_planar();
            for &e in &edges {
                let curve = edge::evaluation_curve(&b, e).unwrap().unwrap().clone();
                let ivl = edge::interval(&b, e).unwrap();
                let far = super::distance_to_support(&k, &solver, lk, &curve, &ivl, 1e-6).unwrap();
                for t in [0.0, 0.5, 1.0] {
                    let q = curve.evaluate_point(&k, ivl.evaluate(t)).unwrap();
                    assert!(far <= (q - at).dot(normal).abs(), "side {lk}: {far}");
                }
                most = most.max(far);
            }
        }
        assert!(most > 20.0, "{most}");
    }

    /// The least size a box's rounds are bounded at is the width of the narrower face beside the
    /// edge, whichever edge is asked first and whichever edges are left out by their distance.
    #[test]
    fn a_box_edge_is_bounded_by_its_narrower_face() {
        use crate::blend::fillet_executive::session::SolverObject;
        use crate::blend::fillet_geom::p1::{FilletBrep, FilletSolverId};
        use crate::blend::fillet_standard_solver::p1::constant_radius_from_edgeuse;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::{edge, edgeuse::p1 as eu};

        let mut k = crate::Kernel::default();
        let mut b = create_box(&mut k, crate::Point3::ZERO, 40.0, 30.0, 10.0).unwrap();
        let edges: Vec<_> = b.edges().ids().collect();
        for (i, &e) in edges.iter().enumerate() {
            let curve = edge::evaluation_curve(&b, e).unwrap().unwrap();
            let ivl = edge::interval(&b, e).unwrap();
            let along = curve.evaluate_point(&k, ivl.max()).unwrap()
                - curve.evaluate_point(&k, ivl.min()).unwrap();
            let width = [(along.x, 40.0_f64), (along.y, 30.0), (along.z, 10.0)]
                .into_iter()
                .filter(|(d, _)| d.abs() < 1e-6)
                .map(|(_, w)| w)
                .fold(f64::INFINITY, f64::min);
            let edgeuse = eu::primary_edgeuse(&b, e).unwrap().unwrap();
            let mut pseudo = FilletBrep::new();
            let solver = constant_radius_from_edgeuse(
                &k,
                &mut b,
                &mut pseudo,
                FilletSolverId(0),
                1e-6,
                0.5,
                0.03,
                0.75 * width,
                edgeuse,
                None,
            )
            .unwrap();
            let mut solver = SolverObject::ConstantRadius(Box::new(solver));
            let bound = super::least_bound_on_its_faces(&k, &mut b, &mut solver, None)
                .unwrap()
                .unwrap();
            let size = bound.size;
            assert!((size - width).abs() < 1e-6, "edge {i}: {size}");
        }
    }

    /// A face index past the solver's two is the caller's input, refused before it is read:
    /// `1 - lk` would underflow (a debug panic, a release wrap to a missing surface's
    /// `SM_ERR_NULL_POINTER`). Review of #20927.
    #[test]
    fn a_face_index_past_the_solvers_two_is_invalid_input() {
        use crate::blend::fillet_executive::session::SolverObject;
        use crate::blend::fillet_solver::p1::FilletSolver;
        use crate::blend::fillet_standard_solver::p1::ConstantDistanceFs;
        let k = crate::Kernel::default();
        let target = crate::Brep::new();
        let mut solver = SolverObject::ConstantDistance(Box::new(ConstantDistanceFs {
            solver: FilletSolver::new(1e-6, 0.5, 0.03),
            distance: 1.0,
        }));
        for lk in [2, 7, usize::MAX] {
            let e = super::ball_through(
                &k,
                &target,
                &mut solver,
                lk,
                crate::math::Point3::new(0.0, 0.0, 0.0),
                1.0,
                None,
            )
            .unwrap_err();
            assert_eq!(
                e.blend_failure(),
                Some(&crate::error::blend::BlendFailure::SolverFaceIndexInvalid { index: lk }),
                "{e:?}"
            );
            assert_eq!(
                e.kind(),
                crate::error::ErrorKind::InvalidInput,
                "lk {lk}: {e:?}"
            );
            assert_eq!(
                e.upstream_status(),
                Some(crate::error::SM_ERR_INVALID_INPUT),
                "lk {lk}: {e:?}"
            );
        }
    }

    /// The closed-form spine extracted from a circular edge support (`OffsetSurface(-r, Torus)`)
    /// gives the exact Euclidean distance inside the normal fan, the exact signed distance to
    /// each bounding face's tangent plane outside it, and negative distance on the back side.
    #[test]
    fn edge_spine_circle_signed_distance_matches_wedge_geometry() {
        use crate::blend::edge_support::{edge_support, FanParameter, FanReach};
        use crate::curve::curve::Curve;
        use crate::curve::ellipse::Ellipse;
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::geom::extent1d::Extent1d;
        use crate::math::{Point3, Vec3};

        let k = crate::Kernel::default();
        let frame = Axis2Placement::new(Point3::new(0.0, 0.0, 60.0), Vec3::X, Vec3::Y);
        let circle: Curve = Ellipse::create_canonical_circle(&k, &frame, 10.0, None, None)
            .unwrap()
            .into();
        let ivl = Extent1d::from_min_max(0.0, 360.0);
        // Fan from +radial (cylinder wall) to +Z (top cap): [0 deg, 90 deg].
        let sup = edge_support(
            &k,
            &circle,
            ivl,
            [Vec3::X, Vec3::Z],
            0.0,
            50.0,
            1e-9,
            FanReach::Normals,
        )
        .unwrap()
        .unwrap();
        assert_eq!(sup.fan, FanParameter::V);
        let nat = sup.surface.natural_uv_domain_with_nurb(&k).unwrap();
        let spine = super::EdgeSpine::from_surface(&sup.surface, sup.fan, &nat, &nat)
            .expect("circular edge support spine");

        // Inside the fan (dr = 3, dz = 4): exact Euclidean distance = 5.
        let p_in = Point3::new(13.0, 0.0, 64.0);
        let foot = spine.foot(p_in).unwrap();
        let (_, d) = spine.distance_and_signed(p_in);
        assert!(foot.distance(Point3::new(10.0, 0.0, 60.0)) < 1e-12);
        assert!((d - 5.0).abs() < 1e-12, "inside fan: {d}");

        // Below the rim (wall side, z = 20, r = 33): clamped to +radial -> r - 10 = 23.
        let (_, d_wall) = spine.distance_and_signed(Point3::new(33.0, 0.0, 20.0));
        assert!((d_wall - 23.0).abs() < 1e-12, "wall side: {d_wall}");

        // Above the cap (r = 4, z = 72): clamped to +Z -> z - 60 = 12.
        let (_, d_cap) = spine.distance_and_signed(Point3::new(4.0, 0.0, 72.0));
        assert!((d_cap - 12.0).abs() < 1e-12, "cap side: {d_cap}");

        // On the circle's axis (r = 0, z = 72): foot is non-unique, signed distance stays 12
        // so an axis-crossing scan sample does not abort the search.
        let p_axis = Point3::new(0.0, 0.0, 72.0);
        assert!(spine.foot(p_axis).is_none());
        let (dist_axis, d_axis) = spine.distance_and_signed(p_axis);
        assert!((dist_axis - crate::math::det::hypot(10.0, 12.0)).abs() < 1e-12);
        assert!((d_axis - 12.0).abs() < 1e-12, "on axis: {d_axis}");

        // Ray crossing the axis at rho = 1 (`q = (1, 0, 72)`, `n = -X`): exact touching radius
        // satisfies `(r_c - 10)^2 + 12^2 = rho^2` with `r_c = rho - 1`, giving `rho = 265 / 22`,
        // regardless of whether a coarse sample (`max = 32`, `hi = 1`) lands on the axis.
        let q = Point3::new(1.0, 0.0, 72.0);
        let n = Vec3::new(-1.0, 0.0, 0.0);
        let want = 265.0 / 22.0;
        for max in [32.0_f64, 64.0] {
            let mut h_edge = |rho: f64| -> crate::error::Result<Option<f64>> {
                let (_, signed) = spine.distance_and_signed(q + n * rho);
                Ok(Some(signed - rho))
            };
            let (_, mut h_lo) = spine.distance_and_signed(q);
            let mut lo = 0.0;
            let mut found = None;
            for i in 1..=super::STEPS {
                let hi = max * i as f64 / super::STEPS as f64;
                let h_hi = h_edge(hi).unwrap().unwrap();
                if h_hi > 0.0 {
                    lo = hi;
                    h_lo = h_hi;
                    continue;
                }
                let rho = root_between(&mut h_edge, (lo, h_lo), (hi, h_hi))
                    .unwrap()
                    .unwrap();
                assert!(spine.foot(q + n * rho).is_some());
                found = Some(rho);
                break;
            }
            let got = found.expect("axis-crossing ray finds off-axis root");
            assert!((got - want).abs() < 1e-12, "max {max}: {got} vs {want}");
        }

        // Inside the solid (r = 5, z = 50): negative signed distance.
        let (_, d_in) = spine.distance_and_signed(Point3::new(5.0, 0.0, 50.0));
        assert!(d_in < 0.0, "inside solid must be negative: {d_in}");
    }

    /// The closed-form spine extracted from a straight edge support (`OffsetSurface(-r, Cone)`)
    /// gives the exact Euclidean distance inside the normal fan and exact signed plane distances
    /// outside it.
    #[test]
    fn edge_spine_line_signed_distance_matches_wedge_geometry() {
        use crate::blend::edge_support::{edge_support, FanParameter, FanReach};
        use crate::curve::curve::Curve;
        use crate::curve::line::Line;
        use crate::math::{Point3, Vec3};

        let k = crate::Kernel::default();
        let line: Curve =
            Line::from_points(Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 20.0), 3).into();
        let ivl = line.natural_interval();
        let sup = edge_support(
            &k,
            &line,
            ivl,
            [Vec3::X, Vec3::Y],
            ivl.min(),
            10.0,
            1e-9,
            FanReach::Normals,
        )
        .unwrap()
        .unwrap();
        assert_eq!(sup.fan, FanParameter::U);
        let nat = sup.surface.natural_uv_domain_with_nurb(&k).unwrap();
        let spine = super::EdgeSpine::from_surface(&sup.surface, sup.fan, &nat, &nat)
            .expect("straight edge support spine");

        // Inside the [0, 90] deg fan: (3, 4, 10) -> distance 5 to (0, 0, 10).
        let p_in = Point3::new(3.0, 4.0, 10.0);
        let foot = spine.foot(p_in).unwrap();
        let (_, d) = spine.distance_and_signed(p_in);
        assert!(foot.distance(Point3::new(0.0, 0.0, 10.0)) < 1e-12);
        assert!((d - 5.0).abs() < 1e-12, "inside fan: {d}");

        // Past the +X face (x = 7, y = -5, z = 10): clamped to +X -> signed distance 7.
        let (_, d_x) = spine.distance_and_signed(Point3::new(7.0, -5.0, 10.0));
        assert!((d_x - 7.0).abs() < 1e-12, "+X side: {d_x}");

        // Inside the solid (x = -4, y = -3, z = 10): negative signed distance.
        let (_, d_in) = spine.distance_and_signed(Point3::new(-4.0, -3.0, 10.0));
        assert!(d_in < 0.0, "inside solid must be negative: {d_in}");
    }
}
