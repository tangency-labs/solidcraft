//! The surface validity checks (`AssertValid`): the base class `SmSurface` and its
//! virtual dispatch over the B-spline, plane, cone, cylinder, sphere, torus,
//! surface-of-revolution, surface-of-extrusion and curve-bounded overrides, with the predicates only
//! they use.
//!
//! Upstream: `source/SMLib/src/SmSurface.cpp`, `source/SMLib/src/SmBSplineSurface.cpp`,
//! `source/SMLib/src/SmNurbsSrf.cpp`, `source/SMLib/src/SmPlane.cpp`,
//! `source/SMLib/src/SmCone.cpp`, `source/SMLib/src/SmCylinder.cpp`,
//! `source/SMLib/src/SmSphere.cpp`, `source/SMLib/src/SmTorus.cpp`,
//! `source/SMLib/src/SmSurfOfRevolution.cpp`, `source/SMLib/src/SmSurfOfExtrusion.cpp`,
//! `source/SMLib/src/SmAxis2Placement.cpp`, `source/SMLib/src/SmCurveBoundedSurface.cpp`,
//! `source/SMLib/src/SmPointSet.cpp`, `source/SMLib/inc/SmAssertArray.h`.
//!
//! | Rust                                  | Upstream                                              |
//! |---------------------------------------|-------------------------------------------------------|
//! | [`Surface::assert_valid`]             | `SmSurface::AssertValid` (virtual)                    |
//! | [`Surface::assert_valid_with_face_context`] | `SmSurface::AssertValid` of a face's surface (`GetFace()` reached by its solves) |
//! | `surface_assert_valid` (private)      | `SmSurface::AssertValid`                              |
//! | `assert_test_surface1` .. `6` (private) | `sm_AssertTestSurface1`, `4`, `5`, `6`              |
//! | `b_spline_surface_assert_valid` (private) | `SmBSplineSurface::AssertValid`                   |
//! | `plane_assert_valid` (private)        | `SmPlane::AssertValid`                                |
//! | `cone_assert_valid` (private)         | `SmCone::AssertValid`                                 |
//! | `cylinder_assert_valid` (private)     | `SmCylinder::AssertValid`                             |
//! | `sphere_assert_valid` (private)       | `SmSphere::AssertValid`                               |
//! | `torus_assert_valid` (private)        | `SmTorus::AssertValid`                                |
//! | `surf_of_revolution_assert_valid` (private) | `SmSurfOfRevolution::AssertValid`               |
//! | `surf_of_extrusion_assert_valid` (private) | `SmSurfOfExtrusion::AssertValid`                 |
//! | `curve_bounded_surface_assert_valid` (private) | `SmCurveBoundedSurface::AssertValid`             |
//! | [`axis2_placement_assert_valid`]      | `SmAxis2Placement::AssertValid`                       |
//! | [`has_knot_multiplicity_greater_than_degree`] | `SmBSplineSurface::HasKnotMultiplicityGreaterThanDegree`, `sm_HasKnotMultiplicityGreaterThanDegree` |
//! | [`has_internal_pole`]                 | `SmBSplineSurface::HasInternalPole`                   |
//! | [`has_degenerate_control_point_row`]  | `SmBSplineSurface::HasDegenerateControlPointRow`      |
//! | `has_same_parameterization` (private) | `SmBSplineSurface::HasSameParameterization` (curve)   |
//! | [`grid_has_non_monotonic_points`]     | `SmPointGrid(...)`, `SmPointGrid::SetUpMonotonic`, `HasNonMonotonicPoints` |
//! | [`LEVEL_GIVEN`]                       | `SM_LEVEL_GIVEN`                                      |
//! | `wrapped` (private module)            | `SmOffsetSurface::AssertValid`, `SmSrfInVolume::AssertValid` |
//!
//! Deviations:
//! - **Closed control nets (#2683).** Both monotonicity walks compare their last
//!   direction with their first, completing the cycle upstream leaves open. The
//!   rounding-aware walk also closes across steps that carry no direction (WR-737).
//! - **Levels.** `level` is the `SmAssertTestLevel` value (`SM_LEVEL_0` .. `SM_LEVEL_2`,
//!   [`LEVEL_GIVEN`]). As the release build's report macros do, a test runs when
//!   `level >= ` its test level and `pTestRequests` is ignored; [`LEVEL_GIVEN`] skips
//!   the base-class calls but runs every test.
//! - **Report identities.** Reports name the surface by `key` (reporter and owner);
//!   the reporting type (`GetClassType()`, static) is the class whose method runs the
//!   test and the owner type string (`GetClassString()`, virtual) the surface's own
//!   class. The placement's reports (`m_vPosition.AssertValid`, its own object
//!   upstream) also name `key`: their reporting type differs, so they never collide
//!   with the surface's.
//! - **Context tests** (`SmSurfOfRevolution` 0, 1, `SmSurfOfExtrusion` 27 and
//!   `SmCurveBoundedSurface` 3..5) always
//!   hold: one kernel is the only context.
//! - **Generator owner** (`SmSurfOfRevolution` 14, `SmSurfOfExtrusion` 26): the
//!   generator is held by value, so it is owned by the surface unless its owner handle
//!   names another object. Upstream dereferences a missing generator there (and in
//!   `SmSurfOfExtrusion` 7 and 8); that is [`SolidError::InvalidInput`].
//! - **Angles** (`SmSurfOfExtrusion` 10, 12, 14, 16, 18, 20): a failed `AngleBetween`
//!   (a zero-length vector) is the angle `0` it writes, as upstream, which ignores its
//!   status. The `GlobalPropertyAnalysis` of tests 21 and 23 fails for a zero-length
//!   extrusion vector (its `LocalSolve` `SER`s the same `AngleBetween`); upstream
//!   ignores that status too and reads the solutions it reset on entry, so it is no
//!   solution found (`no_tangent_along`).
//! - **Warnings.** `SmBSplineSurface::AssertValid`'s repeated-end-control-point
//!   check only issues a `WARN`, so `HasRepeatedEndControlPoints` is not run.
//! - **Interior poles (WR-788).** Both knot walks decide from the active control
//!   points. Upstream's U-only Greville check can lie off the knot line and miss
//!   an iso span whose control points coincide exactly.
//! - **Undefined behaviour.** Index arithmetic of `HasInternalPole` that leaves the
//!   control net (unclamped knot vectors), the first/last polar angle of an empty
//!   table, missing iso boundaries and a continuity output `CalculateContinuities`
//!   never wrote are [`SolidError::InvalidInput`]. A failed `CalculateContinuities`
//!   (status ignored) answers the minimum continuity it had reached. In
//!   `SmSurfOfExtrusion::AssertValid` a `plane_point_distance` error is mapped to
//!   [`SolidError::InvalidInput`]: upstream would read `dDist` uninitialised there, which
//!   is unreachable, since `IsPlanar`'s normal is never longer than unit.
//! - **Statuses.** Upstream ignores the statuses of the evaluations and queries in
//!   these tests; the port propagates their errors (as `validation.rs` does; except
//!   the extrusion's `GlobalPropertyAnalysis`, see **Angles**), and a
//!   failed `MakeNurb` is ignored, as upstream.
//! - **Extrusion origin zero (WR-511, #1508).** Test 8 point-solves the origin with
//!   `SM_EFF_ZERO * (1 + origin.max_dimension())`, where upstream uses an unscaled
//!   `SM_EFF_ZERO`; that solve only.
//! - **Extrusion rounding.** Tests 5 and 9 allow the same zero at their own points, where
//!   upstream's limits do not know the coordinates: test 5 as an angle of the generator
//!   (`arc_angle_rounding`), test 9 as the distance it is.
//! - `SmSTEPSurface` has no override and runs the base check.
//! - **Contained checks.** Curve-bounded basis checks carry an explicit nesting
//!   counter bounded by `MAX_GEOMETRY_NESTING` (32; fixtures reach at most 3).
//!   Contained report keys are assigned in traversal order, distinct from the root
//!   even when its key is `u64::MAX`; callers accumulating checks can supply a
//!   contained-key resolver when accumulating independent geometry checks.
//!   Boundary curves are exact evaluation copies
//!   for the existing mutable virtual curve validator; lazily made NURBs on those
//!   copies are not retained by this const surface check.
//! - **Curve-bounded labels.** Upstream declares a six-entry table but omits this
//!   class from `SM_GetAssertLabelList`: failed test 0 uses the one-entry default
//!   table, and a failed test 1..5 with a report list reads past it. The port keeps
//!   that lookup for test 0 and labels tests 1..5 from the class's own table
//!   (`labels::CURVE_BOUNDED_SURFACE`, UB-273). With no report list,
//!   failed boundary checks return false normally, as upstream. At levels 0..2,
//!   the inherited base continuity test reads an unwritten output: this class uses
//!   the generic failing `GetKnots`. Continuities that cannot be computed fail test 4
//!   (WR-663, as the fork); `LEVEL_GIVEN` skips that base call.
//! - **Wrapping surfaces.** `SmOffsetSurface` and `SmSrfInVolume` are in the `wrapped`
//!   submodule (its own deviations); the latter calls `Volume::assert_valid`.
//! - **Face context.** Upstream's solves reach a face-owned surface's face through the
//!   surface (`smsurf_GetSurfaceCache` and `GetFace()`). The port's surfaces cannot,
//!   so a check of a face's surface takes the caller's face-aware cache context
//!   ([`Surface::assert_valid_with_face_context`]) and the solves of this surface
//!   (`SmOffsetSurface` test 2) run through it; contained surfaces (bases, a basis)
//!   are not face-owned and run without it.
//! - **Recursion.** A surface in a volume also recurses (into its base surface), after
//!   checking its owned geometry nests at most `MAX_GEOMETRY_NESTING` (32) deep.

use crate::math::det;
use std::borrow::Cow;
use std::collections::BTreeSet;

use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::p2::TANGENT_FIELD_TYPE;
use crate::curve::curve::p7::PropertyAnalysisOptions;
use crate::curve::curve::{Curve, CurveKind, CurvePropertyType};
use crate::error::nurbs::NurbsFailure;
use crate::error::{ignore_status, Result, SolidError};
use crate::geom::a_object;
use crate::geom::assert_array::labels::{
    AXIS2_PLACEMENT_TYPE, B_SPLINE_SURFACE_TYPE, CONE_TYPE, CRV_ON_SURF_TYPE, CYLINDER_TYPE,
    FACE_TYPE, OFFSET_SURFACE_TYPE, PLANE_TYPE, SPHERE_TYPE, SRF_IN_VOLUME_TYPE, SURFACE_TYPE,
    SURF_OF_EXTRUSION_TYPE, SURF_OF_REVOLUTION_TYPE, TORUS_TYPE, TORUS_WITH_SPINDLE_APEX,
};
use crate::geom::assert_array::{
    assert_label_list, AssertArray, AssertReport, AssertReportLabel, ObjectKey, ReportSpec,
};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::geom_utility::p1::{line_point_distance, plane_point_distance};
use crate::geom::geom_utility::p2::ContinuityType;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::solution_array::{OperandObject, SolutionType};
use crate::geom::tol::{
    approx_tol3d, approx_tol_3d, are_same, are_same_to_tol, contact_reach, is_degenerate_curve,
    is_zero, is_zero_to_tol, tol3d, xsect_tol_3d_from_zones, zone_tol_3d, zone_tol_3d_of_curve,
    SmallTopoType, ANG_TOL_DEG, ZONE_TOL_3D,
};
use crate::geom::vector3d::asin as sm_asin;
use crate::kernel::Kernel;
use crate::math::{
    max2, min2, rad_to_deg, Point2, Point3, Vec3, EFF_ZERO, EFF_ZERO_DEG, EFF_ZERO_RAD,
    EFF_ZERO_SQ, EFF_ZERO_SQRT, PI, UNDEF_DOUBLE,
};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::p1::ControlPointNet;
use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::knots::{KnotVector, Side};
use crate::nurbs::math::{gamma, UNIT};
use crate::offset::construction::bernstein::{Bernstein2, Binomials, Bounded, MAX_DEGREE};
use crate::surface::cone::Cone;
use crate::surface::distance_bound::{measurable, pieces_about};
use crate::surface::plane::Plane;
use crate::surface::sphere::Sphere;
use crate::surface::surf_of_extrusion::{CurveOrientType, SurfOfExtrusion};
use crate::surface::surf_of_revolution::SurfOfRevolution;
use crate::surface::torus::Torus;

use crate::topology::brep_cache::CacheObject;

use super::p1::SurfaceSolveContext;
use super::p2::{CURVE_BOUNDED_SURFACE_TYPE, MAX_GEOMETRY_NESTING};
use super::{Surface, SurfaceKind};

mod wrapped;

/// `SM_LEVEL_GIVEN`: run the tests of the called class only (base classes skipped).
pub const LEVEL_GIVEN: u8 = 4;

const OP: &str = "surface::surface::assert_valid";

/// `SmBoolean` reports go out with an undefined tolerance and value.
const UNDEF: f64 = UNDEF_DOUBLE;

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// The report state of one `AssertValid` run: the list (`pAList`), the surface's
/// identity, the level and the surface's class name (`GetClassString()`).
struct Reporter<'a> {
    list: Option<&'a mut AssertArray>,
    key: ObjectKey,
    level: u8,
    class_string: &'static str,
    /// The face-aware cache context of a face's surface and the handle naming the
    /// surface in it (see the module docs, **Face context**); `None` for a surface
    /// without face.
    face: Option<FaceSolve<'a>>,
}

/// The caller's face-aware cache context and the handle of the checked surface in it.
type FaceSolve<'a> = (
    &'a mut (dyn SurfaceSolveContext<CacheObject> + 'a),
    CacheObject,
);

impl Reporter<'_> {
    /// Whether the base-class call runs (`eTestLevel != SM_LEVEL_GIVEN`).
    fn bases(&self) -> bool {
        self.level != LEVEL_GIVEN
    }

    /// `SM_ASSERT_OBJ_VALUE_REPORT` / `SM_ASSERT_OBJ_BOOLEAN_REPORT` (release build):
    /// a test at `test_level` is skipped (passes) when `level < test_level`; a failed
    /// one adds a report of check `test` of class `class` (owner type `owner_type`,
    /// owner string `owner_string`) with `tol` and `val`.
    #[allow(clippy::too_many_arguments)]
    fn report_as(
        &mut self,
        class: i64,
        owner_type: i64,
        owner_string: &'static str,
        test: u64,
        test_level: u8,
        passed: bool,
        tol: f64,
        val: f64,
    ) -> Result<bool> {
        let labels = assert_label_list(class, 0);
        self.report_from(
            labels,
            class,
            owner_type,
            owner_string,
            test,
            test_level,
            passed,
            tol,
            val,
        )
    }

    /// [`Reporter::report_as`] with check `test` labelled from `labels` (not upstream:
    /// an opt-in check reporting from its class's extended table,
    /// [`AssertReport::with_labels`]).
    #[allow(clippy::too_many_arguments)]
    fn report_from(
        &mut self,
        labels: &'static [AssertReportLabel],
        class: i64,
        owner_type: i64,
        owner_string: &'static str,
        test: u64,
        test_level: u8,
        passed: bool,
        tol: f64,
        val: f64,
    ) -> Result<bool> {
        if self.level < test_level || passed {
            if let Some(l) = self.list.as_deref_mut() {
                l.set_last_add(false);
            }
            return Ok(true);
        }
        if let Some(l) = self.list.as_deref_mut() {
            let spec = ReportSpec {
                reporter: Some(self.key),
                test_index: test,
                test_class: class,
                owner: Some(self.key),
                owner_type,
                owner_type_string: Some(owner_string),
                other: None,
                other_type: 0,
                other_type_string: Some("NULL"),
                tol3d: tol3d(tol),
                value: val,
                list_index: 0,
                message: None,
            };
            l.add_unique_delete_duplicate(AssertReport::with_labels(spec, labels)?);
        }
        Ok(false)
    }

    /// [`Reporter::report_as`] about the surface (`SM_ASSERT_VALUE_REPORT` /
    /// `SM_ASSERT_BOOLEAN_REPORT` in the method of class `class`).
    fn report(
        &mut self,
        class: i64,
        test: u64,
        test_level: u8,
        passed: bool,
        tol: f64,
        val: f64,
    ) -> Result<bool> {
        let s = self.class_string;
        self.report_as(class, class, s, test, test_level, passed, tol, val)
    }
}

/// Per-call identities and depth for checks on owned geometry. No addresses or
/// global state participate in the identities of reports.
struct ContainedChecks<'a> {
    allocate: &'a mut dyn FnMut(u64) -> Result<ObjectKey>,
    root: ObjectKey,
    assigned: BTreeSet<ObjectKey>,
    ordinal: u64,
    depth: usize,
}

impl ContainedChecks<'_> {
    fn key(&mut self) -> Result<ObjectKey> {
        self.ordinal = self
            .ordinal
            .checked_add(1)
            .ok_or_else(|| invalid("contained report key space exhausted"))?;
        let key = (self.allocate)(self.ordinal)?;
        if key == self.root || !self.assigned.insert(key) {
            return Err(invalid(
                "contained report key duplicates another geometry key",
            ));
        }
        Ok(key)
    }
}

impl Surface {
    /// `AssertValid` (virtual, `SM_NO_WALK`; the walk argument is unused by every
    /// surface): the checks of this surface's class and, unless `level` is
    /// [`LEVEL_GIVEN`], of its base classes, reporting failures about the surface
    /// `key` into `list`. Returns `true` when every test that ran passed.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] for the surface kinds with their own unported check
    /// (curve bounded) and from callees; the
    /// errors of the evaluations and queries the tests run (statuses upstream
    /// ignores); [`SolidError::InvalidInput`] where upstream's behaviour is undefined
    /// (see the module docs).
    /// For a compound surface, contained keys are `key + ordinal` (wrapping),
    /// in traversal order. Reserve that range when accumulating independent checks,
    /// or use [`Surface::assert_valid_with_keys`] with the caller's identity map.
    pub fn assert_valid(
        &self,
        k: &Kernel,
        list: Option<&mut AssertArray>,
        level: u8,
        key: ObjectKey,
    ) -> Result<bool> {
        self.assert_valid_with_keys(k, list, level, key, &mut |ordinal| {
            Ok(ObjectKey(key.0.wrapping_add(ordinal)))
        })
    }

    /// Runs [`Surface::assert_valid`] with identities for contained geometry.
    ///
    /// `contained_key` receives each contained object's one-based traversal ordinal.
    /// It must return a distinct key for each ordinal, separate from `key` and the
    /// keys of other objects in the accumulating report list. Repeated checks of
    /// the same surface should resolve an ordinal to the same key. A curve's
    /// embedded polar converter also reserves an ordinal.
    ///
    /// # Errors
    ///
    /// Those of [`Surface::assert_valid`], the key callback, or `InvalidInput` for
    /// a repeated contained key or input-driven validity nesting deeper than 32.
    pub fn assert_valid_with_keys(
        &self,
        k: &Kernel,
        list: Option<&mut AssertArray>,
        level: u8,
        key: ObjectKey,
        contained_key: &mut dyn FnMut(u64) -> Result<ObjectKey>,
    ) -> Result<bool> {
        let mut walk = ContainedChecks {
            allocate: contained_key,
            root: key,
            assigned: BTreeSet::new(),
            ordinal: 0,
            depth: 0,
        };
        self.assert_valid_with_walk(k, list, level, key, &mut walk, None)
    }

    /// [`Surface::assert_valid_with_keys`] of a face's surface: the solves of the
    /// checks (`SmOffsetSurface` test 2's self-intersection) build their caches
    /// through `context`, in which `handle` names this surface, so they reach the
    /// face that owns it (upstream's `GetFace()`).
    ///
    /// # Errors
    ///
    /// Those of [`Surface::assert_valid_with_keys`] and of the context's cache
    /// preparation.
    pub fn assert_valid_with_face_context(
        &self,
        k: &Kernel,
        list: Option<&mut AssertArray>,
        level: u8,
        key: ObjectKey,
        contained_key: &mut dyn FnMut(u64) -> Result<ObjectKey>,
        context: &mut dyn SurfaceSolveContext<CacheObject>,
        handle: CacheObject,
    ) -> Result<bool> {
        let mut walk = ContainedChecks {
            allocate: contained_key,
            root: key,
            assigned: BTreeSet::new(),
            ordinal: 0,
            depth: 0,
        };
        self.assert_valid_with_walk(k, list, level, key, &mut walk, Some((context, handle)))
    }

    fn assert_valid_with_walk<'a>(
        &self,
        k: &Kernel,
        list: Option<&'a mut AssertArray>,
        level: u8,
        key: ObjectKey,
        walk: &mut ContainedChecks<'_>,
        face: Option<FaceSolve<'a>>,
    ) -> Result<bool> {
        if walk.depth > MAX_GEOMETRY_NESTING {
            return Err(invalid("contained surface validity nesting exceeds 32"));
        }
        let mut r = Reporter {
            list,
            key,
            level,
            class_string: self.class_string(),
            face,
        };
        match self.kind() {
            SurfaceKind::BSpline(_)
            | SurfaceKind::ProceduralBlend(_)
            | SurfaceKind::BallPatch(_) => b_spline_surface_assert_valid(k, self, &mut r),
            SurfaceKind::Plane(_) => plane_assert_valid(k, self, &mut r),
            SurfaceKind::Cone(c) if c.is_cylinder_class() => cylinder_assert_valid(k, self, &mut r),
            SurfaceKind::Cone(_) => cone_assert_valid(k, self, &mut r),
            SurfaceKind::Sphere(_) => sphere_assert_valid(k, self, &mut r),
            SurfaceKind::Torus(_) => torus_assert_valid(k, self, &mut r),
            SurfaceKind::SurfOfRevolution(_) => surf_of_revolution_assert_valid(k, self, &mut r),
            SurfaceKind::Step(_) => surface_assert_valid(k, self, &mut r),
            SurfaceKind::CurveBounded(_) => {
                curve_bounded_surface_assert_valid(k, self, &mut r, walk)
            }
            SurfaceKind::SrfInVolume(_) => wrapped::srf_in_volume_assert_valid(k, self, &mut r),
            SurfaceKind::OffsetSurface(_) => wrapped::offset_surface_assert_valid(k, self, &mut r),
            SurfaceKind::SurfOfExtrusion(_) => surf_of_extrusion_assert_valid(k, self, &mut r),
        }
    }
}

/// `SmCurveBoundedSurface::AssertValid`, retaining the order of the contained
/// checks and the separate context reports. Its declared label table is not used
/// by upstream's global label dispatcher; `Reporter` uses the same default table.
fn curve_bounded_surface_assert_valid(
    k: &Kernel,
    s: &Surface,
    r: &mut Reporter<'_>,
    walk: &mut ContainedChecks<'_>,
) -> Result<bool> {
    let SurfaceKind::CurveBounded(bounded) = s.kind() else {
        return Err(invalid(
            "curve-bounded validity requires a curve-bounded surface",
        ));
    };
    let mut rtn = if r.bases() {
        surface_assert_valid(k, s, r)?
    } else {
        true
    };

    let basis_key = walk.key()?;
    let depth = walk.depth;
    walk.depth = depth + 1;
    let basis_result = bounded.basis().assert_valid_with_walk(
        k,
        r.list.as_deref_mut(),
        r.level,
        basis_key,
        walk,
        None,
    );
    walk.depth = depth;
    let basis_ok = basis_result?;
    rtn &= curve_bounded_report(r, 0, basis_ok)?;
    // Every owned value is evaluated through the same kernel context.
    rtn &= curve_bounded_report(r, 3, true)?;

    for (curves, test, context_test) in [
        (bounded.boundaries_3d(), 1, 4),
        (bounded.boundaries_uv(), 2, 5),
    ] {
        for curve in curves {
            let key = walk.key()?;
            let polar_key = walk.key()?;
            let mut curve = curve.clone_for_evaluation()?;
            let ok = crate::topology::brep::validation::standalone_curve_assert_valid(
                k,
                &mut curve,
                r.list.as_deref_mut(),
                r.level,
                key,
                polar_key,
            )?;
            rtn &= curve_bounded_report(r, test, ok)?;
            rtn &= curve_bounded_report(r, context_test, true)?;
        }
    }
    Ok(rtn)
}

/// `SM_ASSERT_BOOLEAN_REPORT(test, SM_LEVEL_0, passed)` of `SmCurveBoundedSurface`.
/// Upstream's label lookup gives the class [`DEFAULT`](crate::geom::assert_array::labels::DEFAULT),
/// one entry long: test 0 is labelled from it, as upstream; a later test, which upstream
/// reads past its end, takes its label from the class's own
/// `sAssertCurveBoundedSurface_list` (not upstream).
fn curve_bounded_report(r: &mut Reporter<'_>, test: u64, passed: bool) -> Result<bool> {
    let upstream = assert_label_list(CURVE_BOUNDED_SURFACE_TYPE, 0);
    if usize::try_from(test).is_ok_and(|t| t < upstream.len()) {
        return r.report(CURVE_BOUNDED_SURFACE_TYPE, test, 0, passed, UNDEF, UNDEF);
    }
    let class_string = r.class_string;
    r.report_from(
        crate::geom::assert_array::labels::CURVE_BOUNDED_SURFACE,
        CURVE_BOUNDED_SURFACE_TYPE,
        CURVE_BOUNDED_SURFACE_TYPE,
        class_string,
        test,
        0,
        passed,
        UNDEF,
        UNDEF,
    )
}

// ---- SmSurface ----------------------------------------------------------------------

/// `SmSurface::AssertValid`.
fn surface_assert_valid(k: &Kernel, s: &Surface, r: &mut Reporter<'_>) -> Result<bool> {
    // check base class validity
    let mut rtn = true;

    // call the base class AssertValid
    rtn &= if r.bases() {
        a_object::assert_valid(false)
    } else {
        true
    };

    /*  0 */
    // check type of SmSurface::m_pOwner
    let owner_ok = s.owner().is_none_or(|o| {
        matches!(
            o.type_code,
            FACE_TYPE
                | OFFSET_SURFACE_TYPE
                | CRV_ON_SURF_TYPE
                | TANGENT_FIELD_TYPE
                | SRF_IN_VOLUME_TYPE
        )
    });
    rtn &= r.report(SURFACE_TYPE, 0, 0, owner_ok, UNDEF, UNDEF)?;

    /*  1 */
    // Surface Su and Sv Tangents in at least one corner are parallel (SM_EFF_ZERO_DEG)
    let (ok1, tol1, val1) = assert_test_surface1(k, s)?;
    rtn &= r.report(SURFACE_TYPE, 1, 0, ok1, tol1, val1)?;

    /*  2 */
    // Point size measures the control net in model units, as in the B-spline check.
    let tol_3d = ZONE_TOL_3D / 10.0;
    let degen_point = s.is_degenerate_point(k, tol_3d, None)?;
    rtn &= r.report(SURFACE_TYPE, 2, 0, !degen_point, tol_3d, UNDEF)?;

    /*  3 */
    // Surface should not degenerate into a curve
    let degen_curve = s.is_degenerate_curve(k, EFF_ZERO_DEG, None, tol_3d)?;
    rtn &= r.report(SURFACE_TYPE, 3, 0, !degen_curve, EFF_ZERO_DEG, UNDEF)?;

    /*  4 */
    // Surface should not contain a G1 or C0 discontinuity (run at every level)
    let ok4 = assert_test_surface4(k, s)?;
    let level = r.level;
    rtn &= r.report(SURFACE_TYPE, 4, level, ok4, UNDEF, UNDEF)?;

    /*  5 */
    // NonSingular Surface approximates a Singular Surface
    let ok5 = assert_test_surface5(k, s)?;
    rtn &= r.report(SURFACE_TYPE, 5, 0, ok5, UNDEF, UNDEF)?;

    /*  6 */
    // Open surface has G0 discontinuities
    let ok6 = assert_test_surface6(k, s)?;
    rtn &= r.report(SURFACE_TYPE, 6, 0, ok6, UNDEF, UNDEF)?;

    // all done
    Ok(rtn)
}

/// `sm_AssertTestSurface1`: no natural corner is a flat corner to `SM_ANG_TOL_DEG`
/// (`!HasFlatCorners`), with the report tolerance and value.
fn assert_test_surface1(k: &Kernel, s: &Surface) -> Result<(bool, f64, f64)> {
    let rtn = s.flat_corners(k, ANG_TOL_DEG, false)?.flags == 0;
    Ok((rtn, ANG_TOL_DEG, UNDEF_DOUBLE))
}

/// `sm_AssertTestSurface4`: at least G1 across every knot in both directions.
fn assert_test_surface4(k: &Kernel, s: &Surface) -> Result<bool> {
    // Surface continuities across U and V knots
    // (continuities that cannot be computed fail the test, as the fork does, WR-663,
    // tangency-labs/smlib 21dcf69: `None`)
    let cont = |dir| -> Result<Option<ContinuityType>> {
        let mut reached = None;
        match s.calculate_continuities_reached(k, dir, &mut reached) {
            Ok((c, _)) => Ok(Some(c)),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(None),
        }
    };
    let Some(cont_u) = cont(SurfParamType::U)? else {
        return Ok(false);
    };
    let Some(cont_v) = cont(SurfParamType::V)? else {
        return Ok(false);
    };

    // Good Surfaces have at least G1 continuity across every knot IsoParam curve
    let g1 = ContinuityType::G1 as i32;
    Ok(cont_u as i32 >= g1 && cont_v as i32 >= g1)
}

/// `sm_AssertTestSurface5`: no side is approximately singular without being singular.
fn assert_test_surface5(k: &Kernel, s: &Surface) -> Result<bool> {
    let sing = s.get_singularities(k, false, false)?;

    // valid when surface has no ApproxSingularities (ULONG subtraction)
    Ok(sing.approx_singular.wrapping_sub(sing.singular) == 0)
}

/// `SmTol::GetApproxTol3d(pSurface)`: half the zone tolerance of the surface's face,
/// else of the system.
pub(crate) fn surface_approx_tol(k: &Kernel, s: &Surface) -> Result<f64> {
    if let Some(zone) = s.face_zone_tol_3d()? {
        return Ok(approx_tol3d(k, 0.5 * zone));
    }
    Ok(approx_tol_3d(k, SmallTopoType::NormalSize))
}

/// `sm_AssertTestSurface6`: an open surface's opposite natural boundaries are not
/// partially coincident.
fn assert_test_surface6(k: &Kernel, s: &Surface) -> Result<bool> {
    // Locals
    let a_tol = surface_approx_tol(k, s)?;

    // Compare opposite boundaries for overlap
    // U direction 1st pass, V dir second.
    for dir in [SurfParamType::U, SurfParamType::V] {
        // boundaries that cannot be built or compared fail the test
        if opposite_boundaries_coincide(k, s, dir, a_tol)? != Some(false) {
            return Ok(false);
        }
    }

    // Good Surfaces are closed or don't have a non-seam closure
    Ok(true)
}

/// Test #6 ([`Surface::assert_valid`]) in one direction, with `a_tol` the approximation
/// tolerance of `s`'s face (`SmTol::GetApproxTol3d`): whether `s`'s opposite natural
/// boundaries in `dir` coincide over a range (`Some(true)`, a failure of the test), or the
/// surface is closed in `dir`, a boundary degenerate or the two apart (`Some(false)`), or
/// the boundaries could not be built or compared (`None`, which fails the test as well).
///
/// # Errors
///
/// Those of the domain, closure and degeneracy queries; an unported or cancelled boundary
/// build or comparison; `InvalidInput` where no boundaries are given.
pub(crate) fn opposite_boundaries_coincide(
    k: &Kernel,
    s: &Surface,
    dir: SurfParamType,
    a_tol: f64,
) -> Result<Option<bool>> {
    // Okay if the surface is closed
    let domain = s.natural_uv_domain_with_nurb(k)?;
    let (closed, _) = s.is_closed(k, &domain, dir, None, false)?;
    if closed {
        return Ok(Some(false));
    }

    // Get iso parameter boundaries
    // (a failed CreateIsoBoundaries leaves the curves uninitialised upstream;
    // boundaries that cannot be built or compared fail the test, as the fork does,
    // WR-663, tangency-labs/smlib 21dcf69)
    let (crv1, crv2) = match s.create_iso_boundaries(k, dir, a_tol) {
        Ok(Some(c)) => c,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
        _ => {
            return Err(invalid(
                "no iso boundaries (upstream reads uninitialised curves)",
            ))
        }
    };

    if crv1.is_degenerate(k, EFF_ZERO, None)? || crv2.is_degenerate(k, EFF_ZERO, None)? {
        return Ok(Some(false));
    }

    // Look for partial coincidence or G0 discontinuous
    let x_tol = xsect_tol_3d_from_zones(
        k,
        zone_tol_3d_of_curve(k, &crv1)?,
        zone_tol_3d_of_curve(k, &crv2)?,
    );
    let ivl1 = crv1.natural_interval();
    let ivl2 = crv2.natural_interval();
    let found = match crv1.global_coincidence_checker(
        k,
        &ivl1,
        &crv2,
        &ivl2,
        x_tol,
        true,
        [
            Some(OperandObject::Curve(0, ivl1)),
            Some(OperandObject::Curve(1, ivl2)),
        ],
    ) {
        Ok(f) => f,
        Err(e) if !e.is_unported_or_cancelled() => return Ok(None),
        Err(e) => return Err(e),
    };

    // Range of Values implies G0 discontinuous non-seam closure of surface
    Ok(Some(found.solutions.iter().any(|sol| {
        sol.solution_type == SolutionType::RangeOfValues
    })))
}

// ---- SmBSplineSurface ---------------------------------------------------------------

/// The `SmBSplineSurface` part of a surface derived from it, as it is now (no NURB is
/// made); `None` for the other kinds.
fn b_spline_part(s: &Surface) -> Option<&BSplineSurface> {
    match s.kind() {
        SurfaceKind::BSpline(b) => Some(b),
        SurfaceKind::Plane(p) => Some(p.base()),
        SurfaceKind::Cone(c) => Some(c.rev().base()),
        SurfaceKind::Sphere(sp) => Some(sp.base().base()),
        SurfaceKind::Torus(t) => Some(t.base().base()),
        SurfaceKind::SurfOfRevolution(sr) => Some(sr.base()),
        SurfaceKind::SurfOfExtrusion(e) => Some(e.base()),
        // (the fork's SmProceduralBlend inherits SmBSplineSurface::AssertValid: its net)
        SurfaceKind::ProceduralBlend(pb) => Some(pb.net()),
        // (the fork's SmBallPatch inherits SmBSplineSurface::AssertValid: its net)
        SurfaceKind::BallPatch(bp) => Some(bp.net()),
        _ => None,
    }
}

/// `m_pNurb != NULL` of the `SmBSplineSurface` part, as it is now.
fn has_nurb(s: &Surface) -> bool {
    b_spline_part(s).is_some_and(|b| b.gw_nurb().is_some())
}

/// `MakeNurb` of a surface without NURB (`SM_CONST_CAST`; status ignored), then the
/// `SmBSplineSurface` part.
fn make_nurb<'a>(k: &Kernel, s: &'a Surface) -> Result<Option<Cow<'a, BSplineSurface>>> {
    Ok(match s.kind() {
        SurfaceKind::Plane(p) => Some(p.base_for_query()),
        SurfaceKind::BSpline(b) => Some(Cow::Borrowed(b)),
        _ => {
            if !has_nurb(s) {
                s.kind_with_nurb(k)?;
            }
            b_spline_part(s).map(Cow::Borrowed)
        }
    })
}

/// (not upstream) Whether `s` fails `SmBSplineSurface` test #2 as [`Surface::assert_valid`]
/// runs it: degree + 1 control points of a span of its net coincident within the test's
/// tolerance, `ZONE_TOL_3D / 10` ([`has_internal_pole`]). A surface whose net is one point or
/// one curve (where the test is not run) never fails it.
///
/// # Errors
///
/// Those of the NURB's making, the degeneracy tests and [`has_internal_pole`].
pub(crate) fn fails_internal_pole_test(k: &Kernel, s: &Surface) -> Result<bool> {
    let Some(part) = make_nurb(k, s)? else {
        return Ok(false);
    };
    let tol = ZONE_TOL_3D / 10.0;
    if s.is_degenerate_point(k, tol, None)? || s.is_degenerate_curve(k, EFF_ZERO_DEG, None, tol)? {
        return Ok(false);
    }
    has_internal_pole(k, s, &part, tol)
}

/// `SmBSplineSurface::AssertValid`.
fn b_spline_surface_assert_valid(k: &Kernel, s: &Surface, r: &mut Reporter<'_>) -> Result<bool> {
    let mut rtn = true;

    rtn &= if r.bases() {
        surface_assert_valid(k, s, r)?
    } else {
        true
    };

    let part = make_nurb(k, s)?.ok_or_else(|| invalid("not an SmBSplineSurface"))?;
    let has = part.gw_nurb().is_some();

    /*  0 */
    // m_pNurb can't be non-NULL"
    rtn &= r.report(B_SPLINE_SURFACE_TYPE, 0, 0, has, UNDEF, UNDEF)?;

    /*  1 */
    // Knot multiplicity too high
    let high = has_knot_multiplicity_greater_than_degree(&part)?;
    rtn &= r.report(B_SPLINE_SURFACE_TYPE, 1, 0, !high, EFF_ZERO, UNDEF)?;

    let tol = ZONE_TOL_3D / 10.0; // gwc: need a real tolerance here - this one is just made up.

    let degen_point = s.is_degenerate_point(k, ZONE_TOL_3D / 10.0, None)?;
    let mut degen_curve = false;
    let mut internal_pole = false;
    let mut degen_row = false;

    if !degen_point {
        degen_curve = s.is_degenerate_curve(k, EFF_ZERO_DEG, None, ZONE_TOL_3D / 10.0)?;
        if !degen_curve {
            /*  2 */
            // Surfaces may not have internal poles caused by sets of coincident CPts
            internal_pole = has_internal_pole(k, s, &part, tol)?;
            rtn &= r.report(B_SPLINE_SURFACE_TYPE, 2, 0, !internal_pole, tol, UNDEF)?;

            if !internal_pole {
                /*  3 */
                // Surface has an internal degenerate row or column of control points
                degen_row = has_degenerate_control_point_row(&part, tol)?;
                rtn &= r.report(B_SPLINE_SURFACE_TYPE, 3, 0, !degen_row, tol, UNDEF)?;
            }

            /*  4 */
            // (repeated end control point rows only WARN: not run, see the module docs)
        }
    }

    /*  5 */
    // when surface is not degenerate - check for Planar Control Net that doubles back on itself
    if !degen_point && !degen_curve && !internal_pole && !degen_row {
        let non_monotonic = net_doubles_back(k, s, &part, tol)?;
        rtn &= r.report(B_SPLINE_SURFACE_TYPE, 5, 0, !non_monotonic, UNDEF, UNDEF)?;
    }

    Ok(rtn)
}

/// The question of `SmBSplineSurface` test #5, asked of a surface the test runs on (its net
/// neither one point nor one curve, without internal pole or degenerate row): whether its
/// control net `part` doubles back on itself, a row or column turning back by more than 170
/// degrees between neighbouring steps, where knots inserted into an open net do not certify
/// it monotone after all ([`certify_monotone_net`]) and the surface is not proved to lie over
/// a plane without folding ([`certify_over_plane`]) nor the turns to be those of a conic arc that
/// always moves ahead ([`certify_conic_arcs`]).
fn net_doubles_back(k: &Kernel, s: &Surface, part: &BSplineSurface, tol: f64) -> Result<bool> {
    let uv_domain = s.natural_uv_domain_with_nurb(k)?;
    let (closed_row, _) = s.is_closed(k, &uv_domain, SurfParamType::U, Some(tol), false)?;
    let (closed_col, _) = s.is_closed(k, &uv_domain, SurfParamType::V, Some(tol), false)?;
    let net = part.control_point_net()?;

    // (bClosedRow is passed as the grid's bClosedCol and bClosedCol as its
    // bClosedRow, as upstream)
    // a step within the rounding of the two control points it is between is no step;
    // upstream's monotonicity pass skips a step only below an absolute SM_EFF_ZERO,
    // which one ulp of a coordinate is above past about 8192 mm from the origin, so
    // it reads a collapsed pole row carrying one ulp of noise as a zigzag that
    // reverses at every point (WR-737, #2560)
    // a net closed within `tol` ends where it starts: the step between the two is the gap the
    // closure allows, not a step of the net
    let non_monotonic = grid_non_monotonic(
        &net.points,
        net.v_count,
        closed_row,
        closed_col,
        Zero::Rounding,
        Poles::of(&net, tol)?,
        tol,
    )?;
    Ok(non_monotonic
        && (closed_row || closed_col || !certify_monotone_net(part, &net)?)
        && !certify_over_plane(part, &net)?
        && !certify_conic_arcs(k, part, &net, [closed_row, closed_col], tol)?)
}

/// (not upstream) Whether `s` fails `SmBSplineSurface` test #5 as [`Surface::assert_valid`]
/// runs it: its control net doubles back on itself ([`net_doubles_back`]), as the net of a
/// wall swept round a bend tighter than its profile does. A surface the test is not run on
/// (its net one point or one curve, with an internal pole or a degenerate row: tests #2 and
/// #3 speak for those) never fails it.
///
/// # Errors
///
/// Those of the NURB's making, the degeneracy tests and [`net_doubles_back`].
pub(crate) fn fails_net_fold_test(k: &Kernel, s: &Surface) -> Result<bool> {
    let Some(part) = make_nurb(k, s)? else {
        return Ok(false);
    };
    // A net whose rows and columns, each taken as closed, never turn back passes: closing a
    // line only adds turns to compare (its last step against the closing one, and that against
    // its first), and the test's readings of a seam gap and of a pole only pass more lines, so
    // the test's own scan finds none either. Most nets end here, without the degeneracy and
    // closure evaluations below.
    let net = part.control_point_net()?;
    if !grid_has_non_monotonic_points_to_rounding(&net.points, net.v_count, true, true)? {
        return Ok(false);
    }
    let tol = ZONE_TOL_3D / 10.0;
    if s.is_degenerate_point(k, tol, None)? || s.is_degenerate_curve(k, EFF_ZERO_DEG, None, tol)? {
        return Ok(false);
    }
    if has_internal_pole(k, s, &part, tol)? || has_degenerate_control_point_row(&part, tol)? {
        return Ok(false);
    }
    net_doubles_back(k, s, &part, tol)
}

/// [`fails_net_fold_test`] on a B-spline surface.
fn spline_fails_net_fold_test(k: &Kernel, s: &BSplineSurface) -> Result<bool> {
    fails_net_fold_test(k, &Surface::from(s.clone()))
}

/// (not upstream) The readings of a net that doubles back which a curve network, a layer below,
/// is handed ([`crate::nurbs::network::network_surface_noted`]).
pub const NET_FOLD_TESTS: crate::nurbs::network::FoldTests = crate::nurbs::network::FoldTests {
    net: spline_fails_net_fold_test,
    lines: grid_has_non_monotonic_points_to_rounding,
};

/// With positive weights a control line whose successive points advance along
/// its chord has a monotone projection. Require a margin for the Euclidean
/// conversion, the two differences and their dot product.
fn advancing_control_lines(net: &ControlPointNet, interior: bool) -> Result<bool> {
    let (nu, nv) = (net.u_count, net.v_count);
    if nv == 0 {
        return Err(invalid("control line stride is zero"));
    }
    if nu < 2 || nv < 2 {
        return Ok(false);
    }
    let advances = |start: usize, stride: usize, count: usize| {
        let point = |i: usize| net.points.get(i.checked_mul(stride)?.checked_add(start)?);
        let Some((&a, &b)) = point(0).zip(point(count - 1)) else {
            return false;
        };
        let chord = b - a;
        let length = chord.length();
        let line = || (0..count).map_while(point);
        let mut previous_step = None;
        line().zip(line().skip(1)).all(|(&p, &q)| {
            let step = q - p;
            // Every step that passes the projection bound exceeds its rounding.
            // Keep test #5's turns on the original interior lines.
            if interior
                && previous_step
                    .replace(step)
                    .is_some_and(|last| turns_back(step, last))
            {
                return false;
            }
            step.dot(chord)
                > step_within_rounding(p, q) * length
                    + step.length() * step_within_rounding(a, b)
                    + gamma(5) * step.length() * length
        })
    };
    let skip = usize::from(interior);
    Ok((skip..nu - skip).all(|u| {
        u.checked_mul(nv)
            .is_some_and(|start| advances(start, 1, nv))
    }) && (skip..nv - skip).all(|v| advances(v, nv, nu)))
}

/// Whether the surface of `net` is proved to project one to one onto a plane, so that it is
/// regular everywhere and does not cross itself, however sharply its net turns out of that
/// plane (a steep bump on a flat outline turns a control line by nearly 180 degrees at its
/// top).
///
/// The plane's normal `d` is the net's vector area. A polynomial B-spline's derivative in u
/// is a combination, with coefficients not below zero, of the differences of control points
/// successive in u, and likewise in v. So where `(a x b) . d > 0` for every difference `a`
/// in u and every difference `b` in v (seen along `d`), the same holds for every mean of the
/// derivatives over the domain: the normal never turns across the plane, and no two
/// parameter points project to the same point. `false` is no proof of a fold: a knot that
/// lets the surface jump, differences spread over half a turn or more, or weights too far
/// apart for the bound below are not decided here.
///
/// A rational net whose weights are all `w (1 + e_ij)`, `|e_ij| <= D`, is held to the same
/// condition with each difference widened by `2 D R`, `R` the diagonal of the net's box. With
/// `B_ij` the basis functions, `'` the derivative in u and `S` the surface's point,
///
/// `S' (1 + sum B_ij e_ij) = sum B'_ij (1 + e_ij) (P_ij - S) = T' + E`,
///
/// where, `sum B'_ij` being 0, `T' = sum B'_ij P_ij` is the polynomial surface's derivative
/// and `E = sum B'_ij e_ij (P_ij - S)`. Write `T' = sum c_k a_k`, `a_k` the net's differences
/// in u weighted by the v basis and `c_k >= 0` from the lower degree basis in u. Each
/// `B'_i` is `c_i - c_(i+1)`, so `sum |B'_i| <= 2 C`, `C = sum c_k`; and `S` lies among the
/// control points, weights above 0, so `|P_ij - S| <= R`. Hence `|E| <= 2 D R C`, and
/// `S' (1 + sum B_ij e_ij) / C` is a mean of `a_k + E / C`: differences each moved by at
/// most `2 D R`. The factor on `S'` is above 0 and turns nothing, and likewise in v. `R`
/// and the differences come from control points relative to each other, so a surface far
/// from the origin is not refused for that.
fn certify_over_plane(part: &BSplineSurface, net: &ControlPointNet) -> Result<bool> {
    // the least sine of the angle between the two directions that counts as a turn
    const MIN_SINE: f64 = 1e-9;
    let (nu, nv) = (net.u_count, net.v_count);
    if nu < 2 || nv < 2 || net.weights.iter().any(|w| !w.is_finite() || *w <= 0.0) {
        return Ok(false);
    }
    for direction in [SurfParamType::U, SurfParamType::V] {
        let (_, multiplicities) = part.knots(direction, None)?;
        let degree = part.degree(direction);
        let inner = multiplicities.len().saturating_sub(2);
        if multiplicities
            .iter()
            .skip(1)
            .take(inner)
            .any(|&m| m > degree)
        {
            return Ok(false);
        }
    }
    let at = |u: usize, v: usize| net.points.get(u.checked_mul(nv)?.checked_add(v)?).copied();
    let mut area = Vec3::new(0.0, 0.0, 0.0);
    for u in 1..nu {
        for v in 1..nv {
            let (Some(p00), Some(p01), Some(p10), Some(p11)) =
                (at(u - 1, v - 1), at(u - 1, v), at(u, v - 1), at(u, v))
            else {
                return Ok(false);
            };
            area += (p11 - p00).cross(p01 - p10);
        }
    }
    let length = area.length();
    if !(length.is_finite() && length > 0.0) {
        return Ok(false);
    }
    let d = area * (1.0 / length);
    // `D` about the middle of the weights (none: a polynomial net), and `R`
    let least = net.weights.iter().copied().reduce(min2).unwrap_or(1.0);
    let most = net.weights.iter().copied().reduce(max2).unwrap_or(1.0);
    let half = 0.5 * (most - least);
    let Some(&corner) = net.points.first() else {
        return Ok(false);
    };
    let (low_corner, high_corner) = net.points.iter().fold((corner, corner), |(low, high), p| {
        (
            Point3::new(min2(low.x, p.x), min2(low.y, p.y), min2(low.z, p.z)),
            Point3::new(max2(high.x, p.x), max2(high.y, p.y), max2(high.z, p.z)),
        )
    });
    let rational =
        (1.0 + gamma(8)) * 2.0 * (half / (least + half)) * (high_corner - low_corner).length();
    // The differences seen along `d`, each with a bound on its rounding.
    let step = |p: Option<Point3>, q: Option<Point3>| {
        let (p, q) = p.zip(q)?;
        let s = q - p;
        let flat = s - d * s.dot(d);
        let error = step_within_rounding(p, q) + gamma(8) * s.length() + rational;
        (flat.length() > error).then_some((flat, error))
    };
    let along_u: Option<Vec<(Vec3, f64)>> = (1..nu)
        .flat_map(|u| (0..nv).map(move |v| (u, v)))
        .map(|(u, v)| step(at(u - 1, v), at(u, v)))
        .collect();
    let along_v: Option<Vec<(Vec3, f64)>> = (0..nu)
        .flat_map(|u| (1..nv).map(move |v| (u, v)))
        .map(|(u, v)| step(at(u, v - 1), at(u, v)))
        .collect();
    let (Some(along_u), Some(along_v)) = (along_u, along_v) else {
        return Ok(false);
    };
    let turn = |a: Vec3, b: Vec3| a.cross(b).dot(d);
    // The u differences within a quarter turn of their mean direction span a cone narrower
    // than half a turn, so its two outermost stand for all of them.
    let mean = along_u
        .iter()
        .fold(Vec3::new(0.0, 0.0, 0.0), |sum, &(a, _)| {
            sum + a * (1.0 / a.length())
        });
    let Some(&start) = along_u.first() else {
        return Ok(false);
    };
    let (mut low, mut high) = (start.0, start.0);
    // The most the direction of any one of them may be off: a short one inside the cone can be
    // less certain than the outermost, so both of those are given all of it.
    let mut spread = 0.0_f64;
    for &(a, error) in &along_u {
        spread = spread.max(error / a.length());
        if a.dot(mean) <= error * mean.length() {
            return Ok(false);
        }
        if turn(low, a) < 0.0 {
            low = a;
        }
        if turn(high, a) > 0.0 {
            high = a;
        }
    }
    Ok([low, high].iter().all(|&a| {
        along_v.iter().all(|&(b, eb)| {
            let (la, lb) = (a.length(), b.length());
            turn(a, b) > spread * la * lb + eb * la + MIN_SINE * la * lb
        })
    }))
}

/// Whether the control net `net` turns back only along conic arcs that are proved to sweep a
/// regular surface: one arc of three control points moves ahead through its own plane all along
/// the sweep, every point of it to the same side. The two steps of those three points turn by
/// nearly 180 degrees where the arc is nearly half a turn, as a ball's section between two faces
/// that nearly meet at a knife edge is, and that turn is no fold.
///
/// The proof speaks for the turns along the arcs alone. Arcs that swing back and forth within
/// their planes while they creep ahead through them are regular too, but lie nearly on one
/// another like a pleat, so a line of the net across the arcs that turns back, read as the test
/// reads it, is not decided here ([`sweep_line_turns_back`]), nor is one between two lines of the
/// net ([`sweep_lines_move_on`]). Nor is an arc that runs out past one of its ends and back, or
/// whose ends meet within `tol`, whether it is one of the net's ([`an_arc_turns_past_its_ends`])
/// or one of the surface's between them ([`arcs_stay_between_their_ends`]): its two halves lie
/// alongside one another, however regular it is, and no arc of a circle of less than half a turn
/// does that. Whether arcs far from each other along the sweep meet is not asked: this is a proof
/// about each place of the surface, as the test is. Nor is a crease along an arc at an inner knot
/// of multiplicity equal to the degree, where two pieces regular each for itself meet at an angle:
/// the test reads the steps of the net's lines and no such angle, whatever the arcs.
///
/// Along the arcs the net has three control points of degree 2. In homogeneous coordinates the
/// surface is `X(u, v) = sum B_j(v) A_j(u)`, `j` from 0 to 2, and for each `u`
///
/// `det[X, X_v, X_vv, X_u] = 4 F`, `F(u, v) = det[A_0, A_1, A_2, X_u]`,
///
/// a polynomial, as the first three columns are combinations of `A_0`, `A_1` and `A_2` alone, of
/// determinant 4. With `S` the surface's point and `w > 0` its weight the left side is
/// `w^4 det[S_v, S_vv, S_u]` but for its sign, the same everywhere: the motion `S_u` against the
/// arc's plane, which `S_v` and `S_vv` span. So where `F` is not zero, `S_u` leaves the plane that
/// holds `S_v`, `S_v` is not zero, and the normal is not either. Where `F` has one sign over the
/// whole surface each arc leaves its plane to the same side, between two knots and at one: the
/// arc at a knot is the same from both sides, with inner knots of multiplicity up to the degree.
///
/// `F` lies between its least and largest Bernstein coefficient. Each Bezier patch
/// ([`pieces_about`]) is quartered until every coefficient clears the bound on its error, the
/// patch's own carried through ([`Bounded`]). `false` is no proof of a fold: an arc that stands
/// still or moves within its plane at a point, an end where the arcs shrink to a point, or the
/// budget below spent, are not decided here, nor is a construction that fails; a cancelled run
/// and a defect of the kernel stay errors.
///
/// `closed` says whether the surface is closed in u and in v, within `tol`.
fn certify_conic_arcs(
    k: &Kernel,
    part: &BSplineSurface,
    net: &ControlPointNet,
    closed: [bool; 2],
    tol: f64,
) -> Result<bool> {
    let [closed_u, closed_v] = closed;
    for (along, count, across, closed) in [
        (SurfParamType::V, net.v_count, SurfParamType::U, closed_u),
        (SurfParamType::U, net.u_count, SurfParamType::V, closed_v),
    ] {
        let degree = part.degree(across);
        // `F` is of degree `4 degree - 1` across the arcs
        if count != 3 || part.degree(along) != 2 || degree == 0 || 4 * degree > MAX_DEGREE {
            continue;
        }
        // clamped both ways, and in one piece across the arcs
        let (_, arc_knots) = part.knots(along, None)?;
        let (_, sweep_knots) = part.knots(across, None)?;
        let [arc_first, arc_last] = arc_knots.as_slice() else {
            continue;
        };
        let [first, inner @ .., last] = sweep_knots.as_slice() else {
            continue;
        };
        if [*arc_first, *arc_last] != [3; 2]
            || [*first, *last] != [degree + 1; 2]
            || inner.iter().any(|&m| m > degree)
        {
            continue;
        }
        let transpose = along == SurfParamType::U;
        if sweep_line_turns_back(net, transpose, closed, tol)?
            || an_arc_turns_past_its_ends(net, transpose, tol)
        {
            continue;
        }
        // a construction refused as invalid input proves nothing
        let proved = conic_arcs_move_ahead(k, part, net, transpose, closed, tol);
        if crate::error::native_failure(proved)?.unwrap_or(false) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the middle control point of one of the arcs of `net` ([`certify_conic_arcs`]) does not
/// stand between the arc's ends, by more than `tol` from each along the line that joins them, the
/// arcs running along v, or along u when `transpose`. An arc of a circle of less than half a turn
/// always has it midway between them.
fn an_arc_turns_past_its_ends(net: &ControlPointNet, transpose: bool, tol: f64) -> bool {
    // from one arc to the next, and from one control point of an arc to the next
    let (arcs, next, step) = if transpose {
        (net.v_count, 1, net.v_count)
    } else {
        (net.u_count, net.v_count, 1)
    };
    (0..arcs).any(|i| {
        let at = |j: usize| net.points.get(i * next + j * step).copied();
        let (Some(first), Some(middle), Some(last)) = (at(0), at(1), at(2)) else {
            return true;
        };
        let chord = last - first;
        // level with an end the arc leaves it square to its chord, as half a circle does; ends
        // that meet have no chord
        let least = tol * chord.length();
        let between = (middle - first).dot(chord) > least && (last - middle).dot(chord) > least;
        !between
    })
}

/// Whether one of the lines of `net` across its arcs ([`certify_conic_arcs`]), the arcs running
/// along v, or along u when `transpose`, turns back as test #5 reads it; `closed` where the
/// surface closes along these lines, within `tol`.
fn sweep_line_turns_back(
    net: &ControlPointNet,
    transpose: bool,
    closed: bool,
    tol: f64,
) -> Result<bool> {
    let (lines, count) = if transpose {
        (net.u_count, net.v_count)
    } else {
        (net.v_count, net.u_count)
    };
    for line in 0..lines {
        let at = |i: usize| {
            let (u, v) = if transpose { (line, i) } else { (i, line) };
            net.points.get(u * net.v_count + v).copied()
        };
        let line: Vec<Point3> = (0..count).filter_map(at).collect();
        // a grid of this one row: its columns are single points, closed and without a step
        let (zero, poles) = (Zero::Rounding, Poles::default());
        if grid_non_monotonic(&line, count, true, closed, zero, poles, tol)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The sign tests of [`certify_conic_arcs`], the arcs running along v, or along u when
/// `transpose`; `closed` where the surface closes along the sweep, within `tol`.
fn conic_arcs_move_ahead(
    k: &Kernel,
    part: &BSplineSurface,
    net: &ControlPointNet,
    transpose: bool,
    closed: bool,
    tol: f64,
) -> Result<bool> {
    let surface = Surface::from(part.clone());
    let Some(&corner) = net.points.first() else {
        return Ok(false);
    };
    if !measurable(k, &surface)? {
        return Ok(false);
    }
    let bi = Binomials::new();
    if !sweep_lines_move_on(k, net, transpose, closed, &bi)? {
        return Ok(false);
    }
    let (pieces, _) = pieces_about(k, &surface, None, corner)?;
    let mut motions = Vec::new();
    for piece in &pieces {
        k.check_cancelled(OP)?;
        let x = piece.h.each_ref().map(|c| Bounded {
            f: if transpose {
                c.transpose_uv()
            } else {
                c.clone()
            },
            err: piece.err,
        });
        if !arcs_stay_between_their_ends(k, &x, tol, &bi)? {
            return Ok(false);
        }
        motions.push(arcs_against_their_motion(&x, &bi)?);
    }
    keeps_a_sign(k, motions, None)
}

/// Whether the polynomials `stack` are proved to have one sign, the same for all of them, over
/// the whole unit square: that of `sign`, or either where it is `None`. Each is cut in halves
/// both ways until every coefficient clears the bound on its error; `false` is no proof of the
/// contrary, as the cuts are limited.
fn keeps_a_sign(k: &Kernel, mut stack: Vec<Bounded>, sign: Option<f64>) -> Result<bool> {
    // the most cuts of all the polynomials together
    const MAX_CUTS: usize = 4096;
    let mut sign = sign.unwrap_or(0.0);
    let mut cuts = 0;
    while let Some(f) = stack.pop() {
        k.check_cancelled(OP)?;
        // no part clears the bound where the polynomial itself does not
        let middle = f.f.eval(0.5, 0.5);
        if !f.is_finite() || middle.abs() <= f.err || middle * sign < 0.0 {
            return Ok(false);
        }
        sign = middle.signum();
        let least = if sign > 0.0 {
            f.f.min_coefficient()
        } else {
            -f.f.max_coefficient()
        };
        if least > f.err {
            continue;
        }
        cuts += 1;
        if cuts > MAX_CUTS {
            return Ok(false);
        }
        match f.f.degrees() {
            (0, _) => stack.extend(<[_; 2]>::from(f.halves(false))),
            (_, 0) => stack.extend(<[_; 2]>::from(f.halves(true))),
            _ => {
                for (upper_u, upper_v) in
                    [(false, false), (false, true), (true, false), (true, true)]
                {
                    stack.push(f.quarter(upper_u, upper_v));
                }
            }
        }
    }
    Ok(sign != 0.0)
}

/// `a w_b - b w_a` of two homogeneous points: the step from `b` to `a`, times both weights.
fn homogeneous_step(a: &[Bounded; 4], b: &[Bounded; 4], bi: &Binomials) -> Result<[Bounded; 3]> {
    let ([ax, ay, az, aw], [bx, by, bz, bw]) = (a, b);
    let step = |p: &Bounded, q: &Bounded| p.mul(bw, bi)?.sub(&q.mul(aw, bi)?, bi);
    Ok([step(ax, bx)?, step(ay, by)?, step(az, bz)?])
}

fn dot_product(a: &[Bounded; 3], b: &[Bounded; 3], bi: &Binomials) -> Result<Bounded> {
    let ([ax, ay, az], [bx, by, bz]) = (a, b);
    ax.mul(bx, bi)?
        .add(&ay.mul(by, bi)?, bi)?
        .add(&az.mul(bz, bi)?, bi)
}

/// Whether every arc of the patch `x`, homogeneous and of degree 2 in v, is proved to have ends
/// more than `tol` apart and its middle control point between them along the line that joins
/// them ([`certify_conic_arcs`]). With `P_j = A_j / w_j` the arc's control points, all weights
/// positive, `(P_1 - P_0) . (P_2 - P_0)`, `(P_2 - P_1) . (P_2 - P_0)` and
/// `(P_2 - P_0)^2 - tol^2` have the signs of polynomials in u.
fn arcs_stay_between_their_ends(
    k: &Kernel,
    x: &[Bounded; 4],
    tol: f64,
    bi: &Binomials,
) -> Result<bool> {
    let [px, py, pz, pw] = x;
    let point = |j: usize| -> Result<[Bounded; 4]> {
        Ok([
            arc_coefficient(px, j)?,
            arc_coefficient(py, j)?,
            arc_coefficient(pz, j)?,
            arc_coefficient(pw, j)?,
        ])
    };
    let (first, middle, last) = (point(0)?, point(1)?, point(2)?);
    let chord = homogeneous_step(&last, &first, bi)?;
    let out = dot_product(&homogeneous_step(&middle, &first, bi)?, &chord, bi)?;
    let back = dot_product(&homogeneous_step(&last, &middle, bi)?, &chord, bi)?;
    let ([_, _, _, w0], [_, _, _, w2]) = (&first, &last);
    let gap = w0.mul(w2, bi)?.scale(tol);
    let apart = dot_product(&chord, &chord, bi)?.sub(&gap.mul(&gap, bi)?, bi)?;
    keeps_a_sign(k, vec![out, back, apart], Some(1.0))
}

/// Whether every line across the arcs of `net` ([`certify_conic_arcs`]), at each parameter along
/// them and not only at those of the net's own lines, is proved not to turn back as test #5
/// reads a line ([`turns_back`]): no step of its control polygon turns by 170 degrees from the
/// one before, nor, where the surface is `closed` along the sweep, the first from the last. The
/// arcs run along v, or along u when `transpose`. `Q_i(v)` being the control points of that line,
/// each step `Q_(i+1) - Q_i` is a polynomial in v over the positive weights of its two ends
/// ([`homogeneous_step`]).
fn sweep_lines_move_on(
    k: &Kernel,
    net: &ControlPointNet,
    transpose: bool,
    closed: bool,
    bi: &Binomials,
) -> Result<bool> {
    let (arcs, next, along) = if transpose {
        (net.v_count, 1, net.v_count)
    } else {
        (net.u_count, net.v_count, 1)
    };
    let missing = || invalid("a control point missing");
    // arc `i`, homogeneous, about `origin`
    let arc = |i: usize, origin: Point3| -> Result<[Bounded; 4]> {
        let mut c = [const { Vec::new() }; 4];
        let mut size = 0.0_f64;
        let mut heaviest = 0.0_f64;
        for j in 0..3 {
            let at = i * next + j * along;
            let &p = net.points.get(at).ok_or_else(missing)?;
            // a net without weights is not rational
            let w = if net.weights.is_empty() {
                1.0
            } else {
                *net.weights.get(at).ok_or_else(missing)?
            };
            let d = p - origin;
            for (c, x) in c.iter_mut().zip([d.x * w, d.y * w, d.z * w, w]) {
                c.push(x);
            }
            for x in [p.x, p.y, p.z, origin.x, origin.y, origin.z] {
                size = size.max(x.abs());
            }
            heaviest = heaviest.max(w.abs());
        }
        // the point's division by its weight, the difference and the product by the weight
        let err = gamma(8) * size * heaviest;
        let [x, y, z, w] = c;
        let bounded = |c: Vec<f64>, err: f64| -> Result<Bounded> {
            Ok(Bounded {
                f: Bernstein2::new(0, 2, c)?,
                err,
            })
        };
        Ok([
            bounded(x, err)?,
            bounded(y, err)?,
            bounded(z, err)?,
            bounded(w, 0.0)?,
        ])
    };
    let moves_on = |a: usize, b: usize, c: usize, d: usize| -> Result<bool> {
        let &origin = net.points.get(b * next + along).ok_or_else(missing)?;
        let before = homogeneous_step(&arc(b, origin)?, &arc(a, origin)?, bi)?;
        let after = homogeneous_step(&arc(d, origin)?, &arc(c, origin)?, bi)?;
        stays_below_a_turn_back(k, &before, &after, bi)
    };
    for i in 2..arcs {
        if !moves_on(i - 2, i - 1, i - 1, i)? {
            return Ok(false);
        }
    }
    // of two arcs the last step is the first
    Ok(!closed || (arcs > 2 && moves_on(arcs - 2, arcs - 1, 0, 1)?))
}

/// Whether the steps `a` and `b`, polynomials in v, are proved to be less than 170 degrees apart
/// all along v: each part of it, halved as needed, has them less than a quarter turn apart,
/// `a . b > 0`, or neither level nor opposed within 10 degrees,
/// `(a . b)^2 < cos^2(170 degrees) a^2 b^2`.
fn stays_below_a_turn_back(
    k: &Kernel,
    a: &[Bounded; 3],
    b: &[Bounded; 3],
    bi: &Binomials,
) -> Result<bool> {
    // the most halvings
    const MAX_CUTS: usize = 1024;
    let cos = det::cos(170.0_f64.to_radians());
    let dot = dot_product(a, b, bi)?;
    let lengths = dot_product(a, a, bi)?.mul(&dot_product(b, b, bi)?, bi)?;
    let aside = lengths.scale(cos * cos).sub(&dot.mul(&dot, bi)?, bi)?;
    let mut stack = vec![(dot, aside)];
    let mut cuts = 0;
    while let Some((dot, aside)) = stack.pop() {
        k.check_cancelled(OP)?;
        if !dot.is_finite() || !aside.is_finite() {
            return Ok(false);
        }
        if dot.f.min_coefficient() > dot.err || aside.f.min_coefficient() > aside.err {
            continue;
        }
        // no half clears a bound where neither polynomial does
        let clears = |p: &Bounded| p.f.eval(0.5, 0.5) > p.err;
        cuts += 1;
        if cuts > MAX_CUTS || !(clears(&dot) || clears(&aside)) {
            return Ok(false);
        }
        let ((d0, d1), (a0, a1)) = (dot.halves(false), aside.halves(false));
        stack.extend([(d0, a0), (d1, a1)]);
    }
    Ok(true)
}

/// The coefficient `j` in v of `c`, a polynomial in u.
fn arc_coefficient(c: &Bounded, j: usize) -> Result<Bounded> {
    let (du, dv) = c.f.degrees();
    let all = c.f.coefficients();
    let line = (0..=du).filter_map(|i| all.get(i * (dv + 1) + j).copied());
    Ok(Bounded {
        f: Bernstein2::new(du, 0, line.collect())?,
        err: c.err,
    })
}

/// `det[A_0, A_1, A_2, X_u]` of the patch `x`, homogeneous and of degree 2 in v, `A_j(u)` its
/// coefficients in v ([`certify_conic_arcs`]).
fn arcs_against_their_motion(x: &[Bounded; 4], bi: &Binomials) -> Result<Bounded> {
    let minor = |a: &Bounded, b: &Bounded, c: &Bounded, d: &Bounded| -> Result<Bounded> {
        a.mul(d, bi)?.sub(&b.mul(c, bi)?, bi)
    };
    let mut sum: Option<Bounded> = None;
    // expanded along `X_u`: the coordinate left out, the others in order, the sign
    for (out, [p, q, r], s) in [
        (0, [1, 2, 3], -1.0),
        (1, [0, 2, 3], 1.0),
        (2, [0, 1, 3], -1.0),
        (3, [0, 1, 2], 1.0),
    ] {
        let (Some(xp), Some(xq), Some(xr), Some(xo)) = (x.get(p), x.get(q), x.get(r), x.get(out))
        else {
            return Err(invalid("a homogeneous coordinate missing"));
        };
        let [p0, p1, p2] = [
            arc_coefficient(xp, 0)?,
            arc_coefficient(xp, 1)?,
            arc_coefficient(xp, 2)?,
        ];
        let [q0, q1, q2] = [
            arc_coefficient(xq, 0)?,
            arc_coefficient(xq, 1)?,
            arc_coefficient(xq, 2)?,
        ];
        let [r0, r1, r2] = [
            arc_coefficient(xr, 0)?,
            arc_coefficient(xr, 1)?,
            arc_coefficient(xr, 2)?,
        ];
        let arc = p0
            .mul(&minor(&q1, &q2, &r1, &r2)?, bi)?
            .sub(&p1.mul(&minor(&q0, &q2, &r0, &r2)?, bi)?, bi)?
            .add(&p2.mul(&minor(&q0, &q1, &r0, &r1)?, bi)?, bi)?;
        let term = arc.mul(&xo.deriv_u(), bi)?.scale(s);
        sum = Some(match sum {
            Some(sum) => sum.add(&term, bi)?,
            None => term,
        });
    }
    sum.ok_or_else(|| invalid("a determinant without terms"))
}

/// Knot insertion preserves the surface and its parameterization. A high-degree
/// control polygon may zigzag although the curve it controls is strictly monotone.
/// Only accept the second representation when every open control line advances
/// strictly along its chord and passes the original turns test.
fn certify_monotone_net(part: &BSplineSurface, original: &ControlPointNet) -> Result<bool> {
    const MAX_POINTS: usize = 32_768;
    // Only exterior control lines are boundary curves of a clamped patch.
    // A reversal in an interior control line retains the original rejection.
    if original.points.len() > MAX_POINTS
        || original.weights.iter().any(|w| !w.is_finite() || *w <= 0.0)
        || !advancing_control_lines(original, true)?
    {
        return Ok(false);
    }
    for direction in [SurfParamType::U, SurfParamType::V] {
        let (_, multiplicities) = part.knots(direction, None)?;
        let end = Some(part.degree(direction) + 1);
        if multiplicities.first().copied() != end || multiplicities.last().copied() != end {
            return Ok(false);
        }
    }
    let mut refined = part.clone();
    for (direction, transverse) in [
        (SurfParamType::V, SurfParamType::U),
        (SurfParamType::U, SurfParamType::V),
    ] {
        let degree = refined.degree(direction);
        if degree < 3 {
            continue;
        }
        for _ in 0..3 {
            let (knots, _) = refined.knots(direction, None)?;
            let along = refined.number_control_points(direction);
            let across = refined.number_control_points(transverse);
            let extra = knots.len().saturating_sub(1).saturating_mul(degree);
            if along.saturating_add(extra).saturating_mul(across) > MAX_POINTS {
                break;
            }
            let mut insert = Vec::new();
            for pair in knots.windows(2) {
                let &[lo, hi] = pair else { continue };
                let mid = lo + (hi - lo) * 0.5;
                if lo < mid && mid < hi {
                    insert.extend(std::iter::repeat_n(mid, degree));
                }
            }
            if insert.is_empty() {
                break;
            }
            if !insert_refinement_knots(&mut refined, direction, &insert)? {
                return Ok(false);
            }
            let net = refined.control_point_net()?;
            if net.weights.iter().any(|w| !w.is_finite() || *w <= 0.0) {
                return Ok(false);
            }
            if advancing_control_lines(&net, false)?
                && !grid_has_non_monotonic_points_to_rounding(
                    &net.points,
                    net.v_count,
                    false,
                    false,
                )?
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// A parameter on or outside a knot endpoint refuses this refinement. Other
/// insertion failures retain their operation and cause.
fn insert_refinement_knots(
    surface: &mut BSplineSurface,
    direction: SurfParamType,
    knots: &[f64],
) -> Result<bool> {
    match surface.insert_knots(direction, knots) {
        Ok(()) => Ok(true),
        Err(e)
            if matches!(
                e.root_cause().nurbs_failure(),
                Some(NurbsFailure::Parameter)
            ) =>
        {
            Ok(false)
        }
        Err(e) => Err(e),
    }
}

/// `SmBSplineSurface::HasKnotMultiplicityGreaterThanDegree`
/// (`sm_HasKnotMultiplicityGreaterThanDegree`): an end knot of multiplicity above
/// `degree + 1` or an interior knot above `degree`, in u or v. `false` without NURB.
///
/// # Errors
///
/// Those of the knot queries.
pub fn has_knot_multiplicity_greater_than_degree(b: &BSplineSurface) -> Result<bool> {
    // no work - no BSplineSurface representation
    if b.gw_nurb().is_none() {
        return Ok(false);
    }
    for dir in [SurfParamType::U, SurfParamType::V] {
        let deg = b.degree(dir);
        let (_, mults) = b.knots(dir, None)?;
        let last = mults.len().wrapping_sub(1);
        for (ii, &m) in mults.iter().enumerate() {
            if ii == 0 || ii == last {
                if m > deg + 1 {
                    return Ok(true);
                }
            } else if m > deg {
                return Ok(true);
            }
        }
    }

    // all done
    Ok(false)
}

/// The Euclidean control point `Pw[i][j]` of `net` (`v_count` points per row).
fn net_point(points: &[Point3], v_count: usize, i: i64, j: i64) -> Result<Point3> {
    points
        .get(net_index(v_count, i, j)?)
        .copied()
        .ok_or_else(|| invalid("control point index past the net"))
}

/// The index of control point `(i, j)` in a net stored row by row, `v_count` per row.
fn net_index(v_count: usize, i: i64, j: i64) -> Result<usize> {
    let (Ok(i), Ok(j)) = (usize::try_from(i), usize::try_from(j)) else {
        return Err(invalid("control point index before the net"));
    };
    if j >= v_count {
        return Err(invalid("control point index past the net"));
    }
    i.checked_mul(v_count)
        .and_then(|x| x.checked_add(j))
        .ok_or_else(|| invalid("control point index past the net"))
}

fn count(v: usize) -> Result<i64> {
    i64::try_from(v).map_err(|_| invalid("count out of range"))
}

/// `SmBSplineSurface::HasInternalPole`: some interior knot line has a patch boundary
/// span whose control points all lie within `tol` (`<= 0`: `SM_ZONE_TOL_3D`) of one
/// reference point. Coincident active control points prove that the iso span
/// collapses; no singularity query away from the knot is needed. `false` without NURB.
///
/// At each interior knot it tests the rows whose basis functions are nonzero at the
/// knot, starting at the row through the knot, where upstream moves one row further for
/// each repeated copy of the knot (WR-505; tangency-labs/smlib#41). A knot repeated more
/// than degree + 1 times is skipped. At a full break (multiplicity degree + 1) it tests
/// both rows there, the left piece's end row and the right piece's start row: a span of
/// either whose points coincide is a pole, with no singularity check (#17028, WR-788).
///
/// # Errors
///
/// Those of the knot and control-net queries; [`SolidError::InvalidInput`]
/// where upstream's index arithmetic leaves the control net.
pub fn has_internal_pole(_k: &Kernel, _s: &Surface, b: &BSplineSurface, tol: f64) -> Result<bool> {
    // init return
    let mut rtn = false;

    // no work - no BSplineSurface representation
    if b.gw_nurb().is_none() {
        return Ok(false);
    }

    // locals
    let degree_u = count(b.degree(SurfParamType::U))?;
    let degree_v = count(b.degree(SurfParamType::V))?;
    let (unique_u, mults_u) = b.knots(SurfParamType::U, None)?;
    let (unique_v, mults_v) = b.knots(SurfParamType::V, None)?;
    let net = b.control_point_net()?;
    let pt = |i: i64, j: i64| net_point(&net.points, net.v_count, i, j);
    let mult = |m: &[usize], i: usize| -> Result<i64> {
        count(
            *m.get(i)
                .ok_or_else(|| invalid("missing knot multiplicity"))?,
        )
    };

    // pick tolerance
    let tolerance = if tol > 0.0 { tol } else { ZONE_TOL_3D };

    // first walk U Knot vector looking for poles in the V direction along the u = UMin patch boundary
    let mut knt_cnt_u = mult(&mults_u, 0)?;
    let mut ii = 1;
    while ii + 1 < unique_u.len() && !rtn {
        knt_cnt_u += mult(&mults_u, ii)?;

        // one additional basis function becomes zero for each multiplicity at sMults[ii]
        let row_cnt_u = degree_u - (mult(&mults_u, ii)? - 1);
        // Not upstream (WR-505): a knot repeated more than degree + 1 times leaves no row to
        // compare (the coincidence loop below would not run and the knot would be taken
        // for a pole untested), so it is skipped; test 1 reports its multiplicity. Upstream's
        // row index leaves the net there.
        if row_cnt_u < 0 {
            ii += 1;
            continue;
        }
        // Not upstream (WR-505; tangency-labs/smlib#41): the row through the knot, where
        // upstream's `kntCntU - rowCntU - 1` moves one row further for each repeated copy
        let cp_index_u = knt_cnt_u - 1 - degree_u;

        // Not upstream (#17028): at a full break (multiplicity degree + 1) the patch loop
        // below would compare nothing. The knot has two rows, the left piece's end row
        // `cp_index_u - 1` and the right piece's start row `cp_index_u`; a pole is a span
        // of either row whose degree_v + 1 points coincide (that piece's iso line at the
        // knot is then one point over the span)
        if row_cnt_u == 0 {
            for row in [cp_index_u - 1, cp_index_u] {
                let mut knt_cnt_v = 0;
                let mut jj = 0;
                while jj + 1 < unique_v.len() && !rtn {
                    knt_cnt_v += mult(&mults_v, jj)?;
                    let cp_index_v = (knt_cnt_v - 1) - degree_v;
                    let p = pt(row, cp_index_v)?;
                    let mut collapsed = true;
                    let mut ll = degree_v;
                    while ll > 0 && collapsed {
                        collapsed &= p.closer_than(tolerance, pt(row, cp_index_v + ll)?);
                        ll -= 1;
                    }
                    rtn |= collapsed;
                    jj += 1;
                }
            }
            ii += 1;
            continue;
        }

        // for every V direction knot span - seek patch arrays of coincident control points
        let mut knt_cnt_v = 0;
        let mut jj = 0;
        while jj + 1 < unique_v.len() && !rtn {
            knt_cnt_v += mult(&mults_v, jj)?;

            let cp_index_v = (knt_cnt_v - 1) - degree_v;

            let p = pt(cp_index_u, cp_index_v)?;

            let mut test = true;

            // for every UDir neighbor ControlPoint - check for coincidence
            // Not upstream (#17056 review): every row's first point (ll == 0) is compared
            // too, except the reference point itself; upstream stops at ll == 1 in each row,
            // so a row whose first point differs still passed
            let mut kk = row_cnt_u - 1;
            while kk >= 0 && test {
                let mut ll = degree_v;
                let last = i64::from(kk == 0);
                while ll >= last && test {
                    // check neighbor ControlPoint for Coincidence
                    let next = pt(cp_index_u + kk, cp_index_v + ll)?;
                    test &= p.closer_than(tolerance, next);
                    ll -= 1;
                }
                kk -= 1;
            }

            // remember when patch is degenerate
            rtn |= test;
            jj += 1;
        }
        ii += 1;
    }

    // second walk V Knot vector looking for poles in the U direction along the v = VMin patch boundary
    let mut knt_cnt_v = mult(&mults_v, 0)?;
    let mut ii = 1;
    while ii + 1 < unique_v.len() && !rtn {
        knt_cnt_v += mult(&mults_v, ii)?;

        let row_cnt_v = degree_v - (mult(&mults_v, ii)? - 1);
        // as the U walk: a knot repeated more than degree + 1 times is skipped (WR-505)
        if row_cnt_v < 0 {
            ii += 1;
            continue;
        }
        // as the U walk: the row through the knot (WR-505)
        let cp_index_v = knt_cnt_v - 1 - degree_v;

        // as the U walk (#17028): at a full break, a span of the left piece's end column or
        // the right piece's start column whose degree_u + 1 points coincide
        if row_cnt_v == 0 {
            for col in [cp_index_v - 1, cp_index_v] {
                let mut knt_cnt_u = 0;
                let mut jj = 0;
                while jj + 1 < unique_u.len() && !rtn {
                    knt_cnt_u += mult(&mults_u, jj)?;
                    let cp_index_u = (knt_cnt_u - 1) - degree_u;
                    let p = pt(cp_index_u, col)?;
                    let mut collapsed = true;
                    let mut ll = degree_u;
                    while ll > 0 && collapsed {
                        collapsed &= p.closer_than(tolerance, pt(cp_index_u + ll, col)?);
                        ll -= 1;
                    }
                    rtn |= collapsed;
                    jj += 1;
                }
            }
            ii += 1;
            continue;
        }

        // for every U direction knot span - seek patch arrays of coincident control points
        let mut knt_cnt_u = 0;
        let mut jj = 0;
        while jj + 1 < unique_u.len() && !rtn {
            knt_cnt_u += mult(&mults_u, jj)?;

            let cp_index_u = (knt_cnt_u - 1) - degree_u;

            let p = pt(cp_index_u, cp_index_v)?;

            let mut test = true;

            // for every VDir neighbor ControlPoint - check for coincidence
            // Not upstream (#17056 review): as the U walk, every column's first point too
            let mut kk = row_cnt_v - 1;
            while kk >= 0 && test {
                let mut ll = degree_u;
                let last = i64::from(kk == 0);
                while ll >= last && test {
                    // check neighbor ControlPoint for Coincidence
                    let next = pt(cp_index_u + ll, cp_index_v + kk)?;
                    test &= p.closer_than(tolerance, next);
                    ll -= 1;
                }
                kk -= 1;
            }

            // remember when patch is degenerate
            rtn |= test;
            jj += 1;
        }
        ii += 1;
    }

    // all done
    Ok(rtn)
}

/// `SmBSplineSurface::HasDegenerateControlPointRow`: some interior row (or column) of
/// control points has a box whose longest side is within `tol` (`<= 0`:
/// `SM_ZONE_TOL_3D`), and the surface has a point iso line there. `false` without NURB.
///
/// The box's size, not [`Extent3d::max_dimension`] (its largest absolute coordinate),
/// so the verdict does not depend on where the row sits (#33735 entry 128).
///
/// Not upstream: a collapsed row is degenerate only when the surface collapses with it,
/// that is when every row of the support of the iso line at some interior knot is
/// collapsed (for a knot of multiplicity `m` the `degree + 1 - m` rows whose basis
/// functions are not zero there; one row at a knot of multiplicity `degree`). A
/// collapsed row elsewhere only steers the surface: the middle row of a quadratic loft
/// through three concentric circles, the larger two at the ends, sits on the axis
/// (`2 C(1/2) - (C(0) + C(1)) / 2`, the waist circle's double less the mean of the end
/// ones) while every section is a circle of radius at least the waist's; a horn
/// torus's tube meets its axis with its tangent row there, as does a pipe whose bend
/// radius equals its profile's, and a Duffy pole chart of a surface with `S_u = S_v`
/// at the pole. Upstream's check, measuring the box's largest coordinate, never saw
/// these rows away from the origin. A run of `degree` collapsed rows across a simple
/// knot collapses the iso line there, and is still degenerate.
///
/// Not upstream: with weights, collapsed support lines alone do not make the iso line a
/// point. At a knot `t*` across the lines, the iso line is the rational B-spline curve
/// with control points `C_k = sum_l N_l w_(k,l) P_(k,l) / sum_l N_l w_(k,l)` and weights
/// `sum_l N_l w_(k,l)`, `l` over the support's lines, `N_l` their basis values at `t*`,
/// `P_(k,l)` and `w_(k,l)` the `k`-th point of line `l` and its weight. With positive
/// weights the curve is a point exactly when its control points coincide, so the
/// support makes the iso line a point when the box of the `C_k` has no side longer
/// than the tolerance. The test is conservative: the box of the control points bounds
/// the curve's coordinate spans, not its arc length, and a point needs the whole box
/// within the tolerance. The combination is taken on the offsets `P_(k,l) - P_ref` from
/// a point of the support (its first line's first point), so that its rounding, and the
/// verdict, do not depend on where the surface sits; and the box must be within the
/// tolerance with a margin for that rounding, `(5 + 8 degree) EPSILON M`, `M` the largest
/// coordinate of the support's points (derived where it is computed), so that a point
/// verdict is certified: where the margin alone reaches the tolerance (`M` past about
/// `1e8` for a cubic at the check's `1e-6`) the surface is not called degenerate. The
/// margin is on this box only: the box test of each collapsed line stays as upstream's.
/// Without weights (all 1) the `C_k` of collapsed lines always
/// coincide; with them, lines collapsed onto different points give a curve between
/// them wherever the weights' ratio changes along it, and the surface is regular there.
///
/// Not upstream: every interior row and every interior column is read. Upstream's loops
/// run `while (... && bDegen)`, the flag carried from one line to the next and from the
/// rows to the columns, so its scan stops at the first line that is not collapsed: it
/// reads row 1 only (column 1 only when there is no interior row), and a pinch further
/// on, or across the columns, is never seen (#34157).
///
/// # Errors
///
/// Those of the control net query.
pub fn has_degenerate_control_point_row(b: &BSplineSurface, tol: f64) -> Result<bool> {
    let Some(nurb) = b.gw_nurb() else {
        return Ok(false);
    };

    let tolerance = if tol > 0.0 { tol } else { ZONE_TOL_3D };

    let net = b.control_point_net()?;
    let pt = |i: i64, j: i64| net_point(&net.points, net.v_count, i, j);
    let i_n = count(net.u_count)? - 1; // max 1st index in PW
    let i_m = count(net.v_count)? - 1; // max 2nd index in PW
    let degree_u = count(b.degree(SurfParamType::U))?;
    let degree_v = count(b.degree(SurfParamType::V))?;

    // whether the control points `(i, j)` for `k` in `0..=last` (`at(k)` gives the
    // index pair) all lie in a box no side of which is longer than the tolerance
    let collapsed = |last: i64, at: &dyn Fn(i64) -> (i64, i64)| -> Result<bool> {
        let (i, j) = at(0);
        let mut row_box = Extent3d::new();
        row_box.add_point(pt(i, j)?);
        for k in 1..=last {
            let (i, j) = at(k);
            row_box.add_point(pt(i, j)?);
            if row_box.size().max_dimension() > tolerance {
                return Ok(false);
            }
        }
        Ok(true)
    };
    let row = |ii: i64| collapsed(i_m, &|jj| (ii, jj));
    let column = |jj: i64| collapsed(i_n, &|ii| (ii, jj));

    // the weight of control point `(i, j)`: 1 in a non-rational net, and for a
    // non-rational point of a rational one (whose weight the net holds as 0)
    let weight = |i: i64, j: i64| -> Result<f64> {
        if net.weights.is_empty() {
            return Ok(1.0);
        }
        let w = *net
            .weights
            .get(net_index(net.v_count, i, j)?)
            .ok_or_else(|| invalid("control point index past the net"))?;
        Ok(if w == 0.0 { 1.0 } else { w })
    };
    // whether the iso line supported by the collapsed lines from `lo` on, with basis
    // values `n` at its knot, is one point: the box of its control points `C_k` (point
    // `k` in `0..=last` of line `l` at `at(l, k)`) has no side longer than the tolerance;
    // weights that are not positive leave the collapsed lines to decide, as without them;
    // the `C_k` are taken as offsets from the first point of line `lo`, so that their
    // rounding does not grow with the distance from the origin
    let one_point = |lo: i64,
                     n: &[f64],
                     degree: i64,
                     last: i64,
                     at: &dyn Fn(i64, i64) -> (i64, i64)|
     -> Result<bool> {
        let (i, j) = at(lo, 0);
        let reference = pt(i, j)?;
        let mut largest = 0.0_f64; // the support's largest coordinate, `M`
        let mut iso = Extent3d::new();
        for k in 0..=last {
            let (mut x, mut y, mut z, mut total) = (0.0, 0.0, 0.0, 0.0);
            for (l, &n_l) in (lo..).zip(n) {
                let (i, j) = at(l, k);
                let p = pt(i, j)?;
                largest = largest.max(p.x.abs()).max(p.y.abs()).max(p.z.abs());
                let nw = n_l * weight(i, j)?;
                x += nw * (p.x - reference.x);
                y += nw * (p.y - reference.y);
                z += nw * (p.z - reference.z);
                total += nw;
            }
            if total.is_nan() || total <= 0.0 {
                return Ok(true);
            }
            iso.add_point(Point3::new(x / total, y / total, z / total));
            if iso.size().max_dimension() > tolerance {
                return Ok(false);
            }
        }
        // the rounding of the C_k, in units of u = EPSILON / 2 times M (every
        // coordinate within M, every offset within 2M, and the convex combination
        // C_k too): each Euclidean point carries u (its division by the weight), so an
        // offset 2u, plus u of its own 2M: 4; the products and the sums of the L lines
        // (L <= degree) 2u(L + 1) on the numerator and as much again through the
        // denominator and the division: 4L + 4; the basis values' relative error
        // (degree levels of a product, a quotient and a sum each, 3 degree u) moves a
        // convex combination of offsets at most 4M apart by 12 degree; the box's
        // difference of two values within 2M, 2. Together at most 10 + 16 degree,
        // that is (5 + 8 degree) EPSILON M. A box within the tolerance only after
        // that margin is a certified point; where the margin alone reaches the
        // tolerance no collapse can be certified.
        let factor = u16::try_from(degree).map_or(f64::INFINITY, |d| 5.0 + 8.0 * f64::from(d));
        let margin = factor * f64::EPSILON * largest;
        Ok(iso.size().max_dimension() + margin <= tolerance)
    };
    let rows_point = |lo: i64, n: &[f64]| one_point(lo, n, degree_u, i_m, &|l, k| (l, k));
    let columns_point = |lo: i64, n: &[f64]| one_point(lo, n, degree_v, i_n, &|l, k| (k, l));
    let (_, mults_u) = b.knots(SurfParamType::U, None)?;
    let (_, mults_v) = b.knots(SurfParamType::V, None)?;
    // every interior row, then every interior column (upstream stops at the first line
    // that is not collapsed, so it reads row 1 only)
    for ii in 1..i_n {
        if row(ii)?
            && iso_line_collapses(
                ii,
                i_n,
                degree_u,
                nurb.u_knots(),
                &mults_u,
                &row,
                &rows_point,
            )?
        {
            return Ok(true);
        }
    }
    for jj in 1..i_m {
        if column(jj)?
            && iso_line_collapses(
                jj,
                i_m,
                degree_v,
                nurb.v_knots(),
                &mults_v,
                &column,
                &columns_point,
            )?
        {
            return Ok(true);
        }
    }

    Ok(false)
}

/// Whether the collapsed control line `at` (of `0..=last`, `line(l)` telling whether line
/// `l` is collapsed) makes an iso line of the surface a point: an interior knot of
/// multiplicity `m` whose first index is `k` (of the knot vector `knots`, `mults` the
/// multiplicities of its values, degree `degree`) has the lines `k + m - 1 - degree ..= k - 1`
/// as the support of its iso line (the lines whose basis functions are not zero there; past `m = degree`,
/// line `k - 1` on one side and line `k + m - 1 - degree` on the other), and that iso line
/// is a point when every line of a support holding `at` is collapsed and, for a support of
/// more than one line, `one_point(lo, n)` says the iso line is one point (`n` the basis
/// values of lines `lo..=hi` at the knot).
fn iso_line_collapses(
    at: i64,
    last: i64,
    degree: i64,
    knots: &[f64],
    mults: &[usize],
    line: &dyn Fn(i64) -> Result<bool>,
    one_point: &dyn Fn(i64, &[f64]) -> Result<bool>,
) -> Result<bool> {
    let mut c = 0;
    for (i, &m) in mults.iter().enumerate() {
        let m = count(m)?;
        c += m;
        if i == 0 || i + 1 == mults.len() {
            continue;
        }
        let k = c - m;
        let (lo, hi) = (k + m - 1 - degree, k - 1);
        let supports = if lo <= hi {
            [(lo, hi), (lo, hi)]
        } else {
            [(hi, hi), (lo, lo)]
        };
        for (lo, hi) in supports {
            if lo < 0 || hi > last || at < lo || at > hi {
                continue;
            }
            let mut all = true;
            for l in lo..=hi {
                all &= line(l)?;
            }
            if all && (lo == hi || one_point(lo, &support_basis(knots, degree, k, lo, hi)?)?) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The basis values of degree `degree` of lines `lo..=hi` at knot index `k` of `knots`
/// (the support of the iso line there, more than one line, so the knot's multiplicity is
/// below the degree and its basis continuous).
fn support_basis(knots: &[f64], degree: i64, k: i64, lo: i64, hi: i64) -> Result<Vec<f64>> {
    let u = *usize::try_from(k)
        .ok()
        .and_then(|k| knots.get(k))
        .ok_or_else(|| invalid("knot index past the knots"))?;
    let p = usize::try_from(degree).map_err(|_| invalid("negative degree"))?;
    let basis = KnotVector::from_slice(knots)?.basis_eval(p, u, Side::Left)?;
    let first = count(basis.span)? - degree;
    Ok((lo..=hi)
        .map(|l| {
            usize::try_from(l - first)
                .ok()
                .and_then(|i| basis.values.get(i))
                .copied()
                .unwrap_or(0.0)
        })
        .collect())
}

/// `SmPointGrid(sPoints, lRowSize, dTol3d, bClosedCol, bClosedRow, ...)` followed by
/// `HasNonMonotonicPoints` (`SetUpMonotonic`): whether a row or column of the grid of
/// `points` (`row_size` per row) turns back by more than 170 degrees between
/// neighbouring differences (coincident pairs skipped). As upstream, a failing column
/// clears the row flag.
///
/// Closed rows and columns compare the final difference with the closing difference
/// as well (#2683); upstream omits that last turn.
///
/// A pair counts as coincident below an absolute `SM_EFF_ZERO`, as upstream. Test #5 of
/// `AssertValid` takes [`grid_has_non_monotonic_points_to_rounding`] instead, which counts
/// a step within the rounding of the two points it is between; this entry point is left
/// for the curved Setback fill's net certificate (#2366), whose own criterion is #2243's
/// question.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a zero row size (upstream divides by zero) or
/// an index past the points (a partial last row).
pub fn grid_has_non_monotonic_points(
    points: &[Point3],
    row_size: usize,
    closed_col: bool,
    closed_row: bool,
) -> Result<bool> {
    grid_non_monotonic(
        points,
        row_size,
        closed_col,
        closed_row,
        Zero::Absolute,
        Poles::default(),
        0.0,
    )
}

/// [`grid_has_non_monotonic_points`] taking a step for no step when it is within the
/// rounding of the two control points it is between ([`step_within_rounding`]), instead
/// of upstream's absolute `SM_EFF_ZERO`, and keeping the last step that had a direction
/// as the one the next is compared against. This is what `AssertValid` test #5 asks, so
/// it is solidcore's result for a B-spline surface; the difference from
/// `SmPointGrid::SetUpMonotonic` is recorded in `WR-737`.
///
/// A direction is what the pass reads off a step, and a step shorter than the rounding of
/// its own endpoints has none: the two points are one point as far as the numbers can
/// say. Upstream tests an absolute `SM_EFF_ZERO` instead, and one ulp of a coordinate is
/// above 1e-12 past about 8192 mm from the origin, so a collapsed or repeated row that
/// carries one-ulp noise there reads as a zigzag reversing at every point, where the whole
/// row is one point to rounding (WR-737, #2560). A width fixed in millimetres is not the
/// criterion either: a net whose steps really are that short would hide a reversal behind
/// it. The bound grows with the coordinates instead, and stays exact at any distance from
/// the origin.
///
/// Upstream replaces the last difference with the skipped one, which costs nothing at an
/// absolute `SM_EFF_ZERO` but here would make the step after a passed-over one be passed
/// over too, so a reversal across a step of rounding would go unseen. A step within
/// rounding carries no direction, so it is passed over instead and the last one that had a
/// direction is kept (#2560).
/// For a closed line this includes the comparison between the last and first steps
/// carrying a direction, across any coincident steps at the seam (#2683).
///
/// # Errors
///
/// Those of [`grid_has_non_monotonic_points`].
pub fn grid_has_non_monotonic_points_to_rounding(
    points: &[Point3],
    row_size: usize,
    closed_col: bool,
    closed_row: bool,
) -> Result<bool> {
    grid_non_monotonic(
        points,
        row_size,
        closed_col,
        closed_row,
        Zero::Rounding,
        Poles::default(),
        0.0,
    )
}

/// A bound on the rounding of the step from `p0` to `p1`, both Euclidean control points of
/// a net: within it the step is no step.
///
/// The bound is the one the pole classifier of the layer split certifies, `eval::collapse`
/// (`crates/solidcore/src/eval/collapse.rs`); both use the shared `u` and `gamma_k` from
/// [`crate::nurbs::math`]:
/// `Hom::euclid` returns each Euclidean point `P = x / w` with a bound
/// `e = (sqrt(3) ex + |P| ew) / (|w| - ew) + 2 u |P|` on its rounding, from the error
/// `(ex, ew)` of the homogeneous point it comes from, and a step is zero when
/// `|P1 - P0| <= e0 + e1 + gamma_3 (|P0| + |P1|)`, the last term covering the subtraction.
/// A net read off a surface (`GetControlPointNet`) divides the stored homogeneous points,
/// which are exact as stored, so `ex = ew = 0` and `e = 2 u |P|` per point: the
/// homogeneous half of `Hom::euclid` has nothing to contribute here. The weight is
/// in the bound through `|P| = |x| / |w|`, which a bound on the coordinates alone misses
/// (a sphere's pole rows carry `w = sqrt(2) / 2`).
fn step_within_rounding(p0: Point3, p1: Point3) -> f64 {
    let (l0, l1) = (p0.length(), p1.length());
    2.0 * UNIT * (l0 + l1) + gamma(3) * (l0 + l1)
}

/// How the monotonicity pass recognises a step too short to carry a direction, and what
/// becomes of it.
#[derive(Clone, Copy)]
enum Zero {
    /// Upstream: shorter than an absolute `SM_EFF_ZERO`, and carried forward as the
    /// difference the next step is compared against.
    Absolute,
    /// Within the rounding of the two points it is between
    /// ([`step_within_rounding`]), and passed over, so that the last step that had a
    /// direction stays the one the next is compared against.
    Rounding,
}

impl Zero {
    /// Whether the `step` from `p0` to `p1` is too short to carry a direction.
    fn is_zero(self, step: Vec3, p0: Point3, p1: Point3) -> bool {
        match self {
            Zero::Absolute => step.length_squared() < EFF_ZERO_SQ,
            Zero::Rounding => step.length() <= step_within_rounding(p0, p1),
        }
    }

    /// Whether such a step becomes the difference the next step is compared against.
    fn carries_forward(self) -> bool {
        matches!(self, Zero::Absolute)
    }
}

/// The end rows and columns of a net that are poles: every control point within a tolerance
/// of the others. The surface is one point along such a line, so its steps are the noise of
/// whatever made the net and carry no direction, however they compare with the rounding of
/// their own points ([`Zero::Rounding`]): the corner patch of a shell, 3000 mm from the
/// origin, has a pole whose five points alternate by 7.3e-12, sixteen units in the last
/// place (tangency-labs/solidcraft#32234). An interior line within the tolerance is no
/// pole; tests #2 and #3 speak for it, at the same tolerance and by the same box.
///
/// The surface along the line lies in the hull of its control points only where their weights
/// are positive. With a zero or negative weight a line of close points can carry a long curve,
/// so a line with such a weight, or one that is not finite, is no pole.
#[derive(Clone, Copy, Default)]
struct Poles {
    /// The first and the last row.
    rows: [bool; 2],
    /// The first and the last column.
    cols: [bool; 2],
}

impl Poles {
    /// The poles of `net`: its end lines whose points lie in a box no side of which is
    /// longer than `tol` and whose weights are finite and positive.
    fn of(net: &ControlPointNet, tol: f64) -> Result<Self> {
        let (rows, cols) = (net.u_count, net.v_count);
        if rows == 0 || cols == 0 {
            return Ok(Self::default());
        }
        let pole = |start: usize, step: usize, len: usize| -> Result<bool> {
            let mut line = Extent3d::new();
            for l in 0..len {
                let at = start + l * step;
                // (a non-rational net has no weights)
                if net
                    .weights
                    .get(at)
                    .is_some_and(|w| !w.is_finite() || *w <= 0.0)
                {
                    return Ok(false);
                }
                let p = net.points.get(at);
                line.add_point(*p.ok_or_else(|| invalid("point grid index past the points"))?);
            }
            Ok(line.size().max_dimension() <= tol)
        };
        Ok(Self {
            rows: [pole(0, 1, cols)?, pole((rows - 1) * cols, 1, cols)?],
            cols: [pole(0, cols, rows)?, pole(cols - 1, cols, rows)?],
        })
    }

    /// Whether row `i` of `count` is a pole.
    const fn row(self, i: usize, count: usize) -> bool {
        (self.rows[0] && i == 0) || (self.rows[1] && i + 1 == count)
    }

    /// Whether column `j` of `count` is a pole.
    const fn col(self, j: usize, count: usize) -> bool {
        (self.cols[0] && j == 0) || (self.cols[1] && j + 1 == count)
    }
}

/// Test #5's turn between two successive differences that carry a direction.
fn turns_back(v1: Vec3, v0: Vec3) -> bool {
    let ang_rad = v1.angle_between(v0).unwrap_or(0.0); // out: 0 to Pi
    rad_to_deg(ang_rad) > 170.0
}

/// (not upstream) Whether one open line of control points turns back on itself, read as test #5
/// reads a net's rows and columns ([`grid_has_non_monotonic_points_to_rounding`]): two steps
/// that follow each other, those within rounding passed over, more than 170 degrees apart.
pub(crate) fn control_line_turns_back(line: &[Point3]) -> bool {
    let mut last = None;
    line.iter().zip(line.iter().skip(1)).any(|(&p, &q)| {
        let step = q - p;
        if Zero::Rounding.is_zero(step, p, q) {
            return false;
        }
        last.replace(step)
            .is_some_and(|last| turns_back(step, last))
    })
}

/// Whether a closed line turns back at its seam, `last` being its last step and `first` its
/// first, over a closing step `gap` that is only the line's closure (`None` where the closing
/// step has no direction or is a step of the line, `first` then being that step). The turn
/// between the two has to be a reversal, and one read through the gap as well: two turns that
/// share a sharp corner at the seam between them pass with the gap as a step, and passing over
/// it must not refuse them.
fn seam_turns_back(first: Vec3, last: Vec3, gap: Option<Vec3>) -> bool {
    turns_back(first, last) && gap.is_none_or(|gap| turns_back(gap, last) || turns_back(first, gap))
}

/// [`grid_has_non_monotonic_points`] over a way of recognising a step that carries no
/// direction (`zero`), passing over such a step instead of making it the last difference
/// where `zero` says so, and over the steps along the net's `poles`.
///
/// The step of a closed line from its last point to its first carries no direction where it
/// is `seam_gap` or shorter: the tolerance the line was found closed within, 0 for none. A
/// section whose end misses its start by a rounding error closes with a step of that error,
/// which points any way, and read as a direction it refuses a sound loft. The turn between the
/// steps on either side of the seam is still compared ([`seam_turns_back`]), so a `seam_gap`
/// only ever passes more lines than 0 does.
fn grid_non_monotonic(
    points: &[Point3],
    row_size: usize,
    closed_col: bool,
    closed_row: bool,
    zero: Zero,
    poles: Poles,
    seam_gap: f64,
) -> Result<bool> {
    if row_size == 0 {
        return Err(invalid("point grid row size is zero"));
    }
    let at = |i: usize| -> Result<Point3> {
        points
            .get(i)
            .copied()
            .ok_or_else(|| invalid("point grid index past the points"))
    };
    let size = points.len();
    let col_cnt = row_size;
    let row_cnt = size / row_size;
    let monotonic_col = true;
    let mut monotonic_row = true;

    // First the rows (constant i, varying j)
    let mut idx = 0;
    let mut ii = 0;
    while ii < row_cnt && monotonic_row {
        if poles.row(ii, row_cnt) {
            idx += row_size;
            ii += 1;
            continue;
        }
        // pick iteration bounds for closed and open cases
        let (mut j0, mut j1) = if closed_row {
            (idx + row_size - 1, idx)
        } else {
            (idx, idx + 1)
        };

        // get first point pair difference
        let mut vec0 = at(j1)? - at(j0)?;
        let mut zero0 = zero.is_zero(vec0, at(j0)?, at(j1)?);
        let gap = (closed_row && !zero0 && vec0.length() <= seam_gap).then_some(vec0);
        zero0 |= gap.is_some();
        let mut first_direction = (!zero0).then_some(vec0);

        // next row start
        idx += row_size;

        // for every pair of points in this row
        j1 += 1;
        j0 = j1 - 1;
        while j1 < idx {
            let vec1 = at(j1)? - at(j0)?;
            let zero1 = zero.is_zero(vec1, at(j0)?, at(j1)?);

            // skip coincident control points
            if zero0 || zero1 {
                // A directionless closing step must not prevent the rounding walk
                // from closing against the first real direction it encounters.
                if !zero.carries_forward() && !zero1 && first_direction.is_none() {
                    first_direction = Some(vec1);
                }
                // a step that carries no direction does not become the difference the
                // next step is compared against unless `zero` carries it forward
                // (upstream does, and a reversal across it goes unseen); until a step
                // with a direction has been seen there is nothing to keep
                if zero.carries_forward() || zero0 {
                    vec0 = vec1;
                    zero0 = zero1;
                }
                j1 += 1;
                j0 = j1 - 1;
                continue;
            }

            // look for change in direction
            if turns_back(vec1, vec0) {
                monotonic_row = false;
                break;
            }

            vec0 = vec1;
            zero0 = zero1;
            j1 += 1;
            j0 = j1 - 1;
        }
        if closed_row
            && !zero0
            && first_direction.is_some_and(|first| seam_turns_back(first, vec0, gap))
        {
            monotonic_row = false;
        }
        ii += 1;
    }

    // for every col
    let mut idx = 0;
    let mut jj = 0;
    while jj < col_cnt && monotonic_col {
        if poles.col(jj, col_cnt) {
            idx += 1;
            jj += 1;
            continue;
        }
        // pick iteration bounds for closed and open cases
        let (mut i0, mut i1) = if closed_col {
            ((idx + size).wrapping_sub(row_size), idx)
        } else {
            (idx, idx + row_size)
        };

        // get first point pair difference
        let mut vec0 = at(i1)? - at(i0)?;
        let mut zero0 = zero.is_zero(vec0, at(i0)?, at(i1)?);
        let gap = (closed_col && !zero0 && vec0.length() <= seam_gap).then_some(vec0);
        zero0 |= gap.is_some();
        let mut first_direction = (!zero0).then_some(vec0);

        // next col start
        idx += 1;

        // for every pair of points in this col
        i1 += row_size;
        i0 = i1 - row_size;
        while i1 < size {
            let vec1 = at(i1)? - at(i0)?;
            let zero1 = zero.is_zero(vec1, at(i0)?, at(i1)?);

            // skip coincident control points (as in the row pass above)
            if zero0 || zero1 {
                if !zero.carries_forward() && !zero1 && first_direction.is_none() {
                    first_direction = Some(vec1);
                }
                if zero.carries_forward() || zero0 {
                    vec0 = vec1;
                    zero0 = zero1;
                }
                i1 += row_size;
                i0 = i1 - row_size;
                continue;
            }

            // look for change in direction
            if turns_back(vec1, vec0) {
                // (upstream marks the row flag here)
                monotonic_row = false;
                break;
            }

            vec0 = vec1;
            zero0 = zero1;
            i1 += row_size;
            i0 = i1 - row_size;
        }
        if closed_col
            && !zero0
            && first_direction.is_some_and(|first| seam_turns_back(first, vec0, gap))
        {
            monotonic_row = false;
        }
        jj += 1;
    }

    // HasNonMonotonicPoints
    Ok(!(monotonic_col && monotonic_row))
}

/// The `SmBSplineCurve` part of a curve derived from it, with its NURB
/// (`GetOrCreateGwNurbPointer`; a failed make is ignored).
fn curve_b_spline<'a>(k: &Kernel, c: &'a Curve) -> Result<Cow<'a, BSplineCurve>> {
    Ok(match c.kind() {
        CurveKind::BSpline(b) => Cow::Borrowed(b),
        CurveKind::Line(l) => l.base_with_nurb()?,
        CurveKind::Ellipse(e) => {
            if e.base().gw_nurb().is_some() {
                Cow::Borrowed(e.base())
            } else {
                let mut e = e.clone();
                ignore_status(e.make_nurb(k))?;
                Cow::Owned(e.base().clone())
            }
        }
        CurveKind::Hyperbola(h) => {
            if h.base().gw_nurb().is_some() {
                Cow::Borrowed(h.base())
            } else {
                let mut h = h.clone();
                ignore_status(h.make_nurb(None))?;
                Cow::Owned(h.base().clone())
            }
        }
        CurveKind::Parabola(p) => {
            if p.base().gw_nurb().is_some() {
                Cow::Borrowed(p.base())
            } else {
                let mut p = p.clone();
                ignore_status(p.make_nurb(None))?;
                Cow::Owned(p.base().clone())
            }
        }
        _ => return Err(invalid("curve is not an SmBSplineCurve")),
    })
}

/// `GetSTEPInterval` of a curve derived from `SmBSplineCurve`.
fn curve_step_interval(c: &Curve) -> Result<Extent1d> {
    crate::surface::surf_of_revolution::p1::gen_step_interval(c)
}

/// `SmBSplineSurface::HasSameParameterization(eAnalyticDirection, eNurbDirection,
/// cpOtherCurve)` of the curve with STEP interval `curve_anal` and unique knots and
/// multiplicities `curve_knots`.
fn has_same_parameterization(
    k: &Kernel,
    s: &Surface,
    analytic_dir: SurfParamType,
    nurb_dir: SurfParamType,
    curve_anal: Extent1d,
    curve_knots: &(Vec<f64>, Vec<usize>),
) -> Result<bool> {
    // surface and Curve analytic parameterization locals
    let step = s.step_uv_domain();
    let surface_anal = if analytic_dir == SurfParamType::U {
        step.u_interval()
    } else {
        step.v_interval()
    };

    // surface and curve Nurb parameterization locals
    let (surface_knots, surface_mults) = s.knots_with_nurb(k, nurb_dir, None)?;
    let (curve_knots, curve_mults) = curve_knots;

    // The surface and genCurve analytic domains must be compatible
    let tol = EFF_ZERO * (1.0 + max2(surface_anal.max_dimension(), curve_anal.max_dimension()));
    let mut rtn = surface_anal.is_contained_by(&curve_anal, tol)
        && curve_anal.is_contained_by(&surface_anal, tol);

    // The surface and genCurve knot vectors must be the same
    if surface_knots.len() != curve_knots.len() {
        rtn = false;
    }

    // for every knot and multiplicity
    let mut ii = 0;
    while ii < surface_knots.len() && rtn {
        let (Some(&sk), Some(&ck), Some(&sm), Some(&cm)) = (
            surface_knots.get(ii),
            curve_knots.get(ii),
            surface_mults.get(ii),
            curve_mults.get(ii),
        ) else {
            return Err(invalid("knot and multiplicity counts differ"));
        };
        let mut test = are_same(sk, ck);
        rtn &= test;
        test &= sm == cm;
        rtn &= test;
        ii += 1;
    }

    // all done
    Ok(rtn)
}

/// [`has_same_parameterization`] of a curve derived from `SmBSplineCurve`.
fn has_same_parameterization_curve(
    k: &Kernel,
    s: &Surface,
    analytic_dir: SurfParamType,
    nurb_dir: SurfParamType,
    curve: &Curve,
) -> Result<bool> {
    let anal = curve_step_interval(curve)?;
    let knots = curve_b_spline(k, curve)?.knots(None)?;
    has_same_parameterization(k, s, analytic_dir, nurb_dir, anal, &knots)
}

// ---- SmAxis2Placement ---------------------------------------------------------------

/// `SmAxis2Placement::AssertValid` (`SM_LEVEL_0`): orthogonal unit x and y axes,
/// reported about `key` into `list`.
///
/// # Errors
///
/// Those of [`AssertReport::new`].
pub fn axis2_placement_assert_valid(
    p: &Axis2Placement,
    list: Option<&mut AssertArray>,
    key: ObjectKey,
) -> Result<bool> {
    let mut r = Reporter {
        list,
        key,
        level: 0,
        class_string: "SmAxis2Placement",
        face: None,
    };
    placement_assert_valid(p, &mut r)
}

fn placement_assert_valid(p: &Axis2Placement, r: &mut Reporter<'_>) -> Result<bool> {
    const CLASS: i64 = AXIS2_PLACEMENT_TYPE;
    const NAME: &str = "SmAxis2Placement";
    let x = p.x_axis();
    let y = p.y_axis();
    let mut rtn = true;

    // m_vXAxis and m_vYAxis are orthogonal
    let d0 = x.dot(y).abs();
    rtn &= r.report_as(CLASS, CLASS, NAME, 0, 0, d0 < EFF_ZERO, EFF_ZERO, d0)?;

    // m_vXAxis is a unit vector
    let d1 = (x.dot(x) - 1.0).abs();
    rtn &= r.report_as(CLASS, CLASS, NAME, 1, 0, d1 < EFF_ZERO, EFF_ZERO, d1)?;

    // m_vYAxis is a unit vector (the value is not made absolute, as upstream)
    let d2 = y.dot(y) - 1.0;
    rtn &= r.report_as(CLASS, CLASS, NAME, 2, 0, d2.abs() < EFF_ZERO, EFF_ZERO, d2)?;

    Ok(rtn)
}

// ---- SmPlane ------------------------------------------------------------------------

fn plane_of(s: &Surface) -> Result<&Plane> {
    match s.kind() {
        SurfaceKind::Plane(p) => Ok(p),
        _ => Err(invalid("not a plane")),
    }
}

/// Certified O(1), zero-allocation validity proof for a clean `Plane` that already carries
/// its 2×2 clamped degree-(1,1) non-rational NURB (`p.base().gw_nurb().is_some()`).
///
/// Returns `Ok(true)` only when every test of `SmSurface::AssertValid`,
/// `SmBSplineSurface::AssertValid`, `SmAxis2Placement::AssertValid`, and
/// `SmPlane::AssertValid` is mathematically guaranteed to pass without mutation; otherwise
/// returns `Ok(false)` so the caller runs the full validator verbatim.
fn clean_plane_with_nurb_valid(k: &Kernel, s: &Surface, p: &Plane) -> Result<bool> {
    let Some(nurb) = p.base().gw_nurb() else {
        return Ok(false);
    };
    // SmSurface test 0: owner type
    let owner_ok = s.owner().is_none_or(|o| {
        matches!(
            o.type_code,
            FACE_TYPE
                | OFFSET_SURFACE_TYPE
                | CRV_ON_SURF_TYPE
                | TANGENT_FIELD_TYPE
                | SRF_IN_VOLUME_TYPE
        )
    });
    if !owner_ok {
        return Ok(false);
    }

    // SmAxis2Placement tests 0..=2: finite orthonormal x/y axes
    let pos = p.position();
    let origin = pos.origin();
    let x = pos.x_axis();
    let y = pos.y_axis();
    let finite_bounded = |v: Vec3| {
        v.x.is_finite()
            && v.y.is_finite()
            && v.z.is_finite()
            && v.x.abs() < 1.0e140
            && v.y.abs() < 1.0e140
            && v.z.abs() < 1.0e140
    };
    if !finite_bounded(origin) || !finite_bounded(x) || !finite_bounded(y) {
        return Ok(false);
    }
    if x.dot(y).abs() >= EFF_ZERO
        || (x.dot(x) - 1.0).abs() >= EFF_ZERO
        || (y.dot(y) - 1.0).abs() >= EFF_ZERO
    {
        return Ok(false);
    }

    // SmPlane tests 0, 1, 3, 4: positive finite analytic domain and UV scales
    let anal = p.step_uv_domain();
    let scale = p.uv_scale();
    let anal_u_len = anal.x_length();
    let anal_v_len = anal.y_length();
    if !(anal.u_min().is_finite()
        && anal.u_max().is_finite()
        && anal.v_min().is_finite()
        && anal.v_max().is_finite()
        && anal_u_len.is_finite()
        && anal_v_len.is_finite()
        && anal_u_len > EFF_ZERO
        && anal_v_len > EFF_ZERO
        && scale.x.is_finite()
        && scale.y.is_finite()
        && scale.x > EFF_ZERO
        && scale.y > EFF_ZERO)
    {
        return Ok(false);
    }

    // Single-span clamped degree-(1,1) 2×2 non-rational NURB ->
    //   * SmBSplineSurface test 0 (has NURB), test 1 (knot mult <= deg+1, no interior knots),
    //     test 2 (no interior knots -> no internal pole), test 3 (2×2 -> no interior row/col),
    //     test 5 (2×2 open net -> 1 step per line -> strictly monotone) all pass.
    //   * SmSurface test 4 (no interior knots -> C_inf >= G1) passes.
    if nurb.p() != 1 || nurb.q() != 1 || nurb.n() != 1 || nurb.m() != 1 {
        return Ok(false);
    }
    let u_knots = nurb.u_knots();
    let v_knots = nurb.v_knots();
    let (&[u0, u0b, u1a, u1], &[v0, v0b, v1a, v1]) = (u_knots, v_knots) else {
        return Ok(false);
    };
    if !(u0.is_finite()
        && u1.is_finite()
        && v0.is_finite()
        && v1.is_finite()
        && u0 == u0b
        && u1a == u1
        && u0 < u1
        && v0 == v0b
        && v1a == v1
        && v0 < v1)
    {
        return Ok(false);
    }

    // SmPlane test 2: natural NURB domain matches analytic domain within EFF_ZERO
    let natural = Extent2d::from_bounds(u0, v0, u1, v1);
    if !natural.are_equal(&anal, EFF_ZERO) {
        return Ok(false);
    }

    // All 4 control points: non-rational, finite, bounded, matching analytic corners within
    // scaled_zero (SmPlane test 5 checks (u0,v0) and (u1,v1); checking all 4 also certifies
    // exact rectangle geometry for SmSurface tests 1, 2, 3, 5, 6 and closure in test 5/6).
    let (Ok(c00), Ok(c01), Ok(c10), Ok(c11)) = (
        nurb.cpt(0, 0),
        nurb.cpt(0, 1),
        nurb.cpt(1, 0),
        nurb.cpt(1, 1),
    ) else {
        return Ok(false);
    };
    let mut max_coord = 0.0_f64;
    let corners = [
        (Point2::new(u0, v0), c00),
        (Point2::new(u0, v1), c01),
        (Point2::new(u1, v0), c10),
        (Point2::new(u1, v1), c11),
    ];
    for (uv, cp) in corners {
        if cp.w != crate::nurbs::math::NOW {
            return Ok(false);
        }
        let nurb_pt = Point3::new(cp.x, cp.y, cp.z);
        if !finite_bounded(nurb_pt) {
            return Ok(false);
        }
        let anal_pt = p.evaluate_point(uv);
        if !finite_bounded(anal_pt) {
            return Ok(false);
        }
        let scaled_zero = EFF_ZERO * (1.0 + anal_pt.max_dimension());
        if !anal_pt.closer_than(scaled_zero, nurb_pt) {
            return Ok(false);
        }
        max_coord = max_coord
            .max(nurb_pt.max_dimension())
            .max(anal_pt.max_dimension());
    }

    // Conservative tolerance floor covering SmSurface tests 1, 2, 3, 5, 6 and
    // SmBSplineSurface closure/degeneracy queries: every side must strictly exceed 100× it.
    let face_z = s.face_zone_tol_3d()?.unwrap_or(0.0);
    let a_tol = surface_approx_tol(k, s)?;
    let z_sys = zone_tol_3d(k, SmallTopoType::NormalSize);
    let x_tol = xsect_tol_3d_from_zones(k, z_sys, z_sys);
    if !(face_z.is_finite()
        && face_z >= 0.0
        && a_tol.is_finite()
        && z_sys.is_finite()
        && x_tol.is_finite())
    {
        return Ok(false);
    }
    let safe_tol = EFF_ZERO_DEG
        .max(ZONE_TOL_3D)
        .max(z_sys)
        .max(x_tol)
        .max(face_z)
        .max(a_tol);
    let min_side = 100.0 * (safe_tol + EFF_ZERO * (1.0 + max_coord));
    let u_len_3d = anal_u_len * scale.x;
    let v_len_3d = anal_v_len * scale.y;
    if !(u_len_3d.is_finite() && v_len_3d.is_finite() && u_len_3d > min_side && v_len_3d > min_side)
    {
        return Ok(false);
    }
    let p00 = Point3::new(c00.x, c00.y, c00.z);
    let p01 = Point3::new(c01.x, c01.y, c01.z);
    let p10 = Point3::new(c10.x, c10.y, c10.z);
    let p11 = Point3::new(c11.x, c11.y, c11.z);
    Ok(!(p00.distance(p10) <= min_side
        || p01.distance(p11) <= min_side
        || p00.distance(p01) <= min_side
        || p10.distance(p11) <= min_side))
}

/// `SmPlane::AssertValid`.
fn plane_assert_valid(k: &Kernel, s: &Surface, r: &mut Reporter<'_>) -> Result<bool> {
    let p = plane_of(s)?;
    if k.memoize_curve_caches && r.bases() && clean_plane_with_nurb_valid(k, s, p)? {
        k.check_cancelled("surface::surface::assert_valid")?;
        if let Some(l) = r.list.as_deref_mut() {
            l.set_last_add(false);
        }
        return Ok(true);
    }

    let mut rtn = true;

    rtn &= if r.bases() {
        b_spline_surface_assert_valid(k, s, r)?
    } else {
        true
    };

    rtn &= placement_assert_valid(p.position(), r)?;

    let anal = p.step_uv_domain();
    rtn &= r.report(
        PLANE_TYPE,
        0,
        0,
        anal.x_length() > EFF_ZERO,
        EFF_ZERO,
        anal.x_length(),
    )?;
    rtn &= r.report(
        PLANE_TYPE,
        1,
        0,
        anal.y_length() > EFF_ZERO,
        EFF_ZERO,
        anal.y_length(),
    )?;

    if p.base().gw_nurb().is_some() {
        let natural = s.natural_uv_domain_with_nurb(k)?;

        rtn &= r.report(
            PLANE_TYPE,
            2,
            0,
            natural.are_equal(&anal, EFF_ZERO),
            EFF_ZERO,
            UNDEF,
        )?;

        for uv in [
            Point2::new(natural.u_min(), natural.v_min()),
            Point2::new(natural.u_max(), natural.v_max()),
        ] {
            let anal_pt = s.evaluate_point(k, uv)?;
            let nurb_pt = p.base().evaluate_point(uv)?;
            // Not upstream (solidcraft#32209): both points are sums from the plane's origin, so a
            // point near zero on a plane whose origin is far from it carries the rounding of
            // those sums, more than its own size shows.
            let origin = p.position().origin();
            let size = origin.max_dimension() + anal_pt.distance(origin);
            let scaled_zero = contact_reach(EFF_ZERO * (1.0 + anal_pt.max_dimension()), size);
            rtn &= r.report(
                PLANE_TYPE,
                5,
                0,
                anal_pt.closer_than(scaled_zero, nurb_pt),
                scaled_zero,
                anal_pt.distance(nurb_pt),
            )?;
        }
    }

    let scale = p.uv_scale();
    rtn &= r.report(PLANE_TYPE, 3, 0, scale.x > EFF_ZERO, EFF_ZERO, scale.x)?;
    rtn &= r.report(PLANE_TYPE, 4, 0, scale.y > EFF_ZERO, EFF_ZERO, scale.y)?;

    Ok(rtn)
}

// ---- SmSurfOfRevolution and derived classes --------------------------------------------

/// The `SmSurfOfRevolution` part of a cone, cylinder, sphere, torus or surface of
/// revolution, as it is now.
fn rev_of(s: &Surface) -> Result<&SurfOfRevolution> {
    match s.kind() {
        SurfaceKind::Cone(c) => Ok(c.rev()),
        SurfaceKind::Sphere(sp) => Ok(sp.base()),
        SurfaceKind::Torus(t) => Ok(t.base()),
        SurfaceKind::SurfOfRevolution(sr) => Ok(sr),
        _ => Err(invalid("not a surface of revolution")),
    }
}

/// The tolerance on a cone generator's line scale against `1/cos(half angle)`, the half
/// angle in radians. The cone keeps its half angle in degrees, so `1/cos` of it carries the
/// angle's own rounding: a few ulps of the angle, times `d(1/cos)/d(angle) = sin/cos^2`.
/// That is far below the relative `EFF_ZERO` until the cone is nearly flat (half angle near
/// 90 degrees, where cos is tiny), and then it is the larger term.
fn generator_scale_tolerance(line_scale: f64, half_angle: f64) -> f64 {
    let angle_rounding = 4.0 * f64::EPSILON * half_angle.abs();
    let conditioning = det::sin(half_angle).abs() / (det::cos(half_angle) * det::cos(half_angle));
    (1.0 + line_scale) * EFF_ZERO + conditioning * angle_rounding
}

/// Not upstream (tangency-labs/solidcraft#41119): how far the rounding of a cone's half angle `a`
/// (radians) and of an end's `height` can move the radius `r + tan(a) height` there off 0 where
/// the cone ends on its apex. `EFF_ZERO` alone is under two units in the last place of a length
/// from 4 m on and under one from 8 m on, so the two tests that read this radius refused cones no
/// double could make better. The bound counts operations (`gamma`), as every certified bound:
/// - `a` is kept in degrees by the surface and in radians by a body's record: `atan2`, then
///   scaled to degrees, to radians, to degrees and to radians again, 12 roundings `e`, and
///   `|tan(a + e) - tan(a)| <= (1 + tan^2 a) |e| / (1 - |tan a| |e|)`;
/// - `height`, `tan` and their product, 4 roundings. The sum with `r` is exact where it is near 0.
///
/// It is 0 at height 0, where the radius is `r` as stored, and where the angle does not hold the
/// apex, so that only `EFF_ZERO` is allowed: where the bound is not finite, is not under the
/// radius's whole change along the cone, or passes `EFF_ZERO_SQRT (1 + r)`, within which
/// `Cone::new_bounded` takes the angle it steps for the cone asked for.
fn end_radius_rounding(cone: &Cone, half_angle: f64, height: f64) -> f64 {
    let span = cone.rev().step_uv_domain().v_interval().length();
    let slope = det::tan(half_angle).abs();
    let turn = gamma(12) * half_angle.abs();
    let left = 1.0 - slope * turn;
    let rounding =
        height.abs() * (turn * (1.0 + slope * slope) / left + gamma(4) * slope) * (1.0 + gamma(8));
    let held = EFF_ZERO_SQRT * (1.0 + cone.base_radius().abs());
    if left > 0.0 && rounding < slope * span && rounding <= held {
        rounding
    } else {
        0.0
    }
}

fn cone_of(s: &Surface) -> Result<&Cone> {
    match s.kind() {
        SurfaceKind::Cone(c) => Ok(c),
        _ => Err(invalid("not a cone")),
    }
}

fn sphere_of(s: &Surface) -> Result<&Sphere> {
    match s.kind() {
        SurfaceKind::Sphere(sp) => Ok(sp),
        _ => Err(invalid("not a sphere")),
    }
}

fn torus_of(s: &Surface) -> Result<&Torus> {
    match s.kind() {
        SurfaceKind::Torus(t) => Ok(t),
        _ => Err(invalid("not a torus")),
    }
}

/// `GetInsideOut` of a curve derived from `SmBSplineCurve` ([`Curve::inside_out_bit`]).
fn curve_inside_out(c: &Curve) -> bool {
    c.inside_out_bit()
}

/// `GetInsideOut` of the surface (cone, sphere and torus have the bit).
fn surface_inside_out(s: &Surface) -> bool {
    match s.kind() {
        SurfaceKind::Cone(c) => c.inside_out(),
        SurfaceKind::Sphere(sp) => sp.inside_out(),
        SurfaceKind::Torus(t) => t.inside_out(),
        _ => false,
    }
}

/// `CreateGeneratorFromAngle(crContext, 0.0, pGenCurve)` followed by
/// `HasSameParameterization(SM_SP_V, m_bSwapUV ? SM_SP_U : SM_SP_V, pGenCurve)`.
fn generator_has_same_parameterization(k: &Kernel, s: &Surface) -> Result<bool> {
    let rev = rev_of(s)?;
    let gen = rev.create_generator_from_angle(k, 0.0)?;
    let nurb_dir = if rev.swap_uv() {
        SurfParamType::U
    } else {
        SurfParamType::V
    };
    has_same_parameterization_curve(k, s, SurfParamType::V, nurb_dir, &gen)
}

/// Number of sample points along the generator curve checked against the NURBS form.
const REV_GEN_SAMPLE_COUNT: usize = 4;

/// Samples a surface of revolution's generator curve at [`REV_GEN_SAMPLE_COUNT`]
/// evenly spaced parameters, rotated to `anal_min_x` (degrees), together with the
/// spatial scale spanned by those samples: the largest of their coordinate magnitudes,
/// their bounding-box diagonal, and their distance from the revolution axis.
///
/// Using this full generator scale keeps the NURBS compatibility tolerances invariant
/// when one end of a long or wide surface happens to sit near the origin.
fn revolution_generator_samples(
    k: &Kernel,
    rev: &SurfOfRevolution,
    gen: &Curve,
    anal_min_x: f64,
) -> Result<([Point3; REV_GEN_SAMPLE_COUNT], f64)> {
    let ivl = gen.natural_interval();
    let cos = det::cos(anal_min_x * PI / 180.0);
    let sin = det::sin(anal_min_x * PI / 180.0);
    let pos = rev.position();
    let o = pos.origin();
    let x = pos.x_axis();
    let y = pos.y_axis();
    let z = pos.z_axis();
    let gen_b = curve_b_spline(k, gen)?;

    let mut points = [Point3::new(0.0, 0.0, 0.0); REV_GEN_SAMPLE_COUNT];
    let mut min = Point3::new(0.0, 0.0, 0.0);
    let mut max = Point3::new(0.0, 0.0, 0.0);
    let mut coord = 0.0_f64;
    let mut max_radius = 0.0_f64;
    let mut all_finite = true;

    for (ii, slot) in points.iter_mut().enumerate() {
        let param = if ii == 0 {
            0.0
        } else if ii == REV_GEN_SAMPLE_COUNT - 1 {
            1.0
        } else {
            ii as f64 / (REV_GEN_SAMPLE_COUNT - 1) as f64
        };
        let raw = gen_b.evaluate_point(ivl.evaluate(param))?;
        let (d_r, _) = line_point_distance(o, z, raw);
        // the generator turned about the axis from where it lies, as the evaluation turns it
        // (not upstream, which takes it to lie along the placement's X axis)
        let (along_x, along_y) = ((raw - o).dot(x), (raw - o).dot(y));
        let p = raw - (along_x * x + along_y * y)
            + (along_x * (cos * x + sin * y) + along_y * (cos * y - sin * x));
        *slot = p;
        if p.x.is_finite() && p.y.is_finite() && p.z.is_finite() && d_r.is_finite() {
            if ii == 0 {
                min = p;
                max = p;
            } else {
                min.x = min2(min.x, p.x);
                min.y = min2(min.y, p.y);
                min.z = min2(min.z, p.z);
                max.x = max2(max.x, p.x);
                max.y = max2(max.y, p.y);
                max.z = max2(max.z, p.z);
            }
            coord = max2(coord, p.max_dimension());
            max_radius = max2(max_radius, d_r.abs());
        } else {
            all_finite = false;
        }
    }

    let scale = if all_finite {
        max2(max2(coord, (max - min).length()), max_radius)
    } else {
        0.0
    };
    Ok((points, scale))
}

/// `SmSurfOfRevolution::AssertValid`.
#[allow(clippy::too_many_lines)]
fn surf_of_revolution_assert_valid(k: &Kernel, s: &Surface, r: &mut Reporter<'_>) -> Result<bool> {
    const CLASS: i64 = SURF_OF_REVOLUTION_TYPE;
    let mut rtn = true;
    let mut gen_samples: Option<([Point3; REV_GEN_SAMPLE_COUNT], f64)> = None;

    if has_nurb(s) {
        rtn &= if r.bases() {
            b_spline_surface_assert_valid(k, s, r)?
        } else {
            true
        };
    }

    /*  0 */
    // m_pGenCurve shares the same context (one kernel: always)
    rtn &= r.report(CLASS, 0, 0, true, UNDEF, UNDEF)?;

    /*  1 */
    // m_vPolarConverter shares the same context (one kernel: always)
    rtn &= r.report(CLASS, 1, 0, true, UNDEF, UNDEF)?;

    let rev = rev_of(s)?;
    let anal = rev.step_uv_domain();
    if let Some(gen) = rev.gen_curve() {
        /* 11 */
        // GenCurve and Surface InsideOut bit values must match
        rtn &= r.report(
            CLASS,
            11,
            0,
            curve_inside_out(gen) == surface_inside_out(s),
            UNDEF,
            UNDEF,
        )?;

        if has_nurb(s) {
            /*  2 */
            // GenCurve Anal and NURB intervals must match appropriate Surface Domain Intervals
            let nurb_dir = if rev.swap_uv() {
                SurfParamType::U
            } else {
                SurfParamType::V
            };
            let same = has_same_parameterization_curve(k, s, SurfParamType::V, nurb_dir, gen)?;
            rtn &= r.report(CLASS, 2, 0, same, EFF_ZERO, UNDEF)?;

            /*  3 */
            // compare a GenCurve near midPoint evaluation
            if rtn && rev.polar_converter().is_polar_conversion_possible() {
                let gen_scale = if let Some((_, scale)) = gen_samples {
                    scale
                } else {
                    let sampled = revolution_generator_samples(k, rev, gen, anal.min().x)?;
                    let scale = sampled.1;
                    gen_samples = Some(sampled);
                    scale
                };
                let step_uv = anal.evaluate(0.0, 0.4567);
                let nurb_uv = s.convert_uv_from_step_to_nurbs(k, step_uv)?;
                let step_point = s.evaluate_step_point(k, step_uv)?;
                let nurb_point = s.evaluate_point(k, nurb_uv)?;
                let scaled_zero = EFF_ZERO * (1.0 + max2(step_point.max_dimension(), gen_scale));
                rtn &= r.report(
                    CLASS,
                    3,
                    0,
                    step_point.closer_than(scaled_zero, nurb_point),
                    scaled_zero,
                    step_point.distance(nurb_point),
                )?;
            }
        }
    }

    let rev = rev_of(s)?;
    let scaled_ang_zero = EFF_ZERO * 100.0 * 360.0;
    let sweep_ivl_deg = anal.u_interval();
    let sweep_min_deg = sweep_ivl_deg.min();
    let sweep_max_deg = sweep_ivl_deg.max();
    let polar = rev.polar_converter();
    let ang_count = polar.angles.len();

    if rtn && polar.is_polar_conversion_possible() {
        let first_ang_deg = *polar
            .angles
            .first()
            .ok_or_else(|| invalid("empty polar angle table"))?;
        let last_ang_deg = *polar
            .angles
            .last()
            .ok_or_else(|| invalid("empty polar angle table"))?;

        /*  4 */
        // lAngCount must be greater than one
        rtn &= r.report(CLASS, 4, 0, ang_count > 1, UNDEF, UNDEF)?;

        /*  5 */
        // First polar angle is start SweepInterval bounds
        rtn &= r.report(
            CLASS,
            5,
            0,
            are_same_to_tol(first_ang_deg, sweep_min_deg, scaled_ang_zero)
                || are_same_to_tol(first_ang_deg, sweep_max_deg, scaled_ang_zero),
            scaled_ang_zero,
            max2(
                (first_ang_deg - sweep_min_deg).abs(),
                (first_ang_deg - sweep_max_deg).abs(),
            ),
        )?;

        /*  6 */
        // Last polar angle must equal end SweepInterval bounds
        rtn &= r.report(
            CLASS,
            6,
            0,
            are_same_to_tol(last_ang_deg, sweep_min_deg, scaled_ang_zero)
                || are_same_to_tol(last_ang_deg, sweep_max_deg, scaled_ang_zero),
            scaled_ang_zero,
            max2(
                (last_ang_deg - sweep_min_deg).abs(),
                (last_ang_deg - sweep_max_deg).abs(),
            ),
        )?;
    }

    if let Some(polar_curve) = rev.polar_curve() {
        /* 12 */
        // PolarCurve InsideOut bit values must be FALSE
        rtn &= r.report(CLASS, 12, 0, !polar_curve.inside_out(), UNDEF, UNDEF)?;

        if has_nurb(s) {
            /*  7 */
            // PolarCurve Anal and NURB intervals must match appropriate Surface Domain Intervals
            let nurb_dir = if rev.swap_uv() {
                SurfParamType::V
            } else {
                SurfParamType::U
            };
            let polar_b = if polar_curve.base().gw_nurb().is_some() {
                Cow::Borrowed(polar_curve.base())
            } else {
                let mut e = polar_curve.clone();
                ignore_status(e.make_nurb(k))?;
                Cow::Owned(e.base().clone())
            };
            let knots = polar_b.knots(None)?;
            let same = has_same_parameterization(
                k,
                s,
                SurfParamType::U,
                nurb_dir,
                polar_curve.step_interval(),
                &knots,
            )?;
            rtn &= r.report(CLASS, 7, 0, same, EFF_ZERO, UNDEF)?;

            /*  8 */
            // compare a Sweep near midPoint evaluation
            if rtn && rev.polar_converter().is_polar_conversion_possible() {
                let gen_scale = if let Some((_, scale)) = gen_samples {
                    scale
                } else if let Some(gen) = rev.gen_curve() {
                    let sampled = revolution_generator_samples(k, rev, gen, anal.min().x)?;
                    let scale = sampled.1;
                    gen_samples = Some(sampled);
                    scale
                } else {
                    0.0
                };
                let step_uv = anal.evaluate(0.4567, 0.7654);
                let nurb_uv = s.convert_uv_from_step_to_nurbs(k, step_uv)?;
                let step_point = s.evaluate_step_point(k, step_uv)?;
                let nurb_point = s.evaluate_point(k, nurb_uv)?;
                let scaled_zero =
                    EFF_ZERO * 10.0 * (1.0 + max2(step_point.max_dimension(), gen_scale));
                let dist = step_point.distance(nurb_point);
                rtn &= r.report(CLASS, 8, 0, dist < scaled_zero, scaled_zero, dist)?;
            }
        }
    }

    // SurfaceNurb/GenCurveNurb compatibility
    let rev = rev_of(s)?;
    if let (true, Some(gen)) = (has_nurb(s), rev.gen_curve()) {
        let part = b_spline_part(s).ok_or_else(|| invalid("not an SmBSplineSurface"))?;
        let uv_domain = s.natural_uv_domain_with_nurb(k)?;
        let swap_uv = rev.swap_uv();
        let (crv_points, gen_scale) = if let Some(sampled) = gen_samples {
            sampled
        } else {
            revolution_generator_samples(k, rev, gen, anal.min().x)?
        };
        let scaled_zero = EFF_ZERO * 100.0 * (1.0 + gen_scale);

        for (ii, &crv_point) in crv_points.iter().enumerate() {
            let param = if ii == 0 {
                0.0
            } else if ii == REV_GEN_SAMPLE_COUNT - 1 {
                1.0
            } else {
                ii as f64 / (REV_GEN_SAMPLE_COUNT - 1) as f64
            };
            let surf_u0 = part.evaluate_point(uv_domain.evaluate(0.0, param))?;
            let surf_v0 = part.evaluate_point(uv_domain.evaluate(param, 0.0))?;
            let dist_u0 = (crv_point - surf_u0).length();
            let dist_v0 = (crv_point - surf_v0).length();

            if swap_uv {
                /*  9 */
                // A GenCurve eval does not map to Surface eval within dScaledZero
                rtn &= r.report(CLASS, 9, 0, dist_v0 < scaled_zero, scaled_zero, dist_v0)?;
            } else {
                /* 10 */
                // A GenCurve eval does not map to Surface eval within dScaledZero
                rtn &= r.report(CLASS, 10, 0, dist_u0 < scaled_zero, scaled_zero, dist_u0)?;
            }
        }
    }

    /* 13 */
    // Analytic U Direction Domain too large (reported as 13, its label; upstream reports
    // it as test 2, WR-538)
    let ivl_u = anal.u_interval();
    rtn &= r.report(
        CLASS,
        13,
        0,
        ivl_u.length() <= 360.0 + EFF_ZERO_DEG,
        EFF_ZERO_DEG,
        ivl_u.length() - 360.0,
    )?;

    /* 14 */
    // Bad GenCurve Owner (upstream dereferences the generator)
    let rev = rev_of(s)?;
    let gen = rev
        .gen_curve()
        .ok_or_else(|| invalid("surface of revolution without generator"))?;
    let owner_ok = gen.owner().is_none_or(|o| o.key.0 == r.key.0);
    rtn &= r.report(CLASS, 14, 0, owner_ok, UNDEF, UNDEF)?;

    /* 15 */
    // Bad GenCurve length degenerates SurfOfRevolution to an approximate circular curve
    let degenerate = is_degenerate_curve(k, Some(gen), &gen.natural_interval(), None)?;
    rtn &= r.report(CLASS, 15, 0, !degenerate, UNDEF, UNDEF)?;

    // SM_ASSERT_REMOVE_CASCADING_REPORT(15, SmSurface, 5, this)
    if let Some(l) = r.list.as_deref_mut() {
        let key = Some(r.key);
        if l.find_report(key, 15, CLASS, key, None).is_some() {
            while let Some(i) = l.find_report(key, 5, SURFACE_TYPE, key, None) {
                l.remove_at(i);
            }
        }
    }

    Ok(rtn)
}

/// `ANALYTIC_TOL_SCALE` (`SmConfig.h`).
const ANALYTIC_TOL_SCALE: f64 = 100.0;

fn extrusion_of(s: &Surface) -> Result<&SurfOfExtrusion> {
    match s.kind() {
        SurfaceKind::SurfOfExtrusion(e) => Ok(e),
        _ => Err(invalid("not an SmSurfOfExtrusion")),
    }
}

/// `SmVector3d::AngleBetween` with its status ignored: the angle it writes, `0` when
/// a vector has zero length.
fn angle_or_zero(a: Vec3, b: Vec3) -> f64 {
    a.angle_between(b).unwrap_or(0.0)
}

/// Whether `angle_rad` is within `SM_EFF_ZERO_RAD` of `0` or `PI`, and its distance to
/// the nearer one (`smos_Min(smos_Fabs(a), smos_Fabs(a - SM_PI))`).
fn parallel_angle(angle_rad: f64) -> (bool, f64) {
    (
        is_zero_to_tol(angle_rad, EFF_ZERO_RAD) || is_zero_to_tol(angle_rad - PI, EFF_ZERO_RAD),
        min2(angle_rad.abs(), (angle_rad - PI).abs()),
    )
}

/// `GlobalPropertyAnalysis(SM_CP_PARALLEL_TO_VECTOR)` of the generator over its
/// natural interval with the extrusion vector: whether it found no solution. The
/// status is ignored, as upstream: a failed analysis leaves `sSolutions` empty (it is
/// reset on entry, and the failing check, `AngleBetween` of a zero-length extrusion
/// vector in `SmCurvePropertyGS::LocalSolve`, runs before a solution is kept), so it
/// counts as none found. [`SolidError::Unported`] still propagates.
fn no_tangent_along(k: &Kernel, gen: &Curve, extrusion_vec: Vec3, tol: f64) -> Result<bool> {
    let vectors = [extrusion_vec];
    let opts = PropertyAnalysisOptions::<OperandObject> {
        property_value: Some(0.0),
        opt_vectors: &vectors,
        want_comb: false,
        handle: None,
    };
    match gen.global_property_analysis(
        k,
        &gen.natural_interval(),
        CurvePropertyType::ParallelToVector,
        tol,
        &opts,
    ) {
        Ok(found) => Ok(found.solutions.is_empty()),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(true),
    }
}

/// The angle (degrees) by which the STEP angle `step_deg` of a circle or ellipse may come
/// back changed from its NURB parameter; `0` for every other generator, whose conversion goes
/// through no point. Not upstream.
///
/// The way back reads the angle from the NURB's point, whose coordinates are rounded at their
/// own size, however small the arc is. An error `e` of the point turns the angle by up to
/// `e / r` radians, `r` the smaller radius (`d theta = (x dy - y dx) / r^2`). `e` is the
/// coordinate-aware zero `SM_EFF_ZERO (1 + |p|)`, within which the conversion itself takes two
/// points for one ([`crate::curve::ellipse::PolarConversion::convert_to_nurbs_parameter`]).
fn arc_angle_rounding(gen: Option<&Curve>, step_deg: f64) -> f64 {
    let Some(CurveKind::Ellipse(arc)) = gen.map(Curve::kind) else {
        return 0.0;
    };
    let radius = min2(arc.radius_x.abs(), arc.radius_y.abs());
    if radius > 0.0 {
        EFF_ZERO * (1.0 + arc.step_point(step_deg).max_dimension()) / radius * 180.0 / PI
    } else {
        0.0
    }
}

/// `SmSurfOfExtrusion::AssertValid`.
#[allow(clippy::too_many_lines)]
fn surf_of_extrusion_assert_valid(k: &Kernel, s: &Surface, r: &mut Reporter<'_>) -> Result<bool> {
    const CLASS: i64 = SURF_OF_EXTRUSION_TYPE;
    let mut rtn = true;

    // call the base class AssertValid
    if has_nurb(s) {
        rtn &= if r.bases() {
            b_spline_surface_assert_valid(k, s, r)?
        } else {
            true
        };
    }

    let ext = extrusion_of(s)?;
    let extrusion_vec = ext.extrusion_vector();
    let anal = ext.step_uv_domain();

    // 0. m_vExtrusionVec is initialized and nonZero length
    rtn &= r.report(CLASS, 0, 0, !extrusion_vec.is_undef(), UNDEF, UNDEF)?;
    let length = extrusion_vec.length();
    rtn &= r.report(CLASS, 1, 0, length > EFF_ZERO, EFF_ZERO, length)?;

    // 1. AnalUVDomain Check - it has a nonZero area
    rtn &= r.report(
        CLASS,
        2,
        0,
        anal.x_length() > EFF_ZERO,
        EFF_ZERO,
        anal.x_length(),
    )?;
    rtn &= r.report(
        CLASS,
        3,
        0,
        anal.y_length() > EFF_ZERO,
        EFF_ZERO,
        anal.y_length(),
    )?;

    // 2. Domain consistency
    if let Some(gen) = ext.gen_curve() {
        /* 24 */
        // GenCurve InsideOut bit (if it has one) must be FALSE
        rtn &= r.report(CLASS, 24, 0, !curve_inside_out(gen), UNDEF, UNDEF)?;

        if has_nurb(s) {
            /* 25 */
            // GenCurve must have same parameterization as Surface in GenCurve direction
            let nurb_dir = if ext.swap_uv() {
                SurfParamType::V
            } else {
                SurfParamType::U
            };
            let same = has_same_parameterization_curve(k, s, SurfParamType::U, nurb_dir, gen)?;
            rtn &= r.report(CLASS, 25, 0, same, EFF_ZERO, UNDEF)?;
        }

        /* 26 */
        // GenCurve owner must be this SmSurfOfExtrusion object
        let owner_ok = gen.owner().is_none_or(|o| o.key.0 == r.key.0);
        rtn &= r.report(CLASS, 26, 0, owner_ok, UNDEF, UNDEF)?;

        /* 27 */
        // GenCurve context must be this SmSurfOfExtrusion context (one kernel: always)
        rtn &= r.report(CLASS, 27, 0, true, UNDEF, UNDEF)?;
    }

    // check that STEP and Nurb representations are the same
    let tol_u = EFF_ZERO * (1.0 + anal.u_interval().length());
    let tol_v = EFF_ZERO * (1.0 + anal.v_interval().length());

    if has_nurb(s) {
        const COUNT: usize = 3;
        for ii in 0..=COUNT {
            for jj in 0..=COUNT {
                // check UV conversions
                let step_uv = anal.evaluate(ii as f64 / COUNT as f64, jj as f64 / COUNT as f64);
                let nurb_uv = s.convert_uv_from_step_to_nurbs(k, step_uv)?;
                let test_step_uv = s.convert_uv_from_nurbs_to_step(k, nurb_uv)?;

                let turn_tol = tol_u + arc_angle_rounding(extrusion_of(s)?.gen_curve(), step_uv.x);
                let good_u = is_zero_to_tol(step_uv.x - test_step_uv.x, turn_tol);
                let good_v = is_zero_to_tol(step_uv.y - test_step_uv.y, tol_v);
                if !good_u || !good_v {
                    rtn &= r.report(CLASS, 5, 0, good_u, turn_tol, step_uv.x - test_step_uv.x)?;
                    rtn &= r.report(CLASS, 5, 0, good_v, tol_v, step_uv.y - test_step_uv.y)?;
                }

                // check equivalent evaluations
                let step_point = s.evaluate_step_point(k, step_uv)?;
                let nurb_point = s.evaluate_point(k, nurb_uv)?;
                let dist = step_point.distance(nurb_point);
                rtn &= r.report(
                    CLASS,
                    6,
                    0,
                    is_zero_to_tol(dist, EFF_ZERO_SQRT),
                    EFF_ZERO_SQRT,
                    dist,
                )?;
            }
        }
    }

    // (upstream dereferences the generator from here on)
    let ext = extrusion_of(s)?;
    let gen = ext
        .gen_curve()
        .ok_or_else(|| invalid("surface of extrusion without generator"))?;

    // 3. check that m_vAnalUVDomain->UInterval is defined by the genCurve analytic interval
    let gen_step = curve_step_interval(gen)?;
    rtn &= r.report(
        CLASS,
        7,
        0,
        anal.u_interval().are_equal(&gen_step, tol_u),
        tol_u,
        UNDEF,
    )?;

    // 4. check that m_vOrigin is a point on m_pGenCurve
    let gen_ivl = gen.natural_interval();
    let origin = ext.origin();
    // Not upstream (WR-511, #1508; tangency-labs/smlib#31): a coordinate-aware zero, where
    // upstream's unscaled SM_EFF_ZERO misses an origin on the curve at coordinates of ~10
    let origin_tol = EFF_ZERO * (1.0 + origin.max_dimension());
    let solutions = gen.global_point_solve(
        k,
        &gen_ivl,
        SolverOperation::Intersect,
        origin,
        origin_tol,
        SolutionRequested::All,
        &GlobalPointSolveOptions::<OperandObject>::default(),
    )?;
    rtn &= r.report(CLASS, 8, 0, !solutions.is_empty(), UNDEF, UNDEF)?;

    // 5. Check cached m_vCurvePoint/m_vCurveVec information
    let pnt = gen.evaluate_point(k, gen_ivl.evaluate(0.45678))?;
    let tol =
        ANALYTIC_TOL_SCALE * EFF_ZERO * (1.0 + ext.origin().max_dimension() + pnt.max_dimension());

    let lin = gen.is_linear(k, tol, false)?;
    let planar = gen.is_planar(k, tol)?;
    let curve_point = ext.curve_point();
    let curve_vec = ext.curve_vec();
    if lin.linear {
        // m_vCurvePoint = Point on line, m_vCurveVec = Line Tangent
        let (dist, _) = line_point_distance(lin.line_point, lin.line_tangent, curve_point);
        let (parallel, off) = parallel_angle(angle_or_zero(lin.line_tangent, curve_vec));
        // Not upstream (WR-511, #34632): coordinate-aware zero matching Test #8 above,
        // where upstream's unscaled EFF_ZERO (1e-12) is under 1 ULP at 30 m coordinates.
        let point_tol = EFF_ZERO
            * (1.0
                + curve_point
                    .max_dimension()
                    .max(lin.line_point.max_dimension()));
        rtn &= r.report(
            CLASS,
            11,
            0,
            is_zero_to_tol(dist, point_tol),
            EFF_ZERO,
            dist,
        )?;
        rtn &= r.report(CLASS, 12, 0, parallel, EFF_ZERO_RAD, off)?;
    } else if planar.is_planar {
        // m_vCurvePoint = Point on Plane, m_vCurveVec = Plane Normal
        let dist = plane_point_distance(planar.point, planar.normal, curve_point)
            .map_err(|_| invalid("plane distance not computed (uninitialised upstream)"))?;
        let (parallel, off) = parallel_angle(angle_or_zero(planar.normal, curve_vec));
        // Not upstream: the coordinate-aware zero of test 8. A moved surface's point and the
        // plane found again from its moved generator are each rounded at their coordinates.
        let plane_tol =
            EFF_ZERO * (1.0 + max2(curve_point.max_dimension(), planar.point.max_dimension()));
        rtn &= r.report(
            CLASS,
            9,
            0,
            is_zero_to_tol(dist, plane_tol),
            plane_tol,
            dist,
        )?;
        rtn &= r.report(CLASS, 10, 0, parallel, EFF_ZERO_RAD, off)?;
    }

    // 6. check that every surface point is unique (no generator tangent along the sweep)
    match ext.orientation() {
        CurveOrientType::Linear => {
            let (parallel, off) = parallel_angle(angle_or_zero(lin.line_tangent, extrusion_vec));
            // geometry description check
            rtn &= r.report(
                CLASS,
                13,
                0,
                lin.linear && planar.is_planar,
                EFF_ZERO,
                UNDEF,
            )?;
            // unique sweep check
            rtn &= r.report(CLASS, 14, 0, !parallel, EFF_ZERO_RAD, off)?;
        }
        CurveOrientType::Perpendicular => {
            let (parallel, off) = parallel_angle(angle_or_zero(extrusion_vec, planar.normal));
            rtn &= r.report(
                CLASS,
                15,
                0,
                !lin.linear && planar.is_planar,
                EFF_ZERO,
                UNDEF,
            )?;
            // orthogonal sweep check
            rtn &= r.report(CLASS, 16, 0, parallel, EFF_ZERO_RAD, off)?;
        }
        CurveOrientType::Independent => {
            let off = angle_or_zero(extrusion_vec, planar.normal) - PI / 2.0;
            rtn &= r.report(
                CLASS,
                17,
                0,
                !lin.linear && planar.is_planar,
                EFF_ZERO,
                UNDEF,
            )?;
            // nonPlanar sweep check
            let nonplanar = !is_zero_to_tol(off, EFF_ZERO_RAD);
            rtn &= r.report(CLASS, 18, 0, nonplanar, EFF_ZERO_RAD, off)?;
        }
        CurveOrientType::Coplanar => {
            let off = angle_or_zero(extrusion_vec, planar.normal) - PI / 2.0;
            rtn &= r.report(
                CLASS,
                19,
                0,
                !lin.linear && planar.is_planar,
                EFF_ZERO,
                UNDEF,
            )?;
            // CoPlanar check
            rtn &= r.report(
                CLASS,
                20,
                0,
                is_zero_to_tol(off, EFF_ZERO_RAD),
                EFF_ZERO_RAD,
                off,
            )?;
            // look for points of tangency on GenCurve with the extrusion Vec direction
            let none = no_tangent_along(k, gen, extrusion_vec, tol)?;
            rtn &= r.report(CLASS, 21, 0, none, UNDEF, UNDEF)?;
        }
        CurveOrientType::NotPlanar => {
            rtn &= r.report(
                CLASS,
                22,
                0,
                !lin.linear && !planar.is_planar,
                EFF_ZERO,
                UNDEF,
            )?;
            // look for points of tangency on GenCurve with the extrusion Vec direction
            let none = no_tangent_along(k, gen, extrusion_vec, tol)?;
            rtn &= r.report(CLASS, 23, 0, none, UNDEF, UNDEF)?;
        }
        CurveOrientType::Undefined => {}
    }

    Ok(rtn)
}

/// `SmCone::AssertValid`.
fn cone_assert_valid(k: &Kernel, s: &Surface, r: &mut Reporter<'_>) -> Result<bool> {
    const CLASS: i64 = CONE_TYPE;
    let mut rtn = true;

    rtn &= if r.bases() {
        surf_of_revolution_assert_valid(k, s, r)?
    } else {
        true
    };

    let cone = cone_of(s)?;
    let top_radius = cone.top_radius();
    let bot_radius = cone.bot_radius();
    let half_angle = cone.semi_angle_deg() * (PI / 180.0);
    let bot_rounding = end_radius_rounding(cone, half_angle, cone.bot_height());
    let top_rounding = end_radius_rounding(cone, half_angle, cone.top_height());
    let (end_radius, end_rounding) = if top_radius < bot_radius {
        (top_radius, top_rounding)
    } else {
        (bot_radius, bot_rounding)
    };
    rtn &= r.report(
        CLASS,
        0,
        0,
        top_radius >= -(EFF_ZERO + top_rounding) && bot_radius >= -(EFF_ZERO + bot_rounding),
        EFF_ZERO + end_rounding,
        end_radius,
    )?;

    let pos = cone.rev().position();
    let cone_orig = pos.origin();
    let cone_z = pos.z_axis();

    let same = generator_has_same_parameterization(k, s)?;
    rtn &= r.report(CLASS, 1, 0, same, EFF_ZERO, UNDEF)?;

    let cone = cone_of(s)?;
    let line = match cone.rev().gen_curve().map(Curve::kind) {
        Some(CurveKind::Line(l)) => Some(l),
        _ => None,
    };
    rtn &= r.report(CLASS, 4, 0, line.is_some(), UNDEF, UNDEF)?;
    if let Some(line) = line {
        let line_scale = line.line_scale();
        let cone_scale = 1.0 / det::cos(half_angle);
        let tol = generator_scale_tolerance(line_scale, half_angle);
        // A tolerance at least as large as the scale it checks means the stored angle no
        // longer fixes even the magnitude of `1/cos` (it may have rounded to 90 degrees), so
        // the comparison would accept any line scale: refuse instead.
        rtn &= r.report(
            CLASS,
            5,
            0,
            tol < cone_scale && are_same_to_tol(line_scale, cone_scale, tol),
            tol,
            line_scale - cone_scale,
        )?;
    }

    let anal_ivl_v = cone.rev().step_uv_domain().v_interval();
    let apex = cone.apex(k)?;
    // Not upstream (tangency-labs/solidcraft#41119): the apex may pass an end by that end's
    // rounding, which moves the height where the radius is 0 by itself over the slope. A cylinder
    // has no apex, and its slope of 0 is not divided by.
    let slope = det::tan(half_angle).abs();
    rtn &= r.report(
        CLASS,
        6,
        0,
        apex.is_cylinder
            || apex.param <= anal_ivl_v.min() + (EFF_ZERO + bot_rounding / slope)
            || apex.param >= anal_ivl_v.max() - (EFF_ZERO + top_rounding / slope),
        EFF_ZERO,
        UNDEF,
    )?;

    let nurb_uv = s.natural_uv_domain_with_nurb(k)?.evaluate(0.45678, 0.45678);
    let flags = EvaluateFlags {
        u_side: Side::Left,
        v_side: Side::Left,
        only_upper_half: true,
        non_zero_tangents: true,
    };
    let d = s.evaluate(k, nurb_uv, 1, 1, flags)?;
    let at = |i: usize, j: usize| -> Result<Vec3> {
        d.first()
            .and_then(|_| d.get(i))
            .and_then(|row| row.get(j))
            .copied()
            .ok_or_else(|| invalid("missing derivative"))
    };
    let d0 = at(0, 0)?;
    let sweep_dir = if cone_of(s)?.rev().swap_uv() {
        at(0, 1)?
    } else {
        at(1, 0)?
    };
    let on_axis = cone_orig + (d0 - cone_orig).dot(cone_z) * cone_z;
    let sweep_z = (d0 - on_axis).cross(sweep_dir);
    rtn &= r.report(
        CLASS,
        3,
        0,
        sweep_z.dot(cone_z) > 0.0,
        0.0,
        sweep_z.dot(cone_z),
    )?;

    Ok(rtn)
}

/// `SmCylinder::AssertValid`.
fn cylinder_assert_valid(k: &Kernel, s: &Surface, r: &mut Reporter<'_>) -> Result<bool> {
    const CLASS: i64 = CYLINDER_TYPE;
    let mut rtn = true;

    rtn &= if r.bases() {
        cone_assert_valid(k, s, r)?
    } else {
        true
    };

    let cone = cone_of(s)?;
    let semi = cone.semi_angle_deg();
    rtn &= r.report(CLASS, 0, 0, is_zero(semi), EFF_ZERO, semi)?;

    let ivl_u = cone.rev().step_uv_domain().u_interval();
    rtn &= r.report(
        CLASS,
        1,
        0,
        ivl_u.length() <= 360.0 + EFF_ZERO_DEG,
        EFF_ZERO_DEG,
        ivl_u.length() - 360.0,
    )?;
    rtn &= r.report(
        CLASS,
        2,
        0,
        ivl_u.max() <= 360.0 + EFF_ZERO_DEG,
        EFF_ZERO_DEG,
        ivl_u.max() - 360.0,
    )?;
    rtn &= r.report(
        CLASS,
        2,
        0,
        ivl_u.min() >= -360.0 - EFF_ZERO_DEG,
        EFF_ZERO_DEG,
        ivl_u.min() + 360.0,
    )?;

    Ok(rtn)
}

/// `SmSphere::AssertValid`.
fn sphere_assert_valid(k: &Kernel, s: &Surface, r: &mut Reporter<'_>) -> Result<bool> {
    const CLASS: i64 = SPHERE_TYPE;
    let mut rtn = true;

    rtn &= if r.bases() {
        surf_of_revolution_assert_valid(k, s, r)?
    } else {
        true
    };

    /*  0 */
    // must have a positive radius
    let radius = sphere_of(s)?.radius();
    rtn &= r.report(CLASS, 0, 0, radius > 0.0, 0.0, radius)?;

    /*  1 */
    // GenCurve AnalInterval must equal Surface->AnalUVDomain->GetVInterval
    let same = generator_has_same_parameterization(k, s)?;
    rtn &= r.report(CLASS, 1, 0, same, EFF_ZERO, UNDEF)?;

    /*  2 */
    // Analytic U Direction Domain too large: spheres can't overlap themselves
    let anal = sphere_of(s)?.base().step_uv_domain();
    let ivl_u = anal.u_interval();
    // (bIvlTooBig == FALSE)
    let fits = ivl_u.length() <= 360.0 + EFF_ZERO_DEG;
    rtn &= r.report(CLASS, 2, 0, fits, EFF_ZERO_DEG, ivl_u.length() - 360.0)?;

    /*  3 */
    // Analytic V Direction Domain too large: limited to IvlLength <= 180 degrees
    let ivl_v = anal.v_interval();
    // (bIvlTooBig == FALSE)
    let fits = ivl_v.length() <= 180.0 + EFF_ZERO_DEG;
    rtn &= r.report(CLASS, 3, 0, fits, EFF_ZERO_DEG, ivl_v.length() - 180.0)?;

    /*  4 */
    // Analytic V Direction Domain places v=-90 pole within domain interior
    let c0 = ivl_v.contains_periodic_value(-90.0, 360.0, EFF_ZERO_DEG);
    rtn &= r.report(
        CLASS,
        4,
        0,
        !c0.contained
            || is_zero_to_tol(c0.dist_to_min, EFF_ZERO_DEG)
            || is_zero_to_tol(c0.dist_to_max, EFF_ZERO_DEG),
        EFF_ZERO_DEG,
        max2(c0.dist_to_min, c0.dist_to_max),
    )?;

    /*  5 */
    // Analytic V Direction Domain places v=+90 pole within domain interior
    let c1 = ivl_v.contains_periodic_value(90.0, 360.0, EFF_ZERO_DEG);
    rtn &= r.report(
        CLASS,
        5,
        0,
        !c1.contained
            || is_zero_to_tol(c1.dist_to_min, EFF_ZERO_DEG)
            || is_zero_to_tol(c1.dist_to_max, EFF_ZERO_DEG),
        EFF_ZERO_DEG,
        max2(c1.dist_to_min, c1.dist_to_max),
    )?;

    Ok(rtn)
}

/// `SmTorus::AssertValid` (the U and V tests read U and V and report as 3 and 4, their
/// labels, where pinned upstream reads the U interval twice and reports them as 2 and 3,
/// WR-538. A spindle torus reports test 5 for an apex inside the V interval, WR-539,
/// where upstream clears the result with no report and tests the U interval against an
/// `acos` range).
fn torus_assert_valid(k: &Kernel, s: &Surface, r: &mut Reporter<'_>) -> Result<bool> {
    const CLASS: i64 = TORUS_TYPE;
    let mut rtn = true;

    rtn &= if r.bases() {
        surf_of_revolution_assert_valid(k, s, r)?
    } else {
        true
    };

    let t = torus_of(s)?;
    let major = t.major_radius();
    let minor = t.minor_radius();
    rtn &= r.report(CLASS, 0, 0, major > 0.0, 0.0, major)?;
    rtn &= r.report(CLASS, 1, 0, minor > 0.0, 0.0, minor)?;

    let anal = t.base().step_uv_domain();
    if major < minor {
        /*  5 */
        // Not upstream (WR-539, the fork's tangency-labs/smlib@daba678): a spindle
        // torus's minor circles cross the axis where R + r cos(V) = 0, at the apexes
        // V = +-(90 + asin(R/r)) degrees; like a sphere's poles (its tests 4 and 5),
        // an apex may bound the V domain but not lie inside it.
        let apex_deg = 90.0 + sm_asin(major / minor) * 180.0 / PI;
        let apex_ivl_v = anal.v_interval();
        for apex in [apex_deg, -apex_deg] {
            let c = apex_ivl_v.contains_periodic_value(apex, 360.0, EFF_ZERO_DEG);
            // (test 5 is the fork's: labelled from the extended table, so the
            // class's `SM_GetAssertLabelList` table stays upstream's)
            let class_string = r.class_string;
            rtn &= r.report_from(
                TORUS_WITH_SPINDLE_APEX,
                CLASS,
                CLASS,
                class_string,
                5,
                0,
                !c.contained
                    || is_zero_to_tol(c.dist_to_min, EFF_ZERO_DEG)
                    || is_zero_to_tol(c.dist_to_max, EFF_ZERO_DEG),
                EFF_ZERO_DEG,
                min2(c.dist_to_min, c.dist_to_max),
            )?;
        }
    }

    let same = generator_has_same_parameterization(k, s)?;
    rtn &= r.report(CLASS, 2, 0, same, EFF_ZERO, UNDEF)?;

    // Not upstream (WR-538, the fork's tangency-labs/smlib@0cd9d08, #482): the U and V
    // tests report as 3 and 4 (their labels), and the V test reads the V interval
    // (upstream reads the U interval again)
    let ivl_u = anal.u_interval();
    rtn &= r.report(
        CLASS,
        3,
        0,
        ivl_u.length() <= 360.0 + EFF_ZERO_DEG,
        EFF_ZERO_DEG,
        ivl_u.length() - 360.0,
    )?;

    let ivl_v = anal.v_interval();
    rtn &= r.report(
        CLASS,
        4,
        0,
        ivl_v.length() <= 360.0 + EFF_ZERO_DEG,
        EFF_ZERO_DEG,
        ivl_v.length() - 360.0,
    )?;

    Ok(rtn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::nurbs::srf_basic::Surface as NlSurface;

    /// A B-spline surface of degrees `p`, `q` over the knot vectors `ku`, `kv` with
    /// the (non-rational) control points `pts` (row `i` = u).
    fn bspline(p: usize, q: usize, ku: &[f64], kv: &[f64], pts: &[[f64; 3]]) -> Surface {
        let nu = ku.len() - p - 1;
        let nv = kv.len() - q - 1;
        let net = (0..nu)
            .map(|i| {
                (0..nv)
                    .map(|j| {
                        let c = pts[i * nv + j];
                        CPoint::new(c[0], c[1], c[2], NOW)
                    })
                    .collect()
            })
            .collect();
        let nurb = NlSurface::new(net, p, q, ku.to_vec(), kv.to_vec()).unwrap();
        Surface::from(BSplineSurface::from_nurb(nurb, false))
    }

    /// The biquadratic Bezier patch with the 3 x 3 control points `pts` (row `i` = u).
    fn biquadratic(pts: &[[f64; 3]; 9]) -> BSplineSurface {
        let k = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let net = (0..3)
            .map(|i| {
                (0..3)
                    .map(|j| {
                        let c = pts[i * 3 + j];
                        CPoint::new(c[0], c[1], c[2], NOW)
                    })
                    .collect()
            })
            .collect();
        let nurb = NlSurface::new(net, 2, 2, k.to_vec(), k.to_vec()).unwrap();
        BSplineSurface::from_nurb(nurb, false)
    }

    /// #33735 entry 128: whether an interior row of control points is degenerate
    /// depends on the row's extent, not on where the row sits. Collapsed rows far
    /// from the origin that make an iso line a point are degenerate; a row spanning more than `tol` is not, even
    /// when every coordinate in it is within `tol` of zero.
    #[test]
    fn degenerate_control_point_row_ignores_placement() {
        let tol = 1e-3;

        // Interior rows (u indices 1 and 2, the support of the quadratic's interior
        // knot) collapsed onto one point at (1000, 1000, 1000): the iso line there is
        // that point.
        let c = 1000.0;
        let far = quadratic_rows(&[
            [
                [c - 10.0, c - 10.0, c],
                [c - 10.0, c, c],
                [c - 10.0, c + 10.0, c],
            ],
            [[c, c, c]; 3],
            [[c, c, c]; 3],
            [
                [c + 10.0, c - 10.0, c],
                [c + 10.0, c, c],
                [c + 10.0, c + 10.0, c],
            ],
        ]);
        assert!(has_degenerate_control_point_row(&far, tol).unwrap());

        // A small net around the origin: the interior row and column each span
        // 1.8 * tol, every coordinate is within 0.9 * tol of zero.
        let d = 0.9 * tol;
        let mut small = [[0.0; 3]; 9];
        for i in 0..3 {
            for j in 0..3 {
                small[i * 3 + j] = [d * (j as f64 - 1.0), d * (i as f64 - 1.0), 0.0];
            }
        }
        assert!(!has_degenerate_control_point_row(&biquadratic(&small), tol).unwrap());
    }

    /// The quadratic-by-quadratic patch with the control rows `rows` (each 3 points
    /// across v), clamped uniform knots along u.
    fn quadratic_rows(rows: &[[[f64; 3]; 3]]) -> BSplineSurface {
        let spans = rows.len() - 2;
        let mut ku = vec![0.0; 3];
        ku.extend((1..spans).map(|s| s as f64 / spans as f64));
        ku.extend([1.0; 3]);
        quadratic_rows_knots(rows, ku)
    }

    /// [`quadratic_rows`] with the knots `ku` along u.
    fn quadratic_rows_knots(rows: &[[[f64; 3]; 3]], ku: Vec<f64>) -> BSplineSurface {
        let kv = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let net = rows
            .iter()
            .map(|r| {
                r.iter()
                    .map(|c| CPoint::new(c[0], c[1], c[2], NOW))
                    .collect()
            })
            .collect();
        let nurb = NlSurface::new(net, 2, 2, ku, kv).unwrap();
        BSplineSurface::from_nurb(nurb, false)
    }

    /// A row collapsed beside a pole row is the pole's fan, not a degenerate row: the
    /// horn torus's quarter tube from its outer top to where it touches the axis (major
    /// = minor = 1, axis z through the origin, the sweep a quarter turn about it) has
    /// its pole row on the axis at the origin and its middle row, the tube's tangent
    /// control point, on the axis at (0, 0, 1). The swept turns of a round about a boss
    /// are such tori. A run of collapsed rows through a whole span (here the first
    /// three of four rows of a quadratic) leaves that span a curve, and stays
    /// degenerate; so does a collapsed row the surface passes through (at a knot of
    /// multiplicity equal to the degree).
    #[test]
    fn a_pole_fan_is_not_a_degenerate_row() {
        let tol = 1e-6;
        // rows: the tube's top (ρ = 1, h = 1), its tangent point on the axis (0, 1),
        // the pole (0, 0); across each, a quarter circle of radius ρ about z
        let ring = |rho: f64, h: f64| [[rho, 0.0, h], [rho, rho, h], [0.0, rho, h]];
        let horn_quarter = quadratic_rows(&[ring(1.0, 1.0), ring(0.0, 1.0), ring(0.0, 0.0)]);
        assert!(!has_degenerate_control_point_row(&horn_quarter, tol).unwrap());
        // the same tube run the other way: the pole row first
        let from_pole = quadratic_rows(&[ring(0.0, 0.0), ring(0.0, 1.0), ring(1.0, 1.0)]);
        assert!(!has_degenerate_control_point_row(&from_pole, tol).unwrap());
        // three collapsed rows of a quadratic: the first span is a curve
        let span = quadratic_rows(&[
            ring(0.0, 0.0),
            ring(0.0, 1.0),
            ring(0.0, 2.0),
            ring(1.0, 3.0),
        ]);
        assert!(has_degenerate_control_point_row(&span, tol).unwrap());
        // a collapsed row the surface passes through (a double knot of a quadratic
        // there): the surface pinches to a point between two rings
        let pinched = quadratic_rows_knots(
            &[
                ring(1.0, 0.0),
                ring(0.0, 1.0),
                ring(0.0, 2.0),
                ring(1.0, 3.0),
                ring(1.0, 4.0),
            ],
            vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0],
        );
        assert!(has_degenerate_control_point_row(&pinched, tol).unwrap());
    }

    /// A collapsed middle row of a single quadratic span is not a degenerate row: the
    /// quadratic loft through the circles of radius 20, 10, 20 at z = 0, 20, 40 (the
    /// kernel rig's ladder case `007-loft-three-circles`) interpolates its middle
    /// section, so its middle control row is `2 C(1/2) - (C(0) + C(1)) / 2`: every
    /// point of it at (0, 0, 20), on the axis, while each section is a circle of
    /// radius `r(t) = 20 (1 - t)^2 + 20 t^2 >= 10`. No iso line of the surface is a
    /// point, so the surface is regular; the row only steers it. Away from the origin,
    /// as here, upstream's check (the box's largest coordinate) passed it too.
    #[test]
    fn a_collapsed_row_inside_a_span_is_not_degenerate() {
        let tol = ZONE_TOL_3D / 10.0;
        let ring = |rho: f64, h: f64| [[rho, 0.0, h], [rho, rho, h], [0.0, rho, h]];
        let waist = quadratic_rows(&[ring(20.0, 0.0), ring(0.0, 20.0), ring(20.0, 40.0)]);
        assert!(!has_degenerate_control_point_row(&waist, tol).unwrap());
    }

    /// The B-spline surface of degrees `p`, `q` over the knots `ku`, `kv` with the
    /// control rows `rows` (row `i` = u, each across v).
    fn net_surface(
        p: usize,
        q: usize,
        ku: &[f64],
        kv: &[f64],
        rows: &[Vec<[f64; 3]>],
    ) -> BSplineSurface {
        let net = rows
            .iter()
            .map(|r| {
                r.iter()
                    .map(|c| CPoint::new(c[0], c[1], c[2], NOW))
                    .collect()
            })
            .collect();
        let nurb = NlSurface::new(net, p, q, ku.to_vec(), kv.to_vec()).unwrap();
        BSplineSurface::from_nurb(nurb, false)
    }

    /// #34157: every interior row and column is read, not only the first row. The
    /// scan stopped at the first row that was not collapsed, so a pinch further on, or
    /// across the columns, was never seen.
    #[test]
    fn a_degenerate_row_past_the_first_or_a_column_is_found() {
        let tol = 1e-6;
        let ring = |rho: f64, h: f64| vec![[rho, 0.0, h], [rho, rho, h], [0.0, rho, h]];
        let ku = [0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0];
        let k3 = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];

        // the surface pinches to a point at its double knot, through row 2; row 1 is
        // a ring
        let pinched_row = net_surface(
            2,
            2,
            &ku,
            &k3,
            &[
                ring(1.0, 0.0),
                ring(1.0, 1.0),
                ring(0.0, 2.0),
                ring(1.0, 3.0),
                ring(1.0, 4.0),
            ],
        );
        assert!(has_degenerate_control_point_row(&pinched_row, tol).unwrap());

        // the same pinch across v: column 2 collapsed onto (2, 0, 0), each row dipping
        // to it, so no interior row is collapsed
        let width = [1.0, 1.0, 0.0, 1.0, 1.0];
        let rows: Vec<Vec<[f64; 3]>> = (0..3)
            .map(|i| {
                (0..5)
                    .map(|j| [j as f64, f64::from(i) * width[j], 0.0])
                    .collect()
            })
            .collect();
        let pinched_column = net_surface(2, 2, &k3, &ku, &rows);
        assert!(has_degenerate_control_point_row(&pinched_column, tol).unwrap());

        // a plain grid with the same knots has no degenerate row or column
        let rows: Vec<Vec<[f64; 3]>> = (0..5)
            .map(|i| (0..5).map(|j| [f64::from(j), f64::from(i), 0.0]).collect())
            .collect();
        let grid = net_surface(2, 2, &ku, &ku, &rows);
        assert!(!has_degenerate_control_point_row(&grid, tol).unwrap());
    }

    /// A rational net of lines across the knots `knots` (degree `degree`), each line 3
    /// points along a single quadratic span: line `l` is `lines[l] = (x, collapsed, w)`,
    /// its points (x, 0, 0) when `collapsed`, else (x, k, 0) for point `k`, with the
    /// weights `w`, the whole net moved by `offset`. `transpose` makes the lines rows
    /// instead of columns.
    fn rational_lines(
        degree: usize,
        knots: &[f64],
        lines: &[(f64, bool, [f64; 3])],
        offset: [f64; 3],
        transpose: bool,
    ) -> BSplineSurface {
        let k3 = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let point = |k: usize, l: usize| {
            let (x, collapsed, w) = lines[l];
            let y = if collapsed { 0.0 } else { k as f64 };
            let p = [x + offset[0], y + offset[1], offset[2]];
            CPoint::new(p[0] * w[k], p[1] * w[k], p[2] * w[k], w[k])
        };
        let (rows, cols) = if transpose {
            (lines.len(), 3)
        } else {
            (3, lines.len())
        };
        let net = (0..rows)
            .map(|r| {
                (0..cols)
                    .map(|c| if transpose { point(c, r) } else { point(r, c) })
                    .collect()
            })
            .collect();
        let nurb = if transpose {
            NlSurface::new(net, degree, 2, knots.to_vec(), k3.to_vec())
        } else {
            NlSurface::new(net, 2, degree, k3.to_vec(), knots.to_vec())
        };
        BSplineSurface::from_nurb(nurb.unwrap(), false)
    }

    /// Collapsed support lines make the iso line a point only when its control points
    /// `C_k = sum_l N_l w_(k,l) P_l / sum_l N_l w_(k,l)` coincide. A quadratic with a
    /// simple knot at 1/2 (basis values 1/2, 1/2 there), its lines 1 and 2 collapsed onto
    /// (1, 0, 0) and (2, 0, 0), line 2's weights `w`: `x_k = (1 + 2 w_k) / (1 + w_k)`.
    /// Weights 1, 2, 3 give 1.5, 5/3, 1.75, a segment, and the surface is regular there;
    /// weights 2, 2, 2 give 5/3 throughout, a point; lines collapsed onto one point make a
    /// point whatever their weights. A cubic with a simple knot at 1/2 (basis values `a`,
    /// `b`, `a`), its lines 1, 2, 3 collapsed onto x = 0, 1, 2 with weights `1 + k`, 1,
    /// `1 + k`: `x_k = (b + 2 a (1 + k)) / (2 a (1 + k) + b) = 1`, a point, though the
    /// points differ and the weight profiles are not proportional (`a = 1/4`, `b = 1/2`).
    /// Line 3 moved to `2 + d` spreads the `x_k` by `d / 8`: 4 tol is not a point,
    /// tol / 4 is. Moved by (1e6, -1e6, 1e6) (every coordinate an integer, so exact; far
    /// inside `limits::MAX_COORDINATE_MAGNITUDE`, 1e150), the verdicts stay: the cubic's
    /// rounding margin there is 29 EPSILON 1e6, about 6.4e-9, under a hundredth of tol.
    /// Moved by (1e9, -1e9, 1e9) the margin is about 6.4e-6, past tol: the collapse can no
    /// longer be certified, and the surface is not called degenerate.
    #[test]
    fn collapsed_lines_with_unlike_weights_are_not_a_degenerate_row() {
        let tol = 1e-6;
        let quadratic = [0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0];
        let cubic = [0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
        let one = [1.0; 3];
        let rising = [1.0, 2.0, 3.0];
        // (as columns, as rows)
        let far = [1e6, -1e6, 1e6];
        let moved =
            |degree: usize, knots: &[f64], lines: &[(f64, bool, [f64; 3])], offset: [f64; 3]| {
                [false, true].map(|transpose| {
                    let s = rational_lines(degree, knots, lines, offset, transpose);
                    has_degenerate_control_point_row(&s, tol).unwrap()
                })
            };
        let verdicts = |degree: usize, knots: &[f64], lines: &[(f64, bool, [f64; 3])]| {
            moved(degree, knots, lines, [0.0; 3])
        };
        let two_lines = |x2: f64, w2: [f64; 3]| {
            [
                (0.0, false, one),
                (1.0, true, one),
                (x2, true, w2),
                (3.0, false, one),
            ]
        };
        let two = |x2: f64, w2: [f64; 3]| verdicts(2, &quadratic, &two_lines(x2, w2));
        assert_eq!(two(2.0, rising), [false, false], "a segment");
        assert_eq!(two(2.0, [2.0; 3]), [true, true], "proportional weights");
        assert_eq!(two(1.0, rising), [true, true], "one point");
        let three_lines = |x3: f64| {
            [
                (-1.0, false, one),
                (0.0, true, rising),
                (1.0, true, one),
                (x3, true, rising),
                (3.0, false, one),
            ]
        };
        let three = |x3: f64| verdicts(3, &cubic, &three_lines(x3));
        assert_eq!(three(2.0), [true, true], "three lines, balanced weights");
        assert_eq!(three(2.0 + 32.0 * tol), [false, false], "spread 4 tol");
        assert_eq!(three(2.0 + 2.0 * tol), [true, true], "spread tol / 4");
        assert_eq!(
            moved(3, &cubic, &three_lines(2.0), far),
            [true, true],
            "three lines, far from the origin"
        );
        assert_eq!(
            moved(3, &cubic, &three_lines(2.0), [1e9, -1e9, 1e9]),
            [false, false],
            "three lines, too far from the origin to certify"
        );
        assert_eq!(
            moved(2, &quadratic, &two_lines(2.0, rising), far),
            [false, false],
            "a segment, far from the origin"
        );
    }

    use crate::curve::curve::Curve;
    use crate::curve::ellipse::{Ellipse, EllipseOptions};
    use crate::geom::extent2d::Extent2d;
    use crate::geom::vector2d::Vec2;
    use crate::nurbs::b_spline_curve::p2::ControlPointForm;
    use crate::nurbs::crv_basic::Curve as NlCurve;
    use crate::surface::sphere::SphereOptions;
    use crate::surface::torus::TorusOptions;

    const O: Vec3 = Vec3::new(0.0, 0.0, 0.0);
    const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
    const Y: Vec3 = Vec3::new(0.0, 1.0, 0.0);

    /// Runs the check at `level` and returns its result and the failed reports as
    /// `(reporting type, test number, name, message)`.
    fn failures(s: &Surface, level: u8) -> (bool, Vec<(i64, u64, &'static str, String)>) {
        let k = Kernel::default();
        let mut list = AssertArray::new();
        let ok = s
            .assert_valid(&k, Some(&mut list), level, ObjectKey(1))
            .unwrap();
        let failed = list
            .reports()
            .iter()
            .filter(|r| !r.ok)
            .map(|r| {
                let msg = r.message.as_deref().unwrap_or_default().to_string();
                (r.reporting_type, r.test_index, r.name, msg)
            })
            .collect();
        (ok, failed)
    }

    fn assert_clean(s: &Surface) {
        for level in [0, 1, 2, LEVEL_GIVEN] {
            assert_eq!(failures(s, level), (true, vec![]), "level {level}");
        }
    }

    fn expect(s: &Surface, level: u8, want: &[(i64, u64, &str, &str)]) {
        let (ok, got) = failures(s, level);
        assert!(!ok);
        let got: Vec<_> = got
            .iter()
            .map(|(t, i, n, m)| (*t, *i, *n, m.as_str()))
            .collect();
        assert_eq!(got, want);
    }

    /// The same surface with its NURB form built (`MakeNurb`), so the `SmSurface` and
    /// `SmBSplineSurface` checks run too (a plane builds a temporary one for them anyway).
    fn with_nurb(s: Surface) -> Surface {
        if !matches!(s.kind(), SurfaceKind::Plane(_)) {
            s.kind_with_nurb(&Kernel::default()).unwrap();
        }
        s
    }

    fn plane(su: f64) -> Surface {
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        Surface::from(Plane::new(O, X, Y, Vec2::new(su, 1.0), &d))
    }

    fn cylinder() -> Surface {
        Surface::from(Cone::new_cylinder_bounded(
            O, X, Y, 2.0, 0.0, 360.0, 3.0, false, false, false,
        ))
    }

    fn cone(bot: f64) -> Surface {
        Surface::from(Cone::new_bounded(
            O, X, Y, bot, 1.0, 0.0, 360.0, 3.0, false, false, false,
        ))
    }

    fn sphere() -> Surface {
        let d = Extent2d::from_bounds(0.0, -90.0, 360.0, 90.0);
        let opts = SphereOptions {
            swap_uv: false,
            inside_out: false,
            circle_nurb: None,
        };
        Surface::from(Sphere::new(&Kernel::default(), O, X, Y, d, 2.0, opts).unwrap())
    }

    fn torus() -> Surface {
        let d = Extent2d::from_bounds(0.0, 0.0, 360.0, 360.0);
        let opts = TorusOptions {
            swap_uv: false,
            inside_out: false,
            circle_nurb: None,
        };
        Surface::from(Torus::new(&Kernel::default(), O, X, Y, d, 5.0, 1.0, opts).unwrap())
    }

    /// A surface of revolution about z of the line segment `a`-`b`.
    fn revolution(a: [f64; 3], b: [f64; 3]) -> Surface {
        let k = Kernel::default();
        let pts = vec![
            CPoint::new(a[0], a[1], a[2], NOW),
            CPoint::new(b[0], b[1], b[2], NOW),
        ];
        let line = NlCurve::new(pts, 1, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        let gen = Curve::from(BSplineCurve::from_nurb(line, 3, false));
        let d = Extent2d::from_bounds(0.0, 0.0, 360.0, 1.0);
        Surface::from(SurfOfRevolution::new(&k, gen, O, X, Y, d, false).unwrap())
    }

    /// A bicubic patch over a 4 x 4 wavy grid.
    fn bicubic_points() -> Vec<[f64; 3]> {
        let mut pts = Vec::new();
        for i in 0..4 {
            for j in 0..4 {
                pts.push([f64::from(i), f64::from(j), 0.1 * f64::from((i * 3 + j) % 4)]);
            }
        }
        pts
    }

    const BEZ3: [f64; 8] = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];

    #[test]
    fn valid_surfaces_pass_at_every_level() {
        assert_clean(&bspline(3, 3, &BEZ3, &BEZ3, &bicubic_points()));
        for s in [
            plane(1.0),
            cylinder(),
            cone(2.0),
            sphere(),
            torus(),
            revolution([2.0, 0.0, 0.0], [3.0, 0.0, 2.0]),
        ] {
            assert_clean(&s);
            assert_clean(&with_nurb(s));
        }
    }

    #[test]
    fn b_spline_knot_multiplicity_above_degree() {
        // degree 1 in u with the interior knot 0.5 twice
        let mut pts = Vec::new();
        for i in 0..4 {
            for j in 0..2 {
                pts.push([f64::from(i), f64::from(j), 0.0]);
            }
        }
        let s = bspline(
            1,
            1,
            &[0.0, 0.0, 0.5, 0.5, 1.0, 1.0],
            &[0.0, 0.0, 1.0, 1.0],
            &pts,
        );
        expect(
            &s,
            2,
            &[(
                B_SPLINE_SURFACE_TYPE,
                1,
                "Bad Knot Multiplicity",
                "SmBSplineSurface Knot multiplicity greater than surface degree",
            )],
        );
    }

    #[test]
    fn b_spline_internal_pole() {
        // the middle row of a degree-1 (u) net collapsed to one point at a C0 knot
        let mut pts = Vec::new();
        for i in 0..3 {
            for j in 0..3 {
                pts.push([f64::from(i), f64::from(j), 0.0]);
            }
        }
        for p in pts.iter_mut().skip(3).take(3) {
            *p = [1.0, 1.0, 1.0];
        }
        let s = bspline(
            1,
            2,
            &[0.0, 0.0, 0.5, 1.0, 1.0],
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            &pts,
        );
        expect(
            &s,
            2,
            &[
                (
                    SURFACE_TYPE,
                    4,
                    "Bad Surf Discontinuity",
                    "Surface sampled IsoLine contains a G1 or C0 discontinuity across a Knot Value",
                ),
                (
                    B_SPLINE_SURFACE_TYPE,
                    2,
                    "Bad Internal Pole",
                    "SmBSplineSurface has an Internal pole caused by combinations of coincident CPts",
                ),
            ],
        );
    }

    /// The failed reports' (class, test) of `s` at level 0 on kernel `k`.
    fn failed_tests(k: &Kernel, s: &Surface) -> (bool, Vec<(i64, u64)>) {
        let mut list = AssertArray::new();
        let ok = s.assert_valid(k, Some(&mut list), 0, ObjectKey(1)).unwrap();
        let failed = list
            .reports()
            .iter()
            .filter(|r| !r.ok)
            .map(|r| (r.reporting_type, r.test_index))
            .collect();
        (ok, failed)
    }

    fn torus_over(v0: f64, v1: f64, major: f64, minor: f64) -> Surface {
        let d = Extent2d::from_bounds(0.0, v0, 360.0, v1);
        let opts = TorusOptions {
            swap_uv: false,
            inside_out: false,
            circle_nurb: None,
        };
        Surface::from(Torus::new(&Kernel::default(), O, X, Y, d, major, minor, opts).unwrap())
    }

    /// WR-538 (the fork's tangency-labs/smlib@0cd9d08, #482): a torus whose V interval
    /// runs past a turn. Upstream tests the U interval twice and never the V one; the V
    /// test (4) fails.
    #[test]
    fn wr_538_torus_check_reads_its_v_interval() {
        let s = torus_over(0.0, 400.0, 5.0, 1.0);
        let k = Kernel::default();
        let (ok, fixed) = failed_tests(&k, &s);
        assert!(!ok);
        assert!(fixed.contains(&(TORUS_TYPE, 4)), "{fixed:?}");
        assert!(!fixed.contains(&(TORUS_TYPE, 3)), "{fixed:?}");
    }

    /// WR-539 (the fork's tangency-labs/smlib@daba678): the spindle torus R 1, r 2 has its
    /// apexes at V = +-120. Upstream fails every spindle torus with a whole turn of U and
    /// reports nothing; here V [0, 360] reports test 5 and the outer sheet V [-120, 120]
    /// passes.
    #[test]
    fn wr_539_spindle_torus_reports_an_apex_inside() {
        let whole = torus_over(0.0, 360.0, 1.0, 2.0);
        let outer = torus_over(-120.0, 120.0, 1.0, 2.0);
        let k = Kernel::default();
        let (ok, fixed) = failed_tests(&k, &whole);
        assert!(!ok);
        assert!(fixed.contains(&(TORUS_TYPE, 5)), "{fixed:?}");
        let (_, outer_fixed) = failed_tests(&k, &outer);
        assert!(!outer_fixed.contains(&(TORUS_TYPE, 5)), "{outer_fixed:?}");
        // the class's table stays upstream's five checks (SM_GetAssertLabelList)
        assert_eq!(assert_label_list(TORUS_TYPE, 0).len(), 5);
    }

    /// tangency-labs/solidcore#1515 (WR-505): a horn torus (major radius = minor radius)
    /// touches its axis, where the corner rows of its NURB coincide. Upstream's
    /// `HasInternalPole` tests one row one step too far at each repeated knot and reports
    /// a pole there; testing the row through the knot finds none.
    #[test]
    fn issue_1515_horn_torus_has_no_internal_pole() {
        use crate::geom::axis2_placement::Axis2Placement;

        // the tube runs from the inner pole (-180 degrees) once round, so the pole is the
        // NURB's boundary and its corner rows are the ones on the axis
        let d = Extent2d::from_bounds(0.0, -180.0, 360.0, 180.0);
        let horn = |k: &Kernel| {
            let opts = TorusOptions {
                swap_uv: false,
                inside_out: false,
                circle_nurb: None,
            };
            let t =
                Torus::create_canonical(k, &Axis2Placement::default(), 5.0, 5.0, opts, Some(&d))
                    .unwrap();
            let s = Surface::from(t);
            let part = make_nurb(k, &s).unwrap().unwrap();
            has_internal_pole(k, &s, &part, ZONE_TOL_3D / 10.0).unwrap()
        };

        let k = Kernel::default();
        assert!(!horn(&k), "no internal pole on the horn torus");
    }

    /// A real pole at a double knot (row 2 of a 5 x 3 net, collapsed to one point at the
    /// knot 0.5) is found. Upstream tests the corner row one step further
    /// (row 3) at that knot, so it misses the pole (WR-505, #1515).
    #[test]
    fn issue_1515_real_pole_at_a_double_knot_is_found() {
        let mut pts = Vec::new();
        for i in 0..5 {
            for j in 0..3 {
                pts.push([f64::from(i), f64::from(j), 0.0]);
            }
        }
        for p in pts.iter_mut().skip(6).take(3) {
            *p = [2.0, 1.0, 1.0];
        }
        let s = bspline(
            2,
            2,
            &[0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0],
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            &pts,
        );
        let k = Kernel::default();
        let part = make_nurb(&k, &s).unwrap().unwrap();
        assert!(
            has_internal_pole(&k, &s, &part, ZONE_TOL_3D / 10.0).unwrap(),
            "the pole at the double knot is found"
        );
    }

    /// The goldens' `ovf0263` net (degree 3 by 1, 5 x 5): its V knot 0.25 is repeated 3
    /// times, more than degree + 1, so the walk has no row to compare there. The knot is
    /// skipped (no pole is reported without a coincidence test), test 1 reports the
    /// multiplicity, and upstream's row index (one past the net) is not read. With no
    /// pole, test 5 then runs, as in upstream's order. The test proves only the pole skip.
    #[test]
    fn a_knot_repeated_past_degree_plus_one_is_not_a_pole() {
        let xs = [
            0.619_092_368_149_524_5,
            0.773_865_460_186_905_6,
            0.928_638_552_224_286_8,
            1.083_411_644_261_668,
            0.619_092_368_149_524_5,
        ];
        let ys = [
            0.309_546_184_074_762_25,
            0.464_319_276_112_143_4,
            0.619_092_368_149_524_5,
            0.773_865_460_186_905_6,
            0.928_638_552_224_286_8,
        ];
        let zs = [
            [
                -0.069_466_878_423_028_26,
                -0.158_859_253_527_507_32,
                -0.057_906_515_715_139_88,
                0.164_432_402_001_120_6,
                -0.185_682_426_738_735_83,
            ],
            [
                -0.141_088_819_553_874_67,
                0.091_056_928_588_417_02,
                0.148_379_971_858_609_74,
                -0.017_864_641_637_210_046,
                0.102_006_149_419_652_04,
            ],
            [
                0.057_604_537_359_578_44,
                0.037_936_554_061_692_315,
                0.178_585_131_715_707_3,
                -0.057_522_390_266_957_63,
                -0.143_358_338_095_772_42,
            ],
            [
                0.025_494_854_024_519_058,
                -0.147_183_825_340_435_34,
                0.148_141_842_382_298_52,
                0.182_980_335_462_639_92,
                -0.091_400_093_294_920_9,
            ],
            [
                -0.069_466_878_423_028_26,
                -0.158_859_253_527_507_32,
                -0.057_906_515_715_139_88,
                0.164_432_402_001_120_6,
                -0.185_682_426_738_735_83,
            ],
        ];
        let mut pts = Vec::new();
        for (x, row) in xs.iter().zip(zs) {
            for (y, z) in ys.iter().zip(row) {
                pts.push([*x, *y, z]);
            }
        }
        let s = bspline(
            3,
            1,
            &[0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
            &[0.0, 0.0, 0.25, 0.25, 0.25, 1.0, 1.0],
            &pts,
        );
        let k = Kernel::default();
        let part = make_nurb(&k, &s).unwrap().unwrap();
        assert!(!has_internal_pole(&k, &s, &part, 0.0).unwrap());
        let mut list = AssertArray::new();
        let ok = s
            .assert_valid(&k, Some(&mut list), 2, ObjectKey(1))
            .unwrap();
        let failed: Vec<_> = list
            .reports()
            .iter()
            .filter(|r| !r.ok)
            .map(|r| (r.reporting_type, r.test_index))
            .collect();
        assert!(!ok);
        // test 5 runs once no internal pole is found (upstream's order). Why it fails is
        // MEASURED, not asserted here: the net closes in U (its last U row repeats its first),
        // and test 5's 170-degree turn-back check trips only on the V = 4 column of poles,
        // at 172.9 degrees between P2->P3 and P3->P4
        assert_eq!(
            failed,
            [
                (SURFACE_TYPE, 4),
                (B_SPLINE_SURFACE_TYPE, 1),
                (B_SPLINE_SURFACE_TYPE, 5)
            ]
        );
    }

    /// The knots of a degree-2 direction with a full break at 0.5 (6 rows: the left piece's
    /// rows 0 to 2, the right piece's rows 3 to 5), and of a single degree-2 span (3 rows).
    const FULL_BREAK: [f64; 9] = [0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0];

    /// A degree 2 x 2 surface with a full break at u = 0.5 (`u_break`) or v = 0.5, on the
    /// grid `(i, j, 0)` of its 6 x 3 (or 3 x 6) net, after `edit` changes the net (indexed
    /// along the break's direction first).
    fn full_break(u_break: bool, edit: impl Fn(&mut [[f64; 3]], usize)) -> bool {
        let mut along: Vec<[f64; 3]> = Vec::new();
        for i in 0..6 {
            for j in 0..3 {
                along.push([f64::from(i), f64::from(j), 0.0]);
            }
        }
        edit(&mut along, 3);
        let s = if u_break {
            bspline(2, 2, &FULL_BREAK, &BEZ2, &along)
        } else {
            // transposed: net point (j, i) is along[i][j], with x and y swapped
            let mut pts = vec![[0.0; 3]; 18];
            for i in 0..6 {
                for j in 0..3 {
                    let p = along[i * 3 + j];
                    pts[j * 6 + i] = [p[1], p[0], p[2]];
                }
            }
            bspline(2, 2, &BEZ2, &FULL_BREAK, &pts)
        };
        let k = Kernel::default();
        let part = make_nurb(&k, &s).unwrap().unwrap();
        has_internal_pole(&k, &s, &part, ZONE_TOL_3D / 10.0).unwrap()
    }

    const BEZ2: [f64; 6] = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];

    /// #17028: a full break (multiplicity degree + 1) on a plain grid has no pole, along U
    /// or V. Each row is three distinct points, so no piece's iso line at the knot is a
    /// point. Before, the V walk compared no points there and reported one.
    #[test]
    fn a_full_break_on_a_plain_grid_is_not_a_pole() {
        assert!(!full_break(true, |_, _| {}));
        assert!(!full_break(false, |_, _| {}));
    }

    /// #17028: the right piece's rows 3 and 4 equal (each still three distinct points) is
    /// no pole: no row collapses.
    #[test]
    fn equal_rows_at_a_full_break_are_not_a_pole() {
        let copy_row = |pts: &mut [[f64; 3]], n: usize| {
            for j in 0..n {
                pts[4 * n + j] = pts[3 * n + j];
            }
        };
        assert!(!full_break(true, copy_row));
        assert!(!full_break(false, copy_row));
    }

    /// #17028: the left piece's end row (row 2) collapsed to one point makes that piece's
    /// iso line at u = 0.5 the point `sum N_j(v) P = P`, a pole inside the surface.
    /// Before, the walk never looked at that row.
    #[test]
    fn a_collapsed_left_end_row_at_a_full_break_is_a_pole() {
        let collapse = |pts: &mut [[f64; 3]], n: usize| {
            for j in 0..n {
                pts[2 * n + j] = [2.0, 1.0, 0.0];
            }
        };
        assert!(full_break(true, collapse));
        assert!(full_break(false, collapse));
    }

    /// #17028: the right piece's start row (row 3) collapsed to one point is a pole the
    /// same way.
    #[test]
    fn a_collapsed_right_start_row_at_a_full_break_is_a_pole() {
        let collapse = |pts: &mut [[f64; 3]], n: usize| {
            for j in 0..n {
                pts[3 * n + j] = [3.0, 1.0, 0.0];
            }
        };
        assert!(full_break(true, collapse));
        assert!(full_break(false, collapse));
    }

    /// The knots of a degree-2 direction with one simple interior knot at 0.5 (4 rows; at
    /// 0.5 only rows 1 and 2 have nonzero basis functions).
    const SIMPLE_KNOT: [f64; 7] = [0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0];

    /// As [`full_break`] with a simple knot at 0.5 instead (a 4 x 3 or 3 x 4 net).
    fn simple_knot(u_break: bool, edit: impl Fn(&mut [[f64; 3]], usize)) -> bool {
        let mut along: Vec<[f64; 3]> = Vec::new();
        for i in 0..4 {
            for j in 0..3 {
                along.push([f64::from(i), f64::from(j), 0.0]);
            }
        }
        edit(&mut along, 3);
        let s = if u_break {
            bspline(2, 2, &SIMPLE_KNOT, &BEZ2, &along)
        } else {
            let mut pts = vec![[0.0; 3]; 12];
            for i in 0..4 {
                for j in 0..3 {
                    let p = along[i * 3 + j];
                    pts[j * 4 + i] = [p[1], p[0], p[2]];
                }
            }
            bspline(2, 2, &BEZ2, &SIMPLE_KNOT, &pts)
        };
        let k = Kernel::default();
        let part = make_nurb(&k, &s).unwrap().unwrap();
        has_internal_pole(&k, &s, &part, ZONE_TOL_3D / 10.0).unwrap()
    }

    /// Rows 1 and 2 (the two rows nonzero at the simple knot 0.5) collapsed to one point.
    fn collapse_simple_knot_rows(pts: &mut [[f64; 3]], n: usize) {
        for i in 1..3 {
            for j in 0..n {
                pts[i * n + j] = [1.5, 1.0, 0.0];
            }
        }
    }

    /// A simple knot on a plain grid is no pole, along U or V.
    #[test]
    fn a_simple_knot_on_a_plain_grid_is_not_a_pole() {
        assert!(!simple_knot(true, |_, _| {}));
        assert!(!simple_knot(false, |_, _| {}));
    }

    /// #17056 review: rows 1 and 2 collapsed to one point `P` make the iso line at the
    /// simple v knot 0.5 the point `(N_1 + N_2)(0.5) P = P`, a pole, and the V walk finds
    /// it. A singularity check at v = greville(2) = 0.75, off the knot line, would
    /// reject it despite the coincident active control points.
    #[test]
    fn a_collapsed_span_at_a_simple_v_knot_is_a_pole() {
        assert!(simple_knot(false, collapse_simple_knot_rows));
    }

    /// At the simple U knot, only rows 1 and 2 contribute, so the whole iso line
    /// equals their common point. The Greville parameter 0.75 is off that knot.
    #[test]
    fn a_collapsed_span_at_a_simple_u_knot_is_a_pole() {
        assert!(simple_knot(true, collapse_simple_knot_rows));
    }

    /// The #17056 review case: degree 2 by 4, one clamped span by the double knot 0.5
    /// (3 x 7 net). The columns nonzero at 0.5 are 2 to 4; all are `P` except row 0's
    /// columns 3 and 4, `Q` and `R`, not collinear with `P`. Row 0's point on the iso line
    /// at the knot is `N_2 P + N_3 Q + N_4 R != P`, so the iso line
    /// `N_0(u) C + (N_1 + N_2)(u) P` is no point and there is no pole. The patch loop used
    /// to skip each column's first point, `(0, 3)` and `(0, 4)`, and reported one.
    /// `u_break` transposes the net, so the knot is in U.
    fn first_points_differ(u_break: bool) -> bool {
        const DOUBLE4: [f64; 12] = [0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0, 1.0];
        let mut across: Vec<[f64; 3]> = Vec::new();
        for i in 0..3 {
            for j in 0..7 {
                across.push([f64::from(i), f64::from(j), 0.0]);
            }
        }
        for i in 0..3 {
            for j in 2..5 {
                across[i * 7 + j] = [1.0, 3.0, 0.0];
            }
        }
        across[3] = [0.0, 3.0, 1.0];
        across[4] = [0.0, 4.0, 2.0];
        let s = if u_break {
            let mut pts = vec![[0.0; 3]; 21];
            for i in 0..3 {
                for j in 0..7 {
                    let p = across[i * 7 + j];
                    pts[j * 3 + i] = [p[1], p[0], p[2]];
                }
            }
            bspline(4, 2, &DOUBLE4, &BEZ2, &pts)
        } else {
            bspline(2, 4, &BEZ2, &DOUBLE4, &across)
        };
        let k = Kernel::default();
        let part = make_nurb(&k, &s).unwrap().unwrap();
        has_internal_pole(&k, &s, &part, ZONE_TOL_3D / 10.0).unwrap()
    }

    /// #17056 review: a span whose rows agree except at their first points
    /// is no pole, along V or U.
    #[test]
    fn a_patch_whose_first_points_differ_is_not_a_pole() {
        assert!(!first_points_differ(false));
        assert!(!first_points_differ(true));
    }

    #[test]
    fn a_zero_control_line_stride_returns_invalid_input() {
        let net = ControlPointNet {
            u_count: 2,
            v_count: 0,
            points: Vec::new(),
            weights: Vec::new(),
        };
        assert!(matches!(
            advancing_control_lines(&net, false),
            Err(SolidError::InvalidInput {
                operation: OP,
                reason: "control line stride is zero",
            })
        ));
    }

    #[test]
    fn refinement_refuses_an_end_knot_and_preserves_other_errors() {
        let surface = bspline(3, 3, &BEZ3, &BEZ3, &bicubic_points());
        let mut part = make_nurb(&Kernel::default(), &surface)
            .unwrap()
            .unwrap()
            .into_owned();
        let direction = SurfParamType::V;
        assert!(!insert_refinement_knots(&mut part, direction, &[0.0]).unwrap());
        let expected = part.insert_knots(direction, &[]).unwrap_err();
        let error = insert_refinement_knots(&mut part, direction, &[]).unwrap_err();
        assert_eq!(
            error.root_cause().nurbs_failure(),
            Some(&NurbsFailure::Input)
        );
        assert_eq!(error, expected);
    }

    #[test]
    fn an_interior_control_line_turn_is_retained_in_either_direction() {
        let k = Kernel::default();
        for along_u in [false, true] {
            let (nu, nv) = if along_u { (4, 3) } else { (3, 4) };
            let mut points = Vec::new();
            for u in 0..nu {
                for v in 0..nv {
                    let (row, column) = if along_u { (v, u) } else { (u, v) };
                    // The central line turns through 171.4°, yet each step
                    // advances along its chord. Across it the turn is only 168.6°.
                    let z = match (row, column) {
                        (1, 1) => 10.0,
                        (1, 2) => -10.0,
                        _ => 0.0,
                    };
                    points.push([f64::from(u), f64::from(v), z]);
                }
            }
            let surface = if along_u {
                bspline(3, 2, &BEZ3, &BEZ2, &points)
            } else {
                bspline(2, 3, &BEZ2, &BEZ3, &points)
            };
            let part = make_nurb(&k, &surface).unwrap().unwrap();
            let net = part.control_point_net().unwrap();
            assert!(grid_has_non_monotonic_points_to_rounding(
                &net.points,
                net.v_count,
                false,
                false
            )
            .unwrap());
            assert!(!certify_monotone_net(&part, &net).unwrap());
        }
    }

    #[test]
    fn boundary_control_polygon_can_reverse_on_a_monotone_curve() {
        let k = Kernel::default();
        // In v the last row is a cubic. For the first polygon the derivative
        // has positive minimum at its middle. The second truly turns back.
        for (ys, valid) in [([0.0, 0.6, 0.4, 1.0], true), ([0.0, 2.0, -1.0, 1.0], false)] {
            let points: Vec<_> = [0.0, 1.0]
                .into_iter()
                .flat_map(|x| {
                    let y = if x == 0.0 { [0.0, 0.3, 0.7, 1.0] } else { ys };
                    y.map(move |v| [x, v, 0.0])
                })
                .collect();
            let s = bspline(1, 3, &[0.0, 0.0, 1.0, 1.0], &BEZ3, &points);
            let part = make_nurb(&k, &s).unwrap().unwrap();
            let net = part.control_point_net().unwrap();
            assert!(grid_has_non_monotonic_points_to_rounding(
                &net.points,
                net.v_count,
                false,
                false
            )
            .unwrap());
            assert_eq!(certify_monotone_net(&part, &net).unwrap(), valid);
        }
    }
    /// Half a turn, about the Z axis at `ring` from it, of an arc of 176 degrees of a circle of
    /// radius `tube` that faces the axis: rows the arcs, or columns when `transpose`. `back`
    /// puts the middle control point of the first arc back on the line of the other two.
    fn half_ring_of_arcs(ring: f64, tube: f64, transpose: bool, back: bool) -> Surface {
        let half: f64 = 88.0_f64.to_radians();
        // the arc in the plane of the axis: distance from it, height, weight
        let (c, s) = (det::cos(half), det::sin(half));
        let arc = [
            [ring - tube * c, -tube * s, 1.0],
            [ring - tube / c, 0.0, c],
            [ring - tube * c, tube * s, 1.0],
        ];
        let w = 0.5_f64.sqrt();
        let turn = [
            [1.0, 0.0, 1.0],
            [1.0, 1.0, w],
            [0.0, 1.0, 1.0],
            [-1.0, 1.0, w],
            [-1.0, 0.0, 1.0],
        ];
        let point = |i: usize, j: usize| {
            let ([x, y, wi], [mut rho, mut z, wj]) = (turn[i], arc[j]);
            if back && i == 0 && j == 1 {
                (rho, z) = (arc[0][0], 3.0 * tube);
            }
            let w = wi * wj;
            CPoint::new(rho * x * w, rho * y * w, z * w, w)
        };
        let turns = vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0];
        let arcs = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let (rows, cols, ku, kv) = if transpose {
            (3, 5, arcs, turns)
        } else {
            (5, 3, turns, arcs)
        };
        let net = (0..rows)
            .map(|i| {
                (0..cols)
                    .map(|j| if transpose { point(j, i) } else { point(i, j) })
                    .collect()
            })
            .collect();
        let nurb = NlSurface::new(net, 2, 2, ku, kv).unwrap();
        Surface::from(BSplineSurface::from_nurb(nurb, true))
    }

    /// An arc of nearly half a turn is no fold, although the two steps of its three control
    /// points turn back by more than 170 degrees: the round of a ball between two faces that
    /// nearly meet at a knife edge is made of such arcs. A tube of them round a bend wider than
    /// itself does not fold. Round a bend tighter than the tube the arcs cross one another, and
    /// an arc whose control points run back along one line runs back along itself: both fold.
    #[test]
    fn arcs_of_nearly_half_a_turn_fold_only_where_they_cross() {
        let k = Kernel::default();
        for transpose in [false, true] {
            for (ring, back, folds) in [
                (3.0, false, false),
                (1.05, false, false),
                (0.95, false, true),
                (0.5, false, true),
                (3.0, true, true),
            ] {
                let s = half_ring_of_arcs(ring, 1.0, transpose, back);
                assert_eq!(
                    fails_net_fold_test(&k, &s).unwrap(),
                    folds,
                    "ring {ring}, transpose {transpose}, back {back}"
                );
            }
        }
    }

    /// A hairpin whose middle control point stands level with one of its ends leaves that end
    /// square to the line that joins them, so it does not move ahead along that line all the way,
    /// as an arc of a circle of less than half a turn does: it is a fold however it is turned in
    /// space. With the middle midway between the ends it moves ahead all the way.
    #[test]
    fn a_hairpin_with_its_middle_level_with_an_end_folds() {
        let k = Kernel::default();
        for turned in [0.0_f64, 0.3, 1.1, 2.7] {
            let (c, s) = (det::cos(turned), det::sin(turned));
            for (level, folds) in [(0.0, true), (1.0, true), (0.5, false)] {
                let row = |[x, z]: [f64; 2]| {
                    [0.0, 10.0]
                        .map(|y| CPoint::new(c * x - s * z, y, s * x + c * z, 1.0))
                        .to_vec()
                };
                let net = [[0.0, 0.0], [10.0, level], [0.0, 1.0]].map(row).to_vec();
                let line = vec![0.0, 0.0, 1.0, 1.0];
                let nurb = NlSurface::new(net, 2, 1, BEZ2.to_vec(), line).unwrap();
                let s = Surface::from(BSplineSurface::from_nurb(nurb, true));
                assert_eq!(
                    fails_net_fold_test(&k, &s).unwrap(),
                    folds,
                    "level {level}, turned {turned}"
                );
            }
        }
    }

    /// Arcs of 176 degrees that slide within their own plane lie over one another, whether the
    /// slide is straight or stops halfway; arcs that move out of their plane and come back at a
    /// knot do too. Arcs that slide out and back while they creep ahead by a thousandth of the
    /// slide are a pleat, sharp at a knot or smooth. Arcs that move ahead all the way are no fold.
    #[test]
    fn arcs_of_nearly_half_a_turn_that_slide_in_their_plane_or_come_back_fold() {
        let half: f64 = 88.0_f64.to_radians();
        let (c, s) = (det::cos(half), det::sin(half));
        let arc = [[-c, s, 1.0], [-1.0 / c, 0.0, c], [-c, -s, 1.0]];
        let surface = |degree: usize, knots: Vec<f64>, moves: &[[f64; 2]], transpose: bool| {
            // each arc moved within its plane, and out of it
            let point = |[within, out]: [f64; 2], [x, y, w]: [f64; 3]| {
                CPoint::new(x * w, (y + within) * w, out * w, w)
            };
            let arcs = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
            let nurb = if transpose {
                let net = arc
                    .iter()
                    .map(|&a| moves.iter().map(|&m| point(m, a)).collect())
                    .collect();
                NlSurface::new(net, 2, degree, arcs, knots)
            } else {
                let net = moves
                    .iter()
                    .map(|&m| arc.iter().map(|&a| point(m, a)).collect())
                    .collect();
                NlSurface::new(net, degree, 2, knots, arcs)
            };
            Surface::from(BSplineSurface::from_nurb(nurb.unwrap(), true))
        };
        let line = || vec![0.0, 0.0, 1.0, 1.0];
        let bent = || vec![0.0, 0.0, 0.5, 1.0, 1.0];
        let k = Kernel::default();
        for transpose in [false, true] {
            for (what, folds, s) in [
                (
                    "slides",
                    true,
                    surface(1, line(), &[[0.0, 0.0], [1.0, 0.0]], transpose),
                ),
                (
                    "slides, degree 2",
                    true,
                    surface(
                        2,
                        BEZ2.to_vec(),
                        &[[0.0, 0.0], [0.5, 0.0], [1.0, 0.0]],
                        transpose,
                    ),
                ),
                (
                    "slides after a knot",
                    true,
                    surface(1, bent(), &[[0.0, 0.0], [0.0, 1.0], [1.0, 1.0]], transpose),
                ),
                (
                    "comes back at a knot",
                    true,
                    surface(1, bent(), &[[0.0, 0.0], [0.0, 1.0], [0.5, 0.0]], transpose),
                ),
                (
                    "a pleat",
                    true,
                    surface(
                        1,
                        bent(),
                        &[[0.0, 0.0], [1.0, 1e-3], [0.0, 2e-3]],
                        transpose,
                    ),
                ),
                (
                    "a smooth pleat",
                    true,
                    surface(
                        2,
                        BEZ2.to_vec(),
                        &[[0.0, 0.0], [1.0, 1e-3], [0.0, 2e-3]],
                        transpose,
                    ),
                ),
                (
                    "moves ahead",
                    false,
                    surface(1, bent(), &[[0.0, 0.0], [0.0, 1.0], [0.5, 1.5]], transpose),
                ),
            ] {
                assert_eq!(
                    fails_net_fold_test(&k, &s).unwrap(),
                    folds,
                    "{what}, transpose {transpose}"
                );
            }
        }
    }

    /// An arc that runs out and back to where it began, within tolerance, lies on itself however
    /// it moves ahead, and one that runs out past its start and back, or level with it, lies
    /// alongside itself. With its ends apart and its middle control point between them it is no
    /// fold.
    #[test]
    fn an_arc_that_turns_past_its_ends_is_a_fold() {
        let line = [0.0, 0.0, 1.0, 1.0];
        for (end, middle, folds) in [
            ([0.0, 1e-9], 0.0, true),
            ([-1.0, 0.1], 0.0, true),
            ([0.0, 0.02], 0.0, true),
            ([0.0, 0.02], 0.01, false),
        ] {
            let arc = |z: f64| [[0.0, 0.0, z], [1.0, middle, z], [end[0], end[1], z]];
            let along_v = [arc(0.0), arc(1.0)].concat();
            let along_u: Vec<_> = arc(0.0)
                .into_iter()
                .zip(arc(1.0))
                .flat_map(<[_; 2]>::from)
                .collect();
            for s in [
                bspline(1, 2, &line, &BEZ2, &along_v),
                bspline(2, 1, &BEZ2, &line, &along_u),
            ] {
                assert_eq!(
                    fails_net_fold_test(&Kernel::default(), &s).unwrap(),
                    folds,
                    "ends at {end:?}"
                );
            }
        }
    }

    /// Between the arcs and the lines of a net that all read well the surface may still double
    /// back: an arc halfway that runs far out past its ends, and a line halfway along the arcs
    /// that turns back on itself.
    #[test]
    fn a_fold_between_the_arcs_or_lines_of_a_net_is_a_fold() {
        const LINE: [f64; 4] = [0.0, 0.0, 1.0, 1.0];
        const BENT: [f64; 6] = [0.0, 0.0, 1.0, 2.0, 3.0, 3.0];
        let hairpin = [
            [[0.0, -5.0, 0.0], [100.0, 4.5, 0.0], [0.0, 5.0, 0.0]],
            [
                [0.008_744, 5.009_992, 10.0],
                [-99.991_978, 4.683_526, 10.0],
                [-0.008_744, -5.009_992, 10.0],
            ],
        ];
        let pleat = [
            [[0.0, -0.5, 0.0], [10.0, 0.0, 0.0], [0.0, 0.5, 0.0]],
            [
                [0.017_431, -0.300_761, 1e-4],
                [9.982_569, 0.199_239, 1e-4],
                [0.017_431, 0.699_239, 1e-4],
            ],
            [
                [0.034_862, -0.5, 2e-4],
                [9.965_138, 0.0, 2e-4],
                [0.034_862, 0.5, 2e-4],
            ],
            // aside from the others, so that no plane has the whole surface over it
            [
                [-9.965_138, -0.5, 10.0],
                [-0.034_862, 0.0, 10.0],
                [-9.965_138, 0.5, 10.0],
            ],
        ];
        for (what, arcs, knots) in [
            ("hairpin", &hairpin[..], &LINE[..]),
            ("pleat", &pleat[..], &BENT[..]),
        ] {
            let along_v = arcs.concat();
            let along_u: Vec<_> = (0..3)
                .flat_map(|j| arcs.iter().map(move |a| a[j]))
                .collect();
            for s in [
                bspline(1, 2, knots, &BEZ2, &along_v),
                bspline(2, 1, &BEZ2, knots, &along_u),
            ] {
                assert!(
                    fails_net_fold_test(&Kernel::default(), &s).unwrap(),
                    "{what}, degrees {:?}",
                    [SurfParamType::U, SurfParamType::V]
                        .map(|d| b_spline_part(&s).unwrap().degree(d))
                );
            }
        }
    }

    /// The arcs of a surface speak for themselves only: a net that doubles back along the other
    /// direction is a fold still.
    #[test]
    fn a_net_that_doubles_back_across_its_conic_arcs_is_a_fold() {
        let mut points = Vec::new();
        for x in [0.0, 2.0, -1.0, 1.0] {
            points.extend([[x, 0.0, 0.0], [x, 1.0, 1.0], [x, 2.0, 0.0]]);
        }
        let s = bspline(3, 2, &BEZ3, &BEZ2, &points);
        assert!(fails_net_fold_test(&Kernel::default(), &s).unwrap());
    }

    #[test]
    fn b_spline_net_doubles_back() {
        let mut pts = bicubic_points();
        pts[2 * 4 + 1] = [0.2, 1.0, 0.0];
        pts[2 * 4 + 2] = [0.2, 2.0, 0.0];
        let s = bspline(3, 3, &BEZ3, &BEZ3, &pts);
        expect(
            &s,
            2,
            &[(
                B_SPLINE_SURFACE_TYPE,
                5,
                "Bad NonMonotonic CPts",
                "SmBSplineSurface Control Net doubles back on itself probably making a self intersecting surface",
            )],
        );
    }

    /// The sphere of tangency-labs/solidcore#2560: radius 2.5 centred `(0, 0, 5) + t`,
    /// its net the net of the sphere at `(0, 0, 5)` moved through its homogeneous control
    /// points (`[x w + w t, w]`, as a rigid move of a record does). Dividing by `w` again
    /// rounds differently for `w = 1` and `w = sqrt(2) / 2`, so the Euclidean points of
    /// each collapsed pole row alternate by one ulp of the coordinate.
    fn sphere_moved_homogeneously(k: &Kernel, t: [f64; 3]) -> Surface {
        let build = |origin: Point3| {
            let d = Extent2d::from_bounds(0.0, -90.0, 360.0, 90.0);
            let opts = SphereOptions {
                swap_uv: false,
                inside_out: false,
                circle_nurb: None,
            };
            let s = Surface::from(Sphere::new(k, origin, X, Y, d, 2.5, opts).unwrap());
            s.kind_with_nurb(k).unwrap();
            s
        };
        let at_origin = build(Point3::new(0.0, 0.0, 5.0));
        let (nu, nv, cps) = b_spline_part(&at_origin).unwrap().control_points().unwrap();
        // the analytic sphere is built at the moved centre, so only the net carries the noise
        let mut moved = build(Point3::new(t[0], t[1], 5.0 + t[2]));
        let SurfaceKind::Sphere(sp) = moved.kind_mut() else {
            unreachable!("built as a sphere")
        };
        let b = sp.base_mut().base_mut();
        for i in 0..nu {
            for j in 0..nv {
                let p = cps[i * nv + j];
                let w = if p.w == NOW { 1.0 } else { p.w };
                let q = Point3::new(p.x + w * t[0], p.y + w * t[1], p.z + w * t[2]);
                b.set_control_point(ControlPointForm::HomogeneousRational, i, j, q, w)
                    .unwrap();
            }
        }
        moved
    }

    /// tangency-labs/solidcore#2560: a sphere's net has a collapsed row of control points
    /// at each pole, and consecutive points of a collapsed row are exactly equal, so test
    /// #5 passes over their zero-length steps. One ulp of noise along such a row is a
    /// zigzag whose steps reverse at every point. Past about 8192 mm from the origin one
    /// ulp is above `EFF_ZERO`, which is where upstream's absolute zero stops recognising
    /// such a step and the check reads a 180-degree turn at every point of the pole
    /// column. The step is noise: the row is collapsed to within one ulp, 1/2,750,000 of
    /// `SM_ZONE_TOL_3D`.
    #[test]
    fn issue_2560_one_ulp_noise_along_a_pole_row_is_not_a_reversal() {
        const T: [f64; 3] = [1.0e5, -7.0e4, 3.0e4];
        let k = Kernel::default();

        let moved = sphere_moved_homogeneously(&k, T);
        assert_eq!(
            failed_tests(&k, &moved),
            (true, vec![]),
            "the moved sphere's net is the sphere to rounding"
        );

        // at the origin the pole rows stay bit-identical, so the row has no steps at all
        let near = sphere_moved_homogeneously(&k, [0.0, 0.0, 0.0]);
        assert_eq!(failed_tests(&k, &near), (true, vec![]));
    }

    /// A net that really doubles back is still refused: its steps are far longer than the
    /// rounding of their own endpoints, so none of them is passed over
    /// (#2560; the planar G2 Setback patches of
    /// finding `blend.blend_corner--planar-g2-setback-patch-net-doubles-back`
    /// turn back between steps of 3.3e-2 and 5.3e-1).
    #[test]
    fn issue_2560_a_real_reversal_is_still_refused() {
        let mut pts = bicubic_points();
        pts[2 * 4 + 1] = [0.2, 1.0, 0.0];
        pts[2 * 4 + 2] = [0.2, 2.0, 0.0];
        let s = bspline(3, 3, &BEZ3, &BEZ3, &pts);
        let k = Kernel::default();
        let (ok, failed) = failed_tests(&k, &s);
        assert!(!ok);
        assert_eq!(failed, vec![(B_SPLINE_SURFACE_TYPE, 5)], "{failed:?}");
    }

    /// [`fails_net_fold_test`] answers test #5 alone as the whole check runs it: the net that
    /// doubles back fails it, and the same net without the reversal passes it, as it passes the
    /// whole check.
    #[test]
    fn the_fold_test_agrees_with_test_5() {
        let k = Kernel::default();
        let plain = bspline(3, 3, &BEZ3, &BEZ3, &bicubic_points());
        assert_eq!(failed_tests(&k, &plain), (true, vec![]));
        assert!(!fails_net_fold_test(&k, &plain).unwrap());
        let mut pts = bicubic_points();
        pts[2 * 4 + 1] = [0.2, 1.0, 0.0];
        pts[2 * 4 + 2] = [0.2, 2.0, 0.0];
        let folded = bspline(3, 3, &BEZ3, &BEZ3, &pts);
        assert!(fails_net_fold_test(&k, &folded).unwrap());
    }

    /// tangency-labs/solidcraft#36482: a steep bump over a flat square turns the control lines
    /// through it by 180 - 2 atan(1 / 20) = 174.3 degrees at its top, more than test #5's 170.
    /// The control points are over (i, j), so x = 3u and y = 3v: the surface is the graph of a
    /// height over the plane and nowhere folds. With the point also moved back past its
    /// neighbour (x from 1 to -1, the step from x = 0 then pointing backwards) it is no longer
    /// proved so, and fails as before.
    #[test]
    fn issue_36482_a_steep_bump_over_a_plane_is_not_a_fold() {
        let k = Kernel::default();
        let mut pts = Vec::new();
        for i in 0..4 {
            for j in 0..4 {
                pts.push([f64::from(i), f64::from(j), 0.0]);
            }
        }
        pts[4 + 1] = [1.0, 1.0, 20.0];
        let bump = bspline(3, 3, &BEZ3, &BEZ3, &pts);
        assert_eq!(failed_tests(&k, &bump), (true, vec![]));
        assert!(!fails_net_fold_test(&k, &bump).unwrap());
        pts[4 + 1] = [-1.0, 1.0, 20.0];
        let folded = bspline(3, 3, &BEZ3, &BEZ3, &pts);
        assert!(fails_net_fold_test(&k, &folded).unwrap());
    }

    /// tangency-labs/solidcraft#36482: Boundary Surface stores its crowned sheets as rational,
    /// with weights that are 1 up to rounding. The bump of
    /// `issue_36482_a_steep_bump_over_a_plane_is_not_a_fold`, moved 10000 mm from the origin,
    /// with weights 1 - 2^-52, 1 and 1 + 2^-52: `D` = 2^-52 and the net's box has diagonal
    /// sqrt(9 + 9 + 400) = 20.4, so a step is moved by 2 D R = 9e-15 at most against its
    /// length of 1 mm: still proved to lie over the plane. With the raised point's weight 2,
    /// `D` = 1/3 and 2 D R = 13.6 mm, more than the step: not decided here.
    #[test]
    fn issue_36482_weights_equal_up_to_rounding_are_proved_over_the_plane() {
        let k = Kernel::default();
        let surface = |weight: &dyn Fn(usize) -> f64| {
            let net = (0..4_u32)
                .map(|i| {
                    (0..4_u32)
                        .map(|j| {
                            let w = weight((4 * i + j) as usize);
                            let z = if (i, j) == (1, 1) { 20.0 } else { 0.0 };
                            let (x, y) = (10_000.0 + f64::from(i), -10_000.0 + f64::from(j));
                            CPoint::new(x * w, y * w, z * w, w)
                        })
                        .collect()
                })
                .collect();
            let nurb = NlSurface::new(net, 3, 3, BEZ3.to_vec(), BEZ3.to_vec()).unwrap();
            Surface::from(BSplineSurface::from_nurb(nurb, false))
        };
        let proved = |s: &Surface| {
            let part = make_nurb(&k, s).unwrap().unwrap();
            certify_over_plane(&part, &part.control_point_net().unwrap()).unwrap()
        };
        let rounded = surface(&|n| [1.0 - f64::EPSILON, 1.0, 1.0 + f64::EPSILON][n % 3]);
        assert!(proved(&rounded));
        assert!(!fails_net_fold_test(&k, &rounded).unwrap());
        assert!(!proved(&surface(&|n| if n == 5 { 2.0 } else { 1.0 })));
    }

    /// tangency-labs/solidcraft#32234: the closed shell of a rounded block has a corner patch
    /// whose pole, one point 7681 mm from the origin, was control points 2^-37 (7.3e-12) to
    /// either side of it in turn: steps of 1.5e-11, where the rounding of two such points is
    /// 8.5e-12, so each step looked like the net turning back. The end line lies within the
    /// tolerance tests #2 and #3 take a line for collapsed at, so it is a pole and has no
    /// direction. Here a flat fan of four lines out of that point, its pole each of the four
    /// end lines in turn. A pole 2e-8 mm across still counts as one for the fold test, though
    /// such a side, a point only nearly, fails `SmSurface` test #5. An end line that zigzags
    /// over 2e-2 mm is no pole, nor does a pole hide the line beside it doubling back.
    #[test]
    fn issue_32234_a_noisy_pole_line_is_not_a_reversal() {
        // `noise`: how far the pole's points are apart along x; `beside`: the y of the four
        // points of the line beside the pole
        let fan = |noise: f64, beside: [f64; 4]| -> Vec<[f64; 3]> {
            let zigzag = [0.0, -noise, noise, -noise];
            let mut pts = Vec::new();
            for (i, spread) in [-1.5, -0.5, 0.5, 1.5].into_iter().enumerate() {
                pts.push([3000.0 + zigzag[i], 5000.0, 5000.0]);
                pts.push([3100.0, 5000.0 + beside[i], 5000.0]);
                pts.push([3200.0, 5000.0 + 100.0 * spread, 5000.0]);
                pts.push([3300.0, 5000.0 + 150.0 * spread, 5000.0]);
            }
            pts
        };
        // the four nets with the pole as first column, last column, first row and last row
        let turned = |pts: &[[f64; 3]]| -> [Vec<[f64; 3]>; 4] {
            let of = |at: fn(usize, usize) -> usize| -> Vec<[f64; 3]> {
                (0..16).map(|l| pts[at(l / 4, l % 4)]).collect()
            };
            [
                of(|i, j| 4 * i + j),
                of(|i, j| 4 * i + 3 - j),
                of(|i, j| 4 * j + i),
                of(|i, j| 4 * j + 3 - i),
            ]
        };
        let k = Kernel::default();
        let even = [-75.0, -25.0, 25.0, 75.0];
        let two_to_minus_37 = 1.0 / 137_438_953_472.0;
        let folded = vec![(B_SPLINE_SURFACE_TYPE, 5)];
        let nearly_a_point = vec![(SURFACE_TYPE, 5)];
        for (what, noise, beside, failed) in [
            ("an exact pole", 0.0, even, vec![]),
            ("the issue's pole", two_to_minus_37, even, vec![]),
            ("a pole 2e-8 across", 1.0e-8, even, nearly_a_point),
            ("an end line 2e-2 long", 1.0e-2, even, folded.clone()),
            (
                "a line beside the pole that doubles back",
                two_to_minus_37,
                [-75.0, 200.0, -200.0, 75.0],
                folded.clone(),
            ),
        ] {
            for (side, pts) in turned(&fan(noise, beside)).iter().enumerate() {
                let s = bspline(3, 3, &BEZ3, &BEZ3, pts);
                assert_eq!(
                    failed_tests(&k, &s),
                    (failed.is_empty(), failed.clone()),
                    "{what}, side {side}"
                );
                assert_eq!(
                    fails_net_fold_test(&k, &s).unwrap(),
                    failed == folded,
                    "{what}, side {side}: the fold test alone"
                );
            }
        }
    }

    /// An end line of close control points is a pole only where its weights are positive: with
    /// the weights 1, -1/2, -1/2, 1 the denominator of the line has a zero, so the four points,
    /// 7.3e-12 to either side of one another, carry a curve that runs to infinity. The fold test
    /// reads the steps of such a line, as it did before poles were passed over; with weights
    /// that are positive the line is a pole.
    #[test]
    fn issue_32234_a_close_end_line_with_a_weight_not_positive_is_no_pole() {
        let k = Kernel::default();
        let step = 1.0 / 137_438_953_472.0;
        // the pole is the first row, 3000 mm out; the rows after it fan out
        let mut points = Vec::new();
        for x in [0.0, 100.0, 200.0, 300.0] {
            for (j, spread) in [-1.5, -0.5, 0.5, 1.5].into_iter().enumerate() {
                let noise = [0.0, -step, step, -step][j];
                points.push(Point3::new(
                    3000.0 + if x == 0.0 { noise } else { x },
                    5000.0 + 0.5 * x * spread,
                    5000.0,
                ));
            }
        }
        // powers of two, so the homogeneous points hold the noise exactly
        for (first_row, pole) in [
            ([1.0, 0.5, 0.5, 1.0], true),
            ([1.0, -0.5, -0.5, 1.0], false),
            ([1.0, 1.0, -0.5, 1.0], false),
        ] {
            let weight = |l: usize| first_row.get(l).copied().unwrap_or(1.0);
            let rows = (0..4)
                .map(|i| {
                    (0..4)
                        .map(|j| CPoint::weighted(points[4 * i + j], weight(4 * i + j)))
                        .collect()
                })
                .collect();
            let nurb = NlSurface::new(rows, 3, 3, BEZ3.to_vec(), BEZ3.to_vec()).unwrap();
            let s = Surface::from(BSplineSurface::from_nurb(nurb, false));
            assert_eq!(
                fails_net_fold_test(&k, &s).unwrap(),
                !pole,
                "weights {first_row:?}"
            );
        }
        // the net itself, for weights that leave no Euclidean point to read back
        for (w, pole) in [
            (0.5, true),
            (0.0, false),
            (-0.5, false),
            (f64::NAN, false),
            (f64::INFINITY, false),
        ] {
            let mut weights = vec![1.0; points.len()];
            weights[1] = w;
            let net = ControlPointNet {
                u_count: 4,
                v_count: 4,
                points: points.clone(),
                weights,
            };
            let poles = Poles::of(&net, ZONE_TOL_3D / 10.0).unwrap();
            assert_eq!(poles.rows, [pole, false], "weight {w}");
            assert_eq!(poles.cols, [false, false], "weight {w}");
        }
    }

    /// A grid whose one line walks `back` along x while its neighbour walks `straight`,
    /// laid out twice: down a column (row size 2, so no row holds two steps to compare)
    /// and along a row (two rows of four, so no column holds two). Only the pass along
    /// `back` can report a turn.
    fn one_line_grids(
        back: [f64; 4],
        straight: [f64; 4],
    ) -> [(&'static str, Vec<Point3>, usize); 2] {
        let p = |x: f64, y: f64| Point3::new(x, y, 0.0);
        let col: Vec<Point3> = back
            .iter()
            .zip(straight.iter())
            .flat_map(|(&b, &s)| [p(b, 0.0), p(s, 1.0)])
            .collect();
        let row: Vec<Point3> = back
            .iter()
            .map(|&x| p(x, 0.0))
            .chain(straight.iter().map(|&x| p(x, 1.0)))
            .collect();
        [("column", col, 2), ("row", row, 4)]
    }

    /// A step within rounding carries no direction, so it may not become the step the
    /// next one is compared against: upstream replaces the last difference with the
    /// skipped one, which lets the step after it be skipped too and hides a reversal
    /// across the short step. Along `0, 1, 1 + one ulp, 0` the 180-degree turn is real
    /// and has to be refused, although upstream passes over it; a separator of 5e-7, far
    /// above the rounding of a coordinate of 1, is not passed over by either (#2560).
    #[test]
    fn issue_2560_a_reversal_after_a_step_of_rounding_is_refused() {
        // a plain monotonic neighbour, so only the doubling-back pass can fail
        const STRAIGHT: [f64; 4] = [0.0, 1.0, 2.0, 3.0];
        // a real reversal whose two long steps are separated by a short one
        let ulp: [f64; 4] = [0.0, 1.0, 1.0 + f64::EPSILON, 0.0];
        let micron: [f64; 4] = [0.0, 1.0, 1.0 + 5.0e-7, 0.0];

        for (separator, back, upstream_sees_it) in [("one ulp", ulp, false), ("5e-7", micron, true)]
        {
            for (what, points, row_size) in one_line_grids(back, STRAIGHT) {
                assert_eq!(
                    grid_has_non_monotonic_points(&points, row_size, false, false).unwrap(),
                    upstream_sees_it,
                    "{what}, separator {separator}: upstream carries a skipped step forward"
                );
                assert!(
                    grid_has_non_monotonic_points_to_rounding(&points, row_size, false, false)
                        .unwrap(),
                    "{what}, separator {separator}: a step of rounding may not replace the \
                     last step that had a direction"
                );
            }
        }
    }

    /// The bound is the rounding of the two points a step is between, so a reversal of
    /// real length is reported however short it is: 1e-7 mm, a tenth of the distance the
    /// check's own tests #2 and #3 take two points for coincident at, is refused both at
    /// the origin and at 1e5 mm from it, where one ulp of a coordinate is 1.5e-11 and the
    /// bound is 1.1e-10 (#2560; a bound fixed at `SM_ZONE_TOL_3D / 10` would accept it).
    #[test]
    fn issue_2560_a_reversal_of_a_tenth_of_a_micron_is_refused() {
        const STEP: f64 = 1.0e-7;

        for base in [0.0, 1.0e5] {
            let back = [base, base + STEP, base, base + STEP];
            let straight = [base, base + 1.0, base + 2.0, base + 3.0];
            for (what, points, row_size) in one_line_grids(back, straight) {
                assert!(
                    grid_has_non_monotonic_points_to_rounding(&points, row_size, false, false)
                        .unwrap(),
                    "{what} at {base}: a 1e-7 mm reversal is a reversal"
                );
            }
        }
    }

    /// A closed row's closing step — its last point back to its first — is the difference
    /// the walk starts with. Far from the origin that step can be pure rounding and still
    /// be longer than an absolute `SM_EFF_ZERO`, and then the seam of a plain triangle is
    /// reported: its three real steps turn by 90 and 45 degrees, and only the 1e-11
    /// closing step looks like a reversal against the first. The bound at these
    /// coordinates is 1.1e-10, so that step carries no direction and the seam is clean
    /// (#2560; the same fix as at a pole, in a closed row).
    #[test]
    fn issue_2560_a_closed_seam_step_of_rounding_is_not_a_reversal() {
        const B: f64 = 1.0e5;
        // above EFF_ZERO (1e-12), inside the bound at these coordinates (1.1e-10)
        const NOISE: f64 = 1.0e-11;

        let p = |x: f64, y: f64| Point3::new(x, y, 0.0);
        // row 0 is the triangle, its closing step NOISE long; row 1 is a clean square, so
        // only the first row's seam can be reported (the columns hold one step each)
        let points = vec![
            p(B, 0.0),
            p(B - 1.0, 0.0),
            p(B - 1.0, 1.0),
            p(B - NOISE, 1.0e-13),
            p(B, 10.0),
            p(B + 1.0, 10.0),
            p(B + 1.0, 11.0),
            p(B, 11.0),
        ];

        // the grid's closed row is upstream's bClosedCol, the fourth argument
        assert!(
            grid_has_non_monotonic_points(&points, 4, false, true).unwrap(),
            "upstream reads a direction off the rounding-sized closing step"
        );
        assert!(
            !grid_has_non_monotonic_points_to_rounding(&points, 4, false, true).unwrap(),
            "the closing step is within the rounding of its own two points"
        );
    }

    /// A closed line whose last point misses its first by less than the tolerance it was found
    /// closed within: the gap points anywhere, and is not a step. A gap past that tolerance is
    /// one, and a line that turns back across the seam still does, gap or not.
    #[test]
    fn a_closed_lines_gap_within_its_closure_tolerance_is_not_a_reversal() {
        const TOL: f64 = 1.0e-6;
        let folds = |line: &[Point3], seam_gap: f64| {
            let up = Vec3::new(0.0, 0.0, 10.0);
            let points: Vec<_> = line
                .iter()
                .copied()
                .chain(line.iter().map(|&p| p + up))
                .collect();
            grid_non_monotonic(
                &points,
                line.len(),
                false,
                true,
                Zero::Rounding,
                Poles::default(),
                seam_gap,
            )
            .unwrap()
        };
        let p = |x, y| Point3::new(x, y, 0.0);
        // a square ring from the middle of a side, travelling up, ending `gap` past its start
        let ring = |gap: f64| {
            [
                p(1.0, 0.0),
                p(1.0, 1.0),
                p(-1.0, 1.0),
                p(-1.0, -1.0),
                p(1.0, -1.0),
                p(1.0, gap),
            ]
        };
        for gap in [1.0e-11, 1.0e-9, 0.9 * TOL] {
            assert!(
                folds(&ring(gap), 0.0),
                "{gap}: read as a step, it turns back"
            );
            assert!(!folds(&ring(gap), TOL), "{gap}: within the closure");
            assert!(!folds(&ring(-gap), TOL), "{gap}: short of the start");
        }
        assert!(
            folds(&ring(2.0 * TOL), TOL),
            "a step past the closure is a step"
        );
        // (0, 0) to (2, 0) and back to a gap from the start, which it leaves along +x again
        for gap in [0.0, 1.0e-9] {
            let line = [
                p(0.0, 0.0),
                p(2.0, 0.0),
                p(2.0, 1.0),
                p(3.0, 0.0),
                p(gap, 0.0),
            ];
            assert!(
                folds(&line, TOL),
                "{gap}: the steps beside the seam turn back"
            );
        }
        // a corner of 174 degrees at the seam, with the gap square to it: a turn of 87 degrees
        // to the gap and one of 87 from it, which reading the gap as a step passes
        let (sin, cos) = (det::sin(3f64.to_radians()), det::cos(3f64.to_radians()));
        let corner = |gap: f64| {
            [
                p(0.0, 0.0),
                p(cos, sin),
                p(3.0, -1.0),
                p(2.0, -2.0),
                p(cos, -sin - gap),
                p(0.0, -gap),
            ]
        };
        assert!(folds(&corner(0.0), TOL), "no gap: a turn of 174 degrees");
        assert!(!folds(&corner(1.0e-9), 0.0), "the gap read as a step");
        assert!(
            !folds(&corner(1.0e-9), TOL),
            "a gap passed over refuses nothing the gap as a step passes"
        );
    }

    /// A pole and the gap of a closed line are read apart: a net of rings that end a rounding
    /// error from their start, closing on a noisy point, passes only with both, and a ring that
    /// turns back is refused with both. The rings run along rows, then along columns.
    #[test]
    fn a_noisy_pole_and_a_closed_lines_gap_are_each_passed_over_on_their_own() {
        const TOL: f64 = 1.0e-6;
        const NOISE: f64 = 1.0e-9;
        let p = Point3::new;
        // the pole's points alternate along x; each ring is a square from the middle of a side
        let pole = [0.0, NOISE, 0.0, NOISE, 0.0, NOISE].map(|x| p(x, 0.0, 0.0));
        let ring = |r: f64| {
            [
                p(r, 0.0, r),
                p(r, r, r),
                p(-r, r, r),
                p(-r, -r, r),
                p(r, -r, r),
                p(r, NOISE, r),
            ]
        };
        let mut back = ring(2.0);
        back[2] = p(2.0, 1.0, 2.0);
        for (last, turns) in [(ring(2.0), false), (back, true)] {
            let lines = [pole, ring(1.0), last];
            let rows: Vec<_> = lines.iter().flatten().copied().collect();
            let cols: Vec<_> = (0..6).flat_map(|j| lines.map(|line| line[j])).collect();
            for (what, points, u_count, v_count) in [("rows", rows, 3, 6), ("columns", cols, 6, 3)]
            {
                let net = ControlPointNet {
                    u_count,
                    v_count,
                    points,
                    weights: Vec::new(),
                };
                let poles = Poles::of(&net, TOL).unwrap();
                let along_rows = what == "rows";
                assert_eq!(poles.rows, [along_rows, false], "{what}");
                assert_eq!(poles.cols, [!along_rows, false], "{what}");
                let folds = |poles, seam_gap| {
                    let (zero, points) = (Zero::Rounding, &net.points);
                    grid_non_monotonic(
                        points,
                        v_count,
                        !along_rows,
                        along_rows,
                        zero,
                        poles,
                        seam_gap,
                    )
                    .unwrap()
                };
                assert!(folds(Poles::default(), 0.0), "{what}: neither");
                assert!(folds(poles, 0.0), "{what}: the gap read as a step");
                assert!(folds(Poles::default(), TOL), "{what}: the pole read");
                assert_eq!(folds(poles, TOL), turns, "{what}: both passed over");
            }
        }
    }

    /// Put the same closed line along rows and columns. The other direction has only
    /// one step, so it cannot account for either result.
    fn expect_closed_grid_line(line: &[Point3], absolute: bool, rounding: bool) {
        for closed_col in [false, true] {
            let lifted = |p: Point3| p + Vec3::new(0.0, 0.0, 10.0);
            let points: Vec<_> = if closed_col {
                line.iter().flat_map(|&p| [p, lifted(p)]).collect()
            } else {
                line.iter()
                    .copied()
                    .chain(line.iter().copied().map(lifted))
                    .collect()
            };
            let row_size = if closed_col { 2 } else { line.len() };
            assert_eq!(
                grid_has_non_monotonic_points(&points, row_size, closed_col, !closed_col).unwrap(),
                absolute,
                "absolute criterion, closed_col={closed_col}, line={line:?}"
            );
            assert_eq!(
                grid_has_non_monotonic_points_to_rounding(
                    &points,
                    row_size,
                    closed_col,
                    !closed_col
                )
                .unwrap(),
                rounding,
                "rounding criterion, closed_col={closed_col}, line={line:?}"
            );
        }
    }

    /// The only reversal is at (2, 0): the incoming step (1, 0) turns 180 degrees
    /// against the closing step (-2, 0). Every other turn is at most 135 degrees.
    #[test]
    fn issue_2683_closed_seam_reversal_is_found_from_every_start() {
        for base in [0.0, 1.0e5] {
            let p = |x, y| Point3::new(base + x, y, 0.0);
            let line = [p(0.0, 0.0), p(0.0, 1.0), p(1.0, 0.0), p(2.0, 0.0)];
            for reverse in [false, true] {
                let mut line = line.to_vec();
                if reverse {
                    line.reverse();
                }
                for _ in 0..line.len() {
                    expect_closed_grid_line(&line, true, true);
                    line.rotate_left(1);
                }
            }
        }
    }

    /// A repeated seam carries no direction. The rounding walk must compare the
    /// first and last real steps across it, even with repeated points at both ends.
    #[test]
    fn issue_2683_closed_seam_reversal_across_coincident_points_is_found() {
        let p = |x, y| Point3::new(x, y, 0.0);
        let coincident = vec![
            p(0.0, 0.0),
            p(0.0, 0.0),
            p(-1.0, 0.0),
            p(-1.0, 1.0),
            p(-2.0, 0.0),
            p(0.0, 0.0),
            p(0.0, 0.0),
        ];
        let rounding = vec![
            p(1.0e5, 0.0),
            p(1.0e5 + 1.0e-11, 0.0),
            p(1.0e5 - 1.0, 0.0),
            p(1.0e5 - 1.0, 1.0),
            p(1.0e5 - 2.0, 0.0),
            p(1.0e5 - 1.0e-11, 0.0),
            p(1.0e5, 0.0),
        ];
        for (line, absolute) in [(coincident, false), (rounding, true)] {
            for reverse in [false, true] {
                let mut line = line.clone();
                if reverse {
                    line.reverse();
                }
                for _ in 0..line.len() {
                    // The absolute criterion still skips pairs adjacent to a zero step.
                    expect_closed_grid_line(&line, absolute, true);
                    line.rotate_left(1);
                }
            }
        }
    }

    #[test]
    fn issue_2683_open_line_does_not_gain_a_closing_step() {
        let line = [O, Y, X, X * 2.0];
        let lifted = |p: Point3| p + Vec3::new(0.0, 0.0, 10.0);
        let rows: Vec<_> = line
            .into_iter()
            .chain(line.into_iter().map(lifted))
            .collect();
        let cols: Vec<_> = line.into_iter().flat_map(|p| [p, lifted(p)]).collect();
        for (points, row_size) in [(rows, 4), (cols, 2)] {
            assert!(!grid_has_non_monotonic_points(&points, row_size, false, false).unwrap());
            assert!(
                !grid_has_non_monotonic_points_to_rounding(&points, row_size, false, false)
                    .unwrap()
            );
        }
    }

    /// Completing the cycle must still accept a square, an entirely collapsed line
    /// and #2560's triangle whose closing step is only coordinate rounding.
    #[test]
    fn issue_2683_closed_lines_without_a_real_reversal_are_accepted() {
        let p = |x, y| Point3::new(x, y, 0.0);
        let square = vec![p(0.0, 0.0), p(0.0, 1.0), p(1.0, 1.0), p(1.0, 0.0)];
        let collapsed = vec![p(1.0e5, 0.0); 4];
        let noisy_seam = vec![
            p(1.0e5, 0.0),
            p(1.0e5 - 1.0, 0.0),
            p(1.0e5 - 1.0, 1.0),
            p(1.0e5 - 1.0e-11, 1.0e-13),
        ];
        for (mut line, absolute) in [(square, false), (collapsed, false), (noisy_seam, true)] {
            for _ in 0..line.len() {
                expect_closed_grid_line(&line, absolute, false);
                line.rotate_left(1);
            }
        }
    }

    #[test]
    fn small_square_planes_are_checked_for_point_size_in_model_units() {
        let k = Kernel::default();
        let square = |side| {
            let domain = Extent2d::from_bounds(0.0, 0.0, side, side);
            Surface::from(Plane::new(O, X, Y, Vec2::new(1.0, 1.0), &domain))
        };
        // The taper in #32257 leaves a square wider than the surface's positional tolerance.
        let (valid, failed) = failed_tests(&k, &square(0.00005));
        assert!(valid, "a square 0.00005 mm across failed {failed:?}");
        // A patch whose entire control net fits within the point tolerance still fails test 2.
        let (_, failed) = failed_tests(&k, &square(0.0000005));
        assert!(failed.contains(&(SURFACE_TYPE, 2)), "{failed:?}");
    }

    #[test]
    fn plane_negative_scale() {
        let want = [(PLANE_TYPE, 3, "Scale", "m_vUVScale should be positive in X")];
        expect(&plane(-1.0), 2, &want);
        expect(&with_nurb(plane(-1.0)), 2, &want);
    }

    #[test]
    fn cone_negative_radius_puts_apex_inside() {
        let radius = (
            CONE_TYPE,
            0,
            "Bad Cone Radius",
            "TopRadius or BotRadius is negative. Both must be >= 0.0 to ensure the apex is not within the domain)",
        );
        let pole = (
            CONE_TYPE,
            6,
            "Bad Cone Pole",
            "Cone apex (where radius == 0.0) is within the Cone's AnalIvlV placing a pole on the surface interior.",
        );
        expect(&cone(-1.0), 2, &[radius, pole]);
        // SM_LEVEL_GIVEN skips the base classes' checks
        expect(&cone(-1.0), LEVEL_GIVEN, &[radius, pole]);
        // with the NURB form, the net through the apex also folds back
        let fold = (
            B_SPLINE_SURFACE_TYPE,
            5,
            "Bad NonMonotonic CPts",
            "SmBSplineSurface Control Net doubles back on itself probably making a self intersecting surface",
        );
        expect(&with_nurb(cone(-1.0)), 2, &[fold, radius, pole]);
    }

    /// The 200 rigid motions of #3386 with translations of up to `reach` per axis (the
    /// issue's generator, whose reach is 1000), each as the placement and per-axis scale
    /// `topology::brep::mirror::transform_matrix` hands a surface for the issue's
    /// row-vector matrix (a rotation about a random axis, then the translation).
    fn issue_3386_motions(reach: f64) -> Vec<(Axis2Placement, Vec3)> {
        let mut x: u64 = 12345;
        let mut rnd = || {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((x >> 11) as f64) / ((1u64 << 53) as f64)
        };
        (0..200)
            .map(|_| {
                let v = [rnd() - 0.5, rnd() - 0.5, rnd() - 0.5];
                let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                let d = v.map(|c| c / len);
                let (s, c) = det::sin_cos(rnd() * 6.0);
                let t = Vec3::new(rnd() * reach, rnd() * reach, rnd() * reach);
                let k = 1.0 - c;
                // the matrix's rows: the images of the x, y and z axes
                let row0 = Vec3::new(
                    c + d[0] * d[0] * k,
                    d[1] * d[0] * k + d[2] * s,
                    d[2] * d[0] * k - d[1] * s,
                );
                let row1 = Vec3::new(
                    d[0] * d[1] * k - d[2] * s,
                    c + d[1] * d[1] * k,
                    d[2] * d[1] * k + d[0] * s,
                );
                let row2 = Vec3::new(
                    d[0] * d[2] * k + d[1] * s,
                    d[1] * d[2] * k - d[0] * s,
                    c + d[2] * d[2] * k,
                );
                let place = Axis2Placement::new(t, row0 / row0.length(), row1 / row1.length());
                let scale = Vec3::new(row0.length(), row1.length(), row2.length());
                (place, scale)
            })
            .collect()
    }

    /// A pointed cone (base radius 5, apex at height 10) is valid after every rigid motion
    /// of #3386, and after the same motions moved 10, 100 and 1000 times as far. Two
    /// roundings grew with the distance moved: the generator's speed, which
    /// `Line::transform` takes as the difference of two moved points and the cone's
    /// transform kept, drifted from the 1/cos of the half angle that
    /// `Bad Cone Line Scale` checks (1.8e-11 at 1e5), and the apex parameter, from
    /// inverting the moved apex point on the moved line, fell inside the height domain
    /// that `Bad Cone Pole` checks (1.09e-12 inside at motion 14).
    #[test]
    fn a_rigid_motion_keeps_a_pointed_cone_apex_on_its_end() {
        let k = Kernel::default();
        for reach in [1.0e3, 1.0e4, 1.0e5, 1.0e6] {
            let mut bad = Vec::new();
            for (i, (place, scale)) in issue_3386_motions(reach).iter().enumerate() {
                let mut cone =
                    crate::primitive::api_primitives::create_cone_surface(&k, O, 5.0, 0.0, 10.0)
                        .unwrap();
                cone.transform(&k, place, Some(*scale)).unwrap();
                let (ok, failed) = failures(&Surface::from(cone), 2);
                if !ok {
                    bad.push((i, failed));
                }
            }
            assert!(
                bad.is_empty(),
                "reach {reach}: {} bad, first {:?}",
                bad.len(),
                bad.first()
            );
        }
    }

    /// A ring of radial width 2.65 a hair off flat (heights 1.3e-5 and 2.1e-5, a revolved
    /// line a few 1e-4 degrees off perpendicular to the axis) is a cone of half angle about
    /// 89.9997 degrees. Its generator scale, length/height, is right; only 1/cos of the
    /// half angle in degrees is rounded, by more than a relative `EFF_ZERO` of a scale of 2e5.
    #[test]
    fn nearly_flat_cone_passes_the_generator_scale_check() {
        for height in [1.3e-5, 2.1e-5] {
            let s = Surface::from(Cone::new_bounded(
                O,
                X,
                Y,
                1.0,
                1.0 + 2.65,
                0.0,
                360.0,
                height,
                false,
                false,
                false,
            ));
            assert_clean(&s);
        }
    }

    /// tangency-labs/solidcraft#41119: a cone that ends on its apex is valid at every size, its
    /// half angle as it was made and as a body's record gives it back (in radians and to degrees
    /// again, which moves about one angle in seven by a unit in the last place). One that runs past
    /// its apex by a billionth of its height is not.
    #[test]
    fn a_pointed_cone_is_valid_at_every_size_and_not_past_its_apex() {
        let k = Kernel::default();
        for i in 0..400 {
            let radius = 10.0 * det::powi(1.02, i);
            let height = radius * (0.5 + 0.0087 * f64::from(i % 397));
            let made = Cone::new_bounded(
                O, X, Y, radius, 0.0, 0.0, 360.0, height, false, false, false,
            );
            let mut read = made.clone();
            read.semi_angle_deg = made.semi_angle_deg().to_radians().to_degrees();
            for cone in [made.clone(), read] {
                let (valid, failed) = failed_tests(&k, &Surface::from(cone));
                assert!(valid, "radius {radius}, height {height}: {failed:?}");
            }
            let mut past = made;
            past.semi_angle_deg = det::atan(-radius / (height * (1.0 - 1e-9))).to_degrees();
            let (_, failed) = failed_tests(&k, &Surface::from(past));
            for test in [0, 6] {
                assert!(
                    failed.contains(&(CONE_TYPE, test)),
                    "radius {radius}, height {height}, test {test}: {failed:?}"
                );
            }
        }
    }

    /// The rounding allowed at a cone's apex is the angle's and the height's, and nothing where
    /// they have none to give (tangency-labs/solidcraft#41119): not at the base, whose radius is
    /// stored (-1e-10 there is a cone through its apex however wide the other end is), and not
    /// where the angle does not hold the apex (a slope of 5e14 with the apex half way up; a cone of
    /// radius 1e6 asked to end at -1 within 1e-3, where one step of the angle moves the end by
    /// about a quarter; half a turn; an angle that is not a number).
    #[test]
    fn a_cone_through_its_apex_is_not_taken_for_rounding() {
        let k = Kernel::default();
        let between = |bot: f64, top: f64, height: f64| {
            Cone::new_bounded(O, X, Y, bot, top, 0.0, 360.0, height, false, false, false)
        };
        let base = between(-1e-10, 1.0e6, 1.0e6);
        let steep = between(-2.5e14, 2.5e14, 1.0);
        let flat = between(1.0e6, -1.0, 1.0e-3);
        for cone in [base, steep, flat] {
            let (_, failed) = failed_tests(&k, &Surface::from(cone));
            for test in [0, 6] {
                assert!(failed.contains(&(CONE_TYPE, test)), "{test}: {failed:?}");
            }
        }
        for degrees in [180.0, 90.0, f64::NAN, f64::INFINITY] {
            let cone = between(1.0, 2.0, 1.0);
            assert_eq!(end_radius_rounding(&cone, degrees * PI / 180.0, 1.0), 0.0);
        }
    }

    /// Radial width 2.65e10 over height 1e-6: the line scale is 2.65e16 but the half angle rounds
    /// to 90 degrees (1/cos 1.6e16), so the angle cannot represent the cone and test 5 refuses.
    #[test]
    fn cone_whose_angle_rounds_to_flat_is_refused() {
        let s = Surface::from(Cone::new_bounded(
            O,
            X,
            Y,
            1.0,
            1.0 + 2.65e10,
            0.0,
            360.0,
            1e-6,
            false,
            false,
            false,
        ));
        let (ok, failed) = failures(&s, 0);
        assert!(
            !ok && failed.iter().any(|f| (f.0, f.1) == (CONE_TYPE, 5)),
            "{failed:?}"
        );
    }

    /// Radial width 1000 over height 1000 * tan(1e-6 degrees): a consistent cone at 89.999999
    /// degrees, where the propagated tolerance is about 1e-7 of the scale, not a refusal.
    #[test]
    fn consistent_cone_at_89_999999_degrees_is_accepted() {
        let height = 1000.0 * det::tan((1e-6_f64).to_radians());
        let s = Surface::from(Cone::new_bounded(
            O,
            X,
            Y,
            1.0,
            1.0 + 1000.0,
            0.0,
            360.0,
            height,
            false,
            false,
            false,
        ));
        assert_clean(&s);
    }

    #[test]
    fn generator_scale_tolerance_still_refuses_a_wrong_scale() {
        let half_angle = det::atan2(2.65_f64, 1.3e-5);
        let scale = 1.0 / det::cos(half_angle);
        let tol = generator_scale_tolerance(scale, half_angle);
        // the rounding of the angle is covered ...
        assert!(tol > 1e-6 && tol < 1e-4, "{tol}");
        // ... a scale off by 1e-6 of itself, or by 1e-9 on a gentle cone, is not
        assert!(scale * 1e-6 > tol);
        let gentle = 0.3_f64;
        let tol = generator_scale_tolerance(1.0 / det::cos(gentle), gentle);
        assert!(1e-9 > tol, "{tol}");
    }

    #[test]
    fn revolution_of_a_tiny_generator() {
        let s = revolution([2.0, 0.0, 0.0], [2.0 + 1e-12, 0.0, 0.0]);
        expect(
            &s,
            2,
            &[(
                SURF_OF_REVOLUTION_TYPE,
                15,
                "Size",
                "Bad GenCurve length degenerates SurfOfRevolution to an approximate circular curve",
            )],
        );
    }

    /// Shifts every NURBS control point on `s` at `v = 0` (the start of the generator)
    /// along X by `dx` to simulate floating-point rounding or a real mismatch between
    /// the NURBS form and the generating curve.
    fn cylinder_with_nurb_start_shift(
        origin: Vec3,
        radius: f64,
        start_deg: f64,
        end_deg: f64,
        height: f64,
        dx: f64,
    ) -> Surface {
        let k = Kernel::default();
        let mut s = Surface::from(Cone::new_cylinder_bounded(
            origin, X, Y, radius, start_deg, end_deg, height, false, false, false,
        ));
        s.kind_with_nurb(&k).unwrap();
        let (nu, nv, cps) = b_spline_part(&s).unwrap().control_points().unwrap();
        let SurfaceKind::Cone(cone) = s.kind_mut() else {
            unreachable!("built as a cylinder")
        };
        let b = cone.base_mut();
        for i in 0..nu {
            let p = cps[i * nv];
            let w = if p.w == NOW { 1.0 } else { p.w };
            let q = Point3::new(p.x + w * dx, p.y, p.z);
            b.set_control_point(ControlPointForm::HomogeneousRational, i, 0, q, w)
                .unwrap();
        }
        s
    }

    #[test]
    fn issue_32211_long_cylinder_test_10_scales_with_generator_extent() {
        // A 60000-long radius-2 cylinder near the origin with ~3.5e-8 rounding in its
        // NURBS form at the near-origin end passes at every placement (origin, +100,
        // centered, and with v = 0.4567 crossing z = 0).
        for origin in [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(100.0, 100.0, 100.0),
            Vec3::new(0.0, 0.0, -30_000.0),
            Vec3::new(0.0, 0.0, -27_402.0),
        ] {
            let s = cylinder_with_nurb_start_shift(origin, 2.0, 0.0, 90.0, 60_000.0, 3.5e-8);
            assert_clean(&s);
        }

        // A wide-radius, short cylinder whose start meridian passes through the origin
        // scales by its revolution radius as well as its generator length.
        let wide = cylinder_with_nurb_start_shift(
            Vec3::new(0.0, 60_000.0, 0.0),
            60_000.0,
            270.0,
            360.0,
            1.0,
            3.5e-8,
        );
        assert_clean(&wide);

        // Negative control 1: a real 1e-5 mismatch on the 60000-long cylinder is still
        // refused by test 10 (6.0001e-6 tolerance).
        let bad_long = cylinder_with_nurb_start_shift(O, 2.0, 0.0, 90.0, 60_000.0, 1e-5);
        let (ok, failed) = failures(&bad_long, 2);
        assert!(!ok);
        assert!(
            failed
                .iter()
                .any(|(t, idx, _, _)| *t == SURF_OF_REVOLUTION_TYPE && *idx == 10),
            "expected test 10 failure on 1e-5 defect, got {failed:?}"
        );

        // Negative control 2: a small 1-mm-long cylinder near the origin keeps its tight
        // tolerance and still refuses a 1e-8 defect.
        let bad_short = cylinder_with_nurb_start_shift(O, 2.0, 0.0, 90.0, 1.0, 1e-8);
        let (ok, failed) = failures(&bad_short, 2);
        assert!(!ok);
        assert!(
            failed
                .iter()
                .any(|(t, idx, _, _)| *t == SURF_OF_REVOLUTION_TYPE && *idx == 10),
            "expected test 10 failure on small cylinder 1e-8 defect, got {failed:?}"
        );
    }

    #[test]
    fn sphere_domain_past_the_pole() {
        let d = Extent2d::from_bounds(0.0, -100.0, 360.0, 80.0);
        let opts = SphereOptions {
            swap_uv: false,
            inside_out: false,
            circle_nurb: None,
        };
        let s = Surface::from(Sphere::new(&Kernel::default(), O, X, Y, d, 2.0, opts).unwrap());
        expect(
            &s,
            2,
            &[(
                SPHERE_TYPE,
                4,
                "Included Singularity",
                "Analytic V Direction Domain places v=-90 pole within domain interior",
            )],
        );
    }

    /// A surface of extrusion of the quadratic arc through (0, 0, 0), (1, 1, 0),
    /// (2, 0, 0) along `vec`, over the generator's interval by `v`, with the origin
    /// `origin` (the generator point at `0.3` when `None`).
    fn extrusion(vec: Vec3, v: (f64, f64), origin: Option<Point3>) -> Surface {
        let k = Kernel::default();
        let pts = vec![
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(1.0, 1.0, 0.0, NOW),
            CPoint::new(2.0, 0.0, 0.0, NOW),
        ];
        let arc = NlCurve::new(pts, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
        let gen = Curve::from(BSplineCurve::from_nurb(arc, 3, false));
        let origin = origin.unwrap_or_else(|| gen.evaluate_point(&k, 0.3).unwrap());
        let d = Extent2d::from_bounds(0.0, v.0, 1.0, v.1);
        Surface::from(SurfOfExtrusion::new(&k, gen, origin, vec, d, false).unwrap())
    }

    #[test]
    fn valid_extrusion_passes_at_every_level() {
        let s = extrusion(Vec3::new(0.0, 0.0, 1.0), (0.0, 2.0), None);
        assert_clean(&s);
        assert_clean(&with_nurb(s));
    }

    /// A quarter circle of radius `r` about `center`, from 20 degrees past an axis that lies
    /// along none of the coordinates', swept 2 along its normal.
    fn corner_round(center: Point3, r: f64) -> Surface {
        let k = Kernel::default();
        let x = Vec3::new(0.36, 0.48, 0.8);
        let y = Vec3::new(-0.8, 0.6, 0.0);
        let turn = Extent1d::from_min_max(20.0, 110.0);
        let opts = EllipseOptions::default();
        let arc = Curve::from(Ellipse::new_circle(&k, center, x, y, turn, r, &opts).unwrap());
        let origin = arc.evaluate_point(&k, 0.3).unwrap();
        let d = Extent2d::from_bounds(20.0, 0.0, 110.0, 2.0);
        with_nurb(Surface::from(
            SurfOfExtrusion::new(&k, arc, origin, x.cross(y), d, false).unwrap(),
        ))
    }

    /// The failed tests of the surface of extrusion itself.
    fn extrusion_failures(s: &Surface) -> BTreeSet<u64> {
        let (_, failed) = failures(s, 2);
        let own = failed.iter().filter(|f| f.0 == SURF_OF_EXTRUSION_TYPE);
        own.map(|f| f.1).collect()
    }

    /// A true corner round is valid wherever it stands, as built and after rigid moves: its
    /// angle comes back from a point (test 5) and its plane is found again from moved points
    /// (test 9), both rounded at the size of the coordinates and not of the round.
    #[test]
    fn a_corner_round_is_valid_however_far_from_the_origin() {
        let k = Kernel::default();
        for d in [0.0, 1e2, 1e3, 1e4, 1e5] {
            for r in [0.01, 0.1, 1.0, 10.0] {
                let mut s = corner_round(Vec3::new(d, -d, d), r);
                assert_clean(&s);
                for (x, y) in [
                    (Vec3::new(0.6, 0.8, 0.0), Vec3::new(0.0, 0.0, 1.0)),
                    (Vec3::new(0.0, 0.28, 0.96), Vec3::new(1.0, 0.0, 0.0)),
                    (Vec3::new(0.48, 0.6, 0.64), Vec3::new(-0.8, 0.6, 0.0)),
                ] {
                    let turn = Axis2Placement::new(Vec3::new(d / 3.0, d / 7.0, -d / 9.0), x, y);
                    s.transform(&k, &turn, None).unwrap();
                    assert_eq!(
                        extrusion_failures(&s),
                        BTreeSet::new(),
                        "at {d}, radius {r}"
                    );
                }
            }
        }
    }

    /// What tests 5 and 9 allow is the coordinates' zero, as a length on the surface: 1e-9 at
    /// 1000. Ten times that is refused: a domain that runs past its arc by tests 5, 7 and 25, a
    /// plane point off the arc's plane by test 9 alone. A tenth of it, off the plane, is not.
    #[test]
    fn a_corner_round_wrong_by_more_than_its_coordinates_round_is_refused() {
        let wrong = |change: &dyn Fn(&mut SurfOfExtrusion)| {
            let mut s = corner_round(Vec3::new(1e3, -1e3, 1e3), 0.02);
            let SurfaceKind::SurfOfExtrusion(e) = s.kind_mut() else {
                unreachable!("built as an extrusion")
            };
            change(e);
            extrusion_failures(&s)
        };
        let past = 1e-8 / 0.02 * 180.0 / PI;
        let domain =
            wrong(&|e| e.anal_uv_domain = Extent2d::from_bounds(20.0, 0.0, 110.0 + past, 2.0));
        assert_eq!(domain, BTreeSet::from([5, 7, 25]));
        let off =
            |by: f64| wrong(&move |e| e.set_curve_point(e.curve_point() + e.curve_vec() * by));
        assert_eq!(off(1e-8), BTreeSet::from([9]));
        assert_eq!(off(1e-10), BTreeSet::new());
    }

    #[test]
    fn extrusion_without_extent() {
        let s = extrusion(Vec3::new(0.0, 0.0, 1.0), (1.0, 1.0), None);
        expect(
            &s,
            0,
            &[(
                SURF_OF_EXTRUSION_TYPE,
                3,
                "Analytic Y",
                "m_vAnalUVDomain YLength must be non-zero",
            )],
        );
    }

    #[test]
    fn extrusion_origin_off_the_generator() {
        let s = extrusion(
            Vec3::new(0.0, 0.0, 1.0),
            (0.0, 2.0),
            Some(Point3::new(5.0, 5.0, 5.0)),
        );
        expect(
            &s,
            0,
            &[(
                SURF_OF_EXTRUSION_TYPE,
                8,
                "Origin",
                "m_vOrigin is a point on m_pGenCurve",
            )],
        );
    }

    #[test]
    fn extrusion_planar_curve_point_tolerance_scales_with_coordinates() {
        let k = Kernel::default();
        let shift = 30_000.0;
        let pts = vec![
            CPoint::new(shift, shift, shift, NOW),
            CPoint::new(shift + 100.0, shift + 100.0, shift, NOW),
            CPoint::new(shift + 200.0, shift, shift, NOW),
        ];
        let arc = NlCurve::new(pts, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
        let gen = Curve::from(BSplineCurve::from_nurb(arc, 3, false));
        let origin = gen.evaluate_point(&k, 0.3).unwrap();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 200.0);
        let mut ext =
            SurfOfExtrusion::new(&k, gen, origin, Vec3::new(0.0, 0.0, 1.0), d, false).unwrap();
        let cp = ext.curve_point();
        // A 1-ULP offset at 30_000 (~3.64e-12 > EFF_ZERO = 1e-12) must still pass Test #9.
        ext.set_curve_point(cp + Vec3::new(0.0, 0.0, 3.7e-12));
        assert_clean(&Surface::from(ext.clone()));
        // A genuinely stale cached curve_point far off the plane still fails Test #9.
        ext.set_curve_point(cp + Vec3::new(0.0, 0.0, 0.1));
        expect(
            &Surface::from(ext),
            0,
            &[(
                SURF_OF_EXTRUSION_TYPE,
                9,
                "Planar",
                "m_vCurvePoint is on plane",
            )],
        );
    }
}

#[cfg(test)]
mod curve_bounded_tests {
    use super::*;
    use crate::curve::composite_curve::CompositeCurve;
    use crate::geom::extent2d::Extent2d;
    use crate::geom::object::ObjectRef;
    use crate::geom::vector2d::Vec2;
    use crate::surface::curve_bounded_surface::CurveBoundedSurface;

    fn plane(scale: f64) -> Surface {
        Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(scale, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ))
    }

    fn wrap(basis: Surface, curves3d: Vec<Curve>, curvesuv: Vec<Curve>) -> Surface {
        Surface::from(CurveBoundedSurface::new(basis, curves3d, curvesuv, true).unwrap())
    }

    #[test]
    fn curve_bounded_given_is_defined_and_base_continuity_fails_test_4() {
        let k = Kernel::default();
        let surface = wrap(wrap(plane(1.0), vec![], vec![]), vec![], vec![]);
        let mut list = AssertArray::new();
        assert!(surface
            .assert_valid(&k, Some(&mut list), LEVEL_GIVEN, ObjectKey(1))
            .unwrap());
        assert!(list.is_empty());
        assert!(!list.last_add());
        // The inherited base check reaches `sm_AssertTestSurface4`, whose
        // `CalculateContinuities` fails here (a curve-bounded surface's generic `GetKnots`
        // fails) without writing its output. Upstream reads that output uninitialised;
        // the fork fails test 4 instead (tangency-labs/smlib 21dcf69, WR-663), so the
        // surface is reported invalid.
        for level in [0, 1, 2] {
            assert!(!surface.assert_valid(&k, None, level, ObjectKey(1)).unwrap());
        }
    }

    #[test]
    fn curve_bounded_failing_basis_retains_default_label_and_distinct_identities() {
        let k = Kernel::default();
        let surface = wrap(
            wrap(wrap(plane(-1.0), vec![], vec![]), vec![], vec![]),
            vec![],
            vec![],
        );
        let mut list = AssertArray::new();
        assert!(!surface
            .assert_valid(&k, Some(&mut list), LEVEL_GIVEN, ObjectKey(u64::MAX))
            .unwrap());
        assert_eq!(list.len(), 4);
        let nested = list
            .reports()
            .iter()
            .filter(|r| r.reporting_type == CURVE_BOUNDED_SURFACE_TYPE)
            .collect::<Vec<_>>();
        assert_eq!(nested.len(), 3);
        assert!(nested
            .iter()
            .all(|r| r.test_index == 0 && r.name == "Unknown_Assert"));
        assert_eq!(
            nested
                .iter()
                .map(|r| r.reporter)
                .collect::<BTreeSet<_>>()
                .len(),
            3
        );
        assert!(!list.last_add());
    }

    #[test]
    fn curve_bounded_checks_both_boundary_lists_without_reports() {
        let k = Kernel::default();
        for uv in [false, true] {
            let dim = if uv { 2 } else { 3 };
            let mut curve =
                Curve::from(CompositeCurve::with_curves(dim, vec![], false, None, None).unwrap());
            curve.set_owner(
                Some(ObjectRef {
                    type_code: PLANE_TYPE,
                    key: crate::geom::attribute::ObjectKey(99),
                }),
                None,
            );
            let (curves3d, curvesuv) = if uv {
                (vec![], vec![curve])
            } else {
                (vec![curve], vec![])
            };
            let surface = wrap(plane(1.0), curves3d, curvesuv);
            {
                let level = LEVEL_GIVEN;
                assert!(!surface.assert_valid(&k, None, level, ObjectKey(1)).unwrap());
                // The failed boundary check (test 1 or 2) is labelled from
                // `sAssertCurveBoundedSurface_list`; upstream's label lookup has no case
                // for the class and reads its one-entry default list out of bounds.
                let mut list = AssertArray::new();
                assert!(!surface
                    .assert_valid(&k, Some(&mut list), level, ObjectKey(1))
                    .unwrap());
                let test = if uv { 2 } else { 1 };
                let report = list
                    .reports()
                    .iter()
                    .find(|r| r.reporting_type == CURVE_BOUNDED_SURFACE_TYPE)
                    .unwrap();
                assert_eq!(report.test_index, test);
                assert_eq!(report.name, "UNKNOWN");
                let boundaries = if uv { "UVBoundaries" } else { "3DBoundaries" };
                assert_eq!(
                    report.message.as_deref(),
                    Some(
                        format!("Contained {boundaries} curve must pass its AssertValid tests")
                            .as_str()
                    )
                );
            }
        }
    }

    #[test]
    fn curve_bounded_identity_callback_keeps_accumulated_roots_separate() {
        let k = Kernel::default();
        let surface = wrap(wrap(plane(-1.0), vec![], vec![]), vec![], vec![]);
        let mut list = AssertArray::new();
        let mut next = 1000;
        for root in [1, 2] {
            let mut allocate = |_| {
                let key = ObjectKey(next);
                next += 1;
                Ok(key)
            };
            assert!(!surface
                .assert_valid_with_keys(
                    &k,
                    Some(&mut list),
                    LEVEL_GIVEN,
                    ObjectKey(root),
                    &mut allocate
                )
                .unwrap());
        }
        assert_eq!(list.len(), 6);
        let mut invalid_keys = |_| Ok(ObjectKey(1));
        assert!(surface
            .assert_valid_with_keys(&k, None, LEVEL_GIVEN, ObjectKey(1), &mut invalid_keys)
            .is_err());
    }

    #[test]
    fn curve_bounded_validity_depth_is_explicitly_bounded() {
        let k = Kernel::default();
        let surface = plane(1.0);
        let mut allocate = |_| Ok(ObjectKey(2));
        let mut walk = ContainedChecks {
            allocate: &mut allocate,
            root: ObjectKey(1),
            assigned: BTreeSet::new(),
            ordinal: 0,
            depth: MAX_GEOMETRY_NESTING + 1,
        };
        assert!(surface
            .assert_valid_with_walk(&k, None, 0, ObjectKey(1), &mut walk, None)
            .is_err());
    }

    #[test]
    fn plane_certified_fast_path_matches_full_validator() {
        let k = Kernel::default();
        let make_plane = |size: f64, nurb: bool| -> Surface {
            let dom = Extent2d::from_bounds(0.0, 0.0, size, size);
            let mut p = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y, Vec2::new(1.0, 1.0), &dom);
            if nurb {
                p.make_nurb().unwrap();
            }
            Surface::from(p)
        };

        // 1. Clean plane with NURB: fast path certifies valid, clears last_add, and matches
        //    the reference validator (`memoize_curve_caches = false`) in verdict and reports.
        let clean = make_plane(10.0, true);
        let SurfaceKind::Plane(clean_p) = clean.kind() else {
            panic!("expected plane");
        };
        assert!(clean_plane_with_nurb_valid(&k, &clean, clean_p).unwrap());
        let mut list = AssertArray::new();
        list.set_last_add(true);
        let fast_ok = clean
            .assert_valid(&k, Some(&mut list), 2, ObjectKey(1))
            .unwrap();
        let k_full = Kernel {
            memoize_curve_caches: false,
            ..Kernel::default()
        };
        let mut full_list = AssertArray::new();
        full_list.set_last_add(true);
        let full_ok = clean
            .assert_valid(&k_full, Some(&mut full_list), 2, ObjectKey(1))
            .unwrap();
        assert!(fast_ok);
        assert_eq!(fast_ok, full_ok);
        assert!(list.is_empty());
        assert_eq!(list.len(), full_list.len());
        assert!(!list.last_add());
        assert_eq!(list.last_add(), full_list.last_add());

        // 1b. Cancellation is propagated before clearing last_add or returning valid.
        let mut k_cancel = Kernel::default();
        let cancel = crate::kernel::CancelToken::new();
        cancel.cancel();
        k_cancel.set_cancel_token(cancel);
        let mut cancel_list = AssertArray::new();
        cancel_list.set_last_add(true);
        assert!(matches!(
            clean.assert_valid(&k_cancel, Some(&mut cancel_list), 2, ObjectKey(1)),
            Err(SolidError::Cancelled { .. })
        ));
        assert!(cancel_list.last_add());

        // 2. Plane without NURB: fast path declines so lazy NURB creation still runs.
        let no_nurb = make_plane(10.0, false);
        let SurfaceKind::Plane(no_nurb_p) = no_nurb.kind() else {
            panic!("expected plane");
        };
        assert!(!clean_plane_with_nurb_valid(&k, &no_nurb, no_nurb_p).unwrap());
        assert!(no_nurb.assert_valid(&k, None, 2, ObjectKey(2)).unwrap());
        assert!(no_nurb_p.base().gw_nurb().is_some());

        // 3. Tiny plane: fast path declines; full validator runs.
        let tiny = make_plane(1.0e-7, true);
        let SurfaceKind::Plane(tiny_p) = tiny.kind() else {
            panic!("expected plane");
        };
        assert!(!clean_plane_with_nurb_valid(&k, &tiny, tiny_p).unwrap());
        let mut tiny_list = AssertArray::new();
        let _ = tiny
            .assert_valid(&k, Some(&mut tiny_list), 2, ObjectKey(3))
            .unwrap();

        // 4. Invalid owner type: fast path declines and full validator reports test 0.
        let mut bad_owner = make_plane(10.0, true);
        bad_owner.set_owner(Some(ObjectRef {
            type_code: 999_999,
            key: crate::geom::attribute::ObjectKey(7),
        }));
        let SurfaceKind::Plane(bad_owner_p) = bad_owner.kind() else {
            panic!("expected plane");
        };
        assert!(!clean_plane_with_nurb_valid(&k, &bad_owner, bad_owner_p).unwrap());
        let mut bad_list = AssertArray::new();
        assert!(!bad_owner
            .assert_valid(&k, Some(&mut bad_list), 2, ObjectKey(4))
            .unwrap());
        assert!(!bad_list.is_empty());

        // 5. Negative UV scale: fast path declines and full validator fails test 3.
        let neg_dom = Extent2d::from_bounds(0.0, 0.0, 10.0, 10.0);
        let mut neg_plane =
            Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y, Vec2::new(-1.0, 1.0), &neg_dom);
        neg_plane.make_nurb().unwrap();
        let neg_scale = Surface::from(neg_plane);
        let SurfaceKind::Plane(neg_p) = neg_scale.kind() else {
            panic!("expected plane");
        };
        assert!(!clean_plane_with_nurb_valid(&k, &neg_scale, neg_p).unwrap());
        assert!(!neg_scale.assert_valid(&k, None, 2, ObjectKey(5)).unwrap());

        // 6. Mismatched NURB corner (translated NURB): fast path declines and full validator fails test 5.
        let mut shifted_plane = Plane::new(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 10.0, 10.0),
        );
        shifted_plane.make_nurb().unwrap();
        shifted_plane
            .base_mut()
            .transform(
                &Axis2Placement::new(Vec3::new(0.0, 0.0, 1.0), Vec3::X, Vec3::Y),
                None,
            )
            .unwrap();
        let shifted = Surface::from(shifted_plane);
        let SurfaceKind::Plane(shifted_p) = shifted.kind() else {
            panic!("expected plane");
        };
        assert!(!clean_plane_with_nurb_valid(&k, &shifted, shifted_p).unwrap());
        assert!(!shifted.assert_valid(&k, None, 2, ObjectKey(6)).unwrap());
    }
}
