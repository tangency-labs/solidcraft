//! Per-edge two-offset preparation using the session's existing solver lifecycle.
//!
//! Upstream: `source/SMLib/src/SmFilletExecutive.cpp`,
//! `source/SMLib/src/SmFilletStandardSolver.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`FilletSession::prepare_per_edge_two_offsets`] | `SetFilletParameters` setup with `SmConstantRadiusFS::pdOptSecondRadius` |
//! | [`FilletSession::prepare_chamfers`] | not upstream (#2486): chamfers by their sizes, kept in their definitions |
//! | [`FilletSession::prepare_chamfers_along`] | not upstream: the same, each first size along a face the caller names |
//!
//! Deviations: explicit generator descriptors replace cross-section type codes.
//! List sizes and live edges are checked before changing session state. A knife edge's
//! chamfer of distances has no wedge for its definition: it is the linear section on the
//! offsets whose feet are those distances along the faces' curves from the edge
//! ([`crate::blend::chamfer_section::knife`]); or, for designs saved before, the linear
//! section on the ball of radius the distance (#2793,
//! `FilletSession::set_chamfers_as_before`). No recursion.

use super::chain_sizes::{plan, Hold, May, Member, Plan, FAR_FROM_THE_SIZE};
use super::own_sections::{own_sections, Member as OwnMember, OffsetLaws, OwnOffsets};
use super::{FilletBody, FilletObject, FilletSession, FilletSurfaceGenerator};
use crate::blend::blend_refusal::{chains_among, setback_below_resolution, BlendRefusal};
use crate::blend::chamfer_section::{self, AskedFeet};
use crate::blend::chamfer_side::{
    narrowest_wedge_station, sides_kept_along_one_chain, widest_wedge_at_points,
    widest_wedge_bound, widest_wedge_station, MAX_WEDGE_PIECES,
};
use crate::blend::fillet_executive::p2::FilletParametersAccess;
use crate::blend::fillet_geom::p1::{FilStatus, FilletErrorType};
use crate::blend::fillet_solver::p5::is_knife_edge;
use crate::curve::curve::Curve;
use crate::geom::extent1d::Extent1d;
use crate::geom::tol::zone_tol3d;
use crate::geom::vector3d::{Point3, Vec3};
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::math::det;
use crate::query::api_queries::edge_bounding_box;
use crate::query::edge::calculate_tight_bounding_box;
use crate::query::face::p1::{point_3d_classify, Point3dClassifyOptions};
use crate::query::tangent_edge::{tangent_all_along, Tangency};
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize, StationSize};
use crate::surface::surface::SurfaceKind;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{self as eu3, evaluate_binormal, BinormalOptions};
use crate::topology::{edge, EdgeId, EdgeuseId};
use crate::{EntityRef, Kernel, Result, SolidError};

/// The operation path of [`FilletSession::prepare_per_edge_two_offsets`]'s errors.
const OP: &str = "blend::fillet_executive::session::prepare_per_edge_two_offsets";

/// The operation path of [`FilletSession::prepare_chamfers_along`]'s errors (and so of
/// [`FilletSession::prepare_chamfers`]'s).
const OP_ALONG: &str = "blend::fillet_executive::session::prepare_chamfers_along";

/// A reviewed defect of the preparation at `op`: a list entry, edge use or definition it
/// checked or built itself before reading it, `why` saying why it is there. Status `SM_ERR_INVALID_INPUT`, as
/// the phrase cause it replaces had.
fn defect(op: &'static str, why: &'static str) -> SolidError {
    crate::error::Failure::new(op, crate::error::blend::BlendFailure::Defect { why })
        .with_status(crate::error::SM_ERR_INVALID_INPUT)
        .into_error()
}

/// Why a chamfer held along its chain is refused (`chain_sizes`).
const NOT_HELD_ROUND_THE_CHAIN: &str =
    "Fillet Error: beside a curved face the chamfer cannot keep its distances into the next edge";
const TOO_UNEQUAL: &str =
    "Fillet Error: the chamfer's two distances are too unequal for an edge as sharp as this";

/// The caller's chamfer size for edge `id` is not one it can take.
fn size_invalid(id: EdgeId) -> SolidError {
    SolidError::blend_at(
        OP_ALONG,
        crate::error::blend::BlendFailure::ChamferSizeInvalid,
        EntityRef::Edge(id),
    )
}

/// The caller's lists for `edges` edges: none empty where a value is needed (`lengths`
/// each with whether it may be empty), else one value or one per edge.
fn check_lists(op: &'static str, edges: usize, lengths: &[(usize, bool)]) -> Result<()> {
    if edges == 0 {
        return Err(SolidError::blend(
            op,
            crate::error::blend::BlendFailure::NoEdgesGiven,
        ));
    }
    for &(given, may_be_empty) in lengths {
        if !(given == edges || given == 1 || (may_be_empty && given == 0)) {
            return Err(SolidError::blend(
                op,
                crate::error::blend::BlendFailure::PerEdgeListLength { edges, given },
            ));
        }
    }
    Ok(())
}

/// Why a list entry is there: the caller's lists are checked one value or one per edge
/// ([`check_lists`]) before any is read, and the run-on edges added take one each.
const LISTS_CHECKED: &str = "the lists are checked one value or one per edge before any entry is read, and each run-on edge added takes one";

/// Why an edge's per-edge entry is there: the preparation pushes one per edge in order.
const ONE_PER_EDGE: &str =
    "the preparation pushes one wedge, measure and chain entry per edge, in the edges' order";

/// Why an edge's radial edge use is there: [`FilletSession::blendable_edgeuse`] has just
/// returned its blend edge use, which it refuses for an edge without two faces (a lamina).
const RADIAL_OF_BLENDABLE: &str =
    "the edge's blend edge use was just found, which needs the edge to lie between two faces";

/// The support a chamfer's first size is along: one of its edge's two faces, as the
/// caller named it, or support 1 or 2 of the edge's blend edge use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Along {
    Support { second: bool },
    Face(crate::topology::FaceId),
}

/// The tangency of a solver these prepare, radians: 10 degrees.
const TANGENCY: f64 = 10.0 * (crate::math::PI / 180.0);

/// The most two edges of a chain turn, radians, that run on into each other with no kink.
const NO_KINK: f64 = 1e-5;

/// How far an edge's own wedge may be from the one its chamfer is measured at, radians, for the
/// sizes to be measured on its faces' curves.
const SAME_WEDGE: f64 = 1e-5;

/// How many of a chain's edge tolerances the smallest setback keeps at its widest station: a
/// bound that is open, as a refusal's fit size is (`docs/generic-blend.md`, §3.5).
const FOLD_MARGIN: f64 = 1000.0;

/// How far, as a part of the distance asked, a chamfer held to its size may still be off on an edge
/// other than the one its setbacks are taken from ([`super::chain_sizes`]), or on a straight edge
/// made to meet a held one ([`setbacks_beside_held`]).
pub(super) const NEAR_THE_SIZE: f64 = 0.05;

fn value<T: Copy>(op: &'static str, values: &[T], index: usize) -> Result<T> {
    values
        .get(if values.len() == 1 { 0 } else { index })
        .copied()
        .ok_or_else(|| defect(op, LISTS_CHECKED))
}

/// The refusal of `size` on edge `id` at `wedge`, which [`ChamferDefinition::new`] refused:
/// [`BlendRefusal::ChamferAngleTooLarge`] for a good angle past a good wedge's room, else
/// native invalid input.
fn refused_size(id: EdgeId, size: ChamferSize, wedge: f64) -> SolidError {
    match size {
        ChamferSize::DistanceAngle { angle, .. }
            if wedge > 0.0
                && wedge < crate::math::PI
                && angle > 0.0
                && angle.is_finite()
                && angle + wedge >= crate::math::PI =>
        {
            BlendRefusal::ChamferAngleTooLarge {
                edge: id,
                angle,
                largest: crate::math::PI - wedge,
            }
            .error(OP_ALONG, crate::error::SM_ERR_INVALID_INPUT)
        }
        _ => size_invalid(id),
    }
}

/// One edge's chamfer for [`FilletSession::prepare_chamfers_along`]: on straight sections, and
/// where its faces bend in an exact section ([`exact_section`]) on their curves, or beside a cone
/// on its section at the edge's middle ([`beside_a_cone`]), with those offsets in the order first
/// size, second ([`crate::blend::chamfer_section`]); and, where it is solved at every station,
/// the chamfer that holds its size there.
#[derive(Clone, Copy)]
struct Prepared {
    straight: ChamferDefinition,
    curved: Option<(ChamferDefinition, [f64; 2])>,
    section_feet: Option<[[f64; 2]; 2]>,
    asked_feet: Option<AskedFeet>,
    held: Option<ChamferDefinition>,
}

/// How far each face of edges uses `u0`, `u1` bends towards the other face in the section square
/// to the edge at parameter `t` (1/length, [`crate::blend::chamfer_section`]): its normal
/// curvature along the direction into the face, signed towards the other face. `None` where a
/// face has no curvature there (a pole), which leaves the section straight.
pub(super) fn section_bends(
    k: &Kernel,
    b: &mut crate::Brep,
    u0: EdgeuseId,
    u1: EdgeuseId,
    t: f64,
) -> Result<Option<[f64; 2]>> {
    let o = BinormalOptions::default();
    let e0 = evaluate_binormal(k, b, u0, t, false, &o)?;
    let e1 = evaluate_binormal(k, b, u1, t, false, &o)?;
    let mut bends = [0.0; 2];
    for (slot, (e, other, u)) in bends.iter_mut().zip([(&e0, &e1, u0), (&e1, &e0, u1)]) {
        let face = eu1::face(b, u)?.ok_or_else(|| {
            SolidError::invalid_input(
                "blend::fillet_executive::session::section_bends",
                "an edge use bounds no face",
            )
        })?;
        let Some(p) = crate::query::continuity::principal_curvatures(k, b, face, e.point)? else {
            return Ok(None);
        };
        let along = e.binormal.unitize()?;
        // towards the other face: the part of its direction square to this one
        let toward = (other.binormal - along * other.binormal.dot(along)).unitize()?;
        let (c1, c2) = (along.dot(p.d1), along.dot(p.d2));
        // a sphere bends alike every way, by its mean curvature: its two principal ones are apart
        // by the root of a difference that is nothing but rounding, 1e-8 of them, other at each
        // edge of a rim, which the offsets magnify past what its edges may differ by
        let convex = match symmetry(b, u)? {
            Some(Symmetry::Sphere { .. }) => p.mean,
            _ => p.k1 * c1 * c1 + p.k2 * c2 * c2,
        };
        *slot = -convex * p.normal.dot(toward);
    }
    Ok(Some(bends))
}

/// How far each face of the knife edge with edge uses `u0`, `u1` bends towards the other in the
/// section square to the edge at parameter `t`, as [`section_bends`] for an edge with a wedge.
/// At a knife edge the faces leave the edge along one direction and share a normal line, so
/// the other face lies along that line, on the side the faces part to: the side the other face
/// bends to more. `None` where a face has no curvature there (a pole), or the faces bend alike
/// there (they do not part to second order). With them, each face's unit direction towards the
/// other, along that line.
fn knife_bends(
    k: &Kernel,
    b: &mut crate::Brep,
    u0: EdgeuseId,
    u1: EdgeuseId,
    t: f64,
) -> Result<Option<([f64; 2], [Vec3; 2])>> {
    let o = BinormalOptions::default();
    let mut normal = None;
    // each face's curvature in the section towards the first face's normal
    let mut towards = [0.0; 2];
    for (slot, u) in towards.iter_mut().zip([u0, u1]) {
        let e = evaluate_binormal(k, b, u, t, false, &o)?;
        let face = eu1::face(b, u)?.ok_or_else(|| {
            SolidError::invalid_input(
                "blend::fillet_executive::session::knife_bends",
                "an edge use bounds no face",
            )
        })?;
        let Some(p) = crate::query::continuity::principal_curvatures(k, b, face, e.point)? else {
            return Ok(None);
        };
        let n = *normal.get_or_insert(p.normal);
        let along = e.binormal.unitize()?;
        let (c1, c2) = (along.dot(p.d1), along.dot(p.d2));
        let convex = match symmetry(b, u)? {
            Some(Symmetry::Sphere { .. }) => p.mean,
            _ => p.k1 * c1 * c1 + p.k2 * c2 * c2,
        };
        *slot = -convex * p.normal.dot(n);
    }
    let [k0, k1] = towards;
    // the second face rises off the first by (k1 - k0) s^2 / 2 along `n`: the side it lies on
    let parting = k1 - k0;
    if !(parting.is_finite() && parting.abs() > chamfer_section::STRAIGHT) {
        return Ok(None);
    }
    let side = parting.signum();
    let Some(n) = normal else {
        return Ok(None);
    };
    let n = n.unitize()?;
    Ok(Some(([side * k0, -side * k1], [n * side, n * -side])))
}

/// The face of edge use `own` where it holds the point the arc length `along` from the edge on
/// the circle it bends in by `bend` ([`section_bends`]), in the section square to the edge at
/// parameter `t`: `None` where the face ends before that point. `other` is the edge use of the
/// other face.
fn face_reaches(
    k: &Kernel,
    b: &mut crate::Brep,
    [own, other]: [EdgeuseId; 2],
    t: f64,
    bend: f64,
    along: f64,
) -> Result<Option<crate::topology::FaceId>> {
    let o = BinormalOptions::default();
    let into = evaluate_binormal(k, b, own, t, false, &o)?
        .binormal
        .unitize()?;
    let across = evaluate_binormal(k, b, other, t, false, &o)?.binormal;
    let toward = (across - into * across.dot(into)).unitize()?;
    face_holds(k, b, own, t, toward, bend, along)
}

/// [`face_reaches`] with the unit direction `toward` the other face given: at a knife edge the
/// faces leave the edge along one direction, and it is along their normal ([`knife_bends`]).
fn face_holds(
    k: &Kernel,
    b: &mut crate::Brep,
    own: EdgeuseId,
    t: f64,
    toward: Vec3,
    bend: f64,
    along: f64,
) -> Result<Option<crate::topology::FaceId>> {
    let Some(face) = eu1::face(b, own)? else {
        return Ok(None);
    };
    let e = evaluate_binormal(k, b, own, t, false, &BinormalOptions::default())?;
    let into = e.binormal.unitize()?;
    let [x, y] = chamfer_section::point_along(bend, along);
    let point = e.point + into * x + toward * y;
    let zone = zone_tol3d(k, b.face(face)?.tolerance);
    let mut class = PointClassification::new(zone);
    point_3d_classify(
        k,
        b,
        face,
        point,
        zone,
        true,
        &mut class,
        Point3dClassifyOptions::default(),
    )?;
    Ok(matches!(
        class.point_class(),
        PointClassType::Face | PointClassType::Edge | PointClassType::Vertex
    )
    .then_some(face))
}

/// Whether the section across edge `id`, between the faces of its edge uses `u0`, `u1`, is
/// exactly a circle or a line on each face and the same all along it ([`exact_section`], from
/// the faces' kinds, at the edge's middle over its span).
pub(super) fn section_is_exact(
    k: &Kernel,
    target: &mut crate::Brep,
    id: EdgeId,
    u0: EdgeuseId,
    u1: EdgeuseId,
) -> Result<bool> {
    let (Some(a), Some(b)) = (symmetry(target, u0)?, symmetry(target, u1)?) else {
        return Ok(false);
    };
    let interval = target.edge(id)?.interval;
    let tol = target.tolerance();
    let o = BinormalOptions::default();
    let mut point =
        |t: f64| -> Result<Point3> { Ok(evaluate_binormal(k, target, u0, t, false, &o)?.point) };
    let (start, at, end) = (
        point(interval.evaluate(0.0))?,
        point(interval.evaluate(0.5))?,
        point(interval.evaluate(1.0))?,
    );
    // the edge's span: a closed edge's ends meet, so its middle too
    let span = (end - start)
        .length()
        .max((at - start).length())
        .max((end - at).length());
    Ok(exact_section([a, b], at, span, tol))
}

/// The section across an edge whose faces are each exactly a circle or a line in it, the same all
/// along the edge ([`edge_section`]).
#[derive(Clone, Copy)]
pub(in crate::blend) struct EdgeSection {
    /// The edge's middle.
    pub(in crate::blend) at: Point3,
    /// The unit directions square to the edge into the first face and into the second.
    pub(in crate::blend) into: [Vec3; 2],
    /// The angle between them.
    pub(in crate::blend) wedge: f64,
    /// How far each face bends towards the other ([`section_bends`]).
    pub(in crate::blend) bends: [f64; 2],
}

/// The section across `id`, `first` its first face; `None` where it is not exact
/// ([`section_is_exact`]) or `first` is no face of the edge.
pub(in crate::blend) fn edge_section(
    k: &Kernel,
    b: &mut crate::Brep,
    id: EdgeId,
    first: crate::topology::FaceId,
) -> Result<Option<EdgeSection>> {
    let Some(u) = edge::blend_edgeuse(k, b, id)? else {
        return Ok(None);
    };
    let Some(v) = eu1::radial(b, u)? else {
        return Ok(None);
    };
    let uses = if eu1::face(b, u)? == Some(first) {
        [u, v]
    } else if eu1::face(b, v)? == Some(first) {
        [v, u]
    } else {
        return Ok(None);
    };
    let [u0, u1] = uses;
    if u0 == u1 || !section_is_exact(k, b, id, u0, u1)? {
        return Ok(None);
    }
    let middle = b.edge(id)?.interval.evaluate(0.5);
    let Some(bends) = section_bends(k, b, u0, u1, middle)? else {
        return Ok(None);
    };
    let o = BinormalOptions::default();
    let own = evaluate_binormal(k, b, u0, middle, false, &o)?;
    let other = evaluate_binormal(k, b, u1, middle, false, &o)?;
    Ok(Some(EdgeSection {
        at: own.point,
        into: [own.binormal.unitize()?, other.binormal.unitize()?],
        wedge: wedge_at(k, b, u0, u1, middle)?,
        bends,
    }))
}

/// The offsets, in the order of the edge uses `u0`, `u1`, of the chamfer of distances `distances`
/// (in that order too) on edge `id` between a flat and a cone, on the cone's own section square to
/// the edge at its middle ([`chamfer_section::beside_a_cone`]). That section changes along the
/// edge, so the distances are as asked at the middle and drift towards the ends. `None` for faces
/// of other kinds, a cylinder among them ([`exact_section`] has its circle), where the wedge at the
/// middle is not `wedge`, the one the chamfer is measured at (a closed edge's narrowest), and where
/// the section has no such chamfer.
fn beside_a_cone(
    k: &Kernel,
    b: &mut crate::Brep,
    id: EdgeId,
    [u0, u1]: [EdgeuseId; 2],
    distances: [f64; 2],
    wedge: f64,
) -> Result<Option<[f64; 2]>> {
    let mut on = [None; 2];
    for (slot, u) in on.iter_mut().zip([u0, u1]) {
        let Some(face) = eu1::face(b, u)? else {
            return Ok(None);
        };
        *slot = crate::topology::face::p2::surface(b, face)?
            .and_then(AnalyticSupport::of)
            .map(|a| a.implicit());
    }
    let (
        cone_first,
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        },
    ) = (match on {
        [Some(Implicit::Plane { .. }), Some(cone)] => (false, cone),
        [Some(cone), Some(Implicit::Plane { .. })] => (true, cone),
        _ => return Ok(None),
    })
    else {
        return Ok(None);
    };
    if tan_angle == 0.0 {
        return Ok(None);
    }
    let cone = chamfer_section::ConeAbout {
        origin,
        axis,
        radius,
        tan_angle,
    };
    // the flat's first
    let order = |[x, y]: [f64; 2]| if cone_first { [y, x] } else { [x, y] };
    let (flat, wall) = if cone_first { (u1, u0) } else { (u0, u1) };
    let middle = b.edge(id)?.interval.evaluate(0.5);
    if (wedge_at(k, b, u0, u1, middle)? - wedge).abs() > 1e-5 {
        return Ok(None);
    }
    let o = BinormalOptions::default();
    let on_flat = evaluate_binormal(k, b, flat, middle, false, &o)?;
    let into_cone = evaluate_binormal(k, b, wall, middle, false, &o)?
        .binormal
        .unitize()?;
    let made = chamfer_section::beside_a_cone(
        on_flat.point,
        on_flat.binormal.unitize()?,
        into_cone,
        &cone,
        order(distances),
    );
    Ok(made.map(order))
}

/// A face's surface by the motions that carry it onto itself, which decide whether its section
/// across an edge is exactly a circle or a line ([`exact_section`]).
#[derive(Clone, Copy, Debug)]
enum Symmetry {
    /// A plane, of unit normal `normal`: turned about any line along its normal, slid along any
    /// line in it.
    Plane { normal: Vec3 },
    /// A sphere: turned about any line through its centre.
    Sphere { centre: Point3 },
    /// A cylinder, a cone or a torus: turned about the line through `origin` along the unit
    /// `axis`; a cylinder is also slid along it.
    Axis {
        origin: Point3,
        axis: Vec3,
        cylinder: bool,
    },
}

/// The symmetry of the face of edge use `u`, by its surface's kind: `None` for a face of no
/// plane, cylinder, cone, sphere or torus kind (a spline, a general surface of revolution).
fn symmetry(b: &crate::Brep, u: EdgeuseId) -> Result<Option<Symmetry>> {
    let Some(face) = eu1::face(b, u)? else {
        return Ok(None);
    };
    let Some(surface) = crate::topology::face::p2::surface(b, face)? else {
        return Ok(None);
    };
    Ok(AnalyticSupport::of(surface).map(|a| match a.implicit() {
        Implicit::Plane { normal, .. } => Symmetry::Plane { normal },
        Implicit::Sphere { centre, .. } => Symmetry::Sphere { centre },
        Implicit::Cone {
            origin,
            axis,
            tan_angle,
            ..
        } => Symmetry::Axis {
            origin,
            axis,
            cylinder: tan_angle == 0.0,
        },
        Implicit::Torus { centre, axis, .. } => Symmetry::Axis {
            origin: centre,
            axis,
            cylinder: false,
        },
    }))
}

/// How far `p` is from the line through `origin` along the unit `axis`.
fn off_line(p: Point3, origin: Point3, axis: Vec3) -> f64 {
    let v = p - origin;
    (v - axis * v.dot(axis)).length()
}

/// Whether the section across an edge between faces of symmetries `faces` is exactly a circle
/// or a line on each face, the same all along the edge: where one motion carries both faces onto
/// themselves and runs along the edge.
///
/// - A turn about one axis: each face is a plane square to it, a sphere centred on it, or a
///   cylinder, cone or torus about it. The edge is then a circle about the axis, the plane
///   square to it at any point holds the axis, and each face's section there is its meridian: a
///   line, or a sphere's or a torus's circle.
/// - A slide along one line: each face is a plane along it or a cylinder whose axis is along it.
///   The edge is then a line along it, and each face's section square to it is a line or the
///   cylinder's circle.
///
/// Any other pair (a cylinder cut by a slanted plane, a cylinder on an ellipse, a sphere off a
/// cylinder's axis) has a section that is no circle or one that varies along the edge.
///
/// Within `tol`, decided at the edge's point `at` from the first face's axis: the other face's
/// axis, normal or centre is within `tol` of it at `at`'s foot on it and as far along it as
/// `at` is from it (where a tilt moves the edge's circle most), and for a slide over `span`,
/// the most the edge's ends and middle are apart.
fn exact_section(faces: [Symmetry; 2], at: Point3, span: f64, tol: f64) -> bool {
    let axis_of = |f: &Symmetry| match *f {
        Symmetry::Axis { origin, axis, .. } => Some((origin, axis)),
        _ => None,
    };
    let Some((origin, axis)) = faces.iter().find_map(axis_of) else {
        // planes and spheres: two planes, a plane and a sphere (about the line through its
        // centre along the plane's normal) and two spheres (about the line through both
        // centres) share a turn
        return true;
    };
    let foot = origin + axis * (at - origin).dot(axis);
    let reach = (at - foot).length();
    let turns = reach > tol
        && faces.iter().all(|f| match *f {
            Symmetry::Plane { normal } => normal.cross(axis).length() * reach <= tol,
            Symmetry::Sphere { centre } => off_line(centre, origin, axis) <= tol,
            Symmetry::Axis {
                origin: o, axis: a, ..
            } => [foot, foot + axis * reach]
                .iter()
                .all(|&p| off_line(p, o, a) <= tol),
        });
    let slides = || {
        span > tol
            && faces.iter().all(|f| match *f {
                Symmetry::Plane { normal } => normal.dot(axis).abs() * span <= tol,
                Symmetry::Sphere { .. } => false,
                Symmetry::Axis {
                    axis: a, cylinder, ..
                } => cylinder && a.cross(axis).length() * span <= tol,
            })
    };
    turns || slides()
}

/// Whether a tangent chain whose edges' offsets on curves are `members` (in the sizes' frame,
/// `None` for an edge that keeps its straight section) takes them: one decision for the whole
/// chain, the same from each of its edges. Every edge has them and they agree: each offset's
/// spread over the chain is at most `tol`.
fn chain_takes_curved(members: impl IntoIterator<Item = Option<[f64; 2]>>, tol: f64) -> bool {
    let mut low = [f64::INFINITY; 2];
    let mut high = [f64::NEG_INFINITY; 2];
    for member in members {
        let Some(r) = member else {
            return false;
        };
        for ((lo, hi), x) in low.iter_mut().zip(high.iter_mut()).zip(r) {
            *lo = lo.min(x);
            *hi = hi.max(x);
        }
    }
    low.iter().zip(high).all(|(lo, hi)| hi - lo <= tol)
}

/// Whether a size along `along` on edge `id`, of edge uses `u0`, `u1`, is along support 2.
///
/// # Errors
///
/// [`BlendFailure::ChamferFaceNotOfEdge`](crate::error::blend::BlendFailure::ChamferFaceNotOfEdge)
/// at the edge for a face that is neither of its own.
fn first_on_second(
    b: &crate::Brep,
    id: EdgeId,
    [u0, u1]: [EdgeuseId; 2],
    along: Along,
) -> Result<bool> {
    let face = match along {
        Along::Support { second } => return Ok(second),
        Along::Face(face) => face,
    };
    let face_of = |u| -> Result<Option<crate::topology::FaceId>> {
        Ok(match eu1::faceuse(b, u)? {
            Some(fu) => b.faceuse(fu)?.face,
            None => None,
        })
    };
    if face_of(u0)? == Some(face) {
        Ok(false)
    } else if face_of(u1)? == Some(face) {
        Ok(true)
    } else {
        Err(SolidError::blend_at(
            OP_ALONG,
            crate::error::blend::BlendFailure::ChamferFaceNotOfEdge,
            EntityRef::Edge(id),
        ))
    }
}

/// Whether edge use `u` bounds a face on a plane.
fn on_plane(b: &crate::Brep, u: EdgeuseId) -> Result<bool> {
    let Some(face) = eu1::face(b, u)? else {
        return Ok(false);
    };
    Ok(crate::topology::face::p2::surface(b, face)?
        .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_))))
}

/// The wedge edge `index`'s chamfer is measured at. `wedges` are the edges' wedges (at their
/// middles, or where narrowest on a closed chain with no planar edge of its size),
/// `between_planes` which edges lie between two planes, `alike` which edges are one chamfer
/// with it (its tangent chain's, of its size).
///
/// An edge between planes keeps its own wedge: it holds there all along, so the sizes do. On
/// any other edge the wedge is the chain's edges' between planes, so its offsets are theirs;
/// where those differ no one pair of offsets holds the sizes on them all, and the edge keeps
/// its own and reports the conflicting planar wedges. Without a planar reference it is the
/// narrowest of the chain, whose offsets are the smallest, so
/// the setbacks are nowhere much past the sizes asked; unequal sizes can fold at it
/// ([`unfolded_wedge`]).
fn chain_wedge(
    wedges: &[f64],
    between_planes: &[bool],
    index: usize,
    alike: impl Fn(usize) -> Result<bool>,
) -> Result<(f64, bool)> {
    let own = wedges
        .get(index)
        .copied()
        .ok_or_else(|| defect(OP_ALONG, ONE_PER_EDGE))?;
    if between_planes.get(index).copied().unwrap_or(false) {
        return Ok((own, false));
    }
    let mut anchor: Option<f64> = None;
    let mut narrowest = own;
    for (other, (&w, &planes)) in wedges.iter().zip(between_planes).enumerate() {
        if !alike(other)? {
            continue;
        }
        if w < narrowest {
            narrowest = w;
        }
        if planes {
            // the rounding of an angle measured from two unit vectors
            let room = 64.0 * f64::EPSILON / det::sin(w);
            match anchor {
                Some(a) if (a - w).abs() > room => return Ok((own, true)),
                Some(_) => {}
                None => anchor = Some(w),
            }
        }
    }
    Ok((anchor.unwrap_or(narrowest), false))
}

/// Whether every planar edge in the same chamfer chain produces offsets within `tol` of the
/// first planar edge's offsets. Tiny sketch or boolean plane-normal noise can exceed
/// [`chain_wedge`]'s machine-epsilon check while shifting the chamfer offsets by orders of
/// magnitude less than the body's modeling tolerance; keeping the constant-offset anchor
/// avoids dropping exact analytic blend surfaces for station-wise procedural surfaces.
fn planar_anchor_within_tolerance(
    wedges: &[f64],
    between_planes: &[bool],
    size: ChamferSize,
    tol: f64,
    alike: impl Fn(usize) -> Result<bool>,
) -> Result<Option<f64>> {
    let mut anchor: Option<(f64, [f64; 2])> = None;
    for (other, (&w, &planes)) in wedges.iter().zip(between_planes).enumerate() {
        if !planes || !alike(other)? {
            continue;
        }
        let Ok(def) = ChamferDefinition::new(size, w) else {
            return Ok(None);
        };
        let Ok(offsets) = def.offsets() else {
            return Ok(None);
        };
        match anchor {
            None => anchor = Some((w, offsets)),
            Some((_, [a0, a1])) => {
                let [o0, o1] = offsets;
                if (a0 - o0).abs() > tol || (a1 - o1).abs() > tol {
                    return Ok(None);
                }
            }
        }
    }
    Ok(anchor.map(|(w, _)| w))
}

/// Whether the measured wedges of an unanchored chamfer chain require equal-setback offsets
/// that differ by more than `tol`. When they agree within `tol` (including tiny fitting noise
/// on constant-wedge curved rims), the chain keeps a single constant offset; when they differ
/// (such as a sphere-cut rim crossing from a flat face onto rounds, #30528), solving the
/// setback at every station avoids shrinking the wider-wedge edges to the narrowest edge's
/// offset.
fn unanchored_chain_offsets_vary(
    wedges: &[f64],
    on_chain: &[usize],
    size: ChamferSize,
    tol: f64,
) -> Result<bool> {
    let mut r_min = [f64::INFINITY; 2];
    let mut r_max = [f64::NEG_INFINITY; 2];
    for &other in on_chain {
        let w = wedges
            .get(other)
            .copied()
            .ok_or_else(|| defect(OP_ALONG, ONE_PER_EDGE))?;
        if let Ok([r0, r1]) = ChamferDefinition::new(size, w).and_then(|c| c.offsets()) {
            r_min[0] = r_min[0].min(r0);
            r_max[0] = r_max[0].max(r0);
            r_min[1] = r_min[1].min(r1);
            r_max[1] = r_max[1].max(r1);
        }
    }
    Ok(r_min.iter().all(|v| v.is_finite())
        && r_max.iter().all(|v| v.is_finite())
        && (r_max[0] - r_min[0] > tol || r_max[1] - r_min[1] > tol))
}

/// Whether the walls of the closed rim made of `edges` at `on_chain` meet in creases: every
/// edge that leaves one of the rim's vertices between two faces is proved to part them by more
/// than the kernel's parallel angle somewhere along it ([`tangent_all_along`], the whole edge,
/// not the vertex: a ruled loft's walls touch at the rim and part above it), and there is such
/// an edge. A rim with one smooth join of two faces is not creased, nor is one the proof leaves
/// undecided or cannot read. A seam of one face joins nothing and is passed over.
///
/// # Errors
///
/// Those of the topology reads and of building a pcurve; a cancellation.
fn walls_meet_in_creases(
    k: &Kernel,
    b: &mut crate::Brep,
    edges: &[EdgeId],
    on_chain: &[usize],
) -> Result<bool> {
    let rim: Vec<EdgeId> = on_chain
        .iter()
        .filter_map(|&i| edges.get(i).copied())
        .collect();
    let parallel = k.tolerances.ang_tol_deg * (crate::math::PI / 180.0);
    let mut creased = false;
    for &id in &rim {
        let (start, end) = edge::start_end_vertices(b, id)?;
        for v in [start, end].into_iter().flatten() {
            for side in crate::topology::vertex::edges(b, v, None)? {
                if rim.contains(&side) || edge::faces(b, side, None)?.len() < 2 {
                    continue;
                }
                for eu in edge::edgeuses(b, side, None, None)? {
                    if eu1::face(b, eu)?.is_some() && eu1::uv_trim_curve(b, eu)?.0.is_none() {
                        eu3::get_or_create_uv_trim_curve(k, b, eu, false, false, true)?.status?;
                    }
                }
                match tangent_all_along(k, b, side, parallel) {
                    Ok(Some(Tangency::NotTangent)) => creased = true,
                    Err(e) if e.is_cancelled() => return Err(e),
                    Ok(_) | Err(_) => return Ok(false),
                }
            }
        }
    }
    Ok(creased)
}

/// A rim on one offset is noted where its setback falls under this part of the size asked.
const NARROW_RIM: f64 = 0.9;

/// How closely [`note_narrow_rim`] bounds a rim's least width, as a part of it.
const NARROW_RIM_GAP: f64 = 1e-3;

/// Note, for [`super::take_narrow_rim_chamfer`], how narrow the chamfer of `size` on the closed
/// rim of `edges` at `on_chain` comes out with the one pair of offsets measured at `wedge`, the
/// rim's narrowest. A setback of fixed offsets falls as the wedge opens, so the setbacks at an
/// upper bound of each edge's wedge all along it ([`widest_wedge_bound`]) are the least any
/// station has, on faces straight across the edge. The bound is asked to about
/// [`NARROW_RIM_GAP`] of the width: one offset's width goes as `cot(w / 2)`, which a change `x`
/// of `cos w` moves by `x / sin(w)^2` of itself.
///
/// Where no such bound is found (a trim curve that is no B-spline, a face with no net, the
/// enclosure's pieces run out), the widest wedge is read at points along the edge instead
/// ([`widest_wedge_at_points`]): the note is a warning, not a proof, and a narrow chamfer must
/// not go without it for want of one. The width is then the least at those points.
///
/// # Errors
///
/// Those of the topology reads; a cancellation.
fn note_narrow_rim(
    k: &Kernel,
    b: &mut crate::Brep,
    edges: &[EdgeId],
    on_chain: &[usize],
    size: ChamferSize,
    wedge: f64,
) -> Result<()> {
    // sizes the wedge does not take are refused by the preparation itself, further on
    let Ok(measured) = ChamferDefinition::new(size, wedge) else {
        return Ok(());
    };
    let Ok(offsets) = measured.offsets() else {
        return Ok(());
    };
    let sine = det::sin(wedge);
    let gap = NARROW_RIM_GAP * sine * sine;
    for &other in on_chain {
        let id = edges
            .get(other)
            .copied()
            .ok_or_else(|| defect(OP_ALONG, ONE_PER_EDGE))?;
        let open = match widest_wedge_bound(k, b, id, gap) {
            Ok(bound) if bound.pieces <= MAX_WEDGE_PIECES && bound.wedge < crate::math::PI => {
                bound.wedge
            }
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(_) | Err(_) => match widest_wedge_at_points(k, b, id) {
                Ok(read) => read,
                Err(e) if e.is_cancelled() => return Err(e),
                // no point of the edge has a wedge to read, its middle, measured before this,
                // included: nothing to say of it
                Err(_) => continue,
            },
        };
        // where the faces open flat the offsets leave no setback
        let least = ChamferDefinition::of_offsets(offsets, open).map_or([0.0; 2], |c| c.setbacks());
        for (width, asked) in least.into_iter().zip(measured.setbacks()) {
            if width < NARROW_RIM * asked {
                super::note_narrow_rim_chamfer(width, asked);
            }
        }
    }
    Ok(())
}

/// The wedge a chamfer of setbacks `setbacks` is measured at, on a chain measured at `narrowest`
/// whose faces open to `widest`: `narrowest`, or the least wedge past it at which no station
/// folds. Measured at `a`, the setback along a face at wedge `w` is `(d_1 - d_2 cos a + (d_2 -
/// d_1 cos a) cos w) / (sin a sin w)` ([`ChamferDefinition::of_offsets`]), which falls as `w`
/// grows; `sin a <= 1`, so it is at least `margin` where the numerator is at least `margin sin
/// w`, a bound on `cos a` for each of the two faces. The numerator's form never folds equal
/// setbacks. The bound stops at `widest`, where the setbacks are as asked.
fn unfolded_wedge(narrowest: f64, setbacks: [f64; 2], widest: f64, margin: f64) -> f64 {
    let [d1, d2] = setbacks;
    let (sin_w, cos_w) = det::sin_cos(widest);
    let mut most = 1.0_f64;
    for (a, b) in [(d1, d2), (d2, d1)] {
        let across = b + a * cos_w;
        if across > 0.0 {
            most = most.min((a + b * cos_w - margin * sin_w) / across);
        }
    }
    // clamp: constant bounds, the lower below the upper (cannot panic)
    let least = det::acos(most.clamp(-1.0, 1.0));
    narrowest.max(least.min(widest))
}

/// Whether the offsets `size` asks for at the wedge `own` are within `tol` of those it asks for
/// at `wedge`, as [`planar_anchor_within_tolerance`] compares planar edges'. A size with no
/// offsets at either wedge does not agree.
///
/// One pair of offsets `[r1, r2]` serves both edges then. The setbacks are linear in them
/// ([`ChamferDefinition::of_offsets`]): `[(r2 + r1 c) / s, (r1 + r2 c) / s]` with `c`, `s` the
/// cosine and sine of the edge's own wedge. So an edge of wedge `own` keeps each setback the
/// size asks for there within `tol (1 + |c|) / s`.
fn offsets_agree(size: ChamferSize, own: f64, wedge: f64, tol: f64) -> bool {
    let offsets = |w: f64| ChamferDefinition::new(size, w).and_then(|c| c.offsets());
    match (offsets(own), offsets(wedge)) {
        (Ok(a), Ok(b)) => a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tol),
        _ => false,
    }
}

/// Whether each of the chain's edges `on_chain` has the wedge `wedge` all along it: the section
/// across it is the same circle or line on each face at every station ([`section_is_exact`]), and
/// the offsets `size` asks for at its wedge are those at `wedge` within half the body's
/// tolerance ([`offsets_agree`]). Two arcs of one rim between the same surfaces can measure
/// wedges further apart than the rounding of an angle between two unit vectors. No station of
/// such a chain is wider than the one the sizes are measured at. A wider bound from the faces' control nets ([`widest_wedge_bound`]) is only
/// slack, and moving the wedge towards it lengthens a short setback: a cone's rim chamfered 1
/// at 0.1 degrees came out at 0.24.
fn one_wedge_all_along(
    k: &Kernel,
    b: &mut crate::Brep,
    edges: &[EdgeId],
    on_chain: &[usize],
    wedges: &[f64],
    wedge: f64,
    size: ChamferSize,
) -> Result<bool> {
    let tol = 0.5 * b.tolerance();
    for &other in on_chain {
        let (Some(&id), Some(&w)) = (edges.get(other), wedges.get(other)) else {
            return Err(defect(OP_ALONG, ONE_PER_EDGE));
        };
        if !offsets_agree(size, w, wedge, tol) {
            return Ok(false);
        }
        let u0 = edge::blend_edgeuse(k, b, id)?
            .ok_or_else(|| defect(OP_ALONG, "the edge's blend edge use was found above"))?;
        let u1 = eu1::radial(b, u0)?.ok_or_else(|| defect(OP_ALONG, RADIAL_OF_BLENDABLE))?;
        if !section_is_exact(k, b, id, u0, u1)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether the chain's edges `on_chain` are pieces of one rim whose section is one and the same
/// everywhere, and a chamfer of `size` fits on that section: one pair of offsets, measured on it at
/// the wedge `wedge`, then holds the size all round, and exactly. A rim is split where a seam
/// crosses it, and each piece's wedge is read off its own curve.
///
/// Each edge's section is exact ([`section_is_exact`]), so its wedge is constant, and the wedges
/// read differ only by where the edges' curves lie. A curve lies within its edge's tolerance `t`
/// of the rim, and a face that bends by `kappa` in the section turns by at most `kappa t` over
/// that way. So two edges of one rim read wedges at most `(|kappa_1| + |kappa_2|) (t + t')` apart,
/// besides the rounding of an angle between two unit vectors. The offsets magnify that without
/// bound as the angle nears the largest that fits, so they can't tell a wedge that varies from
/// one that doesn't.
///
/// On that section the offsets agree over the chain as [`chain_takes_curved`] asks.
fn one_exact_section(
    k: &Kernel,
    b: &mut crate::Brep,
    edges: &[EdgeId],
    along: &[Along],
    on_chain: &[usize],
    wedges: &[f64],
    (size, wedge): (ChamferSize, f64),
) -> Result<bool> {
    let mut slack = 0.0_f64;
    for &i in on_chain {
        let id = value(OP_ALONG, edges, i)?;
        slack = slack.max(edge::tolerance(b, id)?);
    }
    let mut members = Vec::new();
    for &i in on_chain {
        let id = value(OP_ALONG, edges, i)?;
        let u0 = edge::blend_edgeuse(k, b, id)?
            .ok_or_else(|| defect(OP_ALONG, "the edge's blend edge use was found above"))?;
        let u1 = eu1::radial(b, u0)?.ok_or_else(|| defect(OP_ALONG, RADIAL_OF_BLENDABLE))?;
        if !section_is_exact(k, b, id, u0, u1)? {
            return Ok(false);
        }
        let middle = b.edge(id)?.interval.evaluate(0.5);
        let Some(bends) = section_bends(k, b, u0, u1, middle)? else {
            return Ok(false);
        };
        let turned = bends.iter().map(|x| x.abs()).sum::<f64>() * 2.0 * slack;
        let rounding = 64.0 * f64::EPSILON / det::sin(wedge);
        let apart = (value(OP_ALONG, wedges, i)? - wedge).abs();
        if apart > (turned + rounding).min(SAME_WEDGE) {
            return Ok(false);
        }
        let bends = if first_on_second(b, id, [u0, u1], value(OP_ALONG, along, i)?)? {
            [bends[1], bends[0]]
        } else {
            bends
        };
        members.push(match chamfer_section::offsets(wedge, bends, size)? {
            chamfer_section::Section::Fits(r) => Some(r),
            chamfer_section::Section::NoChamfer(_) => None,
        });
    }
    Ok(chain_takes_curved(members, 0.5 * b.tolerance()))
}

/// The wedge between the faces of edge `id` where it is narrowest along the edge
/// ([`narrowest_wedge_station`]), to within about one edge tolerance of a chamfer of `size`'s
/// offsets: the search's gap on the normals' cosine is the edge's tolerance over twice the
/// size's reach; that gap is given with the wedge. `None` where the faces cannot be enclosed (a
/// trim curve that is no B-spline, a face with no net, a normal whose side cannot be told) or
/// the station's binormals cannot be evaluated (an end at a pole): the edge keeps its middle's.
fn narrowest_wedge(
    k: &Kernel,
    b: &mut crate::Brep,
    id: EdgeId,
    size: ChamferSize,
) -> Result<Option<(f64, f64)>> {
    let reach = size.right_wedge_reach();
    let gap = edge::tolerance(b, id)? / (2.0 * reach);
    if !(gap.is_finite() && gap > 0.0) {
        return Ok(None);
    }
    let t = match narrowest_wedge_station(k, b, id, gap) {
        Ok(t) => t,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let u0 = edge::blend_edgeuse(k, b, id)?
        .ok_or_else(|| defect(OP_ALONG, "the edge's blend edge use was found above"))?;
    let u1 = eu1::radial(b, u0)?.ok_or_else(|| defect(OP_ALONG, RADIAL_OF_BLENDABLE))?;
    match wedge_at(k, b, u0, u1, t) {
        Ok(w) => Ok(Some((w, gap))),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The wedge between the faces of edge `id` where it is widest along the edge
/// ([`widest_wedge_station`]), as [`narrowest_wedge`] gives the narrowest; `None` where that
/// gives none.
///
/// # Errors
///
/// Those of the topology reads; a cancellation.
fn widest_wedge(
    k: &Kernel,
    b: &mut crate::Brep,
    id: EdgeId,
    size: ChamferSize,
) -> Result<Option<f64>> {
    let gap = edge::tolerance(b, id)? / (2.0 * size.right_wedge_reach());
    if !(gap.is_finite() && gap > 0.0) {
        return Ok(None);
    }
    let measured = widest_wedge_station(k, b, id, gap).and_then(|t| {
        let u0 = edge::blend_edgeuse(k, b, id)?
            .ok_or_else(|| defect(OP_ALONG, "the edge's blend edge use was found above"))?;
        let u1 = eu1::radial(b, u0)?.ok_or_else(|| defect(OP_ALONG, RADIAL_OF_BLENDABLE))?;
        wedge_at(k, b, u0, u1, t)
    });
    match measured {
        Ok(w) => Ok(Some(w)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The wedges of edge `id` a chamfer of `size` is checked at for varying along it: its middle
/// (`middle`, measured already), its two ends and its narrowest ([`narrowest_wedge`]); only the
/// middle for an edge whose section is the same all along it ([`exact_section`]: its wedge is
/// constant).
/// A wedge that cannot be read there is left out.
///
/// # Errors
///
/// Those of the topology reads and the narrowest wedge's search; a cancellation.
fn wedge_samples(
    k: &Kernel,
    b: &mut crate::Brep,
    id: EdgeId,
    size: ChamferSize,
    middle: Option<f64>,
) -> Result<Vec<f64>> {
    let mut out: Vec<f64> = middle.into_iter().collect();
    let Some(u0) = edge::blend_edgeuse(k, b, id)? else {
        return Ok(out);
    };
    let Some(u1) = eu1::radial(b, u0)? else {
        return Ok(out);
    };
    // a section that is exactly a circle or a line on each face and the same all along the
    // edge (`exact_section`, from the faces' kinds) has one wedge all along it
    if let (Some(fa), Some(fb)) = (symmetry(b, u0)?, symmetry(b, u1)?) {
        let interval = b.edge(id)?.interval;
        let o = BinormalOptions::default();
        let mut point =
            |t: f64| -> Result<Point3> { Ok(evaluate_binormal(k, b, u0, t, false, &o)?.point) };
        let (start, at, end) = (
            point(interval.evaluate(0.0))?,
            point(interval.evaluate(0.5))?,
            point(interval.evaluate(1.0))?,
        );
        let span = (end - start)
            .length()
            .max((at - start).length())
            .max((end - at).length());
        if exact_section([fa, fb], at, span, b.tolerance()) {
            return Ok(out);
        }
    }
    let interval = b.edge(id)?.interval;
    for t in [interval.evaluate(0.0), interval.evaluate(1.0)] {
        match wedge_at(k, b, u0, u1, t) {
            Ok(w) => out.push(w),
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => {}
        }
    }
    if let Some((w, _)) = narrowest_wedge(k, b, id, size)? {
        out.push(w);
    }
    Ok(out)
}

/// The edges (indices into `edges`) not between planes that hold their size with one offset of
/// their own, where an edge between planes on their chain, of their size, asks for another: the
/// offsets at the edge's wedge are the same all along it to within half the body's tolerance
/// ([`wedge_samples`] and [`widest_wedge_bound`]), and differ by more from those at the planar
/// edge's. `flags` are which edges lie between planes and which are knife edges. An edge whose
/// widest wedge cannot be bounded is left out: it takes the chain's offset, as before.
/// With each, what the planar edges' offsets would make of it ([`Beside`]).
///
/// # Errors
///
/// Those of the topology reads; a cancellation.
fn steady_beside_planes<C: PartialEq>(
    k: &Kernel,
    b: &mut crate::Brep,
    edges: &[EdgeId],
    sizes: &[ChamferSize],
    chains: &[C],
    flags: [&[bool]; 2],
    wedges: &[f64],
) -> Result<Vec<Beside>> {
    let [planes, knife] = flags;
    let is = |list: &[bool], i: usize| list.get(i).copied().unwrap_or(false);
    let tol = 0.5 * b.tolerance();
    let mut out: Vec<Beside> = Vec::new();
    for (index, (&id, &own)) in edges.iter().zip(wedges).enumerate() {
        if is(planes, index) || is(knife, index) {
            continue;
        }
        let size = value(OP_ALONG, sizes, index)?;
        let Some(here) = offsets_at(size, own) else {
            continue;
        };
        let mut other_offset = false;
        let mut other_size = false;
        let mut narrow: Option<[f64; 2]> = None;
        for (other, &w) in wedges.iter().enumerate() {
            if !is(planes, other)
                || chains.get(other) != chains.get(index)
                || value(OP_ALONG, sizes, other)? != size
            {
                continue;
            }
            let Some(there) = offsets_at(size, w).filter(|&there| apart(here, there, tol)) else {
                continue;
            };
            other_offset = true;
            other_size |= makes_another_size(size, there, own);
            if let (ChamferSize::Distances(asked), Ok(made)) =
                (size, ChamferDefinition::of_offsets(there, own))
            {
                for (width, asked) in made.setbacks().into_iter().zip(asked) {
                    if narrow.is_none_or(|[w, a]| width * a < w * asked) {
                        narrow = Some([width, asked]);
                    }
                }
            }
        }
        if !other_offset {
            continue;
        }
        if one_offset_holds(k, b, id, size, own)? {
            out.push(Beside {
                index,
                other_size,
                narrow,
            });
        }
    }
    // a chain that runs on into a face no held chamfer is built on is built with one offset or not
    // at all, at any size
    let own: Vec<usize> = out.iter().map(|beside| beside.index).collect();
    for beside in out.iter_mut().filter(|beside| beside.other_size) {
        let size = value(OP_ALONG, sizes, beside.index)?;
        for (other, &id) in edges.iter().enumerate() {
            if is(planes, other)
                || is(knife, other)
                || own.contains(&other)
                || chains.get(other) != chains.get(beside.index)
                || value(OP_ALONG, sizes, other)? != size
            {
                continue;
            }
            if !can_be_held(b, id)? {
                beside.other_size = false;
            }
        }
    }
    Ok(out)
}

/// An edge that holds its size with one offset of its own, on a chain with an edge between planes
/// that asks for another ([`steady_beside_planes`]).
struct Beside {
    /// Its place among the blend's edges.
    index: usize,
    /// Whether the planar edges' offsets would make it another size and may not stand in: of two
    /// distances, one more than [`FAR_FROM_THE_SIZE`] off, on a chain that can be held
    /// ([`can_be_held`]). Never for an angle, which one offset may stand in for, or a chord, which
    /// has no station solve.
    other_size: bool,
    /// The least of its two distances, as a part of the one asked, that those offsets leave, and
    /// the one asked there.
    narrow: Option<[f64; 2]>,
}

/// The offsets a chamfer of `size` takes at the wedge `w`, if it has any there.
pub(super) fn offsets_at(size: ChamferSize, w: f64) -> Option<[f64; 2]> {
    ChamferDefinition::new(size, w)
        .and_then(|c| c.offsets())
        .ok()
}

/// Whether two pairs of offsets differ by more than `tol`.
pub(super) fn apart([a0, a1]: [f64; 2], [b0, b1]: [f64; 2], tol: f64) -> bool {
    (a0 - b0).abs() > tol || (a1 - b1).abs() > tol
}

/// Whether the offsets `there` give an edge of wedge `own` two distances more than
/// [`FAR_FROM_THE_SIZE`] off those of `size`; never for an angle or a chord.
fn makes_another_size(size: ChamferSize, there: [f64; 2], own: f64) -> bool {
    let ChamferSize::Distances(asked) = size else {
        return false;
    };
    !ChamferDefinition::of_offsets(there, own).is_ok_and(|made| {
        made.setbacks()
            .iter()
            .zip(asked)
            .all(|(made, asked)| (made - asked).abs() <= FAR_FROM_THE_SIZE * asked)
    })
}

/// Whether the offsets of `size` at the wedge `own` of edge `id`'s middle are the same all along
/// it, to within half the body's tolerance ([`wedge_samples`] and [`widest_wedge_bound`]). Not
/// where its widest wedge cannot be bounded.
///
/// # Errors
///
/// Those of the topology reads; a cancellation.
fn one_offset_holds(
    k: &Kernel,
    b: &mut crate::Brep,
    id: EdgeId,
    size: ChamferSize,
    own: f64,
) -> Result<bool> {
    let tol = 0.5 * b.tolerance();
    let Some(here) = offsets_at(size, own) else {
        return Ok(false);
    };
    let mut along = wedge_samples(k, b, id, size, Some(own))?;
    let gap = edge::tolerance(b, id)? / (2.0 * size.right_wedge_reach());
    match widest_wedge_bound(k, b, id, gap) {
        Ok(widest) => along.push(widest.wedge),
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(false),
    }
    Ok(along
        .iter()
        .all(|&w| offsets_at(size, w).is_some_and(|there| !apart(here, there, tol))))
}

/// The setbacks, in the order of its edge uses, that edge `id` of wedge `wedge` takes with offsets
/// of its own where it runs on into an edge held at every station at the distances `asked`
/// (#38782). A held chamfer is measured from where the faces' tangent planes at its feet meet
/// ([`chamfer_section::held_setbacks`]), which beside a face that bends is not the edge: under a
/// top of radius 201 the two chamfers of 0.387 ended 0.0004 apart where they meet, and the corner
/// did not close. These have their feet where the held one has them. `None`, for the distances
/// asked, where the faces are straight in the section or bend otherwise at the edge's middle than
/// at its ends, by more than half the body's tolerance on the setbacks, or where a distance would
/// be more than [`NEAR_THE_SIZE`] off.
///
/// # Errors
///
/// Those of the topology reads and the faces' curvatures.
fn setbacks_beside_held(
    k: &Kernel,
    b: &mut crate::Brep,
    id: EdgeId,
    asked: [f64; 2],
    wedge: f64,
    along: Along,
) -> Result<Option<[f64; 2]>> {
    let Some(u0) = edge::blend_edgeuse(k, b, id)? else {
        return Ok(None);
    };
    let u1 = eu1::radial(b, u0)?.ok_or_else(|| defect(OP_ALONG, RADIAL_OF_BLENDABLE))?;
    let [d1, d2] = asked;
    let held = if first_on_second(b, id, [u0, u1], along)? {
        [d2, d1]
    } else {
        asked
    };
    let tol = 0.5 * b.tolerance();
    let interval = b.edge(id)?.interval;
    let mut out: Option<[f64; 2]> = None;
    for t in [0.5, 0.0, 1.0] {
        let bends = match section_bends(k, b, u0, u1, interval.evaluate(t)) {
            Ok(Some(bends)) => bends,
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(None) | Err(_) => return Ok(None),
        };
        if bends.iter().all(|x| x.abs() <= chamfer_section::STRAIGHT) {
            return Ok(None);
        }
        let at = chamfer_section::distances_held(wedge, bends, held)
            .filter(|made| {
                made.iter()
                    .zip(held)
                    .all(|(made, held)| (made - held).abs() <= NEAR_THE_SIZE * held)
            })
            .and_then(|made| chamfer_section::straight_setbacks(wedge, bends, made));
        let Some(at) = at else {
            return Ok(None);
        };
        if out.is_some_and(|middle| apart(middle, at, tol)) {
            return Ok(None);
        }
        out = out.or(Some(at));
    }
    Ok(out)
}

/// The edges `on_chain` of a chain (indices into `edges`) as [`plan`] takes them for a chamfer of
/// two distances `size`. `along` says which face the first is along for sizes that differ. Equal
/// sizes name no first face, so there the side is the first edge's, carried along the chain
/// wherever its edges run on into each other ([`sides_kept_along_one_chain`], by the [`TANGENCY`]
/// that makes them one chain); where it cannot be, each edge has its own. No members where no edge
/// has one wedge all along it.
///
/// # Errors
///
/// Those of the topology reads; a cancellation.
fn chain_members(
    k: &Kernel,
    b: &mut crate::Brep,
    edges: &[EdgeId],
    on_chain: &[usize],
    wedges: &[f64],
    size: ChamferSize,
    along: &[Along],
) -> Result<Members> {
    let mut members = Vec::new();
    let mut uses = Vec::new();
    for &index in on_chain {
        let (Some(&id), Some(&own)) = (edges.get(index), wedges.get(index)) else {
            return Err(defect(OP_ALONG, ONE_PER_EDGE));
        };
        let u0 = edge::blend_edgeuse(k, b, id)?
            .ok_or_else(|| defect(OP_ALONG, "the edge's blend edge use was found above"))?;
        let u1 = eu1::radial(b, u0)?.ok_or_else(|| defect(OP_ALONG, RADIAL_OF_BLENDABLE))?;
        let steady = section_is_exact(k, b, id, u0, u1)? || one_offset_holds(k, b, id, size, own)?;
        let (length, middle) = rough_length(k, b, id, u0)?;
        members.push(Member {
            index,
            wedges: vec![own],
            steady,
            bends: [0.0; 2],
            length,
            middle: [middle.x, middle.y, middle.z],
        });
        uses.push((id, [u0, u1]));
    }
    if !members.iter().any(|m| m.steady) {
        return Ok(Members::default());
    }
    let mut on_second = Vec::new();
    let mut faces = Vec::new();
    for (&index, &(id, [u0, u1])) in on_chain.iter().zip(&uses) {
        let second = first_on_second(b, id, [u0, u1], value(OP_ALONG, along, index)?)?;
        on_second.push(second);
        let (first, other) = if second { (u1, u0) } else { (u0, u1) };
        if let (Some(first), Some(other)) = (eu1::face(b, first)?, eu1::face(b, other)?) {
            faces.push([(first, 1.0), (other, 0.0)]);
        }
    }
    let same = matches!(size, ChamferSize::Distances([d1, d2]) if d1 == d2);
    let ids: Vec<EdgeId> = uses.iter().map(|&(id, _)| id).collect();
    // an edge use with no face leaves fewer pairs than edges, which is refused
    let smooth = match sides_kept_along_one_chain(k, b, &ids, &faces, NO_KINK) {
        Ok(kept) => kept.is_some(),
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => false,
    };
    let mut one_side = true;
    if same {
        match sides_kept_along_one_chain(k, b, &ids, &faces, TANGENCY) {
            Ok(Some(kept)) => {
                for ((slot, kept), &[(first, _), _]) in on_second.iter_mut().zip(kept).zip(&faces) {
                    if kept != first {
                        *slot = !*slot;
                    }
                }
            }
            Err(e) if e.is_cancelled() => return Err(e),
            // no side to follow: each edge's own
            Ok(None) | Err(_) => one_side = false,
        }
    }
    for ((member, &(id, [u0, u1])), &second) in members.iter_mut().zip(&uses).zip(&on_second) {
        if member.steady {
            let middle = b.edge(id)?.interval.evaluate(0.5);
            if let Some([a, b]) = section_bends(k, b, u0, u1, middle)? {
                member.bends = if second { [b, a] } else { [a, b] };
            }
        } else {
            let own = member.wedges.first().copied();
            member.wedges = wedge_samples(k, b, id, size, own)?;
        }
    }
    Ok(Members {
        edges: members,
        on_second,
        one_side,
        smooth,
    })
}

/// What [`chain_members`] finds of a chain.
#[derive(Default)]
struct Members {
    edges: Vec<Member>,
    /// For each whether the chain's first size is along its second edge use's face.
    on_second: Vec<bool>,
    /// Whether those sides are one side all along the chain.
    one_side: bool,
    /// Whether its edges run on into each other within [`NO_KINK`].
    smooth: bool,
}

/// The length of edge `id`, whose edge use is `u`, by its ends and its middle, and that middle.
///
/// # Errors
///
/// Those of the evaluations.
fn rough_length(
    k: &Kernel,
    b: &mut crate::Brep,
    id: EdgeId,
    u: EdgeuseId,
) -> Result<(f64, Point3)> {
    let interval = b.edge(id)?.interval;
    let o = BinormalOptions::default();
    let mut at = |t: f64| -> Result<Point3> { Ok(evaluate_binormal(k, b, u, t, false, &o)?.point) };
    let middle = at(interval.evaluate(0.5))?;
    let length = (middle - at(interval.evaluate(0.0))?).length()
        + (at(interval.evaluate(1.0))? - middle).length();
    Ok((length, middle))
}

/// How far from its edge a chamfer of `size` is taken to reach at the wedge `wedge`: its
/// larger setback; `None` for a size that states no setbacks there (a knife edge's angle or
/// chord).
fn chamfer_reach(size: ChamferSize, wedge: f64) -> Option<f64> {
    let [a, b] = match size {
        ChamferSize::Distances(d) => d,
        _ => ChamferDefinition::new(size, wedge).ok()?.setbacks(),
    };
    Some(a.max(b)).filter(|r| r.is_finite())
}

/// Whether edges `one` and `other` have an end in common.
///
/// # Errors
///
/// Those of the topology reads.
fn meet_at_a_vertex(b: &crate::Brep, one: EdgeId, other: EdgeId) -> Result<bool> {
    let (start, end) = edge::start_end_vertices(b, one)?;
    let (from, to) = edge::start_end_vertices(b, other)?;
    Ok([start, end]
        .into_iter()
        .flatten()
        .any(|v| from == Some(v) || to == Some(v)))
}

/// The outer end vertices of an open chain of picked pieces of one whole edge: every vertex
/// shared by an odd number of the chain's edges (its two outer ends, not interior split
/// vertices where pieces meet across a seam or curve split).
///
/// # Errors
///
/// Those of the topology reads.
fn open_chain_ends(
    b: &crate::Brep,
    edges: &[EdgeId],
    on_chain: &[usize],
) -> Result<Vec<crate::topology::VertexId>> {
    let mut ends = Vec::new();
    for &i in on_chain {
        let Some(&id) = edges.get(i) else {
            continue;
        };
        let (start, end) = edge::start_end_vertices(b, id)?;
        for v in [start, end].into_iter().flatten() {
            if ends.contains(&v) {
                ends.retain(|&w| w != v);
            } else {
                ends.push(v);
            }
        }
    }
    Ok(ends)
}

/// Whether edge `edges[other]` (or another picked piece of its whole edge on the same tangent
/// chain) ends at one of `chain_ends`: the two geometric edges meet at a real corner of this
/// chamfer call even where a seam or curve split places `other` in the interior of its edge.
///
/// # Errors
///
/// Those of the topology reads and [`super::fit_size::whole_edge`].
fn whole_edge_meets_ends(
    k: &Kernel,
    b: &mut crate::Brep,
    edges: &[EdgeId],
    chains: &[usize],
    on_chain: &[usize],
    chain_ends: &[crate::topology::VertexId],
    other: usize,
) -> Result<bool> {
    if chain_ends.is_empty() {
        return Ok(false);
    }
    let Some(&id) = edges.get(other) else {
        return Ok(false);
    };
    let (from, to) = edge::start_end_vertices(b, id)?;
    if [from, to]
        .into_iter()
        .flatten()
        .any(|v| chain_ends.contains(&v))
    {
        return Ok(true);
    }
    let other_chain = chains.get(other).copied();
    let (whole, _) = super::fit_size::whole_edge(k, b, id)?;
    for (j, &piece) in edges.iter().enumerate() {
        if j == other
            || on_chain.contains(&j)
            || chains.get(j).copied() != other_chain
            || !whole.contains(&piece)
        {
            continue;
        }
        let (p_from, p_to) = edge::start_end_vertices(b, piece)?;
        if [p_from, p_to]
            .into_iter()
            .flatten()
            .any(|v| chain_ends.contains(&v))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// How many pairs of pieces [`edges_apart`] bounds before it leaves two edges undecided, which
/// counts them as near: they keep the one offset they had.
const MAX_PAIRS: usize = 4096;

/// Whether edges `one` and `other` are proved further than `margin` from each other all along.
/// Each is held by the boxes of its pieces' control hulls ([`super::piece_hull_box`]), and a pair
/// of pieces whose boxes are nearer is halved, the larger piece first, until both boxes are
/// smaller than half of `margin`: such a pair is no more than twice `margin` apart, and the edges
/// are near. So are edges with no curve or no such hull, and those left undecided
/// ([`MAX_PAIRS`]). The box round a whole edge that slants reaches far from it: a loft's upright
/// edge leans over the foot's far side, and no band of one comes near the other's (#41144).
///
/// # Errors
///
/// Those of the topology reads; a cancellation.
fn edges_apart(
    k: &Kernel,
    b: &crate::Brep,
    one: EdgeId,
    other: EdgeId,
    margin: f64,
) -> Result<bool> {
    let (one, other) = (b.edge(one)?, b.edge(other)?);
    let (Some(c0), Some(c1)) = (one.curve.as_ref(), other.curve.as_ref()) else {
        return Ok(false);
    };
    let piece =
        |curve: &Curve, ivl: Extent1d| super::piece_hull_box(curve, &ivl).map(|bx| (ivl, bx));
    let (Some(whole0), Some(whole1)) = (piece(c0, one.interval), piece(c1, other.interval)) else {
        return Ok(false);
    };
    let mut pairs = vec![(whole0, whole1)];
    let mut bounded = 0;
    while let Some((p0, p1)) = pairs.pop() {
        k.check_cancelled(OP_ALONG)?;
        if super::aabb_distance_lower(&p0.1, &p1.1) > margin {
            continue;
        }
        bounded += 1;
        let [size0, size1] = [p0.1, p1.1].map(|bx| bx.size().length());
        let settled = size0.max(size1) <= 0.5 * margin;
        if settled || bounded > MAX_PAIRS {
            return Ok(false);
        }
        let first = size0 >= size1;
        let (curve, ivl) = if first { (c0, p0.0) } else { (c1, p1.0) };
        let middle = ivl.evaluate(0.5);
        for half in [
            Extent1d::from_min_max(ivl.min(), middle),
            Extent1d::from_min_max(middle, ivl.max()),
        ] {
            let Some(half) = piece(curve, half) else {
                return Ok(false);
            };
            pairs.push(if first { (half, p1) } else { (p0, half) });
        }
    }
    Ok(true)
}

/// Whether a band of the chain `on_chain` (indices into `edges`) can meet the band of another
/// of `edges` on a face both lie on: an edge not on the chain shares a face with the chain's,
/// and lies near enough to one of its edges. Two edges are apart where their boxes, or those of
/// their pieces ([`edges_apart`]), are further from each other than twice the sum of their
/// reaches ([`chamfer_reach`]; twice, as a band on one offset reaches further where its faces'
/// wedge is sharper than the measured one): the rims of two pins along a bar share the bar's
/// face and no band of one comes near the other's (#37481). Two edges that end at one vertex
/// are no such pair (#41144, a loft's upright edge and its foot): their bands do meet, at that
/// corner, which trims both along one line, and the check between bands passes them over
/// however each is sized. When `on_chain` is an open whole edge split across a seam or curve
/// split (`!closed`), an interior piece of it (or of the other picked whole edge) is passed over
/// the same way when the two picked whole edges meet at a corner (#45797). Any other edge with
/// no stated reach is near.
///
/// # Errors
///
/// Those of the topology reads and the edges' boxes.
#[allow(clippy::too_many_arguments)]
fn shares_a_face_with_another(
    k: &Kernel,
    b: &mut crate::Brep,
    edges: &[EdgeId],
    chains: &[usize],
    on_chain: &[usize],
    closed: bool,
    sizes: &[ChamferSize],
    wedges: &[f64],
) -> Result<bool> {
    let reach = |i: usize| -> Result<Option<f64>> {
        let size = value(OP_ALONG, sizes, i)?;
        Ok(wedges.get(i).and_then(|&w| chamfer_reach(size, w)))
    };
    let chain_ends = if closed {
        Vec::new()
    } else {
        open_chain_ends(b, edges, on_chain)?
    };
    for (i, &id) in edges.iter().enumerate() {
        if on_chain.contains(&i) {
            continue;
        }
        let faces = edge::faces(b, id, None)?;
        let mut checked_whole_corner = false;
        for &own in on_chain {
            let Some(&own_id) = edges.get(own) else {
                continue;
            };
            if !edge::faces(b, own_id, None)?
                .iter()
                .any(|f| faces.contains(f))
            {
                continue;
            }
            if meet_at_a_vertex(b, own_id, id)? {
                continue;
            }
            if !closed && !checked_whole_corner {
                checked_whole_corner = true;
                if whole_edge_meets_ends(k, b, edges, chains, on_chain, &chain_ends, i)? {
                    break;
                }
            }
            let (Some(r), Some(own_r)) = (reach(i)?, reach(own)?) else {
                return Ok(true);
            };
            let margin = 2.0 * (r + own_r);
            let other_box = edge_bounding_box(k, b, id, false)?;
            if edge_bounding_box(k, b, own_id, false)?.are_disjoint(&other_box, margin) {
                continue;
            }
            // the box of a spline's control points can reach well past the edge: the edges'
            // own boxes decide, and an edge without one is near
            let (Some(own_box), Some(other_box)) = (
                calculate_tight_bounding_box(k, b, own_id)?,
                calculate_tight_bounding_box(k, b, id)?,
            ) else {
                return Ok(true);
            };
            if !own_box.are_disjoint(&other_box, margin) && !edges_apart(k, b, own_id, id, margin)?
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether both faces of edge `id` are of a kind a chamfer held station by station is built
/// between (`LinearCrossSectionFsg::definition_surface`'s supports: planes, B-splines,
/// revolved and extruded surfaces, cones, spheres and tori). A face with no surface is not.
///
/// # Errors
///
/// Those of the topology reads.
fn station_supports(b: &crate::Brep, id: EdgeId) -> Result<bool> {
    faces_all(b, id, station_support)
}

/// Whether `s` is of a kind [`station_supports`] names.
fn station_support(s: &crate::surface::surface::Surface) -> bool {
    matches!(
        s.kind(),
        SurfaceKind::Plane(_)
            | SurfaceKind::BSpline(_)
            | SurfaceKind::SurfOfRevolution(_)
            | SurfaceKind::SurfOfExtrusion(_)
            | SurfaceKind::Cone(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_)
    )
}

/// Whether each face of edge `id` has a surface, and one that is `so`.
///
/// # Errors
///
/// Those of the topology reads.
fn faces_all(
    b: &crate::Brep,
    id: EdgeId,
    so: impl Fn(&crate::surface::surface::Surface) -> bool,
) -> Result<bool> {
    for face in edge::faces(b, id, None)? {
        if !crate::topology::face::p2::surface(b, face)?.is_some_and(&so) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether a held chamfer of edge `id` has a face to be built by: [`station_supports`], or a round's
/// own net where that lies within the solver's approximation tolerance of the round, four times
/// the edge's (`LinearCrossSectionFsg::definition_surface` takes that too).
///
/// # Errors
///
/// Those of the topology reads.
fn can_be_held(b: &crate::Brep, id: EdgeId) -> Result<bool> {
    let near = 4.0 * edge::tolerance(b, id)?;
    faces_all(b, id, |s| match s.kind() {
        SurfaceKind::ProceduralBlend(round) => round.def.bound <= near,
        _ => station_support(s),
    })
}

/// The unit direction of the lines a straight-ruled face of edge use `u` consists of: a
/// cylinder's axis, an extrusion's direction. `None` for a face of another kind.
fn ruling(b: &crate::Brep, u: EdgeuseId) -> Result<Option<Vec3>> {
    if let Some(Symmetry::Axis {
        axis,
        cylinder: true,
        ..
    }) = symmetry(b, u)?
    {
        return Ok(Some(axis));
    }
    let Some(face) = eu1::face(b, u)? else {
        return Ok(None);
    };
    match crate::topology::face::p2::surface(b, face)?.map(crate::surface::surface::Surface::kind) {
        Some(SurfaceKind::SurfOfExtrusion(e)) => Ok(e.extrusion_vector().unitize().ok()),
        _ => Ok(None),
    }
}

/// The stations [`held_strip_folds`] compares along an edge.
const FOLD_STATIONS: u32 = 64;

/// Whether a chamfer of `distance` and `angle` held along edge `id`, between a plane and a
/// straight-ruled face, folds over itself: over some stretch longer than `tol` one of its edges
/// runs back along the chamfered edge while the other runs on, as
/// [`crate::blend::fillet_standard_solver::touch_circle::rails_fold`] finds it on the traced
/// rails. Between those faces both edges are known without a trace: a ruled face has one normal
/// along a line of it, so the section whose foot is on that line holds the direction of the
/// chamfered edge where the line meets it as its normal. `uses` are the edge uses of the face the
/// distance is along and of the other. False for faces of other kinds, and where a station cannot
/// be read.
///
/// # Errors
///
/// Those of the topology reads; a cancellation.
fn held_strip_folds(
    k: &Kernel,
    b: &mut crate::Brep,
    id: EdgeId,
    uses: [EdgeuseId; 2],
    (distance, angle): (f64, f64),
    tol: f64,
) -> Result<bool> {
    let [own, other] = uses;
    let (wall, flat, on_wall) = if on_plane(b, own)? {
        (other, own, false)
    } else if on_plane(b, other)? {
        (own, other, true)
    } else {
        return Ok(false);
    };
    let Some(line) = ruling(b, wall)? else {
        return Ok(false);
    };
    let interval = b.edge(id)?.interval;
    let o = BinormalOptions::default();
    // the chamfered edge's point and the strip's two edges at a station
    let mut last: Option<[Point3; 3]> = None;
    let mut back = 0.0_f64;
    for i in 0..=FOLD_STATIONS {
        k.check_cancelled(OP_ALONG)?;
        let t = interval.evaluate(f64::from(i) / f64::from(FOLD_STATIONS));
        let (at_flat, at_wall) = match (
            evaluate_binormal(k, b, flat, t, false, &o),
            evaluate_binormal(k, b, wall, t, false, &o),
        ) {
            (Ok(f), Ok(w)) => (f, w),
            (Err(e), _) | (_, Err(e)) if e.is_cancelled() => return Err(e),
            _ => return Ok(false),
        };
        let (into_flat, into_wall) = (at_flat.binormal.unitize()?, at_wall.binormal.unitize()?);
        // clamp: constant bounds, the lower below the upper (cannot panic)
        let wedge = det::acos(into_flat.dot(into_wall).clamp(-1.0, 1.0));
        let far = distance * det::sin(angle) / det::sin(wedge + angle);
        let up = line.dot(into_wall);
        if !(angle + wedge < crate::math::PI && far.is_finite() && up.abs() > 1e-6) {
            return Ok(false);
        }
        let (on_flat, along_wall) = if on_wall {
            (far, distance)
        } else {
            (distance, far)
        };
        let point = at_flat.point;
        let wall_foot = point + line * (along_wall / up);
        let flat_foot = wall_foot - into_wall * along_wall + into_flat * on_flat;
        let here = [point, flat_foot, wall_foot];
        if let Some([p, f, w]) = last {
            let step = point - p;
            let length = step.length();
            if length > 0.0 {
                let run = |to: Point3, from: Point3| (to - from).dot(step) / length;
                let (u, v) = (run(flat_foot, f), run(wall_foot, w));
                if u * v < 0.0 {
                    back += u.abs().min(v.abs());
                    if back > tol {
                        return Ok(true);
                    }
                } else {
                    back = 0.0;
                }
            }
        }
        last = Some(here);
    }
    Ok(false)
}

/// How far a section's direction on a cylinder may be from the cylinder's line, as a sine, for
/// [`no_ball_at_widest`] to read the section as that line.
const ALONG_RULING: f64 = 1e-2;

/// How far past the cylinder's radius the ball must be, as a factor, for [`no_ball_at_widest`] to
/// say there is none. Off the line by [`ALONG_RULING`] the section bends by 1e-4 of the cylinder's
/// curvature, which moves the ball's radius by far less than this.
const PAST_RADIUS: f64 = 1.01;

/// How far below the cylinder's radius the ball must be at the narrowest station of an edge that
/// is not closed, as a factor, for [`no_ball_at_widest`] to say there is none at the widest.
const WITHIN_RADIUS: f64 = 0.99;

/// Whether a trace of the balls that lie inside a cylinder and touch it and a plane at `setback`
/// from their edge `id`, each in the section square to the edge, would have to pass the
/// cylinder's own radius, past which there is no such ball.
///
/// On a shaft's slanted end the widest station is the rim's lowest or highest point; the section
/// there runs along the shaft: a line on both faces, so the ball that touches both at `setback`
/// has the radius `setback tan(wedge / 2)`. Inside the shaft a ball can't be larger than the shaft.
/// A chamfer held at every station then has no section there (solidcraft#40576), which its trace
/// takes many seconds to find, creeping towards the shaft's radius from where the ball fits.
///
/// An edge that is not closed can be a short arc along which every ball would be too large: no
/// trace crosses the shaft's radius there, so that is left to the trace. Said only where the ball
/// at the narrowest station is smaller than the shaft: `setback tan(wedge / 2)` is never less than
/// its radius there, as the wall bends towards it wherever the section leaves the shaft's line.
///
/// False for faces of other kinds, for a widest section that does not run along the cylinder, for a
/// ball outside it, and where a station can't be read.
///
/// # Errors
///
/// Those of the topology reads; a cancellation.
fn no_ball_at_widest(k: &Kernel, b: &mut crate::Brep, id: EdgeId, setback: f64) -> Result<bool> {
    let size = ChamferSize::Distances([setback; 2]);
    let gap = edge::tolerance(b, id)? / (2.0 * size.right_wedge_reach());
    let Some(u0) = edge::blend_edgeuse(k, b, id)? else {
        return Ok(false);
    };
    let Some(u1) = eu1::radial(b, u0)? else {
        return Ok(false);
    };
    let (wall, flat) = if on_plane(b, u1)? { (u0, u1) } else { (u1, u0) };
    let Some(Symmetry::Axis {
        origin,
        axis,
        cylinder: true,
    }) = symmetry(b, wall)?
    else {
        return Ok(false);
    };
    if !(on_plane(b, flat)? && gap.is_finite() && gap > 0.0) {
        return Ok(false);
    }
    let (start, end) = edge::start_end_vertices(b, id)?;
    let closed = start == end;
    let o = BinormalOptions::default();
    let mut read_at = |station: fn(&Kernel, &mut crate::Brep, EdgeId, f64) -> Result<f64>| {
        let read = station(k, b, id, gap).and_then(|t| {
            let on_wall = evaluate_binormal(k, b, wall, t, false, &o)?;
            let on_flat = evaluate_binormal(k, b, flat, t, false, &o)?;
            Ok((
                on_wall.point,
                on_wall.binormal.unitize()?,
                on_flat.binormal.unitize()?,
            ))
        });
        match read {
            Ok(read) => Ok(Some(read)),
            Err(e) if e.is_cancelled() => Err(e),
            Err(_) => Ok(None),
        }
    };
    // whether the ball between two flat faces at the setback is larger than `radius`
    let larger_than = |into_wall: Vec3, into_flat: Vec3, radius: f64| {
        // clamp: constant bounds, the lower below the upper (cannot panic)
        let half = 0.5 * det::acos(into_wall.dot(into_flat).clamp(-1.0, 1.0));
        setback * det::sin(half) > radius * det::cos(half)
    };
    let Some((at, into_wall, into_flat)) = read_at(widest_wedge_station)? else {
        return Ok(false);
    };
    let from_axis = (at - origin) - axis * (at - origin).dot(axis);
    let inside = from_axis.dot(into_flat - into_wall * into_flat.dot(into_wall)) < 0.0;
    if !inside || into_wall.cross(axis).length() > ALONG_RULING {
        return Ok(false);
    }
    let radius = off_line(at, origin, axis);
    if !larger_than(into_wall, into_flat, PAST_RADIUS * radius) {
        return Ok(false);
    }
    if closed {
        return Ok(true);
    }
    let Some((_, into_wall, into_flat)) = read_at(narrowest_wedge_station)? else {
        return Ok(false);
    };
    Ok(!larger_than(into_wall, into_flat, WITHIN_RADIUS * radius))
}

/// The wedge between the faces of edge uses `u0`, `u1` at parameter `t` of their edge.
pub(super) fn wedge_at(
    k: &Kernel,
    b: &mut crate::Brep,
    u0: EdgeuseId,
    u1: EdgeuseId,
    t: f64,
) -> Result<f64> {
    let o = BinormalOptions::default();
    let b0 = evaluate_binormal(k, b, u0, t, false, &o)?
        .binormal
        .unitize()?;
    let b1 = evaluate_binormal(k, b, u1, t, false, &o)?
        .binormal
        .unitize()?;
    // clamp: constant bounds, the lower below the upper (cannot panic)
    Ok(det::acos(b0.dot(b1).clamp(-1.0, 1.0)))
}

/// Whether the wedge `w` ([`wedge_at`]) is that of two faces tangent to each other, as far as an
/// angle measured from two unit vectors can tell: the cosine of the angle is within its rounding
/// of -1 (the bound [`chain_wedge`] compares wedges by). At a tangent end the dot of the
/// binormals comes out as -1 or a rounding above it, whichever the last digits of the faces
/// give, and the wedge as pi or up to a few 1e-8 less. Read exactly, the one has no offsets and
/// the other has offsets of 1e7 times the setback.
fn faces_tangent(w: f64) -> bool {
    1.0 + det::cos(w) <= 64.0 * f64::EPSILON
}

impl FilletSession<'_> {
    /// Prepare constant-radius solvers with independent offsets for their first
    /// and second support surfaces. Use [`FilletSurfaceGenerator::Linear`] for
    /// two-distance chamfers. Each list has either one entry for all edges or one
    /// entry per edge. The offsets follow [`Self::blend_edgeuse`]'s surface order.
    ///
    /// Resets the same execution switches and preparation bookkeeping as
    /// `SetFilletParameters` (including disabling global merge), and splits the filleted
    /// edges' vertices by fans as it does. Solvers use four times the edge tolerance for
    /// approximation, 20 degrees for angle and 10 degrees for tangency. A shared
    /// generator is retained before loading; per-edge generators are retained
    /// after loading each solver. Initialization is set only when all loads
    /// succeed. Set execution switches after preparation, as for the existing
    /// per-edge preparation helpers.
    ///
    /// # Errors
    /// [`BlendFailure::NoEdgesGiven`](crate::error::blend::BlendFailure::NoEdgesGiven),
    /// [`BlendFailure::PerEdgeListLength`](crate::error::blend::BlendFailure::PerEdgeListLength)
    /// for a list neither one entry nor one per edge,
    /// [`BlendFailure::EdgeNotInTarget`](crate::error::blend::BlendFailure::EdgeNotInTarget)
    /// for a dead edge, and those of [`Self::blendable_edgeuse`] for an edge without a blend
    /// edge use. Constructor and loader errors propagate, leaving
    /// prior successful loads in the session, as in `SetFilletParameters`.
    pub fn prepare_per_edge_two_offsets(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        first: &[f64],
        second: &[f64],
        generators: &[FilletSurfaceGenerator],
    ) -> Result<()> {
        self.prepare_two_offsets(k, edges, first, second, generators, &[], &[], &[], &[], &[])
    }

    fn prepare_two_offsets(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        first: &[f64],
        second: &[f64],
        generators: &[FilletSurfaceGenerator],
        chamfers: &[Option<ChamferDefinition>],
        on_curves: &[bool],
        laws: &[Option<OffsetLaws>],
        section_feet: &[Option<[[f64; 2]; 2]>],
        asked_feet: &[Option<AskedFeet>],
    ) -> Result<()> {
        check_lists(
            OP,
            edges.len(),
            &[
                (first.len(), false),
                (second.len(), false),
                (generators.len(), false),
                (chamfers.len(), true),
            ],
        )?;
        let live_edges = crate::topology::brep::edges(self.target(), None)?;
        if let Some(index) = edges.iter().position(|id| !live_edges.contains(id)) {
            return Err(SolidError::blend(
                OP,
                crate::error::blend::BlendFailure::EdgeNotInTarget { index },
            ));
        }

        self.executive.initialized = false;
        self.executive.reset_parameter_state();
        let objects: Vec<_> = edges
            .iter()
            .map(|&id| FilletObject::Topology(FilletBody::Target, EntityRef::Edge(id)))
            .collect();
        let points = self.objects.parameters_split_blended_vertex_fans(
            k,
            FilletObject::Body(FilletBody::Target),
            &objects,
        )?;
        self.executive.fan_split_points.extend(points);

        let shared = if generators.len() == 1 {
            Some(self.add_surface_generator(value(OP, generators, 0)?)?)
        } else {
            None
        };
        // the proofs of the whole blend count together
        let work = crate::blend::fillet_law::ProofWork::default();
        for (index, &id) in edges.iter().enumerate() {
            let edgeuse = self.blendable_edgeuse(k, id)?;
            let approx_tol =
                4.0 * edge::tolerance(self.target(), id)? * self.executive.tolerance_factor;
            let chamfer = if chamfers.is_empty() {
                None
            } else {
                value(OP, chamfers, index)?
            };
            let r1 = value(OP, first, index)?;
            let station = chamfer
                .zip(chamfer.and_then(ChamferDefinition::station_size))
                .map(|(c, size)| size.scale(-det::cos(c.wedge)));
            let angle = 20.0 * (crate::math::PI / 180.0);
            let solver = if let Some(own) = laws.get(index).and_then(Option::as_ref) {
                let law = self.objects.allocate_law(own.law.clone())?;
                self.objects.allocate_variable_radius_solver(
                    k,
                    edgeuse,
                    r1,
                    approx_tol,
                    angle,
                    TANGENCY,
                    law,
                    false,
                    Some(own.ratio.clone()),
                )?
            } else if let Some(scale) = &station {
                // The constant-distance solver seeds a radius of chord / sqrt(2).
                // Use the radius from this edge's reference wedge as the seed.
                let seed = match (chamfer.and_then(ChamferDefinition::station_size), scale) {
                    (Some(StationSize::Angle(_)), Ok(scale)) => scale.radius,
                    _ => r1,
                };
                self.new_constant_distance_solver(
                    k,
                    edgeuse,
                    seed * std::f64::consts::SQRT_2,
                    approx_tol,
                    angle,
                    TANGENCY,
                )?
            } else {
                self.new_constant_radius_solver_with_second(
                    k,
                    edgeuse,
                    r1,
                    value(OP, second, index)?,
                    approx_tol,
                    angle,
                    TANGENCY,
                )?
            };
            if let Some(definition) = chamfer {
                let keeps_own_offset = self.objects.own_offset_chamfers.contains(&id);
                let sized_by_an_edge = self.objects.chamfers_sized_by_an_edge.contains(&id);
                let retained = self.objects.solver_mut(solver)?;
                if let super::SolverObject::ConstantRadius(cr) = retained {
                    // The surfaces already carry the signed offsets from the edge sector.
                    // The tracer takes lengths and the normal directions towards their centre.
                    for (r, side) in cr.fillet_radii.iter_mut().zip(&mut cr.solver.orientations) {
                        if *r < 0.0 {
                            *r = -*r;
                            *side = -*side;
                        }
                    }
                }
                retained.base_mut().chamfer = Some(definition);
                if let (Some(StationSize::Angle(_)), Some(Ok(scale))) =
                    (definition.station_size(), &station)
                {
                    retained.base_mut().station_weights = scale.weights;
                }
                retained.base_mut().chamfer_keeps_own_offset = keeps_own_offset;
                retained.base_mut().chamfer_proof_work = sized_by_an_edge.then(|| work.clone());
                retained.base_mut().chamfer_on_curves =
                    on_curves.get(index).copied().unwrap_or(false);
                retained.base_mut().chamfer_section_feet =
                    section_feet.get(index).copied().flatten();
                retained.base_mut().chamfer_asked_feet = asked_feet.get(index).copied().flatten();
                self.prepare_closed_chamfer_supports(k, id, solver)?;
            }
            self.load_solver(k, solver)?;
            let generator = match shared {
                Some(generator) => generator,
                None => self.add_surface_generator(value(OP, generators, index)?)?,
            };
            self.set_solver_generator(solver, generator)?;
            if value(OP, generators, index)? == FilletSurfaceGenerator::Conic {
                self.check_conic_room(k, id, solver, r1.abs())?;
            }
            // (T-7073) a chamfer held at every station is checked before its trace: its band
            // holds its setback right up to a face's boundary, where a trace with one offset
            // would have failed, so the room on its faces is measured by the setback it holds
            if chamfer.and_then(ChamferDefinition::station_size).is_some()
                && self.objects.open_held_chamfers.contains(&id)
            {
                self.check_station_room(k, id, solver)?;
            }
        }
        self.executive.initialized = true;
        Ok(())
    }

    /// The refusal of a chamfer of edge `id`, whose distances cannot be held both there and on the
    /// edges its chain runs on into, naming the face beside it that bends the more, and the factor
    /// `fits` of the distances that can.
    fn held_too_far(&mut self, k: &Kernel, id: EdgeId, fits: Option<f64>) -> Result<SolidError> {
        let target: &mut crate::Brep = &mut *self.objects.target;
        let u0 = edge::blend_edgeuse(k, target, id)?
            .ok_or_else(|| defect(OP_ALONG, "the edge's blend edge use was found above"))?;
        let u1 = eu1::radial(target, u0)?.ok_or_else(|| defect(OP_ALONG, RADIAL_OF_BLENDABLE))?;
        let middle = target.edge(id)?.interval.evaluate(0.5);
        let bends = section_bends(k, target, u0, u1, middle)?;
        let second = bends.is_some_and(|[a, b]| b.abs() > a.abs());
        let Some(face) = eu1::face(target, if second { u1 } else { u0 })? else {
            return Ok(size_invalid(id));
        };
        let object = |e| FilletObject::Topology(FilletBody::Target, e);
        let error = &mut self.executive.error;
        error.note_edge_error(
            Some(object(EntityRef::Edge(id))),
            FilStatus::Failure,
            FilletErrorType::NoRoom,
            Some(NOT_HELD_ROUND_THE_CHAIN),
        );
        error.no_room = None;
        error.side_face = Some(object(EntityRef::Face(face)));
        let Some(size) = fits else {
            return Ok(size_invalid(id));
        };
        let kind = crate::blend::fillet_executive::FitKind::Scale;
        self.executive
            .note_fit_radius(size, Some(object(EntityRef::Edge(id))), kind);
        Ok(SolidError::FilletRefused {
            operation: OP_ALONG,
            code: crate::error::SM_ERR,
            entity: Some(EntityRef::Face(face)),
            reason: None,
            fit: crate::blend::fillet_executive::FitSize {
                size,
                edge: Some(id),
                kind,
            },
        })
    }

    /// The refusal of a chamfer of `edge`, with the face in the way where known.
    fn larger_than_face(
        &mut self,
        edge: EdgeId,
        face: Option<crate::topology::FaceId>,
    ) -> SolidError {
        self.refuse_section(
            edge,
            face,
            chamfer_section::SectionFailure::MissingFoot(
                "Fillet Error: the chamfer's line would run through a face beside its edge",
            ),
        )
    }

    fn refuse_section(
        &mut self,
        edge: EdgeId,
        face: Option<crate::topology::FaceId>,
        reason: chamfer_section::SectionFailure,
    ) -> SolidError {
        use crate::blend::chamfer_section::SectionFailure;
        use crate::blend::fillet_executive::NoRoomReason;
        use crate::error::blend::BlendFailure;

        let (why, detail) = match reason {
            SectionFailure::MissingFoot(text) => (NoRoomReason::RailLeavesFace, text),
            SectionFailure::Offsets(text) => (NoRoomReason::ChamferOffsetsUnavailable, text),
        };
        let object = |e| FilletObject::Topology(FilletBody::Target, e);
        let error = &mut self.executive.error;
        error.note_edge_error(
            Some(object(EntityRef::Edge(edge))),
            FilStatus::Failure,
            FilletErrorType::NoRoom,
            Some(detail),
        );
        error.no_room = Some(why);
        error.side_face = face.map(|f| object(EntityRef::Face(f)));
        SolidError::blend_at(OP_ALONG, BlendFailure::NoRoom(why), EntityRef::Edge(edge))
    }

    /// No section at the requested angle. The fit is a scale of the first
    /// distance alone, with the usual margin below the open limit.
    fn refuse_angle<T>(
        &mut self,
        edge: EdgeId,
        uses: [EdgeuseId; 2],
        wedge: f64,
        bends: [f64; 2],
        (distance, angle): (f64, f64),
        reason: chamfer_section::SectionFailure,
    ) -> Result<T> {
        let (limit, on) = chamfer_section::angle_limit(wedge, bends, distance, angle)?;
        let target = &*self.objects.target;
        let face = match on {
            Some(i) => eu1::face(target, value(OP_ALONG, &uses, i)?)?,
            None => None,
        };
        let fit = limit - FOLD_MARGIN * edge::tolerance(target, edge)?;
        if fit > 0.0 {
            self.executive.note_fit_radius(
                fit / distance,
                Some(FilletObject::Topology(
                    FilletBody::Target,
                    EntityRef::Edge(edge),
                )),
                crate::blend::fillet_executive::FitKind::Scale,
            );
            self.executive.fit_open_limit = limit / distance;
        }
        Err(self.refuse_section(edge, face, reason))
    }

    /// The offsets, in the order of the edge uses `uses`, of knife edge `id`'s chamfer of
    /// `distances` (the first along `uses[1]`'s face where `on_second`, else `uses[0]`'s):
    /// [`chamfer_section::knife`] on the faces' curves at the edge's middle. Refused where the
    /// faces do not part there to second order (no section to measure the size on), and
    /// where a foot is not on its face (a distance longer than the face's curve is across, or
    /// one past the face's end) or the feet cross: there is no chamfer of that size, and no
    /// other size is built in its place.
    fn knife_offsets(
        &mut self,
        k: &Kernel,
        id: EdgeId,
        [u0, u1]: [EdgeuseId; 2],
        distances: [f64; 2],
        on_second: bool,
    ) -> Result<[f64; 2]> {
        let target: &mut crate::Brep = &mut *self.objects.target;
        let middle = target.edge(id)?.interval.evaluate(0.5);
        let Some((bends, toward)) = knife_bends(k, target, u0, u1, middle)? else {
            return Err(size_invalid(id));
        };
        let d = if on_second {
            [distances[1], distances[0]]
        } else {
            distances
        };
        // where the section is exactly a circle or a line on each face, the feet are points of
        // the faces themselves, and one past its face's end is no foot of that face; elsewhere
        // the faces' circles at the edge stand for them, and only their reach is checked
        let target: &mut crate::Brep = &mut *self.objects.target;
        let exact = section_is_exact(k, target, id, u0, u1)?;
        for (own, on) in [(u0, 0), (u1, 1)] {
            let (bend, along) = (value(OP_ALONG, &bends, on)?, value(OP_ALONG, &d, on)?);
            let towards = value(OP_ALONG, &toward, on)?;
            let target: &mut crate::Brep = &mut *self.objects.target;
            let reaches = match chamfer_section::arc_at(bend, along) {
                Some(s) if exact => face_holds(k, target, own, middle, towards, bend, s)?.is_some(),
                Some(_) => true,
                None => false,
            };
            if !reaches {
                let face =
                    eu1::face(target, own)?.ok_or_else(|| defect(OP_ALONG, RADIAL_OF_BLENDABLE))?;
                return Err(self.larger_than_face(id, Some(face)));
            }
        }
        match chamfer_section::knife(bends, d)? {
            chamfer_section::Section::Fits(r) => Ok(r),
            chamfer_section::Section::NoChamfer(_) => Err(size_invalid(id)),
        }
    }

    /// A conic's rails must stay on their own faces. Use the two-offset fit
    /// witness on the far boundaries before the blend can remove one of them.
    fn check_conic_room(
        &mut self,
        k: &Kernel,
        edge: EdgeId,
        solver: crate::blend::fillet_geom::p1::FilletSolverId,
        offset: f64,
    ) -> Result<()> {
        use crate::blend::fillet_executive::{FitKind, NoRoomReason};
        use crate::error::blend::BlendFailure;

        let current = self
            .objects
            .solvers
            .get_mut(solver.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| defect(OP, "the conic solver was just loaded"))?;
        let Some(fit) =
            super::fit_size::largest_size_on_its_faces(k, self.objects.target, current, None)?
        else {
            return Ok(());
        };
        let asked = match fit.kind {
            FitKind::Scale => 1.0,
            FitKind::Radius => offset,
            FitKind::Chord => return Ok(()),
        };
        if fit.size < asked {
            return Err(SolidError::blend_at(
                OP,
                BlendFailure::NoRoom(NoRoomReason::RailLeavesFace),
                fit.face.map_or(EntityRef::Edge(edge), EntityRef::Face),
            ));
        }
        Ok(())
    }

    /// Not upstream (T-7073): a chamfer held at every station must keep its band on its faces:
    /// the largest factor of its setbacks that does ([`super::fit_size::largest_size_on_its_faces`],
    /// sized by the setback its ball holds at a boundary point) below 1 refuses it, naming that
    /// face; the fit is reported as that factor.
    fn check_station_room(
        &mut self,
        k: &Kernel,
        edge: EdgeId,
        solver: crate::blend::fillet_geom::p1::FilletSolverId,
    ) -> Result<()> {
        use crate::blend::fillet_executive::{FitKind, NoRoomReason};
        use crate::error::blend::BlendFailure;

        let current = self
            .objects
            .solvers
            .get_mut(solver.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| defect(OP, "the chamfer's solver was just loaded"))?;
        if let Some(fit) =
            super::fit_size::largest_size_on_its_faces(k, self.objects.target, current, None)?
        {
            if fit.kind == FitKind::Scale && fit.size < 1.0 {
                let at = fit.face.map_or(EntityRef::Edge(edge), EntityRef::Face);
                let reason = Some(NoRoomReason::RailLeavesFace);
                self.executive.error.code = FilletErrorType::NoRoom as i32;
                self.executive.error.no_room = reason;
                // the factor of its setbacks that keeps the band on its faces, an open bound
                // (at it the band reaches the boundary), less the fit margin (a thousand of the
                // edge's tolerances) in the factor's units, the margin over its setback
                let setback = current
                    .base()
                    .station_setbacks()
                    .map_or(0.0, |[a, b]| a.max(b));
                let size =
                    fit.size - 1000.0 * edge::tolerance(self.objects.target, edge)? / setback;
                if setback.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater)
                    || size.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater)
                {
                    return Err(SolidError::blend_at(
                        OP,
                        BlendFailure::NoRoom(NoRoomReason::RailLeavesFace),
                        at,
                    ));
                }
                let fit = crate::blend::fillet_executive::FitSize {
                    size,
                    edge: Some(edge),
                    kind: FitKind::Scale,
                };
                self.executive.note_fit_radius(
                    size,
                    Some(FilletObject::Topology(
                        FilletBody::Target,
                        EntityRef::Edge(edge),
                    )),
                    fit.kind,
                );
                return Err(SolidError::FilletRefused {
                    operation: OP,
                    code: crate::error::SM_ERR,
                    entity: Some(at),
                    reason,
                    fit,
                });
            }
        }
        self.check_station_end_peaks(k, edge, solver)
    }

    /// Not upstream (T-7073): at an end of a chamfer held at every station, a side edge of one
    /// of its faces F that leaves the end and comes back onto its other face G (a sloped boss's
    /// top cut by a slot: the top's edge along the slot joins the rim's two ends) bounds its
    /// band on F: the band's rail reaches that edge only where a ball touching F on it and G
    /// holds a setback over the one asked. Where none along the edge does (the edge's peak, its
    /// greatest such setback, is no more than the one asked), the rail misses the edge and the
    /// chamfer cannot end on it: refused, as a round there is (`blend_corner::end`'s
    /// `max_ball_over_side_edge`), naming F. Equal setbacks only.
    fn check_station_end_peaks(
        &mut self,
        k: &Kernel,
        edge: EdgeId,
        solver: crate::blend::fillet_geom::p1::FilletSolverId,
    ) -> Result<()> {
        use crate::blend::fillet_executive::NoRoomReason;
        use crate::error::blend::BlendFailure;
        const SAMPLES: u32 = 48;

        // (#36895) each whole, past the splits of its faces' surfaces
        let sides = super::fit_size::whole_side_edges(k, self.objects.target, edge)?;
        let target = &*self.objects.target;
        let fs = self
            .objects
            .solvers
            .get(solver.0 as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| defect(OP, "the chamfer's solver was just loaded"))?
            .base();
        let Some([d, d2]) = fs.station_setbacks() else {
            return Ok(());
        };
        if d != d2 {
            return Ok(());
        }
        let (start, end) = edge::start_end_vertices(target, edge)?;
        if start.is_none() || start == end {
            return Ok(());
        }
        let mut faces = [None, None];
        for (rail, slot) in faces.iter_mut().enumerate() {
            if let Some(eu) = fs.edgeuse(rail)? {
                *slot = eu1::face(target, eu)?;
            }
        }
        let [Some(f0), Some(f1)] = faces else {
            return Ok(());
        };
        for (f_index, (face, other)) in [(f0, f1), (f1, f0)].into_iter().enumerate() {
            for (pieces, far) in &sides {
                let bounds = |&side: &EdgeId| -> Result<bool> {
                    Ok(edge::faces(target, side, None)?.contains(&face))
                };
                let Some(first) = pieces.first() else {
                    continue;
                };
                if !bounds(first)? {
                    continue;
                }
                // its far end lies back on G
                let at = crate::topology::vertex::point(target, *far)?;
                let gap =
                    crate::blend::fillet_cliff_overflow::distance_to_surface(k, target, other, at)?;
                if gap > 10.0 * target.tolerance() {
                    continue;
                }
                let mut peak = 0.0_f64;
                for &side in pieces {
                    let Some(curve) = edge::evaluation_curve(target, side)? else {
                        continue;
                    };
                    let ivl = target.edge(side)?.interval;
                    for i in 1..SAMPLES {
                        k.check_cancelled(OP)?;
                        let q = curve
                            .evaluate_point(k, ivl.evaluate(f64::from(i) / f64::from(SAMPLES)))?;
                        match crate::blend::blend_corner::end::ball_touching_on(
                            k, target, fs, f_index, other, q, None,
                        ) {
                            Ok((false, _, held)) if held.is_finite() => peak = peak.max(held),
                            Err(e) if e.is_unported_or_cancelled() => return Err(e),
                            Ok(_) | Err(_) => {}
                        }
                    }
                }
                if peak > 0.0 && peak <= d {
                    // the largest setback whose rail still lands on the edge: the peak, an
                    // open bound (at it the rail touches the edge), less the fit margin (a
                    // thousand of the edge's tolerances), in the setback's own units: a
                    // station-held chamfer's radius fit is its setback
                    // (`FilletSession::chamfer_fit`)
                    let size = peak - 1000.0 * edge::tolerance(target, edge)?;
                    let at = EntityRef::Face(face);
                    let reason = Some(NoRoomReason::RailLeavesFace);
                    self.executive.error.code = FilletErrorType::NoRoom as i32;
                    self.executive.error.no_room = reason;
                    if size.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
                        return Err(SolidError::blend_at(
                            OP,
                            BlendFailure::NoRoom(NoRoomReason::RailLeavesFace),
                            at,
                        ));
                    }
                    let fit = crate::blend::fillet_executive::FitSize {
                        size,
                        edge: Some(edge),
                        kind: crate::blend::fillet_executive::FitKind::Radius,
                    };
                    self.executive.note_fit_radius(
                        size,
                        Some(FilletObject::Topology(
                            FilletBody::Target,
                            EntityRef::Edge(edge),
                        )),
                        fit.kind,
                    );
                    return Err(SolidError::FilletRefused {
                        operation: OP,
                        code: crate::error::SM_ERR,
                        entity: Some(at),
                        reason,
                        fit,
                    });
                }
            }
        }
        Ok(())
    }

    /// The rails of a closed edge return to the same vertex. An interpolation of a
    /// smooth offset wall can give different normals on the two sides of its seam.
    /// Recover its defining surface from the target face: the solver's evaluation
    /// copy deliberately leaves construction definitions behind.
    fn prepare_closed_chamfer_supports(
        &mut self,
        k: &Kernel,
        edge: EdgeId,
        solver_id: crate::blend::fillet_geom::p1::FilletSolverId,
    ) -> Result<()> {
        use crate::blend::fillet_custom_solver::SurfaceId;
        use crate::surface::offset_surface::{OffsetSurface, SS_UNKNOWN};

        let (start, end) = edge::start_end_vertices(self.target(), edge)?;
        if start.is_none() || start != end {
            return Ok(());
        }
        let tolerance = self.target().tolerance();
        let solver = self
            .objects
            .solvers
            .get_mut(solver_id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or_else(|| defect(OP, "the solver was just constructed"))?
            .base_mut();
        let mut replacements = [None, None];
        for (slot, replacement) in solver.surfaces.iter().zip(&mut replacements) {
            let Some(slot) = slot else { continue };
            let SurfaceId::Face(face) = slot.surface.base_id else {
                continue;
            };
            let Some(original) = self.objects.target.face(face)?.surface.as_ref() else {
                continue;
            };
            let Some(definition) = original.offset_definition() else {
                continue;
            };
            let offset = &slot.surface.surface;
            let Some(mut support) = definition.closed_chamfer_support(
                k,
                original,
                offset.offset_distance(),
                tolerance,
            )?
            else {
                continue;
            };
            support.restore_owner_state(original);
            let mut rebuilt = OffsetSurface::new(
                k,
                offset.offset_distance(),
                support,
                offset.owns_surface(),
                SS_UNKNOWN,
            )?;
            rebuilt.set_allow_extension(offset.allow_extension());
            *replacement = Some(rebuilt);
        }
        if replacements.iter().any(Option::is_some) {
            for (slot, rebuilt) in solver.surfaces.iter_mut().zip(replacements) {
                if let (Some(slot), Some(rebuilt)) = (slot, rebuilt) {
                    slot.surface.surface = rebuilt;
                }
            }
            // The selected edge's clearance admits its old trim. Fit the new
            // rails and section at the accuracy required of the result body.
            solver.approx_tol_3d = solver.approx_tol_3d.min(tolerance);
            solver.finish_construction(k, &mut self.objects.pseudo)?;
        }
        Ok(())
    }

    /// Chamfers `edges` by their sizes (`sizes`: one for all edges or one per edge): two
    /// distances, a distance and an angle, or a chord. Each edge's sizes are converted to
    /// its two offsets at the wedge between its faces (the angle between the directions
    /// into them, [`ChamferDefinition::offsets`]); the edges of one size on a tangent chain
    /// ([`chains_among`]) are one chamfer, measured at the wedge of its edges between planes
    /// (at their middles), else at the narrowest of its edges' wedges: on a closed chain
    /// where each is narrowest along its edge ([`narrowest_wedge`], not where its vertices
    /// put its middle, #25530), on an open one at their middles; moved up to where no station
    /// folds ([`unfolded_wedge`]), so their rails meet where they run on into each
    /// other. If the planar wedges require different offsets, a symmetric chamfer on
    /// the intervening curved faces keeps its setback at every station. The linear
    /// section joins its rails and the solver keeps the sizes: the
    /// chamfer's surface is its definition, the
    /// chord of order 0, and keeps them too. A distance is along the edge's blend edge
    /// use's face (support 1) or its radial mate's (support 2); an angle is to support 1.
    /// With fixed offsets on a curved face, the sizes hold where the wedge was
    /// measured ([`crate::surface::procedural_blend::chamfer`]). Not upstream (solidcore's, #2486).
    ///
    /// # Errors
    ///
    /// Those of [`Self::prepare_per_edge_two_offsets`], at
    /// `blend::fillet_executive::session::prepare_chamfers_along`;
    /// [`BlendFailure::ChamferSizeInvalid`](crate::error::blend::BlendFailure::ChamferSizeInvalid)
    /// at the edge for faces that do not make a wedge there (tangent, or folded back other
    /// than a knife edge chamfered by distances, whose feet are those distances along the
    /// faces' curves from the edge), sizes or setbacks that are not finite and positive, or
    /// normal offsets that overflow;
    /// [`BlendFailure::NoRoom`](crate::error::blend::BlendFailure::NoRoom) at the edge for a
    /// knife edge's distance with no foot on its face or a distance and angle that do
    /// not fit the exact section;
    /// [`BlendRefusal::ChamferAngleTooLarge`] for an angle past the wedge's room;
    /// [`BlendFailure::SizeBelowResolution`](crate::error::blend::BlendFailure::SizeBelowResolution)
    /// at the edge for a setback (a distance, or one computed from an angle or a chord at
    /// the wedge) below eight times the body's tolerance, along either face.
    pub fn prepare_chamfers(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        sizes: &[ChamferSize],
    ) -> Result<()> {
        self.prepare_chamfers_along(k, edges, sizes, &[])
            .map(|_| ())
    }

    /// `edges`, `sizes` and the support each edge's first size is along, with the edges the
    /// chamfers run on into across seams' vertices (`super::runs_on_across_seams`): each
    /// takes its picked edge's size along the same face, so a chamfer never ends at a seam
    /// (#2864). Where `along` is empty a picked edge's size is along its support 1, and a
    /// run-on edge's along its support 1 or, where its blend edge use lies on the picked
    /// edge's other face, its support 2.
    fn chamfers_run_on(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        sizes: &[ChamferSize],
        along: &[crate::topology::FaceId],
    ) -> Result<(Vec<EdgeId>, Vec<ChamferSize>, Vec<Along>)> {
        let run_ons = super::runs_on_across_seams(
            k,
            self.objects.target,
            edges,
            crate::math::rad_to_deg(TANGENCY),
        )?;
        let (mut edges, mut sizes) = (edges.to_vec(), sizes.to_vec());
        let mut supports: Vec<Along> = if along.is_empty() {
            vec![Along::Support { second: false }; edges.len()]
        } else {
            along.iter().map(|&face| Along::Face(face)).collect()
        };
        for run_on in run_ons {
            edges.push(run_on.edge);
            if sizes.len() != 1 {
                sizes.push(value(OP_ALONG, &sizes, run_on.source)?);
            }
            supports.push(match value(OP_ALONG, &supports, run_on.source)? {
                Along::Face(face) => Along::Face(face),
                Along::Support { second } => Along::Support {
                    second: second != run_on.flipped,
                },
            });
        }
        Ok((edges, sizes, supports))
    }

    /// [`Self::prepare_chamfers`], with each edge's first size along the face `along` names
    /// (empty: support 1 for every edge; else one face per edge, either face of its edge),
    /// and the offsets each edge's solver was given, `[support 1, support 2]` per edge (those
    /// of `edges` in order, then those of the edges they run on into across seams' vertices,
    /// `chamfers_run_on`). A
    /// size along support 2 is kept as it was asked when it is two distances (swapped onto
    /// the supports); a distance and an angle to support 2 is kept as its two setbacks at the
    /// wedge, as no size names an angle to support 2. Not upstream (solidcore's).
    ///
    /// # Errors
    ///
    /// Those of [`Self::prepare_chamfers`];
    /// [`BlendFailure::PerEdgeListLength`](crate::error::blend::BlendFailure::PerEdgeListLength)
    /// for `along` neither empty nor one face per edge, and
    /// [`BlendFailure::ChamferFaceNotOfEdge`](crate::error::blend::BlendFailure::ChamferFaceNotOfEdge)
    /// at the edge for a face that is neither of its edge's.
    pub fn prepare_chamfers_along(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        sizes: &[ChamferSize],
        along: &[crate::topology::FaceId],
    ) -> Result<Vec<[f64; 2]>> {
        self.prepare_sized_offsets(k, edges, sizes, along, FilletSurfaceGenerator::Linear)
    }

    /// Prepare a tangent conic on the rails of two face setbacks.
    ///
    /// # Errors
    /// As for [`Self::prepare_chamfers_along`], or an edge whose offsets cross a support.
    pub fn prepare_conics_along(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        sizes: &[ChamferSize],
        along: &[crate::topology::FaceId],
    ) -> Result<()> {
        self.prepare_sized_offsets(k, edges, sizes, along, FilletSurfaceGenerator::Conic)
            .map(|_| ())
    }

    fn prepare_sized_offsets(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        sizes: &[ChamferSize],
        along: &[crate::topology::FaceId],
        generator: FilletSurfaceGenerator,
    ) -> Result<Vec<[f64; 2]>> {
        let conic = generator == FilletSurfaceGenerator::Conic;
        check_lists(OP_ALONG, edges.len(), &[(sizes.len(), false)])?;
        if !(along.is_empty() || along.len() == edges.len()) {
            return Err(SolidError::blend(
                OP_ALONG,
                crate::error::blend::BlendFailure::PerEdgeListLength {
                    edges: edges.len(),
                    given: along.len(),
                },
            ));
        }
        let (edges, sizes, along) = if conic {
            let supports = if along.is_empty() {
                vec![Along::Support { second: false }; edges.len()]
            } else {
                along.iter().copied().map(Along::Face).collect()
            };
            (edges.to_vec(), sizes.to_vec(), supports)
        } else {
            self.chamfers_run_on(k, edges, sizes, along)?
        };
        let (edges, sizes, along) = (edges.as_slice(), sizes.as_slice(), along.as_slice());
        let mut wedges = Vec::new();
        let mut between_planes = Vec::new();
        let mut knife = Vec::new();
        let knife_tol = k.tolerances.ang_tol_deg * (crate::math::PI / 180.0);
        for &id in edges {
            let u0 = self.blendable_edgeuse(k, id)?;
            let target: &mut crate::Brep = &mut *self.objects.target;
            let u1 =
                eu1::radial(target, u0)?.ok_or_else(|| defect(OP_ALONG, RADIAL_OF_BLENDABLE))?;
            // a knife edge has no wedge: none to measure, and none its chain could take
            let is_knife = is_knife_edge(k, target, id, knife_tol)?;
            knife.push(is_knife);
            if is_knife {
                wedges.push(0.0);
                between_planes.push(false);
                continue;
            }
            let t = target
                .edge(id)
                .map_err(|_| {
                    defect(
                        OP_ALONG,
                        "the edge's blend edge use was just found, so the edge is live",
                    )
                })?
                .interval
                .evaluate(0.5);
            wedges.push(wedge_at(k, target, u0, u1, t)?);
            between_planes.push(on_plane(target, u0)? && on_plane(target, u1)?);
        }
        let target: &mut crate::Brep = &mut *self.objects.target;
        let chains = chains_among(k, target, edges, TANGENCY)?;
        // an edge of a closed chain with no planar edge of its size is measured where its
        // wedge is narrowest, not at its middle, which its vertices place (#25530); an open
        // chain keeps its middles, as before (its narrowest is a separate change)
        let mut closed_unanchored = vec![false; edges.len()];
        for index in 0..edges.len() {
            let size = value(OP_ALONG, sizes, index)?;
            let mut anchored = false;
            let mut ends: Vec<Option<crate::topology::VertexId>> = Vec::new();
            for other in 0..edges.len() {
                if chains.get(index) != chains.get(other)
                    || knife.get(other).copied().unwrap_or(false)
                    || value(OP_ALONG, sizes, other)? != size
                {
                    continue;
                }
                anchored |= between_planes.get(other).copied().unwrap_or(false);
                let id = edges
                    .get(other)
                    .copied()
                    .ok_or_else(|| defect(OP_ALONG, ONE_PER_EDGE))?;
                let (start, end) = edge::start_end_vertices(target, id)?;
                ends.extend([start, end]);
            }
            // closed: every end of the chain's edges is another's (or the same edge's) start
            let closed = ends
                .iter()
                .all(|v| v.is_some() && ends.iter().filter(|w| *w == v).count() == 2);
            if anchored || !closed || knife.get(index).copied().unwrap_or(false) {
                continue;
            }
            if let Some(slot) = closed_unanchored.get_mut(index) {
                *slot = true;
            }
            let (Some(&id), Some(middle)) = (edges.get(index), wedges.get(index).copied()) else {
                return Err(defect(OP_ALONG, ONE_PER_EDGE));
            };
            if let Some((narrowest, gap)) = narrowest_wedge(k, target, id, size)? {
                // the search's gap or the rounding of an angle from two unit vectors: an edge
                // whose wedge is constant to within either keeps its middle's
                let room = gap.max(64.0 * f64::EPSILON) / det::sin(middle);
                if narrowest < middle - room {
                    if let Some(slot) = wedges.get_mut(index) {
                        *slot = narrowest;
                    }
                }
            }
        }
        // A chain on which each edge has an exact section of its own, or lies between two that
        // do, keeps each one's own offsets (solidcraft#41158); the steps below leave its edges.
        let own = if conic {
            edges.iter().map(|_| None).collect()
        } else {
            let mut members = Vec::new();
            for (index, &id) in edges.iter().enumerate() {
                let u0 = edge::blend_edgeuse(k, target, id)?
                    .ok_or_else(|| defect(OP_ALONG, "the edge's blend edge use was found above"))?;
                let u1 = eu1::radial(target, u0)?
                    .ok_or_else(|| defect(OP_ALONG, RADIAL_OF_BLENDABLE))?;
                let uses = [u0, u1];
                let missing = || defect(OP_ALONG, ONE_PER_EDGE);
                members.push(OwnMember {
                    id,
                    uses,
                    size: value(OP_ALONG, sizes, index)?,
                    on_second: first_on_second(target, id, uses, value(OP_ALONG, along, index)?)?,
                    chain: chains.get(index).copied().ok_or_else(missing)?,
                    wedge: wedges.get(index).copied().ok_or_else(missing)?,
                    planes: between_planes.get(index).copied().ok_or_else(missing)?,
                    knife: knife.get(index).copied().ok_or_else(missing)?,
                });
            }
            own_sections(k, target, &members)?
        };
        let has_own = |index: usize| own.get(index).is_some_and(Option::is_some);
        // An edge beside a curved face whose wedge is one angle all along it (a straight edge
        // where a spline face is flat) holds its size with one offset, as an edge between planes
        // does. Where the chain's edges between planes ask for another offset, taking theirs
        // makes it another size (#36730): it keeps its own, and the chain's other edges are held
        // station by station, as between two edges between planes that differ. Two distances are
        // held or refused where one offset for the chain would make them another size, more than
        // `FAR_FROM_THE_SIZE` off: at a slanted end that took the straight edge up to several times
        // too deep, or not at all (#37207). Not where the chain runs on into a face no held chamfer
        // is built on (`can_be_held`): one offset is then all there is, and a narrow one is told of.
        // Where it stays near the size, for an angle that cannot be held (#37076), and for a chord,
        // which has no station solve, the chain may still be built so, as before.
        let mut own_offsets = Vec::new();
        if !conic {
            let one_offset = super::open_chains_one_offset();
            let steady = steady_beside_planes(
                k,
                target,
                edges,
                sizes,
                &chains,
                [&between_planes, &knife],
                &wedges,
            )?;
            for Beside {
                index,
                other_size,
                narrow,
            } in steady.into_iter().filter(|beside| !has_own(beside.index))
            {
                if other_size {
                    super::note_chain_sized_by_an_edge();
                    let on_chain = edges.iter().zip(&chains);
                    let on_chain = on_chain.filter(|(_, chain)| Some(*chain) == chains.get(index));
                    let sized = &mut self.objects.chamfers_sized_by_an_edge;
                    sized.extend(on_chain.map(|(&id, _)| id));
                } else {
                    if one_offset {
                        if let Some([width, asked]) = narrow.filter(|[w, a]| *w < NARROW_RIM * a) {
                            super::note_narrow_rim_chamfer(width, asked);
                        }
                        continue;
                    }
                    super::note_open_chain_stationwise();
                }
                if let Some(slot) = between_planes.get_mut(index) {
                    *slot = true;
                }
                if let Some(&id) = edges.get(index) {
                    self.objects.own_offset_chamfers.push(id);
                    own_offsets.push(index);
                }
            }
        }
        // each edge's wedge: its chain's, past where unequal sizes fold (`unfolded_wedge`)
        let mut measured = Vec::new();
        // (T-7073) the edges of open chains held station by station here, which main keeps on
        // one offset: only their chamfers take the held room checks (`check_station_room`);
        // a closed chain held station by station is main's and keeps main's checks
        let mut open_held: Vec<EdgeId> = Vec::new();
        let mut widest: Vec<Option<f64>> = vec![None; edges.len()];
        // the `Plan` of each chain asked, by its first edge, and the setbacks of its edges where
        // they are made at others than the distances asked, in the order of their edge uses
        let mut planned: Vec<(usize, Plan)> = Vec::new();
        let mut held_at: Vec<Option<[f64; 2]>> = vec![None; edges.len()];
        for index in 0..edges.len() {
            if knife.get(index).copied().unwrap_or(false) {
                measured.push((0.0, false));
                continue;
            }
            if has_own(index) {
                measured.push((value(OP_ALONG, &wedges, index)?, false));
                continue;
            }
            let size = value(OP_ALONG, sizes, index)?;
            let alike = |other: usize| -> Result<bool> {
                Ok(chains.get(index) == chains.get(other)
                    && !knife.get(other).copied().unwrap_or(false)
                    && value(OP_ALONG, sizes, other)? == size)
            };
            let (mut wedge, mut conflicting_planes) =
                chain_wedge(&wedges, &between_planes, index, alike)?;
            if conflicting_planes {
                if let Some(anchor) = planar_anchor_within_tolerance(
                    &wedges,
                    &between_planes,
                    size,
                    0.5 * target.tolerance(),
                    alike,
                )? {
                    wedge = anchor;
                    conflicting_planes = false;
                }
            }
            let mut on_chain = Vec::new();
            let mut uniform = true;
            for other in 0..edges.len() {
                if alike(other)? {
                    on_chain.push(other);
                } else if chains.get(index) == chains.get(other) {
                    // A differently sized chamfer or a knife edge still has a fixed
                    // offset at a Join. Keep the existing compatibility check there.
                    uniform = false;
                }
            }
            let planes = |i: &usize| between_planes.get(*i).copied().unwrap_or(false);
            let setbacks = ChamferDefinition::new(size, wedge).map(|c| c.setbacks());
            if let (false, Ok([d1, d2])) = (on_chain.iter().any(planes), setbacks) {
                // a chain of one wedge all along has no station to fold at
                if d1 != d2
                    && !one_wedge_all_along(k, target, edges, &on_chain, &wedges, wedge, size)?
                {
                    let mut tolerance = 0.0_f64;
                    for &other in &on_chain {
                        let id = edges.get(other).copied().ok_or_else(|| {
                            defect(OP_ALONG, "the chain's members are indices of the edges")
                        })?;
                        tolerance = tolerance.max(edge::tolerance(target, id)?);
                    }
                    // the bound's gap moves the fold test's numerator by at most `|d_2 - d_1
                    // cos a| <= d_1 + d_2` times it: by one tolerance at most, a thousandth of
                    // the margin
                    let gap = tolerance / (d1 + d2);
                    let mut opens = wedge;
                    for &other in &on_chain {
                        let id = edges.get(other).copied().ok_or_else(|| {
                            defect(OP_ALONG, "the chain's members are indices of the edges")
                        })?;
                        let w = match widest.get(other).copied().flatten() {
                            Some(w) => w,
                            None => widest_wedge_bound(k, target, id, gap)?.wedge,
                        };
                        if let Some(slot) = widest.get_mut(other) {
                            *slot = Some(w);
                        }
                        opens = opens.max(w);
                    }
                    let margin = FOLD_MARGIN * tolerance;
                    wedge = unfolded_wedge(wedge, [d1, d2], opens, margin);
                }
            }
            // Different planar wedges cannot share an offset while retaining the requested
            // setback. Between these anchors — or on a closed unanchored uniform
            // equal-distance chamfer chain whose edges' wedges require different offsets
            // beyond tolerance (for example, a rim crossing from a flat face onto rounds,
            // #30528) — solve the offset at each station so every edge keeps its setback
            // and meets its neighbours at their common wedge.
            // two distances, equal or not (T-7073): each held at every station where the
            // wedge varies
            let equal_chamfer = uniform
                && match size {
                    ChamferSize::Distances([a, b]) if a == b => true,
                    // two setbacks that differ at a wedge sharper than `acos(smaller/larger)`
                    // put one offset at or below 0 (#31223): the chain keeps its one offset
                    ChamferSize::Distances(_) => on_chain.iter().all(|&other| {
                        wedges.get(other).copied().is_some_and(|w| {
                            matches!(
                                ChamferDefinition::new(size, w).and_then(|c| c.offsets()),
                                Ok([r1, r2]) if r1 > 0.0 && r2 > 0.0
                            )
                        })
                    }),
                    // a distance and an angle: both held at every station, between planes whose
                    // wedges ask for different offsets (#37076) and along a curved edge whose
                    // wedge varies (a slanted or crossing rim, #20162), where the angle fits
                    // every edge. The offset on the distance's face may be 0 or negative
                    // (`HeldAngle`: an angle at or below a wall's lean)
                    ChamferSize::DistanceAngle { .. } => {
                        !conic
                            && !super::open_chains_one_offset()
                            && on_chain.iter().all(|&other| {
                                wedges.get(other).copied().is_some_and(|w| {
                                    matches!(
                                        ChamferDefinition::new(size, w).and_then(|c| c.offsets()),
                                        Ok([_, r2]) if r2 > 0.0
                                    )
                                })
                            })
                    }
                    ChamferSize::Chord(_) => false,
                };
            // an angle's two offsets vary apart: either may be the same all along
            let angled = matches!(size, ChamferSize::DistanceAngle { .. });
            // held at every station, and built with one offset where that is refused
            let mut one_offset_left = false;
            let mut varying_chain = conflicting_planes;
            if !conic
                && equal_chamfer
                && !varying_chain
                && closed_unanchored.get(index).copied().unwrap_or(false)
                && unanchored_chain_offsets_vary(
                    &wedges,
                    &on_chain,
                    size,
                    0.5 * target.tolerance(),
                )?
                // (the pieces of one rim whose section is one all round are read a little apart:
                // their wedges are one, and that section's offsets hold the size exactly)
                && !one_exact_section(
                    k,
                    target,
                    edges,
                    along,
                    &on_chain,
                    &wedges,
                    (size, wedge),
                )?
            {
                // Where the walls meet in creases it is counted as the chains below are, so a
                // blend that fails with it held is tried once more on one offset, the narrowest
                // wedge's, as before #30528: at the foot of a loft from a circle to a polygon
                // the held bands do not close up there, whatever the size, and the one
                // offset's do (#38005). A smooth rim stays held: one offset would build it
                // narrower than asked, where it is refused with the size that fits.
                let creased = walls_meet_in_creases(k, target, edges, &on_chain)?;
                if creased {
                    super::note_open_chain_stationwise();
                    one_offset_left = true;
                }
                if !(creased && super::open_chains_one_offset()) {
                    varying_chain = true;
                    wedge = wedges
                        .get(index)
                        .copied()
                        .ok_or_else(|| defect(OP_ALONG, ONE_PER_EDGE))?;
                }
            }
            // An open chain with no edge between planes took the offset at its narrowest wedge,
            // which makes its other edges another size: at an end 43 degrees off square, 0.11 of
            // it on a straight edge beside an arc (#38782). It is held at every station instead,
            // or refused, where that would be an edge with one wedge all along (`chain_sizes`).
            let anchored = on_chain.iter().any(planes);
            let mut left_narrow = None;
            let mut held_to_size = false;
            if let (false, ChamferSize::Distances(asked), Some(one)) = (
                conic
                    || varying_chain
                    || anchored
                    || on_chain.len() < 2
                    || closed_unanchored.get(index).copied().unwrap_or(false)
                    // (nor the pieces of one rim whose section is one all round, as above)
                    || (equal_chamfer
                        && one_exact_section(
                            k,
                            target,
                            edges,
                            along,
                            &on_chain,
                            &wedges,
                            (size, wedge),
                        )?),
                size,
                offsets_at(size, wedge),
            ) {
                // one answer for all the chain's edges of this size
                let first = on_chain.first().copied().unwrap_or(index);
                if !planned.iter().any(|&(of, _)| of == first) {
                    let Members {
                        edges: members,
                        on_second,
                        one_side,
                        smooth,
                    } = chain_members(k, target, edges, &on_chain, &wedges, size, along)?;
                    let tol = 0.5 * target.tolerance();
                    // beside another blend on a shared face not by choice: see T-7073 below
                    // (`closed`: this chain may be of several picked edges, and the corner an open
                    // one is let pass at is that of one edge in pieces)
                    let mut hold = if super::open_chains_one_offset() {
                        Hold::Never
                    } else if shares_a_face_with_another(
                        k, target, edges, &chains, &on_chain, true, sizes, &wedges,
                    )? {
                        Hold::AnotherSize
                    } else {
                        Hold::Nearer
                    };
                    let mut held_or_refused = smooth;
                    for &other in &on_chain {
                        if !can_be_held(target, value(OP_ALONG, edges, other)?)? {
                            hold = Hold::Never;
                            held_or_refused = false;
                        }
                    }
                    let may = May {
                        one_chamfer: uniform,
                        held_or_refused,
                        hold,
                    };
                    let made = if uniform && !one_side {
                        // the held setbacks would change faces along the chain: as before
                        Plan::OneOffset { narrow: None }
                    } else {
                        plan(&members, asked, one, tol, may)
                    };
                    for (member, second) in members.iter().zip(on_second) {
                        let at = match (made, member.wedges.first()) {
                            (Plan::Held { at, .. }, _) => Some(at),
                            (Plan::EachItsOwn, Some(&w)) if member.steady => {
                                chamfer_section::straight_setbacks(w, member.bends, asked)
                            }
                            _ => None,
                        };
                        if let Some(slot) = held_at.get_mut(member.index) {
                            *slot = at.map(|[a, b]| if second { [b, a] } else { [a, b] });
                        }
                    }
                    planned.push((first, made));
                }
                let made = planned.iter().find(|&&(of, _)| of == first);
                if made.is_some_and(|(_, made)| !matches!(made, Plan::OneOffset { .. })) {
                    super::note_chain_sized_by_an_edge();
                    let sized = &mut self.objects.chamfers_sized_by_an_edge;
                    sized.extend(on_chain.iter().filter_map(|&other| edges.get(other)));
                }
                match made.map(|&(_, made)| made) {
                    Some(Plan::TooFar { index, fits }) => {
                        let id = value(OP_ALONG, edges, index)?;
                        return Err(self.held_too_far(k, id, fits)?);
                    }
                    Some(Plan::TooSharp { index }) => {
                        let id = value(OP_ALONG, edges, index)?;
                        self.executive.error.note_edge_error(
                            Some(FilletObject::Topology(
                                FilletBody::Target,
                                EntityRef::Edge(id),
                            )),
                            FilStatus::Failure,
                            FilletErrorType::InvalidInput,
                            Some(TOO_UNEQUAL),
                        );
                        return Err(size_invalid(id));
                    }
                    Some(Plan::OneOffset { narrow }) => left_narrow = narrow,
                    Some(made @ (Plan::Held { .. } | Plan::EachItsOwn)) => {
                        if matches!(made, Plan::Held { needed: false, .. }) {
                            super::note_open_chain_stationwise();
                        } else {
                            super::note_chain_held_to_its_size();
                        }
                        if matches!(made, Plan::Held { .. }) {
                            held_to_size = true;
                            open_held.push(value(OP_ALONG, edges, index)?);
                        }
                        varying_chain = true;
                        wedge = wedges
                            .get(index)
                            .copied()
                            .ok_or_else(|| defect(OP_ALONG, ONE_PER_EDGE))?;
                    }
                    None => {}
                }
            }
            // An open chain or a single edge (or a chain anchored by a planar edge) keeps one
            // offset for all of it, measured at one wedge: where the wedge varies along its
            // curved edges, that offset holds the size asked only where the wedge is the measured
            // one, and the setback changes with it elsewhere (T-7073: 0.55 to 4.2 for 3). Where
            // the offsets the size asks for at the chain's edges' narrowest, middle and end
            // wedges differ by more than half the tolerance, it is solved at every station too,
            // as a closed chain is, so the setback holds everywhere; a chain whose wedge is
            // constant keeps its one offset, as before. So is a closed chain whose edges'
            // measured wedges agree though the wedge varies along an edge (a slanted rim of one
            // closed edge, or of two mirror-image arcs, #36151): its widest wedge is compared
            // too, as its ends and middle can all lie where it is narrowest.
            let closed = closed_unanchored.get(index).copied().unwrap_or(false);
            if !conic && equal_chamfer && !varying_chain && !super::open_chains_one_offset() {
                let tol = 0.5 * target.tolerance();
                let mut low = [f64::INFINITY; 2];
                let mut high = [f64::NEG_INFINITY; 2];
                // takes in the offsets the size asks for at the wedge `w`: false where it has none
                let mut widen = |w: f64| -> bool {
                    match ChamferDefinition::new(size, w).and_then(|c| c.offsets()) {
                        // the offset on an angle's own face may be 0 or negative (`HeldAngle`)
                        Ok(r) if r[1] > 0.0 && (angled || r[0] > 0.0) => {
                            for ((low, high), r) in low.iter_mut().zip(&mut high).zip(r) {
                                *low = low.min(r);
                                *high = high.max(r);
                            }
                            true
                        }
                        _ => false,
                    }
                };
                // a wedge the size has no positive offsets at: the faces tangent (the chain runs
                // out into a tangent end, where no setback can be held: its offsets grow
                // without bound there), or, for two setbacks that differ, a wedge so sharp that
                // the offsets' meeting point lies on a face (#31223: no ball touches both feet).
                // So too for an angle that closes no triangle there. The chain keeps its one
                // offset there, as before.
                let mut runs_out = false;
                // COMPROMISE (T-7073): a chain of more than one edge keeps its one offset, as
                // before, but where `chain_sizes` holds it (above). Where its pieces join, a piece's run-on past its own edge lies beside
                // the next edge but still holds its setback against its own faces, so the band
                // there is not the size asked (#34345): 18823's slot wall chained into a round
                // and a groove removed 0.2502 held so, where its setbacks held from the real
                // edge remove about 0.32 to 0.36 (the case's derivation) and main's one offset
                // 0.4438. A single open edge is held, and so is a closed chain, as one whose
                // edges' measured wedges differ is above. So is one edge in pieces, split where
                // its curve is (a slanted rim at its highest point, #37799) or where a surface
                // beside it is (a cylinder's seam ends on it, #36895): each piece's run-on lies
                // on the next one's own surfaces, and holds its setback there.
                if on_chain.len() > 1 && !closed {
                    let mut whole = Vec::new();
                    if let Some(&id) = on_chain.first().and_then(|&i| edges.get(i)) {
                        whole = super::fit_size::whole_edge(k, target, id)?.0;
                    }
                    runs_out = !on_chain
                        .iter()
                        .all(|&i| edges.get(i).is_some_and(|id| whole.contains(id)));
                }
                // COMPROMISE (T-7073): a chain that shares a face with another blend of the call
                // near enough for their bands to meet, other than at a corner of both, keeps its
                // one offset, as before. The check that bands sharing a face stay apart
                // (`BandsClearOtherRails`) does not yet see a band held station by station reach
                // into another's
                // (fillets/18823-…-s1p9-top4p98-d0p4: the chain's band, 0.4 off its straight
                // edge, reaches 0.010 into the window chamfer's, and it built)
                if !runs_out
                    && shares_a_face_with_another(
                        k, target, edges, &chains, &on_chain, closed, sizes, &wedges,
                    )?
                {
                    runs_out = true;
                }
                for &other in &on_chain {
                    if runs_out {
                        break;
                    }
                    if planes(&other) {
                        // a planar edge's wedge is its middle's all along it
                        if let Some(w) = wedges.get(other).copied() {
                            runs_out |= !widen(w);
                        }
                        continue;
                    }
                    let id = edges.get(other).copied().ok_or_else(|| {
                        defect(OP_ALONG, "the chain's members are indices of the edges")
                    })?;
                    // the station-by-station chamfer's surface is built only between faces the
                    // section's definition takes (`definition_surface`: planes, B-splines,
                    // revolved, extruded, cones, spheres and tori); on any other (a round's
                    // face) the chain keeps its one offset, as before
                    if !station_supports(target, id)? {
                        runs_out = true;
                        break;
                    }
                    let mut samples =
                        wedge_samples(k, target, id, size, wedges.get(other).copied())?;
                    if closed && samples.len() > 1 {
                        samples.extend(widest_wedge(k, target, id, size)?);
                    }
                    for w in samples {
                        // a tangent end is one however its angle rounds (#39425)
                        runs_out |= faces_tangent(w) || !widen(w);
                    }
                }
                let varies = low
                    .iter()
                    .zip(&high)
                    .any(|(low, high)| high.is_finite() && high - low > tol);
                // (nor the pieces of one rim whose section is one all round, as above)
                if !runs_out
                    && varies
                    && !one_exact_section(
                        k,
                        target,
                        edges,
                        along,
                        &on_chain,
                        &wedges,
                        (size, wedge),
                    )?
                {
                    super::note_open_chain_stationwise();
                    one_offset_left = true;
                    // a closed chain has no ends and keeps main's room checks
                    for &other in on_chain.iter().filter(|_| !closed) {
                        if let Some(&e) = edges.get(other) {
                            open_held.push(e);
                        }
                    }
                    varying_chain = true;
                    wedge = wedges
                        .get(index)
                        .copied()
                        .ok_or_else(|| defect(OP_ALONG, ONE_PER_EDGE))?;
                }
            }
            // as before #38782 with one offset, but an edge that leaves narrow is told of
            if let (false, Some([width, asked])) = (varying_chain, left_narrow) {
                if width < NARROW_RIM * asked {
                    super::note_narrow_rim_chamfer(width, asked);
                }
            }
            // A closed rim the retry keeps on one offset, whichever of the two ways above would
            // have held it (its edges' wedges differ, or agree and vary along each, as on a loft
            // to a regular polygon over the circle's centre): how narrow that comes out, once
            // for the rim.
            if closed
                && !conic
                && (equal_chamfer || (uniform && angled))
                && !varying_chain
                && super::open_chains_one_offset()
                && on_chain.first() == Some(&index)
            {
                note_narrow_rim(k, target, edges, &on_chain, size, wedge)?;
            }
            // `plan` has checked the setbacks a chain is held at, the distances asked need not have
            // positive offsets on it
            let stationwise = varying_chain && (equal_chamfer || held_to_size) && !planes(&index);
            if stationwise && angled {
                // refused, it is built as before
                super::note_open_chain_stationwise();
                // the angle fits the edge at its middle, but its wedge can be wider elsewhere on
                // a round: past the other face at any station, no chamfer of the angle exists,
                // which the trace takes a minute and more to find
                let id = edges
                    .get(index)
                    .copied()
                    .ok_or_else(|| defect(OP_ALONG, ONE_PER_EDGE))?;
                if let Some(w) = widest_wedge(k, target, id, size)? {
                    if ChamferDefinition::new(size, w).is_err() {
                        return Err(refused_size(id, size, w));
                    }
                    // an angle a hair under that room has a section longer than the body is
                    // across, whose two feet cannot both lie on it
                    if let ChamferSize::DistanceAngle { distance, angle } = size {
                        let options = crate::query::brep::BoundingBoxOptions::default();
                        let across =
                            crate::query::brep::calculate_bounding_box(k, &mut *target, options)?
                                .size()
                                .length();
                        let chord = distance * det::sin(w) / det::sin(w + angle);
                        if across > distance && chord > across {
                            return Err(BlendRefusal::ChamferAngleTooLarge {
                                edge: id,
                                angle,
                                largest: crate::math::PI
                                    - w
                                    - det::asin(distance * det::sin(w) / across),
                            }
                            .error(OP_ALONG, crate::error::SM_ERR_INVALID_INPUT));
                        }
                    }
                }
            }
            // the chain's round is held at `size` from where the faces' tangent planes meet: beside a
            // face that bends the edge's own offsets are made to meet it there
            if let (true, true, ChamferSize::Distances(asked)) =
                (equal_chamfer, own_offsets.contains(&index), size)
            {
                let id = value(OP_ALONG, edges, index)?;
                let at = setbacks_beside_held(
                    k,
                    target,
                    id,
                    asked,
                    wedge,
                    value(OP_ALONG, along, index)?,
                )?;
                if let Some(slot) = held_at.get_mut(index) {
                    *slot = at;
                }
            }
            if let ChamferSize::Distances([setback, other]) = size {
                // refused before its trace, which would take many seconds to fail: it is built
                // with one offset, as after the trace
                if stationwise && one_offset_left && setback == other {
                    let id = edges
                        .get(index)
                        .copied()
                        .ok_or_else(|| defect(OP_ALONG, ONE_PER_EDGE))?;
                    if no_ball_at_widest(k, target, id, setback)? {
                        use crate::blend::fillet_executive::NoRoomReason;
                        return Err(SolidError::blend_at(
                            OP_ALONG,
                            crate::error::blend::BlendFailure::NoRoom(NoRoomReason::RailLeavesFace),
                            EntityRef::Edge(id),
                        ));
                    }
                }
            }
            measured.push((wedge, stationwise));
        }
        self.objects.open_held_chamfers.extend(open_held);
        // each edge's chamfers (`None` for a knife)
        let mut built: Vec<Option<Prepared>> = Vec::new();
        let mut knife_sizes: Vec<Option<[f64; 2]>> = Vec::new();
        let mut knives = Vec::new();
        for (index, &id) in edges.iter().enumerate() {
            let u0 = self.blendable_edgeuse(k, id)?;
            let target: &crate::Brep = &*self.objects.target;
            let u1 =
                eu1::radial(target, u0)?.ok_or_else(|| defect(OP_ALONG, RADIAL_OF_BLENDABLE))?;
            // the support the first size is along: 1 unless `along` names support 2
            let on_second = first_on_second(target, id, [u0, u1], value(OP_ALONG, along, index)?)?;
            let size = value(OP_ALONG, sizes, index)?;
            // a knife edge has no wedge: its distances are straight lines from the edge to
            // their feet on the faces' curves, as on any other edge, and the chamfer is the
            // linear section on the offsets that stand off both faces at those feet
            // (`chamfer_section::knife`); an angle or a chord has no wedge to be read at. By
            // the ball (`set_chamfers_as_before`), equal distances are the chord between
            // the contacts of the ball of that radius, the linear section on those offsets.
            if knife.get(index).copied().unwrap_or(false) {
                let ChamferSize::Distances([d1, d2]) = size else {
                    return Err(size_invalid(id));
                };
                // by the ball (designs saved before the distances were measured along the
                // faces): equal distances only, the offsets the distance
                let by_ball = self.objects.measure == super::ChamferMeasure::AsBefore;
                if conic
                    || !([d1, d2].iter().all(|d| d.is_finite() && *d > 0.0))
                    || (by_ball && d1 != d2)
                {
                    return Err(size_invalid(id));
                }
                setback_below_resolution(OP_ALONG, id, [d1, d2], self.objects.target.tolerance())?;
                let r = if by_ball {
                    knives.push(id);
                    [d1, d2]
                } else {
                    self.knife_offsets(k, id, [u0, u1], [d1, d2], on_second)?
                };
                built.push(None);
                knife_sizes.push(Some(r));
                continue;
            }
            let (wedge, stationwise) = measured
                .get(index)
                .copied()
                .ok_or_else(|| defect(OP_ALONG, ONE_PER_EDGE))?;
            let asked =
                ChamferDefinition::new(size, wedge).map_err(|_| refused_size(id, size, wedge))?;
            // a size whose setbacks at this wedge are not both positive and finite (an angle
            // so small its second setback underflows to 0, a setback that overflows) is not
            // one the edge can take, whichever face it is along: refused before the swap, so
            // both supports name it alike and the swapped size below always checks
            let [a, b] = asked.setbacks();
            if !(a.is_finite() && a > 0.0 && b.is_finite() && b > 0.0) {
                return Err(size_invalid(id));
            }
            // (#37076) a held angle's strip that folds is refused once traced
            // (`LinearCrossSectionFsg::definition_surface`); the trace of one can take minutes
            if let (true, ChamferSize::DistanceAngle { distance, angle }) = (stationwise, size) {
                let target: &mut crate::Brep = &mut *self.objects.target;
                // twice the tolerance the rails are traced and compared to
                let tol = 8.0 * edge::tolerance(target, id)? * self.executive.tolerance_factor;
                let uses = if on_second { [u1, u0] } else { [u0, u1] };
                if held_strip_folds(k, target, id, uses, (distance, angle), tol)? {
                    return Err(SolidError::blend_at(
                        OP_ALONG,
                        crate::error::blend::BlendFailure::NoRoom(
                            crate::blend::fillet_executive::NoRoomReason::OffsetFolds,
                        ),
                        EntityRef::Edge(id),
                    ));
                }
            }
            // a setback is how far a rail lies from the edge along its face, whether it was
            // given as a distance or computed from an angle or a chord: one below the
            // smallest size a fillet builds (an angle so small its second setback is far
            // below the body's tolerance) puts the rail on the edge within tolerance, a
            // sliver, refused as such a distance is; before the swap, so either face the
            // first size is along names it alike
            setback_below_resolution(
                OP_ALONG,
                id,
                asked.setbacks(),
                self.objects.target.tolerance(),
            )?;
            let chamfer = if on_second {
                let size = match asked.size {
                    ChamferSize::Distances(_) | ChamferSize::DistanceAngle { .. } => {
                        ChamferSize::Distances([b, a])
                    }
                    // a chord's setbacks are equal: the same along either face
                    chord @ ChamferSize::Chord(_) => chord,
                };
                ChamferDefinition::new(size, wedge)
                    .map_err(|_| {
                        defect(
                            OP_ALONG,
                            "the setbacks were checked positive and finite just above, and the wedge was accepted",
                        )
                    })?
            } else {
                asked
            };
            // a chain held, or an edge made, at setbacks of its own (`chain_sizes`)
            let chamfer = match held_at.get(index).copied().flatten() {
                Some(at) => ChamferDefinition::new(ChamferSize::Distances(at), wedge)
                    .map_err(|_| size_invalid(id))?,
                None => chamfer,
            };
            let mut section_feet = None;
            let mut asked_feet = None;
            let curved = {
                let own = wedges.get(index).copied().unwrap_or(f64::NAN);
                let target: &mut crate::Brep = &mut *self.objects.target;
                let middle = target.edge(id)?.interval.evaluate(0.5);
                // A face that bends in the section: the sizes are measured along its curve, not
                // on the straight section the planar offsets read, where that section is exactly
                // a circle or a line on each face and the same all along the edge
                // (`exact_section`, from the faces' kinds), and the edge is measured at its own
                // wedge. Elsewhere (a face of another kind, a section that is no circle or that
                // varies along the edge, an edge measured at its chain's wedge) the sizes are
                // read on the straight section at the measured wedge, as before.
                let own_wedge = (own - wedge).abs() <= SAME_WEDGE;
                let exact = own_wedge && section_is_exact(k, target, id, u0, u1)?;
                // Beside a cone, along a flat that is not square to its axis, the section is no
                // circle and changes along the edge (#38176). Two distances kept as one pair of
                // offsets are measured on the cone's own section at the edge's middle, where
                // the wedge was. (A chamfer held at every station has its distances held there
                // already, and a two-distance round's conic is built only on an exact section.)
                let on_cone = match size {
                    ChamferSize::Distances(_) if own_wedge && !exact && !stationwise && !conic => {
                        beside_a_cone(k, target, id, [u0, u1], chamfer.setbacks(), wedge)?.and_then(
                            |r| {
                                let along_first = if on_second { [r[1], r[0]] } else { r };
                                // offsets that no chamfer at this wedge holds: the straight section's
                                let c = ChamferDefinition::of_offsets(r, wedge).ok()?;
                                Some((c, along_first))
                            },
                        )
                    }
                    _ => None,
                };
                let bends = if exact {
                    section_bends(k, target, u0, u1, middle)?
                } else {
                    None
                };
                match bends {
                    Some(bends) if bends.iter().any(|x| x.abs() > chamfer_section::STRAIGHT) => {
                        let bends = if on_second {
                            [bends[1], bends[0]]
                        } else {
                            bends
                        };
                        match chamfer_section::offsets(wedge, bends, size)? {
                            chamfer_section::Section::Fits(along_first) => {
                                section_feet =
                                    chamfer_section::contact_coordinates(wedge, bends, size);
                                asked_feet = Some(chamfer_section::asked_feet(
                                    wedge, bends, size, on_second,
                                ));
                                if on_second {
                                    section_feet = section_feet.map(|[a, b]| [b, a]);
                                }
                                let r = if on_second {
                                    [along_first[1], along_first[0]]
                                } else {
                                    along_first
                                };
                                let c = ChamferDefinition::of_offsets(r, wedge).map_err(|_| {
                                    defect(
                                        OP_ALONG,
                                        "the section's offsets were checked to give positive setbacks at this wedge",
                                    )
                                })?;
                                Some((c, along_first))
                            }
                            chamfer_section::Section::NoChamfer(_) if conic => {
                                // a two-distance round's conic stands on the same section: with
                                // no chamfer of these sizes there, the straight section's would
                                // be another round, built without a word (3 on a bored ball and
                                // 0.1 down its bore came out 3% off, its conic out of the ball).
                                // Refused.
                                return Err(size_invalid(id));
                            }
                            chamfer_section::Section::NoChamfer(reason) => {
                                // Straight offsets would move the foot, whether the ray misses
                                // the other face or the two feet give no usable offsets.
                                if let ChamferSize::DistanceAngle { distance, angle } = size {
                                    let uses = if on_second { [u1, u0] } else { [u0, u1] };
                                    return self.refuse_angle(
                                        id,
                                        uses,
                                        wedge,
                                        bends,
                                        (distance, angle),
                                        reason,
                                    );
                                }
                                // For distances keep the straight section unless its foot
                                // lands on the very face that blocks the requested chamfer.
                                let landing = chamfer_section::blocked_by(wedge, bends, size)
                                    .zip(asked.offsets().ok())
                                    .and_then(|(on, r)| {
                                        let foot =
                                            chamfer_section::foot_of_offsets(wedge, bends, r, on)?;
                                        Some((on, foot))
                                    });
                                if let Some((on, along)) = landing {
                                    let uses = if (on == 1) == on_second {
                                        [u0, u1]
                                    } else {
                                        [u1, u0]
                                    };
                                    let bend = value(OP_ALONG, &bends, on)?;
                                    let target: &mut crate::Brep = &mut *self.objects.target;
                                    if let Some(face) =
                                        face_reaches(k, target, uses, middle, bend, along)?
                                    {
                                        return Err(self.larger_than_face(id, Some(face)));
                                    }
                                }
                                asked_feet = Some(chamfer_section::asked_feet(
                                    wedge, bends, size, on_second,
                                ));
                                None
                            }
                        }
                    }
                    _ => on_cone,
                }
            };
            built.push(Some(Prepared {
                straight: chamfer,
                curved,
                section_feet,
                asked_feet,
                held: match size {
                    _ if !stationwise => None,
                    // measured from the support the distance is along, 1 or 2
                    ChamferSize::DistanceAngle { .. } => {
                        Some(asked.angle_at_every_station(on_second)?)
                    }
                    _ => Some(chamfer.at_every_station()?),
                },
            }));
            knife_sizes.push(None);
        }
        // The offsets on curves are taken only by a whole tangent chain, one decision for the
        // chain (`chain_takes_curved`): by every edge on it when each of them has them and they
        // agree (a circle, or one split at a seam), compared in the sizes' frame, the first
        // size's face first, as `alike` compares the sizes for the chain's wedge: an edge's own
        // face order can differ along a chain (a cut face first on one edge and second on the
        // next), and offsets in that order would never agree there. An edge on a chain whose
        // other edges keep straight sections, or other offsets, would meet them at a smooth join
        // with offsets they do not have, and the chamfer would find no room there: then the
        // whole chain keeps its straight sections. They agree within half the body's tolerance,
        // as `planar_anchor_within_tolerance` takes planar offsets to.
        let chain_tol = 0.5 * self.objects.target.tolerance();
        let curved_offsets = |i: usize| -> Option<[f64; 2]> {
            built
                .get(i)
                .copied()
                .flatten()
                .and_then(|p| p.curved)
                .map(|(_, r)| r)
        };
        let mut chamfers = Vec::new();
        let mut on_curves = Vec::new();
        let mut section_contacts = Vec::new();
        let mut asked_contacts = Vec::new();
        let mut first = Vec::new();
        let mut second = Vec::new();
        let mut laws: Vec<Option<OffsetLaws>> = Vec::new();
        for (index, &id) in edges.iter().enumerate() {
            laws.push(None);
            asked_contacts.push(None);
            let entry = built
                .get(index)
                .copied()
                .ok_or_else(|| defect(OP_ALONG, ONE_PER_EDGE))?;
            let Some(Prepared {
                straight,
                curved,
                section_feet,
                asked_feet,
                held,
            }) = entry
            else {
                let [r1, r2] = knife_sizes
                    .get(index)
                    .copied()
                    .flatten()
                    .ok_or_else(|| defect(OP_ALONG, "a knife edge's offsets were kept"))?;
                first.push(r1);
                second.push(r2);
                chamfers.push(None);
                on_curves.push(false);
                section_contacts.push(None);
                continue;
            };
            match own.get(index).and_then(Option::as_ref) {
                Some(OwnOffsets::Steady { offsets, on_curve }) => {
                    let [r1, r2] = *offsets;
                    first.push(r1);
                    second.push(r2);
                    let chamfer = if *on_curve {
                        let wedge = value(OP_ALONG, &wedges, index)?;
                        ChamferDefinition::of_offsets(*offsets, wedge)
                            .map_err(|_| size_invalid(id))?
                    } else {
                        straight
                    };
                    chamfers.push(Some(chamfer));
                    on_curves.push(*on_curve);
                    // the same section as `curved`'s, so its feet name the same crossing
                    section_contacts.push(if *on_curve { section_feet } else { None });
                    continue;
                }
                Some(OwnOffsets::Between(between)) => {
                    // the straight section's at the edge's middle, for the lists; its solver
                    // takes the laws
                    let [r1, r2] = straight.offsets().map_err(|_| size_invalid(id))?;
                    first.push(r1);
                    second.push(r2);
                    chamfers.push(None);
                    on_curves.push(false);
                    section_contacts.push(None);
                    if let Some(slot) = laws.last_mut() {
                        *slot = Some((**between).clone());
                    }
                    continue;
                }
                None => {}
            }
            let whole_chain = chain_takes_curved(
                (0..edges.len())
                    .filter(|&other| chains.get(other) == chains.get(index))
                    .map(curved_offsets),
                chain_tol,
            );
            let (chamfer, on_curve) = match curved {
                Some((c, _)) if whole_chain && held.is_none() => (c, true),
                _ => (straight, false),
            };
            on_curves.push(on_curve);
            section_contacts.push(if on_curve { section_feet } else { None });
            // (a chain kept on straight sections keeps an edge's too that has offsets on its curves,
            // and an edge at setbacks of its own does not end where the size asked does)
            let own_setbacks = held_at.get(index).copied().flatten().is_some();
            if held.is_none() && (on_curve || (curved.is_none() && !own_setbacks)) {
                if let Some(slot) = asked_contacts.last_mut() {
                    *slot = asked_feet;
                }
            }
            let [r1, r2] = chamfer.offsets().map_err(|_| size_invalid(id))?;
            // A negative offset (an acute wedge with unequal setbacks, #31223) puts the
            // offsets' meeting point past one face; the conic takes it (`tangent_conic`
            // turns that face's normal back inside the wedge). A zero one puts it on a rail,
            // where it gives the section no normal.
            if conic && !(r1.abs() > 0.0 && r2.abs() > 0.0) {
                return Err(SolidError::Unsupported {
                    operation: "two-distance fillet",
                    reason: "these setbacks put the offset intersection on a face",
                });
            }
            first.push(r1);
            second.push(r2);
            chamfers.push(Some(held.unwrap_or(chamfer)));
        }
        let offsets: Vec<[f64; 2]> = first.iter().zip(&second).map(|(&a, &b)| [a, b]).collect();
        self.prepare_two_offsets(
            k,
            edges,
            &first,
            &second,
            &[generator],
            &chamfers,
            &on_curves,
            &laws,
            &section_contacts,
            &asked_contacts,
        )?;
        self.objects.knife_chamfers.extend(knives);
        Ok(offsets)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The preparations' refusals of their values are typed, with the status of the bare
    /// `SM_ERR_INVALID_INPUT` they replaced (#13790).
    #[test]
    fn refused_values_are_typed_invalid_values() {
        use crate::error::blend::BlendFailure;
        let mut k = Kernel::default();
        let mut body = crate::topology::brep::p3::new_brep(
            &mut k,
            crate::geom::tol::USE_DEFAULT,
            crate::geom::tol::USE_DEFAULT,
        )
        .unwrap();
        let mut session = FilletSession::new(&mut k, &mut body).unwrap();
        let dead = EdgeId::from_index(7);
        let cases = [
            (
                session.prepare_per_edge_two_offsets(&k, &[], &[1.0], &[1.0], &[]),
                BlendFailure::NoEdgesGiven,
            ),
            (
                session.prepare_per_edge_two_offsets(
                    &k,
                    &[dead],
                    &[1.0],
                    &[1.0],
                    &[FilletSurfaceGenerator::Linear],
                ),
                BlendFailure::EdgeNotInTarget { index: 0 },
            ),
            (
                session
                    .prepare_chamfers_along(&k, &[], &[ChamferSize::Distances([1.0; 2])], &[])
                    .map(|_| ()),
                BlendFailure::NoEdgesGiven,
            ),
            (
                session.prepare_per_edge_two_offsets(
                    &k,
                    &[dead, dead, dead],
                    &[1.0],
                    &[1.0, 2.0],
                    &[FilletSurfaceGenerator::Linear],
                ),
                BlendFailure::PerEdgeListLength { edges: 3, given: 2 },
            ),
        ];
        for (result, cause) in cases {
            let e = result.unwrap_err();
            assert_eq!(e.blend_failure(), Some(&cause), "{e:?}");
            assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput, "{e:?}");
            assert_eq!(
                e.upstream_status(),
                Some(crate::error::SM_ERR_INVALID_INPUT)
            );
        }
    }

    /// A chamfer size an edge cannot take, and a face for the first size that is not one of
    /// the edge's, are the caller's input: named causes at the edge, status
    /// `SM_ERR_INVALID_INPUT` (#19824).
    #[test]
    fn a_bad_chamfer_size_or_face_is_named_at_its_edge() {
        use crate::error::blend::BlendFailure;
        let mut k = Kernel::default();
        let mut body = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            1.0,
            1.0,
            1.0,
        )
        .unwrap();
        let e = crate::topology::brep::p1::edges(&body, None).unwrap()[0];
        let of_edge = edge::faces(&body, e, None).unwrap();
        let other = crate::topology::brep::p1::faces(&body, None)
            .unwrap()
            .into_iter()
            .find(|f| !of_edge.contains(f))
            .unwrap();
        let mut session = FilletSession::new(&mut k, &mut body).unwrap();
        let cases = [
            (
                session.prepare_chamfers(&k, &[e], &[ChamferSize::Distances([-1.0, 0.1])]),
                BlendFailure::ChamferSizeInvalid,
            ),
            (
                session
                    .prepare_chamfers_along(&k, &[e], &[ChamferSize::Distances([0.1; 2])], &[other])
                    .map(|_| ()),
                BlendFailure::ChamferFaceNotOfEdge,
            ),
        ];
        for (result, cause) in cases {
            let e_err = result.unwrap_err();
            assert_eq!(e_err.blend_failure(), Some(&cause), "{e_err:?}");
            assert_eq!(
                e_err.kind(),
                crate::error::ErrorKind::InvalidInput,
                "{e_err:?}"
            );
            assert_eq!(e_err.entity(), Some(EntityRef::Edge(e)), "{e_err:?}");
            assert_eq!(e_err.operation(), OP_ALONG, "{e_err:?}");
            assert_eq!(
                e_err.upstream_status(),
                Some(crate::error::SM_ERR_INVALID_INPUT)
            );
        }
    }

    /// A distance and an angle so small that the second setback underflows to 0 is a size
    /// the edge cannot take along either of its faces: the same named cause at the edge
    /// whichever face the first size is along, never a defect on the swap to support 2
    /// (review of #20927).
    #[test]
    fn a_size_whose_setback_underflows_is_refused_alike_along_either_face() {
        use crate::error::blend::BlendFailure;
        let size = ChamferSize::DistanceAngle {
            distance: 0.001,
            angle: 5e-324,
        };
        let mut k = Kernel::default();
        let mut body = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            1.0,
            1.0,
            1.0,
        )
        .unwrap();
        let e = crate::topology::brep::p1::edges(&body, None).unwrap()[0];
        let of_edge = edge::faces(&body, e, None).unwrap();
        assert_eq!(of_edge.len(), 2);
        let mut session = FilletSession::new(&mut k, &mut body).unwrap();
        for face in of_edge {
            let err = session
                .prepare_chamfers_along(&k, &[e], &[size], &[face])
                .unwrap_err();
            assert_eq!(
                err.blend_failure(),
                Some(&BlendFailure::ChamferSizeInvalid),
                "along {face:?}: {err:?}"
            );
            assert_eq!(err.kind(), crate::error::ErrorKind::InvalidInput, "{err:?}");
            assert_eq!(err.entity(), Some(EntityRef::Edge(e)), "{err:?}");
            assert_eq!(err.operation(), OP_ALONG, "{err:?}");
            assert_eq!(
                err.upstream_status(),
                Some(crate::error::SM_ERR_INVALID_INPUT)
            );
        }
    }

    #[test]
    fn a_chain_is_measured_on_its_edges_between_planes_else_at_its_narrowest() {
        let all = |_: usize| Ok(true);
        // none between planes: the narrowest, whichever edge asks
        let w = [1.0, 1.5, 1.2];
        for i in 0..3 {
            assert_eq!(chain_wedge(&w, &[false; 3], i, all).unwrap(), (1.0, false));
        }
        // one between planes: its wedge on the others, narrower or wider than their own
        let planes = [false, false, true];
        assert_eq!(chain_wedge(&w, &planes, 0, all).unwrap(), (1.2, false));
        assert_eq!(chain_wedge(&w, &planes, 1, all).unwrap(), (1.2, false));
        assert_eq!(chain_wedge(&w, &planes, 2, all).unwrap(), (1.2, false));
        // two between planes of different wedges: no one pair, each keeps its own
        let planes = [false, true, true];
        assert_eq!(chain_wedge(&w, &planes, 0, all).unwrap(), (1.0, true));
        assert_eq!(chain_wedge(&w, &planes, 1, all).unwrap(), (1.5, false));
        assert_eq!(chain_wedge(&w, &planes, 2, all).unwrap(), (1.2, false));
        // an edge of another chain or size does not count
        let alone = |other: usize| Ok(other != 0);
        assert_eq!(
            chain_wedge(&w, &[false; 3], 1, alone).unwrap(),
            (1.2, false)
        );
    }

    /// The setback along a face at wedge `w` of a chamfer measured at `a`.
    fn setback(a: f64, [d1, d2]: [f64; 2], w: f64) -> f64 {
        let chamfer = ChamferDefinition::new(ChamferSize::Distances([d1, d2]), a).unwrap();
        let [r1, r2] = chamfer.offsets().unwrap();
        (r2 + r1 * det::cos(w)) / det::sin(w)
    }

    #[test]
    fn equal_sizes_take_the_narrowest_and_unequal_ones_stop_short_of_the_fold() {
        let tilt = det::atan(0.5_f64);
        let widest = 0.5 * crate::math::PI + tilt;
        // equal sizes do not fold: the narrowest, whatever the wedges
        assert_eq!(unfolded_wedge(1.0, [1.528; 2], widest, 0.01), 1.0);
        // the rim's 1 and 2 opening to 116.57 degrees: cos a = (1 + 2 cos w - m sin w)
        // / (2 + cos w), and the setback at the widest station is above the margin, not far
        let (s, c) = det::sin_cos(widest);
        let m = 0.01;
        let a = unfolded_wedge(1.37, [1.0, 2.0], widest, m);
        assert!((det::cos(a) - (1.0 + 2.0 * c - m * s) / (2.0 + c)).abs() < 1e-15);
        let least = setback(a, [1.0, 2.0], widest);
        assert!(least >= m && least < 1.01 * m, "{least}");
        // measured at the narrowest the same chamfer folds
        assert!(setback(1.37, [1.0, 2.0], widest) < 0.0);
        // already past the bound: the narrowest stands
        assert_eq!(unfolded_wedge(1.6, [1.0, 2.0], widest, m), 1.6);
    }

    /// The unit box with its corner at (1, 1) cut off from (1, 0.5) to (0.5, 1), from z = 0
    /// to 1, and its edge that is either the box's square edge on x = 1, y = 0 (a wedge of 90
    /// degrees) or the cut's obtuse edge on x = 1, y = 0.5 (135 degrees).
    fn cut_box(k: &mut Kernel, obtuse: bool) -> (crate::Brep, EdgeId) {
        use crate::curve::curve::Curve;
        let pts = [(0.0, 0.0), (1.0, 0.0), (1.0, 0.5), (0.5, 1.0), (0.0, 1.0)];
        let curves: Vec<Curve> = (0..pts.len())
            .map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                Curve::from(
                    crate::primitive::api_curves::create_line_segment(
                        Vec3::new(a.0, a.1, 0.0),
                        Vec3::new(b.0, b.1, 0.0),
                    )
                    .unwrap(),
                )
            })
            .collect();
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        let body =
            crate::sweep::api_brep::create_taper_extrude(k, &refs, 1.0, 0.0, 3, false).unwrap();
        let at = Point3::new(1.0, if obtuse { 0.5 } else { 0.0 }, 0.5);
        let e = body
            .edge_list()
            .iter()
            .copied()
            .find(|&e| {
                crate::query::api_queries::edge_closest_point(k, &body, e, at)
                    .unwrap()
                    .closest
                    .distance
                    < 1e-9
            })
            .unwrap();
        (body, e)
    }

    /// #21004: a distance and an angle so small that the second setback, `distance sin(angle)
    /// / sin(wedge + angle)`, is far below the body's tolerance (0.001 and 1e-300: about
    /// 1.4e-303 on the obtuse 135-degree edge, 1e-303 on the square one) is refused as a
    /// distance that small is, `SizeBelowResolution` at the edge, alike along either face;
    /// the same distance at an angle of 22.5 degrees (setback 0.001 on the obtuse edge,
    /// 0.0004 on the square one) still prepares.
    #[test]
    fn a_setback_an_angle_gives_below_resolution_is_refused_alike_along_either_face() {
        use crate::error::blend::BlendFailure;
        let sliver = ChamferSize::DistanceAngle {
            distance: 0.001,
            angle: 1e-300,
        };
        let good = ChamferSize::DistanceAngle {
            distance: 0.001,
            angle: crate::math::PI / 8.0,
        };
        for obtuse in [true, false] {
            let mut k = Kernel::default();
            let (mut body, e) = cut_box(&mut k, obtuse);
            let tolerance = body.tolerance();
            let of_edge = edge::faces(&body, e, None).unwrap();
            assert_eq!(of_edge.len(), 2);
            for face in of_edge {
                let err = FilletSession::new(&mut k, &mut body)
                    .unwrap()
                    .prepare_chamfers_along(&k, &[e], &[sliver], &[face])
                    .unwrap_err();
                let Some(&BlendFailure::SizeBelowResolution { size, tolerance: t }) =
                    err.blend_failure()
                else {
                    panic!("obtuse {obtuse}, along {face:?}: {err:?}");
                };
                // the second setback, not the distance asked: positive, finite, a sliver
                assert!(size > 0.0 && size < 1e-302, "{size}");
                assert_eq!(t, tolerance);
                assert_eq!(err.kind(), crate::error::ErrorKind::InvalidInput, "{err:?}");
                assert_eq!(err.entity(), Some(EntityRef::Edge(e)), "{err:?}");
                assert_eq!(
                    err.operation(),
                    "blend::fillet_executive::session::prepare_chamfers_along"
                );
                assert_eq!(
                    err.upstream_status(),
                    Some(crate::error::SM_ERR_INVALID_INPUT)
                );
                FilletSession::new(&mut k, &mut body)
                    .unwrap()
                    .prepare_chamfers_along(&k, &[e], &[good], &[face])
                    .unwrap();
            }
        }
    }

    #[test]
    fn planar_wedge_noise_within_tolerance_keeps_the_constant_offset_anchor() {
        let all = |_: usize| Ok(true);
        let right = 0.5 * crate::math::PI;
        let size = ChamferSize::Distances([0.2, 0.2]);
        let planes = [false, true, true];

        // 2.5e-11 rad plane-normal noise exceeds chain_wedge's machine-epsilon check,
        // but shifts the chamfer offsets by ~5e-12, far below half a 1e-5 body tolerance.
        let noisy = [right, right, right + 2.5e-11];
        assert_eq!(chain_wedge(&noisy, &planes, 0, all).unwrap(), (right, true));
        assert_eq!(
            planar_anchor_within_tolerance(&noisy, &planes, size, 0.5e-5, all).unwrap(),
            Some(right)
        );

        // A genuine angled cut shifts offsets well past tolerance and stays station-wise.
        let slanted = [right, right, right + 0.075];
        assert_eq!(
            chain_wedge(&slanted, &planes, 0, all).unwrap(),
            (right, true)
        );
        assert_eq!(
            planar_anchor_within_tolerance(&slanted, &planes, size, 0.5e-5, all).unwrap(),
            None
        );
    }

    #[test]
    fn unanchored_chain_wedge_variation_triggers_stationwise_past_tolerance() {
        let right = 0.5 * crate::math::PI;
        let size = ChamferSize::Distances([0.2, 0.2]);
        let tol = 0.5e-5;

        // Constant wedge (or tiny fitting noise well below tolerance) stays constant-offset.
        let uniform = [right, right + 1e-8, right];
        assert!(!unanchored_chain_offsets_vary(&uniform, &[0, 1, 2], size, tol).unwrap());

        // Rim crossing from a flat top (90 deg) onto cylindrical rounds (~31.8 deg) varies
        // far past tolerance and triggers station-wise equal-setback solving (#30528).
        let rim = [right, right, 31.79_f64.to_radians()];
        assert!(unanchored_chain_offsets_vary(&rim, &[0, 1, 2], size, tol).unwrap());
    }

    /// #39425: a tangent end is one whether its angle rounds to pi or to the angles below it that
    /// the dot of two opposite unit vectors gives, `acos(-1 + n 2^-53)`; a wedge a thousandth of
    /// a degree open is not one.
    #[test]
    fn a_tangent_end_is_one_however_its_angle_rounds() {
        assert!(faces_tangent(crate::math::PI));
        for n in 1..=8_u32 {
            let w = det::acos(-1.0 + f64::from(n) * 0.5 * f64::EPSILON);
            // such an angle has offsets, 1e7 times the setback
            let size = ChamferSize::Distances([0.346, 0.346]);
            let [r, _] = ChamferDefinition::new(size, w).unwrap().offsets().unwrap();
            assert!(r > 1e6, "{n}: {r}");
            assert!(faces_tangent(w), "{n}: {w}");
        }
        assert!(!faces_tangent(179.999_f64.to_radians()));
        assert!(!faces_tangent(0.5 * crate::math::PI));
    }

    /// A chain's offsets on curves are one decision for all its edges: offsets of 1, 1 + 2^-16
    /// and 1 + 2 * 2^-16 spread 2^-15 = 3.1e-5, past a 2e-5 tolerance, so no edge takes them,
    /// though the middle one is within the tolerance of each of the others (and was taken from
    /// there before); the first two spread 2^-16 = 1.5e-5, so both take them, whichever comes
    /// first. An edge with none keeps the whole chain straight.
    #[test]
    fn a_chain_s_offsets_on_curves_are_one_decision_for_all_its_edges() {
        // 2^-16, exactly
        let step = 1.0 / 65536.0;
        let r = |x: f64| Some([x, x + 1.0]);
        let three = [r(1.0), r(1.0 + step), r(1.0 + 2.0 * step)];
        for turn in 0..3 {
            let mut order = three;
            order.rotate_left(turn);
            assert!(!chain_takes_curved(order, 2e-5), "{order:?}");
        }
        assert!(chain_takes_curved([r(1.0), r(1.0 + step)], 2e-5));
        assert!(chain_takes_curved([r(1.0 + step), r(1.0)], 2e-5));
        assert!(!chain_takes_curved([r(1.0), None], 2e-5));
    }

    /// The section is exact where both faces turn about one axis or slide along one line, from
    /// their kinds: a cylinder r 2 about z with a plane square to it, a cone, a torus or a
    /// sphere about the same axis, or a plane along it at a line edge; not a slanted plane
    /// (an ellipse), a sphere off the axis, a cone at a line edge, or an axis tilted by 1e-3.
    #[test]
    fn the_section_is_exact_where_both_faces_share_a_turn_or_a_slide() {
        let tol = 1e-6;
        let z = Vec3::new(0.0, 0.0, 1.0);
        let origin = Vec3::new(0.0, 0.0, 0.0);
        let cylinder = Symmetry::Axis {
            origin,
            axis: z,
            cylinder: true,
        };
        let about_z = |origin: Point3, cylinder: bool| Symmetry::Axis {
            origin,
            axis: z,
            cylinder,
        };
        let plane = |x: f64, y: f64, z: f64| Symmetry::Plane {
            normal: Vec3::new(x, y, z).unitize().unwrap(),
        };
        // a circle edge r 2 at z 5
        let rim = Vec3::new(2.0, 0.0, 5.0);
        let span = 4.0;
        assert!(exact_section(
            [cylinder, plane(0.0, 0.0, 1.0)],
            rim,
            span,
            tol
        ));
        assert!(exact_section(
            [
                about_z(Vec3::new(0.0, 0.0, -3.0), false),
                plane(0.0, 0.0, -1.0)
            ],
            rim,
            span,
            tol
        ));
        assert!(exact_section(
            [
                cylinder,
                Symmetry::Sphere {
                    centre: Vec3::new(0.0, 0.0, 7.0)
                }
            ],
            rim,
            span,
            tol
        ));
        assert!(exact_section(
            [
                Symmetry::Sphere {
                    centre: Vec3::new(1.0, 1.0, 1.0)
                },
                plane(1.0, 2.0, 3.0)
            ],
            rim,
            span,
            tol
        ));
        assert!(!exact_section(
            [cylinder, plane(0.0, 0.6, 0.8)],
            rim,
            span,
            tol
        ));
        assert!(!exact_section(
            [
                cylinder,
                Symmetry::Sphere {
                    centre: Vec3::new(0.1, 0.0, 7.0)
                }
            ],
            rim,
            span,
            tol
        ));
        let tilted = Symmetry::Axis {
            origin,
            axis: Vec3::new(1e-3, 0.0, 1.0).unitize().unwrap(),
            cylinder: true,
        };
        assert!(!exact_section([cylinder, tilted], rim, span, tol));
        // a line edge along z at x 2, 10 long, on a plane along z (a flat on a shaft)
        let line = Vec3::new(2.0, 0.0, 5.0);
        assert!(exact_section(
            [cylinder, plane(1.0, 0.0, 0.0)],
            line,
            10.0,
            tol
        ));
        assert!(exact_section(
            [plane(0.0, 1.0, 0.0), cylinder],
            line,
            10.0,
            tol
        ));
        assert!(!exact_section(
            [about_z(origin, false), plane(1.0, 0.0, 0.0)],
            line,
            10.0,
            tol
        ));
        assert!(!exact_section(
            [cylinder, plane(1.0, 0.0, 1e-3)],
            line,
            10.0,
            tol
        ));
    }

    /// A cylinder of radius 1 under a cone falling 0.625 out per 1 up: the wedge at the rim is
    /// `w` with `tan(pi - w) = 0.625`. Setbacks 0.25 and 0.00125 have the offsets
    /// `[(d2 - d1 cos w) / sin w, (d1 - d2 cos w) / sin w]`, about `[0.402, 0.474]`, which
    /// move by less than 1 per radian of `w`. So a wedge 1e-12 off (two arcs of one rim
    /// measured apart) keeps them within 5e-7, and the wedge of a cone falling 0.375 per 1
    /// up, 0.2 rad away, does not.
    #[test]
    fn a_rim_s_arcs_share_offsets_only_where_their_wedges_give_the_same() {
        let size = ChamferSize::Distances([0.25, 0.00125]);
        let w = crate::math::PI - det::atan(0.625);
        assert!(offsets_agree(size, w + 1e-12, w, 0.5e-6));
        let other = crate::math::PI - det::atan(0.375);
        assert!(!offsets_agree(size, other, w, 0.5e-6));
        assert!(!offsets_agree(size, w, other, 0.5e-6));
    }

    /// Near `cos(w) = d1 / d2` (`w = pi/3` for `Distances([1, 2])`), `r0(w) = (d2 - d1 cos w)/sin w`
    /// is stationary (`dr0/dw = 0`) while `r1(w) = (d1 - d2 cos w)/sin w` varies linearly with `w`.
    /// `unanchored_chain_offsets_vary` must detect the variation in `r1`, not only `r0`.
    #[test]
    fn unanchored_chain_offsets_vary_checks_second_offset() {
        let size = ChamferSize::Distances([1.0, 2.0]);
        let w1 = crate::math::PI / 3.0 + 0.001;
        let w2 = crate::math::PI / 3.0 + 0.002;
        let [r0_1, r1_1] = ChamferDefinition::new(size, w1).unwrap().offsets().unwrap();
        let [r0_2, r1_2] = ChamferDefinition::new(size, w2).unwrap().offsets().unwrap();
        assert!(r0_1 > 0.0 && r1_1 > 0.0 && r0_2 > 0.0 && r1_2 > 0.0);
        let tol = 1e-5;
        assert!((r0_2 - r0_1).abs() < tol, "r0 should stay within tol");
        assert!(
            (r1_2 - r1_1).abs() > 100.0 * tol,
            "r1 should vary far beyond tol"
        );
        assert!(
            unanchored_chain_offsets_vary(&[w1, w2], &[0, 1], size, tol).unwrap(),
            "variation in second offset must be detected"
        );
    }
}
