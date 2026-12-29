//! Edge queries (`SmEdge`): the bounding boxes of an edge, the closest point of an edge
//! to a point, and the radial sector classifications that order faces and curves
//! around an edge.
//!
//! Upstream: `source/SMLib/src/SmEdge.cpp`, `source/SMLib/inc/SmEdge.h`.
//!
//! | Rust                                  | Upstream                                   |
//! |---------------------------------------|--------------------------------------------|
//! | [`calculate_bounding_box`]            | `SmEdge::CalculateBoundingBox`             |
//! | [`calculate_tight_bounding_box`]      | `SmEdge::CalculateTightBoundingBox`        |
//! | [`closest_point`], [`ClosestPoint`]   | `SmEdge::ClosestPoint`                     |
//! | [`closest_point_to_ray`], [`RayClosestPoint`] | (none: the edge point nearest a ray, [`super::curve::closest_point_to_ray`] on the edge's curve) |
//! | [`radial_sector_classify`], [`radial_sector_classify_between`], [`RadialSectorClass`] | `SmEdge::RadialSectorClassify` |
//! | [`radial_sector_of_curve_classify`], [`CurveSectorClass`] | `SmEdge::RadialSectorOfCurveClassify` |
//! | [`edge_vertices`]                     | `SmEdge::GetVertices(SmTArray&, ULONG*)` (CO-PORTED, `topology.edge`) |
//! | [`edge_faces`]                        | `SmEdge::GetFaces` (CO-PORTED, `topology.edge`) |
//! | `evaluate_binormal_step_off` (private)| `SmEdgeuse::EvaluateBinormalStepOff` (`topology.edgeuse_p2`, [`evaluate_binormal_step_off_into`]) |
//!
//! Deviations:
//! - **Object model.** The methods are free functions taking the [`Brep`] and the
//!   edge's id; edge uses are ids. `GetTolerance` is the edge's stored tolerance
//!   (`SM_USE_OLDTOL`), `GetCurve` / `GetInterval` its [`crate::topology::Edge`]
//!   fields. Where upstream dereferences a null pointer (an edge without curve in
//!   [`closest_point`] and the radial classifications, a missing radial partner,
//!   face, surface, vertex use or mate) the port returns
//!   [`SolidError::InvalidInput`]; `NER` returns `SM_ERR_NULL_POINTER`
//!   ([`SolidError::null_pointer`]).
//! - **Out-params.** The boxes of [`calculate_bounding_box`] are asked for with a
//!   [`BoundingBoxRequest`] and returned (upstream: caller-owned boxes, which are
//!   default-constructed here, so `Init` / `ReSet` of an edge without curve give the
//!   default boxes). [`calculate_tight_bounding_box`] returns `None` where upstream
//!   leaves the caller's box untouched (an edge without curve). A failing status is an
//!   error; the tight branch of [`calculate_bounding_box`] reports any failure of its
//!   two calls as `SM_ERR`, as upstream ([`SolidError::Unported`] propagates).
//! - **Same curve.** `RadialSectorClassify` compares the two edges' curve pointers; the
//!   port compares the edges (an edge owns its curve, so only an edge shares its own).
//! - **Step-offs.** `SmEdgeuse::EvaluateBinormalStepOff` (unit `topology.edgeuse_p2`)
//!   is called with the B-rep mutably (it may attach UV trim curves, as upstream's
//!   `const_cast`s): both radial classifications take `&mut Brep`. Its out-params keep
//!   the values a failing call leaves ([`evaluate_binormal_step_off_into`]), as
//!   `RadialSectorClassify` reads them after a failed step-off; the step-off vectors
//!   start at `SM_UNDEF_DOUBLE`, as upstream's default-constructed `SmVector3d`s.
//! - `pInsideFaceuses` of `RadialSectorClassify` is unused upstream and dropped; the
//!   optional attribute filters of the co-ported `GetVertices` / `GetFaces` are not
//!   ported (no caller here passes one).
//! - **Tangent faces** (not upstream). `RadialSectorClassify` reads faces that leave the
//!   edge in parallel as a zero sector (the sector's own two) or as coincident (the
//!   classified face and one of the sector's) from fixed steps and angle thresholds, which
//!   a tangent contact of a large enough part passes: a cylinder of radius `r` on a plane
//!   makes the angle `d / r` at a step `d`. The zero sector's class is kept while the steps
//!   grow (three times each round) until its faces are apart, and a coincidence of faces the
//!   definitions show to lie on different surfaces
//!   ([`crate::query::face::p1::faces_on_other_surfaces`]), or on surfaces of different kinds
//!   (a blend and a cylinder in G2 contact) once the steps show them part by more than
//!   rounding, is held back likewise. Where the
//!   faces part by more than the tolerance the sector decides; where a step leaves a face
//!   or the rounds run out first, the class is returned. A step that leaves only one face of
//!   the sector while the classified face is held to the other, tangent to it at the edge
//!   (under `EFF_ZERO_SQRT` rad, not crossing it at a small angle), keeps that face's last step:
//!   a sliver cut off along the tangent line of a blend is left long before the faces part. Three planes are read once, at
//!   the edge: two of them closer than 0.001° there are coincident only where their faces
//!   stay within the tolerance band of each other's plane; walls 3.3e-7 rad apart through
//!   the edge, 2.8e-5 apart 85 mm from it, are classified by their exact binormals.
//! - **The parting step** (not upstream). Once the steps grow with how fast the faces part,
//!   they aim by the parabola through the edge and the last two steps where the faces are
//!   twice the tolerance apart, or, where the parabola tops out lower (faces that cross again),
//!   midway between the tolerance and its top: past the exit at the tolerance, before the
//!   faces turn back. Upstream aimed at the tolerance along a line through 0, and faces
//!   parting at a small angle settled short of it until their steady distance read as a
//!   coincidence.
//! - **A reading that crossed back** (not upstream). Faces that cross again before they are the
//!   tolerance apart are read past the second crossing, on the other side. The stepped
//!   classification says so (`SideRead::CrossedBack`), and
//!   [`crate::topology::edge::find_radial_sector_between`] asks the edge's other points for one
//!   where the faces part on the side they leave the edge on.
//! - **Loops.** The step-off loops of both classifications keep upstream's bound (20
//!   rounds of growing step-offs). No recursion.

use crate::boolean::wall_strips::torus_shares_axis;
use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::p2::euclidian_step_off;
use crate::curve::curve::Curve;
use crate::error::query::QueryFailure;
use crate::error::{ignored, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::polar_box::PolarBox;
use crate::geom::pseudo_box::PseudoBox;
use crate::geom::solution_array::{ObjectKind, SolutionObject};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO, EFF_ZERO_SQ, EFF_ZERO_SQRT, PI};
use crate::nurbs::b_spline_curve::{BoundingBoxRequest, BoundingBoxes};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::surface::p2::PLANE_TYPE;
use crate::surface::surface::SurfaceKind;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p2::{evaluate_binormal_step_off_into, BinormalEval, StepOffOptions};
use crate::topology::{Brep, BrepEdit, EdgeId, EdgeuseId, FaceId, VertexId};

/// The angle (0.001°, radians) under which the sector test reads two planes at an edge as one
/// surface, unless their faces are proved to part
/// ([`crate::query::face::p1::faces_on_other_surfaces`]).
pub(crate) const PLANES_TOGETHER_ANGLE: f64 = 0.001 * PI / 180.0;

/// The angle (10°, radians) every face at an edge must leave the classified face's binormal by
/// for the sector test to decide at the edge, without stepping off it.
pub(crate) const SECTOR_CLEAR_ANGLE: f64 = 10.0 * PI / 180.0;
const OP_BBOX: &str = "query::edge::calculate_bounding_box";
const OP_TIGHT: &str = "query::edge::calculate_tight_bounding_box";
const OP_CLOSEST: &str = "query::edge::closest_point";
const OP_CLOSEST_RAY: &str = "query::edge::closest_point_to_ray";
const OP_RADIAL: &str = "query::edge::radial_sector_classify";
const OP_RADIAL_CURVE: &str = "query::edge::radial_sector_of_curve_classify";
const OP_VERTICES: &str = "query::edge::edge_vertices";

/// Most step-off rounds of the radial classifications (`lCount < 20`).
const MAX_STEP_OFF_ROUNDS: u32 = 20;

/// A null pointer upstream dereferences.
fn null(operation: &'static str, reason: &'static str) -> SolidError {
    SolidError::invalid_input(operation, reason)
}

/// The edge's curve (`GetCurve`), which upstream dereferences.
fn curve_of<'b>(brep: &'b Brep, edge: EdgeId, operation: &'static str) -> Result<&'b Curve> {
    brep.edge(edge)?
        .curve
        .as_ref()
        .ok_or_else(|| null(operation, "edge without curve"))
}

/// The handle naming an edge's curve (`id` 0) or its cache's analytic replacement
/// (`id` 1) in point solutions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct CurveHandle {
    pub(super) id: u8,
    pub(super) ivl: Extent1d,
}

impl SolutionObject for CurveHandle {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Curve
    }

    fn natural_interval(&self) -> Option<Extent1d> {
        Some(self.ivl)
    }
}

// ---- co-ported from topology.edge -------------------------------------------------------

/// `SmEdge::GetVertices` (array form, CO-PORTED from unit `topology.edge`): the start
/// vertex, then the end vertex when it differs; empty without primary edge use. The
/// start is the primary edge use's vertex when it runs with the curve
/// ([`OrientType::Same`]), else its mate's.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] for a
/// missing vertex use, mate or vertex (upstream dereferences or returns it).
pub fn edge_vertices(brep: &Brep, edge: EdgeId) -> Result<Vec<VertexId>> {
    let mut out = Vec::new();
    let Some(prim) = eu1::primary_edgeuse(brep, edge)? else {
        return Ok(out);
    };
    let vertex_of = |eu: EdgeuseId| -> Result<Option<VertexId>> {
        let vu = eu1::vertexuse(brep, eu)?
            .ok_or_else(|| null(OP_VERTICES, "edge use without vertex use"))?;
        Ok(brep.vertexuse(vu)?.vertex)
    };
    let mate = eu1::mate(brep, prim)?.ok_or_else(|| null(OP_VERTICES, "edge use without mate"))?;
    let (v1, v2) = if eu1::orientation(brep, prim)? == OrientType::Same {
        (vertex_of(prim)?, vertex_of(mate)?)
    } else {
        (vertex_of(mate)?, vertex_of(prim)?)
    };
    // upstream adds a NULL start vertex, which every caller dereferences
    let v1 = v1.ok_or_else(|| null(OP_VERTICES, "vertex use without vertex"))?;
    out.push(v1);
    if let Some(v2) = v2 {
        if v2 != v1 {
            out.push(v2);
        }
    }
    Ok(out)
}

/// `SmEdge::GetFaces` (CO-PORTED from unit `topology.edge`): the distinct faces of the
/// edge's loop edge uses, in edge use list order (a loop edge use without face is
/// skipped).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of [`eu1::face`].
pub fn edge_faces(brep: &Brep, edge: EdgeId) -> Result<Vec<FaceId>> {
    let mut faces: Vec<FaceId> = Vec::new();
    for &eu in &brep.edge(edge)?.edgeuses {
        if eu1::is_loop_edgeuse(brep, eu)? {
            let Some(face) = eu1::face(brep, eu)? else {
                continue;
            };
            if !faces.contains(&face) {
                faces.push(face);
            }
        }
    }
    Ok(faces)
}

// ---- bounding boxes ---------------------------------------------------------------------

/// Not upstream (solidcraft#37439): the edges of `brep` between two vertices nearer each other
/// than a hundredth of the smallest of `sizes`, the sizes of the blends built on it. One the body
/// did not have before the blends is a speck left where two of them only just cross, not a
/// feature of theirs.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dead edge or vertex.
pub fn speck_edges(brep: &Brep, sizes: &[f64]) -> Result<usize> {
    let speck = sizes.iter().copied().fold(f64::INFINITY, f64::min) / 100.0;
    let mut count = 0;
    for &e in brep.edge_list() {
        if let [v, w] = *edge_vertices(brep, e)?.as_slice() {
            if v != w && (brep.vertex(v)?.point - brep.vertex(w)?.point).length() < speck {
                count += 1;
            }
        }
    }
    Ok(count)
}

/// `SmEdge::CalculateBoundingBox`: the asked-for boxes of the edge's curve over the
/// edge's interval. With `tight` the axis aligned box is
/// [`calculate_tight_bounding_box`] and the other boxes come from the curve; otherwise
/// all come from [`Curve::calculate_bounding_box`] (with its default box expansion).
/// An edge without curve gives the initialised boxes.
///
/// # Errors
///
/// Those of [`Curve::calculate_bounding_box`]; with `tight`, `SM_ERR` when either call
/// fails; [`SolidError::Unported`] from unported callees.
pub fn calculate_bounding_box(
    k: &Kernel,
    brep: &Brep,
    edge: EdgeId,
    req: BoundingBoxRequest,
    tight: bool,
) -> Result<BoundingBoxes> {
    // init the asked-for boxes (the pseudo box keeps its basis, the polar box its
    // basis and domain)
    let mut out = BoundingBoxes {
        normal: req.normal.then(Extent3d::new),
        pseudo: req.pseudo.then(|| {
            let mut b = PseudoBox::default();
            b.init();
            b
        }),
        polar: req.polar.then(|| {
            let mut b = PolarBox::default();
            b.reset();
            b
        }),
    };

    // no work - no curve
    let e = brep.edge(edge)?;
    let Some(curve) = e.curve.as_ref() else {
        return Ok(out);
    };

    // when asked for a tight Axis Aligned Box
    if tight {
        // the first box's error, which the failure passes on
        let mut failed: Option<SolidError> = None;

        if req.normal {
            match calculate_tight_bounding_box(k, brep, edge) {
                Ok(Some(b)) => out.normal = Some(b),
                Ok(None) => {}
                Err(err) if err.is_unported_or_cancelled() => return Err(err),
                Err(err) => failed = Some(err),
            }
        }

        if req.pseudo || req.polar {
            let sub = BoundingBoxRequest {
                normal: false,
                pseudo: req.pseudo,
                polar: req.polar,
            };
            match curve.calculate_bounding_box(k, &e.interval, sub, true) {
                Ok(b) => {
                    out.pseudo = b.pseudo;
                    out.polar = b.polar;
                }
                Err(err) if err.is_unported_or_cancelled() => return Err(err),
                Err(err) => {
                    failed.get_or_insert(err);
                }
            }
        }

        // all done
        let Some(err) = failed else {
            return Ok(out);
        };
        return Err(
            crate::error::Failure::new(OP_BBOX, QueryFailure::BoundingBoxNotFound)
                .caused_by(err)
                .into_error(),
        );
    }

    // get all the bounding boxes from the curve
    curve.calculate_bounding_box(k, &e.interval, req, true)
}

/// `SmEdge::CalculateTightBoundingBox`: the box of the edge's vertices, grown by the
/// curve's tight box over the edge's interval unless the curve's loose box already
/// lies inside it (within `SM_EFF_ZERO * (1 + its largest dimension)`). `None` for an
/// edge without curve (upstream returns without setting the box).
///
/// # Errors
///
/// Those of [`edge_vertices`], [`Curve::calculate_bounding_box`] and
/// [`Curve::calculate_tight_bounding_box`].
pub fn calculate_tight_bounding_box(
    k: &Kernel,
    brep: &Brep,
    edge: EdgeId,
) -> Result<Option<Extent3d>> {
    // Method: get the BBox of the vertices.
    // Then get the loose BBox of the curve.
    // If it's within the BBox so far (from the vertices),
    // then we're done,
    // otherwise calculate the tight BBox of the curve and union it in.
    let mut edge_bbox = Extent3d::new();
    for v in edge_vertices(brep, edge)? {
        edge_bbox.add_point(brep.vertex(v)?.point);
    }

    // Now our curve.
    let e = brep.edge(edge)?;
    let Some(curve) = e.curve.as_ref() else {
        return Ok(None);
    };

    let req = BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    let curve_bbox = curve
        .calculate_bounding_box(k, &e.interval, req, true)?
        .normal
        .ok_or_else(|| {
            SolidError::query(OP_TIGHT, QueryFailure::Defect { why: "the curve's bounding box was asked for with its normal box, which the box of every curve kind computes when asked" })
        })?;

    let tol = EFF_ZERO * (1.0 + curve_bbox.max_dimension());

    if !curve_bbox.is_contained_by(&edge_bbox, tol) {
        // Do the tight BBox computation.
        k.work_counters.add_edge_tight_box_solve();
        let curve_bbox = curve.calculate_tight_bounding_box(k, &e.interval)?;

        edge_bbox = edge_bbox.union(&curve_bbox);
    }

    Ok(Some(edge_bbox))
}

// ---- closest point ----------------------------------------------------------------------

/// The result of [`closest_point`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClosestPoint {
    /// The curve parameter of the closest point (`rdParameter`).
    pub parameter: f64,
    /// Its distance from the point (`rdDistance`).
    pub distance: f64,
}

/// `SmEdge::ClosestPoint`: the first solution of the curve's global minimising point
/// solve over the edge's interval (all solutions requested, the edge tolerance as the
/// distance tolerance); `None` when there is none.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an edge without curve (upstream dereferences it);
/// those of [`Curve::global_point_solve`].
pub fn closest_point(
    k: &Kernel,
    brep: &Brep,
    edge: EdgeId,
    point: Point3,
) -> Result<Option<ClosestPoint>> {
    let curve = curve_of(brep, edge, OP_CLOSEST)?;
    let e = brep.edge(edge)?;
    let ivl = curve.natural_interval();
    let opts = GlobalPointSolveOptions {
        handle: Some(CurveHandle { id: 0, ivl }),
        analytic_handle: Some(CurveHandle { id: 1, ivl }),
        ..GlobalPointSolveOptions::default()
    };

    // global point solve
    let solutions = curve.global_point_solve(
        k,
        &e.interval,
        SolverOperation::Minimize,
        point,
        e.tolerance,
        SolutionRequested::All,
        &opts,
    )?;

    // no solutions
    let Some(sol) = solutions.get(0) else {
        return Ok(None);
    };

    // found a closest point
    Ok(Some(ClosestPoint {
        parameter: sol.start.param(0)?,
        distance: sol.start.solution_value,
    }))
}

pub use super::curve::RayClosestPoint;

/// (Not upstream) The point of the edge nearest the ray from `origin` along `direction` (a
/// pick through the view, which [`closest_point`] to a point on the ray answers only where the
/// point happens to be the nearest one): the edge's curve over the edge's interval, the edge
/// tolerance as the distance tolerance, by [`super::curve::closest_point_to_ray`]; `None` when
/// its solve finds no point.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an edge without curve; those of
/// [`super::curve::closest_point_to_ray`].
pub fn closest_point_to_ray(
    k: &Kernel,
    brep: &Brep,
    edge: EdgeId,
    origin: Point3,
    direction: Vec3,
) -> Result<Option<RayClosestPoint>> {
    let curve = curve_of(brep, edge, OP_CLOSEST_RAY)?;
    let e = brep.edge(edge)?;
    super::curve::closest_point_to_ray(k, curve, &e.interval, origin, direction, e.tolerance)
}

// ---- radial sectors ---------------------------------------------------------------------

/// Where [`radial_sector_classify`] puts a face (`rlResult`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RadialSectorClass {
    /// `0`: outside the sector.
    Outside,
    /// `1`: inside the sector.
    Inside,
    /// `2`: coincident with the sector edge use's face.
    CoincidentSector,
    /// `3`: coincident with the sector edge use's mate face.
    CoincidentSectorMate,
    /// `4`: coincident with the radial edge use's face.
    CoincidentRadial,
    /// `5`: coincident with the radial edge use's mate face.
    CoincidentRadialMate,
    /// `6`: zero sector, in the sector edge use's face.
    ZeroSector,
    /// `7`: zero sector, in the sector edge use's mate face.
    ZeroSectorMate,
}

impl RadialSectorClass {
    /// Upstream's `rlResult` value.
    #[must_use]
    pub const fn code(self) -> u32 {
        match self {
            Self::Outside => 0,
            Self::Inside => 1,
            Self::CoincidentSector => 2,
            Self::CoincidentSectorMate => 3,
            Self::CoincidentRadial => 4,
            Self::CoincidentRadialMate => 5,
            Self::ZeroSector => 6,
            Self::ZeroSectorMate => 7,
        }
    }
}

/// Where [`radial_sector_of_curve_classify`] puts a curve (`rlResult`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurveSectorClass {
    /// `0`: outside the sector.
    Outside,
    /// `1`: inside the sector.
    Inside,
    /// `2`: coincident with the sector edge use's face.
    CoincidentSector,
    /// `3`: coincident with the radial edge use's face.
    CoincidentRadial,
}

impl CurveSectorClass {
    /// Upstream's `rlResult` value.
    #[must_use]
    pub const fn code(self) -> u32 {
        match self {
            Self::Outside => 0,
            Self::Inside => 1,
            Self::CoincidentSector => 2,
            Self::CoincidentRadial => 3,
        }
    }
}

/// The out-params of `SmEdgeuse::EvaluateBinormalStepOff` the classifications read:
/// the step-off point, the binormal and the edge use tangent.
#[derive(Debug, Clone, Copy, PartialEq)]
struct StepOffVectors {
    point: Point3,
    binormal: Vec3,
    tangent: Vec3,
}

/// Upstream's default-constructed `SmVector3d` / `SmPoint3d` locals (`SM_UNDEF_DOUBLE`).
impl Default for StepOffVectors {
    fn default() -> Self {
        Self {
            point: Point3::UNDEF,
            binormal: Vec3::UNDEF,
            tangent: Vec3::UNDEF,
        }
    }
}

/// `SmEdgeuse::EvaluateBinormalStepOff(param, dist, point, binormal, &tangent, NULL,
/// center, plane_normal)`: writes the out-params in place (a failing call leaves what it
/// wrote, [`evaluate_binormal_step_off_into`]) and returns its status. The face normal
/// and UV outputs are not asked for (`NULL`); `bOKToMakeUVTrimCurve` is its default
/// `TRUE`.
fn evaluate_binormal_step_off(
    k: &Kernel,
    brep: BrepEdit<'_>,
    eu: EdgeuseId,
    param: f64,
    step_off_distance: f64,
    out: &mut StepOffVectors,
    center: Option<Point3>,
    plane_normal: Option<Vec3>,
) -> Result<()> {
    let mut eval = BinormalEval {
        point: out.point,
        binormal: out.binormal,
        tangent: out.tangent,
        face_normal: Vec3::UNDEF,
        uv: crate::math::Point2::UNDEF,
    };
    let options = StepOffOptions {
        center_point: center,
        plane_normal,
        ok_to_make_uv_trim_curve: true,
    };
    let r =
        evaluate_binormal_step_off_into(k, brep, eu, param, step_off_distance, &options, &mut eval);
    out.point = eval.point;
    out.binormal = eval.binormal;
    out.tangent = eval.tangent;
    r
}

/// The status of a vector operation upstream checks with `SER` (`Unitize`,
/// `AngleBetween` of a zero-length vector): both return `SM_ERR_INVALID_INPUT` as a
/// status (not a null dereference), which `SER` passes on unchanged. The operation's
/// error stays the cause, so a port invariant below still reads as one.
fn vec_status<T>(r: Result<T>, operation: &'static str) -> Result<T> {
    r.map_err(|e| match e {
        SolidError::InvalidInput { .. } | SolidError::PortInvariant { .. } => {
            crate::error::Failure::new(operation, QueryFailure::ZeroLengthVector)
                .caused_by(e)
                .into_error()
        }
        e => e,
    })
}

/// Runs a step-off whose failure upstream records instead of returning: `Ok(true)` when
/// it failed (stepped off the surface); [`SolidError::Unported`] propagates.
fn stepped_off(r: Result<()>) -> Result<bool> {
    match r {
        Ok(()) => Ok(false),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(true),
    }
}

/// `x * (SM_PI / 180.0)` (`SM_DEG2RAD`).
fn deg2rad(x: f64) -> f64 {
    x * (PI / 180.0)
}

/// The face surface of a loop edge use is a plane (`GetFace()->GetSurface()->
/// IsKindOf(SmPlane_TYPE)`, both pointers dereferenced).
fn on_plane(brep: &Brep, eu: EdgeuseId) -> Result<bool> {
    let face = eu1::face(brep, eu)?.ok_or_else(|| null(OP_RADIAL, "edge use without face"))?;
    brep.face(face)?
        .surface
        .as_ref()
        .ok_or_else(|| null(OP_RADIAL, "face without surface"))?
        .is_kind_of(PLANE_TYPE)
}

/// The face of a loop edge use.
fn face_of(brep: &Brep, eu: EdgeuseId) -> Result<FaceId> {
    eu1::face(brep, eu)?.ok_or_else(|| null(OP_RADIAL, "edge use without face"))
}

/// Whether the faces of two loop edge uses may lie on different surfaces, so that their
/// coincidence is read from where they part rather than from their angle near the edge:
/// the definitions show the surfaces to differ
/// ([`crate::query::face::p1::faces_on_other_surfaces`]), or the surfaces are of different
/// kinds that the definitions cannot compare (a blend and a cylinder, a B-spline and a
/// plane). Faces of different kinds are one surface only where they stay within the
/// tolerance of each other, and the held steps read exactly that: a coincidence that holds
/// until a step leaves a face or the rounds run out is returned as before. Asked once and
/// kept in `known`.
///
/// Different kinds alone prove nothing: a swept wall can be the very plane of the face it
/// meets. [`Surfaces::Kinds`] tells that case apart, so a held coincidence can ask for the
/// steps to show the faces parting first ([`holds_coincidence`]).
fn on_other_surfaces(
    k: &Kernel,
    brep: &Brep,
    eu: EdgeuseId,
    other: &Brep,
    other_eu: EdgeuseId,
    known: &mut Option<Surfaces>,
) -> Result<Surfaces> {
    if let Some(apart) = *known {
        return Ok(apart);
    }
    let face = |b: &Brep, eu: EdgeuseId| {
        eu1::face(b, eu)?.ok_or_else(|| null(OP_RADIAL, "edge use without face"))
    };
    let (f, other_f) = (face(brep, eu)?, face(other, other_eu)?);
    let kind = |b: &Brep, f: FaceId| -> Result<std::mem::Discriminant<SurfaceKind>> {
        Ok(std::mem::discriminant(
            b.face(f)?
                .surface
                .as_ref()
                .ok_or_else(|| null(OP_RADIAL, "face without surface"))?
                .kind(),
        ))
    };
    let apart = if crate::query::face::p1::faces_on_other_surfaces(k, brep, f, other, other_f)? {
        Surfaces::Other
    } else if kind(brep, f)? != kind(other, other_f)? {
        Surfaces::Kinds
    } else {
        Surfaces::Same
    };
    *known = Some(apart);
    Ok(apart)
}

/// What [`on_other_surfaces`] knows of the surfaces of two faces.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Surfaces {
    /// Nothing shows them to differ: a coincidence near the edge is the surfaces'.
    Same,
    /// The definitions show the surfaces to differ.
    Other,
    /// Surfaces of different kinds the definitions cannot compare.
    Kinds,
}

/// Whether a coincidence of two faces near the edge is held back while the steps grow
/// (not upstream). Faces on surfaces the definitions show to differ always are. Faces on
/// surfaces of different kinds are held only once the steps show them part: their step
/// points `gap` apart at the same step is more than rounding ([`EFF_ZERO`]). A blend in G2
/// contact with a cylinder (#18166) parts as a power of the step: its points are 1.0e-9
/// apart at the coincidence's step of 7.7e-3 and part by 5.6e-4 at 0.21. A swept wall on
/// the plane of the face it meets stays at 1e-14 for over a millimetre and then parts
/// where the wall turns, far from the edge: read there, the side of a coincident face
/// came out of a feature the edge does not touch (rig sweeps/5037, status 1001).
/// [`EFF_ZERO`] is absolute, as upstream's coincidence tests: far from the origin a step
/// point's own rounding can exceed it, and a coincidence such as sweeps/5037's would be held
/// there. Scaling it by the points' magnitude is a known limit, not done here.
fn holds_coincidence(surfaces: Surfaces, gap: f64) -> bool {
    match surfaces {
        Surfaces::Same => false,
        Surfaces::Other => true,
        Surfaces::Kinds => gap > EFF_ZERO,
    }
}

/// `SmEdge::RadialSectorClassify`: where the face of `classify_eu` lies relative to
/// the sector between the face of `sector_eu` and the face of its radial partner, at
/// the edge's normalised parameter `normalized_param`. The binormals of the three
/// faces (from `SmEdgeuse::EvaluateBinormalStepOff`) are compared at growing step-off
/// distances until the sector test is unambiguous, a coincidence persists, or a
/// step-off leaves a face. `classify_eu`'s edge parameter is the same when it is this
/// edge, else the drop of this edge's point onto its curve.
///
/// # Errors
///
/// `SM_ERR` when the point cannot be dropped onto the other edge or the first step-off
/// leaves a face; `SM_ERR_INVALID_INPUT` (as
/// [`QueryFailure::ZeroLengthVector`]) when the first
/// step-off's tangent or a binormal to measure is zero-length (a failed first step-off
/// leaves the tangent uninitialised, which `Unitize` rejects before the step-off
/// failure is looked at); [`SolidError::InvalidInput`] where upstream dereferences a null
/// pointer; `SM_ERR_NULL_POINTER` for an edge use without edge or an edge without
/// curve to classify; those of the evaluations; [`SolidError::Unported`] for the
/// step-offs' deferred callees (see [`crate::topology::edgeuse::p3`]).
pub fn radial_sector_classify(
    k: &Kernel,
    brep: &mut Brep,
    edge: EdgeId,
    normalized_param: f64,
    sector_eu: EdgeuseId,
    classify_eu: EdgeuseId,
) -> Result<RadialSectorClass> {
    radial_sector_classify_between(
        k,
        brep,
        edge,
        normalized_param,
        sector_eu,
        None,
        classify_eu,
    )
}

/// `RadialSectorClassify` with the classified edge use in a second B-rep
/// (`other_brep`; `None` is `brep` itself, as [`radial_sector_classify`]).
/// Equal arena ids in different operands do not identify the same curve. Both
/// B-reps are mutable because the step-offs may create UV trim curves.
///
/// # Errors
///
/// As [`radial_sector_classify`].
pub fn radial_sector_classify_between(
    k: &Kernel,
    brep: &mut Brep,
    edge: EdgeId,
    normalized_param: f64,
    sector_eu: EdgeuseId,
    other_brep: Option<&mut Brep>,
    classify_eu: EdgeuseId,
) -> Result<RadialSectorClass> {
    radial_sector_classify_stepped(
        k,
        brep,
        edge,
        normalized_param,
        sector_eu,
        other_brep,
        classify_eu,
    )
    .map(|(class, _)| class)
}

/// [`radial_sector_classify_between`], and how its side compares with the one the faces leave the
/// edge on (not upstream, [`SideRead`]).
///
/// # Errors
///
/// As [`radial_sector_classify_between`].
pub(crate) fn radial_sector_classify_stepped(
    k: &Kernel,
    brep: &mut Brep,
    edge: EdgeId,
    normalized_param: f64,
    sector_eu: EdgeuseId,
    other_brep: Option<&mut Brep>,
    classify_eu: EdgeuseId,
) -> Result<(RadialSectorClass, SideRead)> {
    let point = edge_point(
        k,
        brep,
        edge,
        normalized_param,
        other_brep.as_deref(),
        classify_eu,
    )?;
    let mut steps = Steps::default();
    let class = sector_classify(
        k,
        brep.into(),
        edge,
        point,
        sector_eu,
        other_brep.map(BrepEdit::new),
        classify_eu,
        true,
        &mut steps,
    )?
    .ok_or(SolidError::port_invariant(
        OP_RADIAL,
        "the sector classification steps off the edge and so always classifies",
    ))?;
    Ok((class, side_read(steps, class)))
}

/// [`radial_sector_classify_between`] where the binormals at the edge decide (not
/// upstream): the class when the three faces leave the edge at least 10 degrees apart from
/// each other, `None` where they leave it closer and the faces would be stepped off the
/// edge. A point of an edge where the faces meet at a clear angle decides there; one where
/// they are near tangent is read from where they part off the edge, which a stretch of face
/// within the tolerance of the other can mislead ([`crate::topology::edge::find_radial_sector_between`]).
///
/// # Errors
///
/// As [`radial_sector_classify_between`].
pub fn radial_sector_classify_at_edge(
    k: &Kernel,
    brep: BrepEdit<'_>,
    edge: EdgeId,
    normalized_param: f64,
    sector_eu: EdgeuseId,
    other_brep: Option<BrepEdit<'_>>,
    classify_eu: EdgeuseId,
) -> Result<Option<RadialSectorClass>> {
    let point = edge_point(
        k,
        &brep,
        edge,
        normalized_param,
        other_brep.as_deref(),
        classify_eu,
    )?;
    sector_classify(
        k,
        brep,
        edge,
        point,
        sector_eu,
        other_brep,
        classify_eu,
        false,
        &mut Steps::default(),
    )
}

/// How a face leaves an edge at one point of it: an edge use of the face, the edge's direction
/// along that use and the direction into the face, square to it (its binormal).
#[derive(Clone, Copy)]
pub(crate) struct Leaving {
    pub(crate) edgeuse: EdgeuseId,
    tangent: Vec3,
    binormal: Vec3,
}

/// The unit normal of `face` at `point`, a point on it, for a plane, a cylinder or a cone: known
/// from the surface's definition, with no search for the point's parameters. `None` for any other
/// surface, at a cone's apex and past it.
///
/// # Errors
///
/// Those of the surface's evaluation, which tells the side a cone's normal points to.
fn normal_by_formula(k: &Kernel, b: &Brep, face: FaceId, point: Point3) -> Result<Option<Vec3>> {
    let record = b.face(face)?;
    let Some(surface) = record.surface.as_ref() else {
        return Ok(None);
    };
    let cone = match surface.kind() {
        SurfaceKind::Plane(plane) => return Ok(Some(plane.evaluate_normal())),
        SurfaceKind::Cone(cone) if cone.rev().planar_generator => cone,
        _ => return Ok(None),
    };
    let frame = cone.canonical().origin;
    let axis = frame.z_axis();
    let outward = |p: Point3| -> Option<Vec3> {
        let d = p - frame.origin();
        let height = d.dot(axis);
        let across = d - height * axis;
        let rho = across.length();
        (rho > EFF_ZERO_SQRT && cone.radius(height) > EFF_ZERO_SQRT)
            .then(|| (across / rho - cone.tan_semi_angle() * axis).unitize_or_z())
    };
    let middle = record.uv_domain.evaluate(0.5, 0.5);
    let (Some(normal), Some(there)) = (outward(point), outward(surface.evaluate_point(k, middle)?))
    else {
        return Ok(None);
    };
    let side = there.dot(surface.evaluate_normal(
        k,
        middle,
        crate::nurbs::knots::Side::Left,
        crate::nurbs::knots::Side::Left,
    )?);
    Ok(if side > 0.5 {
        Some(normal)
    } else if side < -0.5 {
        Some(-normal)
    } else {
        None
    })
}

/// The middle point of `edge` and how each of its faces leaves it there, in the edge uses' order,
/// where every one of them is a plane, a cylinder or a cone ([`normal_by_formula`]); `None` where
/// one is not, or where the edge has no direction there. Reads the B-rep only: no trim is built
/// and nothing is searched for.
///
/// # Errors
///
/// The B-rep walks' and those of the evaluations.
pub(crate) fn faces_leaving_by_formula(
    k: &Kernel,
    b: &Brep,
    edge: EdgeId,
) -> Result<Option<(Point3, Vec<Leaving>)>> {
    let record = b.edge(edge)?;
    let Some(curve) = record.curve.as_ref() else {
        return Ok(None);
    };
    let at = curve.evaluate(k, record.interval.evaluate(0.5), 1, true, true)?;
    let (Some(&point), Some(&along)) = (at.first(), at.get(1)) else {
        return Ok(None);
    };
    if along.length().is_nan() || along.length() <= EFF_ZERO {
        return Ok(None);
    }
    let along = along.unitize_or_z();
    let mut leaving = Vec::new();
    let mut last: Option<(FaceId, Vec3)> = None;
    for &edgeuse in &record.edgeuses {
        let (Some(face), Some(faceuse)) = (eu1::face(b, edgeuse)?, eu1::faceuse(b, edgeuse)?)
        else {
            return Ok(None);
        };
        // an edge use and its mate are on one face
        let normal = match last {
            Some((f, normal)) if f == face => normal,
            _ => match normal_by_formula(k, b, face, point)? {
                Some(normal) => normal,
                None => return Ok(None),
            },
        };
        last = Some((face, normal));
        let normal = if b.faceuse(faceuse)?.orientation == OrientType::Opposite {
            -normal
        } else {
            normal
        };
        let tangent = if eu1::orientation(b, edgeuse)? == OrientType::Opposite {
            -along
        } else {
            along
        };
        let binormal = normal.cross(tangent);
        // a face that leaves the edge has its normal square to it
        if binormal.length().is_nan() || binormal.length() < 0.999 {
            return Ok(None);
        }
        leaving.push(Leaving {
            edgeuse,
            tangent,
            binormal: binormal.unitize_or_z(),
        });
    }
    Ok(Some((point, leaving)))
}

/// [`crate::topology::edge::find_radial_sector_at_edge`]'s sector at the edge's middle, from the
/// directions of [`faces_leaving_by_formula`]: the edge use of `edge`, whose faces leave it by
/// `sectors`, that holds the face leaving it by `classified`. By the same rule
/// ([`radial_sector_classify_at_edge`]): the faces at least [`SECTOR_CLEAR_ANGLE`] apart and
/// exactly one sector around the face. `None` where that does not decide, and for a wire or a
/// lamina edge.
///
/// # Errors
///
/// The B-rep walks'.
pub(crate) fn radial_sector_by_formula(
    b: &Brep,
    edge: EdgeId,
    sectors: &[Leaving],
    classified: &Leaving,
) -> Result<Option<EdgeuseId>> {
    if eu1::edge_is_lamina(b, edge)? {
        return Ok(None);
    }
    let mut inside = None;
    for one in sectors {
        if eu1::orientation(b, one.edgeuse)? != OrientType::Same {
            continue;
        }
        let radial = eu1::radial(b, one.edgeuse)?;
        let Some(two) = sectors.iter().find(|l| Some(l.edgeuse) == radial) else {
            return Ok(None);
        };
        let face = one.tangent.cross(classified.binormal).cross(one.tangent);
        for (a, c) in [
            (one.binormal, two.binormal),
            (one.binormal, face),
            (two.binormal, face),
        ] {
            if !a
                .angle_between(c)
                .is_ok_and(|angle| angle >= SECTOR_CLEAR_ANGLE)
            {
                return Ok(None);
            }
        }
        if face.is_inside_sector(one.binormal, one.tangent.cross(one.binormal), two.binormal)
            && inside.replace(one.edgeuse).is_some()
        {
            return Ok(None);
        }
    }
    Ok(inside)
}

/// A point of an edge the sector classifications read at, with where the classified edge
/// passes it: the parameters on both edges, the sum of their tolerances and the distance within
/// which two places on them are one.
#[derive(Clone, Copy)]
struct EdgePoint {
    start_point: Point3,
    this_param: f64,
    other_param: f64,
    tolerance: f64,
    reach: f64,
}

/// The point of `edge` at `normalized_param` of its interval and its parameter on the edge of
/// `classify_eu` (in `other_brep`; `None` is `brep` itself): the same parameter when that is
/// the same edge, else the point dropped onto the other edge's curve, over a sequence of
/// larger seek areas.
///
/// # Errors
///
/// `SM_ERR` when the point cannot be dropped onto the other edge; `SM_ERR_NULL_POINTER` for
/// an edge use without edge or an edge without curve to classify; those of the evaluations.
fn edge_point(
    k: &Kernel,
    brep: &Brep,
    edge: EdgeId,
    normalized_param: f64,
    other_brep: Option<&Brep>,
    classify_eu: EdgeuseId,
) -> Result<EdgePoint> {
    let this = brep.edge(edge)?;

    // get edge's position for given param
    let this_param = this.interval.evaluate(normalized_param);
    let start_point = curve_of(brep, edge, OP_RADIAL)?.evaluate_point(k, this_param)?;

    // classify edge locals
    let same_brep = other_brep.is_none();
    let other_ref: &Brep = other_brep.unwrap_or(brep);
    let other_edge = other_ref.edgeuse(classify_eu)?.edge.ok_or_else(|| {
        crate::error::Failure::new(OP_RADIAL, QueryFailure::EdgeuseWithoutEdge)
            .with_status(crate::error::SM_ERR_NULL_POINTER)
            .into_error()
    })?;
    let other = other_ref.edge(other_edge)?;
    let other_curve = other
        .curve
        .as_ref()
        .ok_or_else(|| SolidError::query(OP_RADIAL, QueryFailure::EdgeWithoutCurve))?;
    let tolerance = other.tolerance + this.tolerance;
    let size = start_point
        .x
        .abs()
        .max(start_point.y.abs())
        .max(start_point.z.abs());
    let reach = crate::geom::tol::coincidence_reach_3d(k, this.tolerance, other.tolerance, size);

    // get the corresponding classify edge parameter value
    // 1. when the curves are the same - reuse param value
    // 2. when curves differ - drop point to curve (over a sequence of larger seek areas)
    let other_param = if same_brep && other_edge == edge {
        this_param
    } else {
        let mut success = false;
        let mut param = 0.0;
        let mut scale = 1.0;
        // try a sequence of drop distances
        while !success && scale < 1_000_000.0 {
            let d = other_curve.drop_point(
                k,
                &other.interval,
                start_point,
                None,
                tolerance * scale,
                None,
                SolverOperation::Minimize,
            )?;
            success = d.success;
            param = d.parameter;
            scale *= 10.0;
        }
        if !success {
            // Unable to drop point to other curve.
            return Err(SolidError::query(OP_RADIAL, QueryFailure::NoFoot));
        }
        param
    };
    Ok(EdgePoint {
        start_point,
        this_param,
        other_param,
        tolerance,
        reach,
    })
}

/// The use of this wall on the material side of a manifold edge. An open sheet
/// has void on both sides, so there is no material sector to divide.
fn material_use(b: &Brep, wall: EdgeuseId) -> Result<Option<(EdgeId, EdgeuseId)>> {
    let Some(edge) = eu1::edge(b, wall)? else {
        return Ok(None);
    };
    if !crate::topology::edge::is_manifold(b, edge)? {
        return Ok(None);
    }
    for eu in [Some(wall), eu1::mate(b, wall)?].into_iter().flatten() {
        let Some(fu) = eu1::faceuse(b, eu)? else {
            continue;
        };
        if let Some(region) = eu1::faceuse_region(b, fu)? {
            if b.region(region)?.is_void() == 0 {
                return Ok(Some((edge, eu)));
            }
        }
    }
    Ok(None)
}

/// The side of a lamina edge's face that the wall of `classify_eu` borders.
/// A lamina edge has a single sector spanning the whole turn. Where the sheet
/// enters a solid, read the sector in the other direction, placing the sheet
/// between the solid's walls. Else read which half-space the wall leaves into
/// (#20838). `Some(true)` on the side the face use of `lamina_eu` faces,
/// `Some(false)` on its mate's, and `None` if the half-space test is inconclusive.
///
/// # Errors
///
/// As [`radial_sector_classify_between`]; a step-off that leaves a face at the edge is
/// [`QueryFailure::SteppedOffOnFirstStep`].
pub fn lamina_side_classify_at_edge(
    k: &Kernel,
    brep: &mut Brep,
    edge: EdgeId,
    normalized_param: f64,
    lamina_eu: EdgeuseId,
    other_brep: &mut Brep,
    classify_eu: EdgeuseId,
) -> Result<Option<bool>> {
    let EdgePoint {
        start_point,
        this_param,
        other_param,
        tolerance,
        reach,
    } = edge_point(
        k,
        brep,
        edge,
        normalized_param,
        Some(&*other_brep),
        classify_eu,
    )?;
    let material = material_use(other_brep, classify_eu)?;
    let mut s1 = StepOffVectors::default();
    let mut s3 = StepOffVectors::default();
    let off1 = stepped_off(evaluate_binormal_step_off(
        k,
        (&mut *brep).into(),
        lamina_eu,
        this_param,
        0.0,
        &mut s1,
        Some(start_point),
        None,
    ))?;
    let off3 = stepped_off(evaluate_binormal_step_off(
        k,
        (&mut *other_brep).into(),
        material.map_or(classify_eu, |(_, wall)| wall),
        other_param,
        0.0,
        &mut s3,
        Some(start_point),
        Some(s1.tangent),
    ))?;
    if off1 || off3 {
        return Err(SolidError::query(
            OP_RADIAL,
            QueryFailure::SteppedOffOnFirstStep,
        ));
    }
    // A cut divides the material sector in two. Its bounding edge uses run in
    // opposite directions. On the side the lamina use faces, the wall's material
    // use runs against the lamina use, as radial partners do. This order holds
    // even when one part spans more than half a turn and both walls leave on
    // the same side of the sheet's extended plane (#32150).
    if let Some((solid_edge, wall)) = material {
        let point = EdgePoint {
            start_point,
            this_param: other_param,
            other_param: this_param,
            tolerance,
            reach,
        };
        let sector = sector_classify(
            k,
            other_brep.into(),
            solid_edge,
            point,
            wall,
            Some(brep.into()),
            lamina_eu,
            true,
            &mut Steps::default(),
        )?;
        if sector == Some(RadialSectorClass::Inside) {
            return Ok(Some(s1.tangent.dot(s3.tangent) < 0.0));
        }
    }
    // the side the lamina edge use's face use faces, and the classified face's binormal in
    // the plane square to the edge, as `sector_classify` takes them
    let norm1 = s1.tangent.cross(s1.binormal);
    let tangent = vec_status(s1.tangent.unitize(), OP_RADIAL)?;
    let bin3 = tangent.cross(s3.binormal).cross(tangent);
    let angle = vec_status(s1.binormal.angle_between(bin3), OP_RADIAL)?;
    if !(SECTOR_CLEAR_ANGLE..=PI - SECTOR_CLEAR_ANGLE).contains(&angle) {
        return Ok(None);
    }
    Ok(Some(bin3.dot(norm1) > 0.0))
}

/// The next step off the edge of [`sector_classify`] (not upstream): where two faces that
/// leave the edge at a small angle are farther apart than the `tolerance` and still parting,
/// from their distances `d1` and `d2` at the last two steps `s1` and `s2` (`(s1, d1)`,
/// `(s2, d2)`). `None` where the model never rises.
///
/// The distance of two faces stepped `s` off a common edge is `θ s + κ s² / 2` to second
/// order, `θ` their angle at the edge and `κ` the difference of their normal curvatures across
/// it, and it is 0 at the edge. That parabola through the edge and the two steps is
/// `d(s) = a s + b s²`, `a + b sᵢ = dᵢ / sᵢ`: quadratic interpolation through three points
/// (Muller's method, Burden and Faires, *Numerical Analysis*, §2.6), one of them the edge, a
/// known root. The step solves `d(s) = target` for its first root,
/// `s = 2 target / (a + √(a² + 4 b target))`.
///
/// The exit needs the faces farther apart than the tolerance, so the target is above it:
/// twice it. Faces that cross again part only so far: a cylinder of radius r sunk d into a
/// plane meets it in two lines 2√(2rd) apart, and between them their distance rises from 0
/// to d at the middle and falls back (`b = −1/(2r)`). Past the middle the cylinder turns back
/// towards the plane, its binormal crosses the plane's, and the sector reads the other side;
/// past the far line the step leaves the face. So where the parabola's top, `a² / (−4 b)`,
/// is under three times the tolerance, the target is midway between the tolerance and the
/// top, which the faces reach before it. A top under the tolerance is aimed at itself: the
/// faces never part, their distance stops changing there and reads as a coincidence.
fn parting_step(last: (f64, f64), this: (f64, f64), tolerance: f64) -> Option<f64> {
    let ((s1, d1), (s2, d2)) = (last, this);
    if !(s1 > 0.0 && s2 > 0.0) || s1 == s2 {
        return None;
    }
    let b = (d2 / s2 - d1 / s1) / (s2 - s1);
    let a = d1 / s1 - b * s1;
    // the parabola tops out at s = −a / (2b), where the faces are a² / (−4b) apart
    let tops_out = b < 0.0 && a > 0.0;
    let target = if tops_out {
        (2.0 * tolerance).min(0.5 * (tolerance - a * a / (4.0 * b)))
    } else {
        2.0 * tolerance
    };
    let disc = a * a + 4.0 * b * target;
    if disc >= 0.0 && a + disc.sqrt() > 0.0 {
        Some(2.0 * target / (a + disc.sqrt()))
    } else if tops_out {
        Some(-a / (2.0 * b))
    } else {
        None
    }
}

/// Whether the side of a sector face that the classified face is on is read from how their steps
/// have parted, by `gap`, not from their binormals, `angle` apart ([`sector_classify`], not
/// upstream): the two leave the edge close together, and the steps have parted by more than
/// `reach`, within which two places on them are one
/// ([`coincidence_reach_3d`](crate::geom::tol::coincidence_reach_3d), the points' rounding
/// included).
///
/// Two faces that cross again run parallel where they are farthest apart, and turn back towards
/// each other past it. There their binormals show no side, then the wrong one, while the points
/// are still on the side the faces parted to. A ball of radius 40 dipped 2e-5 into a plane is
/// the tolerance itself below it at its lowest point, so [`parting_step`] aims there: the
/// binormals are 1e-7 rad apart or less and their side is rounding, where the points are 2e-5
/// apart (solidcraft#29915).
fn side_by_points(angle: f64, gap: f64, reach: f64) -> bool {
    angle < SECTOR_CLEAR_ANGLE && gap > reach
}

/// Whether the classified face is inside the sector, read from how the steps have parted
/// ([`side_by_points`]), or `None` where the binormals decide. `steps` and `binormals` are the
/// sector face's, its radial partner's and the classified face's, square to the edge, and
/// `normal` is the sector face's. A step within `reach` has no direction to read a side from: a
/// zero one as a bound of the sector would put every face on one side.
///
/// The parting is the classified step's distance from the line of the step beside it, the
/// quantity whose sign is the side. The distance between the two steps' ends also counts how far
/// one step ran past the other: two spline faces that cross again 0.036 from the edge, never more
/// than 4.5e-6 apart before it, end there 7e-5 apart along the face and on neither side of each
/// other, and the side they part to beyond is their directions' (the kernel case
/// `booleans/25632-synthetic-spline-flare`).
fn inside_by_steps(
    steps: [Vec3; 3],
    binormals: [Vec3; 3],
    normal: Vec3,
    reach: f64,
) -> Option<bool> {
    if steps.iter().any(|step| step.length() <= reach) {
        return None;
    }
    let ([to1, to2, to3], [bin1, bin2, bin3]) = (steps, binormals);
    let beside = if nearer_first(steps) { bin1 } else { bin2 };
    let angle = beside.angle_between(bin3).ok()?;
    side_by_points(angle, parting(steps), reach).then(|| to3.is_inside_sector(to1, normal, to2))
}

/// Whether the third of `steps`, the classified face's, ends nearer the first than the second.
fn nearer_first([to1, to2, to3]: [Vec3; 3]) -> bool {
    (to3 - to1).length() <= (to3 - to2).length()
}

/// How far the third of `steps`, the classified face's, has parted from the line of the nearer of
/// the other two ([`inside_by_steps`]). Not a number for a line of no length.
fn parting(steps: [Vec3; 3]) -> f64 {
    let [to1, to2, to3] = steps;
    let along = if nearer_first(steps) { to1 } else { to2 };
    along.cross(to3).length() / along.length()
}

/// What the steps of a classification have shown, for [`side_read`] (not upstream).
#[derive(Clone, Copy, Default)]
struct Steps {
    /// Whether the classified face leaves the edge inside the sector, `None` where it leaves it
    /// parallel to one of the sector's faces and shows no side there.
    at_edge: Option<bool>,
    /// Whether the last step has parted from the faces beside it, square to them, by more than
    /// the two edges may lie apart.
    parted: bool,
}

/// How a side read off the edge compares with the one the faces leave the edge on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SideRead {
    /// Inside the sector, though the face leaves the edge outside it.
    CrossedBack,
    /// Inside the sector, where the face leaves the edge into it, and read where the two have
    /// parted by more than the tolerance.
    Parted,
    /// Anything else.
    Other,
}

/// How the side of `class` compares with the one the faces leave the edge on (not upstream).
///
/// The steps go on until the faces are more than the tolerance apart. Two faces that cross in two
/// lines near each other part between them only by the hump of [`parting_step`]'s parabola. Under
/// the tolerance that is no exit, and the steps run on over the second line to where the faces
/// part on the other side. A cylinder of radius r that leaves a plane at a small angle α along its
/// axis crosses it in a hairpin, its two branches 2w apart at a distance w² / (2 r α) from the
/// tip. Between them the two part by w² / (2 r): with r = 4.5, by under 2e-5 where w is under
/// 0.0134, though by 3e-4 where the hairpin is widest (solidcraft#38174).
///
/// Two faces that only touch look the same from one point. Their edge lies near the line of
/// contact, not on it: at x beside it, faces whose curvatures across it differ by κ leave the edge
/// κ x apart in direction, towards each other on the contact's side, and the steps cross that line
/// to where the faces part, which is the right side. What tells the two apart is the rest of the
/// edge. Touching faces are at most κ x² / 2 apart at their edge, which is within its tolerance,
/// so they part by no more than that on the wrong side at any point; faces that cross in a hairpin
/// part by more than the tolerance where it is wide ([`SideRead::Parted`]). A coil of wire radius
/// 0.65 in a rod of 13 has κ = 1.46, and an edge 0.005 beside the contact is within 2e-5 of both,
/// though the two leave it 0.4 degrees apart.
fn side_read(steps: Steps, class: RadialSectorClass) -> SideRead {
    match (steps.at_edge, class) {
        (Some(false), RadialSectorClass::Inside) => SideRead::CrossedBack,
        (Some(true), RadialSectorClass::Inside) if steps.parted => SideRead::Parted,
        _ => SideRead::Other,
    }
}

/// How often [`sector_classify`] halves a step that left a face, back towards the last one on
/// every face ([`Overstep`]). The held steps triple, so the two are `2 s` apart, `s` the last
/// step, and the eighth halving is within `s / 128` of where the face ends.
const OVERSTEP_HALVINGS: u32 = 8;

/// A step of [`sector_classify`] that left a face while a coincidence was held back (not
/// upstream, SolidCraft #31837).
///
/// The held steps triple to see whether two faces on different surfaces part by more than the
/// tolerance. The one that leaves a face says nothing of the stretch before the face's end: a
/// torus and a sphere 2e-5 past touching (radii 30000 and 8000, and 37999.99998) are 1.98e-5
/// apart 0.262 off a circle they cross in and 8e-5 apart at 0.787, but the torus's thin face
/// there ends 0.637 off it, at its seam. Read where the step left that face, the sphere's cap
/// and the rest of the torus were one surface. The step is halved back towards the last one on
/// every face, and the faces that part before the end take the main exit; where none is seen
/// to, the reading is the one the overlong step gave.
///
/// Only between a torus, whose thin faces end at its seam, and a surface that goes round its axis
/// ([`torus_shares_axis`]): the two then cross in circles about the axis, with the thin face
/// between them. Elsewhere the overlong step's reading is the right one. A ball sunk 1e-5 into a
/// plate, or into the top of a torus's tube, crosses it in one small loop, and a halved step's
/// reading leaves an edge of more than two faces there. And a fitted surface is off the one it
/// stands for by its fit's error, so passing the tolerance somewhere before a face ends shows no
/// parting: a twisted sweep's skinned arc wall and the cylinder it was swept along are one there.
struct Overstep {
    /// The class the overlong step gave.
    reading: RadialSectorClass,
    /// The longest step on every face.
    on: f64,
    /// The shortest step that left a face.
    off: f64,
    /// The halvings left.
    left: u32,
}

impl Overstep {
    /// The next step between the two, or `None` once the halvings are used up.
    fn halve(&mut self) -> Option<f64> {
        self.left = self.left.checked_sub(1)?;
        Some(0.5 * (self.on + self.off))
    }
}

/// The body of [`radial_sector_classify_between`] (`step` set) and
/// [`radial_sector_classify_at_edge`] (`step` clear: `None` instead of the first step).
/// `shown` is given what the steps show, for [`side_read`].
#[allow(clippy::too_many_arguments)] // upstream's arguments and the step choice
fn sector_classify(
    k: &Kernel,
    mut brep: BrepEdit<'_>,
    edge: EdgeId,
    point: EdgePoint,
    sector_eu: EdgeuseId,
    mut other_brep: Option<BrepEdit<'_>>,
    classify_eu: EdgeuseId,
    step: bool,
    shown: &mut Steps,
) -> Result<Option<RadialSectorClass>> {
    // locals
    let eu_radial =
        eu1::radial(&brep, sector_eu)?.ok_or_else(|| null(OP_RADIAL, "edge use without radial"))?;
    let lamina_edge = eu1::edge_is_lamina(&brep, edge)?;
    let EdgePoint {
        start_point,
        this_param,
        other_param,
        tolerance,
        reach,
    } = point;

    // locals for geometric classification
    let mut done = false;
    let mut inside = false;
    let mut step_off_distance = 0.0;
    let mut count: u32 = 0;
    let mut min_dist;
    let mut last_min = 0.0;
    let mut last2_min = 0.0;
    let mut ang1 = 0.0;
    let mut ang2 = 0.0;
    let mut ang3 = 0.0;
    let mut last_step_off_distance: f64;

    // detect special case: all planar surfaces
    let all_planes = on_plane(&brep, sector_eu)?
        && on_plane(&brep, eu_radial)?
        && on_plane(other_brep.as_deref().unwrap_or(&brep), classify_eu)?;

    let mut num_consecutive_coincidences: u32 = 0;
    // The class of a zero sector, read where the sector's faces are first seen parallel and
    // kept while the steps grow to see whether they part by more than the tolerance (tangent
    // faces do).
    let mut zero_sector: Option<RadialSectorClass> = None;
    // A coincidence of the classified face with a face on another surface is held back
    // while the steps grow to see whether the two part; whether the sector face's and the
    // radial partner's surfaces are other surfaces than the classified face's.
    let mut held = false;
    let mut other_than_sector: Option<Surfaces> = None;
    let mut other_than_radial: Option<Surfaces> = None;

    // the step-off vectors (Bin = binormal)
    let mut s1 = StepOffVectors::default();
    let mut s2 = StepOffVectors::default();
    let mut s3 = StepOffVectors::default();
    // Where the three faces' steps start, the points of the first round, which steps by 0.
    let mut feet = [Point3::UNDEF; 3];

    // A sector face that a step has left while the classified face, tangent to the sector's
    // other face on another surface, is still followed: its last step is kept (not upstream).
    let mut sector_left = false;
    let mut radial_left = false;
    // A held step that left a face, while it is halved back (not upstream).
    let mut overstep: Option<Overstep> = None;

    // The step of the previous round, whose distance is `last_min`.
    let mut last_round_step = 0.0;
    while !done {
        let round_step = step_off_distance;
        let (last1, last2) = (s1, s2);
        // 1. get Edgeuse->Face stepoff binormal
        let off1 = !sector_left
            && stepped_off(evaluate_binormal_step_off(
                k,
                brep.reborrow(),
                sector_eu,
                this_param,
                step_off_distance,
                &mut s1,
                Some(start_point),
                None,
            ))?;

        // 2. get Edgeuse->RadialPartner->face stepoff binormal
        let off2 = !radial_left
            && stepped_off(evaluate_binormal_step_off(
                k,
                brep.reborrow(),
                eu_radial,
                this_param,
                step_off_distance,
                &mut s2,
                Some(start_point),
                Some(s1.tangent),
            ))?;

        // 3. get ClassifyEdge->face stepoff binormal
        let off3 = stepped_off(evaluate_binormal_step_off(
            k,
            match other_brep.as_mut() {
                Some(o) => o.reborrow(),
                None => brep.reborrow(),
            },
            classify_eu,
            other_param,
            step_off_distance,
            &mut s3,
            Some(start_point),
            Some(s1.tangent),
        ))?;

        // (not upstream) A step that leaves one face of the sector only does not end the
        // classification while the classified face, tangent to the sector's other face, is
        // on another surface than that face: tangent faces on two surfaces are one only while
        // they stay within the tolerance, and that is read where the steps show them part
        // (the exit below) or leave one of the two. The sector's left face keeps its last
        // step. A sliver face cut off by an intersection curve along the tangent line of a
        // blend (#18166) is left within a few tolerances of the edge, long before the faces
        // part, and read alone it makes the classified face coincide with the blend face.
        // Only faces still tangent at the last step are followed: their angle there (`ang2`
        // or `ang3`, computed at the end of the previous round) under `EFF_ZERO_SQRT`, the
        // bound this classifier takes for faces parallel at the edge (the zero sector test
        // below). A pair whose angle has grown past it by the step reached (faces tangent at
        // the edge with other curvatures, whose angle grows as `d / R`) is not followed and
        // keeps upstream's classification. Faces that cross at a small angle part linearly from the edge, and their
        // angle is the classifier's own coincidence test: two fillets of one radius a 1e-4
        // translate apart cross at 5e-5 rad and stay within 1e-4 of each other over their
        // whole width (issue_3012's sliver), where following one to its far end read a
        // 1.05e-4 parting as a side and lost the coincidence (status 1001). The G2 blend's
        // faces meet at 5.5e-13 rad and part faster than the square of the step
        // (6.8e-6 at 0.069, 5.6e-4 at 0.21).
        if count > 0 && !off3 && off1 != off2 && zero_sector.is_none() && overstep.is_none() {
            let classify_brep = other_brep.as_deref().unwrap_or(&brep);
            let follow = if off2 {
                ang2 <= ang3 + EFF_ZERO
                    && ang2 < EFF_ZERO_SQRT
                    && on_other_surfaces(
                        k,
                        &brep,
                        sector_eu,
                        classify_brep,
                        classify_eu,
                        &mut other_than_sector,
                    )? != Surfaces::Same
            } else {
                ang3 <= ang2 + EFF_ZERO
                    && ang3 < EFF_ZERO_SQRT
                    && on_other_surfaces(
                        k,
                        &brep,
                        eu_radial,
                        classify_brep,
                        classify_eu,
                        &mut other_than_radial,
                    )? != Surfaces::Same
            };
            if follow {
                if off1 {
                    s1 = last1;
                    sector_left = true;
                } else {
                    s2 = last2;
                    radial_left = true;
                }
            }
        }
        let stepped_off_surface = (off1 && !sector_left) || (off2 && !radial_left) || off3;
        let norm1 = s1.tangent.cross(s1.binormal);
        let norm2 = s2.tangent.cross(s2.binormal);
        let norm3 = s3.tangent.cross(s3.binormal);

        // Project the binormal into the plane defined by sTan1.
        s1.tangent = vec_status(s1.tangent.unitize(), OP_RADIAL)?;
        let bin3 = s1.tangent.cross(s3.binormal).cross(s1.tangent);
        s3.binormal = bin3;

        // if any StepOff calculation stepped off a surface
        if stepped_off_surface {
            // its an error to step off on first pass
            if count == 0 {
                return Err(SolidError::query(
                    OP_RADIAL,
                    QueryFailure::SteppedOffOnFirstStep,
                ));
            }

            // (not upstream) a halved step that is still off a face
            if let Some(over) = overstep.as_mut() {
                over.off = step_off_distance;
                let Some(next) = over.halve() else {
                    return Ok(Some(over.reading));
                };
                step_off_distance = next;
                continue;
            }

            // the sector's faces stayed together as far as the faces reach
            if let Some(class) = zero_sector {
                return Ok(Some(class));
            }

            // (the angle values are from the previous iteration)
            // The classify face lies on the face it coincides with (the sector edge use's
            // face for ang2, the radial partner's for ang3), so its side is read against that
            // face's normal, as the coincidence test below reads it. Upstream reads both
            // against the radial partner's normal, which for ang2 is another face at the
            // sector angle: past 90 degrees the coincident pair is taken for opposite sides.
            let coincident = if ang2 <= ang3 + EFF_ZERO && ang2 < 0.5 * PI / 180.0 {
                let reading = if norm1.dot(norm3) >= 0.0 {
                    RadialSectorClass::CoincidentSector
                } else {
                    RadialSectorClass::CoincidentSectorMate
                };
                Some((reading, sector_eu))
            } else if ang3 <= ang2 + EFF_ZERO && ang3 < 0.5 * PI / 180.0 {
                let reading = if norm2.dot(s3.tangent.cross(bin3)) >= 0.0 {
                    RadialSectorClass::CoincidentRadial
                } else {
                    RadialSectorClass::CoincidentRadialMate
                };
                Some((reading, eu_radial))
            } else {
                None
            };
            if let Some((reading, face_eu)) = coincident {
                // (not upstream) a coincidence held back while the steps grew: the faces may
                // part between the last step on them all and this one, where a torus meets a
                // surface about its axis ([`Overstep`])
                let classify_brep = other_brep.as_deref().unwrap_or(&brep);
                if held
                    && !lamina_edge
                    && !sector_left
                    && !radial_left
                    && torus_shares_axis(
                        k,
                        (&*brep, face_of(&brep, face_eu)?),
                        (classify_brep, face_of(classify_brep, classify_eu)?),
                    )?
                {
                    let mut over = Overstep {
                        reading,
                        on: last_round_step,
                        off: step_off_distance,
                        left: OVERSTEP_HALVINGS,
                    };
                    if let Some(next) = over.halve() {
                        step_off_distance = next;
                        overstep = Some(over);
                        continue;
                    }
                }
                return Ok(Some(reading));
            } else if ang1 < 0.5 * PI / 180.0 {
                // Zero sector.
                return Ok(Some(if bin3.dot(norm1) > 0.0 {
                    RadialSectorClass::ZeroSector
                } else {
                    RadialSectorClass::ZeroSectorMate
                }));
            }

            // Just take the best answer that we could find.
            return Ok(Some(if inside {
                RadialSectorClass::Inside
            } else {
                RadialSectorClass::Outside
            }));
        }

        if count == 0 {
            feet = [s1.point, s2.point, s3.point];
        }

        // distances between the stepOff points
        let diff2 = s1.point.distance(s3.point);
        let diff3 = s2.point.distance(s3.point);
        min_dist = diff2.min(diff3);

        // classify the binormal vector set
        inside = if lamina_edge {
            true
        } else {
            // Each step from its own face's edge, square to the edge as `bin3`: the classified
            // edge may lie up to the tolerance off this one, and that offset is no side.
            let square = |v: Vec3| s1.tangent.cross(v).cross(s1.tangent);
            let steps = [
                square(s1.point - feet[0]),
                square(s2.point - feet[1]),
                square(s3.point - feet[2]),
            ];
            // A face already left keeps an earlier, shorter step than the classified face's: the
            // distance between the two is no parting, and the binormals decide.
            let left = sector_left || radial_left;
            shown.parted = !left && parting(steps) > tolerance.max(reach);
            let by_steps = if left {
                None
            } else {
                inside_by_steps(steps, [s1.binormal, s2.binormal, bin3], norm1, reach)
            };
            by_steps.unwrap_or_else(|| bin3.is_inside_sector(s1.binormal, norm1, s2.binormal))
        };

        done = true;

        // after 2 iterations and given nicely separated stepoff points
        if count > 2 && min_dist > tolerance {
            // and working with a lamina edge
            if lamina_edge {
                return Ok(Some(if ang2 > EFF_ZERO_SQRT {
                    // face is inside
                    RadialSectorClass::Inside
                } else if norm1.dot(norm3) > 0.0 {
                    RadialSectorClass::CoincidentSector
                } else {
                    RadialSectorClass::CoincidentSectorMate
                }));
            }

            // If sector angle is zero (faces of EU and its radial partner are
            // parallel) and there are no other faces, that's the same as a lamina edge.
            // Tangent faces (a cylinder resting on a plane) also leave the edge at a zero
            // angle, but part as the step grows: the angle at a step d is about d times the
            // difference of their curvatures, so a fixed step reads a large part's faces as
            // parallel. They are one only while they stay within the tolerance: the class is
            // read here, at the first step that shows them parallel, and the steps go on
            // until the faces are more than the tolerance apart, a step leaves a face or the
            // steps run out. Their angle no longer counts then: at a larger step it tells
            // two faces within the tolerance of each other apart.
            let parted = s1.point.distance(s2.point) > tolerance;
            if (zero_sector.is_some() || ang1 < EFF_ZERO_SQRT)
                && !parted
                && edge_faces(&brep, edge)?.len() < 3
            {
                if zero_sector.is_none() {
                    zero_sector = Some(if ang2 > EFF_ZERO_SQRT {
                        if bin3.dot(norm1) > 0.0 {
                            RadialSectorClass::ZeroSector
                        } else {
                            RadialSectorClass::ZeroSectorMate
                        }
                    } else if bin3.dot(norm1) > 0.0 {
                        RadialSectorClass::CoincidentSector
                    } else {
                        RadialSectorClass::CoincidentSectorMate
                    });
                }
            } else {
                // the sector's faces are apart: get out of big loop - main exit point
                zero_sector = None;
                break;
            }
        }

        // (not upstream) a halved step on every face, the faces not apart there
        if let Some(over) = overstep.as_mut() {
            over.on = step_off_distance;
            let Some(next) = over.halve() else {
                return Ok(Some(over.reading));
            };
            step_off_distance = next;
            done = false;
            continue;
        }

        // calculate the angles between the 3 different binormal vectors
        ang1 = vec_status(s1.binormal.angle_between(s2.binormal), OP_RADIAL)?;
        ang2 = vec_status(s1.binormal.angle_between(bin3), OP_RADIAL)?;
        ang3 = vec_status(s2.binormal.angle_between(bin3), OP_RADIAL)?;

        // the side at the edge, where the binormals show one: faces closer than this are
        // parallel there, as for the zero sector above
        if count == 0 && !lamina_edge && ang2.min(ang3) > EFF_ZERO_SQRT {
            shown.at_edge = Some(inside);
        }

        // when any of the binormal angles are less than 10 degrees then classify the
        // surfaces at an increased step off distance from the edge
        if ang1 < SECTOR_CLEAR_ANGLE || ang2 < SECTOR_CLEAR_ANGLE || ang3 < SECTOR_CLEAR_ANGLE {
            if lamina_edge && ang2 > SECTOR_CLEAR_ANGLE {
                return Ok(Some(RadialSectorClass::Inside));
            }
            // the binormals at the edge do not decide: the faces would be stepped off it
            if !step {
                return Ok(None);
            }
            count += 1;

            if count < MAX_STEP_OFF_ROUNDS {
                done = false;
            }
            if count == 1 {
                step_off_distance = tolerance;
            }
            if count == 2 {
                step_off_distance = tolerance * 2.0;
            }
            if count > 2 && zero_sector.is_some() {
                // Two faces of a zero sector are followed until they part: `min_dist` tracks
                // the classified face (which already parted), so grow the step geometrically.
                last_step_off_distance = step_off_distance;
                step_off_distance = 3.0 * last_step_off_distance;
            } else if count > 2 && held {
                // A held coincidence tracks two different surfaces until they part. Where the
                // separation is rising towards a parting or a parabolic peak ahead (`next > step`),
                // follow `parting_step` so a shallow lens does not overshoot its peak and step off
                // the face; otherwise grow geometrically to leave flat/tangent stretches.
                let step = step_off_distance;
                let denom = min_dist - last_min;
                let aimed = if denom > EFF_ZERO {
                    parting_step((last_round_step, last_min), (step, min_dist), tolerance)
                        .filter(|&next| next > step)
                } else {
                    None
                };
                step_off_distance = match aimed {
                    Some(next) => next.min(3.0 * step),
                    None => 3.0 * step,
                };
            } else if count > 2 {
                let denom = min_dist - last_min;
                if denom.abs() < EFF_ZERO {
                    last_step_off_distance = step_off_distance;
                    step_off_distance = 2.0 * last_step_off_distance;
                } else {
                    let step = step_off_distance;
                    last_step_off_distance = step;
                    // (not upstream) The step aims where the faces' distance, modelled through
                    // the edge and the last two steps ([`parting_step`]), is past the exit above
                    // and still rising. Upstream's `(Δs / Δd) · tolerance` aims at the tolerance
                    // along a line through 0: faces parting at a small angle and faster than
                    // linearly (a sphere dipped 2e-5 into a face leaves it at 0.094 degrees)
                    // settle short of it, their distance stops changing, and once the rounds run
                    // out that reads as a coincidence. A falling distance doubles the step, as
                    // upstream's negative step did, and so does a model that never rises.
                    step_off_distance = if denom < 0.0 {
                        -1.0
                    } else {
                        parting_step((last_round_step, last_min), (step, min_dist), tolerance)
                            .unwrap_or(-1.0)
                    };
                    // Don't let step distance grow or shrink by more than a factor of 3
                    if step_off_distance < 0.0 {
                        step_off_distance = 2.0 * last_step_off_distance;
                    } else if step_off_distance > 3.0 * last_step_off_distance {
                        step_off_distance = 3.0 * last_step_off_distance;
                    } else if step_off_distance < last_step_off_distance / 3.0 {
                        step_off_distance = last_step_off_distance / 3.0;
                    }
                }
            }
        }

        // Check for coincidence (the classified face has parted from both faces of a zero
        // sector that is being stepped further: it coincides with neither)
        let mut coincidence = false;
        let together = zero_sector.is_none();

        // when minDist is not changing over several iterations
        if count > 2
            && together
            && (min_dist - last_min).abs() < min_dist / 100.0 + EFF_ZERO
            && (min_dist - last2_min).abs() < min_dist / 100.0 + EFF_ZERO
        {
            coincidence = true;
        }

        // when angle between binormals has been very small over several iterations
        if count > 2 && together && (ang2 < deg2rad(0.01) || ang3 < deg2rad(0.01)) {
            coincidence = true;
        }

        // Make sure we have 8 consecutive coincidences prior to making the final call
        // on the coincidence situation.
        if coincidence {
            num_consecutive_coincidences += 1;
            if num_consecutive_coincidences < 8 {
                coincidence = false;
            }
        } else {
            num_consecutive_coincidences = 0;
        }

        if all_planes && (ang2 < PLANES_TOGETHER_ANGLE || ang3 < PLANES_TOGETHER_ANGLE) {
            coincidence = true;
        }

        if coincidence {
            // Directions that stay parallel near the edge are the sign of one surface. Faces
            // on different surfaces are tangent there instead (a cylinder resting on a plane:
            // the angle at a step d is d over the radius, under any threshold for a large
            // enough part), and are one only where they stay within the tolerance. Their
            // coincidence is held back while steps are left (`done` is the last): the steps
            // go on to where the faces part (the exit above) or a step leaves a face.
            let classify_brep = other_brep.as_deref().unwrap_or(&brep);
            // when ang2 (TargetFaceuse/ClassifyFaceuse angle) is small and less than ang3
            let on_sector = ang2 <= ang3 + EFF_ZERO && ang2 < 0.5 * PI / 180.0;
            // else when ang3 (RadialMateFaceuse/ClassifyFaceuse angle) is small and less
            // than ang2
            let on_radial = ang3 <= ang2 + EFF_ZERO && ang3 < 0.5 * PI / 180.0;
            if on_sector
                && (done
                    || !holds_coincidence(
                        on_other_surfaces(
                            k,
                            &brep,
                            sector_eu,
                            classify_brep,
                            classify_eu,
                            &mut other_than_sector,
                        )?,
                        diff2,
                    ))
            {
                return Ok(Some(if norm1.dot(norm3) < 0.0 {
                    RadialSectorClass::CoincidentSectorMate
                } else {
                    RadialSectorClass::CoincidentSector
                }));
            } else if on_radial
                && (done
                    || !holds_coincidence(
                        on_other_surfaces(
                            k,
                            &brep,
                            eu_radial,
                            classify_brep,
                            classify_eu,
                            &mut other_than_radial,
                        )?,
                        diff3,
                    ))
            {
                let norm4 = s2.tangent.cross(s2.binormal);
                let norm5 = s3.tangent.cross(bin3);
                return Ok(Some(if norm4.dot(norm5) < 0.0 {
                    RadialSectorClass::CoincidentRadialMate
                } else {
                    RadialSectorClass::CoincidentRadial
                }));
            }
            if on_sector || on_radial {
                held = true;
            }
        }

        if all_planes {
            break;
        }

        last_round_step = round_step;
        last2_min = last_min;
        last_min = min_dist;
    }

    // the sector's faces stayed together through every step
    if let Some(class) = zero_sector {
        return Ok(Some(class));
    }
    if lamina_edge {
        return Ok(Some(RadialSectorClass::Inside));
    }
    Ok(Some(if inside {
        RadialSectorClass::Inside
    } else {
        RadialSectorClass::Outside
    }))
}

/// `SmEdge::RadialSectorOfCurveClassify`: where `curve` (over `interval`, starting at
/// its minimum when `orientation` is [`OrientType::Same`], else at its maximum and
/// running backwards) leaves the edge relative to the sector between the face of
/// `sector_eu` and the face of its radial partner, at the edge parameter `edge_param`.
/// The curve's step-off direction is compared with the faces' binormals at growing
/// step-off distances. With `force_sectoring` a coincidence still gives
/// [`CurveSectorClass::Inside`] or [`CurveSectorClass::Outside`].
///
/// # Errors
///
/// `SM_ERR` when the curve's projected direction vanishes; `SM_ERR_INVALID_INPUT` (as
/// [`QueryFailure::ZeroLengthVector`]) for a zero-length vector to unitize or measure;
/// [`SolidError::InvalidInput`]
/// for a sector edge use without radial partner; those of the step-offs and
/// evaluations; [`SolidError::Unported`] for the step-offs
/// (see [`crate::topology::edgeuse::p3`]).
pub fn radial_sector_of_curve_classify(
    k: &Kernel,
    brep: &mut Brep,
    edge: EdgeId,
    sector_eu: EdgeuseId,
    edge_param: f64,
    curve: &Curve,
    interval: &Extent1d,
    orientation: OrientType,
    force_sectoring: bool,
) -> Result<CurveSectorClass> {
    // locals
    let eu_radial = eu1::radial(brep, sector_eu)?
        .ok_or_else(|| null(OP_RADIAL_CURVE, "edge use without radial"))?;
    let tolerance = brep.edge(edge)?.tolerance;
    let same = orientation == OrientType::Same;
    let start_param = if same { interval.min() } else { interval.max() };
    let mut done = false;
    let mut inside = false;
    let mut count: u32 = 0;
    let mut last_min = 0.0;
    let mut last2_min = 0.0;

    let mut step_off_distance = 0.0;
    while !done {
        let mut s1 = StepOffVectors::default();
        let mut s2 = StepOffVectors::default();

        // calculate this faceuse stepOff, binormal and normal vectors.
        evaluate_binormal_step_off(
            k,
            (&mut *brep).into(),
            sector_eu,
            edge_param,
            step_off_distance,
            &mut s1,
            None,
            None,
        )?;
        let norm1 = s1.tangent.cross(s1.binormal);

        // calculate radialMate faceuse stepOff and binormal vector positions.
        evaluate_binormal_step_off(
            k,
            (&mut *brep).into(),
            eu_radial,
            edge_param,
            step_off_distance,
            &mut s2,
            None,
            None,
        )?;

        // calculate ClassificationCurve stepOff point and tangent (status ignored: a
        // failure leaves the start parameter)
        let step_param = ignored(euclid_step_off(
            k,
            curve,
            interval,
            start_param,
            same,
            step_off_distance,
        ))?
        .unwrap_or(start_param);
        let pv = curve.evaluate(k, step_param, 1, true, true)?;
        let mut tan = *pv.get(1).ok_or_else(|| {
            SolidError::query(OP_RADIAL_CURVE, QueryFailure::Defect { why: "the curve evaluation, asked for the first derivative, returned fewer, though an evaluation that succeeds returns every order it is asked for" })
        })?;
        if orientation == OrientType::Opposite {
            tan = -tan;
        }
        let pnt3 = *pv.first().ok_or_else(|| {
            SolidError::query(OP_RADIAL_CURVE, QueryFailure::Defect { why: "the curve evaluation, asked for the point and the first derivative, returned no point, though an evaluation that succeeds returns every order it is asked for" })
        })?;

        // Project binormals into plane which is perpendicular to edge
        let tan1 = vec_status(s1.tangent.unitize(), OP_RADIAL_CURVE)?;
        let norm1 = vec_status(norm1.unitize(), OP_RADIAL_CURVE)?;
        let bin2 = tan1.cross(s2.binormal).cross(tan1);
        let bin3 = tan1.cross(tan).cross(tan1);
        if bin3.length_squared() < EFF_ZERO_SQ {
            return Err(SolidError::query(
                OP_RADIAL_CURVE,
                QueryFailure::TangentAlongEdge,
            ));
        }

        // test the curve against the sector boundaries
        inside = bin3.is_inside_sector(s1.binormal, norm1, bin2);
        done = true;

        // If some vectors are less than 10 degrees from each other then reclassify
        // after stepping off a little.
        let ang1 = vec_status(s1.binormal.angle_between(bin2), OP_RADIAL_CURVE)?;
        let ang2 = vec_status(s1.binormal.angle_between(bin3), OP_RADIAL_CURVE)?;
        let ang3 = vec_status(bin2.angle_between(bin3), OP_RADIAL_CURVE)?;
        if ang1 < 10.0 * PI / 180.0 || ang2 < 10.0 * PI / 180.0 || ang3 < 10.0 * PI / 180.0 {
            if eu1::edge_is_lamina(brep, edge)? && ang2 > 10.0 * PI / 180.0 {
                return Ok(CurveSectorClass::Inside);
            }
            count += 1;
            if count < MAX_STEP_OFF_ROUNDS {
                done = false;
            }
            if count == 1 {
                step_off_distance = tolerance;
            }
            if count == 2 {
                step_off_distance = tolerance * 2.0;
            }
            if count > 2 {
                step_off_distance *= 4.0;
            }
        }

        // once we stepoff, step off until the points are farther apart than the
        // tolerance
        let diff2 = s1.point.distance(pnt3);
        let diff3 = s2.point.distance(pnt3);
        let min_dist = diff2.min(diff3);
        if count > 2 && min_dist > tolerance {
            if eu1::edge_is_lamina(brep, edge)? && ang2 > EFF_ZERO_SQRT {
                return Ok(CurveSectorClass::Inside);
            }
            done = true;
        }

        // Check for coincidence
        let mut coincidence = false;
        if count > 2
            && (min_dist - last_min).abs() < min_dist / 100.0 + EFF_ZERO
            && (min_dist - last2_min).abs() < min_dist / 100.0 + EFF_ZERO
        {
            coincidence = true;
        }
        if count > 2 && (ang2 < EFF_ZERO || ang3 < EFF_ZERO) {
            coincidence = true;
        }

        if coincidence {
            // We have a coincidence if we are not diverging and the angle is less than
            // 1/2 degree.
            if force_sectoring {
                // Jump out and set current result
                break;
            }

            if ang2 < ang3 && ang2 < 0.5 * PI / 180.0 {
                return Ok(CurveSectorClass::CoincidentSector);
            } else if ang3 < ang2 && ang3 < 0.5 * PI / 180.0 {
                return Ok(CurveSectorClass::CoincidentRadial);
            }
        }

        last2_min = last_min;
        last_min = min_dist;
    }

    Ok(if inside {
        CurveSectorClass::Inside
    } else {
        CurveSectorClass::Outside
    })
}

/// `crCurve.EuclidianStepOff(crInterval, dStartParam, eOrientation, dist, dist/100,
/// bClampped, dStepParam)`: the step parameter.
fn euclid_step_off(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    start_param: f64,
    forward: bool,
    step_off_distance: f64,
) -> Result<f64> {
    Ok(euclidian_step_off(
        k,
        curve,
        interval,
        start_param,
        forward,
        step_off_distance,
        step_off_distance / 100.0,
    )?
    .end_param)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::line::{BoundedLineOptions, Line};
    use crate::math::det;
    use crate::topology::{
        Edge, Edgeuse, EdgeuseOwner, Region, Shell, Vertex, Vertexuse, VertexuseOwner,
    };

    /// A wire edge along a line from `a` to `b` over `[0, 1]`, as
    /// `SmBrep::CreateWireEdgeFromCurve` links it (two shell edge uses, the first
    /// running with the curve).
    fn wire(a: Point3, b: Point3, with_curve: bool) -> (Brep, EdgeId) {
        let mut br = Brep::new();
        let r = br
            .add_region_record(Region {
                in_brep: true,
                ..Region::new()
            })
            .unwrap();
        let s = br
            .add_shell_record(Shell {
                faces: Vec::new(),
                region: Some(r),
                shell_type: crate::topology::shell::ShellType::Wire,
                members: crate::topology::shell::ShellMembers::Edgeuse(EdgeuseId::from_index(0)),
            })
            .unwrap();
        br.region_mut(r).unwrap().shells.push(s);
        let v0 = br
            .add_vertex_record(Vertex {
                point: a,
                tolerance: 1e-6,
                ..Vertex::default()
            })
            .unwrap();
        let v1 = br
            .add_vertex_record(Vertex {
                point: b,
                tolerance: 1e-6,
                ..Vertex::default()
            })
            .unwrap();
        let eu0 = EdgeuseId::from_index(0);
        let eu1_ = EdgeuseId::from_index(1);
        let line = Line::bounded(
            a,
            b - a,
            &Extent1d::from_min_max(0.0, 1.0),
            &BoundedLineOptions::default(),
        );
        let e = br
            .add_edge_record(Edge {
                vertices: [v0, v1],
                edgeuses: vec![eu0, eu1_],
                interval: Extent1d::from_min_max(0.0, 1.0),
                tolerance: 1e-6,
                curve: with_curve.then(|| Curve::from(line)),
            })
            .unwrap();
        for (i, v) in [v0, v1].into_iter().enumerate() {
            let eu = EdgeuseId::from_index(i as u32);
            let vu = br
                .add_vertexuse_record(Vertexuse {
                    vertex: Some(v),
                    owner: VertexuseOwner::Edgeuse(Some(eu)),
                    ..Vertexuse::default()
                })
                .unwrap();
            br.vertex_mut(v).unwrap().vertexuses.push(vu);
            br.add_edgeuse_record(Edgeuse {
                edge: Some(e),
                owner: EdgeuseOwner::Shell(Some(s)),
                vertexuse: Some(vu),
                orientation: if i == 0 {
                    OrientType::Same
                } else {
                    OrientType::Opposite
                },
                ..Edgeuse::default()
            })
            .unwrap();
        }
        (br, e)
    }

    /// A line edge from the origin to (1, 0, 0) (the helper's line runs one unit from its first
    /// point over `[0, 1]`) and a ray past it: nearest where the ray passes over the edge, at the
    /// ray's origin where it points away, and on the edge's end where the ray passes beyond it.
    #[test]
    fn a_line_edge_is_nearest_a_ray_where_the_ray_passes_it() {
        let k = Kernel::default();
        let (b, e) = wire(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), true);
        let near = |o: Point3, d: Vec3| closest_point_to_ray(&k, &b, e, o, d).unwrap().unwrap();

        // down past the edge, 3 to its side: the edge's middle, under the ray
        let c = near(Point3::new(0.5, 3.0, 4.0), Vec3::new(0.0, 0.0, -1.0));
        assert!((c.parameter - 0.5).abs() < 1e-6, "{c:?}");
        assert!(c.point.distance(Point3::new(0.5, 0.0, 0.0)) < 1e-6, "{c:?}");
        assert!(
            c.on_ray.distance(Point3::new(0.5, 3.0, 0.0)) < 1e-6,
            "{c:?}"
        );
        assert!((c.distance - 3.0).abs() < 1e-6, "{c:?}");

        // the same line pointing up, away from the edge: nearest at the ray's origin
        let c = near(Point3::new(0.5, 3.0, 4.0), Vec3::new(0.0, 0.0, 1.0));
        assert!(
            c.on_ray.distance(Point3::new(0.5, 3.0, 4.0)) < 1e-6,
            "{c:?}"
        );
        assert!((c.distance - 5.0).abs() < 1e-6, "{c:?}");

        // a slanted ray crossing the edge's line past its end: nearest at the end
        let c = near(Point3::new(1.4, 0.0, 8.0), Vec3::new(0.0, 1.0, -2.0));
        assert!((c.parameter - 1.0).abs() < 1e-6, "{c:?}");

        // a direction of no length or not finite is refused
        for d in [Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 1.0)] {
            assert!(matches!(
                closest_point_to_ray(&k, &b, e, Point3::ZERO, d),
                Err(SolidError::InvalidInput { .. })
            ));
        }
    }

    /// A cylinder's bottom circle (radius 5, at z = 0) and a ray down the line x = 20, y = 0:
    /// nearest at (5, 0, 0), 15 from the ray. A ray seen at a slant is nearest where its
    /// line passes, not at its hit on any one plane.
    #[test]
    fn a_circle_edge_is_nearest_a_ray_at_its_closest_approach() {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0)
            .unwrap();
        let bottom = b
            .edge_list()
            .iter()
            .copied()
            .find(|&e| {
                let edge = b.edge(e).unwrap();
                let c = edge.curve.as_ref().unwrap();
                let (lo, hi) = (edge.interval.min(), edge.interval.max());
                let mid = c.evaluate_point(&k, 0.5 * (lo + hi)).unwrap();
                mid.z.abs() < 1e-9
            })
            .expect("the bottom circle");
        let c = closest_point_to_ray(
            &k,
            &b,
            bottom,
            Point3::new(20.0, 0.0, 30.0),
            Vec3::new(0.0, 0.0, -1.0),
        )
        .unwrap()
        .unwrap();
        assert!(c.point.distance(Point3::new(5.0, 0.0, 0.0)) < 1e-6, "{c:?}");
        assert!((c.distance - 15.0).abs() < 1e-6, "{c:?}");

        // a ray through (0, 5, 3) along (1, 0, -1): its line meets z = 0 at (3, 5, 0), but the
        // circle point nearest it is the one its whole line passes closest to
        let (o, d) = (Point3::new(-3.0, 5.0, 6.0), Vec3::new(1.0, 0.0, -1.0));
        let c = closest_point_to_ray(&k, &b, bottom, o, d).unwrap().unwrap();
        let dir = d.unitize().unwrap();
        let foot = |p: Point3| o + dir * (p - o).dot(dir);
        let gap = |p: Point3| p.distance(foot(p));
        assert!((gap(c.point) - c.distance).abs() < 1e-6, "{c:?}");
        for i in 0..360 {
            let a = f64::from(i).to_radians();
            let p = Point3::new(5.0 * det::cos(a), 5.0 * det::sin(a), 0.0);
            assert!(c.distance <= gap(p) + 1e-6, "{p:?} is nearer than {c:?}");
        }
    }

    #[test]
    fn vertices_and_tight_box_of_a_line() {
        let k = Kernel::default();
        let (b, e) = wire(Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0), true);
        assert_eq!(edge_vertices(&b, e).unwrap().len(), 2);
        assert!(edge_faces(&b, e).unwrap().is_empty());
        let bb = calculate_tight_bounding_box(&k, &b, e).unwrap().unwrap();
        assert_eq!(bb.min(), Vec3::ZERO);
        assert_eq!(bb.max(), Vec3::new(1.0, 2.0, 3.0));
        let req = BoundingBoxRequest {
            normal: true,
            pseudo: false,
            polar: false,
        };
        let tight = calculate_bounding_box(&k, &b, e, req, true).unwrap();
        assert_eq!(tight.normal, Some(bb));
    }

    #[test]
    fn edge_without_curve() {
        let k = Kernel::default();
        let (b, e) = wire(Vec3::ZERO, Vec3::X, false);
        assert_eq!(calculate_tight_bounding_box(&k, &b, e).unwrap(), None);
        let req = BoundingBoxRequest {
            normal: true,
            pseudo: true,
            polar: true,
        };
        let boxes = calculate_bounding_box(&k, &b, e, req, false).unwrap();
        assert_eq!(boxes.normal, Some(Extent3d::new()));
        assert!(matches!(
            closest_point(&k, &b, e, Vec3::ZERO),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    #[test]
    fn closest_point_on_a_line() {
        let k = Kernel::default();
        let (b, e) = wire(Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0), true);
        let cp = closest_point(&k, &b, e, Vec3::new(1.0, 1.0, 0.0))
            .unwrap()
            .unwrap();
        let at = b
            .edge(e)
            .unwrap()
            .curve
            .as_ref()
            .unwrap()
            .evaluate_point(&k, cp.parameter)
            .unwrap();
        assert!(at.distance(Vec3::X) < 1e-12);
        assert!((cp.distance - 1.0).abs() < 1e-12);
    }

    #[test]
    fn cross_brep_classification_does_not_alias_equal_local_ids() {
        let k = Kernel::default();
        let (mut b, e) = wire(Vec3::ZERO, Vec3::X, true);
        let mut other = Brep::new();
        let eu = EdgeuseId::from_index(0);
        // The primary has eu 0; the other operand does not. Reading the primary
        // for both operands would reach the plane check instead of rejecting it.
        assert!(matches!(
            radial_sector_classify_between(&k, &mut b, e, 0.5, eu, Some(&mut other), eu),
            Err(SolidError::NotFound { .. })
        ));
    }

    #[test]
    fn radial_classifications_reach_the_step_off() {
        let k = Kernel::default();
        let (mut b, e) = wire(Vec3::ZERO, Vec3::X, true);
        let eu = EdgeuseId::from_index(0);
        // a wire edge use has no face: upstream dereferences it
        assert!(matches!(
            radial_sector_classify(&k, &mut b, e, 0.5, eu, eu),
            Err(SolidError::InvalidInput { .. })
        ));
        let c = b.edge(e).unwrap().curve.clone().unwrap();
        let r = radial_sector_of_curve_classify(
            &k,
            &mut b,
            e,
            eu,
            0.5,
            &c,
            &Extent1d::from_min_max(0.0, 1.0),
            OrientType::Same,
            false,
        );
        // the step-off reaches `EvaluateBinormal`, which returns `SM_ERR_INVALID_INPUT`
        // for an edge use outside a loop (without dereferencing it)
        assert!(
            r.as_ref().is_err_and(|e| e.upstream_status() == Some(1007)),
            "{r:?}"
        );
        assert_eq!(RadialSectorClass::ZeroSectorMate.code(), 7);
        assert_eq!(CurveSectorClass::CoincidentRadial.code(), 3);
    }

    /// solidcraft#29915: a ball of radius R dipped d into a plane crosses it in a circle of
    /// radius a = √(d (2R + d)). At s inside the circle the two are |a − s| / R off parallel (the
    /// angle's sine) and s (2a − s) / (2R) apart, to second order: at the ball's lowest point,
    /// s = a, no angle and d apart; past it still nearly d apart, the binormals turned back.
    #[test]
    fn a_balls_side_of_a_plane_is_read_where_its_point_is() {
        let (r, d) = (40.0_f64, 2e-5);
        let a = (d * (2.0 * r + d)).sqrt();
        let angle = |s: f64| (a - s).abs() / r;
        let gap = |s: f64| s * (2.0 * a - s) / (2.0 * r);
        assert!((gap(a) - d).abs() < 1e-11);
        // two places within 1e-5 of each other are one
        for s in [0.02916, a, 1.1 * a, 1.5 * a] {
            assert!(side_by_points(angle(s), gap(s), 1e-5), "{s}");
        }
        // at the edge, and where the two are still one place, the points show no side
        assert!(!side_by_points(angle(0.0), 0.0, 1e-5));
        assert!(gap(0.2 * a) < 1e-5 && !side_by_points(angle(0.2 * a), gap(0.2 * a), 1e-5));
        // faces well apart in direction keep their binormals' reading
        assert!(!side_by_points(0.5, 1e-3, 1e-5));
    }

    /// A sector of 180° between the directions x and −x, its inside where y > 0, and a face that
    /// leaves x at a slope of 0.05: inside at +0.05 and outside at −0.05. Where the sector's face
    /// or its partner was left at the first step, that face's step is zero and shows no side.
    #[test]
    fn a_step_of_no_length_shows_no_side() {
        let normal = Vec3::Y;
        let (x, back) = (Vec3::X, Vec3::new(-1.0, 0.0, 0.0));
        let (step, reach) = (1e-2, 1e-5);
        for (slope, inside) in [(0.05, true), (-0.05, false)] {
            let face = Vec3::new(1.0, slope, 0.0);
            let binormals = [x, back, face];
            let read =
                |a: Vec3, b: Vec3, c: Vec3| inside_by_steps([a, b, c], binormals, normal, reach);
            assert_eq!(read(step * x, step * back, step * face), Some(inside));
            assert_eq!(read(Vec3::ZERO, step * back, step * face), None);
            assert_eq!(read(step * x, Vec3::ZERO, step * face), None);
            assert_eq!(read(step * x, step * back, Vec3::ZERO), None);
        }
    }

    /// Two faces that cross again where the steps end, one step 7e-5 longer than the other: the
    /// ends are farther apart than the reach, but along the faces, which shows no side. As far
    /// apart square to the face, they show one.
    #[test]
    fn a_longer_step_along_the_face_shows_no_side() {
        let (x, back) = (Vec3::X, Vec3::new(-1.0, 0.0, 0.0));
        let read = |across: f64| {
            let face = Vec3::new(3.554e-2, across, 0.0);
            let steps = [3.561e-2 * x, 3.561e-2 * back, face];
            inside_by_steps(steps, [x, back, face], Vec3::Y, 1e-5)
        };
        for across in [1e-8, -1e-8, 5e-6, -5e-6] {
            assert_eq!(read(across), None, "{across}");
        }
        assert_eq!((read(7e-5), read(-7e-5)), (Some(true), Some(false)));
    }

    /// solidcraft#38174: a face read inside the sector has crossed back only where it leaves the
    /// edge outside it, and is sure only where it leaves it into the sector and has parted. A face
    /// parallel to the sector's at the edge shows neither, nor does a coincidence.
    #[test]
    fn a_side_is_compared_with_the_one_at_the_edge() {
        use RadialSectorClass::{CoincidentSector, Inside, Outside, ZeroSector};
        let read = |at_edge, parted, class| side_read(Steps { at_edge, parted }, class);
        for parted in [true, false] {
            assert_eq!(read(Some(false), parted, Inside), SideRead::CrossedBack);
            assert_eq!(read(None, parted, Inside), SideRead::Other);
            for at_edge in [Some(true), Some(false), None] {
                for class in [Outside, CoincidentSector, ZeroSector] {
                    assert_eq!(read(at_edge, parted, class), SideRead::Other);
                }
            }
        }
        assert_eq!(read(Some(true), true, Inside), SideRead::Parted);
        assert_eq!(read(Some(true), false, Inside), SideRead::Other);
    }

    /// The parting is square to the nearer face's step: 0.001 across for steps of 0.1 along x, one
    /// of them 0.02 longer than the other, whichever way along x the face goes.
    #[test]
    fn a_parting_is_square_to_the_nearer_step() {
        let (x, back) = (Vec3::X, Vec3::new(-1.0, 0.0, 0.0));
        for along in [0.12, -0.12] {
            let gap = parting([0.1 * x, 0.1 * back, Vec3::new(along, 1e-3, 0.0)]);
            assert!((gap - 1e-3).abs() < 1e-15, "{gap}");
        }
        assert!(parting([Vec3::ZERO; 3]).is_nan());
    }

    #[test]
    fn a_vector_operations_error_stays_the_cause() {
        // a zero-length vector: the status `SER` passes on, over the operation's error
        let unit = Vec3::ZERO.unitize().unwrap_err();
        let e = vec_status(Vec3::ZERO.unitize(), OP_RADIAL).unwrap_err();
        assert_eq!(e.query_failure(), Some(&QueryFailure::ZeroLengthVector));
        assert_eq!(e.sm_status(), Some(crate::error::SM_ERR_INVALID_INPUT));
        assert_eq!(e.cause(), Some(&unit));
        assert!(e.is_status_answer(), "{e:?}");
        let angle = Vec3::X.angle_between(Vec3::ZERO).unwrap_err();
        let e = vec_status(Vec3::X.angle_between(Vec3::ZERO), OP_RADIAL_CURVE).unwrap_err();
        assert_eq!(e.cause(), Some(&angle));
        // a port invariant below keeps its class: the status is no answer
        let port = SolidError::port_invariant("inner", "an adapter failed");
        let e = vec_status::<f64>(Err(port.clone()), OP_RADIAL).unwrap_err();
        assert_eq!(e.cause(), Some(&port));
        assert!(e.is_port_failure() && !e.is_status_answer(), "{e:?}");
        // any other error passes through unchanged
        let other = SolidError::cancelled("inner");
        assert_eq!(vec_status::<f64>(Err(other.clone()), OP_RADIAL), Err(other));
    }

    #[test]
    fn parting_step_aims_before_the_peak_of_a_large_scale_shallow_lens() {
        // Two R = 5000 mm cylinders overlapping by d = 2.1e-5 mm have lens half-width
        // s_top = sqrt(2 * R * d) = 0.45826 mm, with parabolic gap d(s) = d * (2 s/s_top - (s/s_top)^2).
        let r: f64 = 5000.0;
        let d: f64 = 2.1e-5;
        let tol: f64 = 2.0e-5;
        let s_top = (2.0 * r * d).sqrt();
        let gap = |s: f64| {
            let u = s / s_top;
            d * (2.0 * u - u * u)
        };
        let s1 = 0.0824;
        let s2 = 0.2473;
        let next = parting_step((s1, gap(s1)), (s2, gap(s2)), tol).expect("aimed step");
        assert!(
            next > s2 && next < s_top,
            "step {next} must advance past {s2} and stay before the peak {s_top}"
        );
        assert!(
            gap(next) > tol,
            "gap {} at aimed step {next} must clear tolerance {tol}",
            gap(next)
        );
    }

    /// The faces of a box, a cylinder and cones that widen and narrow leave every edge the way
    /// the full reading finds, with the faces' own sides.
    #[test]
    fn faces_leave_an_edge_by_formula_as_they_are_read() {
        use crate::primitive::api_primitives::{create_box, create_cone, create_cylinder};
        use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
        let mut k = Kernel::default();
        let at = Point3::new(3.0, -2.0, 7.0);
        let bodies = [
            create_box(&mut k, at, 3.0, 4.0, 10.0).unwrap(),
            create_cylinder(&mut k, at, 5.0, 10.0).unwrap(),
            create_cone(&mut k, at, 5.0, 2.0, 4.0).unwrap(),
            create_cone(&mut k, at, 2.0, 5.0, 4.0).unwrap(),
        ];
        for (n, mut b) in bodies.into_iter().enumerate() {
            for e in b.edge_list().to_vec() {
                let (point, leaving) = faces_leaving_by_formula(&k, &b, e).unwrap().unwrap();
                let middle = b.edge(e).unwrap().interval.evaluate(0.5);
                assert_eq!(leaving.len(), b.edge(e).unwrap().edgeuses.len());
                for l in leaving {
                    let read = evaluate_binormal(
                        &k,
                        &mut b,
                        l.edgeuse,
                        middle,
                        true,
                        &BinormalOptions::default(),
                    )
                    .unwrap();
                    assert!(read.point.distance(point) < 1e-9, "body {n}: {read:?}");
                    assert!(
                        read.binormal.distance(l.binormal) < 1e-6,
                        "body {n}: {:?} read, {:?} by formula",
                        read.binormal,
                        l.binormal
                    );
                }
            }
        }
    }

    /// A box turned about one of its edges, which lies on a box's edge or on a cylinder's seam:
    /// the sector each of its faces lies in, and those of the other body's faces in it, are the
    /// ones [`crate::topology::edge::find_radial_sector_at_edge`] reads, and undecided where
    /// it leaves them so.
    #[test]
    fn a_sector_by_formula_is_the_one_read_at_the_edge() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::primitive::api_primitives::{create_box, create_cylinder};
        use crate::topology::edge::find_radial_sector_at_edge;
        let on_line = |k: &Kernel, b: &Brep, p: Point3| {
            b.edge_list()
                .iter()
                .copied()
                .find(|&e| {
                    let edge = b.edge(e).unwrap();
                    let curve = edge.curve.as_ref().unwrap();
                    let middle = curve
                        .evaluate_point(k, edge.interval.evaluate(0.5))
                        .unwrap();
                    middle.distance(p) < 1e-9
                })
                .expect("an edge with its middle there")
        };
        let mut k = Kernel::default();
        let (mut decided, mut open) = (0, 0);
        for (x, round) in [(0.0, false), (5.0, true)] {
            for step in 0..72 {
                let angle = (5.0 * f64::from(step) + 1.0).to_radians();
                let mut a = if round {
                    create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap()
                } else {
                    create_box(&mut k, Point3::ZERO, 3.0, 4.0, 10.0).unwrap()
                };
                let mut b = create_box(&mut k, Point3::ZERO, 3.0, 4.0, 10.0).unwrap();
                let (sin, cos) = (det::sin(angle), det::cos(angle));
                let place = Axis2Placement::new(
                    Point3::new(x, 0.0, 0.0),
                    Vec3::new(cos, sin, 0.0),
                    Vec3::new(-sin, cos, 0.0),
                );
                crate::topology::brep::p5::transform(&mut k, &mut b, &place, None, false).unwrap();
                let middle = Point3::new(x, 0.0, 5.0);
                let (ea, eb) = (on_line(&k, &a, middle), on_line(&k, &b, middle));
                let (_, la) = faces_leaving_by_formula(&k, &a, ea).unwrap().unwrap();
                let (_, lb) = faces_leaving_by_formula(&k, &b, eb).unwrap().unwrap();
                for l in &lb {
                    let read = find_radial_sector_at_edge(
                        &k,
                        BrepEdit::new(&mut a),
                        ea,
                        Some(BrepEdit::new(&mut b)),
                        l.edgeuse,
                        OrientType::Same,
                    )
                    .unwrap();
                    let formula = radial_sector_by_formula(&a, ea, &la, l).unwrap();
                    assert_eq!(formula, read, "x {x}, step {step}, box in the body");
                    if read.is_some() {
                        decided += 1;
                    } else {
                        open += 1;
                    }
                }
                for l in &la {
                    let read = find_radial_sector_at_edge(
                        &k,
                        BrepEdit::new(&mut b),
                        eb,
                        Some(BrepEdit::new(&mut a)),
                        l.edgeuse,
                        OrientType::Same,
                    )
                    .unwrap();
                    let formula = radial_sector_by_formula(&b, eb, &lb, l).unwrap();
                    assert_eq!(formula, read, "x {x}, step {step}, body in the box");
                    if read.is_some() {
                        decided += 1;
                    } else {
                        open += 1;
                    }
                }
            }
        }
        assert!(
            decided > 300 && open > 50,
            "{decided} decided, {open} left open"
        );
    }
}
