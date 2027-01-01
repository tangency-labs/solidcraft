//! `SmPlane`, part 2: the offset plane, transformation, trimming to a domain, reading
//! from a database stream, recognising a plane in a B-spline surface, the plane/plane
//! intersection (and its `GlobalSurfaceIntersect` dispatch), and trimming curves,
//! lines and ellipses to a plane domain.
//!
//! Upstream: `source/SMLib/src/SmPlane.cpp`, `source/SMLib/inc/SmPlane.h`.
//!
//! | Rust                                       | Upstream                                          |
//! |--------------------------------------------|---------------------------------------------------|
//! | [`Plane::create_offset_surface`]           | `CreateOffsetSurface`                             |
//! | `global_surface_intersect_into` (via [`Surface::global_surface_intersect`]) | `GlobalSurfaceIntersect` |
//! | [`Plane::intersect_with_plane`], [`PlaneIntersectWarning`] | `IntersectWithPlane`              |
//! | [`stop_on_warning`]                        | `SER(IntersectWithPlane(...))` in `GlobalSurfaceIntersect` |
//! | [`Plane::trim_curve_to_plane_domain`]      | `TrimCurveToPlaneDomain`                          |
//! | [`Plane::is_nurb_surface_plane`]           | `IsNurbSurfacePlane` (static)                     |
//! | [`Plane::transform`]                       | `Transform`                                       |
//! | [`Plane::trim_with_domain`]                | `TrimWithDomain`                                  |
//! | [`Plane::read_from_db`]                    | `ReadFromDB` (static)                             |
//! | [`Plane::write_to_db`]                     | `WriteToDB`                                       |
//! | [`Plane::make_new_plane_line`]             | `MakeNewPlaneLine`                                |
//! | [`Plane::make_new_plane_ellipse`]          | `MakeNewPlaneEllipse`                             |
//!
//! Deviations:
//! - **Analytic contacts.** A clipped line or ellipse whose whole extent is below
//!   the geometric tolerance is returned as a point curve at the interval midpoint,
//!   including a trailing interval at the source curve's end. The extent bound
//!   includes arithmetic rounding.
//! - **Domain sides in contact (not upstream).** `MakeNewPlaneEllipse` collapses an
//!   ellipse's two crossings of a domain side to one touching point also where it overlaps
//!   the side by up to a contact tolerance its caller gives, read as every contact site
//!   reads it (`within_contact_tol`; [`Plane::make_new_plane_ellipse_in_contact`]; zero,
//!   upstream's, by [`Plane::make_new_plane_ellipse`]).
//! - **A meridian tangent to a side (not upstream, #15049).** A surface of revolution's
//!   meridian is trimmed to the plane's domain by `Plane::trim_curve_to_plane_domain_joined`
//!   where both surfaces are faces': a point at which the curve lies inside the domain on
//!   both sides is no crossing, so a meridian a hair outside a side it is tangent to stays
//!   one curve (upstream split it at the lens's one crossing inside the curve).
//! - **Ellipse trim ends at their feet (not upstream).** `MakeNewPlaneEllipse` reads a crossing
//!   point's angle on the section ellipse as its nearest point's ([`foot_angle`]), where upstream
//!   reads the affine `atan2(rx / ry * y, x)`: on the very eccentric section of a plane nearly
//!   parallel to a cylinder's axis that affine angle lies millimetres along the curve from a
//!   crossing a rounding off it, and the trimmed arc stops short of its neighbours (#24194).
//! - **Plane first with a torus (not upstream).** `GlobalSurfaceIntersect` takes a torus's
//!   own plane section (`Torus::intersect_with_plane_owned_into`, its orders and UV curves
//!   swapped as for a surface of revolution; WR-721, #2405); upstream has no torus case and
//!   marches it.
//! - **Arguments.** Out-params become return values; `SmContext` arguments are
//!   dropped. `GlobalSurfaceIntersect`'s and `IntersectWithPlane`'s optional output
//!   arrays are always filled ([`SurfaceIntersection`]; a plane/plane intersection has
//!   no UV curves, so those entries are `None`, upstream's `NULL`). The arguments upstream
//!   marks `NotUsed` (`CreateOffsetSurface`'s tolerance, `IntersectWithPlane`'s edge
//!   flags and angle tolerance, `ReadFromDB`'s type) are dropped.
//! - **Zone tolerance.** The plane boxes of `IntersectWithPlane` are expanded by the
//!   tolerance of the plane's face ([`Surface::face`], `SmSurface::GetFace`), else
//!   `SM_ZONE_TOL_3D`. A bare [`Plane`] has no owner (the owner lives on [`Surface`]), so
//!   it uses `SM_ZONE_TOL_3D`; through [`Surface::global_surface_intersect`] a plane with
//!   a face uses the face tolerance its B-rep cached on the surface
//!   ([`Surface::owner_zone_tol_3d`]), and returns [`SolidError::Unported`] there
//!   without it (`SmFace::GetTolerance`, unit `topology.face_p2`).
//! - **NURB.** `IntersectWithPlane`'s parallel case tests whether both planes hold a
//!   NURB (`m_pNurb`), as upstream. The port's read-only queries (e.g.
//!   `natural_uv_domain`, the boxes) make a missing NURB and keep it on the plane as
//!   upstream does through a `const_cast` (see the `surface::plane::p1` deviations),
//!   so a plane reaches this test with a NURB exactly when upstream's would.
//! - **Statuses.** Where upstream ignores a status and would go on with stale or
//!   uninitialised values (curve evaluations and copies in `TrimCurveToPlaneDomain`,
//!   the test-point evaluation of `IsNurbSurfacePlane`), the port propagates the error.
//!   A `GlobalCurveIntersect` failure in `TrimCurveToPlaneDomain` (status ignored)
//!   contributes no solutions. `IsNurbSurfacePlane` returns a status through its
//!   `SmBoolean` (`SER`): upstream's "`TRUE` without plane" is an `Err` here.
//!   `SmMatrix::SolveLinearSystem`'s near-singular warning, which upstream returns
//!   through `SER` as `SM_ERR_WARNING`, is returned with the (empty) result as
//!   [`PlaneIntersectWarning::NearlySingular`], not as an error. `GlobalSurfaceIntersect`
//!   stops on it as upstream's `SER` does ([`stop_on_warning`]: a surface failure whose
//!   comparison status is `SM_ERR_WARNING`).
//! - **Upstream fix WR-652.** A recognised plane's origin is placed using its final
//!   orthogonal axes; SMLib places it along the Y axis before that axis is made
//!   perpendicular.
//! - **Recognisers** after the plane in `GlobalSurfaceIntersect`: the surface of
//!   revolution's and the cone's (`SmCone::IntersectWithPlane`, also for a cylinder)
//!   special cases run; the sphere and extrusion need surface kinds not in
//!   [`SurfaceKind`] yet. Against a surface of revolution, a plane
//!   with a face returns [`SolidError::Unported`] (`SmFace::GetTolerance`) even where
//!   the special case would not reach the plane's box. The general
//!   `SmSurface::GlobalSurfaceIntersect` runs `SmSurfaceIntersector::DoIntersection`
//!   (`intersect.surface_intersector_p5`), which returns its unported callees'
//!   [`SolidError::Unported`].

use crate::curve::curve::p8::CurveIntersectOptions;
use crate::curve::curve::{Curve, CurveKind};
use crate::curve::ellipse::p2::foot_angle;
use crate::curve::ellipse::{Ellipse, EllipseOptions};
use crate::curve::line::{BoundedLineOptions, Line};
use crate::error::surface::SurfaceFailure;
use crate::error::{ignore_status, ignored, Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::certified::{self, next_up};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::geom_utility::p2::{line_coplanar_ellipse_intersect, CoplanarEllipse};
use crate::geom::global_solver::{GlobalSolve, GlobalSolver, SolverOperation};
use crate::geom::matrix::Matrix;
use crate::geom::pseudo_box::PseudoBox;
use crate::geom::solution_array::{
    ObjectKind, Solution, SolutionArray, SolutionObject, SolutionType, SortKey,
};
use crate::geom::tol::{are_same, is_zero, is_zero_to_tol, within_contact_tol, ZONE_TOL_3D};
use crate::geom::vector2d::{Point2, Vec2};
use crate::geom::vector3d::{sqrt, Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{max2, min2, EFF_ZERO, EFF_ZERO_PARAM, EFF_ZERO_SQ, EFF_ZERO_SQRT, PI};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::p2::EditNotify;
use crate::nurbs::b_spline_surface::{BSplineSurface, BoundingBoxRequest};
use crate::nurbs::knots::Side;
use crate::surface::surf_of_revolution::SurfOfRevolution;
use crate::surface::surface::p1::{evaluate_1st_derivatives, SurfaceIntersectContext};
use crate::surface::surface::p2::{
    base_global_surface_intersect_into, SurfaceIntersection, TsectCurveType,
};
use crate::surface::surface::p7::base_evaluate_normal;
use crate::surface::surface::plane_crossings::{crossings_left_out, dips_between};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::database_io::{DatabaseReader, DatabaseWriter, FileType, InputStream};

use super::p1::{is_grazing_intersection, Plane};

const OP_PP: &str = "surface::plane::p2::Plane::intersect_with_plane";
const OP_NURB: &str = "surface::plane::p2::Plane::is_nurb_surface_plane";
const OP_XFORM: &str = "surface::plane::p2::Plane::transform";
const OP_TRIM: &str = "surface::plane::p2::Plane::trim_with_domain";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ClipPurpose {
    Trim,
    /// Not upstream (#15049): [`ClipPurpose::Trim`] that takes a point at which the curve
    /// is inside the domain on both sides for no crossing (`trim_curve_to_plane_domain_joined`).
    TrimJoined,
    Section,
}

impl ClipPurpose {
    fn handle_status<T>(self, result: Result<T>) -> Result<Option<T>> {
        match self {
            Self::Trim | Self::TrimJoined => ignored(result),
            Self::Section => result.map(Some),
        }
    }
}

pub(super) struct PlaneClip {
    pub curves: Vec<Curve>,
    /// All boundary hits were isolated crossings inside the curve and side intervals.
    pub proper_crossings: bool,
}

/// A warning [`Plane::intersect_with_plane`] returns with its result. It is not a
/// failure of the intersection: the caller decides whether to stop on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PlaneIntersectWarning {
    /// The linear system for the start point of the planes' line is nearly singular (a
    /// pivot below `SM_EFF_ZERO`), so the line is not built: the result holds no curve.
    /// Upstream returns `SM_ERR_WARNING` here.
    NearlySingular,
}

impl PlaneIntersectWarning {
    /// The error of a caller that stops on this warning, as upstream's callers stop on
    /// the `SM_ERR_WARNING` status (`SER`): a failure of the plane/plane intersection
    /// whose comparison status ([`SolidError::sm_status`]) is `SM_ERR_WARNING`.
    #[must_use]
    pub fn into_error(self) -> SolidError {
        match self {
            Self::NearlySingular => {
                SolidError::surface(OP_PP, SurfaceFailure::PlanesLineNearlySingular)
            }
        }
    }
}

/// A [`Plane::intersect_with_plane`] result as a caller that stops on its warning takes
/// it (upstream's `SER(IntersectWithPlane(...))`): the result without the warning, or the
/// warning's error ([`PlaneIntersectWarning::into_error`]).
///
/// # Errors
///
/// The warning's error, when there is a warning.
pub fn stop_on_warning(
    (needs_more, intersection, warning): (bool, SurfaceIntersection, Option<PlaneIntersectWarning>),
) -> Result<(bool, SurfaceIntersection)> {
    match warning {
        Some(w) => Err(w.into_error()),
        None => Ok((needs_more, intersection)),
    }
}

/// A curve handle of `TrimCurveToPlaneDomain`'s intersections: an id (`0` the curve,
/// `1..=4` the boundary lines, `10 +` those for their analytic replacements) and the
/// curve's natural interval (what upstream reads through the curve pointer). Distinct
/// curves have distinct handles, as upstream's pointers.
#[derive(Debug, Clone, Copy, PartialEq)]
struct CurveHandle(u8, Extent1d);

impl SolutionObject for CurveHandle {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Curve
    }

    fn natural_interval(&self) -> Option<Extent1d> {
        Some(self.1)
    }
}

/// Whether a plane has a face (`SmSurface::GetFace`), and that face's tolerance as its
/// B-rep cached it on the [`Surface`] ([`Surface::owner_zone_tol_3d`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PlaneOwner {
    /// No face: the boxes expand by `SM_ZONE_TOL_3D`.
    NoFace,
    /// A face, with its cached tolerance (`None`: a bare face handle).
    Face(Option<f64>),
}

impl PlaneOwner {
    /// The owner state of a plane held by `surface`.
    ///
    /// # Errors
    ///
    /// Those of [`Surface::face`].
    pub(crate) fn of(surface: &Surface) -> Result<Self> {
        Ok(if surface.face()?.is_some() {
            Self::Face(surface.owner_zone_tol_3d())
        } else {
            Self::NoFace
        })
    }
}

impl PlaneOwner {
    /// The `expand_tolerance` of a box request on the plane's B-spline part: its face's
    /// tolerance, `None` (the ownerless `SM_ZONE_TOL_3D`) without face.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] (`SmFace::GetTolerance`) for a bare face handle.
    pub(crate) fn expand_tolerance(self) -> Result<Option<f64>> {
        match self {
            Self::NoFace => Ok(None),
            Self::Face(_) => zone_tolerance(self).map(Some),
        }
    }
}

/// The tolerance of a plane's face (`GetFace()->GetTolerance()`, when the plane has a
/// face), else `SM_ZONE_TOL_3D` (the `bExpandPosBoxesByZoneTol3d` expansion of
/// `CalculateBoundingBox`).
fn zone_tolerance(owner: PlaneOwner) -> Result<f64> {
    match owner {
        PlaneOwner::NoFace => Ok(ZONE_TOL_3D),
        PlaneOwner::Face(Some(tol)) => Ok(tol),
        // UNPORTED(topology.face_p2): SmFace::GetTolerance (a bare face handle without
        // the tolerance its B-rep caches on the surface)
        // Proof (unreachable): a B-rep face's surface carries the face tolerance
        // (Brep::sync_face_surface_tolerance invariant, see Surface::face_zone_tol_3d); 0
        // hits in the green difftest sweep.
        PlaneOwner::Face(None) => Err(SolidError::unported(
            "SmFace::GetTolerance",
            "topology.face_p2",
        )),
    }
}

/// Not upstream (#33610): whether a graze `point` of a clipped curve already lies on the
/// clip's output, within `tol`: on a touch made before, or on an end of a kept stretch (a
/// side tangent where the curve crosses into the domain). A point curve must not lie on
/// another curve, so no touch is made there.
fn graze_lies_on_output(point: Point3, touches: &[Point3], kept_ends: &[Point3], tol: f64) -> bool {
    touches
        .iter()
        .chain(kept_ends)
        .any(|q| q.distance(point) <= tol)
}

/// The part of an ellipse [`Plane::runs_inside_between_corners`] reads: its centre, its two half
/// axes and their lengths.
struct CornerEllipse {
    center: Point3,
    x: Vec3,
    y: Vec3,
    radii: [f64; 2],
}

impl Plane {
    // ---- new surfaces -----------------------------------------------------------------

    /// A copy of the plane moved by `signed_offset_distance` along its normal
    /// (`CreateOffsetSurface`; a negative distance moves against the normal).
    ///
    /// # Errors
    ///
    /// Those of [`Plane::transform`].
    pub fn create_offset_surface(&self, k: &Kernel, signed_offset_distance: f64) -> Result<Self> {
        // construct plane copy
        let mut off_plane = self.copy();

        // translate the plane copy
        let mut trans = Axis2Placement::IDENTITY;
        let mv = self.position.z_axis() * signed_offset_distance;
        trans.translate(mv);
        off_plane.transform(k, &trans, None)?;

        // set output
        Ok(off_plane)
    }

    /// Translate the plane and its form without re-fitting its analytic axes.
    ///
    /// An exact-mating operation needs the same parameter directions before
    /// and after movement. Transforming the spline and re-recognising a plane
    /// can change those directions by rounding even for a pure translation.
    ///
    /// # Errors
    /// A non-finite displacement or a failure to make or translate the spline form.
    pub fn offset_preserving_frame(&self, distance: f64) -> Result<Self> {
        let movement = self.position.z_axis() * distance;
        if ![movement.x, movement.y, movement.z]
            .into_iter()
            .all(f64::is_finite)
        {
            return Err(SolidError::surface(
                "plane::offset_preserving_frame",
                SurfaceFailure::PlaneOffsetDisplacementNotFinite,
            ));
        }
        let mut transform = Axis2Placement::IDENTITY;
        transform.translate(movement);
        let mut offset = self.copy();
        if transform.is_identity(EFF_ZERO) {
            return Ok(offset);
        }
        offset.base_with_nurb()?;
        offset
            .base
            .transform_notifying(&transform, None, &mut |_| Ok(()))?;
        offset.position.translate(movement);
        Ok(offset)
    }

    // ---- edits ------------------------------------------------------------------------

    /// Scales about the origin (optional, isotropic only) then rotates and moves the
    /// plane (`Transform`): the NURB is transformed, then the analytic data is rebuilt
    /// from it with [`Plane::is_nurb_surface_plane`] (tolerance scales 1, 10, 100,
    /// 1000). The identity frame with no or unit scale changes nothing.
    ///
    /// # Errors
    ///
    /// Those of [`BSplineSurface::transform`]; `SM_ERR` for a non-isotropic scale (the
    /// NURB is already transformed, as upstream) or when the transformed NURB is not
    /// recognised as a plane; those of [`Plane::is_nurb_surface_plane`].
    pub fn transform(
        &mut self,
        k: &Kernel,
        rotate_n_move: &Axis2Placement,
        scale: Option<Vec3>,
    ) -> Result<()> {
        self.transform_notifying(k, rotate_n_move, scale, &mut |_| Ok(()))
    }

    /// [`Plane::transform`] with the edit notifications of its NURB transform
    /// ([`BSplineSurface::transform_notifying`]) sent through `notify`.
    ///
    /// # Errors
    ///
    /// Those of [`Plane::transform`] and of `notify`.
    pub(crate) fn transform_notifying(
        &mut self,
        k: &Kernel,
        rotate_n_move: &Axis2Placement,
        scale: Option<Vec3>,
        notify: &mut EditNotify<'_>,
    ) -> Result<()> {
        let identity_scale = Vec3::new(1.0, 1.0, 1.0);

        // no work - identity transform
        if rotate_n_move.is_identity(EFF_ZERO) && scale.is_none_or(|s| s.approx_eq(identity_scale))
        {
            return Ok(());
        }

        // apply m_pNurb (SmBSplineSurface::Transform makes a missing NURB)
        self.ensure_nurb();
        self.base
            .transform_notifying(rotate_n_move, scale, notify)?;

        // when scaling
        if let Some(s) = scale {
            if !(s.x == 1.0 && s.y == 1.0 && s.z == 1.0) {
                // scaling must be isotropic
                if !are_same(s.x, s.y) || !are_same(s.x, s.z) {
                    return Err(SolidError::surface(
                        OP_XFORM,
                        SurfaceFailure::ScaleNotUniform,
                    ));
                }
                // a zero scale collapses the plane to a point, a non-finite one leaves no
                // net: the caller's scale, not a plane the transform lost
                if s.x == 0.0 || !s.x.is_finite() {
                    return Err(SolidError::surface(
                        OP_XFORM,
                        SurfaceFailure::ScaleNotUniform,
                    ));
                }
            }
        }

        // check transformed m_pNurb for planarity and gen transformed Plane parameters
        let Some(nurb) = self.base.gw_nurb() else {
            return Err(Failure::new(
                OP_XFORM,
                SurfaceFailure::Defect {
                    why: "the plane's NURB is missing after the B-spline transform above \
                          succeeded, which fails without a NURB",
                },
            )
            .with_status(SM_ERR_NULL_POINTER)
            .into_error());
        };
        let bss = BSplineSurface::from_nurb(nurb.clone(), true);
        let mut plane = None;
        for tol_scale in [1.0, 10.0, 100.0, 1000.0] {
            plane = Self::is_nurb_surface_plane(k, &bss, tol_scale)?;
            if plane.is_some() {
                break;
            }
        }
        // The test evaluates the tangents (the evaluation refuses them below the surface's
        // derivative limit), measures them and their cross product (the normal) only above
        // the kernel's zero squared, and a square that overflows has no angle: a scale that
        // takes them there leaves a plane the test cannot see, which is the scale's, not the
        // kernel's.
        if plane.is_none() {
            let at = bss.natural_uv_domain().evaluate(0.0, 0.0);
            let unmeasurable = Failure::new(OP_XFORM, SurfaceFailure::PlaneTangentUnmeasurable);
            match evaluate_1st_derivatives(k, &bss, at, Side::Left, Side::Left) {
                Ok((_, du, dv)) => {
                    if [du, dv, du.cross(dv)].iter().any(|d| {
                        let length_squared = d.length_squared();
                        !(length_squared > EFF_ZERO_SQ && length_squared.is_finite())
                    }) {
                        return Err(unmeasurable.into_error());
                    }
                }
                // main swallowed the evaluation's error and failed with `SM_ERR`: only an
                // unported call, a cancellation or a missing preparation goes out as itself
                Err(
                    e @ (SolidError::Unported { .. }
                    | SolidError::Cancelled { .. }
                    | SolidError::OutOfFuel { .. }
                    | SolidError::PreparationRequired { .. }),
                ) => return Err(e),
                Err(e) => return Err(unmeasurable.caused_by(e).into_error()),
            }
        }
        // Something wrong here if scaling a plane does not produce a plane.
        let plane = plane.ok_or_else(|| {
            SolidError::surface(
                OP_XFORM,
                SurfaceFailure::Defect {
                    why: "the plane's bilinear NURB, moved rigidly and scaled uniformly by a \
                          finite, non-zero factor, with tangents the test measures (all \
                          checked above), no longer tests as a plane at 1000 times the \
                          tolerance, though such a transform keeps every net planar",
                },
            )
        })?;

        // save the transformed plane parameters
        self.position = plane.position;
        self.anal_uv_domain = plane.anal_uv_domain;
        self.uv_scale = plane.uv_scale;
        Ok(())
    }

    /// Trims the plane to `trim_domain`, which must lie in the natural domain within
    /// `SM_EFF_ZERO_PARAM` (`TrimWithDomain`): the analytic domain becomes `trim_domain`
    /// and the NURB is rebuilt ([`Plane::adjust_step_uv_domain`]), unless the natural
    /// domain already lies in `trim_domain`.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when `trim_domain` is not inside the natural domain; those of
    /// [`Plane::adjust_step_uv_domain`].
    pub fn trim_with_domain(&mut self, trim_domain: &Extent2d) -> Result<()> {
        // (Notify(SM_NO_PRE_EDIT) only drops caches)
        // GetNaturalUVDomain makes a missing NURB in place
        self.ensure_nurb();
        let natural_domain = self.base.natural_uv_domain();

        // Make sure trim domain in inside of natural domain
        if !trim_domain.is_contained_by(&natural_domain, EFF_ZERO_PARAM) {
            return Err(SolidError::surface(
                OP_TRIM,
                SurfaceFailure::TrimDomainOutside,
            ));
        }

        // See if no trimming necessary - just return
        if natural_domain.is_contained_by(trim_domain, EFF_ZERO_PARAM) {
            return Ok(());
        }

        self.adjust_step_uv_domain(trim_domain)
    }

    // ---- database ---------------------------------------------------------------------

    /// Reads a plane written by `WriteToDB` (`ReadFromDB`): origin, X axis, Y axis
    /// (set with `SetCanonical`, status ignored), the analytic domain corners and the
    /// scales (one group per line in ASCII files), then the B-spline part
    /// (`SmBSplineSurface::ReadFromDB`). Unreadable ASCII values keep their defaults.
    ///
    /// # Errors
    ///
    /// Those of the binary reads and of [`BSplineSurface::read_from_db`].
    pub fn read_from_db(db: &mut DatabaseReader, version: u64) -> Result<Self> {
        // locals
        let mut orig = Vec3::UNDEF;
        let mut x = Vec3::UNDEF;
        let mut y = Vec3::UNDEF;
        let mut anal_min = Point2::UNDEF;
        let mut anal_max = Point2::UNDEF;
        let mut uv_scale = Vec2::UNDEF;

        if db.file_type() == FileType::Ascii {
            for v in [&mut orig, &mut x, &mut y] {
                if let Some(s) = db.in_stream_mut() {
                    for c in [&mut v.x, &mut v.y, &mut v.z] {
                        if let Some(d) = s.extract_double() {
                            *c = d;
                        }
                    }
                }
                db.go_to_next_line();
            }
            if let Some(s) = db.in_stream_mut() {
                for c in [
                    &mut anal_min.x,
                    &mut anal_min.y,
                    &mut anal_max.x,
                    &mut anal_max.y,
                ] {
                    if let Some(d) = s.extract_double() {
                        *c = d;
                    }
                }
            }
            db.go_to_next_line();
            if let Some(s) = db.in_stream_mut() {
                for c in [&mut uv_scale.x, &mut uv_scale.y] {
                    if let Some(d) = InputStream::extract_double(s) {
                        *c = d;
                    }
                }
            }
            db.go_to_next_line();
        } else {
            orig.x = db.read_double()?;
            orig.y = db.read_double()?;
            orig.z = db.read_double()?;

            x.x = db.read_double()?;
            x.y = db.read_double()?;
            x.z = db.read_double()?;

            y.x = db.read_double()?;
            y.y = db.read_double()?;
            y.z = db.read_double()?;

            anal_min.x = db.read_double()?;
            anal_min.y = db.read_double()?;

            anal_max.x = db.read_double()?;
            anal_max.y = db.read_double()?;

            uv_scale.x = db.read_double()?;
            uv_scale.y = db.read_double()?;
        }

        // load the plane (statuses ignored)
        let mut position = Axis2Placement::IDENTITY;
        let _ = position.set_canonical(orig, x, y);
        let mut anal_uv_domain = Extent2d::new();
        let _ = anal_uv_domain.set_min_max(anal_min, anal_max);

        // read the parent object
        let base = BSplineSurface::read_from_db(db, version)?;

        Ok(Self {
            base,
            position,
            anal_uv_domain,
            uv_scale,
        })
    }

    /// `WriteToDB`: writes the placement origin and axes, the analytic UV domain
    /// corners and the UV scales, then the B-spline surface part with its NURB (made
    /// on a copy when missing, as the virtual `GetOrCreateGwNurbPointer` makes it).
    ///
    /// # Errors
    ///
    /// Those of [`Plane::base_with_nurb`] (upstream ignores the B-spline part's
    /// status, which cannot fail once the NURB exists).
    pub fn write_to_db(&self, db: &mut DatabaseWriter, version: u64) -> Result<()> {
        let o = self.position.origin();
        let x = self.position.x_axis();
        let y = self.position.y_axis();
        let (lo, hi) = (self.anal_uv_domain.min(), self.anal_uv_domain.max());
        let scale = self.uv_scale;
        if db.file_type() == FileType::Ascii {
            db.out_reals(&[o.x, o.y, o.z]);
            db.out_str(" SmPlane Placement Origin \n");
            db.out_reals(&[x.x, x.y, x.z]);
            db.out_str(" SmPlane Placement X Axis \n");
            db.out_reals(&[y.x, y.y, y.z]);
            db.out_str(" SmPlane Placement Y Axis \n");
            db.out_reals(&[lo.x, lo.y, hi.x, hi.y]);
            db.out_str(" SmPlane AnalUVDomain \n");
            db.out_reals(&[scale.x, scale.y]);
            db.out_str(" SmPlane UV Scale \n");
        } else {
            db.write_doubles(&[o.x, o.y, o.z, x.x, x.y, x.z, y.x, y.y, y.z]);
            db.write_doubles(&[lo.x, lo.y, hi.x, hi.y, scale.x, scale.y]);
        }
        self.base_with_nurb()?.write_to_db(db, version)
    }

    // ---- recognition ------------------------------------------------------------------

    /// The plane with the parameterisation of `test` when `test` is one
    /// (`IsNurbSurfacePlane`): the first derivatives at the natural domain corners
    /// `(1, 1)` and `(0, 0)` are perpendicular and their normals parallel to the normal
    /// near the centre (angle tolerance `tolerance_scale * 1e-4` degrees), and ten test
    /// points lie within `SM_EFF_ZERO_SQRT * (1 + |origin|)` of the plane built from
    /// the `(0, 0)` derivatives. The plane is re-parameterised to the natural domain
    /// of `test` (which makes its NURB). `None` when `test` is not a plane. The origin
    /// is placed along the final, perpendicular axes (WR-652), so a small adjustment of
    /// the Y axis is not magnified across a distant UV minimum.
    ///
    /// # Errors
    ///
    /// Upstream's `SER` statuses (returned as a `TRUE` result without plane): a
    /// failing test-point evaluation, a degenerate Y axis; [`SolidError::Unported`]
    /// from the evaluations.
    pub fn is_nurb_surface_plane(
        k: &Kernel,
        test: &BSplineSurface,
        tolerance_scale: f64,
    ) -> Result<Option<Self>> {
        // (HIGHER_ORDER_USE_ANALYTICS: no degree or control point limit)

        // surface locals
        let uv_domain = test.natural_uv_domain();
        let mut origin = Vec3::UNDEF;
        let mut x_axis = Vec3::UNDEF;
        let mut y_axis = Vec3::UNDEF;

        // get surface throughPoint, tangents, and normal at natural domain upper corner
        // (SE: a failed evaluation keeps the previous values)
        if let Some((p, du, dv)) = ignored(evaluate_1st_derivatives(
            k,
            test,
            uv_domain.evaluate(1.0, 1.0),
            Side::Left,
            Side::Left,
        ))? {
            (origin, x_axis, y_axis) = (p, du, dv);
        }
        let mut normal_at_max = x_axis.cross(y_axis);

        // pick angle tolerance
        let angle_tol = tolerance_scale * 0.0001; // 1/10000 of a degree

        // not a plane - UTangent not perpendicular to VTangent
        if !x_axis.is_perpendicular_to(y_axis, angle_tol) {
            return Ok(None);
        }

        // pick spatial tolerances
        let tol = EFF_ZERO_SQRT * (1.0 + origin.max_dimension());
        let tol_sq = tol * tol;

        // get surface throughPoint, tangents, and normal at natural domain lower corner
        if let Some((p, du, dv)) = ignored(evaluate_1st_derivatives(
            k,
            test,
            uv_domain.evaluate(0.0, 0.0),
            Side::Left,
            Side::Left,
        ))? {
            (origin, x_axis, y_axis) = (p, du, dv);
        }
        let normal_at_origin = x_axis.cross(y_axis);

        // not a plane - UTangent not perpendicular to VTangent
        if !x_axis.is_perpendicular_to(y_axis, angle_tol) {
            return Ok(None);
        }

        // not a plane - origin and max normal vectors not parallel
        if !normal_at_origin.is_parallel_to(normal_at_max, angle_tol) {
            return Ok(None);
        }

        // get normal near domain center (SE)
        if let Some(n) = ignored(base_evaluate_normal(
            k,
            test,
            uv_domain.evaluate(0.45, 0.56),
            Side::Left,
            Side::Left,
        ))? {
            normal_at_max = n;
        }

        // not a plane - center and origin normal vectors not parallel
        if !normal_at_origin.is_parallel_to(normal_at_max, angle_tol) {
            return Ok(None);
        }

        // set up plane origin and X/Y axis (Unitize statuses ignored)
        let uv_scale = Vec2::new(x_axis.length(), y_axis.length());
        let x_axis = x_axis.unitize_or_z();
        let mut y_axis = y_axis.unitize_or_z();

        // Force XAxis and YAxis to be nicely perpendicular
        if x_axis.dot(y_axis).abs() > EFF_ZERO {
            y_axis = x_axis.cross(y_axis).cross(x_axis);
            y_axis = y_axis.unitize().map_err(|e| {
                Failure::new(OP_NURB, SurfaceFailure::NurbAxesParallel)
                    .caused_by(e)
                    .into_error()
            })?;
        }

        // Move the origin to correspond to the zero [u=0, v=0] parameter, along the
        // final axes (WR-652: upstream used the Y axis before it was made perpendicular,
        // so a domain far from v = 0 magnified the turn).
        let new_origin = origin
            - uv_domain.min().x * x_axis * uv_scale.x
            - uv_domain.min().y * y_axis * uv_scale.y;

        // construct temporary new plane (m_pNurb == NULL)
        let mut plane = Self::new(new_origin, x_axis, y_axis, uv_scale, &uv_domain);

        // Now test about 10 points along surface just to make sure.
        let uvs = [
            uv_domain.evaluate(0.3, 0.4),
            uv_domain.evaluate(0.2, 0.1),
            uv_domain.evaluate(0.6, 0.4),
            uv_domain.evaluate(0.7, 0.7),
            uv_domain.evaluate(0.8, 0.9),
            uv_domain.evaluate(0.4, 0.6),
            uv_domain.evaluate(0.9, 0.2),
            uv_domain.evaluate(0.6, 0.1),
            uv_domain.evaluate(0.1, 0.8),
            uv_domain.evaluate(1.0, 0.0),
        ];
        for uv in uvs {
            // when any point is not a plane - return not a plane
            let orig_pnt = test.evaluate_point(uv)?;
            let plane_pnt = plane.evaluate_point(uv);
            if orig_pnt.distance_squared(plane_pnt) > tol_sq {
                return Ok(None);
            }
        }

        // reparameterize the NURB so that AnalyticSurface->NurbDomain ==
        // InputSurface->NurbDomain (status ignored)
        ignore_status(plane.reparameterize(&test.natural_uv_domain()))?;

        // (Notify(SM_NO_COPY) copies the test surface's attributes: not modelled)
        Ok(Some(plane))
    }

    // ---- intersections ----------------------------------------------------------------

    /// The axis aligned and pseudo boxes of the plane (`CalculateBoundingBox(domain,
    /// &box, &pbox)`, the inherited `SmBSplineSurface` override with its default
    /// zone-tolerance expansion).
    pub(crate) fn bounding_boxes(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        owner: PlaneOwner,
    ) -> Result<(Extent3d, PseudoBox)> {
        let req = BoundingBoxRequest {
            normal: true,
            pseudo: true,
            expand_by_zone_tol: false,
            ..BoundingBoxRequest::default()
        };
        let b = self
            .base_with_nurb()?
            .calculate_bounding_box(k, uv_domain, &req)?;
        let (Some(mut bbox), Some(mut pbox)) = (b.normal, b.pseudo) else {
            return Err(Failure::new(
                OP_PP,
                SurfaceFailure::Defect {
                    why: "the B-spline bounding box routine, asked for the normal and pseudo \
                          boxes, returned without one, though it returns every box it is asked \
                          for",
                },
            )
            .with_status(SM_ERR_NULL_POINTER)
            .into_error());
        };
        // When asked, expand the normal and pseudo boxes by the zone tolerance
        bbox.expand_absolute(zone_tolerance(owner)?);
        pbox.expand_absolute(zone_tolerance(owner)?);
        Ok((bbox, pbox))
    }

    /// The intersection line of this plane over `uv_domain` with `other` over
    /// `other_uv_domain` (`IntersectWithPlane`), and whether the general intersector
    /// is still needed. Not parallel planes: one infinite line when neither plane is
    /// bounded, else the segment inside both domains (a degenerate curve,
    /// [`TsectCurveType::Touching`], when shorter than the tolerance), crossing, with
    /// no UV curves and deviation `0`. Parallel planes give nothing; coincident ones
    /// (both with NURB, boxes overlapping, within the tolerance) need the general
    /// intersector. The tolerance is `approx_tol_3d`, else `SM_EFF_ZERO_SQRT * (1 +`
    /// the domain mid-point sizes `)`. Both planes are taken as without owner (see the
    /// module docs).
    ///
    /// The third value is a warning, not a failure: [`PlaneIntersectWarning::NearlySingular`]
    /// when the linear solve for the line's start point is nearly singular, with no curve
    /// and no further intersection needed (upstream returns `SM_ERR_WARNING` there). A
    /// caller that stops on it, as upstream's `SER` callers do, passes the result through
    /// [`stop_on_warning`].
    ///
    /// # Errors
    ///
    /// Those of the boxes and of the linear solve; those of
    /// [`BSplineCurve::create_degenerate_curve`].
    pub fn intersect_with_plane(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        other: &Self,
        other_uv_domain: &Extent2d,
        approx_tol_3d: Option<f64>,
    ) -> Result<(bool, SurfaceIntersection, Option<PlaneIntersectWarning>)> {
        self.intersect_with_plane_owned(
            k,
            uv_domain,
            other,
            other_uv_domain,
            approx_tol_3d,
            [PlaneOwner::NoFace, PlaneOwner::NoFace],
        )
    }

    /// [`Plane::intersect_with_plane`] with the planes' owners (for the zone
    /// tolerance).
    #[allow(clippy::too_many_lines)] // one upstream function
    pub(crate) fn intersect_with_plane_owned(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        other: &Self,
        other_uv_domain: &Extent2d,
        approx_tol_3d: Option<f64>,
        owners: [PlaneOwner; 2],
    ) -> Result<(bool, SurfaceIntersection, Option<PlaneIntersectWarning>)> {
        // init output
        let mut out = SurfaceIntersection::default();

        // no work - looking for self-intersections; planes have no self-intersections
        if core::ptr::eq(self, other) {
            return Ok((false, out, None));
        }

        // locals
        let this_bounded = self.is_bounded();
        let other_bounded = other.is_bounded();

        // get thisPlane midPoint and normal
        let origin_this = self.evaluate_point_fast(uv_domain.evaluate(0.5, 0.5));
        let normal_this = self.position.z_axis();

        // get otherPlane midPoint and normal
        let origin_other = other.evaluate_point_fast(other_uv_domain.evaluate(0.5, 0.5));
        let normal_other = other.position.z_axis();

        // set tol proportional to midPoint size or as given
        let tol = approx_tol_3d.unwrap_or_else(|| {
            EFF_ZERO_SQRT * (1.0 + origin_this.max_dimension() + origin_other.max_dimension())
        });

        // intersection line direction = CrossProduct(PlaneNormal1, PlaneNormal2)
        let line_dir = normal_this.cross(normal_other);

        // when planes are parallel or coincident
        let ang_tol_sq = 1.0e-16; // Cross product length is sine, which is same as angle for small angles.
        let len_sq = line_dir.length_squared();
        if len_sq < ang_tol_sq {
            // Planes are parallel.
            if self.base.gw_nurb().is_none() || other.base.gw_nurb().is_none() {
                return Ok((false, out, None));
            }

            // get plane1 and plane2 bounding and pseudo boxes
            let (bbox1, pbox1) = self.bounding_boxes(k, uv_domain, owners[0])?;
            let (bbox2, pbox2) = other.bounding_boxes(k, other_uv_domain, owners[1])?;

            // no work - when bounding or pseudo boxes are disjoint
            if bbox1.are_disjoint(&bbox2, 0.0) || pbox1.are_disjoint(&pbox2, None) {
                return Ok((false, out, None));
            }

            // let sPnt2 = plane2 midPoint projected to plane1
            let uv_found = self.project_point_to_uv_domain(origin_other);
            let pnt2 = self.evaluate_point_fast(uv_found);

            // no work - planes are parallel not coincident
            let dist = origin_other.distance(pnt2);
            if dist > tol {
                return Ok((false, out, None));
            }

            // more work needed - planes are coincident
            return Ok((true, out, None));
        }

        // Arrive here when planes are not parallel.

        // unitize lineDir and set OriginCross = avg(midPoint1, midPoint2)
        // (its squared length is at least 1e-16 past the parallel test above, so the unit
        // vector exists)
        let line_dir = line_dir.unitize_or_z();
        let origin_cross = if this_bounded && !other_bounded {
            origin_this
        } else if !this_bounded && other_bounded {
            origin_other
        } else {
            (origin_this + origin_other) / 2.0
        };

        // build A of Ax=b matrix problem
        let mut mat = Matrix::new(3, 3);
        for i in 0..3 {
            mat.set_at(0, i, normal_this.component(i))?;
            mat.set_at(1, i, normal_other.component(i))?;
            mat.set_at(2, i, line_dir.component(i))?;
        }

        // build b of Ax=b matrix problem
        let rhs = [
            normal_this.dot(origin_this),
            normal_other.dot(origin_other),
            line_dir.dot(origin_cross),
        ];

        // let sStartPt = solution x in Ax=b
        let sol = mat.solve_linear_system(&rhs)?;
        if sol.near_singular {
            // (SER: upstream returns the solve's SM_ERR_WARNING at once, with no curve)
            return Ok((false, out, Some(PlaneIntersectWarning::NearlySingular)));
        }
        let [x0, x1, x2] = <[f64; 3]>::try_from(sol.x.as_slice())
            .map_err(|_| SolidError::invalid_input(OP_PP, "linear solution size"))?;
        let start_pt = Point3::new(x0, x1, x2);

        // when both planes aren't bounded - output infinite line
        if !this_bounded && !other_bounded {
            // Create an 'infinite' line
            let line = Line::infinite(start_pt, line_dir, 3, false);
            out.curves_3d.push(Curve::from(line));
            out.surface1_uv_curves.push(None);
            out.surface2_uv_curves.push(None);
            out.curve_types.push(TsectCurveType::Crossing);
            out.deviations.push(0.0);
            return Ok((false, out, None));
        }

        // Create a bounded line

        // get bounding and pseudo boxes for both planes
        let mut dist = 0.0;
        let mut bbox1 = Extent3d::new();
        let mut bbox2 = Extent3d::new();
        let mut pbox1 = PseudoBox::new();
        let mut pbox2 = PseudoBox::new();

        // get size of bounded ThisPlane
        if this_bounded {
            (bbox1, pbox1) = self.bounding_boxes(k, uv_domain, owners[0])?;
            let radius1 = bbox1.sphere_bound().radius;
            bbox1.expand_absolute(tol / 2.0);
            pbox1.expand_absolute(tol / 2.0);
            dist += 2.0 * radius1;
        }

        // get size of bounded OtherPlane
        if other_bounded {
            (bbox2, pbox2) = other.bounding_boxes(k, other_uv_domain, owners[1])?;
            let radius2 = bbox2.sphere_bound().radius;
            bbox2.expand_absolute(tol / 2.0);
            pbox2.expand_absolute(tol / 2.0);
            dist += 2.0 * radius2;
        }

        // no work - bounding boxes are disjoint
        if (this_bounded && other_bounded)
            && (bbox1.are_disjoint(&bbox2, 0.0) || pbox1.are_disjoint(&pbox2, None))
        {
            return Ok((false, out, None));
        }

        // Init the line length to be longer than both bounding boxes
        let mut seg_start = start_pt - dist * line_dir;
        let mut seg_end = start_pt + dist * line_dir;

        // Trim line to Plane boundaries (no trimming infinite planes)
        let mut this_found = true;
        let mut other_found = true;
        if this_bounded {
            match self.trim_plane_line_to_plane_domain(uv_domain, seg_start, seg_end, tol) {
                Some((s, e)) => (seg_start, seg_end) = (s, e),
                None => this_found = false,
            }
        }
        if other_bounded {
            match other.trim_plane_line_to_plane_domain(other_uv_domain, seg_start, seg_end, tol) {
                Some((s, e)) => (seg_start, seg_end) = (s, e),
                None => other_found = false,
            }
        }

        // when line segment doesn't intersect both plane domains
        if !this_found || !other_found {
            return Ok((false, out, None));
        }

        // when segment is short - return degenerate curve xsect
        let length_of_line = seg_start.distance(seg_end);
        if length_of_line < tol {
            let bsc = BSplineCurve::create_degenerate_curve(3, seg_start)?;
            out.curves_3d.push(Curve::from(bsc));
            out.surface1_uv_curves.push(None);
            out.surface2_uv_curves.push(None);
            out.curve_types.push(TsectCurveType::Touching);
            out.deviations.push(0.0);
            return Ok((false, out, None));
        }

        // create output line and set outputs
        let line = Line::bounded(
            seg_start,
            line_dir,
            &Extent1d::from_min_max(0.0, 1.0),
            &BoundedLineOptions {
                scale: length_of_line,
                ..BoundedLineOptions::default()
            },
        );
        out.curves_3d.push(Curve::from(line));
        out.surface1_uv_curves.push(None);
        out.surface2_uv_curves.push(None);
        out.curve_types.push(TsectCurveType::Crossing);
        out.deviations.push(0.0);
        Ok((false, out, None))
    }

    // ---- curves -----------------------------------------------------------------------

    /// The parts of `curve` inside the plane's `uv_domain` (`TrimCurveToPlaneDomain`):
    /// the curve is intersected with the four domain boundary lines within `tol_3d`
    /// (grazing points skipped), the intervals between the intersections are
    /// classified by dropping a point of each onto the domain, and each inside
    /// interval becomes a trimmed copy of the curve (coincident ranges are kept); two
    /// consecutive outside intervals give a degenerate curve at their common end.
    ///
    /// Not upstream (#32270): a `uv_domain` running past the plane's own is clamped into
    /// it for the classification too (upstream clamps only the boundary corners, keeping a
    /// stretch between the two), and overlapping coincident ranges (a plane narrower than
    /// `tol_3d`) give one piece. A `tol_3d` of zero or less is the scaled zero of the
    /// domain (#32305).
    ///
    /// # Errors
    ///
    /// Those of the curve evaluations, copies and degenerate curves (statuses upstream
    /// ignores); [`SolidError::Unported`] from the intersection.
    pub fn trim_curve_to_plane_domain(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        curve: &Curve,
        tol_3d: f64,
    ) -> Result<Vec<Curve>> {
        Ok(self
            .clip_curve(k, uv_domain, curve, tol_3d, ClipPurpose::Trim)?
            .curves)
    }

    /// Not upstream (#15049): [`Plane::trim_curve_to_plane_domain`] where a point at which
    /// the curve lies inside the domain on both sides is no crossing. A curve tangent to a
    /// side of the domain a hair outside it crosses that side twice, `2√(2rδ)` apart for its
    /// radius of curvature `r` and overlap δ, while it stays within δ of the side between
    /// the two (the lens of `docs/booleans.md` §6), and where the curve ends inside the lens
    /// only one crossing is left, wherever the rounding puts it: the meridian of a cut whose
    /// arc runs tangentially into its line, on a floor that line sweeps onto, was split
    /// 2.5e-4 from the cusp. The pieces on both sides of such a point classify inside the
    /// domain within `tol_3d`, as a graze does (which the trim already skips by its
    /// tangents), and are one piece.
    ///
    /// # Errors
    ///
    /// As [`Plane::trim_curve_to_plane_domain`].
    pub(crate) fn trim_curve_to_plane_domain_joined(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        curve: &Curve,
        tol_3d: f64,
    ) -> Result<Vec<Curve>> {
        Ok(self
            .clip_curve(k, uv_domain, curve, tol_3d, ClipPurpose::TrimJoined)?
            .curves)
    }

    /// Not upstream (#37415): the crossings of `curve` with the side `line` of the domain that
    /// the solve of the two left out, `hits` being its answers. A profile that starts flush with
    /// the side touches it and crosses it further on in the same span, and the solve takes one
    /// answer there ([`crate::surface::surface::plane_crossings`]): the piece before the crossing
    /// was taken with the one after it, and dropped. Each is solved for again on its own part of
    /// the curve. None where the operation takes no such crossings
    /// ([`crate::kernel::AddedCrossings`]), and for a curve that is no B-spline.
    ///
    /// # Errors
    ///
    /// Those of the curve's evaluation, and an unported or cancelled solve.
    fn side_crossings_left_out(
        &self,
        k: &Kernel,
        curve: &Curve,
        (line_id, line): (u8, &Line),
        tol_3d: f64,
        hits: &[Solution<CurveHandle>],
    ) -> Result<Vec<Solution<CurveHandle>>> {
        let readings = k.contact_readings();
        let nurb = match curve.kind() {
            CurveKind::BSpline(b) if readings.adds_further() => b.gw_nurb(),
            _ => None,
        };
        let Some(nurb) = nurb else {
            return Ok(Vec::new());
        };
        let ivl = curve.natural_interval();
        let side = Curve::from(line.clone());
        let side_ivl = side.natural_interval();
        let (start, end) = (
            side.evaluate_point(k, side_ivl.min())?,
            side.evaluate_point(k, side_ivl.max())?,
        );
        let along = end - start;
        let on_side = |p: Point3| {
            let t = (p - start).dot(along);
            let reach = tol_3d * along.length();
            t >= -reach && t <= along.dot(along) + reach
        };
        let parameters = |s: &Solution<CurveHandle>| -> Result<(f64, f64)> {
            let start = s.start.param(0)?;
            Ok(match s.solution_type {
                SolutionType::RangeOfValues => (start, s.end.param(0)?),
                _ => (start, start),
            })
        };
        let known: Vec<(f64, f64)> = hits.iter().map(parameters).collect::<Result<_>>()?;
        let plane = (start, self.position().z_axis().cross(along));
        let left_out = crossings_left_out(
            k,
            curve,
            nurb,
            &ivl,
            plane,
            tol_3d,
            on_side,
            |crossing| {
                let near = 0.5 * crossing.alone;
                known
                    .iter()
                    .any(|&(a, b)| crossing.t >= a.min(b) - near && crossing.t <= a.max(b) + near)
            },
            false,
        )?;
        let mut added = Vec::new();
        for crossing in left_out.crossings {
            if !on_side(curve.evaluate_point(k, crossing.t)?) {
                continue;
            }
            let reach = 0.25 * crossing.alone;
            let part = Extent1d::from_min_max(crossing.t - reach, crossing.t + reach);
            let again = match curve.global_curve_intersect(
                k,
                &part,
                &side,
                &side_ivl,
                tol_3d,
                &CurveIntersectOptions {
                    skip_global_coincidence_check: false,
                    handles: [
                        Some(CurveHandle(0, ivl)),
                        Some(CurveHandle(line_id, side_ivl)),
                    ],
                    analytic_handles: [
                        Some(CurveHandle(10, ivl)),
                        Some(CurveHandle(10 + line_id, side_ivl)),
                    ],
                },
            ) {
                Ok(again) => again,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                // (as the side's own solve, whose status an ordinary trim passes over)
                Err(_) => continue,
            };
            added.extend(
                again
                    .as_slice()
                    .iter()
                    .filter(|s| s.solution_type == SolutionType::SingleValue)
                    .copied(),
            );
        }
        if !added.is_empty() {
            readings.crossings().note_further();
            let dips = dips_between(k, curve, nurb, &ivl, plane, tol_3d)?;
            readings.crossings().note_dips(&dips);
        }
        Ok(added)
    }

    #[allow(clippy::too_many_lines)] // one upstream function
    pub(super) fn clip_curve(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        curve: &Curve,
        tol_3d: f64,
        purpose: ClipPurpose,
    ) -> Result<PlaneClip> {
        let section = purpose == ClipPurpose::Section;
        let mut proper_crossings = true;
        // init output
        let mut curves_3d = Vec::new();
        // Not upstream (#33610): the curve parameters of the skipped grazing solutions
        let mut grazes: Vec<f64> = Vec::new();

        // locals
        let ivl = curve.natural_interval();
        let mut solutions: SolutionArray<CurveHandle> = SolutionArray::new();

        // Not upstream (#32270): the region the boundary lines bound. `evaluate_point` clamps
        // the corners into the plane's own domain, so a `uv_domain` running past it is
        // trimmed to the requested domain clamped into the plane's own; the intervals are
        // classified against that same region below, or a stretch between the two is kept.
        let region = self.evaluation_domain().map_or(*uv_domain, |own| {
            Extent2d::from_points(
                own.clamp_point(uv_domain.min()),
                own.clamp_point(uv_domain.max()),
            )
        });
        let uv_domain = &region;

        // get Plane domain corners
        let min_x = uv_domain.min().x;
        let min_y = uv_domain.min().y;
        let max_x = uv_domain.max().x;
        let max_y = uv_domain.max().y;
        let p00 = self.evaluate_point(Point2::new(min_x, min_y));
        let p01 = self.evaluate_point(Point2::new(min_x, max_y));
        let p10 = self.evaluate_point(Point2::new(max_x, min_y));
        let p11 = self.evaluate_point(Point2::new(max_x, max_y));

        // Not upstream (#32305): no tolerance (zero or less) is the scaled zero of the
        // domain. Points the solvers compute are never exactly on both curves, so at zero
        // the boundary intersections find no crossing and the one interval left, classified
        // by its midpoint, kept a whole curve running outside the domain.
        let tol_3d = if tol_3d > 0.0 {
            tol_3d
        } else {
            let size = [p00, p01, p10, p11]
                .iter()
                .fold(0.0, |m: f64, p| max2(m, p.max_dimension()));
            EFF_ZERO * (1.0 + size)
        };

        // Sides that coincide within the model tolerance cannot distinguish a
        // crossing from a point contact. Let the surface intersector classify them.
        if section && (p00.distance(p10) <= tol_3d || p00.distance(p01) <= tol_3d) {
            return Ok(PlaneClip {
                curves: curves_3d,
                proper_crossings: false,
            });
        }

        // boundary line segments - a PlaneSurface domain boundary is a line
        let line_ivl = Extent1d::from_min_max(0.0, 1.0);
        let boundary = |p: Point3, q: Point3| {
            Line::bounded(
                p,
                q - p,
                &line_ivl,
                &BoundedLineOptions {
                    scale: (q - p).length(),
                    ..BoundedLineOptions::default()
                },
            )
        };
        let lines = [
            boundary(p00, p10),
            boundary(p10, p11),
            boundary(p11, p01),
            boundary(p01, p00),
        ];

        // for every boundary line
        for (line_id, line) in (1u8..).zip(&lines) {
            // A section needs every boundary solve. Ordinary trimming keeps the upstream status policy.
            let line_curve = Curve::from(line.clone());
            let boundary_hits = curve.global_curve_intersect(
                k,
                &ivl,
                &line_curve,
                &line.natural_interval(),
                tol_3d,
                &CurveIntersectOptions {
                    skip_global_coincidence_check: false,
                    handles: [
                        Some(CurveHandle(0, ivl)),
                        Some(CurveHandle(line_id, line.natural_interval())),
                    ],
                    analytic_handles: [
                        Some(CurveHandle(10, ivl)),
                        Some(CurveHandle(10 + line_id, line.natural_interval())),
                    ],
                },
            );
            let Some(t_solutions) = purpose.handle_status(boundary_hits)? else {
                continue;
            };
            let mut hits = t_solutions.as_slice().to_vec();
            hits.extend(self.side_crossings_left_out(k, curve, (line_id, line), tol_3d, &hits)?);

            // accumulate the solutions - sorted by crCurve parameter
            let mut gs: GlobalSolver<'_, CurveHandle> = GlobalSolver::new();
            gs.set_solutions(core::mem::take(&mut solutions));
            gs.set_num_variables(1);
            for solution in &hits {
                let line_parameter = solution.start.param(1)?;
                proper_crossings &= solution.solution_type == SolutionType::SingleValue
                    && !is_zero(line_parameter - line_ivl.min())
                    && !is_zero(line_parameter - line_ivl.max());
                // Skip grazing solutions.  [Boolean Restructure]
                if solution.solution_type == SolutionType::SingleValue
                    && is_grazing_intersection(
                        k,
                        curve,
                        solution.start.param(0)?,
                        line,
                        solution.start.param(1)?,
                    )?
                {
                    proper_crossings = false;
                    grazes.push(solution.start.param(0)?);
                    continue;
                }

                let _ = purpose.handle_status(gs.add_sorted_solution(
                    solution,
                    SortKey::ByFirstParameter,
                    true,
                ))?;
            }
            solutions = gs.set_solutions(SolutionArray::new());
        }

        // get all intervals to be turned into curves
        let mut starts: Vec<f64> = Vec::new();
        let mut ends: Vec<f64> = Vec::new();
        let mut keeps: Vec<u8> = Vec::new(); // 0 = no, 1=yes, 2=unknown

        // for every solution
        for solution in solutions.as_slice() {
            // get curve interval from last boundary to start of this solution
            let s_param = ends.last().copied().unwrap_or_else(|| ivl.min());
            let e_param = solution.start.param(0)?;

            // Not upstream (#32270): a solution starting inside the coincident range before
            // it (two boundary lines within the tolerance of one stretch, as on a plane
            // narrower than the tolerance) extends that range; an interval back to its
            // start would report the stretch twice.
            if e_param < s_param && keeps.last() == Some(&1) {
                proper_crossings = false;
                if solution.solution_type == SolutionType::RangeOfValues {
                    let end = solution.end.param(0)?;
                    if let Some(last) = ends.last_mut() {
                        *last = max2(*last, end);
                    }
                }
                continue;
            }

            // skip zero length intervals at the curve start, curve end, and
            // PlaneCorner/curve intersections (statuses ignored)
            let start_point = curve.evaluate(k, s_param, 1, true, true)?;
            let end_point = curve.evaluate_point(k, e_param)?;
            let p0 = start_point.first().copied().unwrap_or(Vec3::UNDEF);
            let d0 = start_point.get(1).copied().unwrap_or(Vec3::UNDEF);
            let dist = p0.distance(end_point);
            let speed = d0.length();
            if is_zero_to_tol(s_param - e_param, 10.0 * tol_3d / max2(1.0, speed)) && dist < tol_3d
            {
                proper_crossings = false;
                continue;
            }

            // add an interval with an unknown classification
            starts.push(s_param);
            ends.push(e_param);
            keeps.push(2); // unclassified interval

            // when the solution is a coincident length
            if solution.solution_type == SolutionType::RangeOfValues {
                // add another interval marked for keeping
                starts.push(e_param);
                ends.push(solution.end.param(0)?);
                keeps.push(1); // classify interval for keeping
            }
        }

        // get interval from last solution end to curve end
        let s_param = ends.last().copied().unwrap_or_else(|| ivl.min());
        let e_param = ivl.max();

        // add non-zero length interval at the end of the curve
        if starts.is_empty() || !is_zero(s_param - e_param) {
            starts.push(s_param);
            ends.push(e_param);
            keeps.push(2); // unclassified interval
        }

        if !solutions.is_empty() && is_zero(s_param - e_param) {
            proper_crossings = false;
        }

        // (not upstream, #15049) the intervals that lie between two point solutions or
        // the curve's ends, classified below; a coincident range is kept as it is
        let free: Vec<bool> = keeps.iter().map(|&keep| keep == 2).collect();

        // classify every interval unclassified interval
        for ((&s_param, &e_param), keep) in starts.iter().zip(&ends).zip(keeps.iter_mut()) {
            // skip classified intervals
            if *keep != 2 {
                continue;
            }

            // drop curve interval midPoint to inside of trimmed plane (statuses ignored)
            let t = (s_param + e_param) / 2.0;
            let mid_point = curve.evaluate_point(k, t)?;
            let mut t_solutions = self.drop_point_fast(
                uv_domain,
                SolverOperation::Normalize,
                mid_point,
                tol_3d,
                None,
                None::<CurveHandle>,
            )?;
            if let Some(first) = t_solutions.get(0) {
                // If the point is on the boundary of the domain, use a different curve
                // point.  [B627]
                let pt_uv = Point2::new(first.start.param(0)?, first.start.param(1)?);
                if uv_domain.is_point_on_boundary(pt_uv, 2.0 * tol_3d).0 {
                    let frac = 0.3579; // Make it not quite the midpoint.
                    let param = s_param * frac + e_param * (1.0 - frac);
                    let mid_point = curve.evaluate_point(k, param)?;
                    t_solutions = self.drop_point_fast(
                        uv_domain,
                        SolverOperation::Normalize,
                        mid_point,
                        tol_3d,
                        None,
                        None::<CurveHandle>,
                    )?;
                }
            }

            // classify the interval
            *keep = u8::from(!t_solutions.is_empty());
        }

        // Not upstream (#15049): two classified intervals inside the domain on both sides
        // of a point solution are one; the curve does not leave the domain there.
        if purpose == ClipPurpose::TrimJoined {
            let (mut s_out, mut e_out, mut k_out) = (Vec::new(), Vec::new(), Vec::new());
            let mut last_free = false;
            for (((&s_param, &e_param), &keep), &is_free) in
                starts.iter().zip(&ends).zip(&keeps).zip(&free)
            {
                if is_free && last_free && keep == 1 && k_out.last() == Some(&1) {
                    if let Some(end) = e_out.last_mut() {
                        *end = e_param;
                    }
                    continue;
                }
                s_out.push(s_param);
                e_out.push(e_param);
                k_out.push(keep);
                last_free = is_free;
            }
            (starts, ends, keeps) = (s_out, e_out, k_out);
        }

        // build an output curve for every keeper interval
        let mut prev_keep: Option<u8> = None;
        let mut touches: Vec<Point3> = Vec::new();
        // Not upstream (#33610): the ends of the kept stretches. A graze there (a side
        // tangent at the point where the curve crosses into the domain) is on a kept
        // curve already, and a point curve must not lie on another curve.
        let mut kept_ends: Vec<Point3> = Vec::new();
        if purpose != ClipPurpose::Section && !grazes.is_empty() {
            for ((&s_param, &e_param), &keep) in starts.iter().zip(&ends).zip(&keeps) {
                if keep == 1 {
                    kept_ends.push(curve.evaluate_point(k, s_param)?);
                    kept_ends.push(curve.evaluate_point(k, e_param)?);
                }
            }
        }
        for ((&s_param, &e_param), &keep) in starts.iter().zip(&ends).zip(&keeps) {
            // degenerate curves for tangency intersections
            if keep == 0 && prev_keep == Some(0) {
                // Create a degenerate curve - at the curve point (statuses ignored)
                let point = curve.evaluate_point(k, s_param)?;
                // Not upstream (#33610): a graze kept from the stretch before may be this
                // same point; one touch is made of it.
                if !touches.iter().any(|q| q.distance(point) <= tol_3d) {
                    let bsp = BSplineCurve::create_degenerate_curve(3, point)?;
                    curves_3d.push(Curve::from(bsp));
                    touches.push(point);
                }
            }
            prev_keep = Some(keep);

            // skip intervals outside the square
            if keep == 0 {
                // Not upstream (#33610): a grazing solution skipped above, in a stretch
                // outside the domain, is where the curve touches a side from outside: the
                // stretch's only point in the domain, a touch. Upstream drops it, so a
                // circle tangent to a side of a bounded plane from outside (a sphere's section
                // through the plane, grazing the face's side) left no intersection at all.
                // A section leaves such a pair to the surface intersector (`proper_crossings`).
                if purpose != ClipPurpose::Section {
                    for &t in &grazes {
                        if t < s_param || t > e_param {
                            continue;
                        }
                        let point = curve.evaluate_point(k, t)?;
                        if graze_lies_on_output(point, &touches, &kept_ends, tol_3d) {
                            continue;
                        }
                        let bsp = BSplineCurve::create_degenerate_curve(3, point)?;
                        curves_3d.push(Curve::from(bsp));
                        touches.push(point);
                    }
                }
                continue;
            }

            // copy, trim, and add curve to output
            let mut trim_ivl = Extent1d::from_min_max(s_param, e_param);
            let mut new_curve = curve.copy(k)?;
            // Trimming may snap the interval to existing knots.
            let _ = purpose.handle_status(new_curve.trim(k, &mut trim_ivl, TrimMode::Notify))?;
            // A full circle has coincident endpoints. Bound the whole analytic
            // interval using its diameter and arc length, with signed sizes by magnitude.
            // Round each computed upper bound outward, including norm underflow.
            let extent = match new_curve.kind() {
                CurveKind::Line(line) => {
                    let length = certified::distance(Vec3::ZERO, line.line_vector());
                    let length_upper = next_up(length.value + length.bound);
                    let interval = line.step_interval();
                    let span_upper = next_up((interval.max() - interval.min()).abs());
                    let scaled_length_upper = next_up(length_upper * line.line_scale().abs());
                    Some(next_up(scaled_length_upper * span_upper))
                }
                CurveKind::Ellipse(ellipse) => {
                    let radius = max2(ellipse.x_radius().abs(), ellipse.y_radius().abs());
                    let interval = ellipse.step_interval();
                    let angle_upper = next_up((interval.max() - interval.min()).abs());
                    let radians_per_degree_upper = next_up(next_up(PI) / 180.0);
                    let radius_angle_upper = next_up(radius * angle_upper);
                    let arc_length_upper = next_up(radius_angle_upper * radians_per_degree_upper);
                    // Multiplication by two is exact when the diameter is finite.
                    Some(min2(2.0 * radius, arc_length_upper))
                }
                _ => None,
            };
            let point_contact = tol_3d.is_finite()
                && extent.is_some_and(|extent| extent.is_finite() && extent < tol_3d);
            if point_contact {
                let interval = new_curve.natural_interval();
                let point = new_curve.evaluate_point(k, interval.mid())?;
                new_curve = Curve::from(BSplineCurve::create_degenerate_curve(3, point)?);
            }
            curves_3d.push(new_curve);
        }

        Ok(PlaneClip {
            curves: curves_3d,
            proper_crossings,
        })
    }

    /// The segment `start_pt`-`end_pt` (known to lie in the plane) trimmed to
    /// `uv_domain` (`MakeNewPlaneLine`): a bounded [`Line`] over `[0, 1]`, or a
    /// degenerate curve when shorter than `tol`, and whether the segment meets the
    /// domain (`rbFoundInterval`; `true` for the degenerate curve too, as upstream).
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] only (a failing degenerate curve gives `None`).
    pub fn make_new_plane_line(
        &self,
        uv_domain: &Extent2d,
        start_pt: Point3,
        end_pt: Point3,
        tol: f64,
    ) -> Result<(Option<Curve>, bool)> {
        // trim line endPoints to plane UVDomain
        let Some((t0, t1)) = self.trim_plane_line_to_plane_domain(uv_domain, start_pt, end_pt, tol)
        else {
            // when no part of the line is on the plane
            return Ok((None, false));
        };

        // get line length
        let line_dist = t0.distance(t1);

        // when line is degenerate
        if line_dist < tol {
            let crv = ignored(BSplineCurve::create_degenerate_curve(3, t0))?;
            return Ok((crv.map(Curve::from), true));
        }

        // when line has a finite length (Unitize status ignored)
        let line_vec = (t1 - t0).unitize_or_z();
        let line = Line::bounded(
            t0,
            line_vec,
            &Extent1d::from_min_max(0.0, 1.0),
            &BoundedLineOptions {
                scale: line_dist,
                ..BoundedLineOptions::default()
            },
        );
        Ok((Some(Curve::from(line)), true))
    }

    /// The ellipse (circle when the radii are the same) centred at `center` with
    /// radii `radius_x` / `radius_y` along `x_axis` / `y_axis` over the angular
    /// interval `anal_ivl` (degrees), known to lie in the plane, trimmed to
    /// `uv_domain` (`MakeNewPlaneEllipse`): zero to five arcs ([`Ellipse`]s) or
    /// degenerate curves. A zero radius gives a degenerate curve at the centre or the
    /// trimmed line of the other diameter; an ellipse meeting the domain boundary in
    /// fewer than two points is kept whole (or as its tangent point) when inside;
    /// otherwise each arc from an entering to the next exiting boundary point, split at
    /// `anal_ivl`'s ends, is kept (a degenerate curve when shorter than `tol`).
    ///
    /// # Errors
    ///
    /// Those of [`Ellipse::new`] and of the degenerate curves.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one upstream function
    pub fn make_new_plane_ellipse(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        center: Point3,
        radius_x: f64,
        radius_y: f64,
        x_axis: Vec3,
        y_axis: Vec3,
        anal_ivl: &Extent1d,
        tol: f64,
    ) -> Result<Vec<Curve>> {
        self.make_new_plane_ellipse_in_contact(
            k, uv_domain, center, radius_x, radius_y, x_axis, y_axis, anal_ivl, tol, 0.0,
        )
    }

    /// Whether an ellipse in this plane that crosses no side of `uv_domain` still runs inside it
    /// between corners it passes within `contact_tol` (not upstream, #41364): a point at a quarter,
    /// a half or three quarters of one of the stretches of `interval` (degrees) between those
    /// corners lies inside the domain, farther than `contact_tol` from its sides.
    fn runs_inside_between_corners(
        &self,
        uv_domain: &Extent2d,
        ellipse: &CornerEllipse,
        interval: &Extent1d,
        contact_tol: f64,
    ) -> bool {
        let CornerEllipse {
            center,
            x,
            y,
            radii: [radius_x, radius_y],
        } = *ellipse;
        let at = |degrees: f64| {
            let t = degrees * (PI / 180.0);
            center + det::cos(t) * x + det::sin(t) * y
        };
        let (min, max) = (uv_domain.min(), uv_domain.max());
        let corners = [
            Point2::new(min.x, min.y),
            Point2::new(max.x, min.y),
            Point2::new(max.x, max.y),
            Point2::new(min.x, max.y),
        ];
        let size = center.max_dimension() + max2(radius_x, radius_y);
        let mut cuts = Vec::with_capacity(6);
        for corner in corners {
            let p = self.evaluate_point_fast(corner);
            let from_center = p - center;
            let dx = from_center.dot(x) / radius_x;
            let dy = from_center.dot(y) / radius_y;
            let start = det::atan2(radius_x / radius_y * dy, dx);
            let foot = foot_angle(dx, dy, radius_x, radius_y, start) * (180.0 / PI);
            if within_contact_tol(at(foot).distance(p), contact_tol, size) {
                let found = interval.contains_periodic_value(foot, 360.0, -1.0);
                cuts.push(found.periodic_value.max(interval.min()).min(interval.max()));
            }
        }
        if cuts.is_empty() {
            return false;
        }
        cuts.extend([interval.min(), interval.max()]);
        cuts.sort_by(f64::total_cmp);
        let stretches = cuts.iter().zip(cuts.iter().skip(1));
        let mut samples = stretches.flat_map(|(a, b)| [0.25, 0.5, 0.75].map(|f| a + f * (b - a)));
        samples.any(|degrees| {
            let p = at(degrees);
            let uv = self.project_point_to_uv_domain(p);
            let depth = [
                Point2::new(min.x, uv.y),
                Point2::new(max.x, uv.y),
                Point2::new(uv.x, min.y),
                Point2::new(uv.x, max.y),
            ];
            uv_domain.contains_point(uv, 0.0)
                && depth.iter().all(|&side| {
                    !within_contact_tol(
                        self.evaluate_point_fast(side).distance(p),
                        contact_tol,
                        size,
                    )
                })
        })
    }

    /// [`Plane::make_new_plane_ellipse`] where an ellipse overlapping a side of the domain
    /// past touching by up to `contact_tol` (not proved past it, `within_contact_tol`)
    /// touches that side at one point, as it does by less than half `tol` (upstream's
    /// [B10]); zero is upstream's. The overlap is the cap's exact depth past the side (not
    /// upstream for an ellipse: upstream takes a circle's sagitta). Not upstream: a face's
    /// domain is the box of its trims, so a side of it runs along the face's own boundary
    /// where that boundary reaches the box. A circle a hair past a round edge there, by up
    /// to the contact tolerance at which the edge and the circle touch (docs/booleans.md
    /// §6, "Circles a hair less than tangent"), was cut at the side, its two ends the
    /// lens's half length off the touch, where no other site of the boolean put a vertex.
    ///
    /// # Errors
    ///
    /// As [`Plane::make_new_plane_ellipse`].
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one upstream function
    pub(crate) fn make_new_plane_ellipse_in_contact(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        center: Point3,
        radius_x: f64,
        radius_y: f64,
        x_axis: Vec3,
        y_axis: Vec3,
        anal_ivl: &Extent1d,
        tol: f64,
        contact_tol: f64,
    ) -> Result<Vec<Curve>> {
        // init output
        let mut crvs: Vec<Curve> = Vec::new();

        // locals
        let circle = are_same(radius_x, radius_y);
        let mut trim_points: Vec<Point3> = Vec::new(); // circ/plane boundary xsectPoints
        let mut trim_entering: Vec<bool> = Vec::new(); // TRUE = entering, FALSE = exiting
        let mut trim_side: Vec<usize> = Vec::new(); // isoCurve index (debug checks only)

        // get circle center and XAxis to plane UVPoints
        let circ_z_axis = x_axis.cross(y_axis).unitize_or_z();
        let center_uv = self.project_point_to_uv_domain(center);

        // get circle's yAxis using plane normal as the positive direction
        let plane_normal = self.evaluate_normal();
        let circ_y_axis_for_plane_normal = plane_normal.cross(x_axis);

        // note when circle axis and plane Normal are in opposite directions
        let opposite = circ_z_axis.dot(plane_normal) < 0.0;

        // the curve of an arc
        let new_arc = |ivl: Extent1d| -> Result<Curve> {
            let opts = EllipseOptions::default();
            Ok(Curve::from(if circle {
                Ellipse::new_circle(k, center, x_axis, y_axis, ivl, radius_x, &opts)?
            } else {
                Ellipse::new(k, center, x_axis, y_axis, ivl, radius_x, radius_y, &opts)?
            }))
        };

        // zero radius ellipse
        if radius_x < tol || radius_y < tol {
            // when center is on plane
            if radius_x < tol && radius_y < tol && uv_domain.contains_point(center_uv, 0.0) {
                // create a degenerate curve to mark the point
                crvs.push(Curve::from(BSplineCurve::create_degenerate_curve(
                    3, center,
                )?));
                return Ok(crvs);
            }

            // else make a degenerate line and quit
            let (line_start_pt, line_end_pt) = if radius_x < tol {
                (center - radius_y * y_axis, center + radius_y * y_axis)
            } else {
                (center - radius_x * x_axis, center + radius_x * x_axis)
            };
            let (crv, found) =
                self.make_new_plane_line(uv_domain, line_start_pt, line_end_pt, tol)?;
            if found {
                // (upstream adds the curve even when it is NULL)
                crvs.extend(crv);
            }
            return Ok(crvs);
        }

        // for all 4 plane boundary lines
        let min_x = uv_domain.min().x;
        let max_x = uv_domain.max().x;
        let min_y = uv_domain.min().y;
        let max_y = uv_domain.max().y;
        let mut tangent = false;
        let mut tangent_inside = false;
        let mut tangent_pt = Vec3::UNDEF;
        for ii in 0..4_usize {
            // get Plane isoParamLine running in counter clockwise direction
            // set IsoCurveTangentUV = [dVecX dVecY]; IsoCurveBiNormInside = [-dVecY dVecX]
            let (plane_start_uv, plane_end_uv, vec_x, vec_y) = match ii {
                0 => (
                    Point2::new(min_x, min_y),
                    Point2::new(max_x, min_y),
                    1.0,
                    0.0,
                ),
                1 => (
                    Point2::new(max_x, min_y),
                    Point2::new(max_x, max_y),
                    0.0,
                    1.0,
                ),
                2 => (
                    Point2::new(max_x, max_y),
                    Point2::new(min_x, max_y),
                    -1.0,
                    0.0,
                ),
                _ => (
                    Point2::new(min_x, max_y),
                    Point2::new(min_x, min_y),
                    0.0,
                    -1.0,
                ),
            };

            // set isoLineVec
            let plane_start_pt = self.evaluate_point_fast(plane_start_uv);
            let plane_end_pt = self.evaluate_point_fast(plane_end_uv);
            let plane_vec = plane_end_pt - plane_start_pt;
            let bi_norm_in = plane_normal.cross(plane_vec);

            // intersect the line with the ellipse (status ignored: no intersections)
            let mut params = ignored(line_coplanar_ellipse_intersect(
                plane_start_pt,
                plane_vec,
                &CoplanarEllipse {
                    center,
                    x_axis,
                    x_radius: radius_x,
                    y_axis: circ_y_axis_for_plane_normal,
                    y_radius: radius_y,
                },
                tol,
            ))?
            .unwrap_or_default();

            // when there are solutions
            if params.is_empty() {
                continue;
            }

            // Check for solutions within tol. (The intersection routine doesn't do that.)
            // If so, collapse them to the midpoint.  [B10]
            if let [a0, a1] = params[..] {
                let dist = (a1 - a0).abs() * plane_vec.length();

                // Actually, check for the entire span between the intersections
                // being within tol of the line.
                let rad = min2(radius_x, radius_y);
                if dist < rad * 0.1745 {
                    // About 10 deg: just to avoid a sqrt when not close.
                    // Max dist from ellipse to line between the two solutions: the
                    // ellipse's support distance along the side's unit normal n,
                    // sqrt(a²(n·X)² + b²(n·Y)²), less the side's offset from the centre.
                    // For a circle this is upstream's sagitta rad - sqrt(rad² - dist²/4);
                    // not upstream for an ellipse, where upstream takes that sagitta of
                    // the smaller radius, which understates a cap near the major vertex
                    // (radii 100 and 1 cut 5e-4 inside that vertex: 5e-6) and so merged
                    // two crossings of a cap deeper than `tol / 2` or the contact.
                    // A side of zero length makes its roots one point.
                    let h = bi_norm_in.unitize().map_or(0.0, |n| {
                        let support = sqrt(
                            det::powi(radius_x * n.dot(x_axis), 2)
                                + det::powi(radius_y * n.dot(circ_y_axis_for_plane_normal), 2),
                        );
                        max2(support - n.dot(plane_start_pt - center).abs(), 0.0)
                    });
                    // the contact as every contact site reads it (`within_contact_tol`)
                    let size = center.max_dimension() + max2(radius_x, radius_y);
                    if h < tol / 2.0
                        || (contact_tol > 0.0 && within_contact_tol(h, contact_tol, size))
                    {
                        params = vec![(a0 + a1) / 2.0];
                    }
                }
            }

            // order aParams
            if let [a0, a1] = params[..] {
                if a0 > a1 {
                    params = vec![a1, a0];
                }
            }

            let point_at = |a: f64| (1.0 - a) * plane_start_pt + a * plane_end_pt;
            // (0.0-SM_EFF_ZERO <= a && 1.0+SM_EFF_ZERO >= a)
            let inside_line = |a: f64| (0.0 - EFF_ZERO..=1.0 + EFF_ZERO).contains(&a);

            if let [a0] = params[..] {
                // get the first solution point
                // when inside the line extent - save 1 tangent inside/outside state (only
                // used if no other intersections)
                if inside_line(a0) && !tangent {
                    tangent = true;
                    tangent_pt = point_at(a0);
                    // curve inside when DotProduct(SurfaceBoundaryBinorm,CircleRadiusVec) > 0
                    // Binorm = [-dVecY, dVecX], CircleRadius = sCenterUV - sTangentUV.
                    let tangent_uv = self.project_point_to_uv_domain(tangent_pt);
                    tangent_inside = (-vec_y * (center_uv.x - tangent_uv.x)
                        + vec_x * (center_uv.y - tangent_uv.y))
                        > 0.0;
                }
            } else {
                // save the points inside the line extent
                for &a in &params {
                    if !inside_line(a) {
                        continue;
                    }
                    let pt = point_at(a);
                    trim_points.push(pt);
                    // entering when dot(BiNormInside,EllipseTangent) > 0.0
                    //    Tan  = -Rx/Ry * Dot(P-C,Y) * x + Ry/Rx * Dot(P-C,X) * Y
                    let tangent_vec = -radius_x / radius_y
                        * (pt - center).dot(circ_y_axis_for_plane_normal)
                        * x_axis
                        + radius_y / radius_x
                            * (pt - center).dot(x_axis)
                            * circ_y_axis_for_plane_normal;
                    trim_entering.push(bi_norm_in.dot(tangent_vec) > 0.0);
                    trim_side.push(ii);
                }
            }
        }

        // If there were no trim points, with the whole (untrimmed) ellipse, then it's
        // all either inside or outside the domain. Also do this in the
        // one-intersection case.  [B286]
        if trim_points.len() < 2 {
            // need to classify a circumference point when there are no tangent points
            if !tangent {
                let circle_pt = center + radius_x * x_axis;
                let circle_uv = self.project_point_to_uv_domain(circle_pt);
                tangent_inside = uv_domain.contains_point(circle_uv, 0.0);
            }

            // Not upstream (#41364): an ellipse through a corner of the domain, within the contact,
            // may leave it there with no crossing on either side: a touch of the one side lies
            // past the corner, as does the crossing of the other. One point then does not
            // speak for the whole ellipse, but one of each stretch between such corners does.
            if !tangent_inside && contact_tol > 0.0 {
                let ellipse = CornerEllipse {
                    center,
                    x: radius_x * x_axis,
                    y: radius_y * y_axis,
                    radii: [radius_x, radius_y],
                };
                tangent_inside =
                    self.runs_inside_between_corners(uv_domain, &ellipse, anal_ivl, contact_tol);
            }

            // and the circle is in the plane
            if tangent_inside {
                // build 1 full circle or ellipse
                crvs.push(new_arc(*anal_ivl)?);
                return Ok(crvs);
            }

            // or the circle is outside the plane and there is a tangent point
            if tangent {
                // mark the tangency with a degenerate curve
                crvs.push(Curve::from(BSplineCurve::create_degenerate_curve(
                    3, tangent_pt,
                )?));
                return Ok(crvs);
            }

            // there is no part of the circle in the square
            return Ok(crvs);
        }

        // arrive here when there are trim points, ordered in a CCW traversal of the
        // plane ZAxis. Make a trim curve from every entering xSectPoint to every
        // exiting xSectPoint; any trim curve containing the circle's start/end point is
        // broken up into two intervals.
        let count = trim_points.len();
        for ii in 0..count {
            let entering = trim_entering.get(ii).copied().unwrap_or(false);

            // skip exiting points - when plane and circ normals are opposite, entering
            // and exiting swap
            if (!opposite && !entering) || (opposite && entering) {
                continue;
            }

            // circle arc 3d start/end points
            let next = if opposite {
                ((ii + count) - 1) % count
            } else {
                (ii + 1) % count
            };
            let point1 = trim_points.get(ii).copied().unwrap_or(Vec3::UNDEF);
            let point2 = trim_points.get(next).copied().unwrap_or(Vec3::UNDEF);
            let dist = point2.distance(point1);

            // ellipse start angle Rad
            let vec = point1 - center;
            let dx = vec.dot(x_axis);
            let dy = vec.dot(y_axis);
            let enter_ang_rad = foot_angle(
                dx,
                dy,
                radius_x,
                radius_y,
                det::atan2(radius_x / radius_y * dy, dx),
            );

            // ellipse end angle Rad
            let vec = point2 - center;
            let dx = vec.dot(x_axis);
            let dy = vec.dot(y_axis);
            let exit_ang_rad = foot_angle(
                dx,
                dy,
                radius_x,
                radius_y,
                det::atan2(radius_x / radius_y * dy, dx),
            );

            // ellipse start/stop angles deg with periodicity
            let enter_ang_deg = anal_ivl
                .contains_periodic_value(enter_ang_rad * 180.0 / PI, 360.0, -1.0)
                .periodic_value;
            let exit_ang_deg = anal_ivl
                .contains_periodic_value(exit_ang_rad * 180.0 / PI, 360.0, -1.0)
                .periodic_value;

            // when circNorm is opposite to plane Norm Start/End will be reversed
            let tol_enter_deg = if enter_ang_deg > exit_ang_deg + EFF_ZERO {
                enter_ang_deg - 360.0
            } else if enter_ang_deg > exit_ang_deg {
                exit_ang_deg
            } else {
                enter_ang_deg
            };
            let arc_ivl = Extent1d::from_min_max(tol_enter_deg, exit_ang_deg);

            // trim arc to input circle domain (status ignored)
            let trim_ivls =
                ignored(anal_ivl.intersect_periodic(&arc_ivl, 360.0, true))?.unwrap_or_default();

            // for every trimmed arc interval
            for trim_ivl in trim_ivls {
                // Check for degenerate.
                let arc_len = (trim_ivl.length() * (PI / 180.0)) * radius_x;
                if arc_len < tol {
                    // build a degenerate line at the degenerate point
                    let cos_u = det::cos(trim_ivl.min() * PI / 180.0);
                    let sin_u = det::sin(trim_ivl.min() * PI / 180.0);
                    let point = center + cos_u * radius_x * x_axis + sin_u * radius_y * y_axis;
                    let Some(crv) = ignored(BSplineCurve::create_degenerate_curve(3, point))?
                    else {
                        return Ok(crvs);
                    };
                    crvs.push(Curve::from(crv));

                    if dist < tol {
                        break;
                    }
                    continue;
                }

                // output a circle or ellipse arc
                crvs.push(new_arc(trim_ivl)?);
            }
        }
        let _ = trim_side; // (only read by upstream's debug assertion)

        Ok(crvs)
    }
}

/// `SmPlane::GlobalSurfaceIntersect` of `this` (whose kind is `plane`) over `uv_domain`
/// with `other` over `other_uv_domain`: the plane/plane special case
/// ([`Plane::intersect_with_plane`]) when `other` is a plane, then the general
/// `SmSurface::GlobalSurfaceIntersect` when that is not complete (or for any other
/// surface kind).
///
/// The result is set in `out` (upstream's output arrays): on an error `out` keeps what
/// the failing special case appended before it; the general intersection resets it
/// first.
///
/// # Errors
///
/// Those of [`Plane::intersect_with_plane`], and its warning's error
/// ([`stop_on_warning`]); [`SolidError::Unported`] from the general intersector.
#[allow(clippy::too_many_arguments)]
pub(crate) fn global_surface_intersect_into<O: SolutionObject + Copy + PartialEq>(
    k: &Kernel,
    this: &Surface,
    plane: &Plane,
    uv_domain: &Extent2d,
    other: &Surface,
    other_uv_domain: &Extent2d,
    use_surface_edges: [bool; 2],
    approx_tol_3d: Option<f64>,
    ang_tol_rad: Option<f64>,
    context: Option<SurfaceIntersectContext<'_, O>>,
    out: &mut SurfaceIntersection,
) -> Result<()> {
    // assume special case intersections will be complete
    let mut need_nurb_intersection = true;
    // (each special case resets the outputs on entry)
    *out = SurfaceIntersection::default();

    // switch on OtherSurface Type looking for cheap special intersection case
    match other.kind_with_nurb(k)? {
        // plane/plane special case intersection
        SurfaceKind::Plane(other_plane) => {
            // (whether each plane has a face: SmSurface::GetFace, and its tolerance)
            let owners = [PlaneOwner::of(this)?, PlaneOwner::of(other)?];
            (need_nurb_intersection, *out) = stop_on_warning(plane.intersect_with_plane_owned(
                k,
                uv_domain,
                other_plane,
                other_uv_domain,
                approx_tol_3d,
                owners,
            )?)?;
        }
        // cone/plane special case intersection (SmCone_TYPE and SmCylinder_TYPE):
        // SmCone::IntersectWithPlane, which hides the surface of revolution's; the
        // orders and the UV curves are swapped
        SurfaceKind::Cone(cone) => {
            // the plane's boxes take its face's tolerance; the zone tolerances of the
            // cone's face (`other`) and the plane's (`this`) are for WR-510 only
            let (need, mut x) = cone.intersect_with_plane_owned(
                k,
                other_uv_domain,
                plane,
                PlaneOwner::of(this)?,
                uv_domain,
                approx_tol_3d,
                [other.owner_zone_tol_3d(), this.owner_zone_tol_3d()],
            )?;
            core::mem::swap(&mut x.surface1_uv_curves, &mut x.surface2_uv_curves);
            (need_nurb_intersection, *out) = (need, x);
        }
        // SurfOfRevolution/plane special case intersection: the orders and the UV
        // curves are swapped, also in a partial output (the surface of revolution's
        // edge flags and angle tolerance are not used by it)
        SurfaceKind::SurfOfRevolution(rev) => {
            // the plane's boxes take its face's tolerance
            let need = rev.intersect_with_plane_owned_using_into(
                k,
                plane,
                PlaneOwner::of(this)?,
                uv_domain,
                approx_tol_3d,
                &SurfOfRevolution::own_sweep_iso,
                crate::surface::surf_of_revolution::p3::revolved_contact_tol(
                    k,
                    [Some(this), Some(other)],
                ),
                out,
            );
            core::mem::swap(&mut out.surface1_uv_curves, &mut out.surface2_uv_curves);
            need_nurb_intersection = need?;
        }
        // sphere/plane special case intersection: the orders and the UV curves are
        // swapped
        SurfaceKind::Sphere(sphere) => {
            // the plane's boxes take its face's tolerance
            let (need, mut x) = sphere.intersect_with_plane_owned(
                k,
                other_uv_domain,
                plane,
                PlaneOwner::of(this)?,
                uv_domain,
                approx_tol_3d,
            )?;
            core::mem::swap(&mut x.surface1_uv_curves, &mut x.surface2_uv_curves);
            (need_nurb_intersection, *out) = (need, x);
        }
        // SurfOfExtrusion/plane special case intersection: the orders and the UV curves
        // are swapped
        SurfaceKind::SurfOfExtrusion(ext) => {
            let mut x = ext.intersect_with_plane_on(
                k,
                other,
                other_uv_domain,
                plane,
                PlaneOwner::of(this)?,
                uv_domain,
                approx_tol_3d,
                &mut Vec::new(),
            )?;
            core::mem::swap(&mut x.surface1_uv_curves, &mut x.surface2_uv_curves);
            need_nurb_intersection = x.needs_more_intersections;
            *out = SurfaceIntersection::from(x);
        }
        // Not upstream (WR-721, #2405): the torus's own plane section, as for a surface of
        // revolution (upstream has no SmTorus case: the default branch)
        SurfaceKind::Torus(torus) => {
            // the plane's boxes take its face's tolerance
            let need = torus.intersect_with_plane_owned_into(
                k,
                plane,
                PlaneOwner::of(this)?,
                uv_domain,
                approx_tol_3d,
                out,
            );
            core::mem::swap(&mut out.surface1_uv_curves, &mut out.surface2_uv_curves);
            need_nurb_intersection = need?;
        }
        SurfaceKind::BSpline(_)
        | SurfaceKind::ProceduralBlend(_)
        | SurfaceKind::BallPatch(_)
        | SurfaceKind::CurveBounded(_)
        | SurfaceKind::Step(_)
        | SurfaceKind::OffsetSurface(_)
        | SurfaceKind::SrfInVolume(_) => {}
    }

    // If we're here, then analytic intersection were not found - do general intersection
    if need_nurb_intersection {
        base_global_surface_intersect_into(
            k,
            this,
            uv_domain,
            other,
            other_uv_domain,
            use_surface_edges,
            approx_tol_3d,
            ang_tol_rad,
            context,
            out,
        )?;
    }

    // all done
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::SM_ERR_WARNING;

    #[test]
    fn frame_preserving_offset_moves_both_plane_representations() {
        let plane = rect();
        let uv = Point2::new(0.25, 0.75);
        let before = plane.evaluate_point(uv);
        for distance in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let error = plane.offset_preserving_frame(distance).unwrap_err();
            assert_eq!(
                error.surface_failure(),
                Some(&SurfaceFailure::PlaneOffsetDisplacementNotFinite)
            );
        }
        for distance in [0.0, EFF_ZERO * 0.5, EFF_ZERO * 2.0, -0.2] {
            let offset = plane.offset_preserving_frame(distance).unwrap();
            let expected = if distance.abs() > EFF_ZERO {
                distance
            } else {
                0.0
            };
            let analytic = offset.evaluate_point(uv);
            let spline = offset.base_with_nurb().unwrap().evaluate_point(uv).unwrap();
            assert!((analytic.z - before.z - expected).abs() <= f64::EPSILON);
            assert!((spline.z - analytic.z).abs() <= f64::EPSILON);
        }
    }

    #[test]
    fn translated_spline_rows_give_one_section_in_either_parameter_direction() {
        use crate::nurbs::math::CPoint;
        use crate::surface::plane::spline_section;

        let k = Kernel::default();
        let plane = rect();
        // A quadratic profile and its translate, at z = -1 and z = 3. Their z = 0
        // section is one quarter of the way between corresponding points.
        let row = |z, shift| {
            [(-1.0, shift), (0.0, 1.0 + shift), (1.0, shift)]
                .map(|(x, y)| CPoint::from_point(Vec3::new(x, y, z)))
                .to_vec()
        };
        let mut rows = vec![row(-1.0, 0.0), row(3.0, 2.0)];
        let make = |rows: &[Vec<CPoint>]| {
            BSplineSurface::from_data(
                1,
                2,
                1,
                2,
                3,
                5,
                rows,
                &[4.0, 4.0, 12.0, 12.0],
                &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap()
        };
        let mut spline = make(&rows);
        for swap in [false, true] {
            if swap {
                spline.swap_uv().unwrap();
            }
            let mut domain = Extent2d::from_bounds(5.0, 0.25, 8.0, 0.75);
            if swap {
                domain.transpose();
            }
            let section = spline_section::intersect(
                &k,
                &spline,
                &domain,
                &plane,
                &plane.natural_uv_domain(),
                1e-6,
            )
            .unwrap()
            .unwrap();
            assert_eq!(section.curve_types, [TsectCurveType::Crossing]);
            let c = &section.curves_3d[0];
            let iv = c.natural_interval();
            for f in [0.0, 0.5, 1.0] {
                let t = 0.25 + 0.5 * f;
                let expected = Vec3::new(2.0 * t - 1.0, 0.5 + 2.0 * t * (1.0 - t), 0.0);
                assert!(
                    c.evaluate_point(&k, iv.evaluate(f))
                        .unwrap()
                        .distance(expected)
                        < 1e-12
                );
            }
        }
        // Both profiles still lie in parallel planes, but their middle poles
        // now move by a different vector than their endpoints (a twisted loft).
        let defers = |rows: &[Vec<CPoint>]| {
            let loft = make(rows);
            spline_section::intersect(
                &k,
                &loft,
                &loft.natural_uv_domain(),
                &plane,
                &plane.natural_uv_domain(),
                1e-6,
            )
            .unwrap()
            .is_none()
        };
        let mut twisted = rows.clone();
        twisted[1][1].y += 1e-10;
        assert!(defers(&twisted));
        // The profiles can also remain translates but leave their respective planes.
        for row in &mut rows {
            row[1].z += 0.125;
        }
        assert!(defers(&rows));
    }

    /// A spline wall turned off level, cut square to its rulings by a plane turned with it: the
    /// turn's rounding leaves the net's rows a hair off their heights, and the section is still
    /// the isocurve with the profile's own knots, not a curve fitted along it. A row off its
    /// height, or off the translate, by more than rounding still defers.
    #[test]
    fn a_turned_walls_square_section_keeps_the_profiles_knots() {
        use crate::nurbs::math::CPoint;
        use crate::surface::plane::spline_section;

        let k = Kernel::default();
        let profile = [
            (0.0, -80.0),
            (100.0, 90.0),
            (300.0, -130.0),
            (450.0, 60.0),
            (600.0, -40.0),
        ];
        let knots = [0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
        let mut uneven = 0;
        for degrees in [1.0_f64, 37.0, 73.0, 118.0, 160.0] {
            for axis in [
                Vec3::new(1.0, 2.0, 3.0),
                Vec3::new(-2.0, 1.0, 0.5),
                Vec3::new(0.3, -1.0, 7.0),
            ] {
                let axis = axis.unitize().unwrap();
                let angle = degrees.to_radians();
                let (sin, cos) = (det::sin(angle), det::cos(angle));
                let turn =
                    |p: Vec3| p * cos + axis.cross(p) * sin + axis * (axis.dot(p) * (1.0 - cos));
                let up = turn(Vec3::Z);
                let row = |z: f64| -> Vec<CPoint> {
                    profile
                        .map(|(x, y)| CPoint::from_point(turn(Vec3::new(x, y, z))))
                        .to_vec()
                };
                let rows = [row(0.0), row(300.0)];
                let make = |rows: &[Vec<CPoint>]| {
                    let ruling = [0.0, 0.0, 300.0, 300.0];
                    BSplineSurface::from_data(1, 4, 1, 3, 3, 8, rows, &ruling, &knots).unwrap()
                };
                let box_ = Extent2d::from_bounds(-2000.0, -2000.0, 2000.0, 2000.0);
                let plane = Plane::new(
                    turn(Vec3::new(0.0, 0.0, 150.0)),
                    turn(Vec3::X),
                    turn(Vec3::Y),
                    Vec2::new(1.0, 1.0),
                    &box_,
                );
                let cut = |rows: &[Vec<CPoint>]| {
                    let wall = make(rows);
                    let domain = wall.natural_uv_domain();
                    spline_section::intersect(&k, &wall, &domain, &plane, &box_, 1e-6).unwrap()
                };
                let section = cut(&rows).unwrap();
                assert_eq!(section.curve_types, [TsectCurveType::Crossing]);
                let c = &section.curves_3d[0];
                let CurveKind::BSpline(spline) = c.kind() else {
                    panic!("the section is the wall's isocurve");
                };
                let net = spline.gw_nurb().unwrap();
                assert_eq!((net.degree(), net.knots()), (3, &knots[..]));
                for (p, (x, y)) in net.cpts().iter().zip(profile) {
                    let expected = turn(Vec3::new(x, y, 150.0));
                    assert!(Vec3::new(p.x, p.y, p.z).distance(expected) < 1e-11);
                }
                let origin = plane.position().origin();
                let normal = plane.position().z_axis();
                let height = |p: &CPoint| (Vec3::new(p.x, p.y, p.z) - origin).dot(normal);
                #[allow(clippy::float_cmp)] // whether the turn's rounding shows at all
                if rows[1].iter().any(|p| height(p) != height(&rows[1][0])) {
                    uneven += 1;
                }
                // The end of a row 1e-9 off its height, and off the translate along the row.
                for off in [up, turn(Vec3::X)] {
                    let mut bent = rows.clone();
                    let p = &mut bent[1][4];
                    *p = CPoint::from_point(Vec3::new(p.x, p.y, p.z) + off * 1e-9);
                    assert!(cut(&bent).is_none());
                }
            }
        }
        assert!(
            uneven > 10,
            "the turns must leave the rows uneven: {uneven}"
        );
    }

    /// A turned wall whose isocurve is no edge's curve is left to the general way: a profile with
    /// a kink, one with a bend far too tight for its length, and one of more waves than the walk
    /// round a face's edges steps along. The same walls without those keep their isocurve.
    #[test]
    fn a_turned_wall_with_a_kink_a_tight_bend_or_many_waves_defers() {
        use crate::nurbs::math::CPoint;
        use crate::surface::plane::spline_section;

        let k = Kernel::default();
        let axis = Vec3::new(1.0, 2.0, 3.0).unitize().unwrap();
        let angle = 37.0_f64.to_radians();
        let (sin, cos) = (det::sin(angle), det::cos(angle));
        let turn = |p: Vec3| p * cos + axis.cross(p) * sin + axis * (axis.dot(p) * (1.0 - cos));
        let box_ = Extent2d::from_bounds(-2000.0, -2000.0, 2000.0, 2000.0);
        let plane = Plane::new(
            turn(Vec3::new(0.0, 0.0, 2.0)),
            turn(Vec3::X),
            turn(Vec3::Y),
            Vec2::new(1.0, 1.0),
            &box_,
        );
        // cubic pieces from point to point, each `lean` high a third of the way from its ends
        let has_section = |points: &[(f64, f64)], lean: f64| {
            let (&(first, _), pieces) = (points.first().unwrap(), points.len() - 1);
            let mut profile = vec![*points.first().unwrap()];
            let mut knots = vec![first; 4];
            for w in points.windows(2) {
                let [(x, y), (u, v)] = [w[0], w[1]];
                let third = (u - x) / 3.0;
                profile.extend([(x + third, y + lean), (u - third, v + lean), (u, v)]);
                knots.extend([u; 3]);
            }
            knots.push(knots[knots.len() - 1]);
            let row = |z: f64| -> Vec<CPoint> {
                let place = |&(x, y): &(f64, f64)| turn(Vec3::new(x, y, z));
                profile.iter().map(place).map(CPoint::from_point).collect()
            };
            let last = 3 * pieces;
            let ruling = [0.0, 0.0, 5.0, 5.0];
            let rows = [row(0.0), row(5.0)];
            let wall =
                BSplineSurface::from_data(1, last, 1, 3, 3, last + 4, &rows, &ruling, &knots)
                    .unwrap();
            let domain = wall.natural_uv_domain();
            spline_section::intersect(&k, &wall, &domain, &plane, &box_, 1e-6)
                .unwrap()
                .is_some()
        };
        let waves = |halves: u32, high: f64| -> Vec<(f64, f64)> {
            let point = |i: u32| (1.5 * f64::from(i), if i % 2 == 0 { 0.0 } else { high });
            (0..=halves).map(point).collect()
        };
        // level at every point, so smooth there; `lean` makes a corner of it
        assert!(has_section(&waves(4, 3.0), 0.0));
        assert!(!has_section(&waves(4, 3.0), 1.0));
        // 400 mm up in 1.5 mm: the crest's radius is a thousandth of a millimetre
        assert!(!has_section(&waves(4, 400.0), 0.0));
        assert!(has_section(&waves(20, 3.0), 0.0));
        assert!(!has_section(&waves(21, 3.0), 0.0));
    }

    /// #22808: multi-span degree-1 translated closed spline extrusion (such as a periodic
    /// spline wall extended during `local_operation` face offset): the exact isocurve and
    /// both UV curves are extracted in both UV orders, both strictly inside a span and at an
    /// interior knot, while non-monotone heights and open multi-span surfaces defer to
    /// general SSI.
    #[test]
    fn multi_span_translated_spline_rows_give_one_section_in_either_parameter_direction() {
        use crate::nurbs::math::CPoint;
        use crate::surface::plane::spline_section;

        let k = Kernel::default();
        let plane = rect();
        let closed_row = |z, shift| {
            [
                (1.0, shift),
                (0.0, 1.0 + shift),
                (-1.0, shift),
                (1.0, shift),
            ]
            .map(|(x, y)| CPoint::from_point(Vec3::new(x, y, z)))
            .to_vec()
        };
        let multi_rows = vec![
            closed_row(-2.0, 0.0),
            closed_row(0.0, 0.5),
            closed_row(4.0, 1.5),
        ];
        let mut multi = BSplineSurface::from_data(
            2,
            3,
            1,
            2,
            4,
            6,
            &multi_rows,
            &[0.0, 0.0, 1.0, 3.0, 3.0],
            &[0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let lifted_dom = Extent2d::from_bounds(-10.0, -10.0, 10.0, 10.0);
        let mut lifted = Plane::new(
            Vec3::new(0.0, 0.0, 2.0),
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &lifted_dom,
        );
        lifted.make_nurb().unwrap();
        let check_uvs =
            |sec: &SurfaceIntersection, surf: &BSplineSurface, pl: &Plane, expected_z: f64| {
                assert_eq!(sec.curve_types, [TsectCurveType::Crossing]);
                let c = &sec.curves_3d[0];
                let uv_s = sec.surface1_uv_curves[0].as_ref().unwrap();
                let uv_p = sec.surface2_uv_curves[0].as_ref().unwrap();
                let iv = c.natural_interval();
                for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
                    let s = iv.evaluate(t);
                    let p3 = c.evaluate_point(&k, s).unwrap();
                    assert!((p3.z - expected_z).abs() < 1e-12, "z={}", p3.z);
                    let uvs = uv_s.evaluate_point(&k, s).unwrap();
                    let lifted_s = surf.evaluate_point(Point2::new(uvs.x, uvs.y)).unwrap();
                    assert!(lifted_s.distance(p3) < 1e-12);
                    let uvp = uv_p.evaluate_point(&k, s).unwrap();
                    let lifted_p = pl.evaluate_point(Point2::new(uvp.x, uvp.y));
                    assert!(lifted_p.distance(p3) < 1e-12);
                }
            };
        for swap in [false, true] {
            if swap {
                multi.swap_uv().unwrap();
            }
            let dom = multi.natural_uv_domain();
            // Strictly inside the second linear span (z = 2 lies halfway between z = 0 and z = 4).
            let section = spline_section::intersect(&k, &multi, &dom, &lifted, &lifted_dom, 1e-6)
                .unwrap()
                .unwrap();
            check_uvs(&section, &multi, &lifted, 2.0);
            // Exactly at the interior knot (z = 0 lies on row 1).
            let at_knot = spline_section::intersect(
                &k,
                &multi,
                &dom,
                &plane,
                &plane.natural_uv_domain(),
                1e-6,
            )
            .unwrap()
            .unwrap();
            check_uvs(&at_knot, &multi, &plane, 0.0);
        }
        // Non-monotone multi-span heights (plane crosses twice) must defer.
        let folded_rows = vec![
            closed_row(-1.0, 0.0),
            closed_row(2.0, 0.5),
            closed_row(-1.0, 1.0),
        ];
        let folded = BSplineSurface::from_data(
            2,
            3,
            1,
            2,
            4,
            6,
            &folded_rows,
            &[0.0, 0.0, 1.0, 2.0, 2.0],
            &[0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
        )
        .unwrap();
        assert!(spline_section::intersect(
            &k,
            &folded,
            &folded.natural_uv_domain(),
            &plane,
            &plane.natural_uv_domain(),
            1e-6,
        )
        .unwrap()
        .is_none());
        // Open multi-span translated extrusions must defer to general SSI.
        let open_row = |z, shift| {
            [(-1.0, shift), (0.0, 1.0 + shift), (1.0, shift)]
                .map(|(x, y)| CPoint::from_point(Vec3::new(x, y, z)))
                .to_vec()
        };
        let open_multi = BSplineSurface::from_data(
            2,
            2,
            1,
            2,
            4,
            5,
            &[open_row(-2.0, 0.0), open_row(0.0, 0.5), open_row(4.0, 1.5)],
            &[0.0, 0.0, 1.0, 3.0, 3.0],
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        assert!(spline_section::intersect(
            &k,
            &open_multi,
            &open_multi.natural_uv_domain(),
            &lifted,
            &lifted_dom,
            1e-6,
        )
        .unwrap()
        .is_none());
    }

    /// Two triple knots 2e-9 apart leave four control points within 1e-7 of each other, a piece too
    /// short to be a curve. The section is the isocurve before it and the isocurve after it, each
    /// at its own points and parameters, 1e-7 apart. One triple knot, a true corner of the profile,
    /// and two that turn a corner together keep the isocurve as it is. Two double knots are no full
    /// breaks, so the general intersector traces that section.
    #[test]
    fn a_profile_with_two_breaks_a_hair_apart_loses_the_piece_between_them() {
        use crate::nurbs::math::CPoint;
        use crate::surface::plane::spline_section;

        let k = Kernel::default();
        let plane = rect();
        let section = |xy: &[(f64, f64)], knots: &[f64]| {
            let rows: Vec<Vec<CPoint>> = [-1.0, 1.0]
                .iter()
                .map(|&z| {
                    xy.iter()
                        .map(|&(x, y)| CPoint::from_point(Vec3::new(x, y, z)))
                        .collect()
                })
                .collect();
            let spline = BSplineSurface::from_data(
                1,
                xy.len() - 1,
                1,
                3,
                3,
                knots.len() - 1,
                &rows,
                &[0.0, 0.0, 1.0, 1.0],
                knots,
            )
            .unwrap();
            spline_section::intersect(
                &k,
                &spline,
                &spline.natural_uv_domain(),
                &plane,
                &plane.natural_uv_domain(),
                2.5e-7,
            )
            .unwrap()
        };
        let corner = [
            (-3.0, 0.0),
            (-2.0, 1.0),
            (-1.0, 1.0),
            (0.0, 0.0),
            (1.0, 1.0),
            (2.0, 1.0),
            (3.0, 0.0),
        ];
        assert!(section(&corner, &[0., 0., 0., 0., 0.5, 0.5, 0.5, 1., 1., 1., 1.]).is_some());
        // a smooth wall split twice, the middle piece 1e-7 long
        let hair = [
            (-3.0, 0.0),
            (-2.0, 1.0),
            (-1.0, 0.0),
            (0.0, 0.0),
            (3e-8, 0.0),
            (7e-8, 0.0),
            (1e-7, 0.0),
            (1.0, 0.0),
            (2.0, -1.0),
            (3.0, 0.0),
        ];
        let knots = [
            0.,
            0.,
            0.,
            0.,
            0.5,
            0.5,
            0.5,
            0.500_000_002,
            0.500_000_002,
            0.500_000_002,
            1.,
            1.,
            1.,
            1.,
        ];
        let holds_a_piece = |s: &SurfaceIntersection| {
            let CurveKind::BSpline(c) = s.curves_3d[0].kind() else {
                panic!("the section is a spline");
            };
            c.has_internal_pole(&k, 1e-7).unwrap()
        };
        let cut = section(&hair, &knots).unwrap();
        assert_eq!(cut.curves_3d.len(), 2);
        assert!(cut.deviations.iter().all(|&gap| gap < 1e-12));
        assert!(cut.surface1_uv_curves.iter().all(Option::is_some));
        assert!(cut.surface2_uv_curves.iter().all(Option::is_some));
        // the surface keeps two knots a little further apart than they are given here
        let parts = [0, 1].map(|part: usize| cut.curves_3d[part].natural_interval());
        assert!(parts[1].min() - parts[0].max() < 2e-8);
        // each part is one cubic Bezier piece, here at its ends and its middle: the left one's is
        // (-3 - 3 * 2 - 3 * 1 + 0) / 8 = -1.5 and 3 * 1 / 8 = 0.375, the right one's the same turned
        // about the origin, but for the 1e-7 its first point is off it
        for (part, share, x, y) in [
            (0, 0.0, -3.0, 0.0),
            (0, 0.5, -1.5, 0.375),
            (0, 1.0, 0.0, 0.0),
            (1, 0.0, 1e-7, 0.0),
            (1, 0.5, 1.5 + 1e-7 / 8.0, -0.375),
            (1, 1.0, 3.0, 0.0),
        ] {
            let at = parts[part].evaluate(share);
            let at = cut.curves_3d[part].evaluate_point(&k, at).unwrap();
            assert!(
                at.distance(Vec3::new(x, y, 0.0)) < 1e-12,
                "{part} {share}: {at:?}"
            );
        }
        let mut turned = hair;
        turned[7] = (1e-7, 1.0);
        assert!(holds_a_piece(&section(&turned, &knots).unwrap()));
        let double = [
            (-3.0, 0.0),
            (-2.0, 1.0),
            (0.0, 0.0),
            (3e-8, 0.0),
            (6e-8, 0.0),
            (9e-8, 0.0),
            (2.0, -1.0),
            (3.0, 0.0),
        ];
        let double_knots = [
            0.,
            0.,
            0.,
            0.,
            0.5,
            0.5,
            0.500_000_002,
            0.500_000_002,
            1.,
            1.,
            1.,
            1.,
        ];
        assert!(section(&double, &double_knots).is_none());
    }

    #[test]
    fn a_section_with_an_isolated_endpoint_and_a_crossing_defers_to_the_full_intersector() {
        use crate::nurbs::math::CPoint;
        use crate::surface::plane::spline_section;

        let k = Kernel::default();
        let plane = rect();
        // The quadratic (t, t(1/2-t)) lies in y <= 0 at t=0 and over [1/2,1].
        let rows = [-1.0, 1.0].map(|z| {
            [(0.0, 0.0), (0.5, 0.25), (1.0, -0.5)]
                .map(|(x, y)| CPoint::from_point(Vec3::new(x, y, z)))
                .to_vec()
        });
        let spline = BSplineSurface::from_data(
            1,
            2,
            1,
            2,
            3,
            5,
            &rows,
            &[0., 0., 1., 1.],
            &[0., 0., 0., 1., 1., 1.],
        )
        .unwrap();
        let section = spline_section::intersect(
            &k,
            &spline,
            &spline.natural_uv_domain(),
            &plane,
            &Extent2d::from_bounds(-1., -2., 2., 0.),
            1e-6,
        )
        .unwrap();
        assert!(
            section.is_none(),
            "a crossing alone would lose the endpoint contact"
        );
    }

    #[test]
    fn spline_sections_distinguish_a_thin_plane_patch_from_a_failed_boundary_solve() {
        use crate::nurbs::math::CPoint;
        use crate::surface::surface::p2::base_global_surface_intersect;

        let k = Kernel::default();
        let rows = [-1.0, 1.0].map(|z| {
            [(-1.0, 0.0), (0.0, 1.0), (1.0, 0.0)]
                .map(|(x, y)| CPoint::from_point(Vec3::new(x, y, z)))
                .to_vec()
        });
        let spline = BSplineSurface::from_data(
            1,
            2,
            1,
            2,
            3,
            5,
            &rows,
            &[0., 0., 1., 1.],
            &[0., 0., 0., 1., 1., 1.],
        )
        .unwrap();
        let domain = spline.natural_uv_domain();
        let loft = Surface::from(spline);
        let plane = Surface::from(rect());
        // Both horizontal sides meet the parabola at its ends within tolerance.
        let thin = loft
            .global_surface_intersect(
                &k,
                &domain,
                &plane,
                &Extent2d::from_bounds(-1., 0., 1., 1e-14),
                [false; 2],
                Some(1e-6),
                None,
            )
            .unwrap();
        assert!(!thin.curve_types.is_empty());
        assert!(thin
            .curve_types
            .iter()
            .all(|kind| *kind == TsectCurveType::Touching));
        // A non-finite upper boundary prevents the section's curve solver from building
        // its cache. Both surface orders must defer to the general intersector.
        let plane_domain = Extent2d::from_bounds(-1., 0., 1., f64::NAN);
        for (first, first_domain, second, second_domain) in [
            (&loft, &domain, &plane, &plane_domain),
            (&plane, &plane_domain, &loft, &domain),
        ] {
            let section = first
                .global_surface_intersect(
                    &k,
                    first_domain,
                    second,
                    second_domain,
                    [false; 2],
                    Some(1e-6),
                    None,
                )
                .unwrap();
            let general = base_global_surface_intersect(
                &k,
                first,
                first_domain,
                second,
                second_domain,
                [false; 2],
                Some(1e-6),
                None,
            )
            .unwrap();
            assert!(general.curve_types.contains(&TsectCurveType::Crossing));
            assert_eq!(section.curve_types, general.curve_types);
        }
    }

    fn skewed_bilinear(domain: Extent2d, shear: f64) -> BSplineSurface {
        let dx = 40.0 * shear;
        let mut surface = BSplineSurface::create_bilinear_surface(
            Vec3::ZERO,
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(dx, 40.0, 0.0),
            Vec3::new(2.0 + dx, 40.0, 0.0),
        )
        .unwrap();
        surface.reparameterize(&domain).unwrap();
        surface
    }

    fn rect() -> Plane {
        let mut p = Plane::new(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-5.0, -3.0, 5.0, 3.0),
        );
        p.make_nurb().unwrap();
        p
    }

    fn dom() -> Extent2d {
        Extent2d::from_bounds(-5.0, -3.0, 5.0, 3.0)
    }

    #[test]
    fn offset_moves_along_normal() {
        let k = &Kernel::default();
        let p = rect().create_offset_surface(k, 2.0).unwrap();
        assert_eq!(p.position().origin(), Vec3::new(0.0, 0.0, 2.0));
        assert_eq!(p.step_uv_domain(), dom());
    }

    #[test]
    fn transform_rejects_anisotropic_scale() {
        let k = &Kernel::default();
        let mut p = rect();
        let e = p
            .transform(k, &Axis2Placement::IDENTITY, Some(Vec3::new(2.0, 1.0, 1.0)))
            .unwrap_err();
        assert_eq!(e.sm_status(), Some(crate::error::SM_ERR));
        assert_eq!(e.surface_failure(), Some(&SurfaceFailure::ScaleNotUniform));
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        // a uniform zero scale collapses the plane: the caller's scale too, not a defect
        let e = rect()
            .transform(k, &Axis2Placement::IDENTITY, Some(Vec3::ZERO))
            .unwrap_err();
        assert_eq!(e.sm_status(), Some(crate::error::SM_ERR));
        assert_eq!(e.surface_failure(), Some(&SurfaceFailure::ScaleNotUniform));
        assert!(!e.is_defect());
        // a uniform scale that takes the tangents below the surface's derivative limit (the
        // evaluation's error is the cause) or past the largest square leaves a plane the
        // planarity test cannot measure: degenerate, not a defect
        for factor in [1e-13, 1e-9, 1e-200, 1e200] {
            let e = rect()
                .transform(
                    k,
                    &Axis2Placement::IDENTITY,
                    Some(Vec3::new(factor, factor, factor)),
                )
                .unwrap_err();
            assert_eq!(e.sm_status(), Some(crate::error::SM_ERR), "{factor:e}");
            assert_eq!(
                e.surface_failure(),
                Some(&SurfaceFailure::PlaneTangentUnmeasurable),
                "{factor:e}: {e:?}"
            );
            // the evaluation's refusal of tangents below the derivative limit is the cause;
            // tangents of 1e-9 evaluate but their normal's square is below the kernel's zero
            // squared, and huge ones evaluate with squares that overflow
            assert_eq!(e.cause().is_some(), factor < 1e-10, "{factor:e}: {e:?}");
            assert_eq!(e.kind(), crate::error::ErrorKind::Degenerate, "{factor:e}");
            assert!(!e.is_defect(), "{factor:e}");
        }
        // tangents of 1e-5, whose normal's square is 1e-20, still scale
        let mut q = rect();
        q.transform(
            k,
            &Axis2Placement::IDENTITY,
            Some(Vec3::new(1e-5, 1e-5, 1e-5)),
        )
        .unwrap();
        let mut q = rect();
        q.transform(k, &Axis2Placement::IDENTITY, Some(Vec3::new(2.0, 2.0, 2.0)))
            .unwrap();
        let o = q.evaluate_point(Point2::new(5.0, 3.0));
        assert!((o - Vec3::new(10.0, 6.0, 0.0)).length() < 1e-12);
    }

    #[test]
    fn trim_with_domain_checks_containment() {
        let mut p = rect();
        let e = p
            .trim_with_domain(&Extent2d::from_bounds(-6.0, 0.0, 1.0, 1.0))
            .unwrap_err();
        assert_eq!(e.sm_status(), Some(crate::error::SM_ERR));
        assert_eq!(
            e.surface_failure(),
            Some(&SurfaceFailure::TrimDomainOutside)
        );
        p.trim_with_domain(&Extent2d::from_bounds(-1.0, 0.0, 1.0, 1.0))
            .unwrap();
        assert_eq!(
            p.step_uv_domain(),
            Extent2d::from_bounds(-1.0, 0.0, 1.0, 1.0)
        );
    }

    #[test]
    fn recognises_bilinear_plane() {
        let k = &Kernel::default();
        let s = BSplineSurface::create_bilinear_surface(
            Vec3::ZERO,
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(0.0, 3.0, 0.0),
            Vec3::new(2.0, 3.0, 0.0),
        )
        .unwrap();
        let p = Plane::is_nurb_surface_plane(k, &s, 1.0).unwrap().unwrap();
        assert!(p.base().gw_nurb().is_some());
        let twisted = BSplineSurface::create_bilinear_surface(
            Vec3::ZERO,
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(0.0, 3.0, 0.0),
            Vec3::new(2.0, 3.0, 1.0),
        )
        .unwrap();
        assert!(Plane::is_nurb_surface_plane(k, &twisted, 1.0)
            .unwrap()
            .is_none());
    }

    #[test]
    fn plane_origin_after_axes_is_domain_local() {
        const SHEAR: f64 = 3.2e-8;
        let k = Kernel::default();
        let domain_cases = [
            Extent2d::from_bounds(2.0, 4.0, 3.0, 5.0),
            Extent2d::from_bounds(2.0, -5.0, 3.0, -4.0),
        ];

        for domain in domain_cases {
            let surface = skewed_bilinear(domain, SHEAR);
            assert_eq!(surface.natural_uv_domain(), domain);
            let lower_uv = domain.min();
            let upper_uv = domain.max();
            let expected_lower = surface.evaluate_point(lower_uv).unwrap();

            let plane = Plane::is_nurb_surface_plane(&k, &surface, 1.0)
                .unwrap()
                .unwrap();
            assert_eq!(plane.natural_uv_domain(), domain);
            assert_eq!(plane.step_uv_domain(), domain);
            assert!((plane.uv_scale().x - 2.0).abs() < 1.0e-12);
            assert!((plane.uv_scale().y - 40.0).abs() < 1.0e-12);
            // Upstream's corner was `-v_min * 40 * SHEAR` off along X (5.12e-6 and
            // -6.4e-6 here); along the final axes the lower corner is on the surface.
            assert!(plane.evaluate_point(lower_uv).distance(expected_lower) < 1.0e-10);
            assert!(plane
                .position()
                .x_axis()
                .is_perpendicular_to(plane.position().y_axis(), 1.0e-10));
            assert!((plane.position().x_axis().length() - 1.0).abs() < 1.0e-12);
            assert!((plane.position().y_axis().length() - 1.0).abs() < 1.0e-12);

            // The upper corner is off by the patch's own span times the shear, the
            // limit of an orthogonal plane on a sheared parameterisation.
            let expected_upper = surface.evaluate_point(upper_uv).unwrap();
            let upper_residual = plane.evaluate_point(upper_uv) - expected_upper;
            assert!((upper_residual.x + 40.0 * SHEAR).abs() < 1.0e-12);
            assert!(upper_residual.y.abs() < 1.0e-12);
        }

        // With a zero minimum the origin is the surface's (0, 0) point.
        let zero_domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let surface = skewed_bilinear(zero_domain, SHEAR);
        let plane = Plane::is_nurb_surface_plane(&k, &surface, 1.0)
            .unwrap()
            .unwrap();
        let corner = surface.evaluate_point(zero_domain.min()).unwrap();
        assert!(plane.position().origin().distance(corner) < 1.0e-12);

        // An already orthogonal frame reproduces the surface at both corners.
        let orthogonal_domain = Extent2d::from_bounds(2.0, 4.0, 3.0, 5.0);
        let orthogonal = skewed_bilinear(orthogonal_domain, 0.0);
        let plane = Plane::is_nurb_surface_plane(&k, &orthogonal, 1.0)
            .unwrap()
            .unwrap();
        for uv in [orthogonal_domain.min(), orthogonal_domain.max()] {
            let expected = orthogonal.evaluate_point(uv).unwrap();
            assert!(plane.evaluate_point(uv).distance(expected) < 1.0e-12);
        }
    }

    #[test]
    fn plane_plane_intersections() {
        let k = &Kernel::default();
        let a = Plane::from_normal(Vec3::ZERO, Vec3::Z);
        let b = Plane::from_normal(Vec3::new(1.0, 0.0, 0.0), Vec3::X);
        let d = Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0);
        let (more, x, warning) = a.intersect_with_plane(k, &d, &b, &d, None).unwrap();
        assert_eq!(warning, None);
        assert!(!more);
        assert_eq!(x.curves_3d.len(), 1);
        assert_eq!(x.curve_types, vec![TsectCurveType::Crossing]);
        assert!(x.surface1_uv_curves.iter().all(Option::is_none));

        // bounded crossing
        let mut c = Plane::new(
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::Y,
            Vec3::Z,
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-4.0, -2.0, 4.0, 2.0),
        );
        c.make_nurb().unwrap();
        let (_, x, _) = rect()
            .intersect_with_plane(k, &dom(), &c, &c.step_uv_domain(), None)
            .unwrap();
        assert_eq!(x.curves_3d.len(), 1);

        // coincident planes need the general intersector, parallel ones give nothing
        let (more, x, _) = rect()
            .intersect_with_plane(k, &dom(), &rect(), &dom(), None)
            .unwrap();
        assert!(more && x.curves_3d.is_empty());
        let r = rect();
        let (more, _, _) = r.intersect_with_plane(k, &dom(), &r, &dom(), None).unwrap();
        assert!(!more);
    }

    /// The plane/plane intersection's near-singular warning (upstream `SM_ERR_WARNING`)
    /// comes back with the result, and a caller that stops on it
    /// (`GlobalSurfaceIntersect`, the fillet's planar case, which ignores the error)
    /// gets the status it got before.
    #[test]
    fn issue_15020_the_near_singular_warning_reaches_the_callers_that_stop_on_it() {
        let e = stop_on_warning((
            false,
            SurfaceIntersection::default(),
            Some(PlaneIntersectWarning::NearlySingular),
        ))
        .unwrap_err();
        assert_eq!(e.sm_status(), Some(SM_ERR_WARNING));
        assert_eq!(e.upstream_status(), Some(SM_ERR_WARNING));
        assert_eq!(e.operation(), OP_PP);
        assert_eq!(e.entity(), None);
        assert_eq!(e.kind(), crate::error::ErrorKind::Failed);
        assert_eq!(
            e.surface_failure(),
            Some(&SurfaceFailure::PlanesLineNearlySingular)
        );
        assert!(e.is_status_answer());
        assert!(ignored(Err::<(), _>(e)).unwrap().is_none());

        // without a warning the result passes through
        let k = &Kernel::default();
        let a = Plane::from_normal(Vec3::ZERO, Vec3::Z);
        let b = Plane::from_normal(Vec3::new(1.0, 0.0, 0.0), Vec3::X);
        let d = Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0);
        let r = a.intersect_with_plane(k, &d, &b, &d, None).unwrap();
        assert_eq!(r.2, None);
        let (more, x) = stop_on_warning(r).unwrap();
        assert!(!more);
        assert_eq!(x.curves_3d.len(), 1);
    }

    #[test]
    fn clipping_preserves_a_large_arc_on_a_short_parameter_interval() {
        let k = Kernel::default();
        let interval = Extent1d::from_min_max(0.999_999_999_998_075_2, 1.0);
        let mut arc = Ellipse::new_circle(
            &k,
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Extent1d::from_min_max(0.0, 90.0),
            2.0,
            &EllipseOptions::default(),
        )
        .unwrap();
        arc.edit_parameterization(&k, &interval, true, None)
            .unwrap();
        let curve = Curve::from(arc);
        let output = rect()
            .trim_curve_to_plane_domain(&k, &dom(), &curve, 1e-6)
            .unwrap();
        assert_eq!(output.len(), 1);
        assert_eq!(output[0].natural_interval(), interval);
        for t in [interval.min(), interval.mid(), interval.max()] {
            assert_eq!(
                output[0].evaluate_point(&k, t).unwrap(),
                curve.evaluate_point(&k, t).unwrap()
            );
        }
        assert!(!output[0].is_degenerate(&k, 1e-6, None).unwrap());
    }

    #[test]
    fn clipping_keeps_the_size_of_signed_analytic_geometry() {
        let k = Kernel::default();
        let plane = rect();
        for sign in [-1.0, 1.0] {
            let circle = Curve::from(
                Ellipse::new_circle(
                    &k,
                    Vec3::ZERO,
                    Vec3::X,
                    Vec3::Y,
                    Extent1d::from_min_max(0.0, 360.0),
                    sign * 2.0,
                    &EllipseOptions::default(),
                )
                .unwrap(),
            );
            let line = Curve::from(Line::bounded(
                Vec3::ZERO,
                Vec3::X,
                &Extent1d::from_min_max(-1.0, 1.0),
                &BoundedLineOptions {
                    scale: sign * 2.0,
                    ..BoundedLineOptions::default()
                },
            ));
            for curve in [line, circle] {
                let result = plane
                    .trim_curve_to_plane_domain(&k, &dom(), &curve, 1e-6)
                    .unwrap();
                assert_eq!(result.len(), 1);
                let interval = result[0].natural_interval();
                let a = result[0].evaluate_point(&k, interval.min()).unwrap();
                let b = result[0].evaluate_point(&k, interval.mid()).unwrap();
                assert!(a.distance(b) > 1.0, "the signed curve retains its extent");
            }
        }
    }

    #[test]
    fn clipping_retains_a_curve_at_the_extent_rounding_boundary() {
        let k = Kernel::default();
        let tolerance = 0.91;
        // The computed line extent is below 0.91. Its exact extent from the f64
        // inputs exceeds 0.91, so the curve must stay when the bound is uncertain.
        let line = Curve::from(Line::bounded(
            Vec3::ZERO,
            Vec3::X,
            &Extent1d::from_min_max(-0.3, 0.4),
            &BoundedLineOptions {
                scale: 1.3,
                ..BoundedLineOptions::default()
            },
        ));
        let circle = Curve::from(
            Ellipse::new_circle(
                &k,
                Vec3::ZERO,
                Vec3::X,
                Vec3::Y,
                Extent1d::from_min_max(0.0, 360.0),
                tolerance / 2.0,
                &EllipseOptions::default(),
            )
            .unwrap(),
        );
        for curve in [line, circle] {
            let output = rect()
                .trim_curve_to_plane_domain(&k, &dom(), &curve, tolerance)
                .unwrap();
            assert_eq!(output.len(), 1);
            assert!(matches!(
                output[0].kind(),
                CurveKind::Line(_) | CurveKind::Ellipse(_)
            ));
        }
    }

    #[test]
    fn zero_tolerance_trim_keeps_only_the_in_domain_arcs() {
        // #32305: a radius-4 circle about the origin crosses v = ±3 four times. At zero
        // tolerance the trim kept the whole circle, up to 1.0 outside the domain. It must
        // keep the arcs inside (the right one split at the circle's seam, at (4, 0)), as a
        // trim at a small positive tolerance does.
        let k = Kernel::default();
        let circle = Curve::from(
            Ellipse::new_circle(
                &k,
                Vec3::ZERO,
                Vec3::X,
                Vec3::Y,
                Extent1d::from_min_max(0.0, 360.0),
                4.0,
                &EllipseOptions::default(),
            )
            .unwrap(),
        );
        let pieces = rect()
            .trim_curve_to_plane_domain(&k, &dom(), &circle, 0.0)
            .unwrap();
        let reference = rect()
            .trim_curve_to_plane_domain(&k, &dom(), &circle, 1e-9)
            .unwrap();
        assert_eq!(
            pieces.len(),
            3,
            "the left arc and the right arc in two at the seam"
        );
        assert_eq!(pieces.len(), reference.len());
        for (piece, at_tol) in pieces.iter().zip(&reference) {
            let (a, b) = (piece.natural_interval(), at_tol.natural_interval());
            assert!((a.min() - b.min()).abs() < 1e-9 && (a.max() - b.max()).abs() < 1e-9);
        }
        for piece in &pieces {
            let ivl = piece.natural_interval();
            for i in 0..=64 {
                let t = ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / 64.0;
                let p = piece.evaluate_point(&k, t).unwrap();
                assert!(p.y.abs() <= 3.0 + 1e-9, "piece leaves the domain at {p:?}");
            }
        }
    }

    /// #33610: a circle tangent to a side of the domain from outside meets the domain in its
    /// tangent point only, a touch; one tangent from inside stays whole, and one clear of the
    /// domain gives nothing.
    #[test]
    fn a_circle_grazing_a_side_from_outside_is_a_touch() {
        let k = Kernel::default();
        let circle = |centre: Vec3, radius: f64| {
            Curve::from(
                Ellipse::new_circle(
                    &k,
                    centre,
                    Vec3::X,
                    Vec3::Y,
                    Extent1d::from_min_max(0.0, 360.0),
                    radius,
                    &EllipseOptions::default(),
                )
                .unwrap(),
            )
        };
        let tolerance = 1e-6;
        for (centre, touch) in [
            (Vec3::new(6.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0)),
            (Vec3::new(-6.0, 1.0, 0.0), Vec3::new(-5.0, 1.0, 0.0)),
            (Vec3::new(2.0, 4.0, 0.0), Vec3::new(2.0, 3.0, 0.0)),
            (Vec3::new(-1.0, -4.0, 0.0), Vec3::new(-1.0, -3.0, 0.0)),
        ] {
            let pieces = rect()
                .trim_curve_to_plane_domain(&k, &dom(), &circle(centre, 1.0), tolerance)
                .unwrap();
            assert_eq!(pieces.len(), 1, "{centre:?}");
            let ivl = pieces[0].natural_interval();
            for t in [ivl.min(), ivl.mid(), ivl.max()] {
                let p = pieces[0].evaluate_point(&k, t).unwrap();
                assert!(p.distance(touch) < tolerance, "{centre:?}: {p:?}");
            }
        }
        // tangent to a side at the domain's corner, crossing the other side there: one touch
        let corner = rect()
            .trim_curve_to_plane_domain(
                &k,
                &dom(),
                &circle(Vec3::new(-5.0, 4.0, 0.0), 1.0),
                tolerance,
            )
            .unwrap();
        assert_eq!(corner.len(), 1, "a touch at the corner, once");
        let ivl = corner[0].natural_interval();
        assert!(
            corner[0]
                .evaluate_point(&k, ivl.mid())
                .unwrap()
                .distance(Vec3::new(-5.0, 3.0, 0.0))
                < tolerance
        );
        // tangent to both long sides from inside: the whole circle
        let inside = rect()
            .trim_curve_to_plane_domain(&k, &dom(), &circle(Vec3::ZERO, 3.0), tolerance)
            .unwrap();
        assert_eq!(inside.len(), 1);
        assert!(!inside[0].is_degenerate(&k, tolerance, None).unwrap());
        // clear of the domain: nothing
        let clear = rect()
            .trim_curve_to_plane_domain(
                &k,
                &dom(),
                &circle(Vec3::new(7.0, 0.0, 0.0), 1.0),
                tolerance,
            )
            .unwrap();
        assert!(clear.is_empty());
    }

    /// #33610: a unit circle clipped to x = [0, 2], y = [-1, 1] is tangent to the top and
    /// bottom sides at (0, ±1), where it crosses the left side. Those grazes are the ends
    /// of the two kept arcs, so no point curve is made there: two arcs and nothing else.
    #[test]
    fn a_graze_at_a_kept_arc_end_is_no_touch() {
        let k = Kernel::default();
        let circle = Curve::from(
            Ellipse::new_circle(
                &k,
                Vec3::ZERO,
                Vec3::X,
                Vec3::Y,
                Extent1d::from_min_max(0.0, 360.0),
                1.0,
                &EllipseOptions::default(),
            )
            .unwrap(),
        );
        let tolerance = 1e-6;
        let domain = Extent2d::from_bounds(0.0, -1.0, 2.0, 1.0);
        let plane = rect();
        for (name, pieces) in [
            (
                "trim",
                plane
                    .trim_curve_to_plane_domain(&k, &domain, &circle, tolerance)
                    .unwrap(),
            ),
            (
                "joined",
                plane
                    .trim_curve_to_plane_domain_joined(&k, &domain, &circle, tolerance)
                    .unwrap(),
            ),
        ] {
            assert_eq!(pieces.len(), 2, "{name}: the two arcs only");
            for piece in &pieces {
                assert!(
                    !piece.is_degenerate(&k, tolerance, None).unwrap(),
                    "{name}: a point curve on a kept arc's end"
                );
                let ivl = piece.natural_interval();
                let mid = piece.evaluate_point(&k, ivl.mid()).unwrap();
                assert!(mid.x > 0.5, "{name}: {mid:?} is on the kept side");
            }
        }
    }

    /// #33610: the decision behind `a_graze_at_a_kept_arc_end_is_no_touch`, which depends
    /// there on where the solver's graze root rounds: a graze on a kept stretch's end, or
    /// within the tolerance of it, is on the output already; one on an earlier touch too;
    /// one clear of both is a new touch.
    #[test]
    fn a_graze_on_a_kept_end_or_a_touch_lies_on_the_output() {
        let tol = 1e-6;
        let top = Vec3::new(0.0, 1.0, 0.0);
        let bottom = Vec3::new(0.0, -1.0, 0.0);
        let kept_ends = [
            Vec3::new(1.0, 0.0, 0.0),
            top,
            bottom,
            Vec3::new(1.0, 0.0, 0.0),
        ];
        assert!(graze_lies_on_output(top, &[], &kept_ends, tol));
        assert!(graze_lies_on_output(
            Vec3::new(0.5e-6, -1.0, 0.0),
            &[],
            &kept_ends,
            tol
        ));
        assert!(graze_lies_on_output(bottom, &[bottom], &[], tol));
        assert!(!graze_lies_on_output(
            Vec3::new(5.0, 0.0, 0.0),
            &[top],
            &kept_ends,
            tol
        ));
        assert!(!graze_lies_on_output(top, &[], &[], tol));
    }

    #[test]
    fn clipped_sub_tolerance_tails_are_point_contacts() {
        let k = Kernel::default();
        let plane = rect();
        let tolerance = 1e-6;
        let line = Curve::from(
            Line::create_line_segment(
                3,
                Vec3::new(-10.0, 0.0, 0.0),
                Vec3::new(-5.0 + 1e-10, 0.0, 0.0),
                None,
            )
            .unwrap(),
        );
        let arc = Curve::from(
            Ellipse::new_circle(
                &k,
                Vec3::new(-5.0, 0.0, 0.0),
                -Vec3::X,
                Vec3::Y,
                Extent1d::from_min_max(0.0, 90.0 + 1e-8),
                2.0,
                &EllipseOptions::default(),
            )
            .unwrap(),
        );
        for curve in [line, arc] {
            let contacts = plane
                .trim_curve_to_plane_domain(&k, &dom(), &curve, tolerance)
                .unwrap();
            assert_eq!(contacts.len(), 1, "keep the boundary contact");
            let contact = &contacts[0];
            let interval = contact.natural_interval();
            let start = contact.evaluate_point(&k, interval.min()).unwrap();
            let end = contact.evaluate_point(&k, interval.max()).unwrap();
            assert_eq!(start, end, "a contact has no edge extent");
            assert!((start.x + 5.0).abs() < tolerance);
            assert_eq!(
                contact
                    .evaluate(&k, interval.evaluate(0.5), 1, false, false)
                    .unwrap()[1],
                Vec3::ZERO
            );
        }

        // Endpoint coincidence alone does not make a contact: retain the full
        // circle inside the rectangle, including its nonzero tangent.
        let circle = Curve::from(
            Ellipse::new_circle(
                &k,
                Vec3::ZERO,
                Vec3::X,
                Vec3::Y,
                Extent1d::from_min_max(0.0, 360.0),
                2.0,
                &EllipseOptions::default(),
            )
            .unwrap(),
        );
        let curves = plane
            .trim_curve_to_plane_domain(&k, &dom(), &circle, tolerance)
            .unwrap();
        assert_eq!(curves.len(), 1);
        assert!(!curves[0].is_degenerate(&k, tolerance, None).unwrap());
    }

    /// #41364: a circle through both top corners of the domain, 1e-7 past them, runs inside below
    /// them; one through a corner that only passes it by has no part in the domain.
    #[test]
    fn a_circle_through_two_corners_is_kept_between_them() {
        let k = Kernel::default();
        let domain = Extent2d::from_bounds(-5.0, 0.0, 5.0, 5.0);
        let mut p = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y, Vec2::new(1.0, 1.0), &domain);
        p.make_nurb().unwrap();
        let circle = |center: Point3, radius: f64, contact: f64| {
            let turn = Extent1d::from_min_max(125.0, 485.0);
            p.make_new_plane_ellipse_in_contact(
                &k,
                &domain,
                center,
                radius,
                radius,
                Vec3::X,
                Vec3::Y,
                &turn,
                1e-5,
                contact,
            )
            .unwrap()
        };
        for (y, over) in [(5.0001, 1e-7), (5.002, 1e-6), (5.0, 1e-7)] {
            let kept = circle(Point3::new(0.0, y, 0.0), 5.0 + over, 1e-5);
            assert_eq!(kept.len(), 1, "centre {y}, {over} wider");
            // its lowest point, to the depth an arc of a tenth of a degree has
            let lowest = (0..=3600)
                .map(|t| kept[0].evaluate_point(&k, f64::from(t) / 3600.0).unwrap().y)
                .fold(f64::INFINITY, f64::min);
            assert!(
                (lowest - (y - 5.0 - over)).abs() < 1e-5,
                "centre {y}: {lowest}"
            );
        }
        // past the corner (5, 5) alone, on its outside
        let beside = circle(Point3::new(10.0, 10.0, 0.0), 50.0_f64.sqrt() + 1e-7, 1e-5);
        assert!(beside.iter().all(|c| {
            let ends = [0.0, 0.3, 0.6].map(|t| c.evaluate_point(&k, t).unwrap());
            ends[0].distance(ends[1]) < 1e-2 && ends[0].distance(ends[2]) < 1e-2
        }));
    }

    #[test]
    fn trims_curves_lines_and_ellipses() {
        let k = Kernel::default();
        let p = rect();
        let seg = Curve::from(
            Line::create_line_segment(
                3,
                Vec3::new(-10.0, 0.0, 0.0),
                Vec3::new(10.0, 0.0, 0.0),
                None,
            )
            .unwrap(),
        );
        let cs = p
            .trim_curve_to_plane_domain(&k, &dom(), &seg, 1e-6)
            .unwrap();
        assert_eq!(cs.len(), 1);

        let (c, found) = p
            .make_new_plane_line(
                &dom(),
                Vec3::new(-10.0, 1.0, 0.0),
                Vec3::new(10.0, 1.0, 0.0),
                1e-6,
            )
            .unwrap();
        assert!(found && c.is_some());
        let (c, found) = p
            .make_new_plane_line(
                &dom(),
                Vec3::new(6.0, 1.0, 0.0),
                Vec3::new(8.0, 1.0, 0.0),
                1e-6,
            )
            .unwrap();
        assert!(!found && c.is_none());

        let full = Extent1d::from_min_max(0.0, 360.0);
        let inside = p
            .make_new_plane_ellipse(
                &k,
                &dom(),
                Vec3::ZERO,
                2.0,
                1.0,
                Vec3::X,
                Vec3::Y,
                &full,
                1e-6,
            )
            .unwrap();
        assert_eq!(inside.len(), 1);
        let crossing = p
            .make_new_plane_ellipse(
                &k,
                &dom(),
                Vec3::new(4.0, 0.0, 0.0),
                2.0,
                2.0,
                Vec3::X,
                Vec3::Y,
                &full,
                1e-6,
            )
            .unwrap();
        assert!(!crossing.is_empty());
        let point = p
            .make_new_plane_ellipse(
                &k,
                &dom(),
                Vec3::ZERO,
                0.0,
                0.0,
                Vec3::X,
                Vec3::Y,
                &full,
                1e-6,
            )
            .unwrap();
        assert_eq!(point.len(), 1);
    }

    /// A long ellipse (radii 100 and 1) whose major vertex is 5e-4 past the side x = 5 of
    /// the domain crosses that side twice: the cap past it is 100 - 99.9995 = 5e-4 deep,
    /// above both half the tolerance and the contact tolerance, so the section is cut at
    /// the side. A circle of the smaller radius through the same two crossings would sit
    /// only about 5e-6 past the side, which is what the cap's depth must not be taken as.
    /// The same ellipse 5e-6 past the side does touch it.
    #[test]
    fn a_long_ellipse_past_a_side_by_more_than_the_tolerance_is_cut_there() {
        let k = Kernel::default();
        let p = rect();
        let full = Extent1d::from_min_max(0.0, 360.0);
        let section = |past: f64, tol: f64, contact: f64| {
            p.make_new_plane_ellipse_in_contact(
                &k,
                &dom(),
                Vec3::new(5.0 + past - 100.0, 0.0, 0.0),
                100.0,
                1.0,
                Vec3::X,
                Vec3::Y,
                &full,
                tol,
                contact,
            )
            .unwrap()
        };
        let ends = |curves: &[Curve]| -> Vec<Point3> {
            curves
                .iter()
                .flat_map(|c| {
                    let ivl = c.natural_interval();
                    [ivl.min(), ivl.max()].map(|t| c.evaluate_point(&k, t).unwrap())
                })
                .collect()
        };
        // past by 5e-4: half the tolerance (5e-5) and the contact tolerance (1e-5) are
        // both below the cap, so the upper and the lower arc each run from the left side
        // to the right side, and nothing is kept past the right side
        for (tol, contact) in [(1e-4, 0.0), (1e-6, 1e-5)] {
            let ends = ends(&section(5e-4, tol, contact));
            let at = |x: f64| ends.iter().filter(|e| (e.x - x).abs() < 1e-9).count();
            assert_eq!(
                (ends.len(), at(-5.0), at(5.0)),
                (4, 2, 2),
                "tol {tol}, contact {contact}: {ends:?}"
            );
        }
        // past by 5e-6, under the contact tolerance: the ellipse touches the right side,
        // and the arc from the left side round the major vertex is kept whole (split at
        // the vertex, where its parameter starts)
        let ends = ends(&section(5e-6, 1e-6, 1e-5));
        let at = |x: f64| ends.iter().filter(|e| (e.x - x).abs() < 1e-9).count();
        assert_eq!(
            (ends.len(), at(-5.0), at(5.0 + 5e-6)),
            (4, 2, 2),
            "{ends:?}"
        );
    }

    /// The plane, requested domain and degree-1 B-spline of a `surface.plane_p2` golden
    /// `TrimCurve` case whose requested domain runs past the plane's own.
    fn past_own_case(
        o: [f64; 3],
        x: [f64; 3],
        y: [f64; 3],
        scale: [f64; 2],
        own: [f64; 4],
        cpts: &[[f64; 3]],
        knots: &[f64],
    ) -> (Plane, Curve) {
        use crate::nurbs::math::CPoint;
        let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
        let mut plane = Plane::new(
            v(o),
            v(x),
            v(y),
            Vec2::new(scale[0], scale[1]),
            &Extent2d::from_bounds(own[0], own[1], own[2], own[3]),
        );
        plane.make_nurb().unwrap();
        let pw: Vec<CPoint> = cpts
            .iter()
            .map(|q| CPoint::new(q[0], q[1], q[2], 1.0))
            .collect();
        let curve =
            BSplineCurve::from_data(3, pw.len() - 1, knots.len() - 1, 1, &pw, knots).unwrap();
        (plane, Curve::from(curve))
    }

    /// Trims `curve` to `dom` and checks the pieces against the requested domain clamped
    /// into the plane's own (where the boundary lines run): sampled along each piece,
    /// every point projects within `slack_uv` of that region; the pieces' intervals are
    /// in order and disjoint; and every curve sample more than `slack_uv` inside the
    /// region is in a piece. Returns the pieces' intervals.
    fn trim_keeps_exactly_the_region(
        plane: &Plane,
        dom: Extent2d,
        curve: &Curve,
        tol: f64,
        slack_uv: f64,
    ) -> Vec<[f64; 2]> {
        let k = Kernel::default();
        let own = plane.step_uv_domain();
        let region = Extent2d::from_points(own.clamp_point(dom.min()), own.clamp_point(dom.max()));
        let depth = |q: Point3| {
            let uv = plane.project_point_to_uv_domain(q);
            (uv.x - region.min().x)
                .min(region.max().x - uv.x)
                .min(uv.y - region.min().y)
                .min(region.max().y - uv.y)
        };
        let pieces = plane
            .trim_curve_to_plane_domain(&k, &dom, curve, tol)
            .unwrap();
        let ivls: Vec<[f64; 2]> = pieces
            .iter()
            .map(|p| [p.natural_interval().min(), p.natural_interval().max()])
            .collect();
        for (p, w) in pieces.iter().zip(&ivls) {
            for i in 0..=64 {
                let t = w[0] + (w[1] - w[0]) * f64::from(i) / 64.0;
                let q = p.evaluate_point(&k, t).unwrap();
                assert!(
                    depth(q) >= -slack_uv,
                    "{ivls:?}: t = {t} is {} outside",
                    -depth(q)
                );
            }
        }
        for pair in ivls.windows(2) {
            assert!(pair[0][1] <= pair[1][0], "overlapping pieces {ivls:?}");
        }
        let ivl = curve.natural_interval();
        for i in 0..=4096 {
            let t = ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / 4096.0;
            if depth(curve.evaluate_point(&k, t).unwrap()) > slack_uv {
                assert!(
                    ivls.iter().any(|w| w[0] <= t && t <= w[1]),
                    "t = {t} dropped: {ivls:?}"
                );
            }
        }
        ivls
    }

    #[test]
    fn issue_32270_a_trim_past_the_planes_domain_keeps_only_the_stretch_inside_it() {
        // `surface.plane_p2` gen0099: the plane's own domain ends at u = 1.6009, the
        // requested one at u = 2.1008. The curve crosses the clamped side at t = 0.43215
        // and its end, 0.93 past that side, was kept (classified against the request).
        let (plane, curve) = past_own_case(
            [-4.0, -0.5294544605043185, 7.5717618940076825],
            [1.0, 0.0, 0.0],
            [0.0, -0.7532335190079053, -0.657753195235848],
            [1.7423625996674648, 1.127066941561294],
            [
                -3.9215573627500717,
                6.090965504666794,
                1.6008288487933848,
                14.031358999986777,
            ],
            &[
                [
                    -2.7668224029283373,
                    -11.194707213013476,
                    -1.7415571484063044,
                ],
                [-0.9664805643209382, -6.9629744784989, 1.9537586564150198],
                [
                    -0.2785182034896212,
                    -12.071663349435132,
                    -2.5073498093234203,
                ],
            ],
            &[0.0, 0.0, 0.5, 1.0, 1.0],
        );
        let dom = Extent2d::from_bounds(
            -4.921557362750072,
            6.090965504666794,
            2.100828848793385,
            14.031358999986777,
        );
        // 1e-6 in 3D is under 1e-6 in u and v (both scales exceed 1)
        let ivls = trim_keeps_exactly_the_region(&plane, dom, &curve, 1e-6, 1e-6);
        assert_eq!(ivls.len(), 1, "{ivls:?}");
        assert!(
            (ivls[0][1] - 0.432_153_128_968_631_84).abs() < 1e-9,
            "{ivls:?}"
        );
    }

    #[test]
    fn issue_32270_a_plane_narrower_than_the_tolerance_reports_a_stretch_once() {
        // `surface.plane_p2` gen0045: the plane is a strip 1e-9 wide in u, the request
        // 1.5 wide. The curve runs to and fro along the strip within the tolerance of
        // both its long sides, whose coincident ranges overlap: the trim gave
        // [0.2162, 0.8717] twice and [0.2162, 0.8] once.
        let (plane, curve) = past_own_case(
            [-7.673284185446436, 1.0, 2.361333337460863],
            [
                -0.07558446526557686,
                -0.8076566983543954,
                0.5847885482922812,
            ],
            [
                0.9683111759836065,
                -0.1994511698872656,
                -0.15030867338861664,
            ],
            [1.0, 1.0],
            [9.040643442796586, 1.0, 9.040643443796586, 4.417901219996068],
            &[
                [-2.7699011566722875, -7.452478802139559, 6.780985387333013],
                [-4.00268792035274, -7.198551378187589, 6.972347985877828],
                [-4.940740262817355, -7.005332873898697, 7.117959651496452],
                [-4.236744701117591, -7.150340740014963, 7.008680070429417],
                [-4.653831587659791, -7.06442985809462, 7.073423490119097],
                [-3.049650923383421, -7.394856396415257, 6.824410286807627],
            ],
            &[0.0, 0.0, 0.2, 0.4, 0.6, 0.8, 1.0, 1.0],
        );
        let dom =
            Extent2d::from_bounds(8.040643442796586, 1.0, 9.540643443796586, 4.417901219996068);
        // the strip is narrower than the tolerance: a piece lies within it to 1e-6
        let ivls = trim_keeps_exactly_the_region(&plane, dom, &curve, 1e-6, 1e-6);
        assert!(!ivls.is_empty());
    }

    #[test]
    fn reads_binary_plane() {
        let mut bytes = Vec::new();
        for x in [
            0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, -5.0, -3.0, 5.0, 3.0, 1.0, 1.0,
        ] {
            bytes.extend_from_slice(&f64::to_ne_bytes(x));
        }
        for n in [1_i64, 1] {
            bytes.extend_from_slice(&n.to_ne_bytes());
        }
        for p in [1_i16, 1, 0] {
            bytes.extend_from_slice(&p.to_ne_bytes());
        }
        for x in [
            -5.0, -3.0, 0.0, -5.0, 3.0, 0.0, 5.0, -3.0, 0.0, 5.0, 3.0, 0.0, -5.0, -5.0, 5.0, 5.0,
            -3.0, -3.0, 3.0, 3.0,
        ] {
            bytes.extend_from_slice(&f64::to_ne_bytes(x));
        }
        let mut db = DatabaseReader::new();
        db.open_for_read(bytes.clone(), FileType::Binary);
        let p = Plane::read_from_db(&mut db, 30).unwrap();
        assert_eq!(p.step_uv_domain(), dom());
        let mut db = DatabaseReader::new();
        db.open_for_read(bytes[..100].to_vec(), FileType::Binary);
        assert!(Plane::read_from_db(&mut db, 30).is_err());
    }

    /// The plane's failures keep the operation, status and entity of the bare `Upstream`
    /// statuses they replace (a sample); their class is the cause's.
    #[test]
    fn typed_surface_failures_keep_their_upstream_answers() {
        use crate::error::surface::SurfaceFailure;
        use crate::error::ErrorKind;
        let samples: [(&'static str, SurfaceFailure, i32, ErrorKind); 3] = [
            (
                OP_XFORM,
                SurfaceFailure::ScaleNotUniform,
                crate::error::SM_ERR,
                ErrorKind::InvalidInput,
            ),
            (
                OP_PP,
                SurfaceFailure::PlanesLineNearlySingular,
                SM_ERR_WARNING,
                ErrorKind::Failed,
            ),
            (
                OP_TRIM,
                SurfaceFailure::TrimDomainOutside,
                crate::error::SM_ERR,
                ErrorKind::OutsideDomain,
            ),
        ];
        for (operation, failure, code, kind) in samples {
            let typed = SolidError::surface(operation, failure);
            let before = SolidError::Upstream {
                operation,
                code,
                entity: None,
            };
            assert_eq!(typed.sm_status(), before.sm_status(), "{typed:?}");
            assert_eq!(typed.upstream_status(), Some(code), "{typed:?}");
            assert_eq!(typed.kind(), kind, "{typed:?}");
            assert_eq!(typed.operation(), before.operation(), "{typed:?}");
            assert_eq!(typed.entity(), None, "{typed:?}");
            assert_eq!(typed.is_port_failure(), before.is_port_failure());
            assert_eq!(typed.is_status_answer(), before.is_status_answer());
            assert_eq!(typed.surface_failure(), Some(&failure));
        }
    }
}
