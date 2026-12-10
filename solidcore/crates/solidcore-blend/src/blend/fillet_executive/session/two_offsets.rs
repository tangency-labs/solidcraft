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
//! chamfer of equal distances has no wedge for its definition: it is the linear section on the
//! ball of radius the distance (#2793's rig cases). No recursion.

use super::{FilletBody, FilletObject, FilletSession, FilletSurfaceGenerator};
use crate::blend::blend_refusal::{chains_among, setback_below_resolution, BlendRefusal};
use crate::blend::chamfer_section;
use crate::blend::chamfer_side::{narrowest_wedge_station, widest_wedge_bound};
use crate::blend::fillet_executive::p2::FilletParametersAccess;
use crate::blend::fillet_solver::p5::is_knife_edge;
use crate::geom::vector3d::{Point3, Vec3};
use crate::math::det;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};
use crate::surface::surface::SurfaceKind;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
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

/// How many of a chain's edge tolerances the smallest setback keeps at its widest station: a
/// bound that is open, as a refusal's fit size is (`docs/generic-blend.md`, §3.5).
const FOLD_MARGIN: f64 = 1000.0;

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
/// where its faces bend in an exact section ([`exact_section`]) on their curves, with those
/// offsets in the order first size, second ([`crate::blend::chamfer_section`]); and whether it
/// is solved at every station.
#[derive(Clone, Copy)]
struct Prepared {
    straight: ChamferDefinition,
    curved: Option<(ChamferDefinition, [f64; 2])>,
    stationwise: bool,
}

/// How far each face of edges uses `u0`, `u1` bends towards the other face in the section square
/// to the edge at parameter `t` (1/length, [`crate::blend::chamfer_section`]): its normal
/// curvature along the direction into the face, signed towards the other face. `None` where a
/// face has no curvature there (a pole), which leaves the section straight.
fn section_bends(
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
        let convex = p.k1 * c1 * c1 + p.k2 * c2 * c2;
        *slot = -convex * p.normal.dot(toward);
    }
    Ok(Some(bends))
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

/// Whether `e` or any of its causes is a stop or an unported call, which passes through a
/// fallback rather than being taken as one.
fn stops(e: &SolidError) -> bool {
    let mut at = Some(e);
    while let Some(x) = at {
        if x.is_unported_or_cancelled() {
            return true;
        }
        at = x.cause();
    }
    false
}

/// Whether the section across edge `id` (its edge uses `u0`, `u1`) is exact by its faces' kinds
/// ([`exact_section`]): read at the edge's middle, over its span (a closed edge's ends meet, so
/// its middle too). `false` for a face of no plane, cylinder, cone, sphere or torus kind.
fn section_is_exact(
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
    let span = (end - start)
        .length()
        .max((at - start).length())
        .max((end - at).length());
    Ok(exact_section([a, b], at, span, tol))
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

/// Whether edge use `u` bounds a face on a plane.
fn on_plane(b: &crate::Brep, u: EdgeuseId) -> Result<bool> {
    let Some(face) = eu1::face(b, u)? else {
        return Ok(false);
    };
    Ok(crate::topology::face::p2::surface(b, face)?
        .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_))))
}

/// What a chamfer's routing reads of one support (#13710, `prepare_chamfers_kept`): a plane
/// (its normal), a cylinder or cone (its axis), another surface the setback path builds on,
/// or one it does not build on yet (a blend by its definition, whose net and not its
/// definition the proofs would enclose; a surface without NURBS data).
#[derive(Debug, Clone, Copy)]
enum SupportClass {
    Plane(Vec3),
    Coaxial { axis: Vec3, origin: Vec3 },
    Other,
    NotYet,
}

/// The class of edge use `u`'s face's surface.
fn support_class(k: &Kernel, b: &crate::Brep, u: EdgeuseId) -> Result<SupportClass> {
    use crate::surface::implicit::{AnalyticSupport, Implicit};
    let Some(face) = eu1::face(b, u)? else {
        return Ok(SupportClass::NotYet);
    };
    let Some(s) = crate::topology::face::p2::surface(b, face)? else {
        return Ok(SupportClass::NotYet);
    };
    // a surface the setback path cannot read as a B-spline (none, or a conversion that
    // fails) is one it does not build on yet; a stop or an unported call passes
    let spline = match crate::blend::fillet_section::station::as_b_spline(k, s) {
        Ok(spline) => spline,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => None,
    };
    if matches!(s.kind(), SurfaceKind::ProceduralBlend(_)) || spline.is_none() {
        return Ok(SupportClass::NotYet);
    }
    Ok(match AnalyticSupport::of(s).map(|a| a.implicit()) {
        Some(Implicit::Plane { normal, .. }) => SupportClass::Plane(normal),
        Some(Implicit::Cone { origin, axis, .. }) => SupportClass::Coaxial { axis, origin },
        _ => SupportClass::Other,
    })
}

/// Whether edge `id` (its blendable edge use and that one's radial, `uses`) ends, at a vertex
/// no other edge of `edges` reaches, at a degenerate corner (#13710): the corner code's
/// `check_nx1_degeneracy` there, for the edge use of `uses` that starts at the vertex. A
/// closed edge has no end.
///
/// # Errors
///
/// Those of the topology queries and of `check_nx1_degeneracy`.
fn ends_at_degenerate_corner(
    k: &Kernel,
    b: &mut crate::Brep,
    id: EdgeId,
    uses: [EdgeuseId; 2],
    edges: &[EdgeId],
) -> Result<bool> {
    if edge::is_closed(b, id)? {
        return Ok(false);
    }
    for vertex in edge::vertices(b, id, None)?.into_iter().flatten() {
        let mut shared = false;
        for &other in edges {
            if other != id && edge::vertices(b, other, None)?.contains(&Some(vertex)) {
                shared = true;
            }
        }
        if shared {
            continue;
        }
        for u in uses {
            let starts = match eu1::vertexuse(b, u)? {
                Some(vu) => b.vertexuse(vu)?.vertex == Some(vertex),
                None => false,
            };
            if starts && crate::blend::fillet_corner::p1::check_nx1_degeneracy(k, b, vertex, u)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether an edge between supports of classes `a` and `b` is in setbacks' exact class:
/// each support's section by the plane square to the edge a straight line through the edge
/// point, at one wedge all along, where one pair of offsets of a ball meets the supports at
/// the setbacks (`(d_2 - d_1 cos w) / sin w` and `(d_1 - d_2 cos w) / sin w`): two planes; a
/// plane square to a cylinder's or cone's axis (the edge a parallel circle, the station planes
/// its meridian planes, the sections the plane's radius and the ruling); two cylinders or
/// cones on one axis. `tol` is the sine of the angle two directions are parallel within.
fn exact_class(a: SupportClass, b: SupportClass, tol: f64) -> bool {
    use SupportClass as C;
    let parallel = |x: Vec3, y: Vec3| x.cross(y).length() <= tol;
    match (a, b) {
        (C::Plane(_), C::Plane(_)) => true,
        (C::Plane(n), C::Coaxial { axis, .. }) | (C::Coaxial { axis, .. }, C::Plane(n)) => {
            parallel(n, axis)
        }
        (
            C::Coaxial {
                axis: a1,
                origin: o1,
            },
            C::Coaxial {
                axis: a2,
                origin: o2,
            },
        ) => {
            let apart = o2 - o1;
            parallel(a1, a2) && apart.cross(a1).length() <= tol * (1.0 + apart.length())
        }
        _ => false,
    }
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

/// The wedge between the faces of edge uses `u0`, `u1` at parameter `t` of their edge.
fn wedge_at(k: &Kernel, b: &mut crate::Brep, u0: EdgeuseId, u1: EdgeuseId, t: f64) -> Result<f64> {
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

/// Whether a setback foot near `near` at setback `d` from the edge's jet `jet` lies on face
/// `face` of `b` as the trace finds it there: the foot solved on the face's own surface
/// (`setback_foot`, from `near` dropped on it) converging with its parameters inside the face
/// by the face's own containment test: the deferred Join's test of a foot on the face beyond
/// its own.
pub(crate) fn setback_foot_on(
    k: &Kernel,
    b: &mut crate::Brep,
    face: crate::topology::FaceId,
    near: Point3,
    jet: &crate::blend::fillet_section::setback_station::EdgeJet,
    d: f64,
    tol: f64,
) -> Result<bool> {
    use crate::intersect::point_class::{PointClassType, PointClassification};
    use crate::query::face::p2::{point_classify, PointClassifyOptions};
    let Some(surface) = b.face(face)?.surface.clone() else {
        return Ok(false);
    };
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let found = crate::blend::fillet_custom_solver::surface_global_point_solve(
        k,
        &surface,
        None,
        &domain,
        near,
        crate::math::EFF_ZERO_SQ,
    )?;
    let Some(&start) = found.first() else {
        return Ok(false);
    };
    let Some(foot) =
        crate::blend::fillet_section::setback_station::setback_foot(k, &surface, jet, d, start)?
    else {
        return Ok(false);
    };
    let mut pc = PointClassification::new(tol);
    point_classify(
        k,
        b,
        face,
        foot.uv,
        &mut pc,
        PointClassifyOptions::default(),
    )?;
    Ok(pc.point_class() == PointClassType::Face)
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
        self.prepare_two_offsets(k, edges, first, second, generators, &[])
    }

    fn prepare_two_offsets(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        first: &[f64],
        second: &[f64],
        generators: &[FilletSurfaceGenerator],
        chamfers: &[Option<ChamferDefinition>],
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
        for (index, &id) in edges.iter().enumerate() {
            let edgeuse = self.blendable_edgeuse(k, id)?;
            let approx_tol = 4.0 * edge::tolerance(self.target(), id)?;
            let chamfer = if chamfers.is_empty() {
                None
            } else {
                value(OP, chamfers, index)?
            };
            let r1 = value(OP, first, index)?;
            let angle = 20.0 * (crate::math::PI / 180.0);
            let solver = if let Some(c) = chamfer.filter(ChamferDefinition::is_setbacks) {
                // a chamfer of setbacks held at every station (#13710): its own solver, its
                // setbacks along this edge use's face and its radial's
                self.new_setback_solver(k, edgeuse, c.setbacks(), approx_tol, angle, TANGENCY)?
            } else if chamfer
                .and_then(ChamferDefinition::constant_setback)
                .is_some()
            {
                // The constant-distance solver seeds a radius of chord / sqrt(2).
                // Use the radius from this edge's reference wedge as the seed.
                self.new_constant_distance_solver(
                    k,
                    edgeuse,
                    r1 * std::f64::consts::SQRT_2,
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
                self.prepare_closed_chamfer_supports(k, id, solver)?;
            }
            self.load_solver(k, solver)?;
            let generator = match shared {
                Some(generator) => generator,
                None => self.add_surface_generator(value(OP, generators, index)?)?,
            };
            self.set_solver_generator(solver, generator)?;
            if value(OP, generators, index)? == FilletSurfaceGenerator::Conic {
                self.check_conic_room(k, id, solver, r1)?;
            }
        }
        self.executive.initialized = true;
        Ok(())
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
    /// than a knife edge chamfered at equal distances, which is the chord between the contacts
    /// of the ball of radius the distance), sizes or setbacks that are not finite and
    /// positive, or normal offsets that overflow;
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
        self.prepare_chamfers_kept(k, edges, sizes, along, &[])
    }

    /// The chamfer chains of two distances [`Self::prepare_chamfers_kept`] routed through
    /// setbacks (#13710), each its edges: what the caller builds as today's offsets instead,
    /// chain by chain, where the setback path refuses.
    #[must_use]
    pub fn setbacks_routed(&self) -> &[Vec<EdgeId>] {
        &self.objects.setbacks_routed
    }

    /// The chamfer chains of two distances [`Self::prepare_chamfers_kept`] kept as today's
    /// offsets up front (#13710), each by one of its edges, with why: for the caller's warning.
    #[must_use]
    pub fn setbacks_kept(
        &self,
    ) -> &[(
        EdgeId,
        crate::surface::procedural_blend::chamfer::SetbacksKept,
    )] {
        &self.objects.setbacks_kept
    }

    /// [`Self::prepare_chamfers_along`], each chain of two distances routed (#13710): a chamfer
    /// of setbacks held at every station ([`ChamferDefinition::of_setbacks`]), the one
    /// definition, unless
    /// - every edge of it is in setbacks' exact class (two planes, a plane square to a
    ///   cylinder's or cone's axis, two coaxial cylinders or cones: [`exact_class`]), where
    ///   today's offsets are the setbacks exactly and stay;
    /// - a support of it is one the setback path does not build on yet (a blend by its
    ///   definition, a surface without NURBS data), where today's chamfer stays;
    /// - one of its edges is in `kept`: a chain whose setbacks were proved to cross
    ///   (`NoRoom(SetbacksCross)`), which the caller builds as today's offsets instead,
    ///   saying so;
    /// - or it ends at a degenerate corner (`check_nx1_degeneracy`), where a chamfer runs
    ///   out and setbacks do not: kept, noted in [`Self::setbacks_kept`].
    ///
    /// A chain is the edges of one tangent chain and one size, as today's chamfer measures
    /// them. A distance and an angle, a chord and a knife edge stay today's. A routed edge's
    /// entry in the returned offsets is its setbacks `[support 1, support 2]` (it has no
    /// offsets).
    ///
    /// # Errors
    ///
    /// Those of [`Self::prepare_chamfers_along`].
    pub fn prepare_chamfers_kept(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        sizes: &[ChamferSize],
        along: &[crate::topology::FaceId],
        kept: &[EdgeId],
    ) -> Result<Vec<[f64; 2]>> {
        self.prepare_sized_offsets(k, edges, sizes, along, kept, FilletSurfaceGenerator::Linear)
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
        self.prepare_sized_offsets(k, edges, sizes, along, &[], FilletSurfaceGenerator::Conic)
            .map(|_| ())
    }

    fn prepare_sized_offsets(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        sizes: &[ChamferSize],
        along: &[crate::topology::FaceId],
        kept: &[EdgeId],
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
        let mut classes = Vec::new();
        let mut uses = Vec::new();
        let knife_tol = k.tolerances.ang_tol_deg * (crate::math::PI / 180.0);
        for &id in edges {
            let u0 = self.blendable_edgeuse(k, id)?;
            let target: &mut crate::Brep = &mut *self.objects.target;
            let u1 =
                eu1::radial(target, u0)?.ok_or_else(|| defect(OP_ALONG, RADIAL_OF_BLENDABLE))?;
            uses.push([u0, u1]);
            // a knife edge has no wedge: none to measure, and none its chain could take
            let is_knife = is_knife_edge(k, target, id, knife_tol)?;
            knife.push(is_knife);
            // (#13710) only a candidate for setbacks is classed: two distances, not a conic
            // and not a knife edge
            let index = classes.len();
            let candidate = !conic
                && !is_knife
                && matches!(value(OP_ALONG, sizes, index)?, ChamferSize::Distances(_));
            classes.push(if candidate {
                [support_class(k, target, u0)?, support_class(k, target, u1)?]
            } else {
                [SupportClass::NotYet; 2]
            });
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
        // each edge's kind (#13710): its tangent chain routed as a whole, whatever its sizes,
        // so that setbacks and offsets never meet at one of its smooth Joins: routed where
        // every edge of it is two distances and no knife edge, and not every edge is in
        // setbacks' exact class
        let parallel_tol = det::sin(knife_tol);
        let mut routed = Vec::new();
        for index in 0..edges.len() {
            let knife_at = |i: usize| knife.get(i).copied().unwrap_or(true);
            let mut all_exact = true;
            // a conic is a fillet's section on the offsets' rails, never a chamfer of setbacks
            let mut route = !conic;
            for other in 0..edges.len() {
                if chains.get(index) != chains.get(other) {
                    continue;
                }
                if knife_at(other)
                    || !matches!(value(OP_ALONG, sizes, other)?, ChamferSize::Distances(_))
                {
                    route = false;
                    continue;
                }
                let [a, b] = classes
                    .get(other)
                    .copied()
                    .ok_or_else(|| defect(OP_ALONG, ONE_PER_EDGE))?;
                let id = edges
                    .get(other)
                    .copied()
                    .ok_or_else(|| defect(OP_ALONG, ONE_PER_EDGE))?;
                if matches!(a, SupportClass::NotYet)
                    || matches!(b, SupportClass::NotYet)
                    || kept.contains(&id)
                {
                    route = false;
                }
                all_exact &= exact_class(a, b, parallel_tol);
            }
            routed.push(route && !all_exact);
        }
        // the routed chains, each its edges, for the caller's retry as offsets: recorded now,
        // before anything below can refuse (a degenerate corner's test, the setback solvers'
        // set-up), so that such a refusal is retried as offsets too; replaced by the chains
        // still routed once the degenerate ones are kept
        let routed_chains = |routed: &[bool]| -> Vec<Vec<EdgeId>> {
            let mut grouped: Vec<(Option<usize>, Vec<EdgeId>)> = Vec::new();
            for (index, &id) in edges.iter().enumerate() {
                if !routed.get(index).copied().unwrap_or(false) {
                    continue;
                }
                let key = chains.get(index).copied();
                match grouped.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, members)) => members.push(id),
                    None => grouped.push((key, vec![id])),
                }
            }
            grouped.into_iter().map(|(_, members)| members).collect()
        };
        let recorded = self.objects.setbacks_routed.len();
        self.objects.setbacks_routed.extend(routed_chains(&routed));
        // (#13710) a chain ending at a degenerate corner (`check_nx1_degeneracy`: its side
        // faces' normals parallel at the vertex, where the chamfer runs out and its rails
        // meet) stays today's offsets: setbacks held at every station do not run out there
        // (their feet stay 2 d apart at the vertex). Kept with why, for the caller's warning.
        let mut degenerate_chains = Vec::new();
        let mut kept_here = Vec::new();
        for index in 0..edges.len() {
            if !routed.get(index).copied().unwrap_or(false) {
                continue;
            }
            let (Some(&id), Some(&pair)) = (edges.get(index), uses.get(index)) else {
                return Err(defect(OP_ALONG, ONE_PER_EDGE));
            };
            if ends_at_degenerate_corner(k, target, id, pair, edges)? {
                degenerate_chains.push(chains.get(index).copied());
                kept_here.push((
                    id,
                    crate::surface::procedural_blend::chamfer::SetbacksKept::DegenerateEnd,
                ));
            }
        }
        for index in 0..edges.len() {
            if degenerate_chains.contains(&chains.get(index).copied()) {
                if let Some(r) = routed.get_mut(index) {
                    *r = false;
                }
            }
        }
        self.objects.setbacks_routed.truncate(recorded);
        self.objects.setbacks_routed.extend(routed_chains(&routed));
        self.objects.setbacks_kept.extend(kept_here);
        // (#13710, #25592) a candidate chain whose every edge's section is exact by its faces'
        // kinds (`section_is_exact`), none between planes, may be one the exact section's
        // offsets take (`chain_takes_curved`), with the feet at the same distances in closed
        // form: then it is not routed, decided below from the very offsets that build it. Its
        // offsets are solved at its edges' middle wedges, as a routed chain's are kept: on an
        // exact section the wedge is the same all along the edge, so there is no narrower one
        // to find and no wider one to unfold to, and the measurement that a routed chain skips
        // cannot refuse it. Every other routed chain has no wedge at all (`wedge_free`).
        let mut exact_kind = Vec::with_capacity(edges.len());
        for index in 0..edges.len() {
            let (Some(&id), Some(&[u0, u1])) = (edges.get(index), uses.get(index)) else {
                return Err(defect(OP_ALONG, ONE_PER_EDGE));
            };
            let exact = routed.get(index).copied().unwrap_or(false)
                && !between_planes.get(index).copied().unwrap_or(true)
                && match section_is_exact(k, target, id, u0, u1) {
                    Ok(exact) => exact,
                    Err(e) if stops(&e) => return Err(e),
                    // a section not read stays routed: no new refusal
                    Err(_) => false,
                };
            exact_kind.push(exact);
        }
        let wedge_free: Vec<bool> = (0..edges.len())
            .map(|index| {
                routed.get(index).copied().unwrap_or(false)
                    && !(0..edges.len())
                        .filter(|&other| chains.get(other) == chains.get(index))
                        .all(|other| exact_kind.get(other).copied().unwrap_or(false))
            })
            .collect();
        // an edge of a closed chain with no planar edge of its size is measured where its
        // wedge is narrowest, not at its middle, which its vertices place (#25530); an open
        // chain keeps its middles, as before (its narrowest is a separate change)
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
            // (#13710) a routed edge holds its setbacks at every station: it has no wedge
            if anchored
                || !closed
                || knife.get(index).copied().unwrap_or(false)
                || routed.get(index).copied().unwrap_or(false)
            {
                continue;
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
        // each edge's wedge: its chain's, past where unequal sizes fold (`unfolded_wedge`)
        let mut measured = Vec::new();
        let mut widest: Vec<Option<f64>> = vec![None; edges.len()];
        for index in 0..edges.len() {
            if knife.get(index).copied().unwrap_or(false) {
                measured.push((0.0, false));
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
            // (a routed chain holds its setbacks at every station: no wedge to move up)
            let routed_here = routed.get(index).copied().unwrap_or(false);
            if let (false, false, Ok([d1, d2])) =
                (routed_here, on_chain.iter().any(planes), setbacks)
            {
                if d1 != d2 {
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
            // setback. Between these anchors a curved edge solves the offset at each station
            // so it meets the planar rails at their common wedge, even on a shifted side seam.
            let stationwise = conflicting_planes
                && uniform
                && matches!(size, ChamferSize::Distances([a, b]) if a == b);
            measured.push((wedge, stationwise));
        }
        // each edge's chamfers (`None` for a knife)
        let mut built: Vec<Option<Prepared>> = Vec::new();
        // each candidate edge's chamfer of setbacks, for where its chain stays routed
        let mut setbacks_of: Vec<Option<ChamferDefinition>> = vec![None; edges.len()];
        let mut knife_sizes: Vec<Option<f64>> = Vec::new();
        let mut knives = Vec::new();
        for (index, &id) in edges.iter().enumerate() {
            let u0 = self.blendable_edgeuse(k, id)?;
            let target: &crate::Brep = &*self.objects.target;
            let u1 =
                eu1::radial(target, u0)?.ok_or_else(|| defect(OP_ALONG, RADIAL_OF_BLENDABLE))?;
            // the support the first size is along: 1 unless `along` names support 2
            let on_second = match value(OP_ALONG, along, index)? {
                Along::Support { second } => second,
                Along::Face(face) => {
                    let face_of = |u| -> Result<Option<crate::topology::FaceId>> {
                        Ok(match eu1::faceuse(target, u)? {
                            Some(fu) => target.faceuse(fu)?.face,
                            None => None,
                        })
                    };
                    if face_of(u0)? == Some(face) {
                        false
                    } else if face_of(u1)? == Some(face) {
                        true
                    } else {
                        return Err(SolidError::blend_at(
                            OP_ALONG,
                            crate::error::blend::BlendFailure::ChamferFaceNotOfEdge,
                            EntityRef::Edge(id),
                        ));
                    }
                }
            };
            let size = value(OP_ALONG, sizes, index)?;
            // a knife edge has no wedge: equal distances are the chord between the contacts of
            // the ball of that radius, kept as the linear section on those offsets; other
            // sizes have no such chord
            if knife.get(index).copied().unwrap_or(false) {
                let ChamferSize::Distances([d, d2]) = value(OP_ALONG, sizes, index)? else {
                    return Err(size_invalid(id));
                };
                if conic || !(d == d2 && d.is_finite() && d > 0.0) {
                    return Err(size_invalid(id));
                }
                setback_below_resolution(OP_ALONG, id, [d, d2], self.objects.target.tolerance())?;
                built.push(None);
                knife_sizes.push(Some(d));
                knives.push(id);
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
            if routed.get(index).copied().unwrap_or(false) {
                // a chamfer of setbacks: the distances as asked, swapped onto the supports
                let d = if on_second { [b, a] } else { [a, b] };
                let setbacks = ChamferDefinition::of_setbacks(ChamferSize::Distances(d))?;
                if let Some(slot) = setbacks_of.get_mut(index) {
                    *slot = Some(setbacks);
                }
                if wedge_free.get(index).copied().unwrap_or(false) {
                    built.push(Some(Prepared {
                        straight: setbacks,
                        curved: None,
                        stationwise: false,
                    }));
                    knife_sizes.push(None);
                    continue;
                }
            }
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
            let candidate = routed.get(index).copied().unwrap_or(false);
            let curved = (|| -> Result<Option<(ChamferDefinition, [f64; 2])>> {
                let own = wedges.get(index).copied().unwrap_or(f64::NAN);
                let middle = self.objects.target.edge(id)?.interval.evaluate(0.5);
                let target: &mut crate::Brep = &mut *self.objects.target;
                // A face that bends in the section: the sizes are measured along its curve, not
                // on the straight section the planar offsets read, where that section is exactly
                // a circle or a line on each face and the same all along the edge
                // (`exact_section`, from the faces' kinds), and the edge is measured at its own
                // wedge. Elsewhere (a face of another kind, a section that is no circle or that
                // varies along the edge, an edge measured at its chain's wedge) the sizes are
                // read on the straight section at the measured wedge, as before.
                let exact = (own - wedge).abs() <= 1e-5 && section_is_exact(k, target, id, u0, u1)?;
                let bends = if exact {
                    section_bends(k, target, u0, u1, middle)?
                } else {
                    None
                };
                Ok(match bends {
                    Some(bends) if bends.iter().any(|x| x.abs() > chamfer_section::STRAIGHT) => {
                        let bends = if on_second {
                            [bends[1], bends[0]]
                        } else {
                            bends
                        };
                        // No chamfer of these sizes on the exact section (the angle's line
                        // misses the other face, the distances fold on the faces' curves, the
                        // chord does not fit, the offsets' setbacks on the straight section
                        // fold at this wedge), so the size is measured on the straight section,
                        // as on main: the exact section never refuses a chamfer the straight
                        // section builds.
                        match chamfer_section::offsets(wedge, bends, size)? {
                            chamfer_section::Section::Fits(along_first) => {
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
                            chamfer_section::Section::NoChamfer(_) => None,
                        }
                    }
                    _ => None,
                })
            })();
            // (#13710) a routed candidate whose exact section is not read stays routed: no
            // new refusal where its setbacks built
            let curved = match curved {
                Ok(curved) => curved,
                Err(e) if candidate && !stops(&e) => None,
                Err(e) => return Err(e),
            };
            built.push(Some(Prepared {
                straight: chamfer,
                curved,
                stationwise,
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
        // (#13710) a candidate chain the exact section's offsets take is not routed: they put
        // its feet at the asked distances in closed form; the rest stay routed
        let takes_curved: Vec<bool> = (0..edges.len())
            .map(|index| {
                chain_takes_curved(
                    (0..edges.len())
                        .filter(|&other| chains.get(other) == chains.get(index))
                        .map(curved_offsets),
                    chain_tol,
                )
            })
            .collect();
        for (r, &takes) in routed.iter_mut().zip(&takes_curved) {
            *r &= !takes;
        }
        self.objects.setbacks_routed.truncate(recorded);
        self.objects.setbacks_routed.extend(routed_chains(&routed));
        let mut chamfers = Vec::new();
        let mut first = Vec::new();
        let mut second = Vec::new();
        for (index, &id) in edges.iter().enumerate() {
            let entry = built
                .get(index)
                .copied()
                .ok_or_else(|| defect(OP_ALONG, ONE_PER_EDGE))?;
            let Some(Prepared {
                straight,
                curved,
                stationwise,
            }) = entry
            else {
                let d = knife_sizes
                    .get(index)
                    .copied()
                    .flatten()
                    .ok_or_else(|| defect(OP_ALONG, "a knife edge's size was kept"))?;
                first.push(d);
                second.push(d);
                chamfers.push(None);
                continue;
            };
            // (#13710) a routed edge's chamfer of setbacks: its distances as they are, held at
            // every station; it has no offsets
            if routed.get(index).copied().unwrap_or(false) {
                let setbacks = setbacks_of
                    .get(index)
                    .copied()
                    .flatten()
                    .ok_or_else(|| defect(OP_ALONG, "a routed edge's setbacks were kept"))?;
                let [d1, d2] = setbacks.setbacks();
                first.push(d1);
                second.push(d2);
                chamfers.push(Some(setbacks));
                continue;
            }
            let whole_chain = takes_curved.get(index).copied().unwrap_or(false);
            let chamfer = match curved {
                Some((c, _)) if whole_chain => c,
                _ => straight,
            };
            let [r1, r2] = chamfer.offsets().map_err(|_| size_invalid(id))?;
            if conic && (r1 <= 0.0 || r2 <= 0.0) {
                return Err(SolidError::Unsupported {
                    operation: "two-distance fillet",
                    reason: "these setbacks put the offset intersection outside the faces' wedge",
                });
            }
            first.push(r1);
            second.push(r2);
            chamfers.push(Some(if stationwise {
                chamfer.at_every_station()?
            } else {
                chamfer
            }));
        }
        let offsets: Vec<[f64; 2]> = first.iter().zip(&second).map(|(&a, &b)| [a, b]).collect();
        self.prepare_two_offsets(k, edges, &first, &second, &[generator], &chamfers)?;
        self.objects.knife_chamfers.extend(knives);
        Ok(offsets)
    }
}

impl FilletSession<'_> {
    /// Test-only, not upstream (#13710): chamfers of setbacks held at every station on
    /// `edges`, `distances[i]` the setbacks of edge i, the first along `along[i]` (one of the
    /// edge's faces) and the second along its other face. Nothing routes a command's chamfer
    /// to a chamfer of setbacks yet; this requests one through the executive as
    /// [`Self::prepare_chamfers_along`] requests today's, without its wedges, chains, run-ons
    /// or knife edges.
    #[cfg(test)]
    pub(crate) fn prepare_setback_chamfers(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        distances: &[[f64; 2]],
        along: &[crate::topology::FaceId],
    ) -> Result<()> {
        let mut first = Vec::new();
        let mut second = Vec::new();
        let mut chamfers = Vec::new();
        for (index, &id) in edges.iter().enumerate() {
            let u0 = self.blendable_edgeuse(k, id)?;
            let target: &crate::Brep = &*self.objects.target;
            let face0 = match eu1::faceuse(target, u0)? {
                Some(fu) => target.faceuse(fu)?.face,
                None => None,
            };
            let [a, b] = value(OP_ALONG, distances, index)?;
            let [d1, d2] = if face0 == Some(value(OP_ALONG, along, index)?) {
                [a, b]
            } else {
                [b, a]
            };
            first.push(d1);
            second.push(d2);
            chamfers.push(Some(ChamferDefinition::of_setbacks(
                ChamferSize::Distances([d1, d2]),
            )?));
        }
        self.prepare_two_offsets(
            k,
            edges,
            &first,
            &second,
            &[FilletSurfaceGenerator::Linear],
            &chamfers,
        )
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

    /// Chamfers of setbacks held at every station (#13710), through their solver's trace.
    mod setbacks {
        use super::*;
        use crate::geom::extent3d::Extent3d;
        use crate::math::{Point3, Vec3, PI};
        use crate::surface::surface::SurfaceKind;
        use crate::topology::{Brep, FaceId};

        /// Every fix on, as ops runs.
        fn fixed_kernel() -> Kernel {
            let mut k = Kernel::default();
            for &name in crate::kernel::UpstreamFixes::NAMES {
                *k.fixes.flag_mut(name).unwrap() = true;
            }
            k
        }

        fn face_box(k: &Kernel, b: &Brep, f: FaceId) -> Extent3d {
            crate::query::api_queries::face_bounding_box(k, b, f, true).unwrap()
        }

        /// The faces of `b` whose tight boxes `keep` takes.
        fn face_holding(k: &Kernel, b: &Brep, keep: impl Fn(&Extent3d) -> bool) -> Vec<FaceId> {
            crate::topology::brep::p1::faces(b, None)
                .unwrap()
                .into_iter()
                .filter(|&f| keep(&face_box(k, b, f)))
                .collect()
        }

        /// `edges` of `body` chamfered by setbacks held at every station, `distances[i]` the first
        /// along `along[i]`: the session's result, every corner bevelled.
        fn chamfer_setbacks(
            k: &mut Kernel,
            body: &mut Brep,
            edges: &[EdgeId],
            distances: &[[f64; 2]],
            along: &[FaceId],
        ) -> Result<()> {
            let mut s = FilletSession::new(k, body)?;
            s.prepare_setback_chamfers(k, edges, distances, along)?;
            s.create_corners(k, None)?;
            for corner in s.fillet_corners()? {
                s.set_corner_bevel(corner, true)?;
            }
            s.do_filleting(k, None)
        }

        /// The faces of `b` that are chamfers of setbacks by their definition, each with its
        /// certified bound (re-certified).
        fn setback_faces(k: &Kernel, b: &Brep) -> Vec<(FaceId, f64)> {
            let mut out = Vec::new();
            for f in crate::topology::brep::p1::faces(b, None).unwrap() {
                let Some(surface) = b.face(f).unwrap().surface.as_ref() else {
                    continue;
                };
                if let SurfaceKind::ProceduralBlend(pb) = surface.kind() {
                    if pb.definition().chamfer.is_some_and(|c| c.is_setbacks()) {
                        out.push((f, pb.recertify(k).unwrap()));
                    }
                }
            }
            out
        }

        /// `b` is a closed manifold solid.
        fn closed(b: &Brep) -> bool {
            crate::topology::brep::p2::is_manifold_solid(b).unwrap()
        }

        fn volume(k: &Kernel, b: &mut Brep) -> f64 {
            crate::mass::integrator::properties::brep_volume_default(k, b, 1e-9).unwrap()
        }

        /// Points along the interior of edge `e` (fractions 0.1 to 0.9 of its interval).
        fn along_edge(k: &Kernel, b: &Brep, e: EdgeId) -> Vec<Point3> {
            let ivl = edge::interval(b, e).unwrap();
            let curve = edge::curve(b, e).unwrap().unwrap();
            (1..10)
                .map(|i| {
                    curve
                        .evaluate_point(k, ivl.evaluate(f64::from(i) / 10.0))
                        .unwrap()
                })
                .collect()
        }

        /// The point of `curves` nearest `p`, and the unit tangent there.
        fn nearest_on(
            k: &Kernel,
            curves: &[crate::curve::curve::Curve],
            p: Point3,
        ) -> (Point3, Vec3) {
            use crate::curve::curve::p1::GlobalPointSolveOptions;
            use crate::geom::global_solver::{SolutionRequested, SolverOperation};
            let mut best: Option<(f64, Point3, Vec3)> = None;
            for c in curves {
                let ivl = c.natural_interval();
                let sols = c
                    .global_point_solve(
                        k,
                        &ivl,
                        SolverOperation::Minimize,
                        p,
                        1e-12,
                        SolutionRequested::All,
                        &GlobalPointSolveOptions::<crate::topology::ObjectHandle>::default(),
                    )
                    .unwrap();
                for sol in sols.as_slice() {
                    let t = sol.start.param(0).unwrap();
                    let pv = c.evaluate(k, t, 1, true, true).unwrap();
                    let d = pv[0].distance(p);
                    if best.is_none_or(|(bd, ..)| d < bd) {
                        best = Some((d, pv[0], pv[1].unitize().unwrap()));
                    }
                }
            }
            let (_, c, t) = best.unwrap();
            (c, t)
        }

        /// The top rim of half a cylinder of radius 10 and height 20 (from 0 to 180 degrees about
        /// its axis, an open arc between the flat face's corners) chamfered by setbacks 1 along
        /// the top and 0.5 down the wall, through the setback solver's trace: in closed form the
        /// chamfer is the cone between the arcs of radius 9 at z = 20 and radius 10 at z = 19.5,
        /// its rails those arcs (each foot a straight 1 or 0.5 from the rim, square to it), its
        /// ends on the flat face (a plane through the axis, the station planes' own there), and
        /// the solid loses the triangle of legs 1 and 0.5 turned half a turn about the axis, `pi
        /// (10 - 1/3) (1/2)(1)(0.5)` (Pappus: the triangle's centroid at radius 10 - 1/3).
        #[test]
        fn a_half_cylinder_rim_chamfered_by_setbacks_is_the_closed_form_cone() {
            let (r, h, d) = (10.0, 20.0, [1.0, 0.5]);
            let mut k = fixed_kernel();
            let mut b = crate::primitive::api_primitives::create_partial_cylinder(
                &mut k,
                Point3::new(0.0, 0.0, 0.0),
                r,
                h,
                0.0,
                180.0,
            )
            .unwrap();
            assert!(closed(&b));
            let v0 = volume(&k, &mut b);
            let flat = face_holding(&k, &b, |bx| {
                bx.min().y.abs() < 1e-6 && bx.max().y.abs() < 1e-6
            });
            // (the half turn's cut: two coplanar faces in y = 0, from the axis to either end
            // of the rim)
            assert_eq!(flat.len(), 2);
            let rim: Vec<EdgeId> = crate::topology::brep::p1::edges(&b, None)
                .unwrap()
                .into_iter()
                .filter(|&e| {
                    along_edge(&k, &b, e)
                        .iter()
                        .all(|p| (p.z - h).abs() < 1e-9 && p.y > 1e-6)
                })
                .collect();
            assert_eq!(rim.len(), 1, "{rim:?}");
            let top = face_holding(&k, &b, |bx| {
                (bx.min().z - h).abs() < 1e-9 && (bx.max().z - h).abs() < 1e-9
            });
            assert_eq!(top.len(), 1);
            chamfer_setbacks(&mut k, &mut b, &rim, &[d], &top).unwrap();
            assert!(closed(&b));
            // (the flat faces as the chamfered body numbers them)
            let flat = face_holding(&k, &b, |bx| {
                bx.min().y.abs() < 1e-6 && bx.max().y.abs() < 1e-6
            });
            assert_eq!(flat.len(), 2);
            let faces = setback_faces(&k, &b);
            assert_eq!(faces.len(), 1, "one chamfer of setbacks");
            let (chamfer, bound) = faces[0];
            let mut rails = 0;
            for e in crate::topology::face::p4::edges(&b, chamfer, None, false, None).unwrap() {
                // (its ends lie on the flat faces)
                if edge::faces(&b, e, None)
                    .unwrap()
                    .iter()
                    .any(|f| flat.contains(f))
                {
                    continue;
                }
                let tol = edge::tolerance(&b, e).unwrap() + bound + 1e-9;
                for p in along_edge(&k, &b, e) {
                    let radius = (p.x * p.x + p.y * p.y).sqrt();
                    if (p.z - h).abs() < 1e-3 {
                        assert!((radius - (r - d[0])).abs() <= tol, "top rail {p:?}");
                    } else {
                        assert!(
                            (radius - r).abs() <= tol && (p.z - (h - d[1])).abs() <= tol,
                            "wall rail {p:?}"
                        );
                    }
                    rails += 1;
                }
            }
            assert!(rails >= 18, "{rails}");
            // the chord at the half turn's middle (theta = 90 degrees) runs from (r, z) =
            // (9, 20) to (10, 19.5), on the line r = 9 + 2 (20 - z): its midpoint (0, 9.5,
            // 19.75) lies on the chamfer, so the surface's nearest point to it is within the
            // bound, and on that line, the residual in r within sqrt(5) times the bound (the
            // line's normal in (r, z) is (1, 2) / sqrt(5))
            let mid = Point3::new(0.0, 9.5, 19.75);
            let surface = b.face(chamfer).unwrap().surface.clone().unwrap();
            let domain = surface.natural_uv_domain_with_nurb(&k).unwrap();
            let dropped = surface
                .drop_point::<crate::surface::surface::p4::NoObject>(
                    &k,
                    mid,
                    &domain,
                    &crate::surface::surface::p5::DropPointOptions::default(),
                )
                .unwrap();
            assert!(dropped.success);
            let on = surface.evaluate_point(&k, dropped.result_uv).unwrap();
            assert!(
                on.distance(mid) <= bound + 1e-9,
                "{on:?} off the chord's middle"
            );
            let radius = (on.x * on.x + on.y * on.y).sqrt();
            assert!(
                (radius - (r - d[0] + 2.0 * (h - on.z))).abs() <= 5.0_f64.sqrt() * bound + 1e-9,
                "{on:?} off the cone's ruling"
            );
            let removed = PI * (r - d[0] / 3.0) * 0.5 * d[0] * d[1];
            let cone_area = PI * (r - 0.5 * d[0]) * (d[0] * d[0] + d[1] * d[1]).sqrt();
            let v = volume(&k, &mut b);
            assert!(
                (v - (v0 - removed)).abs() <= bound * cone_area + 1e-8 * v0,
                "{v} vs {} (bound {bound})",
                v0 - removed
            );
        }

        /// The model: half a ball of radius `r`, the half y >= 0 (`create_partial_sphere` from 0
        /// to 180 degrees about the z axis, so it is the solid of revolution of its meridian
        /// region turned half a turn, and the plane y = 0 through the axis is its flat), cut by
        /// the plane z = `z0` with the part z <= `z0` kept, its rim the half circle of radius
        /// r0 = sqrt(r² - z0²) at z0, chamfered by setbacks 1 and 1. Its expected volume is
        /// derived for this half model, by Pappus over the half turn (π, not 2π):
        /// - kept before the chamfer: half the ball below z0, (4/3 π r³ - π c² (3 r - c) / 3) / 2
        ///   with the cap's height c = r - z0;
        /// - removed by the chamfer: in the meridian plane the plane foot is 1 in from the rim,
        ///   P = (r0 - 1, z0), and the sphere foot a chord 1 from the rim E = (r0, z0) down the
        ///   meridian, S at the angle φ = 2 asin(1 / (2 r)) below the rim's latitude a0. The
        ///   region between the chord PS, the flat PE and the arc ES is the triangle PES (its
        ///   centroid's radius the mean of its corners') and the circular segment of the chord
        ///   ES (area r² (φ - sin φ) / 2, its centroid 4 r sin³(φ/2) / (3 (φ - sin φ)) from the
        ///   centre at the latitude (a0 + a1) / 2), each turned half a turn: π (A r̄) apiece.
        ///
        /// The station planes of a rim are its meridian planes, so the chamfer's ends on the flat
        /// y = 0 are station planes: the half model's chamfer is exactly half the whole turn's,
        /// with no end effect. `full` is the whole turn's volume as #20253 gives it (bnoa's,
        /// checked by Pappus independently), twice this half's: a cross-check of the derivation,
        /// not the expectation.
        ///
        /// `whole`: the whole ball (`create_partial_sphere` over the whole turn) instead, its
        /// rim one closed edge (#13710, a closed leader), the expectation turned the whole
        /// turn (2π): twice the half's.
        ///
        /// `cap`: the part z >= `z0` kept instead, the cap of height c: kept π c² (3 r - c) / 3
        /// (halved for the half model), the sphere foot a chord 1 up the meridian, at
        /// a0 + φ; the rim runs the other way round its faces.
        fn ball_rim_chamfered_by_setbacks_1_and_1(
            r: f64,
            z0: f64,
            full: f64,
            whole: bool,
            cap: bool,
        ) {
            let r0 = (r * r - z0 * z0).sqrt();
            let a0 = det::atan2(z0, r0);
            let phi = 2.0 * det::asin(0.5 / r);
            let a1 = if cap { a0 + phi } else { a0 - phi };
            let (p, e, s) = (
                [r0 - 1.0, z0],
                [r0, z0],
                [r * det::cos(a1), r * det::sin(a1)],
            );
            let tri = 0.5 * ((e[0] - p[0]) * (s[1] - p[1]) - (s[0] - p[0]) * (e[1] - p[1])).abs();
            let tri_r = (p[0] + e[0] + s[0]) / 3.0;
            let seg = 0.5 * r * r * (phi - det::sin(phi));
            let seg_r = 4.0 * r * det::powi(det::sin(0.5 * phi), 3) / (3.0 * (phi - det::sin(phi)))
                * det::cos(0.5 * (a0 + a1));
            let c = r - z0;
            let cap_volume = PI * c * c * (3.0 * r - c) / 3.0;
            let kept = 0.5
                * if cap {
                    cap_volume
                } else {
                    4.0 / 3.0 * PI * det::powi(r, 3) - cap_volume
                };
            let removed = PI * (tri * tri_r + seg * seg_r);
            let half = kept - removed;
            assert!(
                (2.0 * half - full).abs() <= 1e-7,
                "the half's {half} is not half the whole turn's {full}"
            );
            let turns = if whole { 2.0 } else { 1.0 };
            let want = turns * half;
            let mut k = fixed_kernel();
            let ball = crate::primitive::api_primitives::create_partial_sphere(
                &mut k,
                Point3::new(0.0, 0.0, 0.0),
                r,
                0.0,
                if whole { 360.0 } else { 180.0 },
            )
            .unwrap();
            let (z_from, height) = if cap {
                (z0, 2.0 * r - z0)
            } else {
                (-2.0 * r, z0 + 2.0 * r)
            };
            let kept_box = crate::primitive::api_primitives::create_box(
                &mut k,
                Point3::new(-2.0 * r, -2.0 * r, z_from),
                4.0 * r,
                4.0 * r,
                height,
            )
            .unwrap();
            let mut b =
                crate::boolean::api_brep::boolean_intersection(&mut k, ball, kept_box).unwrap();
            assert!(closed(&b));
            let rim: Vec<EdgeId> = crate::topology::brep::p1::edges(&b, None)
                .unwrap()
                .into_iter()
                .filter(|&e| {
                    along_edge(&k, &b, e)
                        .iter()
                        .all(|q| (q.z - z0).abs() < 1e-9 && (whole || q.y > 1e-6))
                })
                .collect();
            // (one edge, or the cap's two: its face's boundary split where the box cut it)
            assert!(!rim.is_empty() && (cap || rim.len() == 1), "{rim:?}");
            let top = face_holding(&k, &b, |bx| {
                (bx.min().z - z0).abs() < 1e-9 && (bx.max().z - z0).abs() < 1e-9
            });
            assert_eq!(top.len(), 1);
            let along = vec![top[0]; rim.len()];
            chamfer_setbacks(&mut k, &mut b, &rim, &vec![[1.0, 1.0]; rim.len()], &along).unwrap();
            assert!(closed(&b));
            let faces = setback_faces(&k, &b);
            assert_eq!(faces.len(), rim.len(), "a chamfer of setbacks per edge");
            let bound = faces.iter().map(|f| f.1).fold(0.0, f64::max);
            // the chamfer's area: the chord PS turned about the axis at its midpoint's radius
            // (Pappus)
            let chord = (det::powi(s[0] - p[0], 2) + det::powi(s[1] - p[1], 2)).sqrt();
            let area = turns * PI * 0.5 * (p[0] + s[0]) * chord;
            let v = volume(&k, &mut b);
            assert!(
                (v - want).abs() <= bound * area + 1e-8 * want,
                "{v} vs {want} (bound {bound})"
            );
        }

        /// Half a ball of radius 10 (y >= 0) cut at z = 5, the part below kept (a wedge of 120
        /// degrees at the rim, of radius 8.660254037844387), chamfered by setbacks 1 and 1: its
        /// volume derived for the half by Pappus over the half turn (1755.0600119), half the
        /// whole turn's 3510.1200237.
        #[test]
        fn a_ball_cut_at_5_rim_chamfered_by_setbacks_is_its_pappus_volume() {
            ball_rim_chamfered_by_setbacks_1_and_1(10.0, 5.0, 3_510.120_023_7, false, false);
        }

        /// Half a ball of radius 10 (y >= 0) cut at z = 0, the part below kept: a hemisphere on
        /// its flat, its rim (radius 10, a wedge of 90 degrees) on the ball's equator, which is
        /// an inner double knot line of the ball's net. Chamfered by setbacks 1 and 1. By Pappus
        /// in the meridian plane, as `ball_rim_chamfered_by_setbacks_1_and_1` derives it:
        /// - the plane foot is P = (9, 0) and the rim E = (10, 0);
        /// - the sphere foot is a chord 1 down the meridian, S = (10 - 1/20, -sqrt(1 - 1/400))
        ///   = (9.95, -0.9987492178);
        /// - the half hemisphere holds 1/3 π 1000 = 1047.1975511966, and half the region PES
        ///   turned the whole turn removes 15.4006968995.
        ///
        /// That leaves 1031.7968542971, half the whole turn's 2063.5937085942.
        ///
        /// The edge's projection on the ball lies on the knot line at every station, and the
        /// foot lies below it: the first crossing is proved on the foot's piece continued past
        /// the line, not on the piece beyond it (which refused it as `SectionNotProved`).
        #[test]
        fn a_hemisphere_rim_on_the_ball_s_knot_line_chamfered_by_setbacks_is_its_pappus_volume() {
            ball_rim_chamfered_by_setbacks_1_and_1(10.0, 0.0, 2_063.593_708_594_2, false, false);
        }

        /// The whole hemisphere of radius 10 on its flat, its rim one closed edge (a closed
        /// leader: the stations run one period of the edge, with no extension past ends it does
        /// not have), chamfered by setbacks 1 and 1: the half's Pappus derivation above turned
        /// the whole turn, 2094.3951023932 kept less 30.8013937990 removed, 2063.5937085942
        /// (#20253's 2063.5937).
        #[test]
        fn a_whole_hemisphere_rim_chamfered_by_setbacks_is_its_pappus_volume() {
            ball_rim_chamfered_by_setbacks_1_and_1(10.0, 0.0, 2_063.593_708_594_2, true, false);
        }

        /// The whole ball of radius 10 cut at z = 5, the part below kept, its rim (radius
        /// 8.660254037844387, 120 degrees) one closed edge, chamfered by setbacks 1 and 1. By
        /// Pappus over the whole turn (the half's derivation above): the ball less its cap of
        /// height 5 keeps 3534.2917352885; the region between the chord from P = (7.660254, 5)
        /// to the sphere foot S = (9.1163274, 4.1100578), the flat and the arc removes
        /// 24.1717115566; 3510.1200237319 (#20253's 3510.1200).
        #[test]
        fn a_whole_ball_cut_at_5_rim_chamfered_by_setbacks_is_its_pappus_volume() {
            ball_rim_chamfered_by_setbacks_1_and_1(10.0, 5.0, 3_510.120_023_7, true, false);
        }

        /// The cap of a ball of radius 10 above z = 5 (height 5, 60 degrees at the rim), its
        /// rim (two edges, joined at smooth vertices) running the other way round its faces,
        /// chamfered by setbacks 1 and 1. By Pappus over the whole turn: the cap holds π 25
        /// (30 - 5) / 3 = 654.4984694979; the region between the chord from P = (7.6602540,
        /// 5) to the sphere foot a chord 1 up the meridian, S = (8.1175782, 5.8399422), the
        /// flat and the arc removes 21.9351767885 (as the integral of π (a² - b²), a and b the
        /// sphere's and the chord's radii, over z from 5 to S's); 632.5632927094.
        #[test]
        fn a_whole_cap_above_its_rim_chamfered_by_setbacks_is_its_pappus_volume() {
            ball_rim_chamfered_by_setbacks_1_and_1(10.0, 5.0, 632.563_292_709_4, true, true);
        }

        /// A pocket's rim turning a reflex corner of its top (#13710, the sloped basins' rims): the
        /// block [0, 100] x [0, 60] x [0, 30] less the pocket x < 80, y > 4, z > 10, so its top
        /// face is the L of y < 4 and x > 80, 270 degrees round the corner (80, 4, 30). Its two
        /// rim edges there, y = 4 from x = 0 and x = 80 to y = 60, both chamfered by setbacks 2
        /// and 2, mitre at the corner. In closed form each chamfer is the plane through its
        /// edge 2 back along the top and 2 down the wall, z = 32 - y and z = x - 52. They meet
        /// on the line x + y = 84, and the rails cross on the top at (82, 2, 30), on the L.
        /// The mirrors of the feet's lines across the edges, y = 6 and x = 78, cross in the
        /// pocket at (78, 6, 30), which the midpoint of the edges' points 2 d from the corner
        /// guessed: there the rail crossing's solve found the mirrors' crossing, and the
        /// trace refused it as `SetbackFootMirrored`. The solid loses z > max(32 - y, x - 52)
        /// over the L: the strip y in (2, 4] up to x = 82 holds the integral of min(y - 2,
        /// 82 - x), 82 * 2 - 4/3, and the strip x in [80, 82), y in (4, 60] holds 56 * 2. From
        /// 100 * 60 * 30 - 80 * 56 * 20 = 90400 that leaves 90400 - 824/3 = 90125.3333333.
        #[test]
        fn a_pocket_rim_round_a_reflex_corner_chamfered_by_setbacks_crosses_on_its_face() {
            let mut k = fixed_kernel();
            let block = crate::primitive::api_primitives::create_box(
                &mut k,
                Point3::new(0.0, 0.0, 0.0),
                100.0,
                60.0,
                30.0,
            )
            .unwrap();
            let pocket = crate::primitive::api_primitives::create_box(
                &mut k,
                Point3::new(-1.0, 4.0, 10.0),
                81.0,
                57.0,
                30.0,
            )
            .unwrap();
            let mut b =
                crate::boolean::api_brep::boolean_difference(&mut k, block, pocket).unwrap();
            assert!(closed(&b));
            let on_top = |q: &Point3| (q.z - 30.0).abs() < 1e-9;
            let rim: Vec<EdgeId> = crate::topology::brep::p1::edges(&b, None)
                .unwrap()
                .into_iter()
                .filter(|&e| {
                    let at = along_edge(&k, &b, e);
                    at.iter().all(on_top)
                        && (at.iter().all(|q| (q.y - 4.0).abs() < 1e-9 && q.x < 80.0)
                            || at.iter().all(|q| (q.x - 80.0).abs() < 1e-9 && q.y > 4.0))
                })
                .collect();
            assert_eq!(rim.len(), 2, "{rim:?}");
            let top = face_holding(&k, &b, |bx| {
                (bx.min().z - 30.0).abs() < 1e-9 && (bx.max().z - 30.0).abs() < 1e-9
            });
            assert_eq!(top.len(), 1);
            chamfer_setbacks(&mut k, &mut b, &rim, &[[2.0, 2.0]; 2], &[top[0]; 2]).unwrap();
            assert!(closed(&b));
            let faces = setback_faces(&k, &b);
            assert_eq!(faces.len(), 2, "a chamfer of setbacks per edge");
            let crossing = Point3::new(82.0, 2.0, 30.0);
            let nearest = crate::topology::brep::p1::vertices(&b, None)
                .unwrap()
                .into_iter()
                .map(|v| {
                    crate::topology::vertex::point(&b, v)
                        .unwrap()
                        .distance(crossing)
                })
                .fold(f64::INFINITY, f64::min);
            assert!(
                nearest < 1e-9,
                "no vertex at the rails' crossing: nearest {nearest}"
            );
            let want = 90_400.0 - 824.0 / 3.0;
            let v = volume(&k, &mut b);
            assert!((v - want).abs() <= 1e-7 * want, "{v} vs {want}");
        }

        /// A pocket's rim round a reflex corner of 300 degrees, its two chamfers of setbacks
        /// unequal (#13710). The block [0, 100] x [0, 60] x [0, 30] less the wedge pocket
        /// (z > 10) between the rays from V = (30, 10) at 0 and 60 degrees, so its top is round
        /// V by 300 degrees. Edge A runs along y = 10 and is chamfered by setbacks 1 and 1.
        /// Edge B runs along u = (1/2, sqrt 3/2) and is chamfered by 3 and 3. With `δ_A` = 10 - y
        /// and `δ_B` = (p - V) · (-sqrt 3/2, 1/2), each chamfer is the plane z = 30 - d + δ:
        /// A's z = 29 + `δ_A`, B's z = 27 + `δ_B`. The rails cross on the top where `δ_A` = 1 and
        /// `δ_B` = 3, at (30 - 7/sqrt 3, 9, 30), behind V along both edges. The midpoint guess
        /// of the rails' points at V, (28.70, 10.25), lies on rail A's mirror side (y > 10), as
        /// `d_B cos 300° > d_A`; the guess is the feet's lines' crossing.
        ///
        /// The mitre. Each chamfer plane runs on until it meets the other (the mitre corner,
        /// no corner face), so they meet on their line `δ_B` = `δ_A` + 2, z = 29 + `δ_A`. At a
        /// reflex corner the material left is under either plane, z <= max(29 + `δ_A`, 27 +
        /// `δ_B`), as round the 270 degree corner above. The mitre runs from the rails'
        /// crossing down to B's wall rail (`δ_B` = 0, z = 27) on B's wall, at (30 + 2/sqrt 3,
        /// 12, 27), ahead of V along B; A's plane cuts B's wall back from there up to (30, 10,
        /// 29) on the side edge, and the side edge keeps z in [10, 29]. Every face of that
        /// body is an input face cut back or one of the two chamfer planes. Built instead by
        /// upstream's adjustment of a concave side edge whose rails meet it apart, the gap is
        /// filled on wall A's continuation past the side edge: A's wall rail ran on along y =
        /// 10, z = 29 behind V to (30 - 4/sqrt 3, 10, 29), and the body kept a step face on
        /// the plane y = 10 behind V, corners (30, 10, 27), (30, 10, 29) and (30 - 4/sqrt 3,
        /// 10, 29), inside what was material and on neither chamfer plane, so not a chamfer's
        /// result. (For rounds that continuation is right: a round is tangent to its wall at
        /// the rail, so its continuation is the wall's plane; a chamfer's is its own plane.)
        /// The stepped body differs from the mitred one by the wedge between the planes over
        /// the plan triangle V, (30 - 4/sqrt 3, 10), (30 + 2/sqrt 3, 12): area 4/sqrt 3, mean
        /// height 2/3 (2 at V, 0 at the others), 8 sqrt 3/9.
        ///
        /// The mitred body loses max(0, min(1 - `δ_A`, 3 - `δ_B`)) over the top. Integrated
        /// exactly over the linear pieces, that is 35 + 2701 sqrt 3/18. The block less the
        /// pocket holds 110000 + 25000 sqrt 3/3, which leaves (1979370 + 147299 sqrt 3)/18.
        /// That corner is not built yet: its mitre ending on B's face needs A's plane continued
        /// past its own wall rail, which the side edge's adjustment does not make. It is refused
        /// (`ChamferMitreEndsOnSideFace`) and the body is left as it came. Before the feet's
        /// lines' crossing was the guess it was refused `SetbackFootMirrored`. Built stepped, A's
        /// net did not recertify either: see the issue for the sliver span.
        #[test]
        fn a_pocket_rim_round_a_300_degree_corner_chamfered_1_and_3_is_refused_not_stepped() {
            use crate::geom::axis2_placement::Axis2Placement;
            let s3 = 3.0_f64.sqrt();
            let mut k = fixed_kernel();
            let block = crate::primitive::api_primitives::create_box(
                &mut k,
                Point3::new(0.0, 0.0, 0.0),
                100.0,
                60.0,
                30.0,
            )
            .unwrap();
            // the pocket: y >= 10 (above A's ray), and right of B's ray (a box turned 60
            // degrees about V: its local x along u, its local y along B's outward normal)
            let above = crate::primitive::api_primitives::create_box(
                &mut k,
                Point3::new(0.0, 10.0, 10.0),
                200.0,
                200.0,
                40.0,
            )
            .unwrap();
            let mut right = crate::primitive::api_primitives::create_box(
                &mut k,
                Point3::new(-1.0, -300.0, 10.0),
                300.0,
                300.0,
                40.0,
            )
            .unwrap();
            let place = Axis2Placement::new(
                Point3::new(30.0, 10.0, 0.0),
                Vec3::new(0.5, 0.5 * s3, 0.0),
                Vec3::new(-0.5 * s3, 0.5, 0.0),
            );
            crate::topology::brep::p5::transform(&mut k, &mut right, &place, None, false).unwrap();
            let pocket =
                crate::boolean::api_brep::boolean_intersection(&mut k, above, right).unwrap();
            let mut b =
                crate::boolean::api_brep::boolean_difference(&mut k, block, pocket).unwrap();
            assert!(closed(&b));
            let v = Point3::new(30.0, 10.0, 30.0);
            let n_b = Vec3::new(-0.5 * s3, 0.5, 0.0);
            let u = Vec3::new(0.5, 0.5 * s3, 0.0);
            let pick = |b: &Brep, k: &Kernel, on: &dyn Fn(Point3) -> bool| -> EdgeId {
                let found: Vec<EdgeId> = crate::topology::brep::p1::edges(b, None)
                    .unwrap()
                    .into_iter()
                    .filter(|&e| along_edge(k, b, e).into_iter().all(on))
                    .collect();
                assert_eq!(found.len(), 1, "{found:?}");
                found[0]
            };
            let a = pick(&b, &k, &|q: Point3| {
                (q.z - 30.0).abs() < 1e-9 && (q.y - 10.0).abs() < 1e-9 && q.x > 30.0
            });
            let e_b = pick(&b, &k, &|q: Point3| {
                (q.z - 30.0).abs() < 1e-9 && (q - v).dot(n_b).abs() < 1e-9 && (q - v).dot(u) > 0.0
            });
            let top = face_holding(&k, &b, |bx| {
                (bx.min().z - 30.0).abs() < 1e-9 && (bx.max().z - 30.0).abs() < 1e-9
            });
            assert_eq!(top.len(), 1);
            let err = chamfer_setbacks(
                &mut k,
                &mut b,
                &[a, e_b],
                &[[1.0, 1.0], [3.0, 3.0]],
                &[top[0]; 2],
            )
            .expect_err("refused until the mitre on B's face is built");
            let mut at = Some(&err);
            let mut found = false;
            while let Some(e) = at {
                found |= matches!(
                    e.blend_failure(),
                    Some(crate::error::blend::BlendFailure::CornerUnbuildable(
                        crate::error::blend::CornerStep::ChamferMitreEndsOnSideFace
                    ))
                );
                at = e.cause();
            }
            assert!(found, "{err:?}");
            assert!(closed(&b));
            let want = 110_000.0 + 25_000.0 * s3 / 3.0;
            let got = volume(&k, &mut b);
            assert!(
                (got - want).abs() <= 1e-9 * want,
                "{got} vs {want}: the body changed"
            );
        }

        /// #2893's rim: a cylinder of radius 5 along (1, 0, 2)/sqrt 5 through (0, 0, -10), cut
        /// flat at z = 10, so its rim is the ellipse about (10, 0, 10) with semi-axes 5 (along
        /// y) and 5 sqrt 5 / 2 (along x). The cylinder's seam is the ruling through (10, 5, 10),
        /// the rim's vertex. The rim is chamfered by setbacks 1 along the top and 2 down the
        /// wall. Down the wall the station's plane is square to the rim, not to the axis, so
        /// the foot lies off the projection's ruling (about 10 degrees round the axis at the
        /// vertex), and near the vertex the two lie either side of the seam. The first
        /// crossing is proved with the projection read a period on, next to the foot, as the
        /// corridor reads the face round its seam. Before, its proof did not hold and the
        /// chamfer was refused `SectionNotProved(SetbackFeet)`. Each rail point is its
        /// setback from the rim, square to it (the definition).
        #[test]
        fn a_tilted_cylinder_s_rim_on_its_seam_chamfered_by_setbacks_is_proved_round_the_seam() {
            use crate::geom::axis2_placement::Axis2Placement;
            let (top_d, wall_d) = (1.0, 2.0);
            let mut k = fixed_kernel();
            let mut pipe =
                crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 5.0, 40.0)
                    .unwrap();
            let axis = Vec3::new(1.0, 0.0, 2.0) * (1.0 / 5.0_f64.sqrt());
            // (the placement's x and y: the cylinder's seam, its local x, along y; its axis,
            // their cross product, along `axis`)
            let place =
                Axis2Placement::new(Point3::new(0.0, 0.0, -10.0), Vec3::Y, axis.cross(Vec3::Y));
            crate::topology::brep::p5::transform(&mut k, &mut pipe, &place, None, false).unwrap();
            let below = crate::primitive::api_primitives::create_box(
                &mut k,
                Point3::new(-40.0, -40.0, -40.0),
                80.0,
                80.0,
                50.0,
            )
            .unwrap();
            let mut b =
                crate::boolean::api_brep::boolean_intersection(&mut k, pipe, below).unwrap();
            assert!(closed(&b));
            let rim: Vec<EdgeId> = crate::topology::brep::p1::edges(&b, None)
                .unwrap()
                .into_iter()
                .filter(|&e| {
                    along_edge(&k, &b, e)
                        .iter()
                        .all(|q| (q.z - 10.0).abs() < 1e-9)
                })
                .collect();
            assert!(!rim.is_empty(), "{rim:?}");
            let on_seam = crate::topology::brep::p1::vertices(&b, None)
                .unwrap()
                .into_iter()
                .any(|v| {
                    crate::topology::vertex::point(&b, v)
                        .unwrap()
                        .distance(Point3::new(10.0, 5.0, 10.0))
                        < 1e-7
                });
            assert!(on_seam, "the rim's vertex is on the seam");
            let originals: Vec<crate::curve::curve::Curve> = rim
                .iter()
                .map(|&e| edge::curve(&b, e).unwrap().unwrap().clone())
                .collect();
            let top = face_holding(&k, &b, |bx| {
                (bx.min().z - 10.0).abs() < 1e-9 && (bx.max().z - 10.0).abs() < 1e-9
            });
            assert_eq!(top.len(), 1);
            chamfer_setbacks(
                &mut k,
                &mut b,
                &rim,
                &vec![[top_d, wall_d]; rim.len()],
                &vec![top[0]; rim.len()],
            )
            .unwrap();
            assert!(closed(&b));
            let faces = setback_faces(&k, &b);
            assert_eq!(faces.len(), rim.len(), "a chamfer of setbacks per edge");
            // the seam's path was taken: a projection's tube read a period on, by its foot
            let mut shifted = 0;
            for &(f, _) in &faces {
                let surface = b.face(f).unwrap().surface.as_ref().unwrap();
                let SurfaceKind::ProceduralBlend(pb) = surface.kind() else {
                    unreachable!("a chamfer of setbacks by its definition")
                };
                shifted +=
                    crate::blend::fillet_section::setback_enclose::prove_setback_feet_reading(
                        &k, pb,
                    )
                    .unwrap()
                    .shifted;
            }
            assert!(shifted > 0, "no projection was read round the seam");
            let chamfers: Vec<FaceId> = faces.iter().map(|f| f.0).collect();
            let mut rails = 0;
            for &(f, bound) in &faces {
                for e in crate::topology::face::p4::edges(&b, f, None, false, None).unwrap() {
                    if edge::faces(&b, e, None)
                        .unwrap()
                        .iter()
                        .any(|o| *o != f && chamfers.contains(o))
                    {
                        continue;
                    }
                    let tol = edge::tolerance(&b, e).unwrap() + bound + 1e-9;
                    for p in along_edge(&k, &b, e) {
                        let (c, t) = nearest_on(&k, &originals, p);
                        let arm = p - c;
                        let d = if (p.z - 10.0).abs() < 1e-7 {
                            top_d
                        } else {
                            wall_d
                        };
                        assert!(
                            (arm.length() - d).abs() <= tol,
                            "{p:?} is {} from the rim, not {d}",
                            arm.length()
                        );
                        assert!(arm.dot(t).abs() <= tol, "{p:?} not square to the rim");
                        rails += 1;
                    }
                }
            }
            assert!(rails >= 18, "{rails}");
        }

        /// #21518's bar end: a 40 x 6 bar, its section's corners rounded 1, along y and cut by
        /// the plane y = 20 + `slope` x; its end's rim of eight edges (the top and bottom
        /// edges, the two sides, four elliptic arcs on the rounds' cylinders), a tangent chain.
        fn cut_bar(k: &mut Kernel, slope: f64) -> Brep {
            use crate::curve::arc::ArcDefinition;
            use crate::curve::curve::Curve;
            use crate::curve::line::Line;
            use crate::curve::path::PathPiece;
            let line = |a, b| Curve::from(Line::create_line_segment(3, a, b, None).unwrap());
            let arc = |k: &mut Kernel, x, z, quarter: f64| {
                let step = 0.5 * PI;
                PathPiece::of_arc(
                    k,
                    &ArcDefinition {
                        centre: Point3::new(x, 0.0, z),
                        axis: -Vec3::Y,
                        reference: Vec3::X,
                        radius: 1.0,
                        start: quarter * step,
                        end: (quarter + 1.0) * step,
                    },
                )
                .unwrap()
                .curve()
                .clone()
            };
            let p = |x, z| Point3::new(x, 0.0, z);
            let profile = [
                line(p(-19.0, 0.0), p(19.0, 0.0)),
                arc(k, 19.0, 1.0, -1.0),
                line(p(20.0, 1.0), p(20.0, 5.0)),
                arc(k, 19.0, 5.0, 0.0),
                line(p(19.0, 6.0), p(-19.0, 6.0)),
                arc(k, -19.0, 5.0, 1.0),
                line(p(-20.0, 5.0), p(-20.0, 1.0)),
                arc(k, -19.0, 1.0, 2.0),
            ];
            let bar = crate::sweep::api_brep::create_linear_sweep(
                k,
                &profile.each_ref().map(Some),
                Vec3::Y,
                40.0,
                true,
            )
            .unwrap();
            let at = |x: f64| 20.0 + slope * x;
            let mut cut = vec![
                Point3::new(-30.0, -5.0, -5.0),
                Point3::new(30.0, -5.0, -5.0),
                Point3::new(30.0, at(30.0), -5.0),
            ];
            cut.push(Point3::new(-30.0, at(-30.0), -5.0));
            let profile: Vec<Curve> = (0..cut.len())
                .map(|i| line(cut[i], cut[(i + 1) % cut.len()]))
                .collect();
            let profile: Vec<Option<&Curve>> = profile.iter().map(Some).collect();
            let cutter =
                crate::sweep::api_brep::create_linear_sweep(k, &profile, Vec3::Z, 25.0, true)
                    .unwrap();
            crate::boolean::api_brep::boolean_difference(k, bar, cutter).unwrap()
        }

        /// #21518's bar end chamfered by setbacks `w` and `w` all round. At a vertex where a
        /// top or bottom edge meets an arc, the face beside the edge and the round's cylinder
        /// are tangent along the seam x = +-19 (along y), and V's station plane is square to
        /// the edges' common tangent (1, `slope`, 0): the seam lies in it only for `slope` 0.
        /// Off it, each chamfer's foot crosses the seam at its own station, about `w slope`
        /// apart along the edge, over which the round of radius 1 turns the sections by about
        /// `w / 1`: they lie about `w^2 slope` apart (0.2 at 0.0755: 3.02e-3, the end-face feet
        /// at x = 19.0151 and 19.0121; 0.0123: 1.1e-5). Past three times the tolerance 4e-5
        /// the Join is deferred and one chamfer rolls over onto the other's face, a piece, at
        /// each of the four such vertices; below it today's Join on the seam stands. At the
        /// sides (x = +-20) the seam (along y) lies in the station plane z = const: no piece.
        /// So the chamfers of setbacks are the eight edges' and, where deferred, four pieces;
        /// every rail point is `w` from the rim and square to it.
        fn cut_bar_holds_its_setbacks(slope: f64, w: f64, chamfer_faces: usize) {
            let mut k = fixed_kernel();
            let mut b = cut_bar(&mut k, slope);
            assert!(closed(&b));
            let start = crate::topology::brep::p1::edges(&b, None)
                .unwrap()
                .into_iter()
                .find(|&e| {
                    crate::query::api_queries::edge_closest_point(
                        &k,
                        &b,
                        e,
                        Point3::new(0.0, 20.0, 6.0),
                    )
                    .unwrap()
                    .closest
                    .distance
                        < 1e-9
                })
                .unwrap();
            let chain = crate::blend::blend_refusal::tangent_chain(
                &k,
                &mut b,
                &[start],
                0.5_f64.to_radians(),
            )
            .unwrap();
            assert_eq!(chain.len(), 8);
            let originals: Vec<crate::curve::curve::Curve> = chain
                .iter()
                .map(|&e| edge::curve(&b, e).unwrap().unwrap().clone())
                .collect();
            // the end face, the cut (the bar kept runs from it to y = 40): each edge's first
            // setback along it (both are w)
            let end = face_holding(&k, &b, |bx| {
                bx.min().z < 0.5 && bx.max().z > 5.5 && bx.min().y > 18.0 && bx.max().y < 25.0
            });
            assert_eq!(end.len(), 1);
            chamfer_setbacks(&mut k, &mut b, &chain, &[[w, w]; 8], &[end[0]; 8]).unwrap();
            assert!(closed(&b), "{slope} {w}: not closed");
            let faces = setback_faces(&k, &b);
            assert_eq!(
                faces.len(),
                chamfer_faces,
                "{slope} {w}: chamfers of setbacks"
            );
            let chamfers: Vec<FaceId> = faces.iter().map(|f| f.0).collect();
            let mut rails = 0;
            for &(f, bound) in &faces {
                for e in crate::topology::face::p4::edges(&b, f, None, false, None).unwrap() {
                    // a rail: the chamfer's edge on a face it was cut from
                    if edge::faces(&b, e, None)
                        .unwrap()
                        .iter()
                        .any(|o| *o != f && chamfers.contains(o))
                    {
                        continue;
                    }
                    let tol = edge::tolerance(&b, e).unwrap() + bound + 1e-9;
                    for p in along_edge(&k, &b, e) {
                        let (c, t) = nearest_on(&k, &originals, p);
                        let arm = p - c;
                        assert!(
                            (arm.length() - w).abs() <= tol,
                            "{slope} {w}: {p:?} is {} from the rim",
                            arm.length()
                        );
                        assert!(arm.dot(t).abs() <= tol, "{slope} {w}: {p:?} not square");
                        rails += 1;
                    }
                }
            }
            assert!(rails >= 9 * 16, "{rails}");
        }

        /// #21518's bar cut at 4.32 degrees (slope 0.0755414), its rim chamfered by setbacks 0.2:
        /// twelve chamfers of setbacks (eight edges, four pieces at the deferred Joins); by
        /// 0.0123 (sections 1.1e-5 apart at the seams): eight, joined on the seams. Before the Join was deferred on its sections' gap, the vertex at x = 19 kept
        /// today's Join on the seam (its feet at V coincide, the cylinder's support continued
        /// there along its tangent plane) and was refused, 3.02e-3 apart; and the piece at
        /// x = -19, 4e-4 of its rail's parameter long but 0.015 in space, was taken as no
        /// segment of the walk and left without a surface.
        #[test]
        fn the_cut_bar_s_rim_chamfered_by_setbacks_holds_them_and_rolls_over_at_its_arcs() {
            let slope = (22.266243 - 17.733757) / 60.0;
            cut_bar_holds_its_setbacks(slope, 0.2, 12);
            cut_bar_holds_its_setbacks(slope, 0.0123, 8);
        }

        /// The same bar cut square (slope 0): the seams lie in the station planes, no Join is
        /// deferred, eight chamfers of setbacks.
        #[test]
        fn the_square_cut_bar_s_rim_chamfered_by_setbacks_has_no_piece() {
            cut_bar_holds_its_setbacks(0.0, 0.2, 8);
        }

        /// The square cut bar's volume, chamfered by setbacks d = 0.2 all round its rim. Before
        /// the chamfer: the section's area 40 × 6 − 4 (1 − π/4) = 236 + π over the 20 the
        /// cut leaves of the bar's 40. Every station plane holds the rim's normal there, so
        /// the removed section is the right triangle of legs d and d (one along the cut, one
        /// along the face beside it, both square to the rim): along the eight straight
        /// stretches (38 + 38 + 4 + 4 = 84) a prism, d²/2 each unit; along the four quarter
        /// arcs of radius 1 about lines along y, the triangle (r, y) = (1, 20), (1 − d, 20),
        /// (1, 20 + d) turned about its arc's axis, whose centroid is at r = 1 − d/3, so
        /// Pappus gives (π/2) (1 − d/3) d²/2 each. The removed volume is
        /// d² (42 + π (1 − d/3)), and the whole:
        /// V = 20 (236 + π) − d² (42 + π (1 − d/3)) = 4781.034567... at d = 0.2.
        #[test]
        fn the_square_cut_bar_s_rim_chamfered_by_setbacks_takes_its_pappus_volume() {
            let d = 0.2;
            let mut k = fixed_kernel();
            let mut b = cut_bar(&mut k, 0.0);
            let start = crate::topology::brep::p1::edges(&b, None)
                .unwrap()
                .into_iter()
                .find(|&e| {
                    crate::query::api_queries::edge_closest_point(
                        &k,
                        &b,
                        e,
                        Point3::new(0.0, 20.0, 6.0),
                    )
                    .unwrap()
                    .closest
                    .distance
                        < 1e-9
                })
                .unwrap();
            let chain = crate::blend::blend_refusal::tangent_chain(
                &k,
                &mut b,
                &[start],
                0.5_f64.to_radians(),
            )
            .unwrap();
            assert_eq!(chain.len(), 8);
            let end = face_holding(&k, &b, |bx| {
                bx.min().z < 0.5 && bx.max().z > 5.5 && bx.min().y > 18.0 && bx.max().y < 25.0
            });
            assert_eq!(end.len(), 1);
            chamfer_setbacks(&mut k, &mut b, &chain, &[[d, d]; 8], &[end[0]; 8]).unwrap();
            assert!(closed(&b));
            // built as chamfers of setbacks, one per rim edge (no piece: the square cut's seams
            // lie in the station planes)
            assert_eq!(setback_faces(&k, &b).len(), 8);
            let want = 20.0 * (236.0 + PI) - d * d * (42.0 + PI * (1.0 - d / 3.0));
            let got = volume(&k, &mut b);
            assert!((got - want).abs() <= 1e-9 * want, "{got} against {want}");
        }

        /// The end's rim edges of a cut bar: the edges on the cut (y >= 18), by their points.
        fn bar_rim(k: &Kernel, b: &Brep) -> Vec<EdgeId> {
            crate::topology::brep::p1::edges(b, None)
                .unwrap()
                .into_iter()
                .filter(|&e| along_edge(k, b, e).iter().all(|q| q.y > 18.0 && q.y < 23.0))
                .collect()
        }

        /// #21518's bar cut at 4.32 degrees: the rim's arcs lie between the cut plane and the
        /// rounds' cylinders about y, and the cut plane y = 20 + slope x is not square to that
        /// axis, so those edges are not in setbacks' exact class (`exact_class`) and the rim's
        /// one tangent chain routes through setbacks as a whole: twelve chamfers of setbacks
        /// (eight edges, four pieces at the deferred Joins, as
        /// `the_cut_bar_s_rim_chamfered_by_setbacks_holds_them_and_rolls_over_at_its_arcs`
        /// derives).
        #[test]
        fn the_uncreased_cut_bar_s_rim_routes_through_setbacks() {
            let slope = (22.266243 - 17.733757) / 60.0;
            let mut k = fixed_kernel();
            let mut b = cut_bar(&mut k, slope);
            let rim = bar_rim(&k, &b);
            assert_eq!(rim.len(), 8);
            let mut s = FilletSession::new(&mut k, &mut b).unwrap();
            s.prepare_chamfers_along(&k, &rim, &[ChamferSize::Distances([0.2, 0.2])], &[])
                .unwrap();
            s.create_corners(&k, None).unwrap();
            for corner in s.fillet_corners().unwrap() {
                s.set_corner_bevel(corner, true).unwrap();
            }
            s.do_filleting(&mut k, None).unwrap();
            drop(s);
            assert!(closed(&b));
            assert_eq!(setback_faces(&k, &b).len(), 12);
        }

        /// A foot crossing a smooth seam mid-edge: a slab, the profile x in [0, 40], y in [-5, 30]
        /// with its corner (0, -5) rounded to 5 (about (5, 0)) swept along z, so the side x = 0
        /// meets the cylinder along the seam y = 0 (along z); cut by the top plane y = 0.5 + 0.1 z
        /// and by ends square to the top edge (z + 0.1 y = 0 and 40.4). The top edge, on x = 0,
        /// runs from height y = 0.5 / 1.01 = 0.49505 to 4.54 / 1.01 = 4.49505 along (0, 0.1, 1),
        /// between a narrow strip of the side (from the edge down to the seam, 0.495 to 4.495
        /// wide) and the top. Chamfered by setbacks 1 and 1: the top foot is C + (1, 0, 0), the
        /// side foot square to the edge in the side plane C + (0, -1, 0.1) / sqrt(1.01), on the
        /// strip where the edge's height is at least 1 / sqrt(1.01) = 0.995037, an eighth of
        /// the way along; before that it lies past the seam, and the chamfer rolls onto the
        /// cylinder ((x - 5)² + y² = 25, y <= 0) there. Two chamfers of setbacks (the strip's
        /// and the piece on the cylinder), every rail point 1 from the edge and square to it,
        /// each foot on its own face (on the side plane at or above the seam, on the cylinder
        /// below it).
        #[test]
        fn a_foot_crossing_a_narrow_face_s_seam_mid_edge_rolls_onto_the_next_face() {
            use crate::curve::curve::Curve;
            use crate::primitive::api_curves::{create_arc, create_line_segment};
            use crate::sweep::api_brep::create_linear_sweep;
            let line = |a: [f64; 3], b: [f64; 3]| {
                Curve::from(
                    create_line_segment(
                        Point3::new(a[0], a[1], a[2]),
                        Point3::new(b[0], b[1], b[2]),
                    )
                    .unwrap(),
                )
            };
            let mut k = fixed_kernel();
            let z0 = -5.0;
            let profile = [
                line([5.0, -5.0, z0], [40.0, -5.0, z0]),
                line([40.0, -5.0, z0], [40.0, 30.0, z0]),
                line([40.0, 30.0, z0], [0.0, 30.0, z0]),
                line([0.0, 30.0, z0], [0.0, 0.0, z0]),
                Curve::from(create_arc(Point3::new(5.0, 0.0, z0), 5.0, 180.0, 270.0).unwrap()),
            ];
            let refs: Vec<Option<&Curve>> = profile.iter().map(Some).collect();
            let slab =
                create_linear_sweep(&mut k, &refs, Vec3::new(0.0, 0.0, 1.0), 55.0, true).unwrap();
            // the cutter in the plane x = -10, (y, z): the top line y = 0.5 + 0.1 z, the ends
            // z + 0.1 y = 0 and 40.4, a bottom below the slab
            let (y0, y1) = (0.5 / 1.01, 4.54 / 1.01);
            let cut = [
                [y0, -0.1 * y0],
                [y1, 40.4 - 0.1 * y1],
                [-20.0, 42.4],
                [-20.0, 2.0],
            ];
            let cutter: Vec<Curve> = (0..cut.len())
                .map(|i| {
                    let (a, b) = (cut[i], cut[(i + 1) % cut.len()]);
                    line([-10.0, a[0], a[1]], [-10.0, b[0], b[1]])
                })
                .collect();
            let refs: Vec<Option<&Curve>> = cutter.iter().map(Some).collect();
            let cutter =
                create_linear_sweep(&mut k, &refs, Vec3::new(1.0, 0.0, 0.0), 70.0, true).unwrap();
            let mut b =
                crate::boolean::api_brep::boolean_intersection(&mut k, slab, cutter).unwrap();
            assert!(closed(&b));
            let on_top = |p: Point3| (p.y - 0.5 - 0.1 * p.z).abs() < 1e-6;
            let edges: Vec<EdgeId> = crate::topology::brep::p1::edges(&b, None)
                .unwrap()
                .into_iter()
                .filter(|&e| {
                    along_edge(&k, &b, e)
                        .iter()
                        .all(|p| p.x.abs() < 1e-9 && on_top(*p))
                })
                .collect();
            assert_eq!(edges.len(), 1, "{edges:?}");
            let top = face_holding(&k, &b, |bx| {
                bx.min().x.abs() < 1e-6
                    && (bx.max().x - 40.0).abs() < 1e-6
                    && (bx.min().y - y0).abs() < 1e-6
                    && (bx.max().y - y1).abs() < 1e-6
            });
            assert_eq!(top.len(), 1);
            let original = edge::curve(&b, edges[0]).unwrap().unwrap().clone();
            chamfer_setbacks(&mut k, &mut b, &edges, &[[1.0, 1.0]], &top).unwrap();
            assert!(closed(&b));
            let faces = setback_faces(&k, &b);
            assert_eq!(
                faces.len(),
                2,
                "the strip's chamfer and the piece on the cylinder"
            );
            let chamfers: Vec<FaceId> = faces.iter().map(|f| f.0).collect();
            let on_end =
                |p: Point3| (p.z + 0.1 * p.y).abs() < 1e-6 || (p.z + 0.1 * p.y - 40.4).abs() < 1e-6;
            let (mut on_strip, mut on_cylinder) = (0, 0);
            for &(f, bound) in &faces {
                for e in crate::topology::face::p4::edges(&b, f, None, false, None).unwrap() {
                    // a rail: on a face the chamfer was cut from (not a rib between its two
                    // faces, nor an end)
                    let others = edge::faces(&b, e, None).unwrap();
                    if others.iter().any(|o| *o != f && chamfers.contains(o)) {
                        continue;
                    }
                    let points = along_edge(&k, &b, e);
                    if points.iter().all(|p| on_end(*p)) {
                        continue;
                    }
                    let tol = edge::tolerance(&b, e).unwrap() + bound + 1e-9;
                    for p in points {
                        let (c, t) = nearest_on(&k, std::slice::from_ref(&original), p);
                        let arm = p - c;
                        assert!((arm.length() - 1.0).abs() <= tol, "{p:?}: {}", arm.length());
                        assert!(arm.dot(t).abs() <= tol, "{p:?} not square to the edge");
                        // each foot on its own face, on the face's side of the edge (the
                        // mirror feet, C - (1, 0, 0) and C - (0, -1, 0.1) / sqrt(1.01), lie on
                        // the same surfaces' continuations past the edge, off the faces)
                        if on_top(p) {
                            assert!((arm.x - 1.0).abs() <= tol, "{p:?} not the top's own foot");
                            continue;
                        }
                        assert!(p.y <= 0.5 + 0.1 * p.z + tol, "{p:?} above the top plane");
                        if p.y >= 0.0 {
                            assert!(p.x.abs() <= tol, "{p:?} above the seam off the side");
                            let down = Vec3::new(0.0, -1.0, 0.1).unitize().unwrap();
                            assert!(
                                (arm.dot(down) - 1.0).abs() <= tol,
                                "{p:?} not the side's own foot"
                            );
                            on_strip += 1;
                        } else {
                            let axis = det::hypot(p.x - 5.0, p.y);
                            assert!(
                                (axis - 5.0).abs() <= tol && p.x >= -tol && p.x <= 5.0 + tol,
                                "{p:?} below the seam off the round"
                            );
                            on_cylinder += 1;
                        }
                    }
                }
            }
            assert!(
                on_strip >= 9 && on_cylinder >= 9,
                "{on_strip} {on_cylinder}"
            );
        }

        /// zhuangzard's enclosure front (tangency-labs/solidcraft#13710), in x (width), y
        /// (height) and z (depth, the front at z = 0): the side profile (depth, height) [0, 0],
        /// [60, 0], [60, 40], [20, 40], [0, 15] swept 120 across, meeting the 100 x 40 front
        /// outline whose top corners are rounds of 10 swept along the depth. The slanted face
        /// runs from height 15 at the front to 40 at depth 20; the edges it shares with the top,
        /// the two rounds and the two sides are one tangent chain.
        fn enclosure_front(k: &mut Kernel) -> Brep {
            enclosure_front_with(k, 10.0)
        }

        /// [`enclosure_front`] with rounds of radius `r` at the outline's top corners (about
        /// (+-(50 - r), 40 - r)).
        fn enclosure_front_with(k: &mut Kernel, r: f64) -> Brep {
            enclosure_profiled(
                k,
                r,
                &[
                    [0.0, 0.0],
                    [60.0, 0.0],
                    [60.0, 40.0],
                    [20.0, 40.0],
                    [0.0, 15.0],
                ],
            )
        }

        /// The front outline (rounds of `r` at its top corners) swept along the depth, meeting
        /// the side profile `side` ((depth, height) points) swept across.
        fn enclosure_profiled(k: &mut Kernel, r: f64, side: &[[f64; 2]]) -> Brep {
            use crate::curve::curve::Curve;
            use crate::primitive::api_curves::{create_arc, create_line_segment};
            use crate::sweep::api_brep::create_linear_sweep;
            let line = |a: [f64; 3], b: [f64; 3]| {
                Curve::from(
                    create_line_segment(
                        Point3::new(a[0], a[1], a[2]),
                        Point3::new(b[0], b[1], b[2]),
                    )
                    .unwrap(),
                )
            };
            // the side profile in the plane x = -60: (depth, height) -> (x, height, depth)
            let curves: Vec<Curve> = (0..side.len())
                .map(|i| {
                    let (a, b) = (side[i], side[(i + 1) % side.len()]);
                    line([-60.0, a[1], a[0]], [-60.0, b[1], b[0]])
                })
                .collect();
            let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
            let profile =
                create_linear_sweep(k, &refs, Vec3::new(1.0, 0.0, 0.0), 120.0, true).unwrap();
            // the front outline in the plane z = -10, its top corners rounds of r
            let z = -10.0;
            let c = 50.0 - r;
            let h = 40.0 - r;
            let outline = [
                line([-50.0, 0.0, z], [50.0, 0.0, z]),
                line([50.0, 0.0, z], [50.0, h, z]),
                Curve::from(create_arc(Point3::new(c, h, z), r, 0.0, 90.0).unwrap()),
                line([c, 40.0, z], [-c, 40.0, z]),
                Curve::from(create_arc(Point3::new(-c, h, z), r, 90.0, 180.0).unwrap()),
                line([-50.0, h, z], [-50.0, 0.0, z]),
            ];
            let refs: Vec<Option<&Curve>> = outline.iter().map(Some).collect();
            let front =
                create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), 80.0, true).unwrap();
            crate::boolean::api_brep::boolean_intersection(k, profile, front).unwrap()
        }

        /// The enclosure front sloped the other way: its side profile (depth, height) [36, 0],
        /// [60, 0], [60, 40], [4, 40], the slanted face z = 36 - 0.8 y with the material behind
        /// it, meeting the top at depth 4 and the bottom at 36, and the sides and rounds as the
        /// enclosure front's; the side vertices are again V = (+-50, 30, 12).
        fn enclosure_back_sloped(k: &mut Kernel, r: f64) -> Brep {
            enclosure_profiled(k, r, &[[36.0, 0.0], [60.0, 0.0], [60.0, 40.0], [4.0, 40.0]])
        }

        /// The back-sloped enclosure's slanted face and its chain of five edges (the top, the
        /// rounds, the sides; not the edge on the bottom face).
        fn back_sloped_chain(k: &Kernel, b: &Brep) -> (FaceId, Vec<EdgeId>) {
            let slant = face_holding(k, b, |bx| {
                (bx.min().z - 4.0).abs() < 1e-6
                    && (bx.max().z - 36.0).abs() < 1e-6
                    && bx.min().y.abs() < 1e-6
                    && (bx.max().y - 40.0).abs() < 1e-6
            });
            assert_eq!(slant.len(), 1);
            let slant = slant[0];
            let bottom = face_holding(k, b, |bx| {
                bx.min().y.abs() < 1e-6 && bx.max().y.abs() < 1e-6
            });
            assert_eq!(bottom.len(), 1);
            let chain: Vec<EdgeId> = crate::topology::face::p4::edges(b, slant, None, false, None)
                .unwrap()
                .into_iter()
                .filter(|&e| !edge::faces(b, e, None).unwrap().contains(&bottom[0]))
                .collect();
            assert_eq!(chain.len(), 5, "{chain:?}");
            (slant, chain)
        }

        /// The enclosure front's slanted face and its chain of five edges (the top, the two
        /// rounds of radius `r`, the two sides; not the edge on the front face).
        fn front_chain(k: &Kernel, b: &Brep) -> (FaceId, Vec<EdgeId>) {
            let slant = face_holding(k, b, |bx| {
                bx.min().z.abs() < 1e-6
                    && (bx.max().z - 20.0).abs() < 1e-6
                    && (bx.min().y - 15.0).abs() < 1e-6
                    && (bx.max().y - 40.0).abs() < 1e-6
            });
            assert_eq!(slant.len(), 1);
            let slant = slant[0];
            let front_face = face_holding(k, b, |bx| {
                bx.min().z.abs() < 1e-6 && bx.max().z.abs() < 1e-6
            });
            assert_eq!(front_face.len(), 1);
            let chain: Vec<EdgeId> = crate::topology::face::p4::edges(b, slant, None, false, None)
                .unwrap()
                .into_iter()
                .filter(|&e| !edge::faces(b, e, None).unwrap().contains(&front_face[0]))
                .collect();
            assert_eq!(chain.len(), 5, "{chain:?}");
            (slant, chain)
        }

        /// A part whose slanted face's chain is chamfered: how to make it, its chain (the
        /// slanted face and its five edges), the face its chain's ends lie on (found again on
        /// the chamfered body), the slanted plane (a point and its normal) and the rounds'
        /// radius.
        struct SlantedChain {
            make: fn(&mut Kernel, f64) -> Brep,
            chain: fn(&Kernel, &Brep) -> (FaceId, Vec<EdgeId>),
            end_face: fn(&Extent3d) -> bool,
            slant: (Point3, Vec3),
            r: f64,
        }

        /// The enclosure front with rounds of `r` ([`enclosure_front_with`]).
        fn enclosure(r: f64) -> SlantedChain {
            SlantedChain {
                make: enclosure_front_with,
                chain: front_chain,
                end_face: |bx| bx.min().z.abs() < 1e-6 && bx.max().z.abs() < 1e-6,
                // through (height 15, depth 0) and (40, 20)
                slant: (
                    Point3::new(0.0, 15.0, 0.0),
                    Vec3::new(0.0, 20.0, -25.0).unitize().unwrap(),
                ),
                r,
            }
        }

        fn chain_holds_its_setbacks(r: f64, sizes: &[[f64; 2]], chamfer_faces: usize) {
            slanted_chain_holds_its_setbacks(&enclosure(r), sizes, chamfer_faces);
        }

        /// The enclosure front's slanted top front chain (rounds of radius `r`) chamfered by
        /// setbacks `sizes` (the first along the slanted face, the second along the top, the
        /// rounds and the sides): the solid closes, with `chamfer_faces` chamfers of setbacks by
        /// their definition, and every point of their rails, on the straight edges, the rounds
        /// and the roll-over pieces alike, lies its setback from the chain (from the nearest
        /// point of the original edges, where the line to it is square to the edge) to the
        /// face's certified bound and the rail's tolerance; every join between them is within the
        /// solvers' 3D tolerance (the corner code refuses a join farther apart).
        /// Each foot lies on its own face as the part had it: a rail point on a side plane
        /// (|x| = 50) at or below the seam y = 40 - r, one on a round at or above it (the plane's
        /// line in a station plane past the seam meets the setback circle twice, once on the
        /// side face and once past the seam: the piece's foot is the first).
        fn slanted_chain_holds_its_setbacks(
            part: &SlantedChain,
            sizes: &[[f64; 2]],
            chamfer_faces: usize,
        ) {
            let r = part.r;
            for &d in sizes {
                let mut k = fixed_kernel();
                let mut b = (part.make)(&mut k, r);
                assert!(closed(&b));
                let (slant, chain) = (part.chain)(&k, &b);
                let originals: Vec<crate::curve::curve::Curve> = chain
                    .iter()
                    .map(|&e| edge::curve(&b, e).unwrap().unwrap().clone())
                    .collect();
                chamfer_setbacks(&mut k, &mut b, &chain, &[d; 5], &[slant; 5]).unwrap();
                assert!(closed(&b), "{d:?}: not closed");
                // (the chain's end face as the chamfered body numbers it)
                let front_face = face_holding(&k, &b, part.end_face);
                assert_eq!(front_face.len(), 1);
                let faces = setback_faces(&k, &b);
                assert_eq!(
                    faces.len(),
                    chamfer_faces,
                    "{d:?}: the chamfers of setbacks"
                );
                let chamfers: Vec<FaceId> = faces.iter().map(|f| f.0).collect();
                let (at, n) = part.slant;
                let on_slant = |p: Point3| (p - at).dot(n).abs() < 1e-6;
                let (mut on_rounds, mut on_straight) = (0, 0);
                for &(f, bound) in &faces {
                    for e in crate::topology::face::p4::edges(&b, f, None, false, None).unwrap() {
                        // a rail: the chamfer's edge on a face it was cut from (not a rib between
                        // two chamfers, nor an end on the front face)
                        let others = edge::faces(&b, e, None).unwrap();
                        if others
                            .iter()
                            .any(|o| *o != f && (chamfers.contains(o) || front_face.contains(o)))
                        {
                            continue;
                        }
                        let tol = edge::tolerance(&b, e).unwrap() + bound + 1e-9;
                        for p in along_edge(&k, &b, e) {
                            let (c, t) = nearest_on(&k, &originals, p);
                            let want = if on_slant(p) { d[0] } else { d[1] };
                            let arm = p - c;
                            assert!(
                                (arm.length() - want).abs() <= tol,
                                "{d:?}: {p:?} is {} from the chain, not {want}",
                                arm.length()
                            );
                            assert!(
                                arm.dot(t).abs() <= tol,
                                "{d:?}: {p:?} not square to the edge"
                            );
                            // on its own face: below the seam a foot is on a side plane, past
                            // it on a round's cylinder (the other root on the side plane's
                            // continuation past the seam is on neither)
                            if !on_slant(p) && p.y < 40.0 - 1e-6 {
                                let seam = 40.0 - r;
                                if p.y <= seam {
                                    assert!(
                                        (p.x.abs() - 50.0).abs() <= tol,
                                        "{d:?}: {p:?} below the seam off the side face"
                                    );
                                } else {
                                    let axis = det::hypot(p.x.abs() - (50.0 - r), p.y - seam);
                                    assert!(
                                        (axis - r).abs() <= tol,
                                        "{d:?}: {p:?} past the seam off the round"
                                    );
                                }
                            }
                            if (p.x.abs() - (50.0 - r)) > 1e-3 && p.y > 40.0 - r + 1e-3 {
                                on_rounds += 1;
                            } else {
                                on_straight += 1;
                            }
                        }
                    }
                }
                assert!(
                    on_rounds >= 18 && on_straight >= 18,
                    "{d:?}: {on_rounds} {on_straight}"
                );
            }
        }

        /// The enclosure front's chain, rounds of 10, chamfered by 0.8 and 0.8, and by 0.8 along
        /// the slanted face and 0.6 elsewhere. At the side vertices V = (+-50, 30, 12) the side
        /// face and the cylinder are tangent along the seam x = +-50, y = 30, off V's station
        /// plane (normal (0, 1, 0.8)): the round's cylinder foot crosses the seam ε = 0.0499523
        /// rad (0.6: 0.0374719) before V (200 (1 - cos ε) + 156.25 tan² ε = d²), and at V lies
        /// off the side face by the cylinder's sag over its drop h = 0.8 d / sqrt(1.64) below
        /// the seam, R - sqrt(R² - h²) ≈ h² / 20 = 0.0125 (0.6: 0.0070), far above the 3D
        /// tolerance 4e-5: the Join is deferred, the round rolls over onto the side face from
        /// the crossing to V's plane, and the Join's shared section at V is the side chamfer's,
        /// its slant foot V + 0.8 (±1, 0, 0) (the slanted face's setback) and its side foot
        /// V + d (0, -0.8, 1) / sqrt(1.64). At the top vertices the seam (along z) lies in the
        /// station plane: no piece. Seven
        /// chamfers of setbacks: the chain's five edges (two sides, two rounds, the top) one
        /// each, and one roll-over piece on each round at its side vertex. Before the deferral
        /// the Join ended on the seam, where the two chamfers' rails cross it at stations
        /// whose sections lie 0.034 apart (the round's crossing ε before V against the side
        /// chamfer's at V's plane), past the tolerance: the corner's edges were refused
        /// (`CornerPatchNotMade(EdgeGeometryNotCalculated)`).
        #[test]
        fn the_enclosure_front_chain_chamfered_by_setbacks_holds_them_at_every_station() {
            chain_holds_its_setbacks(10.0, &[[0.8, 0.8], [0.8, 0.6]], 7);
        }

        /// The boundary of the deferral: setbacks 0.064, whose sag at the side vertices,
        /// h² / 20 with h = 0.8 · 0.064 / sqrt(1.64) = 0.039981, is 7.99e-5, twice the 3D
        /// tolerance 4e-5. Before the deferral the Join ended where the rails cross the seam,
        /// at stations whose sections differ by more than the sag (in the plane–cylinder–plane
        /// family the gap is at least sqrt 2 times the sag, 2.75 times at the slant 0.8: about
        /// 2.2e-4), past the tolerance: the corner's edges were refused
        /// (`CornerPatchNotMade(EdgeGeometryNotCalculated)`). Deferred, it closes with seven
        /// chamfers of setbacks as above (five edges, a piece on each round).
        #[test]
        fn the_enclosure_front_chain_just_past_the_sag_tolerance_is_deferred_and_closes() {
            chain_holds_its_setbacks(10.0, &[[0.064, 0.064]], 7);
        }

        /// Between the deferral's true boundary and 0.064: setbacks 0.05, whose sag at the side
        /// vertices, h² / 20 with h = 0.8 · 0.05 / sqrt(1.64) = 0.031235, is 4.878e-5, 1.22
        /// times the 3D tolerance 4e-5 (the boundary is h² / 20 = 4e-5, d = 0.045277): deferred.
        /// The round's cylinder foot crosses the seam ε = 0.0031235 rad before V (200 (1 - cos
        /// ε) + 156.25 tan² ε = d²), so each round's roll-over piece runs over that sliver of the
        /// round, an arc of 0.0400 of the edge (|C′| = sqrt(100 sin² θ + 164 cos² θ) over
        /// θ ∈ [π - ε, π]); seven chamfers of setbacks (five edges, a piece on each round).
        #[test]
        fn the_enclosure_front_chain_with_a_sliver_of_a_piece_is_deferred_and_closes() {
            chain_holds_its_setbacks(10.0, &[[0.05, 0.05]], 7);
        }

        /// The other direction: the back-sloped enclosure's chain chamfered by 0.8 and 0.8. At
        /// V = (-50, 30, 12) the station plane's normal is the edges' tangent (0, 1, -0.8), and
        /// on the side plane the foot square to it, into the material, is V + 0.8 (0, 0.8, 1) /
        /// sqrt(1.64) = (-50, 30.49976, 12.62470): past the seam, so the side edge's foot stays
        /// on the round's cylinder past the vertex (from the side edge's height 30 - 0.49976 =
        /// 29.50024, where it crosses the seam, to V), while the round is native there, its foot
        /// (-40 - 10 cos ε, 30 + 10 sin ε, 12 + 12.5 sin ε) with 200 (1 - cos ε) + 156.25 sin² ε
        /// = 0.64, ε = 0.0499903: (-49.98751, 30.49970, 12.62462), the sag 0.0125 from the
        /// side's.
        /// Deferred the other way round: the side chamfer rolls onto the cylinder. Seven
        /// chamfers of setbacks (five edges, a piece on each side edge), each foot on its own
        /// face.
        #[test]
        fn the_back_sloped_chain_s_side_feet_stay_on_the_rounds_past_the_vertex_and_close() {
            let part = SlantedChain {
                make: enclosure_back_sloped,
                chain: back_sloped_chain,
                end_face: |bx| bx.min().y.abs() < 1e-6 && bx.max().y.abs() < 1e-6,
                slant: (
                    Point3::new(0.0, 40.0, 4.0),
                    Vec3::new(0.0, 0.8, 1.0).unitize().unwrap(),
                ),
                r: 10.0,
            };
            slanted_chain_holds_its_setbacks(&part, &[[0.8, 0.8]], 7);
        }

        /// The chain with the sides chamfered by 0.8 along the slanted face and 0.6 down the side
        /// faces, the top and the rounds by 0.8 and 0.8: at the side vertices the Join is
        /// deferred (the round's foot at V, 0.8 from the edge on the cylinder, and the side
        /// chamfer's, 0.6 on the side face, lie 0.2 and more apart), and the round's roll-over
        /// piece, 0.8 from the edge on the side face, would end on V's plane 0.2 from the side
        /// chamfer's foot, 0.6 down: the two do not meet. Refused, typed, naming the setbacks
        /// (the native side chamfer's 0.8 and 0.6 against the round's 0.8 and 0.8).
        #[test]
        fn a_deferred_join_of_unequal_setbacks_is_refused_naming_them() {
            let mut k = fixed_kernel();
            let mut b = enclosure_front(&mut k);
            let (slant, chain) = front_chain(&k, &b);
            let sizes: Vec<[f64; 2]> = chain
                .iter()
                .map(|&e| {
                    if along_edge(&k, &b, e)
                        .iter()
                        .all(|p| (p.x.abs() - 50.0).abs() < 1e-9)
                    {
                        [0.8, 0.6]
                    } else {
                        [0.8, 0.8]
                    }
                })
                .collect();
            assert_eq!(sizes.iter().filter(|s| s[1] == 0.6).count(), 2);
            let err =
                chamfer_setbacks(&mut k, &mut b, &chain, &sizes, &[slant; 5]).expect_err("refused");
            let mut at = Some(&err);
            let mut found = None;
            while let Some(e) = at {
                if let Some(&crate::error::blend::BlendFailure::DeferredJoinSetbacksDiffer {
                    native,
                    other,
                }) = e.blend_failure()
                {
                    found = Some((native, other));
                }
                at = e.cause();
            }
            assert_eq!(found, Some(([0.8, 0.6], [0.8, 0.8])), "{err:?}");
        }

        /// A plate 10 long, 1 thick and 5 tall (x, y, z from the origin), its two long top
        /// edges (y = 0 and y = 1 at z = 5) chamfered by setbacks `top` along the top face and
        /// 0.3 down each side, every corner bevelled: each chamfer's band on the top is the
        /// strip `top` wide beside its edge, so the two bands overlap by `2 top - 1` where that
        /// is positive. The session's result, its error info's no-room reason and the fit it
        /// names.
        #[allow(clippy::type_complexity)] // a test's tuple
        fn plate_top_chamfered(
            top: f64,
        ) -> (
            Result<()>,
            Option<crate::blend::fillet_executive::NoRoomReason>,
            Option<crate::blend::fillet_executive::FitSize<EdgeId>>,
            Kernel,
            Brep,
        ) {
            plate_top_chamfered_along(top, false)
        }

        /// [`plate_top_chamfered`], the sizes given along each edge's side face instead (0.3
        /// first, along the side, then `top` along the top): the same chamfers, each edge's
        /// rails taken the other way round.
        #[allow(clippy::type_complexity)] // a test's tuple
        fn plate_top_chamfered_along(
            top: f64,
            along_side: bool,
        ) -> (
            Result<()>,
            Option<crate::blend::fillet_executive::NoRoomReason>,
            Option<crate::blend::fillet_executive::FitSize<EdgeId>>,
            Kernel,
            Brep,
        ) {
            let mut k = fixed_kernel();
            let mut b = crate::primitive::api_primitives::create_box(
                &mut k,
                Point3::new(0.0, 0.0, 0.0),
                10.0,
                1.0,
                5.0,
            )
            .unwrap();
            let rims: Vec<EdgeId> = crate::topology::brep::p1::edges(&b, None)
                .unwrap()
                .into_iter()
                .filter(|&e| {
                    let at = along_edge(&k, &b, e);
                    at.iter().all(|q| (q.z - 5.0).abs() < 1e-9)
                        && (at.iter().all(|q| q.y.abs() < 1e-9)
                            || at.iter().all(|q| (q.y - 1.0).abs() < 1e-9))
                })
                .collect();
            assert_eq!(rims.len(), 2);
            let top_face = face_holding(&k, &b, |x| x.min().z > 5.0 - 1e-9);
            assert_eq!(top_face.len(), 1);
            let (sizes, along) = if along_side {
                let sides: Vec<FaceId> = rims
                    .iter()
                    .map(|&e| {
                        let y = along_edge(&k, &b, e)[0].y;
                        let side = face_holding(&k, &b, |x| {
                            (x.min().y - y).abs() < 1e-9 && (x.max().y - y).abs() < 1e-9
                        });
                        assert_eq!(side.len(), 1);
                        side[0]
                    })
                    .collect();
                (vec![[0.3, top]; 2], sides)
            } else {
                (vec![[top, 0.3]; 2], vec![top_face[0]; 2])
            };
            let mut s = FilletSession::new(&mut k, &mut b).unwrap();
            s.prepare_setback_chamfers(&k, &rims, &sizes, &along)
                .unwrap();
            s.create_corners(&k, None).unwrap();
            for corner in s.fillet_corners().unwrap() {
                s.set_corner_bevel(corner, true).unwrap();
            }
            let done = s.do_filleting(&mut k, None);
            let why = s.error_info().no_room_reason();
            let fit = s.fit_size();
            drop(s);
            (done, why, fit, k, b)
        }

        /// The plate's chamfers of setbacks 0.6 along the top: the bands overlap on it by
        /// 2 (0.6) - 1 = 0.2, refused as today's chamfers whose bands overlap are (no room:
        /// `BandsOverlap`), not built, naming the fit the planar bands give it: a chamfer of
        /// setbacks has no ball, so a scale, under the gap over the widths, 1 / 1.2 (by the
        /// thousand tolerances the bands keep apart, a hundredth at most).
        #[test]
        fn setback_bands_overlapping_on_a_shared_face_are_refused() {
            let (done, why, fit, _, _) = plate_top_chamfered(0.6);
            assert!(done.is_err(), "the bands overlap by 0.2");
            assert_eq!(
                why,
                Some(crate::blend::fillet_executive::NoRoomReason::BandsOverlap)
            );
            let fit = fit.expect("the planar bands name the fit");
            assert_eq!(fit.kind, crate::blend::fillet_executive::FitKind::Scale);
            assert!(
                fit.size < 1.0 / 1.2 && fit.size > 1.0 / 1.2 - 0.01,
                "{}",
                fit.size
            );
        }

        /// The plate's chamfers of setbacks 0.45 along the top: the bands are 1 - 2 (0.45) = 0.1
        /// apart, and the plate is built: closed, two chamfers of setbacks, each cutting off a
        /// right triangle of legs 0.45 and 0.3 along the 10 of the plate, so its volume is
        /// 10 · 1 · 5 - 2 · (0.45 · 0.3 / 2) · 10 = 48.65.
        #[test]
        fn setback_bands_apart_on_a_shared_face_are_built() {
            let (done, why, _, k, mut b) = plate_top_chamfered(0.45);
            done.unwrap();
            assert_eq!(why, None);
            assert!(closed(&b));
            assert_eq!(setback_faces(&k, &b).len(), 2);
            let v = volume(&k, &mut b);
            assert!((v - 48.65).abs() < 1e-6, "{v}");
        }

        /// The overlapping plate with its sizes given along the side faces, each edge's rails
        /// the other way round: the same bands, refused alike, naming the same scale.
        #[test]
        fn setback_bands_overlapping_given_along_the_other_face_are_refused_alike() {
            let (done, why, fit, _, _) = plate_top_chamfered_along(0.6, true);
            assert!(done.is_err(), "the bands overlap by 0.2");
            assert_eq!(
                why,
                Some(crate::blend::fillet_executive::NoRoomReason::BandsOverlap)
            );
            let fit = fit.expect("the planar bands name the fit");
            assert_eq!(fit.kind, crate::blend::fillet_executive::FitKind::Scale);
            assert!(
                fit.size < 1.0 / 1.2 && fit.size > 1.0 / 1.2 - 0.01,
                "{}",
                fit.size
            );
        }

        /// A chain whose exact section's offsets (#25592) take it is not routed (#13710): a ball of
        /// radius 10 cut at z = 5, the part below kept, its rim (a plane and a sphere, one turn
        /// about the axis) chamfered by distances 1 and 1. The exact section's offsets put the
        /// feet a chord 1 from the rim on both faces, as the chamfer of setbacks would, so the
        /// chain is routed nowhere and makes no chamfer of setbacks, and the body is the whole
        /// turn's Pappus volume, 3510.1200237, as `ball_rim_chamfered_by_setbacks_1_and_1`
        /// derives it.
        #[test]
        fn a_rim_the_exact_section_takes_is_not_routed() {
            let mut k = fixed_kernel();
            let ball = crate::primitive::api_primitives::create_partial_sphere(
                &mut k,
                Point3::new(0.0, 0.0, 0.0),
                10.0,
                0.0,
                360.0,
            )
            .unwrap();
            let below = crate::primitive::api_primitives::create_box(
                &mut k,
                Point3::new(-20.0, -20.0, -20.0),
                40.0,
                40.0,
                25.0,
            )
            .unwrap();
            let mut b =
                crate::boolean::api_brep::boolean_intersection(&mut k, ball, below).unwrap();
            let rim: Vec<EdgeId> = crate::topology::brep::p1::edges(&b, None)
                .unwrap()
                .into_iter()
                .filter(|&e| {
                    along_edge(&k, &b, e)
                        .iter()
                        .all(|q| (q.z - 5.0).abs() < 1e-9)
                })
                .collect();
            assert_eq!(rim.len(), 1);
            let top = face_holding(&k, &b, |x| {
                (x.min().z - 5.0).abs() < 1e-9 && (x.max().z - 5.0).abs() < 1e-9
            });
            let mut s = FilletSession::new(&mut k, &mut b).unwrap();
            s.prepare_chamfers_along(&k, &rim, &[ChamferSize::Distances([1.0, 1.0])], &[top[0]])
                .unwrap();
            assert!(s.setbacks_routed().is_empty());
            assert!(s.setbacks_kept().is_empty());
            s.create_corners(&k, None).unwrap();
            s.do_filleting(&mut k, None).unwrap();
            drop(s);
            assert!(closed(&b));
            assert!(setback_faces(&k, &b).is_empty());
            let v = volume(&k, &mut b);
            assert!((v - 3_510.120_023_7).abs() < 1e-6, "{v}");
        }

        /// A chain all in setbacks' exact class stays today's offsets, which are its setbacks
        /// exactly (#13710): the plate's two top edges, each between two planes at 90 degrees,
        /// chamfered by distances 0.45 and 0.3 are routed nowhere, make no chamfer of setbacks,
        /// and take off 2 (0.45 · 0.3 / 2) 10: 48.65 left.
        #[test]
        fn a_chain_all_between_planes_keeps_its_offsets() {
            let mut k = fixed_kernel();
            let mut b = crate::primitive::api_primitives::create_box(
                &mut k,
                Point3::new(0.0, 0.0, 0.0),
                10.0,
                1.0,
                5.0,
            )
            .unwrap();
            let rims: Vec<EdgeId> = crate::topology::brep::p1::edges(&b, None)
                .unwrap()
                .into_iter()
                .filter(|&e| {
                    let at = along_edge(&k, &b, e);
                    at.iter().all(|q| (q.z - 5.0).abs() < 1e-9)
                        && (at.iter().all(|q| q.y.abs() < 1e-9)
                            || at.iter().all(|q| (q.y - 1.0).abs() < 1e-9))
                })
                .collect();
            let top = face_holding(&k, &b, |x| x.min().z > 5.0 - 1e-9);
            let mut s = FilletSession::new(&mut k, &mut b).unwrap();
            s.prepare_chamfers_along(
                &k,
                &rims,
                &[ChamferSize::Distances([0.45, 0.3]); 2],
                &[top[0]; 2],
            )
            .unwrap();
            assert!(s.setbacks_routed().is_empty());
            assert!(s.setbacks_kept().is_empty());
            s.create_corners(&k, None).unwrap();
            for corner in s.fillet_corners().unwrap() {
                s.set_corner_bevel(corner, true).unwrap();
            }
            s.do_filleting(&mut k, None).unwrap();
            drop(s);
            assert!(closed(&b));
            assert!(setback_faces(&k, &b).is_empty());
            let v = volume(&k, &mut b);
            assert!((v - 48.65).abs() < 1e-6, "{v}");
        }

        /// The uncreased cut bar's rim with two sizes on its one tangent chain: 0.2 on the
        /// arcs (between the cut plane and the rounds' cylinders, not in setbacks' exact class)
        /// and 0.15 on the straight edges (between planes). The chain is routed as a whole,
        /// whatever its sizes, so setbacks and offsets never meet at its smooth Joins: all
        /// eight edges, one chain. Its setbacks differ at the Joins where the sizes change,
        /// and the setback path refuses it; kept, the whole chain is today's chamfer of
        /// offsets (as the caller's retry builds it), which refuses this chain too, as it did
        /// before setbacks were routed: the caller's refusal is today's.
        #[test]
        fn a_tangent_chain_of_two_sizes_is_routed_whole_and_kept_whole() {
            let slope = (22.266243 - 17.733757) / 60.0;
            let run = |kept: bool| {
                let mut k = fixed_kernel();
                let mut b = cut_bar(&mut k, slope);
                let rim = bar_rim(&k, &b);
                let straight = |e: EdgeId| {
                    let at = along_edge(&k, &b, e);
                    let (a, c) = (at[0], at[at.len() - 1]);
                    at.iter().all(|q| {
                        let t = (*q - a).dot(c - a) / (c - a).dot(c - a);
                        (a + (c - a) * t).distance(*q) < 1e-9
                    })
                };
                let sizes: Vec<ChamferSize> = rim
                    .iter()
                    .map(|&e| {
                        ChamferSize::Distances(if straight(e) {
                            [0.15, 0.15]
                        } else {
                            [0.2, 0.2]
                        })
                    })
                    .collect();
                let arcs = rim.iter().filter(|&&e| !straight(e)).count();
                assert!(arcs > 0 && arcs < rim.len());
                let keep = if kept { rim.clone() } else { Vec::new() };
                let mut s = FilletSession::new(&mut k, &mut b).unwrap();
                s.prepare_chamfers_kept(&k, &rim, &sizes, &[], &keep)
                    .unwrap();
                let routed: Vec<Vec<EdgeId>> = s.setbacks_routed().to_vec();
                s.create_corners(&k, None).unwrap();
                for corner in s.fillet_corners().unwrap() {
                    s.set_corner_bevel(corner, true).unwrap();
                }
                let done = s.do_filleting(&mut k, None);
                drop(s);
                (rim, routed, done, k, b)
            };
            let (rim, routed, done, _, _) = run(false);
            assert_eq!(routed, vec![rim.clone()]);
            assert!(done.is_err());
            let (_, routed, done, _, _) = run(true);
            assert!(routed.is_empty());
            assert!(done.is_err());
        }

        /// The chain with rounds of 6 (about (+-44, 34)) chamfered by 0.8: the sag at the side
        /// vertices is h² / 12 with h = 0.8 · 0.8 / sqrt(1.64) = 0.49976, 0.0208, deferred as
        /// for rounds of 10; seven chamfers of setbacks (five edges, a piece on each round).
        /// Before the deferral it was refused earlier still, in the rounds' trace: their last
        /// station, at V dropped on the extended edge, lies 6.7e-15 past the edge's end, which
        /// the feet's proof did not continue the end piece past (`SectionNotProved`); past
        /// that, its Join on the seam refuses as the rounds of 10 do.
        #[test]
        fn the_enclosure_front_chain_with_rounds_of_6_is_deferred_and_closes() {
            chain_holds_its_setbacks(6.0, &[[0.8, 0.8]], 7);
        }

        /// Each round of the enclosure front's chain alone (a quarter of the cylinder of radius
        /// 10 about (+-40, 30) along the depth, cut by the slanted plane: its edge an arc of an
        /// ellipse) chamfered by setbacks 0.8 and 0.8: the circle of radius 0.8 about the edge
        /// point, in the plane square to the edge, crosses the cylinder twice, once on the
        /// round's face (the slanted plane's inner side, where (p - (0, 15, 0)) . (0, 20, -25)
        /// < 0, as at the face's point (-40, 40, 30): -250) and once past the slant in the
        /// material the cut removed. A station split seeded at its ends' mean uv found the
        /// second (at s = 0.25 of the round's edge, foot 1 at z 18.67 against 20.2 beside it)
        /// and the trace never closed its span. Every rail point on the round lies on the
        /// face's side, to the face's certified bound and the rail's tolerance; the solid is
        /// closed, with chamfers of setbacks (the round's, and its run-on past its smooth end
        /// onto the side's edge).
        #[test]
        fn a_round_of_the_enclosure_front_chamfered_alone_keeps_its_feet_on_its_face() {
            let d = [0.8, 0.8];
            let n = Vec3::new(0.0, 20.0, -25.0).unitize().unwrap();
            let o = Point3::new(0.0, 15.0, 0.0);
            for side in [-1.0, 1.0] {
                let mut k = fixed_kernel();
                let mut b = enclosure_front(&mut k);
                let slant = face_holding(&k, &b, |bx| {
                    bx.min().z.abs() < 1e-6
                        && (bx.max().z - 20.0).abs() < 1e-6
                        && (bx.min().y - 15.0).abs() < 1e-6
                        && (bx.max().y - 40.0).abs() < 1e-6
                })[0];
                let round: Vec<EdgeId> =
                    crate::topology::face::p4::edges(&b, slant, None, false, None)
                        .unwrap()
                        .into_iter()
                        .filter(|&e| {
                            along_edge(&k, &b, e)
                                .iter()
                                .all(|p| p.x * side > 40.0 && p.y > 30.0)
                        })
                        .collect();
                assert_eq!(round.len(), 1, "{side}");
                chamfer_setbacks(&mut k, &mut b, &round, &[d], &[slant]).unwrap();
                assert!(closed(&b), "{side}: not closed");
                let faces = setback_faces(&k, &b);
                assert!(!faces.is_empty(), "{side}");
                let mut on_round = 0;
                for &(f, bound) in &faces {
                    for e in crate::topology::face::p4::edges(&b, f, None, false, None).unwrap() {
                        let tol = edge::tolerance(&b, e).unwrap() + bound + 1e-9;
                        for p in along_edge(&k, &b, e) {
                            let r =
                                (det::powi(p.x - 40.0 * side, 2) + det::powi(p.y - 30.0, 2)).sqrt();
                            if (r - 10.0).abs() > tol || (p - o).dot(n).abs() <= tol {
                                continue;
                            }
                            assert!((p - o).dot(n) <= tol, "{side}: {p:?} past the slant");
                            on_round += 1;
                        }
                    }
                }
                assert!(on_round >= 9, "{side}: {on_round}");
            }
        }

        /// The station of the enclosure front's round at x > 40 (the cylinder `(x − 40)² +
        /// (y − 30)² = 100` cut by the slanted plane `z = 0.8 (y − 15)`), a quarter of the way
        /// along its edge, seeded at the setback circle's other crossing of each support (the
        /// mirror root, on the far side of the edge), with setbacks 0.8 and 0.8.
        ///
        /// The feet in closed form. The edge is the ellipse `C(θ) = (40 + 10 cos θ, 30 + 10 sin
        /// θ, 12 + 8 sin θ)`, `C′ = (−10 sin θ, 10 cos θ, 8 cos θ)`. A point of the cylinder is
        /// `S = (40 + 10 cos φ, 30 + 10 sin φ, z)`; with `δ = φ − θ` and `Δz = z − C_z`,
        /// `(S − C) · C′ = 100 sin δ + 8 cos θ Δz`, so square to the edge `Δz = −12.5 sin δ / cos
        /// θ`, and `|S − C|² = 200 (1 − cos δ) + 156.25 sin² δ / cos² θ = d²`: with `x = cos δ`,
        /// `a = 156.25 / cos² θ`, `a x² + 200 x + (d² − 200 − a) = 0`, whose root near 1 gives
        /// two feet `δ = ±acos x`, mirror images through the edge. The round's own has `z > 0.8
        /// (y − 15)` (the face's side of the slanted plane, where `20 (y − 15) − 25 z < 0`). On
        /// the slanted plane the foot is `C ± d u`, `u` the unit of `n × C′` (n its normal
        /// `(0, 20, −25)`): the plane's own runs into the wedge, towards the cylinder's axis,
        /// `u · (cos θ, sin θ, 0) < 0`; the other runs off the face beyond the edge.
        ///
        /// Seeded at the mirror feet, Newton stays on them; the station must decide the branch
        /// (each foot on the wedge's side of the other support) and re-seed, ending on the
        /// round's own feet, never answering the mirror (a trace span that then never passes
        /// its test, to the 100000-point limit).
        #[test]
        fn a_round_station_seeded_at_its_mirror_feet_ends_on_the_round() {
            use crate::blend::fillet_custom_solver::surface_global_point_solve;
            use crate::blend::fillet_geom::p1::{FilletBrep, FilletSolverId};
            use crate::blend::fillet_standard_solver::p1::SolverRails;
            use crate::blend::fillet_standard_solver::setback::SetbackFs;
            use crate::geom::vector2d::Point2;
            use crate::surface::surface::Surface;
            let d = [0.8, 0.8];
            let mut k = fixed_kernel();
            let mut b = enclosure_front(&mut k);
            let slant = face_holding(&k, &b, |bx| {
                bx.min().z.abs() < 1e-6
                    && (bx.max().z - 20.0).abs() < 1e-6
                    && (bx.min().y - 15.0).abs() < 1e-6
                    && (bx.max().y - 40.0).abs() < 1e-6
            })[0];
            let round: Vec<EdgeId> = crate::topology::face::p4::edges(&b, slant, None, false, None)
                .unwrap()
                .into_iter()
                .filter(|&e| {
                    along_edge(&k, &b, e)
                        .iter()
                        .all(|p| p.x > 40.0 && p.y > 30.0)
                })
                .collect();
            assert_eq!(round.len(), 1);
            // rail 0 on the slanted plane: the edge use on its face
            let eu = b
                .edge(round[0])
                .unwrap()
                .edgeuses
                .iter()
                .copied()
                .find(|&u| {
                    let fu = eu1::faceuse(&b, u).unwrap().unwrap();
                    b.faceuse(fu).unwrap().face == Some(slant)
                })
                .unwrap();
            let mut pseudo = FilletBrep::new();
            let mut fs = SetbackFs::from_edgeuse(
                &k,
                &mut b,
                &mut pseudo,
                FilletSolverId(0),
                1e-5,
                0.1,
                0.01,
                eu,
                d,
            )
            .unwrap();
            let domains = fs.trace_domains(&k).unwrap();
            let s = fs.edge_interval.evaluate(0.25);
            let jet = fs.jet(&k, s).unwrap();
            let c = jet.point;
            let theta = det::atan2(c.y - 30.0, c.x - 40.0);
            let (ct, st) = (det::cos(theta), det::sin(theta));
            // the edge point is on the ellipse
            let ellipse = Point3::new(40.0 + 10.0 * ct, 30.0 + 10.0 * st, 12.0 + 8.0 * st);
            assert!(
                c.distance(ellipse) < 1e-9,
                "{c:?} off the ellipse {ellipse:?}"
            );
            let a = 156.25 / (ct * ct);
            let x = (-200.0
                + (det::powi(200.0f64, 2) - 4.0 * a * (d[1] * d[1] - 200.0 - a)).sqrt())
                / (2.0 * a);
            let delta = det::acos(x);
            let on_cylinder = |dl: f64| {
                let phi = theta + dl;
                Point3::new(
                    40.0 + 10.0 * det::cos(phi),
                    30.0 + 10.0 * det::sin(phi),
                    c.z - 12.5 * det::sin(dl) / ct,
                )
            };
            let face_side = |p: Point3| p.z > 0.8 * (p.y - 15.0);
            let [mut round_foot, mut round_mirror] = [on_cylinder(delta), on_cylinder(-delta)];
            if !face_side(round_foot) {
                std::mem::swap(&mut round_foot, &mut round_mirror);
            }
            assert!(face_side(round_foot) && !face_side(round_mirror));
            let tau = Vec3::new(-10.0 * st, 10.0 * ct, 8.0 * ct);
            let u = Vec3::new(0.0, 20.0, -25.0).cross(tau).unitize().unwrap();
            let radial = Vec3::new(ct, st, 0.0);
            let u = if u.dot(radial) < 0.0 { u } else { -u };
            let want = [c + u * d[0], round_foot];
            let mirror = [c - u * d[0], round_mirror];
            let guesses = [0, 1].map(|rail| {
                let support =
                    Surface::from(fs.curve_based.solver.rail(rail).unwrap().surface.clone());
                let uv: Point2 = surface_global_point_solve(
                    &k,
                    &support,
                    None,
                    &domains[rail],
                    mirror[rail],
                    1e-20,
                )
                .unwrap()[0];
                assert!(
                    support
                        .evaluate_point(&k, uv)
                        .unwrap()
                        .distance(mirror[rail])
                        < 1e-9,
                    "rail {rail}: the mirror foot is on its support"
                );
                uv
            });
            let station = fs
                .station(&k, s, guesses, &domains)
                .unwrap()
                .expect("a station");
            // the same feet given (never re-solved) are refused as beyond the edge, foot 0
            // first
            let err = fs
                .station_through(&k, s, guesses, &domains)
                .expect_err("the mirror feet are refused");
            assert!(
                matches!(
                    err.blend_failure(),
                    Some(&crate::error::blend::BlendFailure::Solver(
                        crate::error::blend::SolverFailure::SetbackFootMirrored { rail: 0, .. }
                    ))
                ),
                "{err:?}"
            );
            for rail in 0..2 {
                let p = station.feet[rail].point;
                assert!(
                    p.distance(want[rail]) < 1e-9,
                    "rail {rail}: {p:?}, not the round's {:?} (mirror {:?})",
                    want[rail],
                    mirror[rail]
                );
            }
        }

        /// The enclosure front's slanted chain chamfered by equal setbacks 0.02, small enough that
        /// no Join waits for a roll-over. At the side vertices V = (+-50, 30, 12) the round's
        /// cylinder foot leaves the cylinder face across the seam a little before V, at
        /// ε = 0.00124939 rad (200 (1 - cos ε) + 156.25 tan² ε = 0.02²), and at V it lies off the
        /// side face only by the cylinder's sag over its drop below the seam,
        /// (0.02 · 0.8 / sqrt(1.64))² / (2 · 10) = 7.8e-6, within the solvers' 3D (and zone)
        /// tolerance 4e-5, and the two chamfers' sections where their feet cross the seam lie
        /// 2.1e-5 apart, within the margin (tol + 2 tol / sin, the paths about square to the
        /// seam): `join::setback_seam_sides` defers nothing, and the Join keeps its ends where
        /// the rails cross the seam. This test guards today's result
        /// (it passes without the deferral): a closed solid with one chamfer of setbacks per
        /// edge, five.
        /// The same chain at 0.04, between the two. The sections at the seam crossings lie
        /// about 8.4e-5 apart: not derived, the gap measured at 0.05 (1.314e-4) scaled by d², as
        /// the measured gaps of B2a's chains run. That is above the tolerance 4e-5 but within
        /// the margin the prediction carries (the built ends' errors, at least 3 tol), and
        /// the sag at V, (0.04 · 0.8 / sqrt(1.64))² / 20 = 3.1e-5, is within the tolerance:
        /// no corner's Join is deferred, and it stays on the seam, where today's path refuses
        /// it (B2a measured it so).
        #[test]
        fn the_enclosure_front_chain_between_the_tolerance_and_the_margin_keeps_today_s_join() {
            let d = [0.04, 0.04];
            let mut k = fixed_kernel();
            let mut b = enclosure_front(&mut k);
            let slant = face_holding(&k, &b, |bx| {
                bx.min().z.abs() < 1e-6
                    && (bx.max().z - 20.0).abs() < 1e-6
                    && (bx.min().y - 15.0).abs() < 1e-6
                    && (bx.max().y - 40.0).abs() < 1e-6
            })[0];
            let front_face = face_holding(&k, &b, |bx| {
                bx.min().z.abs() < 1e-6 && bx.max().z.abs() < 1e-6
            });
            let chain: Vec<EdgeId> = crate::topology::face::p4::edges(&b, slant, None, false, None)
                .unwrap()
                .into_iter()
                .filter(|&e| !edge::faces(&b, e, None).unwrap().contains(&front_face[0]))
                .collect();
            assert_eq!(chain.len(), 5);
            let mut s = FilletSession::new(&mut k, &mut b).unwrap();
            s.prepare_setback_chamfers(&k, &chain, &[d; 5], &[slant; 5])
                .unwrap();
            s.create_corners(&k, None).unwrap();
            let corners = s.fillet_corners().unwrap();
            for &corner in &corners {
                s.set_corner_bevel(corner, true).unwrap();
            }
            assert!(s.do_filleting(&mut k, None).is_err());
            for corner in corners {
                assert!(
                    !s.corner(corner).unwrap().deferred_join,
                    "{corner:?} deferred"
                );
            }
        }

        #[test]
        fn the_enclosure_front_chain_with_setbacks_below_the_seams_sag_is_joined_on_the_seams() {
            let d = [0.02, 0.02];
            let mut k = fixed_kernel();
            let mut b = enclosure_front(&mut k);
            let slant = face_holding(&k, &b, |bx| {
                bx.min().z.abs() < 1e-6
                    && (bx.max().z - 20.0).abs() < 1e-6
                    && (bx.min().y - 15.0).abs() < 1e-6
                    && (bx.max().y - 40.0).abs() < 1e-6
            })[0];
            let front_face = face_holding(&k, &b, |bx| {
                bx.min().z.abs() < 1e-6 && bx.max().z.abs() < 1e-6
            });
            assert_eq!(front_face.len(), 1);
            let chain: Vec<EdgeId> = crate::topology::face::p4::edges(&b, slant, None, false, None)
                .unwrap()
                .into_iter()
                .filter(|&e| !edge::faces(&b, e, None).unwrap().contains(&front_face[0]))
                .collect();
            assert_eq!(chain.len(), 5);
            chamfer_setbacks(&mut k, &mut b, &chain, &[d; 5], &[slant; 5]).unwrap();
            assert!(closed(&b));
            assert_eq!(setback_faces(&k, &b).len(), 5);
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
}
