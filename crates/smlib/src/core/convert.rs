//! solidcore's B-rep to and from the C API's flat arrays ([`crate::flat`]): ports of
//! `capi/src/smlib_flat.cpp`, so a body converts exactly as it does through the C++ kernel.
//! - [`to_arrays`]: `FlatFromBrep` (SmBrep, through `SmBrepData::FromBrep`, to arrays): the same
//!   ids, the same face, edge and vertex order (`GetFaces`, `GetEdges`), analytic kinds with
//!   ranges in radians, NURBS as splines, SMLib's own UV trims and tolerances.
//! - [`from_arrays`]: `BrepFromFlat` (`Validate`, `FlatToBrepData`, then
//!   `SmBrep::MakeTopologyFromData`, healing unless the arrays say SMLib wrote them).
//!
//! Tolerances differ from the C++ on purpose: `to_arrays` writes the B-rep's own tolerance as
//! TOLERANCE, not the largest of its entities', and `from_arrays` takes the B-rep's and the faces'
//! from the edges' and vertices' own ([`own_tolerances`]). Each entity keeps its tolerance across
//! the kernels instead of every one taking the largest at each crossing.
//!
//! A face whose surface is not a B-spline kind (an offset) exports a B-spline in its place, as
//! `FlatFromBrep` does, but fitted within half the face's own tolerance rather than half the
//! body's largest (#21926): an implicit offset gets the kernel's certified net, proved within it
//! at every parameter, where that net has no `C0` knot inside it; any other surface
//! `SmSurface::ApproximateSurface`'s fit, checked at samples: along a knot where the surface
//! steps, within twice that, the face's own tolerance.
//!
//! [`from_arrays`] also runs the capi's `PutEnclosingShellsFirst` ([`put_enclosing_shells_first`],
//! an addition to SmuConvert): a bounded region of several shells starts its list at the shell
//! `SmShell::IsInnerShellOf` shows enclosing the others, whatever order the arrays gave.

// The SmBrepData records are filled field by field, as FlatToBrepData fills them after ReSet.
#![allow(clippy::field_reassign_with_default)]

use cad_geom::det::DetMath;
use std::borrow::Cow;
use std::collections::HashMap;

use solidcore::curve::curve::p1::ApproximateCurveOptions;
use solidcore::curve::curve::{Curve, CurveKind};
use solidcore::curve::ellipse::{Ellipse, EllipseOptions};
use solidcore::curve::line::Line;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::geom::extent1d::Extent1d;
use solidcore::geom::extent2d::Extent2d;
use solidcore::geom::object::ObjectRef;
use solidcore::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use solidcore::nurbs::b_spline_surface::{BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData};
use solidcore::nurbs::crv_basic::Curve as NurbCurve;
use solidcore::nurbs::math::{CPoint, NOW, NOZ};
use solidcore::nurbs::srf_basic::Surface as NurbSurface;
use solidcore::offset::offset_executive::written_net;
use solidcore::query::brep::{BoundingBoxOptions, calculate_bounding_box};
use solidcore::query::face::p1::calculate_shell_bounding_box;
use solidcore::surface::ball_patch::BallPatch;
use solidcore::surface::cone::Cone;
use solidcore::surface::plane::Plane;
use solidcore::surface::sphere::Sphere;
use solidcore::surface::surface::{Surface, SurfaceKind};
use solidcore::surface::torus::{Torus, TorusOptions};
use solidcore::topology::brep::p1 as bl;
use solidcore::topology::brep::p10::{HEALER_VERSION, MakeTopologyOptions, TopologyEnv, make_topology_from_data};
use solidcore::topology::brep_data::{
    BrepData, DataSourceType, EdgeData, EuData, FaceData, FaceuseData, Keyed, LoopData, NO_OBJECT, RegionData, ShellData, UNDEF_ULONG, UNSURE,
    VertexData,
};
use solidcore::topology::brep_data_write::FromBrepEnv;
use solidcore::topology::topology::NotifyRecords;
use solidcore::topology::{Brep, EdgeId, EdgeuseId, FaceId, ShellId, VertexId, edge, shell, vertex};
use solidcore::{EntityRef, Kernel, Point2, Point3, SolidError, Vec3};
use solidcore_ops::face_surface::AnalyticSupport;
use solidcore_ops::pcurve::drop_unsupported_knots;

use crate::flat::*;
use crate::import::Arrays;
use crate::{Error, Result};

use super::{Body, answer, run, with_body, with_own_body};

// ---- shared ------------------------------------------------------------------------------------

/// A solidcore error from `call`.
fn sc(call: &'static str) -> impl Fn(SolidError) -> Error {
    move |e| Error::Solidcore(format!("{call}: {e}"))
}

/// [`sc`] of a kernel error that comes with its call ([`written_net::Called`]).
fn called((call, e): (&'static str, SolidError)) -> Error {
    sc(call)(e)
}

/// The arrays (or the body) are not what the conversion can carry: SMLib's `SM_ERR`.
fn bad(what: &str) -> Error {
    Error::Solidcore(format!("flat arrays: {what}"))
}

fn get<T: Copy>(v: &[T], i: usize) -> Result<T> {
    v.get(i).copied().ok_or_else(|| bad("index past its array"))
}

fn get3(v: &[f64], i: usize) -> Result<Vec3> {
    let at = |k: usize| i.checked_mul(3).and_then(|j| j.checked_add(k)).map_or_else(|| Err(bad("index past its array")), |j| get(v, j));
    Ok(Vec3::new(at(0)?, at(1)?, at(2)?))
}

fn idx(x: i64) -> Result<usize> {
    usize::try_from(x).map_err(|_| bad("negative index"))
}

fn count(n: usize) -> Result<i64> {
    i64::try_from(n).map_err(|_| bad("count"))
}

fn index_u64(x: u64) -> Result<usize> {
    usize::try_from(x).map_err(|_| bad("index"))
}

/// `SM_DEG2RAD`.
fn deg2rad(d: f64) -> f64 {
    d * (std::f64::consts::PI / 180.0)
}

/// `SM_RAD2DEG`.
fn rad2deg(r: f64) -> f64 {
    r * (180.0 / std::f64::consts::PI)
}

/// `SnapSMLibAngularBoundaryDeg`.
fn snap_angular_boundary_deg(degrees: f64) -> f64 {
    for quarter in -4..=4 {
        let boundary = 90.0 * f64::from(quarter);
        if (degrees - boundary).abs() <= 1.0e-9 {
            return boundary;
        }
    }
    degrees
}

/// `UsdRadiansToSMLibDegrees`.
fn radians_to_smlib_degrees(radians: f64) -> f64 {
    snap_angular_boundary_deg(rad2deg(radians))
}

/// `SM_INFINITE_PARAMETER`.
const INFINITE_PARAMETER: f64 = 1_234_567.0;
/// `SM_EFF_ZERO`.
const EFF_ZERO: f64 = 1.0e-12;
/// `SM_IS_INFINITE`.
fn is_infinite(a: f64) -> bool {
    a.abs() == INFINITE_PARAMETER || a.abs() == 1111.111
}

/// The flat arrays' writer: every array id, empty until written.
struct Out(Arrays);

impl Out {
    fn new() -> Out {
        let mut a = Arrays::default();
        for id in 1..=WIRE_EDGE_NURBS_FORM {
            a.ints.insert(id, Vec::new());
        }
        for id in TOLERANCE..=VERTEX_TOLERANCE {
            a.reals.insert(id, Vec::new());
        }
        Out(a)
    }
    fn i(&mut self, id: i32) -> &mut Vec<i64> {
        self.0.ints.entry(id).or_default()
    }
    fn r(&mut self, id: i32) -> &mut Vec<f64> {
        self.0.reals.entry(id).or_default()
    }
    fn r3(&mut self, id: i32, p: Vec3) {
        self.r(id).extend([p.x, p.y, p.z]);
    }
}

/// The arrays of one edge family (edges or wire edges), by id (`EdgeArraysOut`).
struct EdgeIds {
    ty: i32,
    range: i32,
    count: i32,
    order: i32,
    cvs: i32,
    knots: i32,
    weights: i32,
    circle_center: i32,
    circle_axis: i32,
    circle_ref: i32,
    circle_y_axis: i32,
    circle_radius: i32,
    line_origin: i32,
    line_direction: i32,
    ellipse_center: i32,
    ellipse_axis: i32,
    ellipse_ref: i32,
    ellipse_y_axis: i32,
    ellipse_x: i32,
    ellipse_y: i32,
    form: i32,
    vertices: i32,
}

const EDGES: EdgeIds = EdgeIds {
    ty: EDGE_CURVE_TYPE,
    range: EDGE_RANGE,
    count: EDGE_NURBS_VERTEX_COUNT,
    order: EDGE_NURBS_ORDER,
    cvs: EDGE_NURBS_CVS,
    knots: EDGE_NURBS_KNOTS,
    weights: EDGE_NURBS_WEIGHTS,
    circle_center: EDGE_CIRCLE_CENTER,
    circle_axis: EDGE_CIRCLE_AXIS,
    circle_ref: EDGE_CIRCLE_REF_DIRECTION,
    circle_y_axis: EDGE_CIRCLE_Y_AXIS,
    circle_radius: EDGE_CIRCLE_RADIUS,
    line_origin: EDGE_LINE_ORIGIN,
    line_direction: EDGE_LINE_DIRECTION,
    ellipse_center: EDGE_ELLIPSE_CENTER,
    ellipse_axis: EDGE_ELLIPSE_AXIS,
    ellipse_ref: EDGE_ELLIPSE_REF_DIRECTION,
    ellipse_y_axis: EDGE_ELLIPSE_Y_AXIS,
    ellipse_x: EDGE_ELLIPSE_X_RADIUS,
    ellipse_y: EDGE_ELLIPSE_Y_RADIUS,
    form: EDGE_NURBS_FORM,
    vertices: EDGE_VERTICES,
};

const WIRE_EDGES: EdgeIds = EdgeIds {
    ty: WIRE_EDGE_CURVE_TYPE,
    range: WIRE_EDGE_RANGE,
    count: WIRE_EDGE_NURBS_VERTEX_COUNT,
    order: WIRE_EDGE_NURBS_ORDER,
    cvs: WIRE_EDGE_NURBS_CVS,
    knots: WIRE_EDGE_NURBS_KNOTS,
    weights: WIRE_EDGE_NURBS_WEIGHTS,
    circle_center: WIRE_EDGE_CIRCLE_CENTER,
    circle_axis: WIRE_EDGE_CIRCLE_AXIS,
    circle_ref: WIRE_EDGE_CIRCLE_REF_DIRECTION,
    circle_y_axis: WIRE_EDGE_CIRCLE_Y_AXIS,
    circle_radius: WIRE_EDGE_CIRCLE_RADIUS,
    line_origin: WIRE_EDGE_LINE_ORIGIN,
    line_direction: WIRE_EDGE_LINE_DIRECTION,
    ellipse_center: WIRE_EDGE_ELLIPSE_CENTER,
    ellipse_axis: WIRE_EDGE_ELLIPSE_AXIS,
    ellipse_ref: WIRE_EDGE_ELLIPSE_REF_DIRECTION,
    ellipse_y_axis: WIRE_EDGE_ELLIPSE_Y_AXIS,
    ellipse_x: WIRE_EDGE_ELLIPSE_X_RADIUS,
    ellipse_y: WIRE_EDGE_ELLIPSE_Y_RADIUS,
    form: WIRE_EDGE_NURBS_FORM,
    vertices: WIRE_EDGE_VERTICES,
};

const CURVE_NURBS_I: i64 = CURVE_NURBS as i64;
const CURVE_LINE_I: i64 = CURVE_LINE as i64;
const CURVE_CIRCLE_I: i64 = CURVE_CIRCLE as i64;
const CURVE_ELLIPSE_I: i64 = CURVE_ELLIPSE as i64;
const SURFACE_NURBS_I: i64 = SURFACE_NURBS as i64;
const SURFACE_PLANE_I: i64 = SURFACE_PLANE as i64;
const SURFACE_CYLINDER_I: i64 = SURFACE_CYLINDER as i64;
const SURFACE_CONE_I: i64 = SURFACE_CONE as i64;
const SURFACE_SPHERE_I: i64 = SURFACE_SPHERE as i64;
const SURFACE_TORUS_I: i64 = SURFACE_TORUS as i64;
const SURFACE_BALL_PATCH_I: i64 = SURFACE_BALL_PATCH as i64;

/// The `SmBSplineCurve` part of a curve that is one (`IsKindOf(SmBSplineCurve_TYPE)`), with its
/// NURB (`GetOrCreateGwNurbPointer`: a lazy line or conic makes it on a copy); `None` for the
/// other kinds. The kernel's [`Curve::bspline_part`], its failure named by the call that made
/// the NURB.
pub(super) fn bspline_curve_part<'c>(k: &Kernel, c: &'c Curve) -> Result<Option<Cow<'c, BSplineCurve>>> {
    let call = match c.kind() {
        CurveKind::Line(_) => "SmLine::GetOrCreateGwNurbPointer",
        CurveKind::Ellipse(_) => "SmEllipse::MakeNurb",
        CurveKind::Hyperbola(_) => "SmHyperbola::MakeNurb",
        CurveKind::Parabola(_) => "SmParabola::MakeNurb",
        _ => "SmCurve::GetOrCreateGwNurbPointer",
    };
    c.bspline_part(k).map_err(sc(call))
}

/// The `SmBSplineSurface` part of a surface that is one (`IsKindOf(SmBSplineSurface_TYPE)`), its
/// NURB made first (`GetOrCreateGwNurbPointer`); `None` for the other kinds.
pub(super) fn bspline_surface_part<'s>(k: &Kernel, s: &'s Surface) -> Result<Option<&'s BSplineSurface>> {
    Ok(match s.kind_with_nurb(k).map_err(sc("SmSurface::GetOrCreateGwNurbPointer"))? {
        SurfaceKind::BSpline(b) => Some(b),
        // A procedural round (solidcore#2274) and a Ball corner's
        // patch (solidcore#2319, `fixes.fillet_blend_corner`) are their nets, as the fork casts them
        // to `SmBSplineSurface`: the face goes out as that NURBS, exactly.
        SurfaceKind::BallPatch(bp) => Some(bp.net()),
        SurfaceKind::ProceduralBlend(pb) => Some(pb.net()),
        SurfaceKind::Plane(p) => Some(p.base()),
        SurfaceKind::Cone(c) => Some(c.rev().base()),
        SurfaceKind::Sphere(s) => Some(s.base().base()),
        SurfaceKind::Torus(t) => Some(t.base().base()),
        SurfaceKind::SurfOfRevolution(r) => Some(r.base()),
        SurfaceKind::SurfOfExtrusion(e) => Some(e.base()),
        _ => None,
    })
}

// ---- export: FlatFromBrep ----------------------------------------------------------------------

/// `body` as the flat arrays the C API exports (`FlatFromBrep`).
pub(crate) fn to_arrays(body: &Body) -> Result<Arrays> {
    with_body("FlatFromBrep", body, |k, b| Ok(flat_from_brep(k, b)))?
}

/// [`to_arrays`] of a body made to read a file's trims from: the trims it builds raise their
/// edges by upstream's sampled distance, not a proved one, through
/// [`solidcore::Kernel::with_sampled_trim_raise`], which restores the proved raise after the
/// call: proving every trim of every face a file translates cost many times the translation.
/// The body is a sheet made only for this call ([`crate::pcurves`]), so the token over this
/// thread's work stops it ([`with_own_body`]): a work limit there stops a trim whose edge never
/// drops onto its surface within the tolerance (#20575).
pub(crate) fn to_arrays_sampled_trims(body: &Body) -> Result<Arrays> {
    with_own_body("FlatFromBrep", body, |k, b| Ok(k.with_sampled_trim_raise(|k| flat_from_brep(k, b))))?
}

/// One NURBS curve's arrays (`smu_AddSmBSplineCurve3d`, `smu_AddSmBSplineCurve2d`): counts and
/// orders, cartesian control points of `dim` coordinates, knots and weights.
struct NurbsOut<'a> {
    count: &'a mut Vec<i64>,
    order: &'a mut Vec<i64>,
    cvs: &'a mut Vec<f64>,
    knots: &'a mut Vec<f64>,
    weights: &'a mut Vec<f64>,
}

/// `smu_AddSmBSplineCurve3d`: the curve's NURB, its control points made cartesian.
fn add_bspline_curve_3d(nurb: &NurbCurve, o: NurbsOut<'_>) -> Result<()> {
    let (mut knots, mut cpts) = (nurb.knots().to_vec(), nurb.cpts().to_vec());
    drop_unsupported_knots(nurb.degree(), &mut knots, &mut cpts);
    o.count.push(count(cpts.len())?);
    o.order.push(count(nurb.degree())?.saturating_add(1));
    o.knots.extend(knots);
    for p in &cpts {
        let (mut x, mut y, mut z, mut w) = (p.x, p.y, p.z, 1.0);
        if p.w != NOW {
            x /= p.w;
            y /= p.w;
            z /= p.w;
            w = p.w;
        }
        o.cvs.extend([x, y, z]);
        o.weights.push(w);
    }
    Ok(())
}

/// The NURB of a B-spline part (`GetOrCreateGwNurbPointer`, NULL being `SM_ERR`).
fn nurb_of(part: &BSplineCurve) -> Result<&NurbCurve> {
    part.gw_nurb().ok_or_else(|| bad("a B-spline curve without its NURB"))
}

/// `smu_AddSmBSplineCurve2d`: an edgeuse's UV trim; `None` appends the empty curve. `remap` maps
/// the knots from the edge's interval `[remap[0], remap[1]]` onto `[remap[2], remap[3]]`,
/// `affine` the face's NURBS (u, v) onto the arrays' plane (u, v). Where the edgeuse runs
/// against its edge the trim is then reversed by t ↦ −t (points and knots in reverse order), as
/// the import writes it: negation is exact, so the export's reversal back gives the knots
/// unchanged. Reversing about the domain (a + b − t, `N_CrvReverse`) moved interior knots by an
/// ulp each way, and a body that came back through its record never had the same trims twice.
fn add_bspline_curve_2d(o: &mut Out, trim: Option<&NurbCurve>, same: bool, remap: Option<[f64; 4]>, affine: Option<[f64; 6]>) -> Result<()> {
    let Some(nurb) = trim else {
        o.i(EDGEUSE_NURBS_VERTEX_COUNT).push(0);
        o.i(EDGEUSE_NURBS_ORDER).push(0);
        return Ok(());
    };
    let (mut knots, mut cpts) = (nurb.knots().to_vec(), nurb.cpts().to_vec());
    drop_unsupported_knots(nurb.degree(), &mut knots, &mut cpts);
    o.i(EDGEUSE_NURBS_VERTEX_COUNT).push(count(cpts.len())?);
    o.i(EDGEUSE_NURBS_ORDER).push(count(nurb.degree())?.saturating_add(1));
    let knot = |k: f64| match remap {
        Some(r) if k == r[1] => r[3],
        Some(r) => r[2] + (k - r[0]) / (r[1] - r[0]) * (r[3] - r[2]),
        None => k,
    };
    if same {
        o.r(EDGEUSE_NURBS_KNOTS).extend(knots.iter().map(|k| knot(*k)));
    } else {
        o.r(EDGEUSE_NURBS_KNOTS).extend(knots.iter().rev().map(|k| -knot(*k)));
    }
    let points: Vec<_> = if same { cpts.iter().collect() } else { cpts.iter().rev().collect() };
    for p in points {
        let (mut x, mut y, mut w) = (p.x, p.y, 1.0);
        if p.w != NOW {
            x /= p.w;
            y /= p.w;
            w = p.w;
        }
        if let Some(a) = affine {
            let ax = a[0] + a[1] * x + a[2] * y;
            y = a[3] + a[4] * x + a[5] * y;
            x = ax;
        }
        o.r(EDGEUSE_NURBS_CVS).extend([x, y]);
        o.r(EDGEUSE_NURBS_WEIGHTS).push(w);
    }
    Ok(())
}

/// `smu_AddSmBSplineSurface`: a surface's NURB, control points U-major and cartesian. A knot
/// vector without extent is `SM_ERR`.
fn add_bspline_surface(o: &mut Out, nurb: &NurbSurface) -> Result<()> {
    let (u, v) = (nurb.u_knots(), nurb.v_knots());
    let spans = |k: &[f64]| matches!((k.first(), k.last()), (Some(a), Some(b)) if a < b);
    if !spans(u) || !spans(v) {
        return Err(bad("NURBS surface has degenerate knots and can't be converted"));
    }
    let nv = nurb.m().saturating_add(1);
    // A knot of multiplicity above degree + 1 carries a row (column) of control points with no
    // support, which the record refuses: both go, and the surface is the same.
    let (mut u, mut v) = (u.to_vec(), v.to_vec());
    let mut rows: Vec<_> = nurb.rows().collect();
    if rows.iter().any(|row| row.len() != nv) {
        return Err(bad("NURBS surface net"));
    }
    drop_unsupported_knots(nurb.p(), &mut u, &mut rows);
    let mut columns: Vec<usize> = (0..nv).collect();
    drop_unsupported_knots(nurb.q(), &mut v, &mut columns);
    o.i(FACE_NURBS_U_VERTEX_COUNT).push(count(rows.len())?);
    o.i(FACE_NURBS_V_VERTEX_COUNT).push(count(columns.len())?);
    o.i(FACE_NURBS_U_ORDER).push(count(nurb.p())?.saturating_add(1));
    o.i(FACE_NURBS_V_ORDER).push(count(nurb.q())?.saturating_add(1));
    o.r(FACE_NURBS_U_KNOTS).extend(u);
    o.r(FACE_NURBS_V_KNOTS).extend(v);
    for row in rows {
        for p in columns.iter().filter_map(|&c| row.get(c)) {
            let (mut x, mut y, mut z, mut w) = (p.x, p.y, p.z, 1.0);
            if p.w != NOW {
                w = p.w;
                x /= w;
                y /= w;
                z /= w;
            }
            o.r3(FACE_NURBS_CVS, Vec3::new(x, y, z));
            o.r(FACE_NURBS_WEIGHTS).push(w);
        }
    }
    Ok(())
}

/// `smu_CompactLocalIndex`: a BrepData index less the sorted removed indices below it.
fn compact_index(i: u64, removed: &[u64]) -> Result<i64> {
    let below = removed.partition_point(|&r| r < i);
    count(index_u64(i)?.saturating_sub(below))
}

/// `EdgeCurveAsBSpline`: an edge curve's B-spline part, else its approximation within
/// `approx_tol` over the edge interval (`ApproximateCurve`); `None` when it has neither.
fn edge_curve_as_bspline<'c>(k: &Kernel, c: &'c Curve, ivl: &Extent1d, approx_tol: f64) -> Result<Option<Cow<'c, BSplineCurve>>> {
    if let Some(part) = bspline_curve_part(k, c)? {
        return Ok(Some(part));
    }
    let Ok(approx) = c.approximate_curve(k, &[ivl.min(), ivl.max()], approx_tol, &ApproximateCurveOptions::default()) else {
        return Ok(None);
    };
    Ok(bspline_curve_part(k, &approx.curve)?.map(|p| Cow::Owned(p.clone_exact())))
}

/// `BuildAnalyticEdgeCurve`: the curve the import builds for a line (unbounded,
/// `center + s * axis`), circle or ellipse (over `[d_min, d_max]` degrees, its NURBS parameter
/// then set to that interval with its notification, `EditParameterization`).
fn build_analytic_edge_curve(k: &Kernel, ty: i64, d_min: f64, d_max: f64, center: Point3, axis: Vec3, refd: Vec3, r1: f64, r2: f64) -> Result<Curve> {
    analytic_edge_curve(k, ty, d_min, d_max, center, axis, refd, r1, r2).map_err(|(call, e)| sc(call)(e))
}

/// [`build_analytic_edge_curve`] with solidcore's own error, and the call that gave it.
#[allow(clippy::too_many_arguments)] // BuildAnalyticEdgeCurve's
fn analytic_edge_curve(
    k: &Kernel,
    ty: i64,
    d_min: f64,
    d_max: f64,
    center: Point3,
    axis: Vec3,
    refd: Vec3,
    r1: f64,
    r2: f64,
) -> std::result::Result<Curve, (&'static str, SolidError)> {
    if ty == CURVE_LINE_I {
        return Ok(Curve::from(Line::create_canonical(center, axis)));
    }
    let mut placement = Axis2Placement::default();
    placement.set_canonical(center, refd, axis.cross(refd)).map_err(|e| ("SmAxis2Placement::SetCanonical", e))?;
    let degrees = Extent1d::from_min_max(d_min, d_max);
    let mut e = if ty == CURVE_CIRCLE_I {
        Ellipse::create_canonical_circle(k, &placement, r1, Some(&degrees), None).map_err(|e| ("SmCircle::CreateCanonical", e))?
    } else {
        Ellipse::create_canonical(k, &placement, r1, r2, Some(&degrees), None).map_err(|e| ("SmEllipse::CreateCanonical", e))?
    };
    e.edit_parameterization(k, &degrees, true, None).map_err(|e| ("SmEllipse::EditParameterization", e))?;
    Ok(Curve::from(e))
}

/// How one edge's curve is exported (`EdgeExport`).
#[derive(Clone, Copy)]
struct EdgeExport {
    ty: i64,
    /// The exported range: radians for circles and ellipses.
    lo: f64,
    hi: f64,
    /// The imported edge's interval, in SMLib units (degrees for circles and ellipses).
    sm_lo: f64,
    sm_hi: f64,
    center: Point3,
    axis: Vec3,
    refd: Vec3,
    /// A circle's or ellipse's own Y axis.
    y_axis: Vec3,
    r1: f64,
    r2: f64,
    /// The imported curve's parameter is an affine image of the edge's.
    affine: bool,
}

const NURBS_EXPORT: EdgeExport = EdgeExport {
    ty: CURVE_NURBS_I,
    lo: 0.0,
    hi: 0.0,
    sm_lo: 0.0,
    sm_hi: 0.0,
    center: Vec3::new(0.0, 0.0, 0.0),
    axis: Vec3::new(0.0, 0.0, 0.0),
    refd: Vec3::new(0.0, 0.0, 0.0),
    y_axis: Vec3::new(0.0, 0.0, 0.0),
    r1: 0.0,
    r2: 0.0,
    affine: false,
};

/// `ClassifyEdgeCurve`: a circle, ellipse or line kept as its kind when the curve the import
/// builds from it ([`build_analytic_edge_curve`]) matches it pointwise at the edge's ends and
/// along the STEP parameter; anything else NURBS. A curve whose STEP parameter runs against its
/// NURBS one goes with its axis reversed and its range negated. A call that returns a status
/// other than success makes the edge NURBS, as there ([`answer`]); any other solidcore error
/// fails the export. A circle also needs its NURBS to pass the import's circle test
/// ([`circle_test_finds`]), so the import's circle test does not refuse an edge written as a
/// circle; a circle the test cannot find, such as an arc under about 1e-6 of its radius, goes as
/// its NURBS.
fn classify_edge_curve(k: &Kernel, c: Option<&Curve>, ivl: &Extent1d) -> Result<EdgeExport> {
    let Some(c) = c else { return Ok(NURBS_EXPORT) };
    let e = classify(k, c, ivl).map_err(sc("ClassifyEdgeCurve"))?.unwrap_or(NURBS_EXPORT);
    if e.ty == CURVE_CIRCLE_I {
        let part = bspline_curve_part(k, c)?.ok_or_else(|| bad("a conic that is not a B-spline"))?;
        if !circle_test_finds(k, &part)? {
            return Ok(NURBS_EXPORT);
        }
    }
    Ok(e)
}

/// Whether SMLib's own circle test (`SmCircle::IsNurbCurveCircle`) finds a circle in `nurbs`. The
/// import refuses a circle edge whose NURBS fails it ([`make_edge_curve`]); the export writes such
/// an edge as its NURBS ([`classify_edge_curve`]).
fn circle_test_finds(k: &Kernel, nurbs: &BSplineCurve) -> Result<bool> {
    let test = Curve::from(nurbs.clone_exact());
    Ok(answer(Ellipse::is_nurb_curve_circle(k, &test, None)).map_err(sc("SmCircle::IsNurbCurveCircle"))?.flatten().is_some())
}

/// `position`, or where its axes are too far from unit and square for a record (the kernel makes
/// conics up to about 1e-12 off, and refuses a record's frame past a few roundings), the placement
/// made again from its Z and X axes.
fn squared(position: Axis2Placement) -> Axis2Placement {
    let mut made = position;
    if position.is_orthonormal() || made.set_step_canonical(position.origin(), position.z_axis(), position.x_axis()).is_err() {
        return position;
    }
    made
}

fn classify(k: &Kernel, c: &Curve, ivl: &Extent1d) -> std::result::Result<Option<EdgeExport>, SolidError> {
    let mut e = NURBS_EXPORT;
    match c.kind() {
        CurveKind::Ellipse(el) => {
            let can = el.canonical();
            let position = squared(can.position);
            e.ty = if el.is_circle_class() { CURVE_CIRCLE_I } else { CURVE_ELLIPSE_I };
            e.center = position.origin();
            e.axis = position.z_axis();
            e.refd = position.x_axis();
            e.y_axis = position.y_axis();
            e.r1 = can.radius_x;
            e.r2 = if el.is_circle_class() { can.radius_x } else { can.radius_y };
        }
        CurveKind::Line(l) => {
            let can = l.canonical();
            e.ty = CURVE_LINE_I;
            e.center = can.point;
            e.axis = can.vector;
        }
        _ => return Ok(None),
    }
    let mut s0 = {
        let Some(x) = answer(c.convert_t_from_nurbs_to_step(k, ivl.min()))? else { return Ok(None) };
        x
    };
    let mut s1 = {
        let Some(x) = answer(c.convert_t_from_nurbs_to_step(k, ivl.max()))? else { return Ok(None) };
        x
    };
    if !s0.is_finite() || !s1.is_finite() {
        return Ok(None);
    }
    // sNew = sign * sOld + shift
    let (mut sign, mut shift) = (1.0, 0.0);
    if s0 > s1 {
        sign = -1.0;
        s0 = -s0;
        s1 = -s1;
        e.axis = Vec3::new(-e.axis.x, -e.axis.y, -e.axis.z);
        e.y_axis = Vec3::new(-e.y_axis.x, -e.y_axis.y, -e.y_axis.z);
    }
    if !(s1 > s0) {
        return Ok(None);
    }
    if e.ty == CURVE_LINE_I {
        if s0.abs() > INFINITE_PARAMETER || s1.abs() > INFINITE_PARAMETER {
            return Ok(None);
        }
        (e.lo, e.sm_lo, e.hi, e.sm_hi) = (s0, s0, s1, s1);
    } else {
        // SmCircle/SmEllipse::CreateCanonical take intervals within [-360, 360] degrees. (Not
        // in the C++: angles past a million degrees are refused, bounding the loops below.)
        if s1 - s0 > 360.0 + 1e-9 || s0.abs() > 1.0e6 || s1.abs() > 1.0e6 {
            return Ok(None);
        }
        while s1 > 360.0 + 1e-9 {
            s0 -= 360.0;
            s1 -= 360.0;
            shift -= 360.0;
        }
        while s0 < -360.0 - 1e-9 {
            s0 += 360.0;
            s1 += 360.0;
            shift += 360.0;
        }
        if s1 > 360.0 + 1e-9 {
            return Ok(None);
        }
        e.lo = deg2rad(s0);
        e.hi = deg2rad(s1);
        // exactly what the import computes
        e.sm_lo = radians_to_smlib_degrees(e.lo);
        e.sm_hi = radians_to_smlib_degrees(e.hi);
    }

    let built = {
        let Some(x) = answer(analytic_edge_curve(k, e.ty, e.sm_lo, e.sm_hi, e.center, e.axis, e.refd, e.r1, e.r2).map_err(|(_, e)| e))? else {
            return Ok(None);
        };
        x
    };
    let a = {
        let Some(x) = answer(c.evaluate_point(k, ivl.min()))? else { return Ok(None) };
        x
    };
    let b = {
        let Some(x) = answer(c.evaluate_point(k, ivl.max()))? else { return Ok(None) };
        x
    };
    let tol = conic_match_tol(e.r1, e.r2, a, b);
    let mut affine = true;
    for step in 0..=8 {
        let f = f64::from(step) / 8.0;
        // the same point by the STEP parameter of each curve
        let s_new = e.sm_lo + f * (e.sm_hi - e.sm_lo);
        let s_old = (s_new - shift) * sign;
        let t_old = {
            let Some(x) = answer(c.convert_t_from_step_to_nurbs(k, s_old))? else { return Ok(None) };
            x
        };
        let t_new = {
            let Some(x) = answer(built.convert_t_from_step_to_nurbs(k, s_new))? else { return Ok(None) };
            x
        };
        let p_old = {
            let Some(x) = answer(c.evaluate_point(k, t_old))? else { return Ok(None) };
            x
        };
        let p_new = {
            let Some(x) = answer(built.evaluate_point(k, t_new))? else { return Ok(None) };
            x
        };
        if !(p_old.distance(p_new) <= tol) {
            return Ok(None);
        }
        // the same point by each edge's NURBS parameter, affinely matched
        let q_old = {
            let Some(x) = answer(c.evaluate_point(k, ivl.min() + f * (ivl.max() - ivl.min())))? else { return Ok(None) };
            x
        };
        let q_new = {
            let Some(x) = answer(built.evaluate_point(k, e.sm_lo + f * (e.sm_hi - e.sm_lo)))? else { return Ok(None) };
            x
        };
        let d = q_old.distance(q_new);
        if (step == 0 || step == 8) && !(d <= tol) {
            return Ok(None); // the ends must match exactly as the edge's vertices do
        }
        affine = affine && d <= tol;
    }
    e.affine = affine;
    Ok(Some(e))
}

/// `WriteEdgeCurve`: one edge's kind, range and geometry. A circle or ellipse also goes with its
/// own NURBS form (`*_NURBS_FORM`), whose interval its range is.
fn write_edge_curve(k: &Kernel, o: &mut Out, ids: &EdgeIds, e: &EdgeExport, c: Option<&Curve>, ivl: &Extent1d, approx_tol: f64) -> Result<()> {
    o.i(ids.ty).push(e.ty);
    let form = e.ty == CURVE_CIRCLE_I || e.ty == CURVE_ELLIPSE_I;
    o.i(ids.form).push(i64::from(form));
    let c = c.ok_or_else(|| bad("an edge without a curve"))?;
    let nurbs = |o: &mut Out, part: &BSplineCurve| -> Result<()> {
        let (mut count, mut order, mut cvs, mut knots, mut weights) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        add_bspline_curve_3d(
            nurb_of(part)?,
            NurbsOut { count: &mut count, order: &mut order, cvs: &mut cvs, knots: &mut knots, weights: &mut weights },
        )?;
        o.i(ids.count).append(&mut count);
        o.i(ids.order).append(&mut order);
        o.r(ids.cvs).append(&mut cvs);
        o.r(ids.knots).append(&mut knots);
        o.r(ids.weights).append(&mut weights);
        Ok(())
    };
    if e.ty == CURVE_NURBS_I {
        o.r(ids.range).extend([ivl.min(), ivl.max()]);
        // SmuConvert asserts and dereferences NULL
        let part = edge_curve_as_bspline(k, c, ivl, approx_tol)?.ok_or_else(|| bad("an edge curve SMLib could not approximate"))?;
        return nurbs(o, &part);
    }
    if form {
        o.r(ids.range).extend([ivl.min(), ivl.max()]);
    } else {
        o.r(ids.range).extend([e.lo, e.hi]);
    }
    if e.ty == CURVE_LINE_I {
        o.r3(ids.line_origin, e.center);
        o.r3(ids.line_direction, e.axis);
        return Ok(());
    }
    if e.ty == CURVE_CIRCLE_I {
        o.r3(ids.circle_center, e.center);
        o.r3(ids.circle_axis, e.axis);
        o.r3(ids.circle_ref, e.refd);
        o.r3(ids.circle_y_axis, e.y_axis);
        o.r(ids.circle_radius).push(e.r1);
    } else {
        o.r3(ids.ellipse_center, e.center);
        o.r3(ids.ellipse_axis, e.axis);
        o.r3(ids.ellipse_ref, e.refd);
        o.r3(ids.ellipse_y_axis, e.y_axis);
        o.r(ids.ellipse_x).push(e.r1);
        o.r(ids.ellipse_y).push(e.r2);
    }
    // every SMLib conic is an SmBSplineCurve: its own NURBS, in edge order with the NURBS
    // edges' curves
    let part = bspline_curve_part(k, c)?.ok_or_else(|| bad("a conic that is not a B-spline"))?;
    nurbs(o, &part)
}

/// `SmFace::GetTolerance`: the face's own zone tolerance.
fn face_tolerance(b: &Brep, f: FaceId) -> Result<f64> {
    solidcore::topology::face::p2::tolerance(b, f).map_err(sc("SmFace::GetTolerance"))
}

/// `ZoneTolWithFaces`: `own` or, where larger, the B-rep's tolerance or that of a face round it.
fn zone_tol_with_faces(b: &Brep, own: f64, brep_tol: f64, faces: &[FaceId]) -> Result<f64> {
    let mut tol = own.max(brep_tol);
    for &f in faces {
        let t = face_tolerance(b, f)?;
        if t.is_finite() && t > tol {
            tol = t;
        }
    }
    Ok(tol)
}

/// The shells in `SmBrepData::FromBrep`'s order: the regions, the infinite one first, each
/// region's shells in list order.
fn shells_in_order(b: &Brep) -> Result<Vec<ShellId>> {
    let mut regions = bl::regions(b, None).map_err(sc("GetRegions"))?;
    let infinite = b.infinite_region();
    if regions.len() > 1
        && regions.first().copied() != infinite
        && let Some(i) = regions.iter().skip(1).position(|&r| Some(r) == infinite)
    {
        let r = regions.remove(i + 1);
        regions.insert(0, r);
    }
    let mut shells = Vec::new();
    for r in regions {
        shells.extend(b.region(r).map_err(sc("GetShells"))?.shells.iter().copied());
    }
    Ok(shells)
}

/// The topology identity [`BrepData::from_brep`] and [`make_topology_from_data`] name entities
/// by (upstream: their addresses): the type code and the entity's index.
pub(crate) fn key_of(e: EntityRef) -> ObjectRef {
    let (type_code, kind, i) = match e {
        EntityRef::Brep(x) => (16011, 0u64, x.index()),
        EntityRef::Region(x) => (16012, 1, x.index()),
        EntityRef::Shell(x) => (16013, 2, x.index()),
        EntityRef::Faceuse(x) => (16022, 3, x.index()),
        EntityRef::Face(x) => (16002, 4, x.index()),
        EntityRef::Loopuse(x) => (16004, 5, x.index()),
        EntityRef::Loop(x) => (16003, 6, x.index()),
        EntityRef::Edgeuse(x) => (16005, 7, x.index()),
        EntityRef::Edge(x) => (16016, 8, x.index()),
        EntityRef::Vertexuse(x) => (16006, 9, x.index()),
        EntityRef::Vertex(x) => (16021, 10, x.index()),
    };
    ObjectRef { type_code, key: ObjectKey(((kind + 1) << 32) | u64::from(i)) }
}

/// `FlatFromBrep`: `b` as flat arrays, through `SmBrepData::FromBrep`. Every edgeuse on a face
/// without a UV trim first gets SMLib's own (`GetOrCreateUVTrimCurve`); edges and wire edges,
/// vertices and point-shell vertices, edgeuses and wire edgeuses are split apart, every index
/// compacted for the split.
fn flat_from_brep(k: &mut Kernel, b: &mut Brep) -> Result<Arrays> {
    solidcore::topology::brep::create_missing_uv_trim_curves(k, b).map_err(sc("GetOrCreateUVTrimCurve"))?;
    let b: &Brep = b;

    // the BrepData; its records keep the B-rep's lists' order
    let store = AttributeStore::default();
    let records = NotifyRecords::new();
    let env = FromBrepEnv {
        attributes: &store,
        key_of: &key_of,
        records: &records,
        curve_key: &|_: EdgeId| ObjectKey(0),
        uv_curve_key: &|_: EdgeuseId| ObjectKey(0),
        surface_key: &|_: FaceId| ObjectKey(0),
    };
    let bd = BrepData::from_brep(k, b, &env, &mut Vec::new()).map_err(sc("SmBrepData::FromBrep"))?;
    let shell_ids = shells_in_order(b)?;
    let face_ids = bl::faces(b, None).map_err(sc("GetFaces"))?;
    let edge_ids = bl::edges(b, None).map_err(sc("GetEdges"))?;
    let vertex_ids = bl::vertices(b, None).map_err(sc("GetVertices"))?;
    if shell_ids.len() != bd.shells.len()
        || face_ids.len() != bd.faces.len()
        || edge_ids.len() != bd.edges.len()
        || vertex_ids.len() != bd.vertices.len()
    {
        return Err(bad("SmBrepData::FromBrep's lists differ from the B-rep's"));
    }

    // TOLERANCE is the B-rep's own tolerance, and each edge and vertex carries its own
    // (EDGE_TOLERANCE, VERTEX_TOLERANCE). Writing the largest one there instead, as SMLib's
    // `FlatFromBrep` does, makes it every entity's on import (MakeTopologyFromData raises each
    // entity to the B-rep's), so every crossing between the kernels spread the largest tolerance
    // over the body. Curves are still approximated to the largest; a face's surface is
    // approximated to its own tolerance ([`solidcore_record::brep::approximation_tolerance`]).
    let zone = written_net::max_zone_tol(b).map_err(called)?;
    let brep_tol = b.tolerance();
    let xsect = written_net::record_tolerance(b, zone);
    let approx_tol = zone / 2.0;
    let bbox = calculate_bounding_box(k, b, BoundingBoxOptions { approx: false, tight: false, expand_by_zone_tol_3d: false })
        .map_err(sc("CalculateBoundingBox"))?;

    let mut o = Out::new();
    o.r(TOLERANCE).push(xsect);
    let (lo, hi) = (bbox.min(), bbox.max());
    o.r(EXTENT).extend([lo.x, lo.y, lo.z, hi.x, hi.y, hi.z]);
    o.i(SOURCE).push(1);

    let edge_index: HashMap<EdgeId, usize> = edge_ids.iter().enumerate().map(|(i, &e)| (e, i)).collect();
    let edge_curve = |i: usize| -> Result<Option<&Curve>> { edge::curve(b, get(&edge_ids, i)?).map_err(sc("SmEdge::GetCurve")) };
    let mut exports = Vec::with_capacity(bd.edges.len());
    for (i, ed) in bd.edges.iter().enumerate() {
        exports.push(classify_edge_curve(k, edge_curve(i)?, &ed.interval)?);
    }

    // Regions
    for r in &bd.regions {
        o.i(REGION_SHELL_COUNT).push(i64::try_from(r.num_shells).map_err(|_| bad("count"))?);
        o.i(REGION_TYPE).push(i64::from(r.is_void != 0));
    }

    // Shells, wire edges and their curves, point-shell points
    let mut point_shell_vertices: Vec<u64> = Vec::new();
    let mut wire_edges: Vec<u64> = Vec::new();
    let mut wire_vertices_raw: Vec<u64> = Vec::new();
    for (sd, &s) in bd.shells.iter().zip(&shell_ids) {
        let sh = b.shell(s).map_err(sc("GetShell"))?;
        let faceuses = sh.get_faceuses().map_err(sc("SmShell::GetFaceuses"))?.len();
        let wires = shell::wire_edges(k, b, s).map_err(sc("SmShell::GetWireEdges"))?;
        let point = faceuses == 0 && wires.is_empty();
        o.i(SHELL_FACEUSE_COUNT).push(count(faceuses)?);
        o.i(SHELL_WIRE_EDGE_COUNT).push(count(wires.len())?);
        o.i(SHELL_POINT_TYPE).push(i64::from(point));
        for w in wires {
            let i = *edge_index.get(&w).ok_or_else(|| bad("a wire edge not in the B-rep"))?;
            let wd = bd.edges.get(i).ok_or_else(|| bad("wire edge record"))?;
            wire_edges.push(i as u64);
            wire_vertices_raw.extend([wd.start_vertex, wd.end_vertex]);
            write_edge_curve(k, &mut o, &WIRE_EDGES, &get(&exports, i)?, edge_curve(i)?, &wd.interval, approx_tol)?;
        }
        if point {
            let v = sh.vertex(b).map_err(sc("SmShell::GetVertex"))?.ok_or_else(|| bad("a point shell without its vertex"))?;
            point_shell_vertices.push(sd.vertex);
            let p = vertex::point(b, v).map_err(sc("SmVertex::GetPoint"))?;
            o.r3(SHELL_POINT_POSITION, p);
        }
    }
    point_shell_vertices.sort_unstable();
    wire_edges.sort_unstable();
    for v in wire_vertices_raw {
        let c = compact_index(v, &point_shell_vertices)?;
        o.i(WIRE_EDGE_VERTICES).push(c);
    }

    // Faceuses
    for fu in &bd.faceuses {
        o.i(FACEUSE_FACE).push(i64::try_from(fu.face).map_err(|_| bad("faceuse face"))?);
        o.i(FACEUSE_ORIENTATION).push(i64::from(fu.orientation == 1));
    }

    // Faces and their surfaces
    let n_loops = bd.loops.len();
    let mut loop_exports_uv = vec![false; n_loops];
    let mut loop_plane_map: Vec<Option<[f64; 6]>> = vec![None; n_loops];
    for (fd, &f) in bd.faces.iter().zip(&face_ids) {
        let surface = b.face(f).map_err(sc("GetFace"))?.surface.as_ref().ok_or_else(|| bad("a face without a surface"))?;
        // `m_lSurface >= m_vSurfaces.GetSize()`: a surface no face of the B-rep owns.
        if !usize::try_from(fd.surface).is_ok_and(|s| s < bd.surfaces.len()) {
            return Err(bad("a face whose surface its B-rep does not hold"));
        }
        let trim_type = i64::from(fd.rectangular_trim == 1);
        let ty = match surface.kind() {
            SurfaceKind::Sphere(_) => SURFACE_SPHERE_I,
            SurfaceKind::Plane(_) => SURFACE_PLANE_I,
            SurfaceKind::Cone(c) if c.is_cylinder_class() => SURFACE_CYLINDER_I,
            SurfaceKind::Cone(_) => SURFACE_CONE_I,
            SurfaceKind::Torus(_) => SURFACE_TORUS_I,
            SurfaceKind::BallPatch(_) => SURFACE_BALL_PATCH_I,
            _ => SURFACE_NURBS_I,
        };
        // A ball patch is a NURBS face (its net, range and trims) with its sphere as its
        // definition.
        let nurbs_kind = ty == SURFACE_NURBS_I || ty == SURFACE_BALL_PATCH_I;
        // A curved analytic face goes with its NURBS form, whose parameters its range and trims
        // are in; a plane's (u, v) are distances along its unit axes, an affine image of its
        // NURBS (u, v).
        let nurbs_form = !nurbs_kind && ty != SURFACE_PLANE_I;
        let mut plane_map = None;
        if let SurfaceKind::Plane(p) = surface.kind() {
            let scale = p.uv_scale();
            let mut q = [Point2::new(0.0, 0.0); 3];
            let mut ok = true;
            for (qk, at) in q.iter_mut().zip([Point2::new(0.0, 0.0), Point2::new(1.0, 0.0), Point2::new(0.0, 1.0)]) {
                match answer(surface.convert_uv_from_nurbs_to_step(k, at)).map_err(sc("SmSurface::ConvertUVFromNURBSToSTEP"))? {
                    Some(st) => *qk = Point2::new(st.x * scale.x, st.y * scale.y),
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                let [q0, q1, q2] = q;
                plane_map = Some([q0.x, q1.x - q0.x, q2.x - q0.x, q0.y, q1.y - q0.y, q2.y - q0.y]);
            }
        }
        for l in 0..fd.num_loops {
            let li = index_u64(fd.start_loop.saturating_add(l))?;
            let (Some(x), Some(m)) = (loop_exports_uv.get_mut(li), loop_plane_map.get_mut(li)) else {
                return Err(bad("face loop index is out of bounds"));
            };
            *x = nurbs_kind || nurbs_form || plane_map.is_some();
            *m = plane_map;
        }

        // face range: a NURBS (or NURBS form) face's native (u, v); an analytic surface's STEP
        // domain, angles in radians
        let d = fd.uv_domain;
        let (mut umin, mut vmin, mut umax, mut vmax) = (d.u_min(), d.v_min(), d.u_max(), d.v_max());
        if !nurbs_kind && !nurbs_form {
            let step = surface.step_uv_domain();
            if ty == SURFACE_SPHERE_I || ty == SURFACE_TORUS_I {
                (umin, vmin, umax, vmax) = (deg2rad(step.u_min()), deg2rad(step.v_min()), deg2rad(step.u_max()), deg2rad(step.v_max()));
            } else if ty == SURFACE_CYLINDER_I || ty == SURFACE_CONE_I {
                (umin, vmin, umax, vmax) = (deg2rad(step.u_min()), step.v_min(), deg2rad(step.u_max()), step.v_max());
            } else if let SurfaceKind::Plane(p) = surface.kind() {
                // plane parameters are distances along unit placement axes (SmExtent2d::Scale)
                let s = p.uv_scale();
                let scale = |x: f64, by: f64| if is_infinite(x) { x } else { x * by };
                (umin, vmin, umax, vmax) = (scale(step.u_min(), s.x), scale(step.v_min(), s.y), scale(step.u_max(), s.x), scale(step.v_max(), s.y));
            }
        }
        o.i(FACE_LOOP_COUNT).push(i64::try_from(fd.num_loops).map_err(|_| bad("count"))?);
        o.i(FACE_SURFACE_TYPE).push(ty);
        o.i(FACE_TRIM_TYPE).push(trim_type);
        o.i(FACE_NURBS_FORM).push(i64::from(nurbs_form));
        o.r(FACE_RANGE).extend([umin, vmin, umax, vmax]);

        match surface.kind() {
            SurfaceKind::Sphere(s) => {
                let pos = s.base().position();
                o.r3(FACE_SPHERE_CENTER, pos.origin());
                o.r3(FACE_SPHERE_AXIS, pos.z_axis());
                o.r3(FACE_SPHERE_REF_DIRECTION, pos.x_axis());
                o.r(FACE_SPHERE_RADIUS).push(s.radius());
            }
            SurfaceKind::Plane(p) => {
                let pos = p.position();
                o.r3(FACE_PLANE_ORIGIN, pos.origin());
                o.r3(FACE_PLANE_AXIS, pos.z_axis());
                o.r3(FACE_PLANE_REF_DIRECTION, pos.x_axis());
                o.r3(FACE_PLANE_Y_AXIS, pos.y_axis());
            }
            SurfaceKind::Cone(c) if c.is_cylinder_class() => {
                let pos = c.canonical().origin;
                o.r3(FACE_CYLINDER_ORIGIN, pos.origin());
                o.r3(FACE_CYLINDER_AXIS, pos.z_axis());
                o.r3(FACE_CYLINDER_REF_DIRECTION, pos.x_axis());
                o.r(FACE_CYLINDER_RADIUS).push(c.bot_radius());
            }
            SurfaceKind::Cone(c) => {
                let can = c.canonical();
                o.r3(FACE_CONE_ORIGIN, can.origin.origin());
                o.r3(FACE_CONE_AXIS, can.origin.z_axis());
                o.r3(FACE_CONE_REF_DIRECTION, can.origin.x_axis());
                o.r(FACE_CONE_RADIUS).push(can.radius);
                o.r(FACE_CONE_SEMI_ANGLE).push(deg2rad(can.semi_angle_deg));
            }
            SurfaceKind::Torus(t) => {
                let pos = t.base().position();
                o.r3(FACE_TORUS_ORIGIN, pos.origin());
                o.r3(FACE_TORUS_AXIS, pos.z_axis());
                o.r3(FACE_TORUS_REF_DIRECTION, pos.x_axis());
                o.r(FACE_TORUS_MAJOR_RADIUS).push(t.major_radius());
                o.r(FACE_TORUS_MINOR_RADIUS).push(t.minor_radius());
            }
            SurfaceKind::BallPatch(bp) => {
                o.i(FACE_DEFINITION_REAL_COUNT).push(4);
                o.r3(FACE_DEFINITION_REALS, bp.centre());
                o.r(FACE_DEFINITION_REALS).push(bp.radius());
            }
            _ => {}
        }
        if nurbs_form || nurbs_kind {
            // Every analytic class is an SmBSplineSurface: its own NURBS, in face order with the
            // NURBS faces' surfaces. Another surface (an offset) is approximated within half the
            // tolerance the record states for the face ([`solidcore_record::brep::approximation_tolerance`]), never the body's
            // largest (#21926); see [`written_net::written_face_surface`], which a grown solid's faces with a seam
            // got their nets from already.
            let approximated;
            let part = match bspline_surface_part(k, surface)? {
                Some(part) => part,
                None => {
                    approximated = written_net::written_face_surface(k, b, f, surface, xsect)
                        .map_err(called)?
                        .ok_or_else(|| bad("a face surface SMLib could not convert to a B-spline"))?;
                    bspline_surface_part(k, &approximated)?.ok_or_else(|| bad("an approximated face surface that is not a B-spline"))?
                }
            };
            add_bspline_surface(&mut o, part.gw_nurb().ok_or_else(|| bad("a B-spline surface without its NURB"))?)?;
        }
    }

    // Loops
    for l in &bd.loops {
        if l.loop_type == 0 && l.num_eu > 0 {
            o.i(LOOP_EDGEUSE_COUNT).push(i64::try_from(l.num_eu).map_err(|_| bad("count"))?);
            o.i(LOOP_VERTEX).push(-1);
        } else if l.loop_type == 1 && l.vertex != NO_OBJECT && l.vertex != UNDEF_ULONG {
            o.i(LOOP_EDGEUSE_COUNT).push(0);
            let c = compact_index(l.vertex, &point_shell_vertices)?;
            o.i(LOOP_VERTEX).push(c);
        } else {
            return Err(bad("incorrect loop type"));
        }
    }

    // Edgeuses connecting edges to faces; wire edges' edgeuses are removed. A pair's radial
    // entry: 1 when its top edgeuse's next is its own bottom one.
    let non_face: Vec<u64> = bd.edgeuses.iter().enumerate().filter(|(_, e)| e.eu_type != 0).map(|(i, _)| i as u64).collect();
    for (j, eu) in bd.edgeuses.iter().enumerate() {
        if eu.eu_type != 0 {
            continue;
        }
        let j = count(j)?;
        o.i(EDGEUSE_EDGE).push(compact_index(eu.edge, &wire_edges)?);
        o.i(EDGEUSE_ORIENTATION).push(i64::from(eu.orientation == 1));
        let top_next = if eu.next_eu >= 0 { eu.next_eu } else { -eu.next_eu - 1 };
        let bot_next = if eu.mate_next_eu >= 0 { eu.mate_next_eu } else { -eu.mate_next_eu - 1 };
        let top_entry = top_next == j;
        o.i(EDGEUSE_RADIAL_ENTRY).push(i64::from(top_entry));
        let next = u64::try_from(if top_entry { bot_next } else { top_next }).map_err(|_| bad("radial index"))?;
        let next = compact_index(next, &non_face)?;
        o.i(EDGEUSE_NEXT_RADIAL).push(next);

        // the UV trim, on faces whose loops carry them
        let li = index_u64(eu.loop_)?;
        let exports_uv = *loop_exports_uv.get(li).ok_or_else(|| bad("edgeuse loop index is out of bounds"))?;
        let trim = if exports_uv && eu.uv_curve != NO_OBJECT { bd.uv_curves.get(index_u64(eu.uv_curve)?) } else { None };
        let part = match trim {
            Some(t) => bspline_curve_part(k, &t.object)?,
            None => None,
        };
        let mut nurb = part.as_deref().map(nurb_of).transpose()?;
        // On an edge exported as a line, the trim's knots follow the line's parameter, or the
        // trim is dropped where that is not an affine image of the edge's (SMLib rebuilds it).
        // Circles and ellipses go out on their NURBS form, whose parameter the trims are in.
        let mut remap = None;
        let ei = index_u64(eu.edge)?;
        if nurb.is_some()
            && let Some(ex) = exports.get(ei)
            && ex.ty == CURVE_LINE_I
        {
            if ex.affine {
                let ivl = bd.edges.get(ei).ok_or_else(|| bad("edge record"))?.interval;
                remap = Some([ivl.min(), ivl.max(), ex.sm_lo, ex.sm_hi]);
            } else {
                nurb = None;
            }
        }
        let affine = loop_plane_map.get(li).copied().flatten();
        let before = o.i(EDGEUSE_NURBS_VERTEX_COUNT).len();
        if add_bspline_curve_2d(&mut o, nurb, eu.orientation == 1, remap, affine).is_err() && o.i(EDGEUSE_NURBS_VERTEX_COUNT).len() == before {
            // UV trims are optional: keep the edgeuse / trim records one to one
            o.i(EDGEUSE_NURBS_VERTEX_COUNT).push(0);
            o.i(EDGEUSE_NURBS_ORDER).push(0);
        }
    }

    // Edges (face edges; wire edges went with their shells)
    for (j, ed) in bd.edges.iter().enumerate() {
        if wire_edges.binary_search(&(j as u64)).is_ok() {
            continue;
        }
        let e = get(&edge_ids, j)?;
        let start = compact_index(ed.start_vertex, &point_shell_vertices)?;
        let end = compact_index(ed.end_vertex, &point_shell_vertices)?;
        o.i(EDGE_VERTICES).extend([start, end]);
        let faces = edge::faces(b, e, None).map_err(sc("SmEdge::GetFaces"))?;
        let own = edge::tolerance(b, e).map_err(sc("SmEdge::GetTolerance"))?;
        o.r(EDGE_TOLERANCE).push(2.0 * zone_tol_with_faces(b, own, brep_tol, &faces)?);
        write_edge_curve(k, &mut o, &EDGES, &get(&exports, j)?, edge_curve(j)?, &ed.interval, approx_tol)?;
    }

    // Vertices (point-shell vertices went with their shells)
    for (j, vd) in bd.vertices.iter().enumerate() {
        if point_shell_vertices.binary_search(&(j as u64)).is_ok() {
            continue;
        }
        o.i(VERTEX_POINT_TYPE).push(1);
        o.r3(VERTEX_POSITION, vd.point);
        let v: VertexId = get(&vertex_ids, j)?;
        let faces = vertex::faces(b, v).map_err(sc("SmVertex::GetFaces"))?;
        let own = vertex::tolerance(b, v).map_err(sc("SmVertex::GetTolerance"))?;
        o.r(VERTEX_TOLERANCE).push(2.0 * zone_tol_with_faces(b, own, brep_tol, &faces)?);
    }
    Ok(o.0)
}

// ---- import: Validate --------------------------------------------------------------------------

/// The arrays of one B-rep, read as hostile input.
struct In<'a>(&'a Arrays);

impl<'a> In<'a> {
    fn i(&self, id: i32) -> &'a [i64] {
        self.0.ints.get(&id).map_or(&[], Vec::as_slice)
    }
    fn r(&self, id: i32) -> &'a [f64] {
        self.0.reals.get(&id).map_or(&[], Vec::as_slice)
    }
}

/// What `Validate` learns about valid input (`Shape`).
#[derive(Default)]
struct Shape {
    regions: usize,
    shells: usize,
    faceuses: usize,
    faces: usize,
    loops: usize,
    edgeuses: usize,
    edges: usize,
    wire_edges: usize,
    vertices: usize,
    point_shells: usize,
    uv_curves: bool,
}

/// Below SMLib's index sentinels (`SM_NO_OBJECT`, `MakeTopologyFromData`'s 999999).
const MAX_TOPOLOGY: i64 = 999_000;
/// `NL_MAXDEG + 1`.
const MAX_ORDER: i64 = 18;
pub(crate) const MAX_VALUE: f64 = 1.0e9;
const MAX_FLAT_LEN: i64 = 1 << 27;

fn bits(v: &[i64]) -> bool {
    v.iter().all(|&x| x == 0 || x == 1)
}

fn in_range(v: &[i64], lo: i64, hi: i64) -> bool {
    v.iter().all(|&x| x >= lo && x <= hi)
}

/// `SumCounts`: the sum of non-negative counts, `None` past [`MAX_TOPOLOGY`].
fn sum_counts(v: &[i64]) -> Option<i64> {
    let mut s = 0i64;
    for &x in v {
        if !(0..=MAX_TOPOLOGY).contains(&x) {
            return None;
        }
        s += x;
        if s > MAX_TOPOLOGY {
            return None;
        }
    }
    Some(s)
}

fn has_form(form: &[i64], i: usize) -> bool {
    form.get(i) == Some(&1)
}

/// `GoodFrame`: an axis and a reference direction that span a plane.
fn good_frame(axis: &[f64], refd: &[f64], i: usize) -> bool {
    let (Ok(a), Ok(r)) = (get3(axis, i), get3(refd, i)) else { return false };
    let (la, lr) = (a.length(), r.length());
    la > 1e-12 && lr > 1e-12 && a.cross(r).length() > 1e-9 * la * lr
}

/// `GoodKnots`: `count + order` knots, non-decreasing, with a non-empty interval.
fn good_knots(k: &[f64], count: i64, order: i64) -> bool {
    let (Ok(n), Ok(o)) = (usize::try_from(count), usize::try_from(order)) else { return false };
    let Some(k) = n.checked_add(o).and_then(|m| k.get(..m)) else { return false };
    if !k.windows(2).all(|w| matches!(w, [a, b] if b >= a)) {
        return false;
    }
    matches!((o.checked_sub(1).and_then(|i| k.get(i)), k.get(n)), (Some(a), Some(b)) if a < b)
}

fn good_weights(w: &[f64]) -> bool {
    w.iter().all(|&x| x > 0.0)
}

type ValidateResult<T> = std::result::Result<T, String>;

fn surface_kind_name(t: i64) -> &'static str {
    match t {
        SURFACE_NURBS_I => "NURBS",
        SURFACE_PLANE_I => "plane",
        SURFACE_CYLINDER_I => "cylinder",
        SURFACE_CONE_I => "cone",
        SURFACE_SPHERE_I => "sphere",
        SURFACE_TORUS_I => "torus",
        SURFACE_BALL_PATCH_I => "ball patch",
        _ => "unknown",
    }
}

/// `GoodNurbsCurves`: one family of NURBS curves; with `optional`, a curve of count and order 0
/// is none.
fn good_nurbs_curves(
    what: &str,
    indices: Option<&[usize]>,
    count: &[i64],
    order: &[i64],
    cvs: &[f64],
    knots: &[f64],
    weights: &[f64],
    dim: i64,
    optional: bool,
) -> ValidateResult<()> {
    if count.len() != order.len() {
        return Err(format!("{what}: NURBS count/order length mismatch"));
    }
    let (mut points, mut knot_total) = (0i64, 0i64);
    for (idx, (&c, &o)) in count.iter().zip(order).enumerate() {
        if optional && c == 0 && o == 0 {
            continue;
        }
        if !(2..=MAX_ORDER).contains(&o) || c < o || c > MAX_FLAT_LEN {
            let report_idx = indices.and_then(|m| m.get(idx).copied()).unwrap_or(idx);
            return Err(format!("{what} {report_idx}: invalid NURBS count {c} or order {o}"));
        }
        points += c;
        knot_total += c + o;
        if points > MAX_FLAT_LEN || knot_total > MAX_FLAT_LEN {
            return Err(format!("{what}: NURBS total size exceeds limit"));
        }
    }
    if i64::try_from(cvs.len()).ok() != Some(dim * points) {
        return Err(format!("{what}: NURBS control point array length mismatch"));
    }
    if i64::try_from(knots.len()).ok() != Some(knot_total) {
        return Err(format!("{what}: NURBS knot array length mismatch"));
    }
    if !weights.is_empty() && (i64::try_from(weights.len()).ok() != Some(points) || !good_weights(weights)) {
        return Err(format!("{what}: invalid NURBS weights"));
    }
    let mut k = 0usize;
    for (idx, (&c, &o)) in count.iter().zip(order).enumerate() {
        if optional && c == 0 {
            continue;
        }
        if !knots.get(k..).is_some_and(|s| good_knots(s, c, o)) {
            let report_idx = indices.and_then(|m| m.get(idx).copied()).unwrap_or(idx);
            return Err(format!("{what} {report_idx}: invalid NURBS knot vector"));
        }
        k += (c + o) as usize;
    }
    Ok(())
}

/// One edge family's arrays (`GoodEdges`, `MakeEdgeCurve`).
struct EdgeIn<'a> {
    ty: &'a [i64],
    vertices: &'a [i64],
    range: &'a [f64],
    count: &'a [i64],
    order: &'a [i64],
    cvs: &'a [f64],
    knots: &'a [f64],
    weights: &'a [f64],
    circle_center: &'a [f64],
    circle_axis: &'a [f64],
    circle_ref: &'a [f64],
    circle_y_axis: &'a [f64],
    circle_radius: &'a [f64],
    line_origin: &'a [f64],
    line_direction: &'a [f64],
    ellipse_center: &'a [f64],
    ellipse_axis: &'a [f64],
    ellipse_ref: &'a [f64],
    ellipse_y_axis: &'a [f64],
    ellipse_x: &'a [f64],
    ellipse_y: &'a [f64],
    form: &'a [i64],
}

impl<'a> EdgeIn<'a> {
    fn new(f: &In<'a>, ids: &EdgeIds) -> EdgeIn<'a> {
        EdgeIn {
            ty: f.i(ids.ty),
            vertices: f.i(ids.vertices),
            range: f.r(ids.range),
            count: f.i(ids.count),
            order: f.i(ids.order),
            cvs: f.r(ids.cvs),
            knots: f.r(ids.knots),
            weights: f.r(ids.weights),
            circle_center: f.r(ids.circle_center),
            circle_axis: f.r(ids.circle_axis),
            circle_ref: f.r(ids.circle_ref),
            circle_y_axis: f.r(ids.circle_y_axis),
            circle_radius: f.r(ids.circle_radius),
            line_origin: f.r(ids.line_origin),
            line_direction: f.r(ids.line_direction),
            ellipse_center: f.r(ids.ellipse_center),
            ellipse_axis: f.r(ids.ellipse_axis),
            ellipse_ref: f.r(ids.ellipse_ref),
            ellipse_y_axis: f.r(ids.ellipse_y_axis),
            ellipse_x: f.r(ids.ellipse_x),
            ellipse_y: f.r(ids.ellipse_y),
            form: f.i(ids.form),
        }
    }
}

/// `GoodEdges`: an edge family's ranges against its curves.
fn good_edges(kind: &str, e: &EdgeIn<'_>, n: usize, n_vertices: usize) -> ValidateResult<()> {
    // a NURBS form is given for circles and ellipses only, one flag per edge, or for none
    if !e.form.is_empty() && (e.form.len() != n || !bits(e.form)) {
        return Err(format!("{kind}s: invalid NURBS form flags"));
    }
    for (i, (&f, &t)) in e.form.iter().zip(e.ty).enumerate() {
        if f == 1 && t != CURVE_CIRCLE_I && t != CURVE_ELLIPSE_I {
            return Err(format!("{kind} {i}: NURBS form on non-conic curve type {t}"));
        }
    }
    let Ok(last_vertex) = i64::try_from(n_vertices).map(|v| v - 1) else {
        return Err(format!("{kind}s: vertex count overflow"));
    };
    if e.ty.len() != n {
        return Err(format!("{kind}s: curve type count mismatch"));
    }
    if Some(e.vertices.len()) != n.checked_mul(2) {
        return Err(format!("{kind}s: vertex index array length mismatch"));
    }
    if Some(e.range.len()) != n.checked_mul(2) {
        return Err(format!("{kind}s: range array length mismatch"));
    }
    if !in_range(e.ty, CURVE_NURBS_I, CURVE_ELLIPSE_I) {
        return Err(format!("{kind}s: curve type out of range"));
    }
    if !in_range(e.vertices, 0, last_vertex) {
        return Err(format!("{kind}s: vertex index out of range"));
    }
    let (mut nurbs_edges, mut n_c, mut n_l, mut n_e) = (Vec::new(), 0usize, 0usize, 0usize);
    for (i, &t) in e.ty.iter().enumerate() {
        if t == CURVE_NURBS_I || has_form(e.form, i) {
            nurbs_edges.push(i);
        }
        n_c += usize::from(t == CURVE_CIRCLE_I);
        n_l += usize::from(t == CURVE_LINE_I);
        n_e += usize::from(t == CURVE_ELLIPSE_I);
    }
    if e.count.len() != nurbs_edges.len() {
        return Err(format!("{kind}s: NURBS curve count mismatch"));
    }
    good_nurbs_curves(kind, Some(&nurbs_edges), e.count, e.order, e.cvs, e.knots, e.weights, 3, false)?;
    if e.circle_center.len() != 3 * n_c
        || e.circle_axis.len() != 3 * n_c
        || e.circle_ref.len() != 3 * n_c
        || !(e.circle_y_axis.is_empty() || e.circle_y_axis.len() == 3 * n_c)
        || e.circle_radius.len() != n_c
        || e.line_origin.len() != 3 * n_l
        || e.line_direction.len() != 3 * n_l
        || e.ellipse_center.len() != 3 * n_e
        || e.ellipse_axis.len() != 3 * n_e
        || e.ellipse_ref.len() != 3 * n_e
        || !(e.ellipse_y_axis.is_empty() || e.ellipse_y_axis.len() == 3 * n_e)
        || e.ellipse_x.len() != n_e
        || e.ellipse_y.len() != n_e
    {
        return Err(format!("{kind}s: analytic curve array length mismatch"));
    }
    // Check per-edge analytic geometry and ranges in edge order so diagnostics name the exact edge.
    let (mut i_c, mut i_l, mut i_e) = (0usize, 0usize, 0usize);
    let (mut i_nurbs, mut knot) = (0usize, 0usize);
    for i in 0..n {
        let t = e.ty.get(i).copied().unwrap_or(-1);
        match t {
            CURVE_CIRCLE_I => {
                if !e.circle_radius.get(i_c).is_some_and(|&r| r > 0.0) {
                    return Err(format!("{kind} {i}: non-positive circle radius"));
                }
                if !good_frame(e.circle_axis, e.circle_ref, i_c) {
                    return Err(format!("{kind} {i}: degenerate circle frame"));
                }
                i_c += 1;
            }
            CURVE_LINE_I => {
                if !get3(e.line_direction, i_l).is_ok_and(|d| d.length() > 1e-12) {
                    return Err(format!("{kind} {i}: line direction length <= 1e-12"));
                }
                i_l += 1;
            }
            CURVE_ELLIPSE_I => {
                if !(e.ellipse_x.get(i_e).is_some_and(|&r| r > 0.0) && e.ellipse_y.get(i_e).is_some_and(|&r| r > 0.0)) {
                    return Err(format!("{kind} {i}: non-positive ellipse radius"));
                }
                if !good_frame(e.ellipse_axis, e.ellipse_ref, i_e) {
                    return Err(format!("{kind} {i}: degenerate ellipse frame"));
                }
                i_e += 1;
            }
            _ => {}
        }
        // each edge's range: non-empty; inside its NURBS curve's knot interval; at most one turn
        // for circles and ellipses (radians)
        let (Some(&lo), Some(&hi)) = (e.range.get(2 * i), e.range.get(2 * i + 1)) else {
            return Err(format!("{kind} {i}: missing range"));
        };
        if !(lo < hi) {
            return Err(format!("{kind} {i}: empty or reversed range [{lo}, {hi}]"));
        }
        if t == CURVE_NURBS_I || has_form(e.form, i) {
            let (Some(&c), Some(&o)) = (e.count.get(i_nurbs), e.order.get(i_nurbs)) else {
                return Err(format!("{kind} {i}: missing NURBS count or order"));
            };
            let (Ok(cu), Ok(ou)) = (usize::try_from(c), usize::try_from(o)) else {
                return Err(format!("{kind} {i}: negative NURBS count or order"));
            };
            let (Some(&k0), Some(&k1)) = (e.knots.get(knot + ou - 1), e.knots.get(knot + cu)) else {
                return Err(format!("{kind} {i}: missing NURBS knot bounds"));
            };
            let tol = 1e-9 * (k1 - k0).max(1.0);
            if lo < k0 - tol || hi > k1 + tol {
                return Err(format!("{kind} {i}: range [{lo}, {hi}] outside NURBS knot domain [{k0}, {k1}]"));
            }
            knot += cu + ou;
            i_nurbs += 1;
        } else if t == CURVE_CIRCLE_I || t == CURVE_ELLIPSE_I {
            // SmCircle/SmEllipse::CreateCanonical take [-360, 360] degrees
            if hi - lo > std::f64::consts::TAU + 1e-9 {
                return Err(format!("{kind} {i}: circle/ellipse span exceeds 2*pi ([{lo}, {hi}])"));
            }
            if lo.abs() > std::f64::consts::TAU * (1.0 + 1e-9) || hi.abs() > std::f64::consts::TAU * (1.0 + 1e-9) {
                return Err(format!("{kind} {i}: circle/ellipse bounds exceed [-2*pi, 2*pi] ([{lo}, {hi}])"));
            }
        } else if t == CURVE_LINE_I && (lo.abs() > INFINITE_PARAMETER || hi.abs() > INFINITE_PARAMETER) {
            // an imported line is unbounded over +-SM_INFINITE_PARAMETER
            return Err(format!("{kind} {i}: line range exceeds infinite parameter ([{lo}, {hi}])"));
        }
    }
    Ok(())
}

fn face_has_nurbs(f: &In<'_>, i: usize) -> bool {
    matches!(f.i(FACE_SURFACE_TYPE).get(i), Some(&(SURFACE_NURBS_I | SURFACE_BALL_PATCH_I))) || has_form(f.i(FACE_NURBS_FORM), i)
}

/// `Validate`: every check the build relies on; `Err(reason)` naming the failing invariant and
/// entity (`"face {i}: ..."`, `"edge {i}: ..."`, etc.) on anything malformed.
fn validate(f: &In<'_>) -> ValidateResult<Shape> {
    let mut s = Shape::default();
    // every double is finite and of sane magnitude
    for (&id, vals) in &f.0.reals {
        if vals.iter().any(|x| !x.is_finite() || x.abs() > MAX_VALUE) {
            return Err(format!("real array {id} has non-finite value or magnitude > {MAX_VALUE}"));
        }
    }

    // B-rep data
    let tol = f.r(TOLERANCE);
    if tol.len() != 1 || !tol.iter().all(|&t| t > 0.0 && t <= 1.0) {
        return Err("invalid body tolerance".to_string());
    }
    if !f.r(EXTENT).is_empty() && f.r(EXTENT).len() != 6 {
        return Err("extent array must have 0 or 6 reals".to_string());
    }
    if f.i(SOURCE).len() > 1 || !bits(f.i(SOURCE)) {
        return Err("invalid source flag".to_string());
    }

    // Regions
    s.regions = f.i(REGION_SHELL_COUNT).len();
    let shells = sum_counts(f.i(REGION_SHELL_COUNT)).ok_or_else(|| "invalid region shell counts".to_string())?;
    if s.regions < 1 || s.regions > MAX_TOPOLOGY as usize || f.i(REGION_TYPE).len() != s.regions || !bits(f.i(REGION_TYPE)) {
        return Err("invalid region arrays".to_string());
    }
    s.shells = shells as usize;

    // Shells: a faceuse shell, a wire-edge shell (one edge) or a point shell
    let (fu_count, we_count, pt_type) = (f.i(SHELL_FACEUSE_COUNT), f.i(SHELL_WIRE_EDGE_COUNT), f.i(SHELL_POINT_TYPE));
    if fu_count.len() != s.shells || we_count.len() != s.shells || pt_type.len() != s.shells || !bits(we_count) || !bits(pt_type) {
        return Err("invalid shell arrays".to_string());
    }
    let faceuses = sum_counts(fu_count).ok_or_else(|| "invalid shell faceuse counts".to_string())?;
    if faceuses % 2 != 0 {
        return Err("odd total faceuse count".to_string());
    }
    for i in 0..s.shells {
        let (fu, we, pt) = (
            fu_count.get(i).ok_or_else(|| format!("shell {i}: missing faceuse count"))?,
            we_count.get(i).ok_or_else(|| format!("shell {i}: missing wire-edge count"))?,
            pt_type.get(i).ok_or_else(|| format!("shell {i}: missing point type"))?,
        );
        if *fu > 0 {
            if *we != 0 {
                return Err(format!("shell {i}: has both faceuses and wire edges"));
            }
        } else if *we == 0 {
            if *pt != 1 {
                return Err(format!("shell {i}: empty shell is not a point shell"));
            }
            s.point_shells += 1;
        }
    }
    s.wire_edges = sum_counts(we_count).ok_or_else(|| "invalid shell wire-edge counts".to_string())? as usize;
    if f.r(SHELL_POINT_POSITION).len() != 3 * s.point_shells {
        return Err("shell point position array length mismatch".to_string());
    }

    // Faceuses: each face has exactly two, one on each side
    s.faceuses = faceuses as usize;
    s.faces = s.faceuses / 2;
    let (fu_face, fu_orient) = (f.i(FACEUSE_FACE), f.i(FACEUSE_ORIENTATION));
    if fu_face.len() != s.faceuses || fu_orient.len() != s.faceuses || !bits(fu_orient) || !in_range(fu_face, 0, s.faces as i64 - 1) {
        return Err("invalid faceuse arrays".to_string());
    }
    let mut sides = vec![0u8; s.faces];
    for (&face, &o) in fu_face.iter().zip(fu_orient) {
        let bit = if o == 1 { 1 } else { 2 };
        let side = sides.get_mut(face as usize).ok_or_else(|| format!("face {face}: faceuse face index out of range"))?;
        if *side & bit != 0 {
            return Err(format!("face {face}: duplicate faceuse orientation"));
        }
        *side |= bit;
    }

    // Faces
    let (loop_count, surface_type, trim_type, range) = (f.i(FACE_LOOP_COUNT), f.i(FACE_SURFACE_TYPE), f.i(FACE_TRIM_TYPE), f.r(FACE_RANGE));
    if loop_count.len() != s.faces
        || surface_type.len() != s.faces
        || trim_type.len() != s.faces
        || range.len() != 4 * s.faces
        || !bits(trim_type)
        || !in_range(surface_type, SURFACE_NURBS_I, SURFACE_BALL_PATCH_I)
        || !in_range(loop_count, 1, MAX_TOPOLOGY)
    {
        return Err("invalid face arrays".to_string());
    }
    // A ball patch's definition: four reals (its sphere's centre and radius) each, in face order.
    let patches = surface_type.iter().filter(|&&t| t == SURFACE_BALL_PATCH_I).count();
    let definitions = f.i(FACE_DEFINITION_REAL_COUNT);
    if definitions.len() != patches || definitions.iter().any(|&c| c != 4) || f.r(FACE_DEFINITION_REALS).len() != 4 * patches {
        return Err("invalid ball patch definition arrays".to_string());
    }
    let form = f.i(FACE_NURBS_FORM);
    if !form.is_empty() {
        if form.len() != s.faces || !bits(form) {
            return Err("invalid face NURBS form flags".to_string());
        }
        for (i, (&fm, &t)) in form.iter().zip(surface_type).enumerate() {
            if fm == 1 && (t == SURFACE_NURBS_I || t == SURFACE_PLANE_I || t == SURFACE_BALL_PATCH_I) {
                return Err(format!("face {i}: NURBS form not allowed for {} surface", surface_kind_name(t)));
            }
        }
    }
    for i in 0..s.faces {
        let (u0, v0, u1, v1) = (
            *range.get(4 * i).ok_or_else(|| format!("face {i}: missing u0"))?,
            *range.get(4 * i + 1).ok_or_else(|| format!("face {i}: missing v0"))?,
            *range.get(4 * i + 2).ok_or_else(|| format!("face {i}: missing u1"))?,
            *range.get(4 * i + 3).ok_or_else(|| format!("face {i}: missing v1"))?,
        );
        if !(u0 < u1) || !(v0 < v1) {
            return Err(format!("face {i}: empty or reversed UV range [{u0}, {u1}] x [{v0}, {v1}]"));
        }
        // angular parameters (radians): at most one turn, near the principal range; a sphere's
        // latitude within [-pi/2, pi/2]. A face given with its NURBS form has a NURBS range.
        let t = if face_has_nurbs(f, i) { SURFACE_NURBS_I } else { *surface_type.get(i).ok_or_else(|| format!("face {i}: missing surface type"))? };
        let u_angle = t == SURFACE_SPHERE_I || t == SURFACE_TORUS_I || t == SURFACE_CYLINDER_I || t == SURFACE_CONE_I;
        let v_angle = t == SURFACE_SPHERE_I || t == SURFACE_TORUS_I;
        let pi = std::f64::consts::PI;
        let (turn, far) = (2.0 * pi * (1.0 + 1e-9), 4.0 * pi);
        let kind = surface_kind_name(t);
        if u_angle {
            if u1 - u0 > turn {
                return Err(format!("face {i}: {kind} u span exceeds 2*pi ([{u0}, {u1}])"));
            }
            if u0.abs() > far || u1.abs() > far {
                return Err(format!("face {i}: {kind} u bounds out of range ([{u0}, {u1}])"));
            }
        }
        if v_angle {
            if v1 - v0 > turn {
                return Err(format!("face {i}: {kind} v span exceeds 2*pi ([{v0}, {v1}])"));
            }
            if v0.abs() > far || v1.abs() > far {
                return Err(format!("face {i}: {kind} v bounds out of range ([{v0}, {v1}])"));
            }
        }
        if t == SURFACE_SPHERE_I && (v0 < -0.5 * pi - 1e-9 || v1 > 0.5 * pi + 1e-9) {
            return Err(format!("face {i}: sphere latitude v out of [-pi/2, pi/2] ([{v0}, {v1}])"));
        }
    }
    s.loops = sum_counts(loop_count).ok_or_else(|| "invalid face loop counts".to_string())? as usize;

    // Vertices
    s.vertices = f.i(VERTEX_POINT_TYPE).len();
    if s.vertices > MAX_TOPOLOGY as usize
        || s.vertices + s.point_shells > MAX_TOPOLOGY as usize
        || !in_range(f.i(VERTEX_POINT_TYPE), 1, 1)
        || f.r(VERTEX_POSITION).len() != 3 * s.vertices
    {
        return Err("invalid vertex arrays".to_string());
    }
    // per-edge and per-vertex tolerances: none, or one each
    let tolerances_ok = |t: &[f64], n: usize| t.is_empty() || (t.len() == n && t.iter().all(|&x| x.is_finite() && x > 0.0 && x <= 1.0));
    if !tolerances_ok(f.r(VERTEX_TOLERANCE), s.vertices) {
        return Err("invalid vertex tolerances".to_string());
    }

    // Loops
    let (lp_count, lp_vertex) = (f.i(LOOP_EDGEUSE_COUNT), f.i(LOOP_VERTEX));
    if lp_count.len() != s.loops || lp_vertex.len() != s.loops {
        return Err("loop array length mismatch".to_string());
    }
    s.edgeuses = sum_counts(lp_count).ok_or_else(|| "invalid loop edgeuse counts".to_string())? as usize;
    for (l, (&n, &v)) in lp_count.iter().zip(lp_vertex).enumerate() {
        if if n == 0 { !(v >= 0 && v < s.vertices as i64) } else { v != -1 } {
            return Err(format!("loop {l}: invalid loop vertex {v} for edgeuse count {n}"));
        }
    }

    // Edges and wire edges
    s.edges = f.i(EDGE_CURVE_TYPE).len();
    if s.edges > MAX_TOPOLOGY as usize || s.edges + s.wire_edges > MAX_TOPOLOGY as usize || s.wire_edges + s.edgeuses > MAX_TOPOLOGY as usize {
        return Err("edge count exceeds topology limit".to_string());
    }
    if !tolerances_ok(f.r(EDGE_TOLERANCE), s.edges) {
        return Err("invalid edge tolerances".to_string());
    }
    good_edges("edge", &EdgeIn::new(f, &EDGES), s.edges, s.vertices)?;
    good_edges("wire edge", &EdgeIn::new(f, &WIRE_EDGES), s.wire_edges, s.vertices)?;

    // Edgeuses
    let (eu_edge, eu_orient, eu_next, eu_entry) = (f.i(EDGEUSE_EDGE), f.i(EDGEUSE_ORIENTATION), f.i(EDGEUSE_NEXT_RADIAL), f.i(EDGEUSE_RADIAL_ENTRY));
    if eu_edge.len() != s.edgeuses
        || eu_orient.len() != s.edgeuses
        || eu_next.len() != s.edgeuses
        || eu_entry.len() != s.edgeuses
        || !bits(eu_orient)
        || !bits(eu_entry)
        || !in_range(eu_edge, 0, s.edges as i64 - 1)
        || !in_range(eu_next, 0, s.edgeuses as i64 - 1)
    {
        return Err("invalid edgeuse arrays".to_string());
    }
    {
        // the radial lists: NEXT_RADIAL is a permutation that stays on each edge and cycles once
        // through all of each edge's edgeuses; every edge has at least one edgeuse
        let mut per_edge = vec![0i64; s.edges];
        let mut hit = vec![false; s.edgeuses];
        let mut first = vec![-1i64; s.edges];
        for i in 0..s.edgeuses {
            let e = *eu_edge.get(i).ok_or_else(|| format!("edgeuse {i}: missing edge index"))? as usize;
            let n = *eu_next.get(i).ok_or_else(|| format!("edgeuse {i}: missing next radial index"))? as usize;
            if eu_edge.get(n) != eu_edge.get(i) {
                return Err(format!("edgeuse {i}: next radial edgeuse {n} belongs to a different edge"));
            }
            let hit_slot = hit.get_mut(n).ok_or_else(|| format!("edgeuse {i}: next radial index {n} out of range"))?;
            if *hit_slot {
                return Err(format!("edgeuse {i}: duplicate radial target {n}"));
            }
            *hit_slot = true;
            *per_edge.get_mut(e).ok_or_else(|| format!("edgeuse {i}: edge index {e} out of range"))? += 1;
            let first_slot = first.get_mut(e).ok_or_else(|| format!("edgeuse {i}: edge index {e} out of range"))?;
            if *first_slot < 0 {
                *first_slot = i as i64;
            }
        }
        for e in 0..s.edges {
            let start = *first.get(e).ok_or_else(|| format!("edge {e}: missing first edgeuse"))?;
            if start < 0 {
                return Err(format!("edge {e}: has no edgeuses"));
            }
            let expected = *per_edge.get(e).ok_or_else(|| format!("edge {e}: missing edgeuse count"))?;
            let (mut steps, mut cur) = (0i64, start);
            loop {
                cur = *eu_next.get(cur as usize).ok_or_else(|| format!("edge {e}: radial index out of range"))?;
                steps += 1;
                if cur == start || steps > expected {
                    break;
                }
            }
            if steps != expected {
                return Err(format!("edge {e}: radial edgeuse list is not a single cycle"));
            }
        }
    }

    // every vertex is used; every edgeuse loop is a closed chain of its edges' vertices
    {
        let ev = f.i(EDGE_VERTICES);
        let mut used = vec![false; s.vertices];
        for &v in ev.iter().chain(f.i(WIRE_EDGE_VERTICES)) {
            *used.get_mut(v as usize).ok_or_else(|| format!("vertex {v}: out of range"))? = true;
        }
        let mut eu = 0usize;
        for l in 0..s.loops {
            let n = *lp_count.get(l).ok_or_else(|| format!("loop {l}: missing edgeuse count"))? as usize;
            if n == 0 {
                let v = *lp_vertex.get(l).ok_or_else(|| format!("loop {l}: missing vertex"))?;
                *used.get_mut(v as usize).ok_or_else(|| format!("loop {l}: vertex {v} out of range"))? = true;
                continue;
            }
            for k in 0..n {
                let (a, b) = (eu + k, eu + (k + 1) % n);
                let ea = *eu_edge.get(a).ok_or_else(|| format!("loop {l}: missing edgeuse {a}"))? as usize;
                let eb = *eu_edge.get(b).ok_or_else(|| format!("loop {l}: missing edgeuse {b}"))? as usize;
                let oa = *eu_orient.get(a).ok_or_else(|| format!("loop {l}: missing orientation {a}"))?;
                let ob = *eu_orient.get(b).ok_or_else(|| format!("loop {l}: missing orientation {b}"))?;
                let end_a = ev.get(2 * ea + usize::from(oa == 1)).ok_or_else(|| format!("loop {l}: edge {ea} end vertex out of range"))?;
                let start_b = ev.get(2 * eb + usize::from(ob != 1)).ok_or_else(|| format!("loop {l}: edge {eb} start vertex out of range"))?;
                if end_a != start_b {
                    return Err(format!("loop {l}: open edgeuse chain at position {k}"));
                }
            }
            eu += n;
        }
        if !used.iter().all(|&u| u) {
            return Err("unused vertex".to_string());
        }
    }

    // UV trim curves: none, or one record per edgeuse
    let (uv_count, uv_order) = (f.i(EDGEUSE_NURBS_VERTEX_COUNT), f.i(EDGEUSE_NURBS_ORDER));
    if uv_count.len() != uv_order.len() || (!uv_count.is_empty() && uv_count.len() != s.edgeuses) {
        return Err("UV trim count/order length mismatch".to_string());
    }
    s.uv_curves = !uv_count.is_empty();
    if uv_count.iter().zip(uv_order).any(|(&c, &o)| (c == 0) != (o == 0)) {
        return Err("UV trim has zero count with non-zero order or vice versa".to_string());
    }
    good_nurbs_curves("UV trim", None, uv_count, uv_order, f.r(EDGEUSE_NURBS_CVS), f.r(EDGEUSE_NURBS_KNOTS), f.r(EDGEUSE_NURBS_WEIGHTS), 2, true)?;

    // Surfaces
    let mut n_t = [0usize; 7];
    for &t in surface_type {
        *n_t.get_mut(t as usize).ok_or_else(|| format!("face surface type {t} out of range"))? += 1;
    }
    let nurbs_faces: Vec<usize> = (0..s.faces).filter(|&i| face_has_nurbs(f, i)).collect();
    let n_n = nurbs_faces.len();
    let [_, n_p, n_cy, n_co, n_s, n_to, _] = n_t;
    let (cu_v, cv_v, ou_v, ov_v) = (f.i(FACE_NURBS_U_VERTEX_COUNT), f.i(FACE_NURBS_V_VERTEX_COUNT), f.i(FACE_NURBS_U_ORDER), f.i(FACE_NURBS_V_ORDER));
    if cu_v.len() != n_n || cv_v.len() != n_n || ou_v.len() != n_n || ov_v.len() != n_n {
        return Err("NURBS surface count/order array length mismatch".to_string());
    }
    {
        let (uks, vks) = (f.r(FACE_NURBS_U_KNOTS), f.r(FACE_NURBS_V_KNOTS));
        let (mut points, mut uk, mut vk) = (0i64, 0i64, 0i64);
        for (i, &fi) in nurbs_faces.iter().enumerate() {
            let (cu, cv, ou, ov) = (
                *cu_v.get(i).ok_or_else(|| format!("face {fi}: missing NURBS u count"))?,
                *cv_v.get(i).ok_or_else(|| format!("face {fi}: missing NURBS v count"))?,
                *ou_v.get(i).ok_or_else(|| format!("face {fi}: missing NURBS u order"))?,
                *ov_v.get(i).ok_or_else(|| format!("face {fi}: missing NURBS v order"))?,
            );
            if !(2..=MAX_ORDER).contains(&ou)
                || !(2..=MAX_ORDER).contains(&ov)
                || cu < ou
                || cv < ov
                || cu > MAX_FLAT_LEN
                || cv > MAX_FLAT_LEN
                || cu * cv > MAX_FLAT_LEN
            {
                return Err(format!("face {fi}: invalid NURBS grid ({cu}x{cv}, orders {ou}x{ov})"));
            }
            points += cu * cv;
            uk += cu + ou;
            vk += cv + ov;
            if points > MAX_FLAT_LEN || uk > MAX_FLAT_LEN || vk > MAX_FLAT_LEN {
                return Err(format!("face {fi}: NURBS surface total size exceeds limit"));
            }
        }
        if f.r(FACE_NURBS_CVS).len() as i64 != 3 * points || uks.len() as i64 != uk || vks.len() as i64 != vk {
            return Err("NURBS surface control point or knot array length mismatch".to_string());
        }
        let w = f.r(FACE_NURBS_WEIGHTS);
        if !w.is_empty() && (w.len() as i64 != points || !good_weights(w)) {
            return Err("invalid NURBS surface weights".to_string());
        }
        let (mut uk, mut vk) = (0usize, 0usize);
        for (i, &fi) in nurbs_faces.iter().enumerate() {
            let (cu, cv, ou, ov) = (
                *cu_v.get(i).ok_or_else(|| format!("face {fi}: missing NURBS u count"))?,
                *cv_v.get(i).ok_or_else(|| format!("face {fi}: missing NURBS v count"))?,
                *ou_v.get(i).ok_or_else(|| format!("face {fi}: missing NURBS u order"))?,
                *ov_v.get(i).ok_or_else(|| format!("face {fi}: missing NURBS v order"))?,
            );
            if !uks.get(uk..).is_some_and(|s| good_knots(s, cu, ou)) || !vks.get(vk..).is_some_and(|s| good_knots(s, cv, ov)) {
                return Err(format!("face {fi}: invalid NURBS surface knot vector"));
            }
            uk += (cu + ou) as usize;
            vk += (cv + ov) as usize;
        }
        // each NURBS face's range overlaps its surface's knot domain (MakeTopologyFromData
        // intersects the two)
        let (mut uk, mut vk) = (0usize, 0usize);
        for (i_n, &fi) in nurbs_faces.iter().enumerate() {
            let (cu, cv, ou, ov) = (
                *cu_v.get(i_n).ok_or_else(|| format!("face {fi}: missing NURBS u count"))? as usize,
                *cv_v.get(i_n).ok_or_else(|| format!("face {fi}: missing NURBS v count"))? as usize,
                *ou_v.get(i_n).ok_or_else(|| format!("face {fi}: missing NURBS u order"))? as usize,
                *ov_v.get(i_n).ok_or_else(|| format!("face {fi}: missing NURBS v order"))? as usize,
            );
            let u_lo = *uks.get(uk + ou - 1).ok_or_else(|| format!("face {fi}: missing u knot lower bound"))?;
            let u_hi = *uks.get(uk + cu).ok_or_else(|| format!("face {fi}: missing u knot upper bound"))?;
            let v_lo = *vks.get(vk + ov - 1).ok_or_else(|| format!("face {fi}: missing v knot lower bound"))?;
            let v_hi = *vks.get(vk + cv).ok_or_else(|| format!("face {fi}: missing v knot upper bound"))?;
            let r_u0 = *range.get(4 * fi).ok_or_else(|| format!("face {fi}: missing u0"))?;
            let r_v0 = *range.get(4 * fi + 1).ok_or_else(|| format!("face {fi}: missing v0"))?;
            let r_u1 = *range.get(4 * fi + 2).ok_or_else(|| format!("face {fi}: missing u1"))?;
            let r_v1 = *range.get(4 * fi + 3).ok_or_else(|| format!("face {fi}: missing v1"))?;
            if !(r_u1.min(u_hi) > r_u0.max(u_lo)) || !(r_v1.min(v_hi) > r_v0.max(v_lo)) {
                return Err(format!("face {fi}: NURBS UV range does not overlap surface knot domain"));
            }
            uk += cu + ou;
            vk += cv + ov;
        }
    }
    let lens = |id: i32, n: usize| f.r(id).len() == n;
    if !(lens(FACE_PLANE_ORIGIN, 3 * n_p)
        && lens(FACE_PLANE_AXIS, 3 * n_p)
        && lens(FACE_PLANE_REF_DIRECTION, 3 * n_p)
        && lens(FACE_PLANE_Y_AXIS, 3 * n_p)
        && lens(FACE_CYLINDER_ORIGIN, 3 * n_cy)
        && lens(FACE_CYLINDER_AXIS, 3 * n_cy)
        && lens(FACE_CYLINDER_REF_DIRECTION, 3 * n_cy)
        && lens(FACE_CYLINDER_RADIUS, n_cy)
        && lens(FACE_CONE_ORIGIN, 3 * n_co)
        && lens(FACE_CONE_AXIS, 3 * n_co)
        && lens(FACE_CONE_REF_DIRECTION, 3 * n_co)
        && lens(FACE_CONE_RADIUS, n_co)
        && lens(FACE_CONE_SEMI_ANGLE, n_co)
        && lens(FACE_SPHERE_CENTER, 3 * n_s)
        && lens(FACE_SPHERE_AXIS, 3 * n_s)
        && lens(FACE_SPHERE_REF_DIRECTION, 3 * n_s)
        && lens(FACE_SPHERE_RADIUS, n_s)
        && lens(FACE_TORUS_ORIGIN, 3 * n_to)
        && lens(FACE_TORUS_AXIS, 3 * n_to)
        && lens(FACE_TORUS_REF_DIRECTION, 3 * n_to)
        && lens(FACE_TORUS_MAJOR_RADIUS, n_to)
        && lens(FACE_TORUS_MINOR_RADIUS, n_to))
    {
        return Err("analytic surface array length mismatch".to_string());
    }
    let positive = |id: i32, i: usize| f.r(id).get(i).is_some_and(|&r| r > 0.0);
    let half = 0.5 * std::f64::consts::PI * (1.0 - 1e-9);
    let (mut i_p, mut i_cy, mut i_co, mut i_s, mut i_to) = (0usize, 0usize, 0usize, 0usize, 0usize);
    for (fi, &t) in surface_type.iter().enumerate() {
        match t {
            SURFACE_PLANE_I => {
                if !good_frame(f.r(FACE_PLANE_AXIS), f.r(FACE_PLANE_REF_DIRECTION), i_p)
                    || !good_frame(f.r(FACE_PLANE_REF_DIRECTION), f.r(FACE_PLANE_Y_AXIS), i_p)
                {
                    return Err(format!("face {fi}: degenerate plane frame"));
                }
                i_p += 1;
            }
            SURFACE_CYLINDER_I => {
                if !positive(FACE_CYLINDER_RADIUS, i_cy) || !good_frame(f.r(FACE_CYLINDER_AXIS), f.r(FACE_CYLINDER_REF_DIRECTION), i_cy) {
                    return Err(format!("face {fi}: invalid cylinder radius or frame"));
                }
                i_cy += 1;
            }
            SURFACE_CONE_I => {
                if !f.r(FACE_CONE_RADIUS).get(i_co).is_some_and(|&r| r >= 0.0)
                    || !f.r(FACE_CONE_SEMI_ANGLE).get(i_co).is_some_and(|a| a.abs() < half)
                    || !good_frame(f.r(FACE_CONE_AXIS), f.r(FACE_CONE_REF_DIRECTION), i_co)
                {
                    return Err(format!("face {fi}: invalid cone radius, semi-angle or frame"));
                }
                i_co += 1;
            }
            SURFACE_SPHERE_I => {
                if !positive(FACE_SPHERE_RADIUS, i_s) || !good_frame(f.r(FACE_SPHERE_AXIS), f.r(FACE_SPHERE_REF_DIRECTION), i_s) {
                    return Err(format!("face {fi}: invalid sphere radius or frame"));
                }
                i_s += 1;
            }
            SURFACE_TORUS_I => {
                if !positive(FACE_TORUS_MAJOR_RADIUS, i_to)
                    || !positive(FACE_TORUS_MINOR_RADIUS, i_to)
                    || !good_frame(f.r(FACE_TORUS_AXIS), f.r(FACE_TORUS_REF_DIRECTION), i_to)
                {
                    return Err(format!("face {fi}: invalid torus radii or frame"));
                }
                i_to += 1;
            }
            _ => {}
        }
    }
    Ok(s)
}

// ---- import: FlatToBrepData --------------------------------------------------------------------

/// The running read positions in the packed geometry arrays (`Cursor`).
#[derive(Default)]
struct Cursor {
    nurbs: usize,
    cv: usize,
    knot: usize,
    vknot: usize,
    circle: usize,
    line: usize,
    ellipse: usize,
}

/// `smu_IsFlatKnotVectorClamped`: the first and last knots each repeat `degree + 1` times.
fn is_clamped(knots: &[f64], degree: usize) -> bool {
    let n = knots.len();
    if n < 2 || degree > (n - 2) / 2 {
        return false;
    }
    let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else { return false };
    (1..=degree).all(|i| knots.get(i) == Some(&first) && knots.get(n - 1 - i) == Some(&last))
}

/// `smu_CompressFlatKnots`: the distinct knots and their multiplicities.
fn compress_knots(knots: &[f64]) -> (Vec<f64>, Vec<usize>) {
    let (mut unique, mut mults): (Vec<f64>, Vec<usize>) = (Vec::new(), Vec::new());
    for &k in knots {
        match (unique.last(), mults.last_mut()) {
            (Some(&u), Some(m)) if u == k => *m += 1,
            _ => {
                unique.push(k);
                mults.push(1);
            }
        }
    }
    (unique, mults)
}

/// `smu_CreateSmBSplineCurve_FromArrays`: a curve of `dim` 2 or 3; an unclamped knot vector goes
/// through `SmBSplineCurve::CreateCanonical`, which clamps it. Curves whose weights are all 1 are
/// built polynomial (`w = NOW`, matching `SmBSplineCurve::CreateCanonical`).
fn bspline_curve_from_arrays(points: &[Point3], weights: &[f64], knots: &[f64], degree: usize, dim: u64) -> Result<BSplineCurve> {
    let rational = weights.iter().any(|&w| w != 1.0);
    if !is_clamped(knots, degree) {
        let (unique, mults) = compress_knots(knots);
        let data = CanonicalData {
            dim,
            degree,
            control_points: points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &mults,
            knots: &unique,
            knot_type: KnotType::Unspecified,
            weights: rational.then_some(weights),
            trim: None,
        };
        return BSplineCurve::create_canonical(&data).map_err(sc("SmBSplineCurve::CreateCanonical"));
    }
    let mut pw = Vec::with_capacity(points.len());
    for (p, &w) in points.iter().zip(weights) {
        if !rational {
            let z = if dim == 3 { p.z } else { NOZ };
            pw.push(CPoint::new(p.x, p.y, z, NOW));
        } else if w == 1.0 {
            let z = if dim == 3 { p.z } else { NOZ };
            pw.push(CPoint::new(p.x, p.y, z, 1.0));
        } else {
            let z = if dim == 3 { w * p.z } else { NOZ };
            pw.push(CPoint::new(w * p.x, w * p.y, z, w));
        }
    }
    let nurb = NurbCurve::new(pw, degree, knots.to_vec()).map_err(sc("sm_AllocateNurbCurve"))?;
    let mut c = BSplineCurve::new(dim);
    c.set_from_gw_nurb(Some(&nurb)).map_err(sc("SmBSplineCurve::SetFromGwNurb"))?;
    Ok(c)
}

/// `smu_CreateSmBSplineSurface_FromArrays`: control points U-major; an unclamped knot vector goes
/// through `SmBSplineSurface::CreateCanonical`.
pub(super) fn bspline_surface_from_arrays(
    points: &[Point3],
    weights: &[f64],
    u_knots: &[f64],
    v_knots: &[f64],
    u_degree: usize,
    v_degree: usize,
) -> Result<BSplineSurface> {
    if !is_clamped(u_knots, u_degree) || !is_clamped(v_knots, v_degree) {
        let (uu, um) = compress_knots(u_knots);
        let (vu, vm) = compress_knots(v_knots);
        let data = CanonicalSurfaceData {
            u_degree,
            v_degree,
            control_points: points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &um,
            v_multiplicities: &vm,
            u_knots: &uu,
            v_knots: &vu,
            knot_type: KnotType::Unspecified,
            weights: Some(weights),
            uv_domain: None,
        };
        return BSplineSurface::create_canonical(&data).map_err(sc("SmBSplineSurface::CreateCanonical"));
    }
    let nu = u_knots.len().checked_sub(u_degree + 1).ok_or_else(|| bad("u knots"))?;
    let nv = v_knots.len().checked_sub(v_degree + 1).ok_or_else(|| bad("v knots"))?;
    let mut net = Vec::with_capacity(nu);
    for i in 0..nu {
        let mut row = Vec::with_capacity(nv);
        for j in 0..nv {
            let at = i * nv + j;
            let (p, w) = (get(points, at)?, get(weights, at)?);
            row.push(CPoint::new(w * p.x, w * p.y, w * p.z, w));
        }
        net.push(row);
    }
    let nurb = NurbSurface::new(net, u_degree, v_degree, u_knots.to_vec(), v_knots.to_vec()).map_err(sc("sm_AllocateNurbSurface"))?;
    Ok(BSplineSurface::from_nurb(nurb, false))
}

/// The packed control points `[c, c + n)` of `dim` coordinates (z 0 for 2D) and their weights,
/// all 1 without a weight array.
fn packed_points(cvs: &[f64], weights: &[f64], c: usize, n: usize, dim: usize, reversed: bool) -> Result<(Vec<Point3>, Vec<f64>)> {
    let weighted = weights.len() * dim == cvs.len();
    let (mut pts, mut ws) = (Vec::with_capacity(n), Vec::with_capacity(n));
    for j in 0..n {
        let src = c + if reversed { n - 1 - j } else { j };
        let p = if dim == 3 { get3(cvs, src)? } else { Vec3::new(get(cvs, 2 * src)?, get(cvs, 2 * src + 1)?, 0.0) };
        pts.push(p);
        ws.push(if weighted { get(weights, src)? } else { 1.0 });
    }
    Ok((pts, ws))
}

/// `smu_CreateSmBSplineCurve3d`: the next NURBS curve of an edge family.
fn bspline_curve_3d(e: &EdgeIn<'_>, c: &mut Cursor) -> Result<BSplineCurve> {
    let degree = idx(get(e.order, c.nurbs)? - 1)?;
    let n = idx(get(e.count, c.nurbs)?)?;
    let n_knots = n + degree + 1;
    let (points, weights) = packed_points(e.cvs, e.weights, c.cv, n, 3, false)?;
    let knots = e.knots.get(c.knot..c.knot + n_knots).ok_or_else(|| bad("edge knots"))?;
    let curve = bspline_curve_from_arrays(&points, &weights, knots, degree, 3);
    c.nurbs += 1;
    c.cv += n;
    c.knot += n_knots;
    curve
}

/// `smu_CreateSmBSplineCurve2d_ForEdgeuseIndex`: edgeuse `k`'s UV trim, reversed onto its edge's
/// direction by t ↦ −t (exact, the inverse of how the arrays reverse it) and its knots mapped
/// affinely onto the edge's range (in SMLib units), unless they already span it exactly, so a
/// trim that went out through the record comes back with the same knots; `None` when it has
/// none, or its face no NURBS block (an analytic face's trims are rebuilt from the edges).
fn bspline_curve_2d(f: &In<'_>, c: &mut Cursor, k: usize, face_has_nurbs: bool, same: bool) -> Result<Option<BSplineCurve>> {
    let (order, n) = (get(f.i(EDGEUSE_NURBS_ORDER), k)?, get(f.i(EDGEUSE_NURBS_VERTEX_COUNT), k)?);
    if order == 0 || n == 0 {
        return Ok(None);
    }
    let degree = idx(order - 1)?;
    let n = idx(n)?;
    let n_knots = n + degree + 1;
    let (cv, knot) = (c.cv, c.knot);
    c.cv += n;
    c.knot += n_knots;
    if !face_has_nurbs {
        return Ok(None);
    }
    let (points, weights) = packed_points(f.r(EDGEUSE_NURBS_CVS), f.r(EDGEUSE_NURBS_WEIGHTS), cv, n, 2, !same)?;
    // SMLib requires every UV trim to run over its edge's interval: map the knots affinely onto
    // the edge's range (degrees for an analytic circle or ellipse)
    let e = idx(get(f.i(EDGEUSE_EDGE), k)?)?;
    let (mut lo, mut hi) = (get(f.r(EDGE_RANGE), 2 * e)?, get(f.r(EDGE_RANGE), 2 * e + 1)?);
    let ty = get(f.i(EDGE_CURVE_TYPE), e)?;
    if (ty == CURVE_CIRCLE_I || ty == CURVE_ELLIPSE_I) && !has_form(f.i(EDGE_NURBS_FORM), e) {
        lo = radians_to_smlib_degrees(lo);
        hi = radians_to_smlib_degrees(hi);
    }
    let src = f.r(EDGEUSE_NURBS_KNOTS).get(knot..knot + n_knots).ok_or_else(|| bad("trim knots"))?;
    let mut knots: Vec<f64> = if same { src.to_vec() } else { src.iter().rev().map(|s| -s).collect() };
    let (s_lo, s_hi) = (get(&knots, degree)?, get(&knots, n)?);
    if (s_lo, s_hi) != (lo, hi) {
        let scale = (hi - lo) / (s_hi - s_lo);
        for s in &mut knots {
            *s = lo + (*s - s_lo) * scale;
        }
    }
    bspline_curve_from_arrays(&points, &weights, &knots, degree, 2).map(Some)
}

/// `smu_CreateSmBSplineSurface3d`: the next NURBS face's surface.
fn bspline_surface_3d(f: &In<'_>, c: &mut Cursor) -> Result<BSplineSurface> {
    let ud = idx(get(f.i(FACE_NURBS_U_ORDER), c.nurbs)? - 1)?;
    let vd = idx(get(f.i(FACE_NURBS_V_ORDER), c.nurbs)? - 1)?;
    let nu = idx(get(f.i(FACE_NURBS_U_VERTEX_COUNT), c.nurbs)?)?;
    let nv = idx(get(f.i(FACE_NURBS_V_VERTEX_COUNT), c.nurbs)?)?;
    let (nuk, nvk, n) = (nu + ud + 1, nv + vd + 1, nu * nv);
    let (points, weights) = packed_points(f.r(FACE_NURBS_CVS), f.r(FACE_NURBS_WEIGHTS), c.cv, n, 3, false)?;
    let uk = f.r(FACE_NURBS_U_KNOTS).get(c.knot..c.knot + nuk).ok_or_else(|| bad("u knots"))?;
    let vk = f.r(FACE_NURBS_V_KNOTS).get(c.vknot..c.vknot + nvk).ok_or_else(|| bad("v knots"))?;
    let s = bspline_surface_from_arrays(&points, &weights, uk, vk, ud, vd);
    c.nurbs += 1;
    c.cv += n;
    c.knot += nuk;
    c.vknot += nvk;
    s
}

/// `SameNurbs`: equal sizes and orders, knots within rounding, weights within rounding of the
/// coordinates' size (a weight is the cosine of an arc's half angle, found from the points: their
/// rounding grows with the coordinates, 4e-12 at 320), control points within `tol`.
pub(super) fn same_nurbs(a: &NurbSurface, b: &NurbSurface, tol: f64) -> bool {
    let (mut fa, mut fb) = (Out::new(), Out::new());
    if add_bspline_surface(&mut fa, a).is_err() || add_bspline_surface(&mut fb, b).is_err() {
        return false;
    }
    for id in [FACE_NURBS_U_VERTEX_COUNT, FACE_NURBS_V_VERTEX_COUNT, FACE_NURBS_U_ORDER, FACE_NURBS_V_ORDER] {
        if fa.i(id) != fb.i(id) {
            return false;
        }
    }
    let size = fa.r(FACE_NURBS_CVS).iter().fold(1.0_f64, |m, x| m.max(x.abs()));
    let close = |x: &[f64], y: &[f64], t: f64| x.len() == y.len() && x.iter().zip(y).all(|(a, b)| (a - b).abs() <= t * a.abs().max(1.0));
    close(fa.r(FACE_NURBS_U_KNOTS), fb.r(FACE_NURBS_U_KNOTS), 1e-12)
        && close(fa.r(FACE_NURBS_V_KNOTS), fb.r(FACE_NURBS_V_KNOTS), 1e-12)
        && close(fa.r(FACE_NURBS_WEIGHTS), fb.r(FACE_NURBS_WEIGHTS), 1e-12 * size)
        && close(fa.r(FACE_NURBS_CVS), fb.r(FACE_NURBS_CVS), tol)
}

/// `AnalyticOfNurbs`: the analytic surface of kind `ty` SMLib's own test finds in `nurbs`, kept
/// only when its NURBS is `nurbs` (the face's trims are in its parameters).
fn analytic_of_nurbs(k: &Kernel, nurbs: &BSplineSurface, ty: i64, tol: f64) -> Result<Option<Surface>> {
    let found: Option<Surface> = if ty == SURFACE_CONE_I {
        answer(Cone::is_nurb_surface_cone(k, nurbs, 1.0)).map_err(sc("SmCone::IsNurbSurfaceCone"))?.flatten().map(Surface::from)
    } else if ty == SURFACE_SPHERE_I {
        answer(Sphere::is_nurb_surface_sphere(k, nurbs, 1.0)).map_err(sc("SmSphere::IsNurbSurfaceSphere"))?.flatten().map(Surface::from)
    } else if ty == SURFACE_CYLINDER_I {
        answer(Cone::is_nurb_surface_cylinder(k, nurbs, 1.0)).map_err(sc("SmCylinder::IsNurbSurfaceCylinder"))?.flatten().map(Surface::from)
    } else if ty == SURFACE_TORUS_I {
        answer(Torus::is_nurb_surface_torus(k, nurbs, 1.0)).map_err(sc("SmTorus::IsNurbSurfaceTorus"))?.flatten().map(Surface::from)
    } else {
        None
    };
    let Some(found) = found else { return Ok(None) };
    let (Some(want), Some(part)) = (nurbs.gw_nurb(), bspline_surface_part(k, &found)?) else { return Ok(None) };
    Ok(part.gw_nurb().is_some_and(|got| same_nurbs(want, got, tol)).then_some(found))
}

/// The cone SMLib's test found in a face's NURBS form ([`analytic_of_nurbs`]), carried on that
/// form as written (#22596). The test works the cone back out of the form's points and makes it
/// anew, so its own NURBS is the written one only to rounding; written again and read again, a
/// cone far from the origin came back with other numbers every time (a frustum at x = 3600: 35 to
/// 50 of its net's numbers changed on each of six round trips), so the kernel met a cone it had
/// never seen after every feature, and proved its trims again on every move a boolean far from the
/// origin makes. Built on the written form (`solidcore_ops::face_surface::analytic_on_written_form`:
/// the kernel's `AnalyticSupport::build`, which proves that the form lies on the cone and evaluates
/// as it at its own parameters, and takes the form as its NURB),
/// the cone keeps the found placement, radius and semi-angle and the written net to the last bit,
/// and the next round trip writes the same numbers. Where the form does not prove the cone found,
/// or the cone built on it is not the found one to the last bit ([`same_cone`]), the cone stays as
/// found: the build reads the generator's heights again off the form's ends, and a ring's cone
/// whose found heights ran from 0 came back from -1e-32, which a round on its edge then refused
/// ("the fillet is larger than the faces beside its edges allow", #20931's ring at four ribs).
///
/// With the cone, whether the form proves it: not where the build refuses it ([`surface_of_arrays`]).
///
/// Where the cone built on the form is the found one in everything but the generator's heights
/// (read again off the form's ends, so only to rounding), the found cone keeps its own numbers
/// and heights and takes the written form as its NURB, where it evaluates as that form
/// (`solidcore_ops::face_surface::found_cone_on_form`). Kept with a NURB made again from its
/// numbers instead, it wrote another form and came back a few units in the last place away on
/// every read (a chamfer's cone: its semi-angle 44.99999999999995, ...87, ...82 degrees on
/// three round trips), so a body read back after every feature met its cones as new ones and
/// its check tested them again.
fn cone_on_its_form(k: &Kernel, nurbs: &BSplineSurface, found: Surface) -> Result<(Surface, bool)> {
    match solidcore_ops::face_surface::analytic_on_written_form(k, nurbs.copy(), &found) {
        Ok(Some(on_form)) if same_cone(&found, &on_form) => Ok((on_form, true)),
        Err(e) if e.is_unported_or_cancelled() => Err(sc("AnalyticSupport::build")(e)),
        Ok(Some(on_form)) if same_cone_but_heights(&found, &on_form) => match solidcore_ops::face_surface::found_cone_on_form(k, &found, nurbs) {
            Ok(Some(kept)) => Ok((kept, true)),
            Err(e) if e.is_unported_or_cancelled() => Err(sc("found_cone_on_form")(e)),
            Ok(None) | Err(_) => Ok((found, true)),
        },
        Ok(Some(_)) => Ok((found, true)),
        Ok(None) | Err(_) => Ok((found, false)),
    }
}

/// Whether two cones are one analytic cone to the last bit in all but the generator's height
/// range ([`same_cone`] without it, [`cone_on_its_form`]).
fn same_cone_but_heights(a: &Surface, b: &Surface) -> bool {
    match (a.kind(), b.kind()) {
        (SurfaceKind::Cone(a), SurfaceKind::Cone(b)) => {
            let (ra, rb) = (a.rev(), b.rev());
            a.canonical() == b.canonical()
                && ra.position() == rb.position()
                && ra.start_angle_deg().to_bits() == rb.start_angle_deg().to_bits()
                && ra.end_angle_deg().to_bits() == rb.end_angle_deg().to_bits()
                && ra.swap_uv() == rb.swap_uv()
        }
        _ => false,
    }
}

/// Whether two cones are one analytic cone to the last bit: placement, radius, semi-angle and
/// conventions, sweep angles and the generator's height range ([`cone_on_its_form`]).
fn same_cone(a: &Surface, b: &Surface) -> bool {
    match (a.kind(), b.kind()) {
        (SurfaceKind::Cone(a), SurfaceKind::Cone(b)) => {
            let (ra, rb) = (a.rev(), b.rev());
            a.canonical() == b.canonical()
                && ra.position() == rb.position()
                && ra.step_uv_domain() == rb.step_uv_domain()
                && ra.start_angle_deg().to_bits() == rb.start_angle_deg().to_bits()
                && ra.end_angle_deg().to_bits() == rb.end_angle_deg().to_bits()
                && ra.swap_uv() == rb.swap_uv()
        }
        _ => false,
    }
}

/// The sphere, cone or torus of the arrays' own numbers (surface `j` of kind `ty`: its frame, radii
/// and semi-angle) on the face's NURBS form, where the reader needs it and the kernel proves it
/// (`solidcore_ops::face_surface::label_unless_found_stands`). `found` is what SMLib's test
/// ([`analytic_of_nurbs`]) worked back out of the form, from circles through three points of each
/// iso curve. Where the form proves it, it is the face's surface as this reader has always made it,
/// to the last bit, and this is `None`. A surface that shows only a short arc fixes those circles
/// to its rounding over the square of the arc's angle, and the body's own check then refused it:
/// - a torus was found 1e-10 to 1e-9 off the form it was found in (a 1.2 degree arc of a tube of
///   radius 13.7), and below about 0.3 degrees none was;
/// - a sphere up to 8e-11 off its centre (a box's corner cut by a ball, hollowed until the ball
///   just reaches it, #31382);
/// - a cone, on a band a hundredth of a millimetre wide 14 m from the axis (a shell just short of
///   closing a rim chamfer, #29944), with its axis tilted 3e-9 rad, 4e-5 off the band's edges at
///   that radius. [`cone_on_its_form`] says whether the form proves a cone, so it is asked here
///   with no `found`.
///
/// There the arrays' own numbers, the ones the surface was made with, are the face's where the
/// kernel proves the form on them. `None` too where it does not, and where the arrays name no frame
/// for the surface (too short, or axes that make none).
fn surface_of_arrays(k: &Kernel, f: &In<'_>, ty: i64, j: usize, nurbs: &BSplineSurface, found: Option<&Surface>) -> Result<Option<Surface>> {
    let frame = |origin, axis, reference| placement(get3(f.r(origin), j)?, get3(f.r(axis), j)?, get3(f.r(reference), j)?);
    let numbers = || -> Result<Option<AnalyticSupport>> {
        Ok(Some(match ty {
            SURFACE_SPHERE_I => AnalyticSupport::Sphere {
                placement: frame(FACE_SPHERE_CENTER, FACE_SPHERE_AXIS, FACE_SPHERE_REF_DIRECTION)?,
                radius: get(f.r(FACE_SPHERE_RADIUS), j)?,
            },
            // as written: the cone's own placement and signed semi-angle (`Cone::canonical`)
            SURFACE_CONE_I => AnalyticSupport::Cone {
                placement: frame(FACE_CONE_ORIGIN, FACE_CONE_AXIS, FACE_CONE_REF_DIRECTION)?,
                base_radius: get(f.r(FACE_CONE_RADIUS), j)?,
                semi_angle_deg: rad2deg(get(f.r(FACE_CONE_SEMI_ANGLE), j)?),
            },
            SURFACE_TORUS_I => AnalyticSupport::Torus {
                placement: frame(FACE_TORUS_ORIGIN, FACE_TORUS_AXIS, FACE_TORUS_REF_DIRECTION)?,
                major_radius: get(f.r(FACE_TORUS_MAJOR_RADIUS), j)?,
                minor_radius: get(f.r(FACE_TORUS_MINOR_RADIUS), j)?,
            },
            _ => return Ok(None),
        }))
    };
    let Ok(Some(label)) = numbers() else { return Ok(None) };
    solidcore_ops::face_surface::label_unless_found_stands(k, &label, nurbs, found).map_err(sc("AnalyticSupport::build_unless_found_stands"))
}

fn cylinder_parameters(f: &In<'_>, j: usize) -> Result<(Axis2Placement, f64)> {
    let placement = placement(get3(f.r(FACE_CYLINDER_ORIGIN), j)?, get3(f.r(FACE_CYLINDER_AXIS), j)?, get3(f.r(FACE_CYLINDER_REF_DIRECTION), j)?)?;
    Ok((placement, get(f.r(FACE_CYLINDER_RADIUS), j)?))
}

/// Keep a written cylinder's axis and radius when the kernel proves them on its NURBS form.
/// Fitting the circle again moves its centre and radius by rounding, which separates the
/// cylinders of one thread into different axes and radius groups.
/// It is also the reading of a cylinder [`analytic_of_nurbs`] does not find: that test's zero
/// grows with the form's distance from the origin, and this proof's bound is only the rounding
/// of the form's own points (#32254).
fn cylinder_on_written_form(k: &Kernel, f: &In<'_>, j: usize, form: &BSplineSurface) -> Result<Option<Surface>> {
    let Ok((placement, radius)) = cylinder_parameters(f, j) else { return Ok(None) };
    let label = match Cone::create_canonical_cylinder_from_written_frame(k, &placement, radius) {
        Ok(cylinder) => Surface::from(cylinder),
        Err(e) if e.is_unported_or_cancelled() => return Err(sc("SmCylinder::CreateCanonical")(e)),
        Err(_) => return Ok(None),
    };
    match solidcore_ops::face_surface::analytic_on_written_form(k, form.copy(), &label) {
        Ok(kept) => Ok(kept),
        Err(e) if e.is_unported_or_cancelled() => Err(sc("AnalyticSupport::build")(e)),
        Err(_) => Ok(None),
    }
}

/// A cylinder SMLib's test ([`analytic_of_nurbs`]) found in a face's NURBS `form`, as the one the
/// arrays wrote (surface `j`: its frame and radius) where the two part by more than the kernel's
/// zero over the form's height (`Cone::is_cylinder_over`) and the kernel proves the written
/// one on the form ([`cylinder_on_written_form`]); else `found`. The test works the cylinder back
/// out of three points of each iso curve, so far from the origin it comes back tilted by the
/// coordinates' rounding: a hole's cylinder 100 m out, written with the axis (0, -0, 1), came back
/// with (-9.8e-16, -6.9e-16, 1), and a rim vertex 0.00002 from it then sat 1.9e-10 farther off it
/// than written, past its tolerance, so the body's own check refused the hole (#29904's "Bad Gap",
/// 2e-11 over). A cone, a sphere or a torus keeps the found surface wherever the form proves that
/// ([`cone_on_its_form`], [`surface_of_arrays`]); here the found cylinder lies on the form too, and
/// it is the rim's vertex, made for the written cylinder, that it misses.
///
/// The written one must also pass the kernel's own check of a surface (`passes_its_own_check`),
/// which the body's check makes again. That check holds the knots of the sweep's circle to the
/// form's within 1e-12, and the circle is measured from the form's points: on a radius of 1.5, 100 m
/// out, their rounding moves its knots by 1e-11 and its spans no longer count as exact arcs, so they
/// are not set to the form's, and a plain hole would be refused. Such a cylinder stays as found.
///
/// Where the written one is the answer, `found` comes second: [`brep_from_flat`] takes it back for a
/// face that fails its seam tests on the written one and not on the found one (a half disc 0.00002
/// from its axis at x = 25000, "Face crosses Seam", #32254).
fn written_cylinder_unless_found_is_it(
    k: &Kernel,
    f: &In<'_>,
    j: usize,
    form: &BSplineSurface,
    found: Surface,
) -> Result<(Surface, Option<Surface>)> {
    let Ok((placement, radius)) = cylinder_parameters(f, j) else { return Ok((found, None)) };
    if matches!(found.kind(), SurfaceKind::Cone(c) if c.is_cylinder_over(&placement, radius, form)) {
        return Ok((found, None));
    }
    let Some(written) = cylinder_on_written_form(k, f, j, form)? else { return Ok((found, None)) };
    match solidcore_ops::face_surface::passes_its_own_check(k, &written) {
        Ok(true) => Ok((written, Some(found))),
        Err(e) if e.is_unported_or_cancelled() => Err(sc("SmSurface::AssertValid")(e)),
        Ok(false) | Err(_) => Ok((found, None)),
    }
}

/// [`cylinder_on_written_form`] for a cylinder [`analytic_of_nurbs`] does not find, offered only
/// where it passes its own surface check. The form proves the axis and radius, but the cylinder
/// measures its angles again on points rounded far from the origin and can fail that check (a
/// thin wall at x = 100000); such a face keeps its NURBS form, which passes. The face on the
/// cylinder can fail where the cylinder itself does not, so [`brep_from_flat`] takes it only for a
/// face whose NURBS form fails its seam tests, and only where the face's edges lie on it.
fn checked_cylinder_on_written_form(k: &Kernel, f: &In<'_>, j: usize, form: &BSplineSurface) -> Result<Option<Surface>> {
    let Some(cylinder) = cylinder_on_written_form(k, f, j, form)? else { return Ok(None) };
    match solidcore_ops::face_surface::passes_its_own_check(k, &cylinder) {
        Ok(valid) => Ok(valid.then_some(cylinder)),
        Err(e) if e.is_unported_or_cancelled() => Err(sc("SmSurface::AssertValid")(e)),
        Err(_) => Ok(None),
    }
}

/// `Placement`: X the reference direction, Y the axis cross it (`SetCanonical`).
fn placement(origin: Point3, z: Vec3, x: Vec3) -> Result<Axis2Placement> {
    let mut p = Axis2Placement::default();
    p.set_canonical(origin, x, z.cross(x)).map_err(|_| bad("a frame that spans no plane"))?;
    Ok(p)
}

/// The plane's actual two axes, through the kernel's single canonical-placement policy.
pub(crate) fn plane_placement(origin: [f64; 3], x: [f64; 3], y: [f64; 3]) -> Result<Axis2Placement> {
    let mut p = Axis2Placement::default();
    p.set_canonical(Vec3::from_array(origin), Vec3::from_array(x), Vec3::from_array(y)).map_err(|_| bad("a frame that spans no plane"))?;
    Ok(p)
}

/// `SameNurbsCurve`: equal counts and orders, knots and weights within rounding, control points
/// within rounding of the curve's size (`smu_AddSmBSplineCurve3d` of each).
fn same_nurbs_curve(a: &NurbCurve, b: &NurbCurve) -> bool {
    let arrays = |n: &NurbCurve| {
        let (mut count, mut order, mut cvs, mut knots, mut weights) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let o = NurbsOut { count: &mut count, order: &mut order, cvs: &mut cvs, knots: &mut knots, weights: &mut weights };
        add_bspline_curve_3d(n, o).ok().map(|()| (count, order, cvs, knots, weights))
    };
    let (Some((ac, ao, ap, ak, aw)), Some((bc, bo, bp, bk, bw))) = (arrays(a), arrays(b)) else { return false };
    if ac != bc || ao != bo || ap.len() != bp.len() || ak.len() != bk.len() || aw.len() != bw.len() {
        return false;
    }
    let size = ap.iter().fold(1.0_f64, |m, x| m.max(x.abs()));
    let near = |x: &[f64], y: &[f64]| x.iter().zip(y).all(|(a, b)| (a - b).abs() <= 1e-12 * a.abs().max(1.0));
    ap.iter().zip(&bp).all(|(a, b)| (a - b).abs() <= 1e-12 * size) && near(&ak, &bk) && near(&aw, &bw)
}

/// `MakeEdgeCurve` (capi/src/smlib_flat.cpp): one edge's 3D curve, as its kind says;
/// `d_min`/`d_max` its range in SMLib units. A circle or ellipse with its NURBS form (`form`) is that NURBS as the conic of its
/// canonical entry (frame and radii; the domain from `ConicDomainOfNurbs`), keeping that NURBS.
/// A circle's NURBS must pass SMLib's own test (`SmCircle::IsNurbCurveCircle`), whose circle is
/// not the one kept (its frame has its x axis towards the NURBS's start), and the kept circle
/// must hold the same NURBS (`SameNurbsCurve`), else `SM_ERR_INVALID_INPUT`. Here, unlike
/// upstream, a circle whose NURBS fails the test is read as that NURBS, as
/// [`classify_edge_curve`] writes such a circle on the way out: the test scales its zero with the
/// curve's distance from the origin, so an arc a tolerance long passes it near the origin and
/// fails it once the body is moved far away. The edge's range is already in the NURBS's
/// parameter, as every edge's with a form is.
fn make_edge_curve(k: &Kernel, ty: i64, d_min: f64, d_max: f64, e: &EdgeIn<'_>, c: &mut Cursor, form: bool) -> Result<Curve> {
    if form {
        let circle = ty == CURVE_CIRCLE_I;
        let i = if circle {
            c.circle += 1;
            c.circle - 1
        } else {
            c.ellipse += 1;
            c.ellipse - 1
        };
        let nurbs = bspline_curve_3d(e, c)?;
        let (o, z, x, y, rx, ry) = if circle {
            let r = get(e.circle_radius, i)?;
            (get3(e.circle_center, i)?, get3(e.circle_axis, i)?, get3(e.circle_ref, i)?, get3(e.circle_y_axis, i).ok(), r, r)
        } else {
            let (rx, ry) = (get(e.ellipse_x, i)?, get(e.ellipse_y, i)?);
            (get3(e.ellipse_center, i)?, get3(e.ellipse_axis, i)?, get3(e.ellipse_ref, i)?, get3(e.ellipse_y_axis, i).ok(), rx, ry)
        };
        if circle && !circle_test_finds(k, &nurbs)? {
            return Ok(Curve::from(nurbs));
        }
        let placement = conic_placement(o, z, x, y)?;
        let (x, y) = (placement.x_axis(), placement.y_axis());
        let domain = conic_domain_of_nurbs(&nurbs, o, x, y, rx, ry).ok_or_else(|| bad("a conic NURBS off its conic"))?;
        let opts = EllipseOptions { dim: 3, nurb: Some(&nurbs), inside_out: false };
        if circle {
            let cir = Ellipse::new_circle(k, o, x, y, domain, rx, &opts).map_err(sc("SmCircle::SmCircle"))?;
            let kept = nurb_of(cir.base())?;
            if !nurbs.gw_nurb().is_some_and(|want| same_nurbs_curve(want, kept)) {
                return Err(bad("a circle that does not keep its NURBS"));
            }
            return Ok(Curve::from(cir));
        }
        let el = Ellipse::new(k, o, x, y, domain, rx, ry, &opts).map_err(sc("SmEllipse::SmEllipse"))?;
        return Ok(Curve::from(el));
    }
    if ty == CURVE_NURBS_I {
        return bspline_curve_3d(e, c).map(Curve::from);
    }
    if ty == CURVE_CIRCLE_I {
        let i = c.circle;
        c.circle += 1;
        let r = get(e.circle_radius, i)?;
        return build_analytic_edge_curve(k, ty, d_min, d_max, get3(e.circle_center, i)?, get3(e.circle_axis, i)?, get3(e.circle_ref, i)?, r, r);
    }
    if ty == CURVE_LINE_I {
        let i = c.line;
        c.line += 1;
        let zero = Vec3::new(0.0, 0.0, 0.0);
        return build_analytic_edge_curve(k, ty, d_min, d_max, get3(e.line_origin, i)?, get3(e.line_direction, i)?, zero, 0.0, 0.0);
    }
    let i = c.ellipse;
    c.ellipse += 1;
    build_analytic_edge_curve(
        k,
        ty,
        d_min,
        d_max,
        get3(e.ellipse_center, i)?,
        get3(e.ellipse_axis, i)?,
        get3(e.ellipse_ref, i)?,
        get(e.ellipse_x, i)?,
        get(e.ellipse_y, i)?,
    )
}

/// How far a conic edge's NURBS may lie from the conic its record names, export and import alike:
/// 1e-9 of the radii plus the edge's distance from the origin (its ends `a` and `b`), so the
/// rounding of coordinates far from the origin counts as it does at the export's check. An edge the
/// export writes as a conic is read back as one, wherever it lies.
fn conic_match_tol(r1: f64, r2: f64, a: Point3, b: Point3) -> f64 {
    1e-9 * (1.0 + r1 + r2 + a.max_dimension() + b.max_dimension())
}

/// The placement of the conic with axis `z`, reference `x` and Y axis `y`: made from `z` and `x`
/// (`SetSTEPCanonical`), or `x` and `y` to the bit where the kernel takes them as they are
/// ([`plane_placement`]), a record may hold them ([`squared`]) and they are the same placement. Made again each time, their last digits
/// moved whenever a body was read, so nothing on its circles was the same after a boolean and all
/// of it was checked anew.
fn conic_placement(o: Point3, z: Vec3, x: Vec3, y: Option<Vec3>) -> Result<Axis2Placement> {
    let mut made = Axis2Placement::default();
    made.set_step_canonical(o, z, x).map_err(|_| bad("a conic NURBS off its conic"))?;
    let own = y.and_then(|y| plane_placement(o.to_array(), x.to_array(), y.to_array()).ok().filter(|p| p.x_axis() == x && p.y_axis() == y));
    Ok(own.filter(|own| own.is_orthonormal() && own.approx_eq(&made)).unwrap_or(made))
}

/// `ConicDomainOfNurbs`: the domain in degrees of the conic (centre `o`, orthonormal axes `x` and
/// `y`, radii `rx`, `ry`) the NURBS traces; `None` when a point is off that conic by more than
/// [`conic_match_tol`] or the NURBS turns clockwise about its axis.
fn conic_domain_of_nurbs(nurbs: &BSplineCurve, o: Point3, x: Vec3, y: Vec3, rx: f64, ry: f64) -> Option<Extent1d> {
    if !(rx > 0.0 && ry > 0.0) {
        return None;
    }
    let z = x.cross(y);
    let ivl = nurbs.natural_interval();
    let tol = conic_match_tol(rx, ry, nurbs.evaluate_point(ivl.min()).ok()?, nurbs.evaluate_point(ivl.max()).ok()?);
    let angle = |t: f64| -> Option<f64> {
        let p = nurbs.evaluate_point(t).ok()?;
        let d = p - o;
        let (u, v) = (d.dot(x) / rx, d.dot(y) / ry);
        // (hypot - 1) scaled by the larger radius bounds the point's distance off the conic in its plane
        let on = ((u.det_hypot(v)) - 1.0).abs() * rx.max(ry) <= tol && d.dot(z).abs() <= tol;
        on.then(|| v.det_atan2(u) * 180.0 / std::f64::consts::PI)
    };
    let n = 16;
    let (mut a0, mut prev) = (0.0, 0.0);
    for step in 0..=n {
        let a = angle(ivl.min() + (ivl.max() - ivl.min()) * f64::from(step) / f64::from(n))?;
        if step == 0 {
            a0 = a;
        } else if !(ieee_remainder(a - prev, 360.0) > 0.0) {
            return None;
        }
        prev = a;
    }
    let mut sweep = (prev - a0 + 720.0) % 360.0;
    if sweep <= 1e-9 {
        sweep = 360.0;
    }
    if a0 + sweep > 360.0 { Some(Extent1d::from_raw(a0 - 360.0, a0 - 360.0 + sweep)) } else { Some(Extent1d::from_raw(a0, a0 + sweep)) }
}

/// `std::remainder`: `x - n * y` with `n` the integer nearest `x / y`, ties to even.
fn ieee_remainder(x: f64, y: f64) -> f64 {
    let q = x / y;
    let mut n = q.round();
    if (q - q.trunc()).abs() == 0.5 && n % 2.0 != 0.0 {
        n -= q.signum();
    }
    x - n * y
}

/// `FlatToBrepData`: the validated arrays as `SmBrepData`. Edges are `[face edges, wire edges]`,
/// vertices `[point-shell vertices, vertices]`, edgeuses `[wire edgeuses, face edgeuses]`.
/// A cylinder face with two readings is on its second where `second` names the face, and else on
/// its first: its NURBS form, then the cylinder [`checked_cylinder_on_written_form`] gives; or the
/// written cylinder, then the found one ([`written_cylinder_unless_found_is_it`]). The second value
/// names the faces that have two.
fn flat_to_brep_data(k: &Kernel, f: &In<'_>, s: &Shape, second: &[usize]) -> Result<(BrepData, Vec<usize>)> {
    let mut offered = Vec::new();
    let xsect = get(f.r(TOLERANCE), 0)?;
    let zone = xsect / 2.0;
    let mut d = BrepData::new(UNSURE, DataSourceType::default());
    d.data_source_type = DataSourceType::Usd;
    d.zone_tol_3d = zone;
    d.approx_tol_3d = xsect / 4.0;
    d.start_region = 0;
    d.num_regions = s.regions as u64;
    d.color = Vec3::new(0.0, 0.0, 0.0);
    d.is_geom_borrowed = false;
    let mut next_key = 1u64;
    let mut key = || {
        next_key += 1;
        ObjectKey(next_key - 1)
    };
    let (n_edges, n_wire, n_point) = (s.edges as u64, s.wire_edges as u64, s.point_shells as u64);
    let undefined = |t: &mut solidcore::topology::brep_data::TopologyData| {
        t.flags = 0;
        t.user_index1 = 0;
        t.user_index2 = 0;
    };

    // Regions
    let mut start_shell = 0u64;
    for i in 0..s.regions {
        let mut r = RegionData::default();
        r.start_shell = start_shell;
        r.num_shells = get(f.i(REGION_SHELL_COUNT), i)? as u64;
        r.is_void = i32::from(get(f.i(REGION_TYPE), i)? == 1);
        undefined(&mut r.topology);
        start_shell += r.num_shells;
        d.regions.push(r);
    }

    // Shells, the wire edges' edgeuses (first in the edgeuse list) and point-shell vertices
    let mut faceuse_start = 0u64;
    let mut wire = 0u64;
    let mut point = 0usize;
    for i in 0..s.shells {
        let mut sd = ShellData::default();
        let (n_fu, n_we) = (get(f.i(SHELL_FACEUSE_COUNT), i)? as u64, get(f.i(SHELL_WIRE_EDGE_COUNT), i)? as u64);
        sd.shell_type = if n_fu > 0 {
            0
        } else if n_we > 0 {
            1
        } else {
            2
        };
        sd.num_faceuses = 0;
        undefined(&mut sd.topology);
        if n_fu > 0 {
            sd.faceuse_start = faceuse_start;
            sd.num_faceuses = n_fu;
            faceuse_start += n_fu;
        }
        if n_we > 0 {
            sd.edge = wire + n_edges;
            for _ in 0..n_we {
                let mut eu = EuData::default();
                eu.eu_type = 2;
                eu.edge = n_edges + wire;
                eu.shell = i as u64;
                eu.orientation = 1;
                undefined(&mut eu.topology);
                eu.mate_flags = 0;
                eu.mate_user_index1 = 0;
                eu.mate_user_index2 = 0;
                eu.uv_curve = NO_OBJECT;
                d.edgeuses.push(eu);
                wire += 1;
            }
        }
        if sd.shell_type == 2 {
            sd.vertex = point as u64;
            let mut v = VertexData::default();
            v.zone_tol_3d = zone;
            undefined(&mut v.topology);
            v.point = get3(f.r(SHELL_POINT_POSITION), point)?;
            d.vertices.push(v);
            point += 1;
        }
        d.shells.push(sd);
    }

    // Faceuses
    for i in 0..s.faceuses {
        let mut fu = FaceuseData::default();
        fu.face = get(f.i(FACEUSE_FACE), i)? as u64;
        fu.orientation = i32::from(get(f.i(FACEUSE_ORIENTATION), i)? == 1);
        undefined(&mut fu.topology);
        d.faceuses.push(fu);
    }

    // Faces and their surfaces
    let mut start_loop = 0u64;
    let mut nurbs_cursor = Cursor::default();
    let (mut i_sphere, mut i_plane, mut i_cyl, mut i_cone, mut i_torus, mut i_ball) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    for i in 0..s.faces {
        let ty = get(f.i(FACE_SURFACE_TYPE), i)?;
        let form = ty != SURFACE_NURBS_I && ty != SURFACE_BALL_PATCH_I && face_has_nurbs(f, i);
        // "rectangular" -> TRUE; "general" -> UNSURE (not determined)
        let rectangular = if get(f.i(FACE_TRIM_TYPE), i)? == 1 { 1 } else { UNSURE };
        let r = f.r(FACE_RANGE);
        let (mut u0, mut v0, mut u1, mut v1) = (get(r, 4 * i)?, get(r, 4 * i + 1)?, get(r, 4 * i + 2)?, get(r, 4 * i + 3)?);
        // analytic angles: radians to SMLib's degrees (a NURBS form's range is its own)
        if !form {
            if ty == SURFACE_SPHERE_I || ty == SURFACE_TORUS_I {
                (u0, v0, u1, v1) =
                    (radians_to_smlib_degrees(u0), radians_to_smlib_degrees(v0), radians_to_smlib_degrees(u1), radians_to_smlib_degrees(v1));
            } else if ty == SURFACE_CYLINDER_I || ty == SURFACE_CONE_I {
                (u0, u1) = (radians_to_smlib_degrees(u0), radians_to_smlib_degrees(u1));
            }
        }
        let mut domain = extent2d(u0, v0, u1, v1)?;
        let mut fd = FaceData::default();
        fd.zone_tol_3d = zone;
        fd.surface = d.surfaces.len() as u64;
        fd.start_loop = start_loop;
        fd.num_loops = get(f.i(FACE_LOOP_COUNT), i)? as u64;
        fd.uv_domain = domain;
        fd.rectangular_trim = rectangular;
        undefined(&mut fd.topology);

        let mut surface: Surface = if form {
            // an analytic face with its NURBS form: that NURBS as the class the arrays name
            let j_sphere = i_sphere;
            i_sphere += usize::from(ty == SURFACE_SPHERE_I);
            let j_cyl = i_cyl;
            i_cyl += usize::from(ty == SURFACE_CYLINDER_I);
            let j_cone = i_cone;
            i_cone += usize::from(ty == SURFACE_CONE_I);
            let j_torus = i_torus;
            i_torus += usize::from(ty == SURFACE_TORUS_I);
            let nurbs = bspline_surface_3d(f, &mut nurbs_cursor)?;
            let written =
                if ty == SURFACE_CYLINDER_I && f.0.preserve_thread_cylinders { cylinder_on_written_form(k, f, j_cyl, &nurbs)? } else { None };
            let found = match written {
                Some(cylinder) => Some(cylinder),
                None => analytic_of_nurbs(k, &nurbs, ty, xsect)?,
            };
            // a sphere, torus or cone the form does not prove, or a sphere, torus or cylinder that
            // was not found: the arrays' own, where the kernel proves the form on it. The test's
            // zero for a cylinder is 1e-10 (1 + the largest coordinates of two corners), 4e-5 at
            // (100000, -200000, 50000), where a wall of radius 2e-5 (4e-5 across) reads as a point.
            // As its NURBS form that wall failed the body's check at its seam (#32254). Other such
            // faces pass as their NURBS form and fail as the cylinder, so the form comes first.
            let found = if ty == SURFACE_SPHERE_I || ty == SURFACE_TORUS_I {
                let j = if ty == SURFACE_SPHERE_I { j_sphere } else { j_torus };
                surface_of_arrays(k, f, ty, j, &nurbs, found.as_ref())?.or(found)
            } else if ty == SURFACE_CONE_I {
                match found.map(|cone| cone_on_its_form(k, &nurbs, cone)).transpose()? {
                    Some((cone, false)) => Some(surface_of_arrays(k, f, ty, j_cone, &nurbs, None)?.unwrap_or(cone)),
                    found => found.map(|(cone, _)| cone),
                }
            } else if ty == SURFACE_CYLINDER_I {
                // no first reading is the NURBS form
                let (first, other) = match found {
                    None => (None, checked_cylinder_on_written_form(k, f, j_cyl, &nurbs)?),
                    // a cylinder the test found off its written one by rounding: the written one (#29904)
                    Some(cylinder) if !f.0.preserve_thread_cylinders => {
                        let (first, other) = written_cylinder_unless_found_is_it(k, f, j_cyl, &nurbs, cylinder)?;
                        (Some(first), other)
                    }
                    found => (found, None),
                };
                if other.is_some() {
                    offered.push(i);
                }
                if second.contains(&i) { other.or(first) } else { first }
            } else {
                found
            };
            match found {
                Some(analytic) => analytic,
                // A cone whose ends are closer along its axis than SMLib names a cone (a shoulder
                // a few ten-thousandths of a millimetre deep) is its NURBS form, exactly: the face
                // keeps that, on the range and trims it already carries. So is a torus no reading
                // gives: its tube shows too short an arc for SMLib's test to find it, and the
                // arrays' own numbers are not proved on the form. So, unlike upstream, is a sphere or
                // cylinder neither SMLib's test nor the arrays' own numbers give on the form, or whose
                // cylinder fails its own check or was not needed: the form is the face exactly, on the
                // range and trims it carries.
                None => Surface::from(nurbs),
            }
        } else if ty == SURFACE_SPHERE_I {
            let j = i_sphere;
            i_sphere += 1;
            let p = placement(get3(f.r(FACE_SPHERE_CENTER), j)?, get3(f.r(FACE_SPHERE_AXIS), j)?, get3(f.r(FACE_SPHERE_REF_DIRECTION), j)?)?;
            Surface::from(Sphere::create_canonical(k, &p, get(f.r(FACE_SPHERE_RADIUS), j)?).map_err(sc("SmSphere::CreateCanonical"))?)
        } else if ty == SURFACE_PLANE_I {
            let j = i_plane;
            i_plane += 1;
            let p = plane_placement(
                get3(f.r(FACE_PLANE_ORIGIN), j)?.to_array(),
                get3(f.r(FACE_PLANE_REF_DIRECTION), j)?.to_array(),
                get3(f.r(FACE_PLANE_Y_AXIS), j)?.to_array(),
            )?;
            // its domain is restricted below without changing its parameterisation
            Surface::from(Plane::create_canonical(&p).map_err(sc("SmPlane::CreateCanonical"))?)
        } else if ty == SURFACE_CYLINDER_I {
            let j = i_cyl;
            i_cyl += 1;
            let (placement, radius) = cylinder_parameters(f, j)?;
            Surface::from(Cone::create_canonical_cylinder(k, &placement, radius).map_err(sc("SmCylinder::CreateCanonical"))?)
        } else if ty == SURFACE_CONE_I {
            let j = i_cone;
            i_cone += 1;
            let mut origin = get3(f.r(FACE_CONE_ORIGIN), j)?;
            let mut z = get3(f.r(FACE_CONE_AXIS), j)?;
            let x = get3(f.r(FACE_CONE_REF_DIRECTION), j)?;
            let radius = get(f.r(FACE_CONE_RADIUS), j)?;
            let mut semi = rad2deg(get(f.r(FACE_CONE_SEMI_ANGLE), j)?);
            // a negative semi-angle is the same cone with its axis and both parameters reversed
            if semi < 0.0 {
                semi = -semi;
                z = Vec3::new(-z.x, -z.y, -z.z);
                domain = extent2d(-domain.u_max(), -domain.v_max(), -domain.u_min(), -domain.v_min())?;
            }
            let mut cone = None;
            if domain.is_bounded() {
                // the finite segment, built at its bottom and its axial parameter then [0, height]
                let (vmin, vmax) = (domain.v_min(), domain.v_max());
                let height = vmax - vmin;
                let tan = deg2rad(semi).det_tan();
                let (bottom, top) = (radius + vmin * tan, radius + vmax * tan);
                if height > EFF_ZERO && bottom >= -EFF_ZERO && top >= -EFF_ZERO {
                    origin += z * vmin;
                    let p = placement(origin, z, x)?;
                    cone = Some(
                        Cone::create_canonical(k, &p, bottom.max(0.0), top.max(0.0), height, false, false).map_err(sc("SmCone::CreateCanonical")),
                    );
                    domain = extent2d(domain.u_min(), 0.0, domain.u_max(), height)?;
                }
            } else {
                let p = placement(origin, z, x)?;
                cone = Some(Cone::create_canonical_with_semi_angle(k, &p, radius, semi, None, false, false).map_err(sc("SmCone::CreateCanonical")));
            }
            Surface::from(cone.ok_or_else(|| bad("a cone segment through its apex"))??)
        } else if ty == SURFACE_TORUS_I {
            let j = i_torus;
            i_torus += 1;
            let p = placement(get3(f.r(FACE_TORUS_ORIGIN), j)?, get3(f.r(FACE_TORUS_AXIS), j)?, get3(f.r(FACE_TORUS_REF_DIRECTION), j)?)?;
            let (major, minor) = (get(f.r(FACE_TORUS_MAJOR_RADIUS), j)?, get(f.r(FACE_TORUS_MINOR_RADIUS), j)?);
            Surface::from(Torus::create_canonical(k, &p, major, minor, TorusOptions::default(), None).map_err(sc("SmTorus::CreateCanonical"))?)
        } else if ty == SURFACE_BALL_PATCH_I {
            // its net, on the sphere of its definition (`SmBallPatch::Create`)
            let j = i_ball;
            i_ball += 1;
            let net = bspline_surface_3d(f, &mut nurbs_cursor)?;
            let reals = f.r(FACE_DEFINITION_REALS);
            let at = |c: usize| j.checked_mul(4).and_then(|x| x.checked_add(c)).map_or_else(|| Err(bad("index past its array")), |x| get(reals, x));
            let (centre, radius) = (Point3::new(at(0)?, at(1)?, at(2)?), at(3)?);
            Surface::from(BallPatch::create(&net, centre, radius).map_err(sc("SmBallPatch::Create"))?)
        } else {
            Surface::from(bspline_surface_3d(f, &mut nurbs_cursor)?)
        };

        // An analytic surface over its STEP range, and the face's domain its NURBS image (the
        // natural domain the topology build intersects with).
        if ty != SURFACE_NURBS_I && ty != SURFACE_BALL_PATCH_I && !form && domain.is_bounded() {
            surface.adjust_step_uv_domain(k, &domain).map_err(sc("AdjustSTEPUVDomain"))?;
            let nurbs_domain = surface.convert_domain_from_step_to_nurbs(k, &domain).map_err(sc("ConvertDomainFromSTEPToNURBS"))?;
            fd.uv_domain = extent2d(nurbs_domain.u_min(), nurbs_domain.v_min(), nurbs_domain.u_max(), nurbs_domain.v_max())?;
        }
        d.surfaces.push(Keyed { key: key(), object: surface });
        start_loop += fd.num_loops;
        d.faces.push(fd);
    }

    // Loops; each edgeuse's loop and face follow from the loop counts
    let mut eu_loop = vec![0u64; s.edgeuses];
    let mut eu_face = vec![0usize; s.edgeuses];
    // (face, vertex) of each vertex loop
    let mut loop_vertices = Vec::new();
    {
        let mut next_eu = n_wire;
        let (mut eu, mut face) = (0usize, 0usize);
        let mut face_loop_end = if s.faces > 0 { get(f.i(FACE_LOOP_COUNT), 0)? as usize } else { 0 };
        for l in 0..s.loops {
            while l >= face_loop_end && face + 1 < s.faces {
                face += 1;
                face_loop_end += get(f.i(FACE_LOOP_COUNT), face)? as usize;
            }
            let n_eu = get(f.i(LOOP_EDGEUSE_COUNT), l)? as u64;
            let mut ld = LoopData::default();
            ld.loop_type = if n_eu > 0 { 0 } else { 1 };
            ld.num_eu = n_eu;
            undefined(&mut ld.topology);
            if n_eu > 0 {
                ld.start_eu = next_eu;
                next_eu += n_eu;
                for _ in 0..n_eu {
                    *eu_loop.get_mut(eu).ok_or_else(|| bad("edgeuse count"))? = l as u64;
                    *eu_face.get_mut(eu).ok_or_else(|| bad("edgeuse count"))? = face;
                    eu += 1;
                }
            } else {
                // no SmEUData for a loop vertex
                ld.vertex = n_point + get(f.i(LOOP_VERTEX), l)? as u64;
                loop_vertices.push((face, ld.vertex));
            }
            d.loops.push(ld);
        }
    }

    // Edgeuses (face edges; the wire edges' came with their shells)
    let mut prim_eu = vec![NO_OBJECT as i64; s.edges];
    let mut uv_cursor = Cursor::default();
    let (eu_next, eu_entry) = (f.i(EDGEUSE_NEXT_RADIAL), f.i(EDGEUSE_RADIAL_ENTRY));
    for kk in 0..s.edgeuses {
        let here = (n_wire + kk as u64) as i64;
        let next = idx(get(eu_next, kk)?)?;
        let next_index = (n_wire as i64) + next as i64;
        let this_top = get(eu_entry, kk)? == 1;
        let next_top = get(eu_entry, next)? == 1;
        let next_flag = if next_top { next_index } else { -next_index - 1 };
        let same = get(f.i(EDGEUSE_ORIENTATION), kk)? == 1;
        let mut eu = EuData::default();
        eu.eu_type = 0;
        eu.edge = get(f.i(EDGEUSE_EDGE), kk)? as u64;
        eu.loop_ = get(&eu_loop, kk)?;
        eu.orientation = i32::from(same);
        eu.downward_lu = false;
        undefined(&mut eu.topology);
        // topEntry: top -> bottom -> next; bottomEntry: bottom -> top -> next
        if this_top {
            eu.next_eu = -here - 1;
            eu.mate_next_eu = next_flag;
        } else {
            eu.next_eu = next_flag;
            eu.mate_next_eu = here;
        }
        eu.uv_curve = NO_OBJECT;
        if s.uv_curves
            && let Some(trim) = bspline_curve_2d(f, &mut uv_cursor, kk, face_has_nurbs(f, get(&eu_face, kk)?), same)?
        {
            eu.uv_curve = d.uv_curves.len() as u64;
            d.uv_curves.push(Keyed { key: key(), object: Curve::from(trim) });
        }
        // the primary edgeuse is the first on the radial list (its mate the second)
        let slot = prim_eu.get_mut(index_u64(eu.edge)?).ok_or_else(|| bad("edgeuse edge"))?;
        if *slot == NO_OBJECT as i64 {
            *slot = if this_top { here } else { -here - 1 };
        }
        d.edgeuses.push(eu);
    }

    // Edges, then wire edges
    for (family, n, offset) in [(&EDGES, s.edges, 0u64), (&WIRE_EDGES, s.wire_edges, n_edges)] {
        let e = EdgeIn::new(f, family);
        let tolerances = if offset == 0 { f.r(EDGE_TOLERANCE) } else { &[] };
        let mut c = Cursor::default();
        for i in 0..n {
            let mut ed = EdgeData::default();
            ed.zone_tol_3d = if tolerances.is_empty() { zone } else { get(tolerances, i)? / 2.0 };
            let ty = get(e.ty, i)?;
            let form = has_form(e.form, i);
            let (mut lo, mut hi) = (get(e.range, 2 * i)?, get(e.range, 2 * i + 1)?);
            // circle and ellipse ranges are radians; SMLib's circles and ellipses take degrees
            if !form && (ty == CURVE_CIRCLE_I || ty == CURVE_ELLIPSE_I) {
                (lo, hi) = (radians_to_smlib_degrees(lo), radians_to_smlib_degrees(hi));
            }
            if !(lo <= hi) {
                return Err(bad("edge range"));
            }
            ed.interval = Extent1d::from_raw(lo, hi);
            ed.curve = d.curves_3d.len() as u64;
            ed.start_vertex = n_point + get(e.vertices, 2 * i)? as u64;
            ed.end_vertex = n_point + get(e.vertices, 2 * i + 1)? as u64;
            // a wire edge's edgeuse index is its index among the wire edges
            ed.prim_eu = if offset == 0 { get(&prim_eu, i)? } else { i as i64 };
            undefined(&mut ed.topology);
            let curve = make_edge_curve(k, ty, lo, hi, &e, &mut c, form)?;
            d.curves_3d.push(Keyed { key: key(), object: curve });
            d.edges.push(ed);
        }
    }

    // Vertices
    for v in 0..s.vertices {
        let mut vd = VertexData::default();
        vd.zone_tol_3d = match f.r(VERTEX_TOLERANCE) {
            [] => zone,
            t => get(t, v)? / 2.0,
        };
        undefined(&mut vd.topology);
        vd.point = get3(f.r(VERTEX_POSITION), v)?;
        d.vertices.push(vd);
    }
    own_tolerances(&mut d, f, &eu_face, &loop_vertices, n_point)?;
    Ok((d, offered))
}

/// The B-rep's and each face's tolerance from the edges' and vertices' own, when the arrays carry
/// them. TOLERANCE is the largest tolerance in arrays SMLib writes, and MakeTopologyFromData
/// raises every entity to the B-rep's: taken as the B-rep's, it would become every entity's, and
/// each crossing between the kernels spread the largest over the whole body. Each written edge or
/// vertex tolerance is at least the B-rep's and its faces' (`ZoneTolWithFaces`), so the B-rep's is
/// at most the least of them and a face's at most the least of its edges' and loop vertices'.
fn own_tolerances(d: &mut BrepData, f: &In<'_>, eu_face: &[usize], loop_vertices: &[(usize, u64)], n_point: u64) -> Result<()> {
    if f.r(EDGE_TOLERANCE).is_empty() || f.r(VERTEX_TOLERANCE).is_empty() {
        return Ok(());
    }
    let zone = d.zone_tol_3d;
    let mut faces = vec![f64::INFINITY; d.faces.len()];
    let mut lower = |face: usize, t: f64| -> Result<()> {
        let slot = faces.get_mut(face).ok_or_else(|| bad("edgeuse face"))?;
        *slot = slot.min(t);
        Ok(())
    };
    for (kk, &face) in eu_face.iter().enumerate() {
        let edge = index_u64(get(f.i(EDGEUSE_EDGE), kk)? as u64)?;
        lower(face, d.edges.get(edge).ok_or_else(|| bad("edgeuse edge"))?.zone_tol_3d)?;
    }
    for &(face, vertex) in loop_vertices {
        lower(face, d.vertices.get(index_u64(vertex)?).ok_or_else(|| bad("loop vertex"))?.zone_tol_3d)?;
    }
    let face_edges = d.edges.len().min(f.r(EDGE_TOLERANCE).len());
    let own_vertices = d.vertices.iter().skip(index_u64(n_point)?).map(|v| v.zone_tol_3d);
    let least = d.edges.iter().take(face_edges).map(|e| e.zone_tol_3d).chain(own_vertices).fold(zone, f64::min);
    if !(least.is_finite() && least > 0.0) {
        return Ok(());
    }
    d.zone_tol_3d = least;
    for (fd, t) in d.faces.iter_mut().zip(faces) {
        fd.zone_tol_3d = if t.is_finite() { t.min(zone) } else { zone };
    }
    Ok(())
}

/// An `SmExtent2d` with its ends in order (`Set`, `SetMinMax`).
fn extent2d(u0: f64, v0: f64, u1: f64, v1: f64) -> Result<Extent2d> {
    if !(u0 <= u1 && v0 <= v1) {
        return Err(bad("a domain with its ends reversed"));
    }
    Ok(Extent2d::from_bounds(u0, v0, u1, v1))
}

/// A body from the flat arrays the C API imports (`BrepFromFlat`): `Validate`,
/// `FlatToBrepData`, then `MakeTopologyFromData` with the B-rep's tolerance as it is ([`own_tolerances`]) and no UV
/// trims or analytic conversion made; it heals unless `SOURCE` says SMLib wrote the arrays.
#[cfg(test)]
pub(crate) fn from_arrays(a: &Arrays) -> Result<Body> {
    from_arrays_with_shell_order(a, false).map(|(body, _)| body)
}

/// Reuse an enclosing shell order only for trusted arrays exported from a checked body.
pub(crate) fn from_arrays_with_shell_order(a: &Arrays, shell_order_proven: bool) -> Result<(Body, bool)> {
    let f = In(a);
    let s = validate(&f).map_err(|why| Error::Record(crate::import::Unsupported::invalid(format!("flat arrays: {why}"))))?;
    let (b, proven) = run("BrepFromFlat", |k| Ok(brep_from_flat(k, &f, &s, shell_order_proven)))??;
    Ok((Body::from_kernel(b), proven))
}

fn brep_from_flat(k: &mut Kernel, f: &In<'_>, s: &Shape, shell_order_proven: bool) -> Result<(Brep, bool)> {
    let (mut data, offered) = flat_to_brep_data(k, f, s, &[])?;
    let mut b = brep_from_data(k, f, &mut data)?;
    // The tests leave UV curves, caches, and raised tolerances on the B-rep they run on, so they
    // run on a copy: where no face fails them, the B-rep returned is the one built from the first
    // readings, untouched. With the tests run on that B-rep itself, the check refused very thin
    // holes far from the origin that build without them (#32254).
    let failing = if offered.is_empty() {
        Vec::new()
    } else {
        let mut probe = b.clone_for_trial().map_err(sc("SmBrep::Copy"))?;
        faces_failing_seam_tests(k, &mut probe, &offered)?
    };
    if !failing.is_empty() {
        let (mut data, _) = flat_to_brep_data(k, f, s, &failing)?;
        b = brep_from_data(k, f, &mut data)?;
        let sound = faces_sound(k, &mut b, &failing)?;
        if sound.len() < failing.len() {
            let (mut data, _) = flat_to_brep_data(k, f, s, &sound)?;
            b = brep_from_data(k, f, &mut data)?;
        }
    }
    // Trusted data keeps its region shell lists verbatim (build_regions appends them in
    // order). Other data can go through the healer before the order is checked.
    let trusted = f.i(SOURCE).first() == Some(&1);
    let proven = (trusted && shell_order_proven) || put_enclosing_shells_first(k, &mut b, trusted)?;
    Ok((b, proven))
}

/// Which of the `faces` (by their place in the arrays, which is their id in the new B-rep) the
/// face check's seam tests fail (`SmFace::Test` 29, 31 and 36). A face the healer removed is not
/// one of them.
fn faces_failing_seam_tests(k: &Kernel, b: &mut Brep, faces: &[usize]) -> Result<Vec<usize>> {
    let mut failing = Vec::new();
    for &i in faces {
        let face = FaceId::from_index(u32::try_from(i).map_err(|_| bad("face index"))?);
        if b.face(face).is_ok() && !solidcore_ops::face_surface::passes_its_seam_tests(k, b, face).map_err(sc("SmFace::HasSeamProblem"))? {
            failing.push(i);
        }
    }
    Ok(failing)
}

/// Which of the `faces`, now on their second reading, can stay on it: those that pass the seam
/// tests and whose edges lie on the surface within their tolerances, as the body's check measures
/// both. The others go back to the first.
fn faces_sound(k: &Kernel, b: &mut Brep, faces: &[usize]) -> Result<Vec<usize>> {
    let mut sound = Vec::new();
    for &i in faces {
        let face = FaceId::from_index(u32::try_from(i).map_err(|_| bad("face index"))?);
        let stays = b.face(face).is_err()
            || (solidcore_ops::face_surface::passes_its_seam_tests(k, b, face).map_err(sc("SmFace::HasSeamProblem"))?
                && solidcore_ops::face_surface::its_edges_lie_on_it(k, b, face).map_err(sc("SmEdgeuse::CalcMaxEdgeFaceGap"))?);
        if stays {
            sound.push(i);
        }
    }
    Ok(sound)
}

fn brep_from_data(k: &mut Kernel, f: &In<'_>, data: &mut BrepData) -> Result<Brep> {
    // no heal for B-reps SMLib wrote
    let trusted = f.i(SOURCE).first() == Some(&1);
    data.set_healer_version(if trusted { HEALER_VERSION } else { HEALER_VERSION - 2 });
    let mut b = Brep::new_with_infinite_region().map_err(sc("SmBrep::SmBrep"))?;
    let mut store = AttributeStore::default();
    let mut records = NotifyRecords::new();
    let next_key = (data.uv_curves.len() + data.curves_3d.len() + data.surfaces.len()) as u64 + 1;
    let mut env = TopologyEnv { all_attributes: &[], attributes: &mut store, key_of: &key_of, records: &mut records, next_key };
    let options = MakeTopologyOptions {
        make_uv_trim_curves: false,
        add_analytics: false,
        force_same_tol: true,
        check_uv_trim_curves: false,
        always_heal: false,
        healer_enabled: true,
    };
    make_topology_from_data(k, &mut b, data, &mut env, options).map_err(sc("SmBrep::MakeTopologyFromData"))?;
    Ok(b)
}

/// The most `SmShell::IsInnerShellOf` calls one conversion makes; a body that would need more
/// is refused instead of ray casting without end.
const MAX_CONTAINMENT_TESTS: usize = 1 << 16;

#[cfg(test)]
thread_local! {
    /// The containment tests ([`shell::is_inner_shell_of`]) made on this thread, for the tests
    /// that a conversion keeping a given shell order makes none.
    pub(crate) static CONTAINMENT_TESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `PutEnclosingShellsFirst` (capi `smlib_flat.cpp`): SMLib takes the first shell of every region
/// but the infinite one as the shell that encloses the region, the others lying inside it
/// (`SmBrep::AssertValid` test 12). The arrays may list a region's shells in any order, so the one
/// that encloses all the others is put first, decided by `SmShell::IsInnerShellOf`
/// ([`shell::is_inner_shell_of`]). Candidates are the closed face-use shells whose bounding box
/// can be computed, largest box first (a stable sort: equal boxes keep the arrays' order). Only
/// `SM_TRUE` counts as inside: `SM_FALSE` and `SM_UNSURE` rule the candidate out, as the capi's
/// `== TRUE`, and a region where no candidate is shown to enclose the others keeps its order.
/// solidcore errors the C++ has no counterpart for (a call without a port, a dangling id) refuse
/// the conversion, as does a body needing more than [`MAX_CONTAINMENT_TESTS`] containment tests.
///
/// Each test casts a ray through every face of the body, which takes seconds on a part of a few
/// thousand. In data SMLib wrote (`trusted`), where every other shell's box leaves at least one
/// corner point (vertex) of the first shell strictly outside it
/// ([`each_other_box_leaves_out_a_first_corner`]), no other shell can enclose the first (a shell
/// that encloses the first holds all of the first inside its box), so no test could change the
/// order: none is made, the order stays as it is, and the region is not proven (the boxes do not
/// show that the first shell encloses the others). Shells without vertices (such as a whole sphere
/// or torus) have no corner point to rule the others out, so their containment tests still run.
fn put_enclosing_shells_first(k: &mut Kernel, b: &mut Brep, trusted: bool) -> Result<bool> {
    let infinite = b.infinite_region();
    let mut tests = 0usize;
    let mut proven = true;
    // the body's search trees, one for all its shells
    let mut rays = None;
    for r in bl::regions(b, None).map_err(sc("GetRegions"))? {
        if Some(r) == infinite {
            continue;
        }
        let shells = b.region(r).map_err(sc("GetShells"))?.shells.clone();
        if shells.len() < 2 {
            continue;
        }
        let mut candidates: Vec<(f64, ShellId)> = Vec::new();
        let mut boxes: Vec<(Point3, Point3)> = Vec::new();
        for &s in &shells {
            let rec = b.shell(s).map_err(sc("GetShells"))?;
            if !rec.is_faceuse_shell() || !rec.is_closed(b, s).map_err(sc("SmShell::IsClosed"))? {
                continue;
            }
            match calculate_shell_bounding_box(k, b, s, false) {
                Ok(bx) => {
                    let size = bx.size();
                    candidates.push((size.x * size.y * size.z, s));
                    boxes.push((bx.min(), bx.max()));
                }
                Err(e) if e.is_unported() => return Err(sc("SmShell::CalculateBoundingBox")(e)),
                // != SM_SUCCESS: not a candidate
                Err(_) => {}
            }
        }
        // Every shell a candidate, so `boxes` in the region's own order.
        if trusted && boxes.len() == shells.len() && each_other_box_leaves_out_a_first_corner(k, b, &shells, &boxes)? {
            proven = false;
            continue;
        }
        // stable: equal boxes keep the arrays' order
        candidates.sort_by(|a, c| c.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut established = false;
        for &(_, candidate) in &candidates {
            let mut encloses = true;
            for &s in &shells {
                if s == candidate {
                    continue;
                }
                tests += 1;
                #[cfg(test)]
                CONTAINMENT_TESTS.with(|c| c.set(c.get() + 1));
                if tests > MAX_CONTAINMENT_TESTS {
                    return Err(bad("too many shells to order (SmShell::IsInnerShellOf)"));
                }
                let rays = rays.get_or_insert_with(|| shell::NestingRays::new(b));
                if shell::is_inner_shell_of_kept(k, b, s, Some(candidate), rays).map_err(sc("SmShell::IsInnerShellOf"))? != shell::SM_TRUE {
                    encloses = false;
                    break;
                }
            }
            if encloses {
                // SmRegion::SetList(candidate): the circular list now starts at it
                let list = &mut b.region_mut(r).map_err(sc("SmRegion::SetList"))?.shells;
                if let Some(at) = list.iter().position(|&s| s == candidate) {
                    list.rotate_left(at);
                    established = true;
                }
                break;
            }
        }
        proven &= established;
    }
    Ok(proven)
}

/// The faces of `s`, each with the vertices of its loops (one shared by two loops is listed twice).
fn shell_face_vertices(b: &Brep, s: ShellId) -> Result<Vec<(FaceId, Vec<VertexId>)>> {
    let mut faces = Vec::new();
    for fu in b.shell(s).map_err(sc("GetShells"))?.get_faceuses().map_err(sc("GetFaceuses"))? {
        let faceuse = b.faceuse(fu).map_err(sc("GetFaceuses"))?;
        let Some(f) = faceuse.face else { continue };
        let mut vertices = Vec::new();
        for &lu in &faceuse.loopuses {
            for v in vertex::loopuse_vertices(b, lu).map_err(sc("GetVertices"))? {
                let missing = || sc("GetVertices")(SolidError::invalid_input("GetVertices", "a vertex use without vertex"));
                vertices.push(v.ok_or_else(missing)?);
            }
        }
        faces.push((f, vertices));
    }
    Ok(faces)
}

/// All distinct vertices of `s`, each with its 3D point and vertex zone tolerance.
fn shell_corner_points(b: &Brep, s: ShellId) -> Result<Vec<(Point3, f64)>> {
    let mut seen = std::collections::HashSet::new();
    let mut corners = Vec::new();
    for (_, vertices) in shell_face_vertices(b, s)? {
        for v in vertices {
            if seen.insert(v) {
                let p = vertex::point(b, v).map_err(sc("SmVertex::GetPoint"))?;
                let tol = vertex::tolerance(b, v).map_err(sc("SmVertex::GetTolerance"))?;
                corners.push((p, tol));
            }
        }
    }
    Ok(corners)
}

/// Largest entity zone tolerance among the faces, edges and vertices of `s` (at least the
/// B-rep's own tolerance), used to pad a tight box that holds no tolerance margin itself.
fn shell_max_tolerance(b: &Brep, s: ShellId) -> Result<f64> {
    let mut max = b.tolerance();
    let mut take = |t: f64| {
        if t.is_finite() && t >= 0.0 && t > max {
            max = t;
        }
    };
    for (f, vertices) in shell_face_vertices(b, s)? {
        take(face_tolerance(b, f)?);
        for v in vertices {
            take(vertex::tolerance(b, v).map_err(sc("SmVertex::GetTolerance"))?);
            // Every edge of the face starts at one of its loops' vertices.
            for e in vertex::edges(b, v, Some(f)).map_err(sc("GetEdges"))? {
                take(edge::tolerance(b, e).map_err(sc("SmEdge::GetTolerance"))?);
            }
        }
    }
    Ok(max)
}

/// Whether `p` (with vertex tolerance `corner_tol`) lies strictly outside `[lo, hi]` beyond
/// `box_tol` and coordinate-scaled numeric rounding: a corner on the box (or within tolerances
/// of it) proves nothing.
fn corner_outside_box(p: Point3, corner_tol: f64, lo: Point3, hi: Point3, box_tol: f64) -> bool {
    let finite = |q: Point3| q.x.is_finite() && q.y.is_finite() && q.z.is_finite();
    if !finite(p) || !finite(lo) || !finite(hi) {
        return false;
    }
    let scale = [p, lo, hi].iter().fold(1.0_f64, |m, q| m.max(q.x.abs()).max(q.y.abs()).max(q.z.abs()));
    let tol = corner_tol.max(0.0) + box_tol.max(0.0) + EFF_ZERO * scale;
    if !tol.is_finite() {
        return false;
    }
    p.x < lo.x - tol || p.x > hi.x + tol || p.y < lo.y - tol || p.y > hi.y + tol || p.z < lo.z - tol || p.z > hi.z + tol
}

/// Whether every other shell's box leaves at least one corner point (vertex) of the first shell
/// strictly outside it: any shell that enclosed the first would hold all of the first inside its
/// box, so such a corner proves the other shell cannot enclose the first.
///
/// Each other shell is checked against its cheap loose box first (which already includes entity
/// tolerances); only when a shell's control-point box extends past every corner of the first does
/// it fall back to that shell's tight box (padded by the shell's max tolerance). A first shell
/// without vertices (such as a whole sphere or torus) has no corner to prove anything, so this
/// returns `false`.
fn each_other_box_leaves_out_a_first_corner(k: &mut Kernel, b: &Brep, shells: &[ShellId], boxes: &[(Point3, Point3)]) -> Result<bool> {
    let Some((&first_shell, other_shells)) = shells.split_first() else { return Ok(false) };
    let corners = shell_corner_points(b, first_shell)?;
    if corners.is_empty() {
        return Ok(false);
    }
    for (&other_shell, &(lo, hi)) in other_shells.iter().zip(&boxes[1..]) {
        if corners.iter().any(|&(p, vt)| corner_outside_box(p, vt, lo, hi, 0.0)) {
            continue;
        }
        match calculate_shell_bounding_box(k, b, other_shell, true) {
            Ok(tight) => {
                let other_tol = shell_max_tolerance(b, other_shell)?;
                if corners.iter().any(|&(p, vt)| corner_outside_box(p, vt, tight.min(), tight.max(), other_tol)) {
                    continue;
                }
                return Ok(false);
            }
            Err(e) if e.is_cancelled() => return Err(sc("SmShell::CalculateBoundingBox")(e)),
            Err(_) => return Ok(false),
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Clamped polynomial B-spline curves (all weights 1, as flat arrays carry every non-rational
    /// edge curve and UV trim) import with `w = NOW`, matching `SmBSplineCurve::CreateCanonical`;
    /// rational curves keep every homogeneous weight (#20422).
    #[test]
    fn clamped_polynomial_bspline_curves_import_as_non_rational() {
        let pts3 = [Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 2.0, 0.0), Point3::new(2.0, 0.0, 1.0)];
        let clamped = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let poly3 = bspline_curve_from_arrays(&pts3, &[1.0; 3], &clamped, 2, 3).unwrap();
        let nurb = poly3.gw_nurb().unwrap();
        assert!(nurb.cpts().iter().all(|p| p.w == NOW), "{:?}", nurb.cpts());

        let unclamped = [-1.0, 0.0, 1.0, 2.0, 3.0, 4.0];
        let poly_unclamped = bspline_curve_from_arrays(&pts3, &[1.0; 3], &unclamped, 2, 3).unwrap();
        assert!(poly_unclamped.gw_nurb().unwrap().cpts().iter().all(|p| p.w == NOW));

        let pts2 = [Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 2.0, 0.0)];
        let poly2 = bspline_curve_from_arrays(&pts2, &[1.0, 1.0], &[0.0, 0.0, 1.0, 1.0], 1, 2).unwrap();
        assert!(poly2.gw_nurb().unwrap().cpts().iter().all(|p| p.w == NOW && p.z == NOZ));

        let w = std::f64::consts::FRAC_1_SQRT_2;
        let arc = [Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0), Point3::new(0.0, 1.0, 0.0)];
        let rat = bspline_curve_from_arrays(&arc, &[1.0, w, 1.0], &clamped, 2, 3).unwrap();
        let got: Vec<[f64; 4]> = rat.gw_nurb().unwrap().cpts().iter().map(|p| [p.x, p.y, p.z, p.w]).collect();
        assert_eq!(got, vec![[1.0, 0.0, 0.0, 1.0], [w, w, 0.0, w], [0.0, 1.0, 0.0, 1.0]]);
    }

    #[test]
    fn corner_outside_box_requires_strict_margin_past_tolerances() {
        let lo = Point3::new(-5.0, -5.0, -5.0);
        let hi = Point3::new(5.0, 5.0, 5.0);
        // On the box boundary or within tolerances + scaled rounding: proves nothing.
        assert!(!corner_outside_box(Point3::new(5.0, 0.0, 0.0), 0.0, lo, hi, 0.0));
        assert!(!corner_outside_box(Point3::new(5.0 + 1e-6, 0.0, 0.0), 1e-5, lo, hi, 0.0));
        assert!(!corner_outside_box(Point3::new(5.0 + 1e-6, 0.0, 0.0), 0.0, lo, hi, 1e-5));
        assert!(!corner_outside_box(Point3::new(5.0 + 1e-12, 0.0, 0.0), 0.0, lo, hi, 0.0));
        assert!(!corner_outside_box(Point3::new(f64::NAN, 0.0, 0.0), 0.0, lo, hi, 0.0));
        // Strictly outside beyond tolerances and scaled rounding: proves non-enclosure.
        assert!(corner_outside_box(Point3::new(5.0 + 1e-4, 0.0, 0.0), 1e-5, lo, hi, 1e-5));
        assert!(corner_outside_box(Point3::new(-5.0 - 1e-4, 0.0, 0.0), 1e-5, lo, hi, 1e-5));
    }

    #[test]
    fn vertexless_first_shell_does_not_skip_containment_tests() {
        let outer = super::super::make_sphere([0.0; 3], 20.0).unwrap();
        let inner = super::super::make_box([-5.0; 3], [10.0; 3]).unwrap();
        let hollow = super::super::boolean::boolean(&outer, &inner, crate::BooleanOp::Subtract).unwrap().unwrap();
        with_own_body("vertexless", &hollow, |k, b| {
            let inf = b.infinite_region();
            let reg = bl::regions(b, None)?.into_iter().find(|&r| Some(r) != inf && b.region(r).is_ok_and(|x| x.shells.len() == 2)).unwrap();
            let shells = b.region(reg)?.shells.clone();
            // Clear loop uses on the sphere shell so it has zero corner points.
            for fu in b.shell(shells[0])?.get_faceuses()? {
                b.faceuse_mut(fu)?.loopuses.clear();
            }
            assert!(shell_corner_points(b, shells[0]).unwrap().is_empty());
            let boxes: Vec<_> = shells
                .iter()
                .map(|&s| {
                    let bx = calculate_shell_bounding_box(k, b, s, false).unwrap();
                    (bx.min(), bx.max())
                })
                .collect();
            assert!(!each_other_box_leaves_out_a_first_corner(k, b, &shells, &boxes).unwrap());
            Ok(true)
        })
        .unwrap();
    }
}
