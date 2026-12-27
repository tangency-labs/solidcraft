//! The implicit offset surface `SmOffsetSurface`: a base surface moved a signed distance
//! along its unit normal, `Offset(uv) = Base(uv) + d * N(uv)`, evaluated from the base
//! surface's derivatives (up to third order), with step-off extrapolation at poles and
//! an optional extension of a B-spline base for parameters outside its domain.
//!
//! Upstream: `source/SMLib/src/SmOffsetSurface.cpp`, `source/SMLib/inc/SmOffsetSurface.h`.
//!
//! | Rust                                                  | Upstream                                         |
//! |-------------------------------------------------------|--------------------------------------------------|
//! | [`OffsetSurface`], [`OffsetSurface::new`]             | `SmOffsetSurface`, `SmOffsetSurface(d, rSurface, bOwnsSurface, lSingularities)`, `~SmOffsetSurface` (`Drop`) |
//! | [`OffsetSurface::copy`]                               | `Copy`                                           |
//! | [`OffsetSurface::approx_eq`]                          | `operator==`                                     |
//! | [`OffsetSurface::calculate_bounding_box`]             | `CalculateBoundingBox`                           |
//! | `extend_surface` (private)                            | `sm_ExtendSurface` (static)                      |
//! | `extend_as_itself` (private)                          | the fork's `sm_ExtendAsItself` (static; WR-633, WR-650) |
//! | `rot_turn`, `arc_spans`, `turn_about`, `radial` (private) | the fork's `sm_GetRotTurn`, `sm_ArcSpans`, `sm_TurnAbout`, `sm_Radial` (WR-650) |
//! | [`OffsetSurface::continues_as_itself`], [`OffsetSurface::continue_as_itself`] | the fork's `ContinuesAsItself`, `ContinueAsItself` (tangency-labs/smlib@db4a655) |
//! | `generator_is_circle`, `extends_as_itself` (private) | the fork's `sm_GeneratorIsCircle` (tangency-labs/smlib@43fd6b6), the `bAsItself` test of `sm_ExtendSurface` |
//! | [`OffsetSurface::knots`]                              | `GetKnots`                                       |
//! | [`OffsetSurface::evaluate_normal`], [`OffsetSurface::evaluate_normal_extending`] | `EvaluateNormal` |
//! | [`OffsetSurface::evaluate_point`], [`OffsetSurface::evaluate_point_extending`] | `EvaluatePoint`    |
//! | [`OffsetSurface::evaluate`], [`OffsetSurface::evaluate_extending`] | `Evaluate`                     |
//! | [`OffsetSurface::evaluate_simple`], [`OffsetSurface::evaluate_simple_extending`] | `EvaluateSimple` |
//! | `plain_or_simple` (private)                           | `EvaluatePlainOrSimple`                          |
//! | `find_nonsingular_stepoff` (private)                  | `sm_FindNonsingularStepoff` (static)             |
//! | [`OffsetSurface::natural_uv_domain`]                  | `GetNaturalUVDomain`                             |
//! | [`OffsetSurface::reverse`], [`OffsetSurface::split_at`], [`OffsetSurface::step_inversion`] (and `_extending`), [`OffsetSurface::swap_uv`], [`OffsetSurface::transform`], [`OffsetSurface::trim_with_domain`] | `Reverse`, `SplitAt`, `STEPInversion`, `SwapUV`, `Transform`, `TrimWithDomain` |
//! | [`OffsetSurface::create_offset_surface`]              | `CreateOffsetSurface`                            |
//! | [`OffsetSurface::read_from_db`]                       | `ReadFromDB`                                     |
//! | [`OffsetSurface::write_to_db`]                        | `WriteToDB`                                      |
//! | [`OffsetSurface::is_kind_of`], [`OffsetSurface::type_code`], [`OffsetSurface::type_string`], [`OffsetSurface::class_string`] | `IsKindOf`, `GetType`, `GetTypeString`, `GetClassString` (`SM_COMMON`) |
//! | [`OffsetSurface::offset_distance`], [`OffsetSurface::base_surface`], [`OffsetSurface::extended_base_surface`], [`OffsetSurface::max_analytic_domain`], [`OffsetSurface::degree`] | `GetOffsetDistance`, `GetBaseSurface`, `GetExtendedBaseSurface`, `GetMaxAnalyticDomain`, `GetDegree` |
//! | [`OffsetSurface::set_offset_distance`], [`OffsetSurface::set_allow_extension`], [`OffsetSurface::set_context`] | `SetOffsetDistance`, `SetAllowExtension`, `SetContext` |
//! | [`SS_UNKNOWN`], [`MAX_DERIVS`]                        | `SM_SS_UNKNOWN` (`SmTypes.h`), `MAX_DERIVS` (local of `EvaluatePlainOrSimple`) |
//! | [`MAX_STEPOFF_DEPTH`]                                 | no counterpart (recursion bound)                 |
//! | [`BASE_OWNER`]                                        | the owner `m_pSurface->SetOwner(this)` gives an owned base |
//! | [`OffsetSurface::with_evaluator`], [`OffsetEval`]     | the offset as an `SmSurface` for inherited bodies (`Evaluate1stDerivatives`, `ComputeInwardVector`, ...) |
//!
//! Deviations:
//! - **Base surfaces.** `m_pSurface` and `m_pExtendedSurface` are owned boxes; a base
//!   upstream shares (`bOwnsSurface == FALSE`) is a copy here, and `m_bOwnsSurface` is
//!   kept as a flag because `Transform`, `SwapUV` and `TrimWithDomain` fail without it.
//!   An owning offset sets its base's owner to [`BASE_OWNER`] wherever upstream calls
//!   `m_pSurface->SetOwner(this)` (the constructor, `Copy`, the copy constructor and
//!   `ReadFromDB`); the extended surface has none. Upstream reads that owner: the
//!   point solver's loose tolerance (`LocalPointSolve_1`: `GetZoneTol3d(GetOwner())`
//!   when there is one) and every `GetFace()` walk (zone and approximation tolerances of
//!   the base, its expanded boxes). The base, held by value, cannot walk up, so the
//!   offset hands down the face its own owner chain reaches ([`Surface::set_owner`]
//!   keeps it in step) and [`Surface::face`] of the base returns it. A non-owned base
//!   keeps its caller's owner, as upstream's shared base does. The `SetBaseSurface` setter, the
//!   unused copy constructor, `CreateMirrorSurface`, `GetMemoryUsed`, `WriteToDB`,
//!   `Draw`, `DrawUV` and `Dump` are not ported (unused upstream); `AssertValid` is
//!   ported with the other surface checks (`surface::surface::assert_valid`).
//! - **Context.** Every surface has a context here, so the clamp-instead-of-extend
//!   branch for `GetContext() == NULL` is never taken; `SetContext` has nothing to set.
//!   The constructor and every member that constructs an offset ([`OffsetSurface::copy`],
//!   [`OffsetSurface::split_at`],
//!   [`OffsetSurface::create_offset_surface`], [`OffsetSurface::read_from_db`]) take the
//!   kernel for the base's `GetSingularities`.
//! - **Extension cache.** Upstream's `const` evaluators (`EvaluatePoint`, `Evaluate`,
//!   `EvaluateSimple`, `EvaluateNormal` through the base body, and `STEPInversion` through
//!   `EvaluatePoint`) build an extended
//!   base surface when extension is allowed (only the fillet standard solver allows
//!   it) and the point lies outside the domain, and store it in `m_pExtendedSurface`
//!   through a `const` cast. The `&self` evaluators keep it too, in a pending slot (a
//!   `Cell`-like slot) that supersedes the stored extension until a `&mut self` method folds it
//!   in: later evaluations, `GetNaturalUVDomain` and `GetKnots` see it as upstream (a
//!   point solve on the offset that leaves the base domain sees the extended natural
//!   domain from then on). The `*_extending` (`&mut self`) evaluators store it at once.
//!   [`OffsetSurface::step_inversion_extending`] also stores the one an offset base's
//!   inversion makes (its `EvaluatePoint`), as upstream's base offset does.
//!   [`OffsetSurface::with_evaluator`] runs an inherited `SmSurface` body on the
//!   offset (as [`OffsetEval`]) and stores an extension its evaluations make; the
//!   bodies [`OffsetEval`] runs on a copy keep the copy's new extension. A copy
//!   (`Clone`, [`OffsetSurface::copy`]) takes the current extension.
//!   [`OffsetSurface::trim_with_domain`] uses the storing evaluator. The `SM_NO_PRE_EDIT`,
//!   `SM_NO_COPY` and `SM_NO_SPLIT` notifications are the object layer's.
//! - **Extension from the base.** `sm_ExtendSurface` always extends the base, never the
//!   current extension, on every side that can grow at once, by the base domain's size
//!   times the least power of two that reaches the point and never less than the current
//!   extension (`extend_from_base`, WR-458): one point gives one extension whatever was
//!   evaluated first. Upstream extends the surface in use by G1R to one domain size past
//!   the point. A cylinder, cone, sphere, torus or surface of revolution of a circle's arc
//!   continues as itself (`extend_as_itself`, WR-633), round its axis no further than
//!   closing the turn (WR-650), where upstream's G1R extension leaves the surface at once.
//! - **Evaluation output.** `Evaluate` / `EvaluateSimple` return `D[i][j]` (`i` times in
//!   `u`, `j` in `v`) built from upstream's flat array, whose untouched entries hold
//!   [`Vec3::UNDEF`] (the default `SmVector3d`). With `bOnlyUpperHalf` and different `u`
//!   and `v` orders upstream writes some derivatives into other entries' slots (kept)
//!   or past the end of the caller's array (undefined; [`SolidError::InvalidInput`]
//!   here). Never-assigned locals that upstream reads in those cases (`Cv`, `Nv`, ...)
//!   are [`Vec3::UNDEF`], as the default `SmVector3d`.
//! - **Third-derivative corrections.** `Cuuv` and `Cuvv` use coefficients `1` and `-1`
//!   for `Buuv x Buv` and `Buvv x Buv`, not upstream's `3.0`; `Duvv` and `Dvvv`
//!   add `Buvv` and `Bvvv`, not `Buuv` (WR-160, WR-161; PR #1914). These corrections
//!   are unconditional. The arithmetic for orders 0..2 and `Duuu` is unchanged;
//!   regression tests retain pre-fix bits at four samples.
//! - **Sides.** `EvaluatePlainOrSimple` evaluates the base from its default side for
//!   every offset distance but zero, whatever side it is asked for, as upstream: at a
//!   knot across which the base is only `C0` (and at the joint of an extended base) the
//!   offset answers with the derivatives of the span past the knot. Not upstream:
//!   [`OffsetSurface::evaluate_on_sides`] evaluates the base on the sides asked for; the
//!   curve drop uses it at a `C0` knot line of its surface
//!   (`intersect::surface_drop_lib::knot_lines`). `Evaluate` itself is left as upstream's:
//!   answering on the sides asked for everywhere moves the offsets that are evaluated on
//!   the joint of an extended base.
//! - **Other upstream bugs kept.** `WR-162` (the upper-half, unequal-order second-
//!   derivative slot write) is still unfixed. `SplitAt` with an extended
//!   surface splits the base surface a second time for the extended halves;
//!   `STEPInversion` retries on the extended surface with the tolerance not widened by
//!   the offset.
//! - **Recursion.** The pole step-off of `EvaluatePlainOrSimple` evaluates itself at
//!   the step-off points; its depth is bounded by [`MAX_STEPOFF_DEPTH`] (upstream
//!   fixtures reach depth 1). Construction and restoration bound nested surface
//!   wrappers to [`MAX_SURFACE_NESTING`] (32, versus at most 3 in fixtures), including
//!   STEP/bounded wrappers and extended bases, before any recursive geometry query.
//!   Database dispatch also enforces the reader's nesting limit.
//! - **Database.** `ReadFromDB` always makes a new surface (the fill-an-existing-object
//!   mode is not used by `SmSurface::ReadFromDB`). An ASCII flag the stream cannot
//!   extract (uninitialised upstream) reads as `0`.
//! - **`GetSingularities`.** The constructor and `ReadFromDB` call it through an
//!   `SmSurface` reference, so a base that is itself an offset runs the `SmSurface` body
//!   too: `SmOffsetSurface::GetSingularities()` (no arguments, returning the stored
//!   flags) hides the virtual rather than overriding it.
//! - **Normal past the domain.** Not upstream: where the base extends as itself, and at a
//!   clamped base pole where the #13610 limit applies, `EvaluateNormal` answers with the
//!   base's (or its extension's) normal instead of differentiating the offset.

use crate::math::det;
use core::f64::consts::PI;
use core::ptr;
use core::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use crate::curve::curve::Curve;
use crate::error::surface::SurfaceFailure;
use crate::error::{ignored, Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::attribute::ObjectKey;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::{Extent2d, SS_UMAX, SS_UMIN, SS_VMAX, SS_VMIN};
use crate::geom::extent3d::Extent3d;
use crate::geom::object::ObjectRef;
use crate::geom::polar_box::{PolarBox, PolarBoxState};
use crate::geom::pseudo_box::PseudoBox;
use crate::geom::tol::{are_same, is_zero};
use crate::geom::vector2d::{Point2, Vec2};
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::{min3, EFF_ZERO, EFF_ZERO_SQ, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_curve::KnotType;
use crate::nurbs::b_spline_surface::{
    BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData, LocationType, SurfParamType,
};
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::knots::{KnotVector, Side};
use crate::nurbs::math::{CPoint, NOW};
use crate::nurbs::srf_adv::p1::{eval_pt_derivs_unbounded, UnboundedExtension};
use crate::nurbs::srf_adv::p3::ExtendContinuity;
use crate::nurbs::srf_basic::{NetSide, Surface as NurbsSurface};
use crate::surface::surf_of_revolution::SurfOfRevolution;
use crate::surface::surface::p1::SurfaceBoxes;
use crate::surface::surface::p2::{
    check_geometry_nesting, is_kind_of as surface_is_kind_of, NestedGeometry, SurfaceEvaluate,
    B_SPLINE_SURFACE_TYPE, MAX_GEOMETRY_NESTING, OFFSET_SURFACE_TYPE,
};
use crate::surface::surface::p7::base_evaluate_normal;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::database_io::{DatabaseReader, DatabaseWriter, FileType, InputStream};
use crate::topology::geometry_write::write_surface_at;

const OP: &str = "surface::offset_surface::OffsetSurface";
const OP_NEW: &str = "surface::offset_surface::OffsetSurface::new";
const OP_EVAL: &str = "surface::offset_surface::OffsetSurface::evaluate";
const OP_POINT: &str = "surface::offset_surface::OffsetSurface::evaluate_point";
const OP_EXTEND: &str = "surface::offset_surface::extend_surface";
const OP_STEPOFF: &str = "surface::offset_surface::find_nonsingular_stepoff";
const OP_EDIT: &str = "surface::offset_surface::OffsetSurface::edit";
const OP_INV: &str = "surface::offset_surface::OffsetSurface::step_inversion";
const OP_READ: &str = "surface::offset_surface::OffsetSurface::read_from_db";

/// `SM_SS_UNKNOWN`: the surface's singularities are not yet tested (the constructor
/// then asks the base surface).
pub const SS_UNKNOWN: u32 = 16;

/// `MAX_DERIVS`: the highest total derivative order an offset evaluation computes.
pub const MAX_DERIVS: usize = 3;

/// The largest depth of the pole step-off recursion of `EvaluatePlainOrSimple` (each
/// level evaluates the offset at two step-off points); past it the evaluation fails
/// with [`SolidError::InvalidInput`]. Upstream fixtures reach depth 1.
pub const MAX_STEPOFF_DEPTH: usize = 32;

/// The sides `EvaluatePlainOrSimple` evaluates the base on for an offset distance other
/// than zero, whatever sides it is asked for (upstream's; see the module notes).
const DEFAULT_BASE_SIDES: [Side; 2] = [Side::Left, Side::Left];

/// The size of upstream's local derivative matrices (`(2*MAX_DERIVS+1)^2`).
const MAT_LEN: usize = (2 * MAX_DERIVS + 1) * (2 * MAX_DERIVS + 1);
/// The largest derivative array an evaluation within [`MAX_DERIVS`] fills: both orders at most
/// that with the upper half alone, their sum otherwise.
const OUT_LEN: usize = (MAX_DERIVS + 1) * (MAX_DERIVS + 1);

/// The implicit offset of a base surface by a signed distance along its unit normal
/// (`SmOffsetSurface`); a positive distance goes to the side of the natural normal.
///
/// When extension is allowed, points outside the base domain are evaluated on a
/// B-spline base extended to contain them (`m_pExtendedSurface`); otherwise they are
/// clamped to the domain.
#[derive(Debug)]
pub struct OffsetSurface {
    /// `m_dOffsetDistance`. Interior-mutable ([`F64Cell`]) so that a copy of a fillet solver's offset
    /// surface (the surface a fillet trace intersects) can follow the distance the
    /// solver sets on its own, as upstream's intersector and solver share one object
    /// ([`OffsetSurface::set_offset_distance`] takes `&self`).
    offset_distance: F64Cell,
    /// `m_bAllowExtension`.
    allow_extension: bool,
    /// `m_bOwnsSurface`.
    owns_surface: bool,
    /// `m_pSurface`: the base surface.
    surface: Box<Surface>,
    /// `m_pExtendedSurface`: the base extended for evaluation outside its domain.
    extended_surface: Option<Box<Surface>>,
    /// An extension a `&self` evaluator made: upstream stores it in `m_pExtendedSurface`
    /// at once through a `const` cast (`SmOffsetSurface.cpp:710-713`, `:1064-1068`), so
    /// it supersedes `extended_surface` until a `&mut self` method folds it in.
    pending_extension: PendingExtension,
    /// `m_bIsPeriodicOnU` (an `SmBoolean`: values read from a file are kept as read).
    is_periodic_on_u: i32,
    /// `m_bIsPeriodicOnV`.
    is_periodic_on_v: i32,
    /// `m_lSingularities`: `SS_NONE` or an or of `SS_UMIN`, `SS_VMIN`, `SS_UMAX`,
    /// `SS_VMAX`.
    singularities: u32,
}

/// A field-wise copy (the Rust `Clone`, also standing for the same object in a
/// temporary): [`Surface`]'s `Clone` resets an owner, so the base's owner state (owned
/// by this offset or kept from its caller) is copied explicitly.
impl Clone for OffsetSurface {
    fn clone(&self) -> Self {
        Self {
            offset_distance: F64Cell::new(self.offset_distance.get()),
            allow_extension: self.allow_extension,
            owns_surface: self.owns_surface,
            surface: Box::new(self.surface.clone_keeping_owner()),
            extended_surface: self
                .with_current_extension(|e| e.map(|e| Box::new(e.clone_keeping_owner()))),
            pending_extension: PendingExtension::default(),
            is_periodic_on_u: self.is_periodic_on_u,
            is_periodic_on_v: self.is_periodic_on_v,
            singularities: self.singularities,
        }
    }
}

/// An `f64` with `Cell`'s `get`/`set` through `&self`, stored as its bits in an
/// [`AtomicU64`] (relaxed) so that the surface stays `Sync`: a B-rep's edge arenas,
/// which hold surfaces through their curves, are shared between a B-rep and its
/// classification snapshot through an `Arc`, and the B-rep must stay `Send`. The bits
/// round-trip exactly.
#[derive(Debug)]
struct F64Cell(AtomicU64);

impl F64Cell {
    fn new(v: f64) -> Self {
        Self(AtomicU64::new(v.to_bits()))
    }

    fn get(&self) -> f64 {
        f64::from_bits(self.0.load(Ordering::Relaxed))
    }

    fn set(&self, v: f64) {
        self.0.store(v.to_bits(), Ordering::Relaxed);
    }
}

/// The extension an [`OffsetSurface`]'s `&self` evaluators made (upstream's `const`
/// evaluators write `m_pExtendedSurface`). A `Cell`-like slot (`take`/`set` through
/// `&self`) over a [`Mutex`] so that the surface stays `Sync` (see [`F64Cell`]); no lock
/// is held while geometry runs, and a poisoned lock is recovered (its value is a whole
/// `Option` either way).
#[derive(Default)]
struct PendingExtension(Mutex<Option<Box<Surface>>>);

impl PendingExtension {
    fn take(&self) -> Option<Box<Surface>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    fn set(&self, e: Option<Box<Surface>>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = e;
    }

    fn get_mut(&mut self) -> &mut Option<Box<Surface>> {
        self.0.get_mut().unwrap_or_else(PoisonError::into_inner)
    }
}

impl core::fmt::Debug for PendingExtension {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let e = self.take();
        let r = f.debug_tuple("PendingExtension").field(&e).finish();
        self.set(e);
        r
    }
}

/// The owner an owning offset gives its base (`m_pSurface->SetOwner(this)`): an
/// `SmOffsetSurface`. Rust objects have no address identity; every owning offset uses
/// this key (only the type and the face reached through it are read upstream).
pub const BASE_OWNER: ObjectRef = ObjectRef {
    type_code: OFFSET_SURFACE_TYPE,
    key: ObjectKey(0),
};

impl From<OffsetSurface> for Surface {
    fn from(s: OffsetSurface) -> Self {
        Self::new(SurfaceKind::OffsetSurface(s))
    }
}

/// The extended base surface during one evaluation: the stored `m_pExtendedSurface`
/// until an evaluation through `&self` made a new one (`made`, the pending extension).
struct Extension<'a> {
    stored: Option<&'a Surface>,
    made: Option<Box<Surface>>,
}

impl Extension<'_> {
    /// `m_pExtendedSurface` as the evaluation sees it now.
    fn current(&self) -> Option<&Surface> {
        self.made.as_deref().or(self.stored)
    }
}

/// `SmBoolean` from `bool`.
const fn sm_bool(b: bool) -> i32 {
    if b {
        1
    } else {
        0
    }
}

/// `D[i][j]` of an evaluation matrix.
fn at<R: AsRef<[Vec3]>>(m: &[R], i: usize, j: usize) -> Result<Vec3> {
    m.get(i)
        .and_then(|r| r.as_ref().get(j))
        .copied()
        .ok_or_else(|| SolidError::invalid_input(OP_EVAL, "evaluation matrix too small"))
}

/// The rows of a base's derivatives: every order its evaluation gives.
const BASE_ROWS: usize = crate::nurbs::math::MAX_DERIVATIVE + 1;

/// A base's derivatives `D[i][j]`, `i + j <= order` ([`simple_upper`]), the rest zero.
type BaseRows = [[Vec3; BASE_ROWS]; BASE_ROWS];

/// The upper half of [`Surface::evaluate_simple`] to the total order `order`, bit for bit
/// (`base_rows_are_the_general_evaluations_bit_for_bit`). A plane, and a surface evaluated from
/// its net up to the order 3, need no heap allocation; any failure there is left to that
/// evaluation to report.
fn simple_upper(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    order: usize,
    [u_side, v_side]: [Side; 2],
) -> Result<BaseRows> {
    let mut rows = [[Vec3::ZERO; BASE_ROWS]; BASE_ROWS];
    if (1..=3).contains(&order) && surface.check_evaluation_copy_depth(0).is_ok() {
        let base = match surface.kind() {
            SurfaceKind::Plane(s) => {
                let [point, du, dv] = s.first_partials(uv);
                rows[0][0] = point;
                rows[1][0] = du;
                rows[0][1] = dv;
                return Ok(rows);
            }
            SurfaceKind::BSpline(s) => Some(s),
            SurfaceKind::BallPatch(s) => Some(s.net()),
            SurfaceKind::Cone(_)
            | SurfaceKind::SurfOfRevolution(_)
            | SurfaceKind::SurfOfExtrusion(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_) => surface.analytic_base_with_nurb(k).ok(),
            _ => None,
        };
        let net = base
            .filter(|s| s.form() != BSplineSurfaceForm::Polynomial)
            .and_then(|s| Some((s.natural_uv_domain(), s.gw_nurb()?)));
        if let Some((domain, net)) = net {
            // (clamped as `BSplineSurface::evaluate_simple` clamps it)
            let on = if domain.contains_point(uv, 0.0) {
                uv
            } else {
                domain.clamp_point(uv)
            };
            let mut d = [[Vec3::ZERO; 4]; 4];
            if net
                .derivs_upper_into(on.x, on.y, u_side, v_side, order, &mut d)
                .is_ok()
            {
                for (row, from) in rows.iter_mut().zip(&d) {
                    for (slot, value) in row.iter_mut().zip(from) {
                        *slot = *value;
                    }
                }
                return Ok(rows);
            }
        }
    }
    let flags = EvaluateFlags {
        u_side,
        v_side,
        only_upper_half: true,
        non_zero_tangents: false,
    };
    let m = surface.evaluate_simple(k, uv, order, order, flags)?;
    for (i, row) in rows.iter_mut().enumerate().take(order + 1) {
        for (j, slot) in row.iter_mut().enumerate().take(order + 1 - i) {
            *slot = at(&m, i, j)?;
        }
    }
    Ok(rows)
}

/// `aDerivatives[idx] = v`; past the end of the caller's array is undefined upstream.
fn put(out: &mut [Vec3], idx: usize, v: Vec3) -> Result<()> {
    let slot = out.get_mut(idx).ok_or_else(|| {
        SolidError::invalid_input(
            OP_EVAL,
            "upstream writes past the end of the derivative array (bOnlyUpperHalf with unequal u and v orders)",
        )
    })?;
    *slot = v;
    Ok(())
}

/// `aDerivatives[idx]`.
fn get(out: &[Vec3], idx: usize) -> Result<Vec3> {
    out.get(idx).copied().ok_or_else(|| {
        SolidError::invalid_input(
            OP_EVAL,
            "upstream reads past the end of the derivative array",
        )
    })
}

/// A side of a clamped net whose control points are one point ([`collapsed_sides_near`]).
#[derive(Clone, Copy)]
struct CollapsedSide {
    side: NetSide,
    /// The point.
    pole: Point3,
    /// The sign of the parameter's direction from the side into the domain.
    inward: f64,
    /// The parameter's distance from the side.
    gap: f64,
    /// Whether the parameter is on the side, to `10 * EFF_ZERO * (1 + span)`, where the
    /// limits below apply.
    on: bool,
}

/// The collapsed sides of `surface` within `EFF_ZERO_SQRT` of the domain of `uv`, the one
/// across `u` then the one across `v`. A side counts where its control points are one point
/// ([`crate::nurbs::srf_basic::Surface::clamped_collapsed_side`], with no allowance of its own:
/// in a narrow knot span a side however short has regular tangents).
fn collapsed_sides_near(surface: &Surface, uv: Point2) -> [Option<CollapsedSide>; 2] {
    let SurfaceKind::BSpline(s) = surface.kind() else {
        return [None; 2];
    };
    let Some(net) = s.gw_nurb() else {
        return [None; 2];
    };
    let near = |t: f64, knots: &[f64], [min, max]: [NetSide; 2]| {
        let (&lo, &hi) = (knots.first()?, knots.last()?);
        [(min, (t - lo).abs(), 1.0), (max, (t - hi).abs(), -1.0)]
            .into_iter()
            .filter(|&(_, gap, _)| gap <= EFF_ZERO_SQRT * (hi - lo))
            .find_map(|(side, gap, inward)| {
                Some(CollapsedSide {
                    side,
                    pole: net.clamped_collapsed_side(side, None, 0.0)?,
                    inward,
                    gap,
                    on: gap <= 10.0 * EFF_ZERO * (1.0 + (hi - lo)),
                })
            })
    };
    [
        near(uv.x, net.u_knots(), [NetSide::UMin, NetSide::UMax]),
        near(uv.y, net.v_knots(), [NetSide::VMin, NetSide::VMax]),
    ]
}

/// The piece of `surface` over the knot span of `uv` moved by `-side.pole`, the control points
/// of the collapsed `side` exactly 0: the control points and knots the evaluation at `uv` reads,
/// so its derivatives there are those of the whole surface moved, bit for bit.
fn about_pole(
    surface: &Surface,
    uv: Point2,
    [u_side, v_side]: [Side; 2],
    side: CollapsedSide,
) -> Result<Option<Surface>> {
    let SurfaceKind::BSpline(s) = surface.kind() else {
        return Ok(None);
    };
    let Some(net) = s.gw_nurb() else {
        return Ok(None);
    };
    let (last, (p, q)) = (net.indices(), net.degrees());
    let outside = || SolidError::invalid_input(OP_EVAL, "knot span outside the control net");
    // the first control point of the span of `t`, and the knots of the span's basis
    let span = |knots: &[f64], degree: usize, t: f64, from: Side| -> Result<(usize, Vec<f64>)> {
        let first = KnotVector::from_slice(knots)?
            .find_span(degree, t, from)?
            .checked_sub(degree)
            .ok_or_else(outside)?;
        let own = knots.get(first..first + 2 * degree + 2);
        Ok((first, own.ok_or_else(outside)?.to_vec()))
    };
    let (first_u, u_knots) = span(net.u_knots(), p, uv.x, u_side)?;
    let (first_v, v_knots) = span(net.v_knots(), q, uv.y, v_side)?;
    let mut rows = Vec::new();
    for i in first_u..=first_u + p {
        let row = net.row(i)?.get(first_v..=first_v + q);
        let moved = (first_v..).zip(row.ok_or_else(outside)?).map(|(j, c)| {
            let on_side = match side.side {
                NetSide::UMin => i == 0,
                NetSide::UMax => i == last.n,
                NetSide::VMin => j == 0,
                NetSide::VMax => j == last.m,
            };
            if on_side {
                return CPoint::new(0.0, 0.0, 0.0, c.w);
            }
            let w = if c.w == NOW { 1.0 } else { c.w };
            CPoint::new(
                c.x - w * side.pole.x,
                c.y - w * side.pole.y,
                c.z - w * side.pole.z,
                c.w,
            )
        });
        rows.push(moved.collect());
    }
    let piece = NurbsSurface::new(rows, p, q, u_knots, v_knots)?;
    // (borrowed: the knots are the surface's, already fixed up)
    Ok(Some(BSplineSurface::from_nurb(piece, true).into()))
}

/// The base's derivatives at `uv`: [`Surface::evaluate_simple`] up to the total order `order`,
/// near a collapsed side ([`collapsed_sides_near`]) that of the surface about its pole.
///
/// Along a side `u = u0` that is one point the derivatives `S^(0,j)` are 0, and beside it
/// `(u - u0) S^(1,j)`. The evaluator's sum over the control points adds their rounding, about
/// `eps |P| / h^j` in a knot span `h` wide. In the span of 1e-5 a face's extension adds beside
/// its own domain that is 1e-10 for the first derivative and 1e-5 for the second: on the side
/// and to some 1e-10 beside it the tangent is the rounding's, and the normal any direction
/// across the other tangent. With the pole at the origin the side's control points are 0, and
/// the rounding is in proportion to `u - u0` as the derivatives are.
fn base_derivatives(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    order: usize,
    sides: [Side; 2],
) -> Result<BaseRows> {
    let about = match collapsed_sides_near(surface, uv) {
        [Some(side), None] | [None, Some(side)] => {
            about_pole(surface, uv, sides, side)?.map(|about| (about, side.pole))
        }
        _ => None,
    };
    let Some((about, pole)) = about else {
        return simple_upper(k, surface, uv, order, sides);
    };
    let mut m = simple_upper(k, &about, uv, order, sides)?;
    m[0][0] += pole;
    Ok(m)
}

/// The base's point and tangents at `uv` for its normal
/// ([`Surface::evaluate_1st_derivatives`]), near a collapsed side those of
/// [`base_derivatives`]. Beside the side the tangent along it is short but exact, and is scaled
/// up by the distance from the side: its direction is all the normal needs. On the side it is 0:
/// it is taken in the direction it has just inside the domain, that of the mixed derivative, so
/// the normal is the limit's.
fn base_tangents(k: &Kernel, surface: &Surface, uv: Point2) -> Result<(Point3, Vec3, Vec3)> {
    let (side, across_u) = match collapsed_sides_near(surface, uv) {
        [Some(side), None] => (side, true),
        [None, Some(side)] => (side, false),
        _ => return surface.evaluate_1st_derivatives(k, uv, true, true),
    };
    let order = if side.on { 2 } else { 1 };
    let m = base_derivatives(k, surface, uv, order, DEFAULT_BASE_SIDES)?;
    let (point, mut du, mut dv) = (at(&m, 0, 0)?, at(&m, 1, 0)?, at(&m, 0, 1)?);
    let along = if across_u { &mut dv } else { &mut du };
    *along = if side.gap > 0.0 && *along != Vec3::ZERO {
        *along / side.gap
    } else {
        side.inward * at(&m, 1, 1)?
    };
    if du.cross(dv) == Vec3::ZERO {
        // no normal from inside either (the surface is one point): the surface's own answer
        return surface.evaluate_1st_derivatives(k, uv, true, true);
    }
    Ok((point, du, dv))
}

/// The simple evaluation of an offset at a point of a collapsed boundary of its base (a
/// pole), as the limit from inside the domain (#13610).
///
/// Along a collapsed boundary `u = u0` the base's `Bv` vanishes, so the normal's numerator
/// `N = Bu x Bv` vanishes on the whole line and `N = (u - u0) G` with
/// `G^(i,j) = N^(i+1,j) / (i + 1)` there (Taylor in `u`; for a collapsed `v = v0` the roles
/// swap). Inside the domain the unit normal is `sign * G / |G|` (`sign` is -1 at the upper
/// end, where `u - u0 < 0`), which has a limit at the boundary: `G` in place of `N` in
/// every formula of the regular path. `N`'s derivatives are those of the product
/// (Leibniz), from the base's derivatives up to the order `hod + 2`.
///
/// Returns `false`, writing nothing, and the existing path runs: where the base cannot give
/// the order `hod + 2`; where `|Bu x Bv|` is not negligible against `G` over the inward
/// `span` (the point is regular and keeps the normal of its actual tangents); where
/// `|G| < tol` (no limit normal), as main's limit declines; and where `uv` is `gap` off the
/// boundary and the limit's normal would move the offset point by more than `tol`.
#[allow(clippy::too_many_arguments)]
fn collapsed_boundary_limit(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    hod: usize,
    [hu, hv]: [usize; 2],
    [base_u_side, base_v_side]: [Side; 2],
    only_upper_half: bool,
    (across_u, sign): (bool, f64),
    span: f64,
    gap: f64,
    tol: f64,
    offset_distance: f64,
    out: &mut [Vec3],
) -> Result<bool> {
    const BINOMIAL: [[f64; 4]; 4] = [
        [1.0, 0.0, 0.0, 0.0],
        [1.0, 1.0, 0.0, 0.0],
        [1.0, 2.0, 1.0, 0.0],
        [1.0, 3.0, 3.0, 1.0],
    ];
    let defect = |why: &'static str| -> SolidError {
        Failure::new(OP_EVAL, SurfaceFailure::Defect { why }).into_error()
    };
    // off the boundary, the check below needs the normal's derivative across it (order 3)
    let order = if gap > 0.0 { (hod + 2).max(3) } else { hod + 2 };
    let m = match base_derivatives(k, surface, uv, order, [base_u_side, base_v_side]) {
        Ok(m) => m,
        Err(e)
            if matches!(
                e.surface_failure(),
                Some(SurfaceFailure::DerivativeOrderTooHigh { .. })
            ) || (order > 3 && e.kind() == crate::error::ErrorKind::InvalidInput) =>
        {
            // SrfInVolume, also under CurveBounded or Step, reports its order cap 3 as
            // invalid input; each order up to 3 already succeeded at this point
            return Ok(false);
        }
        Err(e) => return Err(e),
    };
    let d = |i: usize, j: usize| at(&m, i, j);
    let binomial = |n: usize, r: usize| -> Result<f64> {
        BINOMIAL
            .get(n)
            .and_then(|row| row.get(r))
            .copied()
            .ok_or_else(|| defect("a binomial past order 3, though hod + 2 <= MAX_DERIVATIVE"))
    };
    // N^(i,j) of N = Bu x Bv
    let numerator = |i: usize, j: usize| -> Result<Vec3> {
        let mut sum = Vec3::new(0.0, 0.0, 0.0);
        for a in 0..=i {
            for b in 0..=j {
                let term = d(1 + a, b)?.cross(d(i - a, 1 + j - b)?);
                sum += (binomial(i, a)? * binomial(j, b)?) * term;
            }
        }
        Ok(sum)
    };
    // G^(i,j), oriented as the normal inside the domain
    let g = |i: usize, j: usize| -> Result<Vec3> {
        let (ni, nj, over) = if across_u {
            (i + 1, j, i + 1)
        } else {
            (i, j + 1, j + 1)
        };
        let over = match over {
            1 => 1.0,
            2 => 2.0,
            3 => 3.0,
            _ => return Err(defect("a limit derivative past order 2 was asked for")),
        };
        Ok((sign / over) * numerator(ni, nj)?)
    };

    let cond_uv = (only_upper_half && hod >= 2) || (!only_upper_half && hu >= 1 && hv >= 1);

    let c = g(0, 0)?;
    let m_len = c.length();
    if d(1, 0)?.cross(d(0, 1)?).length() > 10.0 * EFF_ZERO * m_len * (1.0 + span) {
        return Ok(false);
    }
    if m_len < tol {
        // No limit normal either (a higher-order degenerate pole): the existing path runs.
        return Ok(false);
    }
    let n = c / m_len;
    if gap > 0.0 {
        // Beside the boundary the limit's normal is off by about its derivative across the
        // boundary times `gap`. Next to a steep pole that moves the offset point off the
        // surface: the existing path runs there.
        let turn = if across_u { g(1, 0)? } else { g(0, 1)? };
        let error = offset_distance.abs() * ((turn - n.dot(turn) * n) / m_len).length() * gap;
        if error.is_nan() || error > tol {
            return Ok(false);
        }
    }
    put(out, 0, d(0, 0)? + offset_distance * n)?;

    let zero = Vec3::new(0.0, 0.0, 0.0);
    let (mut cu, mut cv) = (zero, zero);
    let (mut mu, mut mv) = (0.0, 0.0);
    let (mut nu, mut nv, mut nuu, mut nuv, mut nvv) = (zero, zero, zero, zero, zero);
    if hod >= 1 {
        cu = g(1, 0)?;
        mu = n.dot(cu);
        nu = (cu - mu * n) / m_len;
        cv = g(0, 1)?;
        mv = n.dot(cv);
        nv = (cv - mv * n) / m_len;
    }
    if hu >= 1 {
        put(out, hv + 1, d(1, 0)? + offset_distance * nu)?;
    }
    if hv >= 1 {
        put(out, 1, d(0, 1)? + offset_distance * nv)?;
    }
    if hod >= 2 {
        let cuu = g(2, 0)?;
        let muu = (cu.dot(cu) + c.dot(cuu) - mu * mu) / m_len;
        nuu = (cuu - 2.0 * mu * nu - muu * n) / m_len;
        let cuv = g(1, 1)?;
        let muv = (cu.dot(cv) + c.dot(cuv) - mu * mv) / m_len;
        nuv = (cuv - mu * nv - mv * nu - muv * n) / m_len;
        let cvv = g(0, 2)?;
        let mvv = (cv.dot(cv) + c.dot(cvv) - mv * mv) / m_len;
        nvv = (cvv - 2.0 * mv * nv - mvv * n) / m_len;
    }
    if hu >= 2 {
        put(out, 2 * (hv + 1), d(2, 0)? + offset_distance * nuu)?;
    }
    if cond_uv {
        put(out, hv + 2, d(1, 1)? + offset_distance * nuv)?;
    }
    if hv >= 2 {
        put(out, 2, d(0, 2)? + offset_distance * nvv)?;
    }
    Ok(true)
}

/// The gate of [`collapsed_boundary_limit`] (#13610): `uv` on a boundary of `domain` that
/// the base's own record verifies as collapsed, with the base's derivatives `d` (up to
/// order `hod + 1`) showing it a pole. Returns whether the limit was taken and written
/// to `out`; `false` where the existing path runs.
#[allow(clippy::too_many_arguments)]
fn collapsed_pole_limit(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    uv: Point2,
    hod: usize,
    [hu, hv]: [usize; 2],
    base_sides: [Side; 2],
    only_upper_half: bool,
    d: &dyn Fn(usize, usize) -> Result<Vec3>,
    tol: f64,
    offset_distance: f64,
    out: &mut [Vec3],
) -> Result<bool> {
    let mut on = 0;
    if domain.x_length() > 0.0 {
        let u_tol = 10.0 * EFF_ZERO * (1.0 + domain.x_length());
        on |= domain.point_boundaries(uv, u_tol) & (SS_UMIN | SS_UMAX);
    }
    if domain.y_length() > 0.0 {
        let v_tol = 10.0 * EFF_ZERO * (1.0 + domain.y_length());
        on |= domain.point_boundaries(uv, v_tol) & (SS_VMIN | SS_VMAX);
    }
    if on == 0
        || hod + 2 > crate::nurbs::math::MAX_DERIVATIVE
        || d(1, 0)?.cross(d(0, 1)?).length() >= tol
    {
        return Ok(false);
    }
    let mut constant_along_v = true;
    let mut constant_along_u = true;
    for order in 1..=hod + 1 {
        constant_along_v &= d(0, order)?.length() < tol;
        constant_along_u &= d(order, 0)?.length() < tol;
    }
    let u_side = match on & (SS_UMIN | SS_UMAX) {
        SS_UMIN if constant_along_v => Some((SS_UMIN, 1.0)),
        SS_UMAX if constant_along_v => Some((SS_UMAX, -1.0)),
        _ => None,
    };
    let v_side = match on & (SS_VMIN | SS_VMAX) {
        SS_VMIN if constant_along_u => Some((SS_VMIN, 1.0)),
        SS_VMAX if constant_along_u => Some((SS_VMAX, -1.0)),
        _ => None,
    };
    let across = match (u_side, v_side) {
        (Some((bit, sign)), None) => Some((bit, (true, sign))),
        (None, Some((bit, sign))) => Some((bit, (false, sign))),
        _ => None,
    };
    // (#28776) and, where the base reads a net, the net proves that side one point
    // ([`net_collapses`]): a short boundary that does not collapse is recorded as collapsed
    // too, and keeps the normal of its actual tangents
    let side_of = |bit| {
        use crate::offset::construction::sheets::PoleSide;
        match bit {
            SS_UMIN => PoleSide::U0,
            SS_UMAX => PoleSide::U1,
            SS_VMIN => PoleSide::V0,
            _ => PoleSide::V1,
        }
    };
    let across = match across {
        Some((bit, across))
            if ignored(base_singularities(k, surface))?.is_some_and(|s| s & bit != 0)
                && net_collapses(k, surface, domain, side_of(bit))? != Some(false) =>
        {
            Some(across)
        }
        _ => None,
    };
    let Some(across) = across else {
        return Ok(false);
    };
    let (span, inward) = if across.0 {
        (domain.x_length(), uv.x)
    } else {
        (domain.y_length(), uv.y)
    };
    let side = match (across.0, across.1 > 0.0) {
        (true, true) => domain.u_min(),
        (true, false) => domain.u_max(),
        (false, true) => domain.v_min(),
        (false, false) => domain.v_max(),
    };
    collapsed_boundary_limit(
        k,
        surface,
        uv,
        hod,
        [hu, hv],
        base_sides,
        only_upper_half,
        across,
        span,
        (inward - side).abs(),
        tol,
        offset_distance,
        out,
    )
}

/// `lHighestOffsetDeriv`: the highest total order an evaluation asks for (`None` on
/// overflow, which upstream wraps).
fn highest_offset_deriv(hu: usize, hv: usize, only_upper_half: bool) -> Option<usize> {
    if only_upper_half {
        Some(if hu > hv { hu } else { hv })
    } else {
        hu.checked_add(hv)
    }
}

/// `SM_CAST_PTR(SmBSplineSurface, surface)`: the B-spline kinds (planes, surfaces of
/// revolution, cones, spheres and tori are `SmBSplineSurface`s).
fn is_b_spline_kind(surface: &Surface) -> bool {
    matches!(
        surface.kind(),
        SurfaceKind::BSpline(_)
            | SurfaceKind::Plane(_)
            | SurfaceKind::SurfOfRevolution(_)
            | SurfaceKind::SurfOfExtrusion(_)
            | SurfaceKind::Cone(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_)
            | SurfaceKind::ProceduralBlend(_)
            | SurfaceKind::BallPatch(_)
    )
}

/// `rSurface.GetSingularities()` of a base surface through `SmSurface&`: the virtual
/// with default arguments, whose only body is `SmSurface`'s (also for an offset base;
/// see the module deviations).
fn base_singularities(k: &Kernel, surface: &Surface) -> Result<u32> {
    Ok(surface.get_singularities(k, false, false)?.singular)
}

impl OffsetSurface {
    /// `GetTypeString()`.
    pub const TYPE_STRING: &'static str = "SmOffsetSurface_TYPE";
    /// `GetClassString()`.
    pub const CLASS_STRING: &'static str = "SmOffsetSurface";

    /// The offset of `surface` by `offset_distance` (`SmOffsetSurface(dOffsetDistance,
    /// rSurface, bOwnsSurface, lSingularities)`; upstream defaults `FALSE` and
    /// [`SS_UNKNOWN`]). The periodicity flags and singularities are copied from an
    /// offset base; otherwise the flags are the base's `IsPeriodic` over its natural
    /// domain and the singularities are `singularities`, or the base's
    /// `GetSingularities` for [`SS_UNKNOWN`].
    ///
    /// When constructing an offset of an offset surface, `offset_distance` is measured
    /// from the original surface (evaluation adds the two distances).
    ///
    /// # Errors
    ///
    /// `InvalidInput` above [`MAX_SURFACE_NESTING`] nested surface wrappers;
    /// those of [`Surface::is_periodic`] and, for [`SS_UNKNOWN`], of
    /// [`Surface::get_singularities`].
    pub fn new(
        k: &Kernel,
        offset_distance: f64,
        surface: Surface,
        owns_surface: bool,
        singularities: u32,
    ) -> Result<Self> {
        check_surface_nesting(&surface, 1, OP_NEW)?;
        let (is_periodic_on_u, is_periodic_on_v, singularities) =
            if let SurfaceKind::OffsetSurface(off) = surface.kind() {
                (
                    off.is_periodic_on_u,
                    off.is_periodic_on_v,
                    off.singularities,
                )
            } else {
                let domain = surface.natural_uv_domain_with_nurb(k)?;
                let u = sm_bool(surface.is_periodic(k, &domain, SurfParamType::U)?);
                let v = sm_bool(surface.is_periodic(k, &domain, SurfParamType::V)?);
                let s = if singularities == SS_UNKNOWN {
                    base_singularities(k, &surface)?
                } else {
                    singularities
                };
                (u, v, s)
            };
        let mut off = Self {
            offset_distance: F64Cell::new(offset_distance),
            allow_extension: false,
            owns_surface,
            surface: Box::new(surface),
            extended_surface: None,
            pending_extension: PendingExtension::default(),
            is_periodic_on_u,
            is_periodic_on_v,
            singularities,
        };
        // if( m_bOwnsSurface == TRUE) { m_pSurface->SetOwner(this) ; } (a new offset has
        // no owner, so its base reaches no face yet)
        if off.owns_surface {
            off.surface.set_surface_owner(BASE_OWNER, None);
        }
        Ok(off)
    }

    /// The base surface when this offset owns it (whose owner it then is).
    pub(crate) fn owned_base_mut(&mut self) -> Option<&mut Surface> {
        if self.owns_surface {
            Some(&mut self.surface)
        } else {
            None
        }
    }

    // ---- type queries -------------------------------------------------------------------

    /// `GetType()`.
    #[must_use]
    pub const fn type_code(&self) -> i64 {
        OFFSET_SURFACE_TYPE
    }

    /// `GetTypeString()`.
    #[must_use]
    pub const fn type_string(&self) -> &'static str {
        Self::TYPE_STRING
    }

    /// `GetClassString()`.
    #[must_use]
    pub const fn class_string(&self) -> &'static str {
        Self::CLASS_STRING
    }

    /// `IsKindOf`: `SmOffsetSurface_TYPE` or a base type of `SmSurface`.
    #[must_use]
    pub const fn is_kind_of(t: i64) -> bool {
        t == OFFSET_SURFACE_TYPE || surface_is_kind_of(t)
    }

    // ---- members ------------------------------------------------------------------------

    /// `GetOffsetDistance`.
    #[must_use]
    pub fn offset_distance(&self) -> f64 {
        self.offset_distance.get()
    }

    /// `SetOffsetDistance`.
    pub fn set_offset_distance(&self, offset_distance: f64) {
        self.offset_distance.set(offset_distance);
    }

    /// `m_bAllowExtension`.
    #[must_use]
    pub const fn allow_extension(&self) -> bool {
        self.allow_extension
    }

    /// `SetAllowExtension`.
    pub fn set_allow_extension(&mut self, allow_extension: bool) {
        self.allow_extension = allow_extension;
    }

    /// `m_bOwnsSurface`.
    #[must_use]
    pub const fn owns_surface(&self) -> bool {
        self.owns_surface
    }

    /// `GetBaseSurface`.
    #[must_use]
    pub fn base_surface(&self) -> &Surface {
        &self.surface
    }

    /// The base surface, mutably: for a caller's temporary change of the shared base's
    /// state (`SmTemporaryChangeValue` on its `GetOutOfBoundsEnabled()`), which that
    /// caller restores.
    pub fn base_surface_mut(&mut self) -> &mut Surface {
        &mut self.surface
    }

    /// The stored `m_pExtendedSurface` only. **Not `GetExtendedBaseSurface`:** an
    /// extension a `&self` evaluator made since the last `&mut self` call (a plain
    /// B-spline surface, pending) is not included; use
    /// [`OffsetSurface::with_extended_base_surface`] for upstream's value. (The two
    /// nesting walks over it are unaffected: a pending extension is a leaf at the depth
    /// of the base surface they always visit.)
    #[must_use]
    pub fn extended_base_surface(&self) -> Option<&Surface> {
        self.extended_surface.as_deref()
    }

    /// `GetExtendedBaseSurface`: runs `f` on the surface upstream's
    /// `m_pExtendedSurface` holds now (the pending extension, else the stored one).
    /// `f` must not evaluate this offset (it would not see the pending extension).
    pub fn with_extended_base_surface<T>(&self, f: impl FnOnce(Option<&Surface>) -> T) -> T {
        self.with_current_extension(f)
    }

    /// Not upstream (SolidCraft #19679): the point at which [`OffsetSurface::evaluate_point`]
    /// reads its base (or the extension in its place) for `uv`: `uv` wrapped across a
    /// periodic seam, clamped to a singular side or to the domain, as that evaluation picks
    /// it. The offset point's foot is there: past a periodic seam, the base read at `uv`
    /// itself clamps to the seam where the offset wraps `uv` across it.
    ///
    /// # Errors
    ///
    /// Those of [`OffsetSurface::evaluate_point`]'s choice of surface (an offset nested
    /// twice, a base that must be extended and is no B-spline, the extension).
    pub fn evaluated_uv(&self, k: &Kernel, uv: Point2) -> Result<Point2> {
        self.with_extension(|ext| {
            let (base, _) = self.nested_base(OP_POINT)?;
            let (_use_ext, uv, _domain) = self.select_surface(k, ext, base, uv)?;
            Ok(uv)
        })
    }

    /// Runs `f` on the surface upstream's `m_pExtendedSurface` holds now: the pending
    /// extension, else the stored one.
    fn with_current_extension<T>(&self, f: impl FnOnce(Option<&Surface>) -> T) -> T {
        let pending = self.pending_extension.take();
        let r = f(pending.as_deref().or(self.extended_surface.as_deref()));
        self.pending_extension.set(pending);
        r
    }

    /// Runs an evaluation body with the current extension; an extension it makes
    /// becomes the pending one (upstream stores it at once, through a `const` cast).
    ///
    /// Invariant: the pending extension is taken out of its slot while `f` runs, so
    /// `f` must not call a `&self` method of this same offset (it would see only the
    /// stored extension, and an extension it made would be overwritten when this one is
    /// put back). Today's bodies (`point_with`, `evaluate_with`, `step_inversion_with`)
    /// only evaluate the base or the extension objects.
    fn with_extension<T>(&self, f: impl FnOnce(&mut Extension<'_>) -> T) -> T {
        let mut ext = Extension {
            stored: self.extended_surface.as_deref(),
            made: self.pending_extension.take(),
        };
        let r = f(&mut ext);
        self.pending_extension.set(ext.made);
        r
    }

    /// Stores a pending extension in `m_pExtendedSurface`.
    fn fold_pending_extension(&mut self) {
        if let Some(m) = self.pending_extension.get_mut().take() {
            self.extended_surface = Some(m);
        }
    }

    /// Takes the current extension (pending, else stored) of `other`, another copy of
    /// the same upstream object, when it covers a different domain than this one's
    /// current extension (`other` having none leaves this one's): the copies stand for
    /// one `SmOffsetSurface`, whose `m_pExtendedSurface` the last extension made sets.
    /// The extension is copied into the pending slot.
    pub fn follow_extension_of(&self, other: &Self) {
        // (kernel-free; an extension is made from the offset's NURB, never lazy)
        let theirs = other.with_current_extension(|e| e.map(Surface::natural_uv_domain_if_built));
        if theirs.is_none() {
            return;
        }
        // (kernel-free: a lazy analytic answers its NURB-less base's empty domain)
        let mine = self.with_current_extension(|e| e.map(Surface::natural_uv_domain_if_built));
        if theirs != mine {
            let copy =
                other.with_current_extension(|e| e.map(|e| Box::new(e.clone_keeping_owner())));
            self.pending_extension.set(copy);
        }
    }

    /// Takes over an extension `other` (a copy of this offset that ran an inherited
    /// `SmSurface` body) made since it was copied: upstream runs that body on this
    /// object, whose `m_pExtendedSurface` it sets.
    pub fn keep_extension_made_by(&self, other: &Self) {
        if let Some(m) = other.pending_extension.take() {
            self.pending_extension.set(Some(m));
        }
    }

    /// Takes over the current extension of `other`, a copy of this offset (a copy
    /// takes the current extension) that was evaluated in its place, pending or stored:
    /// upstream evaluates this object, whose `m_pExtendedSurface` then holds it.
    pub fn take_extension_of(&mut self, other: &Self) {
        let current =
            other.with_current_extension(|e| e.map(|e| Box::new(e.clone_keeping_owner())));
        *self.pending_extension.get_mut() = None;
        self.extended_surface = current;
    }

    /// `m_bIsPeriodicOnU` and `m_bIsPeriodicOnV` (`SmBoolean` values).
    #[must_use]
    pub const fn is_periodic(&self) -> [i32; 2] {
        [self.is_periodic_on_u, self.is_periodic_on_v]
    }

    /// `m_lSingularities` (`GetSingularities()` of the offset class).
    #[must_use]
    pub const fn singularities(&self) -> u32 {
        self.singularities
    }

    /// Not upstream (check-once): the content digest of what this offset reads besides its
    /// base: the distance, whether it may extend its base, its periodicity and singularities,
    /// and the extension it holds now (pending, else stored; an evaluation past the base's
    /// domain reads it), through `extension` ([`Surface`]'s content or evaluation digest). The
    /// caller writes the base. Whether it owns its base says who frees it, not what it is.
    pub(crate) fn content_head(
        &self,
        d: &mut crate::geom::content::Digest,
        extension: impl FnOnce(&Surface, &mut crate::geom::content::Digest) -> Option<()>,
    ) -> Option<()> {
        let Self {
            offset_distance,
            allow_extension,
            owns_surface: _,
            surface: _,
            extended_surface: _,
            pending_extension: _,
            is_periodic_on_u,
            is_periodic_on_v,
            singularities,
        } = self;
        d.tag(0x000F_F5E7);
        d.f64(offset_distance.get());
        d.bool(*allow_extension);
        d.hashed(is_periodic_on_u);
        d.hashed(is_periodic_on_v);
        d.hashed(singularities);
        self.with_current_extension(|e| {
            d.bool(e.is_some());
            e.map_or(Some(()), |e| extension(e, d))
        })
    }

    /// `GetMaxAnalyticDomain`: the base surface's.
    ///
    /// # Errors
    ///
    /// Those of the base surface's [`Surface::max_analytic_domain`].
    pub fn max_analytic_domain(&self, k: &Kernel) -> Result<Extent2d> {
        self.surface.max_analytic_domain(k)
    }

    /// `GetDegree`: always 3.
    #[must_use]
    pub const fn degree(&self) -> usize {
        3
    }

    /// `SetContext`: nothing to set (the kernel is passed to the calls that need it).
    pub const fn set_context(&mut self) {}

    /// `GetNaturalUVDomain`: the extended surface's domain when there is one, else the
    /// base surface's.
    #[must_use]
    pub fn natural_uv_domain(&self) -> Extent2d {
        self.with_current_extension(|e| domain_with(&self.surface, e))
    }

    /// [`OffsetSurface::natural_uv_domain`] as upstream's `GetNaturalUVDomain`, whose
    /// base and extended surfaces make a missing NURB (`GetOrCreateGwNurbPointer`): the
    /// domains are read with [`Surface::natural_uv_domain_with_nurb`], so a lazy
    /// analytic base answers the domain of the NURB it makes, not the NURB-less base's
    /// empty one.
    ///
    /// # Errors
    ///
    /// Those of [`Surface::natural_uv_domain_with_nurb`].
    pub fn natural_uv_domain_with_nurb(&self, k: &Kernel) -> Result<Extent2d> {
        self.with_current_extension(|e| match e {
            Some(e) => e.natural_uv_domain_with_nurb(k),
            None => self.surface.natural_uv_domain_with_nurb(k),
        })
    }

    /// `GetKnots`: those of the extended surface when there is one, else those of the
    /// base surface.
    ///
    /// # Errors
    ///
    /// Those of [`Surface::knots`].
    pub fn knots(
        &self,
        param: SurfParamType,
        ivl: Option<&Extent1d>,
    ) -> Result<(Vec<f64>, Vec<usize>)> {
        self.with_current_extension(|e| match e {
            Some(e) => e.knots(param, ivl),
            None => self.surface.knots(param, ivl),
        })
    }

    // ---- copies and comparison ------------------------------------------------------------

    /// A deep copy (`Copy`): an owned base is copied (`Copy`) and owned by the new
    /// offset, a shared base stays shared; the new offset is made by the constructor
    /// (default singularities), then takes the extension flag and a copy of the
    /// extended surface.
    ///
    /// # Errors
    ///
    /// Those of the base surface's [`Surface::copy`] and of [`OffsetSurface::new`].
    pub fn copy(&self, k: &Kernel) -> Result<Self> {
        let mut sur = if self.owns_surface {
            // when BaseSurface is owned
            let new_sur = self.surface.copy(k)?;
            let mut s = Self::new(k, self.offset_distance.get(), new_sur, false, SS_UNKNOWN)?;
            s.owns_surface = true;
            // pNewSur->SetOwner(pSur)
            s.surface.set_surface_owner(BASE_OWNER, None);
            s
        } else {
            // when BaseSurface is not owned (shared upstream: the same base surface)
            // (the same object upstream: its owner is unchanged)
            let shared = self.surface.clone_for_evaluation_depth(1)?;
            let mut s = Self::new(k, self.offset_distance.get(), shared, false, SS_UNKNOWN)?;
            s.owns_surface = false;
            s
        };

        sur.allow_extension = self.allow_extension;

        // Copy ExtendedSurface
        if let Some(e) = self.with_current_extension(|e| e.map(|e| e.copy(k)).transpose())? {
            sur.extended_surface = Some(Box::new(e));
        }
        Ok(sur)
    }

    /// `CreateMirrorSurface`: an offset of the mirrored base (owned by the new offset)
    /// and of the mirrored extension, if any. The distance changes sign, as the mirror
    /// reverses the base's orientation.
    ///
    /// # Errors
    ///
    /// Those of the base's and the extension's [`Surface::create_mirror_surface`] and of
    /// [`OffsetSurface::new`].
    pub fn create_mirror_surface(&self, k: &Kernel, mirror_plane: &Axis2Placement) -> Result<Self> {
        let mirror = self.surface.create_mirror_surface(k, mirror_plane)?;
        let mut off = Self::new(k, self.offset_distance.get(), mirror, true, SS_UNKNOWN)?;
        off.allow_extension = self.allow_extension;
        if let Some(e) = self.with_current_extension(|e| {
            e.map(|e| e.create_mirror_surface(k, mirror_plane))
                .transpose()
        })? {
            off.extended_surface = Some(Box::new(e));
        }
        // This needs to be done because mirror reverses orientation of the surface.
        off.offset_distance.set(-self.offset_distance.get());
        Ok(off)
    }

    /// `operator==`: an offset surface (`SmSurface::operator==`) with the same distance
    /// (to the scaled zero), equal base surfaces, and the same periodicity flags and
    /// singularities.
    ///
    /// # Errors
    ///
    /// Those of the base surfaces' [`Surface::approx_eq`].
    pub fn approx_eq(&self, k: &Kernel, other: &Surface) -> Result<bool> {
        // first check the base
        let SurfaceKind::OffsetSurface(o) = other.kind() else {
            return Ok(false);
        };
        // low work
        if ptr::eq(self, o) {
            return Ok(true);
        }

        // check equivalence of these objects
        if !is_zero(self.offset_distance.get() - o.offset_distance.get()) {
            return Ok(false);
        }
        let (a, b): (&Surface, &Surface) = (&self.surface, &o.surface);
        if !(ptr::eq(a, b) || a.approx_eq(k, b)?) {
            return Ok(false);
        }
        Ok(self.is_periodic_on_u == o.is_periodic_on_u
            && self.is_periodic_on_v == o.is_periodic_on_v
            && self.singularities == o.singularities)
    }

    // ---- new surfaces ---------------------------------------------------------------------

    /// The fork's `SmOffsetSurface::ContinuesAsItself` (tangency-labs/smlib@db4a655):
    /// whether `surface` continues as itself past its domain ([`Self::continue_as_itself`]):
    /// a cylinder, cone, sphere or torus.
    #[must_use]
    pub fn continues_as_itself(surface: &Surface) -> bool {
        matches!(
            surface.kind(),
            SurfaceKind::Cone(_) | SurfaceKind::Sphere(_) | SurfaceKind::Torus(_)
        )
    }

    /// The fork's `SmOffsetSurface::ContinueAsItself` (tangency-labs/smlib@db4a655):
    /// `surface` ([`Self::continues_as_itself`]) continued as itself over at least `lo` to
    /// `hi`, as the fillet's offset surfaces continue their bases (`sm_ExtendAsItself`):
    /// each end span's rational arc or straight line carried on, the same surface at the
    /// same parameters over its own domain, its analytic kind given back
    /// (`CopyAndAddAnalytics`). Round its axis it reaches no further than closing the
    /// turn: asked for more, it closes it. Within its own domain the result is a copy.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a surface that does not continue as itself; those of the copy, the
    /// turn and the extension.
    pub fn continue_as_itself(
        k: &Kernel,
        surface: &Surface,
        lo: Point2,
        hi: Point2,
    ) -> Result<Surface> {
        if !Self::continues_as_itself(surface) {
            return Err(SolidError::surface(
                OP_EXTEND,
                SurfaceFailure::DoesNotContinueAsItself,
            ));
        }
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        if domain.contains_point(lo, 0.0) && domain.contains_point(hi, 0.0) {
            return surface.copy(k);
        }
        let turn = rot_turn(revolution_of(k, surface)?.0)?;
        let mut lo = Point2::new(
            smos_min(lo.x, domain.min().x),
            smos_min(lo.y, domain.min().y),
        );
        let mut hi = Point2::new(
            smos_max(hi.x, domain.max().x),
            smos_max(hi.y, domain.max().y),
        );
        let (rot_lo, rot_hi) = if turn.rot == 0 {
            (&mut lo.x, &mut hi.x)
        } else {
            (&mut lo.y, &mut hi.y)
        };
        let close = *rot_hi - *rot_lo >= turn.hi - turn.lo;
        if close {
            *rot_lo = turn.lo;
            *rot_hi = turn.hi;
        }
        // a distance to the continuation needs no orientation: its generator carries on
        // past the axis (`oriented` false)
        let extended = extend_as_itself(k, surface, lo, hi, close, false)?;
        extended.copy_and_add_analytics(k)
    }

    /// `surface` ([`Self::continues_as_itself`]) continued as itself round its axis until it
    /// closes its turn, and along its generator over at least `over`
    /// ([`Self::continue_as_itself`]); `None` for one that closes it already.
    ///
    /// # Errors
    ///
    /// As [`Self::continue_as_itself`].
    pub fn closed_round_its_axis(
        k: &Kernel,
        surface: &Surface,
        over: &Extent2d,
    ) -> Result<Option<Surface>> {
        if !Self::continues_as_itself(surface) {
            return Err(SolidError::surface(
                OP_EXTEND,
                SurfaceFailure::DoesNotContinueAsItself,
            ));
        }
        let rev = revolution_of(k, surface)?.0;
        if rev.end_angle_deg() - rev.start_angle_deg() >= 360.0 - EFF_ZERO_SQRT {
            return Ok(None);
        }
        let turn = rot_turn(rev)?;
        let (mut lo, mut hi) = (over.min(), over.max());
        if turn.rot == 0 {
            (lo.x, hi.x) = (turn.lo, turn.hi);
        } else {
            (lo.y, hi.y) = (turn.lo, turn.hi);
        }
        Self::continue_as_itself(k, surface, lo, hi).map(Some)
    }

    /// Exact evaluation copy (no knot fix-up) that takes the current extension, pending
    /// or stored, as main's copy does; the caller validates the complete geometry graph
    /// first.
    pub(crate) fn clone_exact_bounded(&self) -> Self {
        let surface = Box::new(self.surface.clone_exact_bounded());
        let extended_surface =
            self.with_current_extension(|e| e.map(|e| Box::new(e.clone_exact_bounded())));
        Self {
            offset_distance: F64Cell::new(self.offset_distance.get()),
            allow_extension: self.allow_extension,
            owns_surface: self.owns_surface,
            surface,
            extended_surface,
            pending_extension: PendingExtension::default(),
            is_periodic_on_u: self.is_periodic_on_u,
            is_periodic_on_v: self.is_periodic_on_v,
            singularities: self.singularities,
        }
    }

    /// The base surface and the stored extension, mutable, for
    /// [`Surface::detach_nurb_cells`] (a pending extension is not reached: an exact
    /// copy has folded it into the stored one).
    pub(crate) fn nested_surfaces_mut(&mut self) -> Vec<&mut Surface> {
        let mut v = vec![self.surface.as_mut()];
        if let Some(e) = self.extended_surface.as_deref_mut() {
            v.push(e);
        }
        v
    }

    /// A copy for evaluation: the members as they are, the base and extended
    /// surfaces copied exactly (no knot fix-up), `depth` the wrapper nesting
    /// already walked.
    pub(crate) fn clone_for_evaluation(&self, depth: usize) -> Result<Self> {
        let surface = Box::new(self.surface.clone_for_evaluation_depth(depth)?);
        let extended_surface = self.with_current_extension(|e| {
            e.map(|e| e.clone_for_evaluation_depth(depth).map(Box::new))
                .transpose()
        })?;
        Ok(Self {
            offset_distance: F64Cell::new(self.offset_distance.get()),
            allow_extension: self.allow_extension,
            owns_surface: self.owns_surface,
            surface,
            extended_surface,
            pending_extension: PendingExtension::default(),
            is_periodic_on_u: self.is_periodic_on_u,
            is_periodic_on_v: self.is_periodic_on_v,
            singularities: self.singularities,
        })
    }

    /// The offset of this surface by `signed_offset_distance` more
    /// (`CreateOffsetSurface`; the approximation tolerance is not used): a copy of the
    /// base surface when the compound distance is below `SM_EFF_ZERO`, else an offset
    /// of a copy of the base by the compound distance.
    ///
    /// # Errors
    ///
    /// Those of the base surface's [`Surface::copy`] and of [`OffsetSurface::new`].
    pub fn create_offset_surface(
        &self,
        k: &Kernel,
        signed_offset_distance: f64,
    ) -> Result<Surface> {
        let surf_copy = self.surface.copy(k)?;
        let compound_dist = signed_offset_distance + self.offset_distance.get();
        if compound_dist.abs() < EFF_ZERO {
            return Ok(surf_copy);
        }
        Ok(Surface::from(Self::new(
            k,
            compound_dist,
            surf_copy,
            true,
            SS_UNKNOWN,
        )?))
    }

    /// The two halves of the offset split at `param` in `surf_param`'s direction
    /// (`SplitAt`): offsets (owning, default singularities, the extension flag copied)
    /// of the base surface's halves. With an extended surface the halves get the base
    /// surface's halves again as their extended surfaces (as upstream).
    ///
    /// # Errors
    ///
    /// Those of the base surface's [`Surface::split_at`] and of [`OffsetSurface::new`].
    pub fn split_at(
        &self,
        k: &Kernel,
        param: f64,
        surf_param: SurfParamType,
    ) -> Result<(Surface, Surface)> {
        let (sur_left, sur_right) = self.surface.split_at(k, param, surf_param)?;

        let mut left_off = Self::new(k, self.offset_distance.get(), sur_left, true, SS_UNKNOWN)?;
        left_off.allow_extension = self.allow_extension;

        let mut right_off = Self::new(k, self.offset_distance.get(), sur_right, true, SS_UNKNOWN)?;
        right_off.allow_extension = self.allow_extension;

        if self.with_current_extension(|e| e.is_some()) {
            // (upstream splits m_pSurface, not m_pExtendedSurface)
            let (ext_left, ext_right) = self.surface.split_at(k, param, surf_param)?;
            left_off.extended_surface = Some(Box::new(ext_left));
            right_off.extended_surface = Some(Box::new(ext_right));
        }

        Ok((Surface::from(left_off), Surface::from(right_off)))
    }

    // ---- bounding boxes ---------------------------------------------------------------------

    /// The boxes of the offset over `uv_domain` (`CalculateBoundingBox`; `want` selects
    /// the normal, pseudo and polar boxes). A domain not contained in the base domain
    /// (to `SM_EFF_ZERO`) runs the base-class body on `this` (the surface holding this
    /// offset). Otherwise the base surface's three boxes are computed and, for a bounded
    /// polar box, every corner of the base's normal and pseudo boxes is moved by the
    /// offset distance along each boundary vector of its polar box; an unbounded polar
    /// box expands the base boxes by the distance. The polar box is the base's.
    ///
    /// # Errors
    ///
    /// Those of the base surface's [`Surface::calculate_bounding_box`] and of
    /// [`Surface::base_calculate_bounding_box`] (an owned base reaches this offset's face
    /// through its owner, so a face-owned B-spline-kind base's box is expanded by the
    /// face tolerance passed down to it, [`Surface::owner_zone_tol_3d`], as upstream asks
    /// that face; without it, `SmFace::GetTolerance`'s [`SolidError::Unported`]).
    pub fn calculate_bounding_box(
        &self,
        k: &Kernel,
        this: &Surface,
        uv_domain: &Extent2d,
        want: [bool; 3],
        expand_pos_boxes_by_zone_tol_3d: bool,
    ) -> Result<SurfaceBoxes> {
        self.calculate_bounding_box_with(
            k,
            this,
            uv_domain,
            want,
            expand_pos_boxes_by_zone_tol_3d,
            |base| {
                base.calculate_bounding_box(
                    k,
                    uv_domain,
                    [true, true, true],
                    expand_pos_boxes_by_zone_tol_3d,
                )
            },
        )
    }

    /// [`OffsetSurface::calculate_bounding_box`] with the base surface's three boxes over
    /// `uv_domain` from `base_boxes` (upstream's `m_pSurface->CalculateBoundingBox(..,
    /// pOptPseudoBasisGuess, pOptPolarBasisGuess, ..)`: a caller holding basis guesses
    /// forwards them there). Outside the base's natural domain the `SmSurface` body runs,
    /// which does not use the guesses.
    pub(crate) fn calculate_bounding_box_with(
        &self,
        k: &Kernel,
        this: &Surface,
        uv_domain: &Extent2d,
        want: [bool; 3],
        expand_pos_boxes_by_zone_tol_3d: bool,
        base_boxes: impl FnOnce(&Surface) -> Result<SurfaceBoxes>,
    ) -> Result<SurfaceBoxes> {
        if !uv_domain.is_contained_by(&self.surface.natural_uv_domain_with_nurb(k)?, EFF_ZERO) {
            return this.base_calculate_bounding_box(k, want, expand_pos_boxes_by_zone_tol_3d);
        }

        // init outputs
        let mut normal_box = want[0].then(|| {
            let mut b = Extent3d::new();
            b.init();
            b
        });
        let mut pseudo_box = want[1].then(|| {
            let mut b = PseudoBox::new();
            b.init(); // init intervals - leave basis vectors alone
            b
        });
        let mut polar_box = want[2].then(|| {
            let mut b = PolarBox::new();
            b.reset();
            b
        });

        // bound the base surface (pass the call along to the base surface)
        let base = base_boxes(&self.surface)?;
        let missing = || SolidError::invalid_input(OP, "base surface box not computed");
        let base_normal = base.normal_box.ok_or_else(missing)?;
        let base_pseudo = base.pseudo_box.ok_or_else(missing)?;
        let base_polar = base.polar_box.ok_or_else(missing)?;

        // set the polar box
        if let Some(p) = polar_box.as_mut() {
            p.assign(&base_polar);
        }

        // set the pseudo box basis (status ignored upstream; fork 4803d6d passes it on)
        if let Some(p) = pseudo_box.as_mut() {
            let [b0, b1, b2] = *base_pseudo.basis();
            p.set_basis(b0, b1, b2)?;
        }

        match base_polar.state() {
            PolarBoxState::PointWithBasis
            | PolarBoxState::SinglePoint
            | PolarBoxState::Arc
            | PolarBoxState::Region => {
                // offset the bounding boxes
                let vectors = base_polar.boundary_vectors()?;
                let pseudo_corners = base_pseudo.corners();
                for (crn, corner) in (0u32..8).zip(pseudo_corners) {
                    if let Some(nb) = normal_box.as_mut() {
                        let point_base = base_normal.evaluate(
                            f64::from((crn / 4) % 2),
                            f64::from((crn / 2) % 2),
                            f64::from(crn % 2),
                        );
                        for v in &vectors {
                            nb.add_point(point_base + self.offset_distance.get() * *v);
                        }
                    }
                    if let Some(pb) = pseudo_box.as_mut() {
                        for v in &vectors {
                            pb.add_point(corner + self.offset_distance.get() * *v);
                        }
                    }
                }
            }
            PolarBoxState::Unbounded | PolarBoxState::Uninitialized => {
                // offset the bounding boxes in all directions
                if let Some(nb) = normal_box.as_mut() {
                    *nb = base_normal;
                    nb.expand_absolute(self.offset_distance.get().abs());
                }
                if let Some(pb) = pseudo_box.as_mut() {
                    *pb = base_pseudo;
                    pb.expand_absolute(self.offset_distance.get().abs());
                }
            }
        }

        Ok(SurfaceBoxes {
            normal_box,
            pseudo_box,
            polar_box,
        })
    }

    // ---- evaluation -------------------------------------------------------------------------

    /// The point at `uv` (`EvaluatePoint`): the base point moved along the unit normal
    /// (the cross product of the first derivatives, or the base's `EvaluateNormal` when
    /// that is below `SM_EFF_ZERO`). A nested offset base adds its distance and
    /// evaluates its own base. Outside the base domain the extended surface is used;
    /// still outside, the point is clamped, or the base is extended when extension is
    /// allowed (kept for this call only, see [`OffsetSurface::evaluate_point_extending`]).
    ///
    /// # Errors
    ///
    /// `SM_ERR` for an offset nested twice; `SM_ERR_NULL_POINTER` when a non-B-spline
    /// base must be extended; those of the extension and the base evaluations; the
    /// zero-vector error of `Unitize`.
    pub fn evaluate_point(&self, k: &Kernel, uv: Point2) -> Result<Point3> {
        self.with_extension(|ext| self.point_with(k, ext, uv))
    }

    /// The base surface's point at `uv`, extended past its domain as the offset is, with no
    /// offset applied; an extension made serves this call only, as
    /// [`OffsetSurface::evaluate_point`] evaluates.
    ///
    /// # Errors
    ///
    /// Those of the base surface's evaluation and of its extension.
    pub fn base_point_extending_for_call(&self, k: &Kernel, uv: Point2) -> Result<Point3> {
        // a base that is itself an offset is evaluated as itself, with the offset it carries
        if matches!(self.surface.kind(), SurfaceKind::OffsetSurface(_)) {
            return self.surface.evaluate_point(k, uv);
        }
        self.with_extension(|ext| {
            let (surface, uv) = self.surface_in_use(k, ext, &self.surface, uv)?;
            surface.evaluate_point(k, uv)
        })
    }

    /// [`OffsetSurface::evaluate_point`], storing an extension it makes in
    /// `m_pExtendedSurface` (upstream's `const` cast).
    ///
    /// # Errors
    ///
    /// Those of [`OffsetSurface::evaluate_point`].
    pub fn evaluate_point_extending(&mut self, k: &Kernel, uv: Point2) -> Result<Point3> {
        let r = self.evaluate_point(k, uv);
        self.fold_pending_extension();
        r
    }

    /// Not upstream: the signed offset distance from [`OffsetSurface::base_surface`] along
    /// `base_normal` (its unit normal at the evaluated UV point), without adding the offset to
    /// the base point and subtracting it back.
    ///
    /// Far from the origin, `(offset.evaluate_point(uv) - base.evaluate_point(uv)).dot(n)`
    /// rounds `base + d * norm` to the ULP of the base point's coordinates before subtracting
    /// `base` back off. Evaluating only the unit offset direction `norm` (the same normal
    /// [`OffsetSurface::evaluate_point`] steps along) and projecting `offset_distance * norm`
    /// onto `base_normal` keeps full `f64` precision at any distance from the origin.
    ///
    /// # Errors
    ///
    /// Same as [`OffsetSurface::evaluate_point`].
    pub fn signed_offset_along(&self, k: &Kernel, uv: Point2, base_normal: Vec3) -> Result<f64> {
        self.with_extension(|ext| self.signed_offset_along_with(k, ext, uv, base_normal))
    }

    /// [`OffsetSurface::signed_offset_along`], storing any extension it makes in
    /// `m_pExtendedSurface`.
    ///
    /// # Errors
    ///
    /// Same as [`OffsetSurface::signed_offset_along`].
    pub fn signed_offset_along_extending(
        &mut self,
        k: &Kernel,
        uv: Point2,
        base_normal: Vec3,
    ) -> Result<f64> {
        let r = self.signed_offset_along(k, uv, base_normal);
        self.fold_pending_extension();
        r
    }

    /// The point and partial derivatives at `uv` (`Evaluate`): `D[i][j]` is the
    /// derivative `i` times in `u` and `j` times in `v`, at most [`MAX_DERIVS`] in total
    /// (in the larger of the two directions with `flags.only_upper_half`). Exact
    /// tangents (`flags.non_zero_tangents == false`) evaluate as
    /// [`OffsetSurface::evaluate_simple`].
    ///
    /// # Errors
    ///
    /// `SM_ERR` for more than [`MAX_DERIVS`] derivatives, an offset nested twice, or a
    /// vanishing normal; [`SolidError::InvalidInput`] where upstream writes past the
    /// derivative array or the pole step-off recursion exceeds [`MAX_STEPOFF_DEPTH`];
    /// those of the base evaluations and of the extension.
    pub fn evaluate(
        &self,
        k: &Kernel,
        uv: Point2,
        highest_u_deriv: usize,
        highest_v_deriv: usize,
        flags: EvaluateFlags,
    ) -> Result<Vec<Vec<Vec3>>> {
        self.with_extension(|ext| {
            self.evaluate_with(
                k,
                ext,
                !flags.non_zero_tangents,
                uv,
                highest_u_deriv,
                highest_v_deriv,
                flags,
                DEFAULT_BASE_SIDES,
            )
        })
    }

    /// Not upstream: [`OffsetSurface::evaluate`] with the base evaluated on the sides
    /// asked for (`flags.u_side`, `flags.v_side`). [`OffsetSurface::evaluate`] evaluates
    /// the base from its default side for every offset distance but zero, as upstream
    /// (the module notes), so at a knot across which the base is only `C0` it answers
    /// with the derivatives of the span past the knot whatever side is asked; this
    /// answers with those of the side asked. The two agree wherever the base is smooth.
    ///
    /// # Errors
    ///
    /// Those of [`OffsetSurface::evaluate`].
    pub fn evaluate_on_sides(
        &self,
        k: &Kernel,
        uv: Point2,
        highest_u_deriv: usize,
        highest_v_deriv: usize,
        flags: EvaluateFlags,
    ) -> Result<Vec<Vec<Vec3>>> {
        self.with_extension(|ext| {
            self.evaluate_with(
                k,
                ext,
                !flags.non_zero_tangents,
                uv,
                highest_u_deriv,
                highest_v_deriv,
                flags,
                [flags.u_side, flags.v_side],
            )
        })
    }

    /// [`OffsetSurface::evaluate`], storing an extension it makes.
    ///
    /// # Errors
    ///
    /// Those of [`OffsetSurface::evaluate`].
    pub fn evaluate_extending(
        &mut self,
        k: &Kernel,
        uv: Point2,
        highest_u_deriv: usize,
        highest_v_deriv: usize,
        flags: EvaluateFlags,
    ) -> Result<Vec<Vec<Vec3>>> {
        let r = self.evaluate(k, uv, highest_u_deriv, highest_v_deriv, flags);
        self.fold_pending_extension();
        r
    }

    /// The point and partial derivatives at `uv` without zero-tangent corrections
    /// (`EvaluateSimple`; `flags.non_zero_tangents` is not used).
    ///
    /// # Errors
    ///
    /// Those of [`OffsetSurface::evaluate`].
    pub fn evaluate_simple(
        &self,
        k: &Kernel,
        uv: Point2,
        highest_u_deriv: usize,
        highest_v_deriv: usize,
        flags: EvaluateFlags,
    ) -> Result<Vec<Vec<Vec3>>> {
        self.with_extension(|ext| {
            self.evaluate_with(
                k,
                ext,
                true,
                uv,
                highest_u_deriv,
                highest_v_deriv,
                flags,
                DEFAULT_BASE_SIDES,
            )
        })
    }

    /// [`OffsetSurface::evaluate_simple`], storing an extension it makes.
    ///
    /// # Errors
    ///
    /// Those of [`OffsetSurface::evaluate`].
    pub fn evaluate_simple_extending(
        &mut self,
        k: &Kernel,
        uv: Point2,
        highest_u_deriv: usize,
        highest_v_deriv: usize,
        flags: EvaluateFlags,
    ) -> Result<Vec<Vec<Vec3>>> {
        let r = self.evaluate_simple(k, uv, highest_u_deriv, highest_v_deriv, flags);
        self.fold_pending_extension();
        r
    }

    /// The unit normal at `uv` (`EvaluateNormal`): the base surface's inside its
    /// domain, else the `SmSurface::EvaluateNormal` body on the offset (whose
    /// evaluations may extend the base). Not upstream's: past the domain, an extension
    /// that is the base carried on ([`Self::as_itself_normal`]), and a clamped pole where
    /// the #13610 limit applies ([`Self::clamped_pole_normal`]: the base's normal at the
    /// clamped point), answer before that body.
    ///
    /// # Errors
    ///
    /// Those of the base surface's [`Surface::evaluate_normal`] and of
    /// [`base_evaluate_normal`].
    pub fn evaluate_normal(
        &self,
        k: &Kernel,
        uv: Point2,
        u_side: Side,
        v_side: Side,
    ) -> Result<Vec3> {
        // see if domainPoint is within BaseSurface domain
        let domain = self.surface.natural_uv_domain_with_nurb(k)?;
        if domain.contains_point(uv, 0.0) {
            self.surface.evaluate_normal(k, uv, u_side, v_side)
        } else if let Some(n) =
            self.with_extension(|ext| self.as_itself_normal(k, ext, uv, u_side, v_side))?
        {
            Ok(n)
        } else if let Some(n) =
            self.with_extension(|ext| self.clamped_pole_normal(k, ext, uv, u_side, v_side))
        {
            Ok(n)
        } else {
            // pass the call along to base virtual function which calls Evaluate
            let eval = OffsetEval::new(self);
            base_evaluate_normal(k, &eval, uv, u_side, v_side)
        }
    }

    /// Not the fork's: past the base's domain, the normal of a base that extends as
    /// itself ([`extends_as_itself`]) is its extension's, as inside the domain it is the
    /// base's: the extension is the same surface carried on. The generic body
    /// differentiates the offset, which fails where the base's normal turns fast: at
    /// the pole an extension stops at ([`extend_as_itself`], `oriented`), where every
    /// point past it is evaluated, it gave the reversed normal. `None` where the base
    /// does not extend as itself or the point is not on an extension, and where the offset
    /// grows no extension or nests offsets deeper than [`Self::nested_base`] takes (no base
    /// that extends as itself: the generic body answers there, as it did).
    fn as_itself_normal(
        &self,
        k: &Kernel,
        ext: &mut Extension<'_>,
        uv: Point2,
        u_side: Side,
        v_side: Side,
    ) -> Result<Option<Vec3>> {
        if !self.allow_extension {
            return Ok(None);
        }
        // an offset of an offset of an offset has no base to extend: the generic body answers it
        if let SurfaceKind::OffsetSurface(off) = self.surface.kind() {
            if matches!(off.surface.kind(), SurfaceKind::OffsetSurface(_)) {
                return Ok(None);
            }
        }
        let (base, _) = self.nested_base(OP_EVAL)?;
        if !extends_as_itself(k, base) {
            return Ok(None);
        }
        let (use_ext, uv, _) = self.select_surface(k, ext, base, uv)?;
        match ext.current() {
            Some(e) if use_ext => e.evaluate_normal(k, uv, u_side, v_side).map(Some),
            _ => Ok(None),
        }
    }

    /// Not upstream's: past the base's domain, at a base pole the offset's evaluation clamps
    /// to and takes the #13610 limit at, the normal is the base's at the clamped point. The
    /// generic body differentiates the offset there, which is not degenerate with the exact
    /// limit, and reads the normal from the wrong pairing of its derivatives (reversed on a
    /// `u` side, off by `d * (n_uv . n) / |B_uv|` on a general pole). `None` where no limit
    /// applies, where an extension is in use, for a zero offset, and where any of its
    /// evaluations fails (the generic body answers, or reports, as before, also past nested
    /// offsets the nested base refuses).
    fn clamped_pole_normal(
        &self,
        k: &Kernel,
        ext: &mut Extension<'_>,
        uv: Point2,
        u_side: Side,
        v_side: Side,
    ) -> Option<Vec3> {
        const HOD: usize = 2;
        let Ok((base, offset_distance)) = self.nested_base(OP_EVAL) else {
            return None;
        };
        let Ok((use_ext, uv, domain)) = self.select_surface(k, ext, base, uv) else {
            return None;
        };
        if use_ext || offset_distance == 0.0 {
            return None;
        }
        // an error of the probe below is the generic body's to report, as before
        let Ok(m) = base_derivatives(k, base, uv, HOD + 1, DEFAULT_BASE_SIDES) else {
            return None;
        };
        let d = |i: usize, j: usize| -> Result<Vec3> {
            if i + j > HOD + 1 {
                return Err(Failure::new(
                    OP_EVAL,
                    SurfaceFailure::Defect {
                        why: "a base derivative past the order evaluated was asked for",
                    },
                )
                .into_error());
            }
            at(&m, i, j)
        };
        let Ok(b) = d(0, 0) else {
            return None;
        };
        let tol = 10.0 * EFF_ZERO * (1.0 + b.max_dimension());
        let mut scratch = [Vec3::UNDEF; MAT_LEN];
        let limit = collapsed_pole_limit(
            k,
            base,
            &domain,
            uv,
            HOD,
            [HOD, HOD],
            DEFAULT_BASE_SIDES,
            true,
            &d,
            tol,
            offset_distance,
            &mut scratch,
        );
        if !matches!(limit, Ok(true)) {
            return None;
        }
        self.surface.evaluate_normal(k, uv, u_side, v_side).ok()
    }

    /// [`OffsetSurface::evaluate_normal`], storing an extension its evaluations make.
    ///
    /// # Errors
    ///
    /// Those of [`OffsetSurface::evaluate_normal`].
    pub fn evaluate_normal_extending(
        &mut self,
        k: &Kernel,
        uv: Point2,
        u_side: Side,
        v_side: Side,
    ) -> Result<Vec3> {
        let domain = self.surface.natural_uv_domain_with_nurb(k)?;
        if domain.contains_point(uv, 0.0) {
            return self.surface.evaluate_normal(k, uv, u_side, v_side);
        }
        let own = self.with_extension(|ext| self.as_itself_normal(k, ext, uv, u_side, v_side));
        self.fold_pending_extension();
        if let Some(n) = own? {
            return Ok(n);
        }
        let pole = self.with_extension(|ext| self.clamped_pole_normal(k, ext, uv, u_side, v_side));
        self.fold_pending_extension();
        if let Some(n) = pole {
            return Ok(n);
        }
        self.with_evaluator(|eval| base_evaluate_normal(k, eval, uv, u_side, v_side))
    }

    /// Runs `f` on the offset seen as a generic surface ([`OffsetEval`]), as upstream
    /// runs an inherited `SmSurface` body (`Evaluate1stDerivatives`,
    /// `ComputeInwardVector`, ...) whose virtual calls reach the offset's evaluators.
    /// An extension those evaluations make is stored in `m_pExtendedSurface`, as by
    /// the `*_extending` evaluators.
    pub fn with_evaluator<T>(&mut self, f: impl FnOnce(&OffsetEval<'_>) -> T) -> T {
        let r = f(&OffsetEval::new(self));
        self.fold_pending_extension();
        r
    }

    /// The base surface (or a nested offset's base) and the total distance
    /// (upstream's nested-offset check of `EvaluatePoint` / `EvaluatePlainOrSimple`).
    fn nested_base(&self, operation: &'static str) -> Result<(&Surface, f64)> {
        let mut surface: &Surface = &self.surface;
        let mut offset_distance = self.offset_distance.get();

        // when base surface is also an offset surface
        if let SurfaceKind::OffsetSurface(off) = surface.kind() {
            // use the nested surface and combine offsets
            surface = &off.surface;
            if matches!(surface.kind(), SurfaceKind::OffsetSurface(_)) {
                // Should not be nesting offset surfaces
                return Err(SolidError::surface(
                    operation,
                    SurfaceFailure::OffsetNestedTooDeep,
                ));
            }
            offset_distance += off.offset_distance.get();
        }
        Ok((surface, offset_distance))
    }

    /// Upstream's choice of the surface to evaluate at `uv` (shared by `EvaluatePoint`
    /// and `EvaluatePlainOrSimple`): the base; outside its domain the extended surface;
    /// still outside, the point clamped to that domain, or the surface extended when
    /// extension is allowed. Returns whether the extended surface is used, the point
    /// to evaluate and the domain upstream holds in `sDomain` (that of the surface
    /// before any new extension).
    fn select_surface(
        &self,
        k: &Kernel,
        ext: &mut Extension<'_>,
        base: &Surface,
        uv: Point2,
    ) -> Result<(bool, Point2, Extent2d)> {
        let mut uv = uv;
        let mut use_ext = false;

        // when evalPoint is outside of BaseSurface domain - use ExtendedSurface if possible
        let mut domain = base.natural_uv_domain_with_nurb(k)?;
        if !domain.contains_point(uv, 0.0) {
            if let Some(e) = ext.current() {
                // replace base surface with extended surface
                use_ext = true;
                domain = e.natural_uv_domain_with_nurb(k)?;
            }
        }

        // when evalPoint is still outside of BaseSurface domain - extend or clamp
        if !domain.contains_point(uv, 0.0) {
            if self.allow_extension {
                // extend the base surface so that it contains given sUV. Not upstream
                // (WR-458): always the base, however the extension was made before; the
                // current extension only sets a lower bound, so one point gives one
                // extension whatever was evaluated first. Upstream extends the current
                // extension when there is one.
                // (kernel-free: an extension is a B-spline made from its NURB, never lazy)
                let current = ext.current().map(Surface::natural_uv_domain_if_built);
                let extended = extend_surface(
                    k,
                    base,
                    &mut uv,
                    self.is_periodic_on_u != 0,
                    self.is_periodic_on_v != 0,
                    self.singularities,
                    current,
                )?;

                // when BaseSurface was extended - store and use the extension
                if let Some(e) = extended {
                    ext.made = Some(Box::new(e));
                    use_ext = true;
                }
            } else {
                // clamp UVPoint to domain
                uv = domain.clamp_point(uv);
            }
        }
        Ok((use_ext, uv, domain))
    }

    /// The body of [`OffsetSurface::evaluate_point`] with the extension of the call.
    /// The surface `uv` is evaluated on, with `uv` on it: the base or its extension, as
    /// [`OffsetSurface::select_surface`] picks it.
    fn surface_in_use<'s>(
        &self,
        k: &Kernel,
        ext: &'s mut Extension<'_>,
        base: &'s Surface,
        uv: Point2,
    ) -> Result<(&'s Surface, Point2)> {
        let (use_ext, uv, _domain) = self.select_surface(k, ext, base, uv)?;
        let surface = if use_ext {
            ext.current().ok_or_else(|| {
                Failure::new(
                    OP_POINT,
                    SurfaceFailure::Defect {
                        why: "the extended surface in use is missing, though select_surface says it is in use only when there is one or it has just made one",
                    },
                )
                .with_status(SM_ERR_NULL_POINTER)
                .into_error()
            })?
        } else {
            base
        };
        Ok((surface, uv))
    }

    fn point_with(&self, k: &Kernel, ext: &mut Extension<'_>, uv: Point2) -> Result<Point3> {
        let (base, offset_distance) = self.nested_base(OP_POINT)?;
        let (surface, uv) = self.surface_in_use(k, ext, base, uv)?;

        // Optimization for zero offset distance
        if offset_distance == 0.0 {
            return surface.evaluate_point(k, uv);
        }

        // Evaluate the BaseSurface (either m_pBaseSurface or m_pExtendedSurface as needed)
        let (pnt, du, dv) = base_tangents(k, surface, uv)?;
        let mut norm = du.cross(dv);
        if norm.length_squared() < EFF_ZERO_SQ {
            norm = surface.evaluate_normal(k, uv, Side::Left, Side::Left)?;
        }
        let norm = norm.unitize()?;

        // compute and return the point
        Ok(pnt + offset_distance * norm)
    }

    fn signed_offset_along_with(
        &self,
        k: &Kernel,
        ext: &mut Extension<'_>,
        uv: Point2,
        base_normal: Vec3,
    ) -> Result<f64> {
        let (base, _) = self.nested_base(OP_POINT)?;
        let step = self.offset_distance.get();
        if step == 0.0 {
            return Ok(0.0);
        }
        let (surface, uv) = self.surface_in_use(k, ext, base, uv)?;
        let (_, du, dv) = base_tangents(k, surface, uv)?;
        let mut norm = du.cross(dv);
        if norm.length_squared() < EFF_ZERO_SQ {
            norm = surface.evaluate_normal(k, uv, Side::Left, Side::Left)?;
        }
        let norm = norm.unitize()?;
        let dot = norm.dot(base_normal);
        if dot.abs() >= 1.0 - EFF_ZERO_SQRT {
            Ok(if dot < 0.0 { -step } else { step })
        } else {
            Ok(step * dot)
        }
    }

    /// The derivative matrix `D[i][j]` of `EvaluatePlainOrSimple` with the extension of
    /// the call.
    fn evaluate_with(
        &self,
        k: &Kernel,
        ext: &mut Extension<'_>,
        do_eval_simple: bool,
        uv: Point2,
        hu: usize,
        hv: usize,
        flags: EvaluateFlags,
        base_sides: [Side; 2],
    ) -> Result<Vec<Vec<Vec3>>> {
        let out = self.evaluate_flat(k, ext, do_eval_simple, uv, hu, hv, flags, base_sides)?;
        Ok(out
            .chunks(hv + 1)
            .take(hu + 1)
            .map(<[Vec3]>::to_vec)
            .collect())
    }

    /// [`OffsetSurface::evaluate`] of the upper half to the total order `order` into
    /// `out[i][j]`, `i + j <= order`, the rest zero, without its arrays: no heap allocation
    /// where the base needs none ([`simple_upper`]).
    ///
    /// # Errors
    ///
    /// Those of [`OffsetSurface::evaluate`].
    pub(crate) fn evaluate_upper_into(
        &self,
        k: &Kernel,
        uv: Point2,
        order: usize,
        flags: EvaluateFlags,
        out: &mut [[Vec3; MAX_DERIVS + 1]; MAX_DERIVS + 1],
    ) -> Result<()> {
        let flags = EvaluateFlags {
            only_upper_half: true,
            ..flags
        };
        let flat = self.with_extension(|ext| {
            let simple = !flags.non_zero_tangents;
            self.evaluate_flat(k, ext, simple, uv, order, order, flags, DEFAULT_BASE_SIDES)
        })?;
        *out = [[Vec3::ZERO; MAX_DERIVS + 1]; MAX_DERIVS + 1];
        let rows = out.iter_mut().zip(flat.chunks(order + 1)).take(order + 1);
        for (i, (row, from)) in rows.enumerate() {
            for (slot, value) in row.iter_mut().zip(from).take(order + 1 - i) {
                *slot = *value;
            }
        }
        Ok(())
    }

    /// Whether an evaluation at `uv` makes no new extension: extension is not allowed, or the
    /// base's domain or the current extension's holds `uv`. Then an evaluation that fails
    /// leaves the offset as it was, so a caller may evaluate it again for the error.
    ///
    /// # Errors
    ///
    /// Those with which [`OffsetSurface::evaluate`] fails there.
    pub(crate) fn evaluates_without_extending(&self, k: &Kernel, uv: Point2) -> Result<bool> {
        if !self.allow_extension {
            return Ok(true);
        }
        let (base, _) = self.nested_base(OP_EVAL)?;
        if base.natural_uv_domain_with_nurb(k)?.contains_point(uv, 0.0) {
            return Ok(true);
        }
        self.with_current_extension(|e| match e {
            Some(e) => Ok(e.natural_uv_domain_with_nurb(k)?.contains_point(uv, 0.0)),
            None => Ok(false),
        })
    }

    /// The flat derivative array (`out[i * (hv + 1) + j]`) of
    /// [`OffsetSurface::evaluate_with`].
    fn evaluate_flat(
        &self,
        k: &Kernel,
        ext: &mut Extension<'_>,
        do_eval_simple: bool,
        uv: Point2,
        hu: usize,
        hv: usize,
        flags: EvaluateFlags,
        base_sides: [Side; 2],
    ) -> Result<[Vec3; OUT_LEN]> {
        // (checked before the array is sized, once: the step-off recursion passes it on)
        let hod = match highest_offset_deriv(hu, hv, flags.only_upper_half) {
            Some(d) if d <= MAX_DERIVS => d,
            _ => {
                return Err(SolidError::surface(
                    OP_EVAL,
                    SurfaceFailure::DerivativeOrderTooHigh { max: MAX_DERIVS },
                ))
            }
        };
        let mut out = [Vec3::UNDEF; OUT_LEN];
        // (the caller's array ends at its own size: a write past it is refused)
        let asked = out.get_mut(..(hu + 1) * (hv + 1)).ok_or_else(|| {
            SolidError::surface(
                OP_EVAL,
                SurfaceFailure::DerivativeOrderTooHigh { max: MAX_DERIVS },
            )
        })?;
        self.plain_or_simple(
            k,
            ext,
            0,
            hod,
            do_eval_simple,
            uv,
            [hu, hv],
            [flags.u_side, flags.v_side],
            base_sides,
            flags.only_upper_half,
            asked,
        )?;
        Ok(out)
    }

    /// `EvaluatePlainOrSimple`: writes upstream's flat derivative array
    /// (`out[i * (hv + 1) + j]`). `depth` counts the pole step-off recursion; `hod` is the
    /// highest derivative order of `[hu, hv]`, which `evaluate_with` checked is at most
    /// [`MAX_DERIVS`].
    fn plain_or_simple(
        &self,
        k: &Kernel,
        ext: &mut Extension<'_>,
        depth: usize,
        hod: usize,
        do_eval_simple: bool,
        cr_uv: Point2,
        [hu, hv]: [usize; 2],
        [u_side, v_side]: [Side; 2],
        [base_u_side, base_v_side]: [Side; 2],
        only_upper_half: bool,
        out: &mut [Vec3],
    ) -> Result<()> {
        // locals
        let hb = hod + 1;

        // when base surface is also an offset surface
        let (base, offset_distance) = self.nested_base(OP_EVAL)?;
        let (use_ext, uv, domain) = self.select_surface(k, ext, base, cr_uv)?;
        let surface = if use_ext {
            ext.current().ok_or_else(|| {
                Failure::new(
                    OP_EVAL,
                    SurfaceFailure::Defect {
                        why: "the extended surface in use is missing, though select_surface says it is in use only when there is one or it has just made one",
                    },
                )
                .with_status(SM_ERR_NULL_POINTER)
                .into_error()
            })?
        } else {
            base
        };

        // Optimization for zero offset distance
        if offset_distance == 0.0 {
            let flags = EvaluateFlags {
                u_side,
                v_side,
                only_upper_half,
                non_zero_tangents: true,
            };
            let m = if do_eval_simple {
                surface.evaluate_simple(k, uv, hu, hv, flags)?
            } else {
                // True: adjust to non-zero first derivatives
                surface.evaluate(k, uv, hu, hv, flags)?
            };
            for (i, row) in m.iter().enumerate().take(hu + 1) {
                for (j, v) in row.iter().enumerate().take(hv + 1) {
                    put(out, i * (hv + 1) + j, *v)?;
                }
            }
            return Ok(());
        }

        // evaluate the base surface one derivative higher than the offset
        // (on `base_sides`: upstream's default side, or the sides asked for through
        // `evaluate_on_sides`)
        // On a collapsed side a simple evaluation past the limit's orders ([`collapsed_pole_limit`])
        // divides by a stand-in normal's length: it keeps the base's derivatives as they were.
        let past_limit = do_eval_simple
            && hod + 2 > crate::nurbs::math::MAX_DERIVATIVE
            && collapsed_sides_near(surface, uv)
                .iter()
                .flatten()
                .any(|side| side.on);
        let base_sides = [base_u_side, base_v_side];
        let m = if past_limit {
            simple_upper(k, surface, uv, hb, base_sides)?
        } else {
            base_derivatives(k, surface, uv, hb, base_sides)?
        };
        // the base derivative `i` times in u and `j` times in v (NULL upstream above hb)
        let d = |i: usize, j: usize| -> Result<Vec3> {
            if i + j > hb {
                return Err(Failure::new(
                    OP_EVAL,
                    SurfaceFailure::Defect {
                        why: "a base derivative past the order evaluated was asked for, though each is asked only under the condition on hu, hv that puts its order within hod + 1",
                    },
                )
                .with_status(SM_ERR_NULL_POINTER)
                .into_error());
            }
            at(&m, i, j)
        };
        let b = d(0, 0)?;
        let mut bv = d(0, 1)?;
        let mut bu = d(1, 0)?;

        // Tolerance on zero derivatives
        let tol = 10.0 * EFF_ZERO * (1.0 + b.max_dimension());
        let bu_len = bu.length();
        let bv_len = bv.length();

        // the conditions of the mixed derivative outputs
        let cond_uv = (only_upper_half && hod >= 2) || (!only_upper_half && hu >= 1 && hv >= 1);
        let cond_uuv = (only_upper_half && hod >= 3) || (!only_upper_half && hu >= 2 && hv >= 1);
        let cond_uvv = (only_upper_half && hod >= 3) || (!only_upper_half && hu >= 1 && hv >= 2);

        // Exact order-1 L'Hôpital limit ([`order_one_pole_limit`]) at a smooth collapsed boundary
        // pole where:
        // 1. the actual tangents' cross product is below upstream's degeneracy threshold
        //    (`|bu x bv| < tol`) with exactly one of them short;
        // 2. `uv` lies on a boundary of the evaluated domain, which gives the inward parameter
        //    sign `s` (+1 at min, -1 at max);
        // 3. (#28776) the base's net proves that boundary one point
        //    (`sheets::collapsed_on_side`), so a short boundary that does not collapse keeps
        //    the normal of its actual tangents;
        // 4. the first-order cross limit `N1` does not vanish; and
        // 5. (#28777 review) the point's own tangents give no normal: `bu x bv` is zero, or
        //    negligible beside `N1` (`<= 10 * EFF_ZERO * |N1| * inward_span`, the domain's length
        //    across the boundary, `|N1| >= tol`), as the collapse test's tolerance, relative to
        //    the coordinates, also passes a boundary that is merely very short, whose normal is
        //    then that of its actual tangents; and
        // 6. (#13610) `uv` is on the boundary, or `gap` off it where the limit's normal moves
        //    the offset point by no more than `tol` (`|d| |n_across| gap <= tol`), so a point
        //    beside a steep pole keeps its own normal.
        // (#28777 review) The limits hold whether the normal turns along the boundary or not
        // (a cone's apex, a fan whose leaving tangents leave a plane): its derivative along the
        // boundary is the exact `n'`, zero only where the normal is constant there. A pole of
        // higher order (`N1 = 0`) stays on upstream's path. A Simple evaluation past first order,
        // or one this limit declines, takes #13610's limit below ([`collapsed_pole_limit`]),
        // under the same proof that the boundary is one point.
        // Without this, falling through to `evaluate_1st_derivatives` on a smooth pole replaces
        // `m_len = |bu x bv|` with an arbitrary ~tol step-off norm and amplifies floating-point
        // noise in `cu`/`cv` into ~1e-5 garbage tangents, hiding the offset surface's pole from
        // `get_singularities` and `is_singularity`. For non-Simple evaluation (`!do_eval_simple`,
        // e.g. `IsoCurve` approximation during `lift_curve` or `local_point_solve`), upstream's
        // linear extrapolation `2 P(h) - P(2 h)` from `h ~ 5e-4` introduces a systematic
        // `-h^2 O''(0)` position error (tens of micrometres at a curved ellipsoid pole),
        // breaking seam-loop closure and pushing Newton solvers off the pole; the exact limit
        // point and the exact derivative across the boundary (where it does not vanish) avoid
        // that bias, as does the derivative along the collapsed boundary (`d n'`, or its exact
        // limit direction where that is shorter than the threshold), while the 2nd/3rd
        // derivatives keep the step-off's extrapolation (see the step-off below).
        let n0_len = bu.cross(bv).length();
        // (not upstream, #28776) the limit is taken for a plain evaluation too, below: there
        // the step-off's extrapolation gives the point only to the step's second order, and a
        // smooth pole's row of offset points then fails to close a face's loop at the pole
        // (#28777 review) a Simple evaluation to first order in each parameter takes the limits,
        // the mixed derivative `O_uv` included ([`PoleLimit::collapsed_direction`])
        let simple_pole = do_eval_simple && hu <= 1 && hv <= 1;
        let pole = if (!do_eval_simple || simple_pole)
            && ((bu_len < tol) ^ (bv_len < tol))
            && n0_len < tol
        {
            let eval_domain = if use_ext {
                surface.natural_uv_domain_with_nurb(k)?
            } else {
                domain
            };
            let limit = order_one_pole_limit(
                k,
                surface,
                uv,
                &eval_domain,
                [bu, bv],
                n0_len,
                [base_u_side, base_v_side],
                tol,
                offset_distance,
            );
            if do_eval_simple {
                limit?
            } else {
                ignored(limit)?.flatten()
            }
        } else {
            None
        };
        // main's gate keeps main's use of the limit: a Simple evaluation to first order without
        // the mixed derivative, and a plain one whose offset tangents there are long enough and
        // keep the limit normal's side; otherwise the paths below, as on main
        let pole = pole.filter(|pole| {
            !pole.main_gate || {
                if do_eval_simple {
                    hod <= 1 && !cond_uv
                } else {
                    main_gate_plain_ok(pole, [bu, bv], [hu, hv], offset_distance, tol)
                }
            }
        });
        if simple_pole {
            if let Some(pole) = &pole {
                put(out, 0, b + offset_distance * pole.n)?;
                if cond_uv {
                    // `O_uv = B_uv + d N_uv`, the limit direction over its sign `s`
                    let m4 = surface.evaluate_simple(
                        k,
                        uv,
                        4,
                        4,
                        EvaluateFlags {
                            u_side: base_u_side,
                            v_side: base_v_side,
                            only_upper_half: true,
                            non_zero_tangents: false,
                        },
                    )?;
                    let o_uv = pole.s * pole.collapsed_direction(&m4, offset_distance)?;
                    put(out, hv + 2, o_uv)?;
                }
                if pole.u_degen {
                    if hu >= 1 {
                        put(out, hv + 1, offset_distance * pole.collapsed_dn)?;
                    }
                    if hv >= 1 {
                        put(out, 1, bv + offset_distance * pole.regular_dn(bv)?)?;
                    }
                } else {
                    if hv >= 1 {
                        put(out, 1, offset_distance * pole.collapsed_dn)?;
                    }
                    if hu >= 1 {
                        put(out, hv + 1, bu + offset_distance * pole.regular_dn(bu)?)?;
                    }
                }
                return Ok(());
            }
        }
        // (#28776, #30453) a plain evaluation's nonzero derivative along a smooth pole, taken
        // before the step-off below, which borrows the extension the base is read from: the
        // exact one, `d n'`, where it is no shorter than the step-off's threshold (#28777
        // review), else upstream's nonzero length along the exact limit direction
        let along = match &pole {
            // main's gate: main's direction `s B_uv` at that length
            Some(pole)
                if !do_eval_simple
                    && pole.main_gate
                    && (if pole.u_degen { hu >= 1 } else { hv >= 1 }) =>
            {
                Some((pole.s * at(&pole.m3, 1, 1)?).unitize()? * (tol * 1.1))
            }
            Some(pole) if pole.main_gate => None,
            Some(pole)
                if !do_eval_simple
                    && (offset_distance * pole.collapsed_dn).length() >= tol
                    && (if pole.u_degen { hu >= 1 } else { hv >= 1 }) =>
            {
                Some(offset_distance * pole.collapsed_dn)
            }
            Some(pole) if !do_eval_simple && (if pole.u_degen { hu >= 1 } else { hv >= 1 }) => {
                let m4 = ignored(surface.evaluate_simple(
                    k,
                    uv,
                    4,
                    4,
                    EvaluateFlags {
                        u_side: base_u_side,
                        v_side: base_v_side,
                        only_upper_half: true,
                        non_zero_tangents: false,
                    },
                ))?;
                match m4 {
                    Some(m4) => {
                        let dir = pole.collapsed_direction(&m4, offset_distance)?;
                        if dir.length() >= tol {
                            Some(dir.unitize()? * (tol * 1.1))
                        } else {
                            None
                        }
                    }
                    None => None,
                }
            }
            _ => None,
        };
        // (#28777 review) a plain evaluation to first order that the limits answer whole, each
        // derivative asked for no shorter than the step-off's threshold, needs no step-off: its
        // extrapolation would only be replaced, and where the base stays short beside the pole
        // too (its tangent along the pole within `tol` over the step-off's reach) it finds no
        // step at all
        if let Some(pole) = &pole {
            if !do_eval_simple && hod <= 1 {
                let (regular, wants_across, wants_along) = if pole.u_degen {
                    (bv, hv >= 1, hu >= 1)
                } else {
                    (bu, hu >= 1, hv >= 1)
                };
                let across = if wants_across {
                    let t = regular + offset_distance * pole.regular_dn(regular)?;
                    (t.length() >= tol).then_some(t)
                } else {
                    None
                };
                if (!wants_across || across.is_some()) && (!wants_along || along.is_some()) {
                    put(out, 0, b + offset_distance * pole.n)?;
                    let (across_at, along_at) = if pole.u_degen {
                        (1, hv + 1)
                    } else {
                        (hv + 1, 1)
                    };
                    if let Some(t) = across {
                        put(out, across_at, t)?;
                    }
                    if let Some(t) = along.filter(|_| wants_along) {
                        put(out, along_at, t)?;
                    }
                    return Ok(());
                }
            }
        }
        // only use approx values at poles when not doing a Simple evaluation
        if !do_eval_simple && (bu_len < tol || bv_len < tol) {
            if depth >= MAX_STEPOFF_DEPTH {
                return Err(SolidError::invalid_input(
                    OP_EVAL,
                    "pole step-off recursion deeper than MAX_STEPOFF_DEPTH",
                ));
            }
            let param_step =
                find_nonsingular_stepoff(k, surface, cr_uv, &domain, bu_len, bv_len, tol)?;

            // evaluate at the two step-off points
            let mut mat1 = [Vec3::UNDEF; MAT_LEN];
            let mut mat2 = [Vec3::UNDEF; MAT_LEN];
            let step_uv = cr_uv + param_step;
            self.plain_or_simple(
                k,
                ext,
                depth + 1,
                hod,
                do_eval_simple,
                step_uv,
                [hu, hv],
                [u_side, v_side],
                [base_u_side, base_v_side],
                only_upper_half,
                &mut mat1,
            )?;
            let step_uv = cr_uv + 2.0 * param_step;
            self.plain_or_simple(
                k,
                ext,
                depth + 1,
                hod,
                do_eval_simple,
                step_uv,
                [hu, hv],
                [u_side, v_side],
                [base_u_side, base_v_side],
                only_upper_half,
                &mut mat2,
            )?;

            // linear extrapolation back to the pole
            let extrapolate = |idx: usize| -> Result<Vec3> {
                let v1 = get(&mat1, idx)?;
                let v2 = get(&mat2, idx)?;
                Ok(2.0 * v1 - v2)
            };
            // a first derivative: never return a zero one when not doing a Simple evaluation
            let extrapolate_tangent = |idx: usize| -> Result<Vec3> {
                let mut v1 = get(&mat1, idx)?;
                let mut v2 = get(&mat2, idx)?;
                let mut v0 = 2.0 * v1 - v2;
                if !do_eval_simple && v0.length() < tol {
                    v1 = v1.unitize()?;
                    v2 = v2.unitize()?;
                    v0 = 2.0 * v1 - v2;
                    v0 = v0.unitize_or_z();
                    v0 *= tol * 1.1;
                }
                Ok(v0)
            };

            put(out, 0, extrapolate(0)?)?;
            if hu >= 1 {
                let idx = hv + 1;
                put(out, idx, extrapolate_tangent(idx)?)?;
            }
            if hv >= 1 {
                put(out, 1, extrapolate_tangent(1)?)?;
            }
            if hu >= 2 {
                let idx = 2 * (hv + 1);
                put(out, idx, extrapolate(idx)?)?;
            }
            if cond_uv {
                let idx = hv + 2;
                put(out, idx, extrapolate(idx)?)?;
            }
            if hv >= 2 {
                put(out, 2, extrapolate(2)?)?;
            }
            if hu >= 3 {
                let idx = 3 * (hv + 1);
                put(out, idx, extrapolate(idx)?)?;
            }
            if cond_uuv {
                let idx = 2 * (hv + 1) + 1;
                put(out, idx, extrapolate(idx)?)?;
            }
            if cond_uvv {
                let idx = (hv + 1) + 2;
                put(out, idx, extrapolate(idx)?)?;
            }
            if hv >= 3 {
                put(out, 3, extrapolate(3)?)?;
            }
            // (not upstream, #28776) at a verified smooth pole the point and the derivative
            // across the boundary are the exact limits, not the step-off's extrapolations. The
            // derivative along the collapsed boundary is `d n'` (zero where the normal is constant
            // along it), and a plain evaluation never returns one shorter than the threshold: it is
            // `d n'` where that is long enough (#28777 review), else upstream's nonzero length
            // along the exact limit direction `s O_uv` ([`PoleLimit::collapsed_direction`]), not the step-off's
            // extrapolation, whose first-order terms cancel and leave a second-order direction
            // of either sign (#30453). Either derivative keeps the step-off's where the exact
            // one vanishes (an offset by the radius of curvature there, through its centre):
            // it is taken only where it meets the step-off's nonzero threshold.
            if let Some(pole) = &pole {
                put(out, 0, b + offset_distance * pole.n)?;
                let across = |regular: Vec3| -> Result<Option<Vec3>> {
                    let t = regular + offset_distance * pole.regular_dn(regular)?;
                    Ok((t.length() >= tol).then_some(t))
                };
                if pole.u_degen && hv >= 1 {
                    if let Some(t) = across(bv)? {
                        put(out, 1, t)?;
                    }
                }
                if !pole.u_degen && hu >= 1 {
                    if let Some(t) = across(bu)? {
                        put(out, hv + 1, t)?;
                    }
                }
                if let Some(t) = along {
                    put(out, if pole.u_degen { hv + 1 } else { 1 }, t)?;
                }
            }
            return Ok(());
        }

        // A simple evaluation on a collapsed boundary of the base (a pole) takes the limit
        // from inside the domain (#13610). The collapsed side is read from the base's
        // derivatives and must be in the base's own record, as for main's limit above:
        // the offset's record is not refreshed by `reverse` or `swap_uv`. Orders past
        // MAX_DERIVATIVE, or a point where both or neither side qualifies, keep the path
        // below.
        if do_eval_simple
            && !use_ext
            && collapsed_pole_limit(
                k,
                surface,
                &domain,
                uv,
                hod,
                [hu, hv],
                [base_u_side, base_v_side],
                only_upper_half,
                &d,
                tol,
                offset_distance,
                out,
            )?
        {
            return Ok(());
        }

        // the base normal's numerator N = Bu x Bv
        let mut n = bu.cross(bv);
        let mut l = n.length();
        // beside a collapsed side N is short as the tangent along the side is, and as exact
        // ([`base_derivatives`]): however short, it is the normal's direction; on the side, at
        // the orders no limit above gives, it is 0
        let exact = l < tol
            && n.length_squared() >= f64::MIN_POSITIVE
            && collapsed_sides_near(surface, uv)
                .iter()
                .flatten()
                .any(|side| !side.on);
        // (not upstream, #28776) a short numerator is only degenerate where it vanishes: one
        // the base's net proves nonzero ([`proved_base_normal`]) is the regular normal's,
        // where the base's repaired tangents would take a pole's limit (a short boundary
        // that does not collapse, its normal flipped)
        let (proved, proved_partials) = match (l < tol)
            .then(|| {
                proved_base_normal(
                    k,
                    surface,
                    uv,
                    [base_u_side, base_v_side],
                    b,
                    offset_distance,
                    tol,
                    hb,
                )
            })
            .transpose()?
            .flatten()
        {
            Some((c, partials)) => (Some(c), Some(partials)),
            None => (None, None),
        };
        // (#28776) where the net proved the normal, the normal's derivatives are made from the
        // partials it proved it with: the evaluated ones carry the coordinates' rounding, as
        // large as the short numerator's derivatives beside a steep pole (#13610)
        let d = |i: usize, j: usize| -> Result<Vec3> {
            match &proved_partials {
                Some(partials) if i + j >= 1 && i + j <= hb => at(partials, i, j),
                _ => d(i, j),
            }
        };
        if let Some(c) = proved {
            n = c;
            l = c.length();
            bu = d(1, 0)?;
            bv = d(0, 1)?;
        } else if l < tol && !exact {
            if let Some((_pnt, du, dv)) =
                ignored(surface.evaluate_1st_derivatives(k, uv, true, true))?
            {
                n = du.cross(dv);
                l = n.length();
                if !do_eval_simple {
                    bu = du;
                    bv = dv;
                }
            }
        }

        // any Normal or a 1st deriv vec is zero: replace the zero one
        if !do_eval_simple {
            let bu_length = bu.length();
            let bv_length = bv.length();
            // (#28776) a proved normal stays; only a short tangent is replaced
            let lt = if proved.is_some() {
                bu_length.min(bv_length)
            } else {
                min3(l, bu_length, bv_length)
            };
            if lt < tol {
                let norm = surface.evaluate_normal(k, uv, u_side, v_side)?;
                n = norm;
                l = n.length(); // L will be 1.0, EvaluateNormal returns a normalized vector
                if bu_length < bv_length {
                    let mut du = bv.cross(n).unitize_or_z();
                    du *= tol * 1.1; // Make it big enough: no other info on magnitude.
                    bu = du;
                } else {
                    let mut dv = n.cross(bu).unitize_or_z();
                    dv *= tol * 1.1;
                    bv = dv;
                }
            }
        }

        // Leave this tol at SM_EFF_ZERO: that's where output becomes invalid.
        if l < EFF_ZERO && proved.is_none() && !exact {
            return Err(SolidError::surface(OP_EVAL, SurfaceFailure::NoNormal));
        }

        // never-assigned upstream locals are default SmVector3d values (UNDEF)
        let undef = Vec3::UNDEF;
        let (mut cu, mut cv, mut cuu, mut cuv, mut cvv) = (undef, undef, undef, undef, undef);
        let (mut mu, mut mv, mut muu, mut muv, mut mvv) = (0.0, 0.0, 0.0, 0.0, 0.0);
        let (mut nu, mut nv, mut nuu, mut nuv, mut nvv) = (undef, undef, undef, undef, undef);

        let c = n;
        let m_len = c.length();
        let n = c / m_len;
        put(out, 0, b + offset_distance * n)?;

        if hu >= 1 {
            cu = d(2, 0)?.cross(bv) + bu.cross(d(1, 1)?);
            mu = n.dot(cu);
            nu = (cu - mu * n) / m_len;
            put(out, hv + 1, bu + offset_distance * nu)?;
        }
        if hv >= 1 {
            cv = d(1, 1)?.cross(bv) + bu.cross(d(0, 2)?);
            mv = n.dot(cv);
            nv = (cv - mv * n) / m_len;
            put(out, 1, bv + offset_distance * nv)?;
        }
        // Near a verified collapsed boundary pole (within `EFF_ZERO_SQRT` of a singular
        // boundary), `m_len = |Bu x Bv|` vanishes linearly while `|Cu|` or `|Cv|` stays O(1),
        // so dividing by `m_len^2` in 2nd/3rd derivatives of the unit normal suffers
        // catastrophic O(eps / d^2) cancellation (corrupting e.g. `O_uv` in `is_singularity`).
        // Keep the accurate point and 1st derivatives above, linearly extrapolate the higher
        // derivatives from a nonsingular step-off, and still fall through to the common
        // non-zero tangent repair below.
        let mut higher_done = false;
        if !do_eval_simple && depth == 0 && (hu >= 2 || hv >= 2 || cond_uv) {
            let eval_domain = if use_ext {
                surface.natural_uv_domain_with_nurb(k)?
            } else {
                domain
            };
            let near_side = if bu_len < bv_len && eval_domain.y_length() > 0.0 {
                let v_near = EFF_ZERO_SQRT * eval_domain.y_length();
                if (uv.y - eval_domain.v_min()).abs() <= v_near {
                    Some(SS_VMIN)
                } else if (eval_domain.v_max() - uv.y).abs() <= v_near {
                    Some(SS_VMAX)
                } else {
                    None
                }
            } else if bv_len < bu_len && eval_domain.x_length() > 0.0 {
                let u_near = EFF_ZERO_SQRT * eval_domain.x_length();
                if (uv.x - eval_domain.u_min()).abs() <= u_near {
                    Some(SS_UMIN)
                } else if (eval_domain.u_max() - uv.x).abs() <= u_near {
                    Some(SS_UMAX)
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(side_bit) = near_side {
                let cu_len = if hu >= 1 {
                    cu.length()
                } else {
                    (d(2, 0)?.cross(bv) + bu.cross(d(1, 1)?)).length()
                };
                let cv_len = if hv >= 1 {
                    cv.length()
                } else {
                    (d(1, 1)?.cross(bv) + bu.cross(d(0, 2)?)).length()
                };
                let c_scale =
                    (cu_len * eval_domain.x_length()).max(cv_len * eval_domain.y_length());
                if m_len < EFF_ZERO_SQRT * c_scale
                    && ignored(base_singularities(k, surface))?
                        .is_some_and(|sing| (sing & side_bit) != 0)
                {
                    if let Some(param_step) = ignored(find_nonsingular_stepoff(
                        k, surface, cr_uv, &domain, bu_len, bv_len, tol,
                    ))? {
                        let mut mat1 = [Vec3::UNDEF; MAT_LEN];
                        let mut mat2 = [Vec3::UNDEF; MAT_LEN];
                        self.plain_or_simple(
                            k,
                            ext,
                            depth + 1,
                            hod,
                            do_eval_simple,
                            cr_uv + param_step,
                            [hu, hv],
                            [u_side, v_side],
                            [base_u_side, base_v_side],
                            only_upper_half,
                            &mut mat1,
                        )?;
                        self.plain_or_simple(
                            k,
                            ext,
                            depth + 1,
                            hod,
                            do_eval_simple,
                            cr_uv + 2.0 * param_step,
                            [hu, hv],
                            [u_side, v_side],
                            [base_u_side, base_v_side],
                            only_upper_half,
                            &mut mat2,
                        )?;
                        let extrapolate = |idx: usize| -> Result<Vec3> {
                            let v1 = get(&mat1, idx)?;
                            let v2 = get(&mat2, idx)?;
                            Ok(2.0 * v1 - v2)
                        };
                        if hu >= 2 {
                            let idx = 2 * (hv + 1);
                            put(out, idx, extrapolate(idx)?)?;
                        }
                        if cond_uv {
                            let idx = hv + 2;
                            put(out, idx, extrapolate(idx)?)?;
                        }
                        if hv >= 2 {
                            put(out, 2, extrapolate(2)?)?;
                        }
                        if hu >= 3 {
                            let idx = 3 * (hv + 1);
                            put(out, idx, extrapolate(idx)?)?;
                        }
                        if cond_uuv {
                            let idx = 2 * (hv + 1) + 1;
                            put(out, idx, extrapolate(idx)?)?;
                        }
                        if cond_uvv {
                            let idx = (hv + 1) + 2;
                            put(out, idx, extrapolate(idx)?)?;
                        }
                        if hv >= 3 {
                            put(out, 3, extrapolate(3)?)?;
                        }
                        higher_done = true;
                    }
                }
            }
        }
        if !higher_done {
            if hu >= 2 {
                cuu = d(3, 0)?.cross(bv) + (2.0 * d(2, 0)?).cross(d(1, 1)?) + bu.cross(d(2, 1)?);
                muu = (cu.dot(cu) + c.dot(cuu) - mu * mu) / m_len;
                nuu = (cuu - 2.0 * mu * nu - muu * n) / m_len;
                put(out, 2 * (hv + 1), d(2, 0)? + offset_distance * nuu)?;
            }
            if cond_uv {
                // (Buv x Buv vanishes)
                cuv = d(2, 1)?.cross(bv) + d(2, 0)?.cross(d(0, 2)?) + bu.cross(d(1, 2)?);
                muv = (cu.dot(cv) + c.dot(cuv) - mu * mv) / m_len;
                nuv = (cuv - mu * nv - mv * nu - muv * n) / m_len;
                put(out, hv + 2, d(1, 1)? + offset_distance * nuv)?;
            }
            if hv >= 2 {
                cvv = d(1, 2)?.cross(bv) + (2.0 * d(1, 1)?).cross(d(0, 2)?) + bu.cross(d(0, 3)?);
                mvv = (cv.dot(cv) + c.dot(cvv) - mv * mv) / m_len;
                nvv = (cvv - 2.0 * mv * nv - mvv * n) / m_len;
                put(out, 2, d(0, 2)? + offset_distance * nvv)?;
            }
            if hu >= 3 {
                let cuuu = d(4, 0)?.cross(bv)
                    + (3.0 * d(3, 0)?).cross(d(1, 1)?)
                    + (3.0 * d(2, 0)?).cross(d(2, 1)?)
                    + bu.cross(d(3, 1)?);
                let muuu = (3.0 * cu.dot(cuu) + c.dot(cuuu) - 3.0 * mu * muu) / m_len;
                let nuuu = (cuuu - 3.0 * mu * nuu - 3.0 * muu * nu - muuu * n) / m_len;
                put(out, 3 * (hv + 1), d(3, 0)? + offset_distance * nuuu)?;
            }
            if cond_uuv {
                let cuuv = d(3, 1)?.cross(bv)
                    + d(3, 0)?.cross(d(0, 2)?)
                    + d(2, 1)?.cross(d(1, 1)?)
                    + (2.0 * d(2, 0)?).cross(d(1, 2)?)
                    + bu.cross(d(2, 2)?);
                let muuv =
                    (cuu.dot(cv) + 2.0 * cu.dot(cuv) + c.dot(cuuv) - muu * mv - 2.0 * mu * muv)
                        / m_len;
                let nuuv =
                    (cuuv - mv * nuu - 2.0 * muv * nu - 2.0 * mu * nuv - muu * nv - muuv * n)
                        / m_len;
                put(out, 2 * (hv + 1) + 1, d(2, 1)? + offset_distance * nuuv)?;
            }
            if cond_uvv {
                let cuvv = d(2, 2)?.cross(bv)
                    + (2.0 * d(2, 1)?).cross(d(0, 2)?)
                    + (-1.0 * d(1, 2)?).cross(d(1, 1)?)
                    + d(2, 0)?.cross(d(0, 3)?)
                    + bu.cross(d(1, 3)?);
                let muvv =
                    (cvv.dot(cu) + 2.0 * cv.dot(cuv) + c.dot(cuvv) - mvv * mu - 2.0 * mv * muv)
                        / m_len;
                let nuvv =
                    (cuvv - mu * nvv - 2.0 * muv * nv - 2.0 * mv * nuv - mvv * nu - muvv * n)
                        / m_len;
                put(out, (hv + 1) + 2, d(1, 2)? + offset_distance * nuvv)?;
            }
            if hv >= 3 {
                let cvvv = d(1, 3)?.cross(bv)
                    + (3.0 * d(1, 2)?).cross(d(0, 2)?)
                    + (3.0 * d(1, 1)?).cross(d(0, 3)?)
                    + bu.cross(d(0, 4)?);
                let mvvv = (3.0 * cv.dot(cvv) + c.dot(cvvv) - 3.0 * mv * mvv) / m_len;
                let nvvv = (cvvv - 3.0 * mv * nvv - 3.0 * mvv * nv - mvvv * n) / m_len;
                put(out, 3, d(0, 3)? + offset_distance * nvvv)?;
            }
        }

        if !do_eval_simple {
            let surface = if use_ext {
                ext.current().ok_or_else(|| {
                    Failure::new(
                        OP_EVAL,
                        SurfaceFailure::Defect {
                            why: "the extended surface in use is missing, though select_surface says it is in use only when there is one or it has just made one",
                        },
                    )
                    .with_status(SM_ERR_NULL_POINTER)
                    .into_error()
                })?
            } else {
                base
            };
            // replace zero first derivatives by short base tangents
            let tolerance = EFF_ZERO * (1.0 + get(out, 0)?.max_dimension());
            if hu > 0 && get(out, hv + 1)?.length_squared() < tolerance * tolerance {
                if let Some((_pnt, du, _dv)) =
                    ignored(surface.evaluate_1st_derivatives(k, uv, true, true))?
                {
                    if du.length_squared() > tolerance * tolerance {
                        let du = du.unitize_or_z();
                        put(out, hv + 1, du * tolerance * 1.1)?;
                    }
                }
            }
            if hv > 0 && get(out, 1)?.length_squared() < tolerance * tolerance {
                if let Some((_pnt, _du, dv)) =
                    ignored(surface.evaluate_1st_derivatives(k, uv, true, true))?
                {
                    if dv.length_squared() > tolerance * tolerance {
                        let dv = dv.unitize_or_z();
                        put(out, 1, dv * tolerance * 1.1)?;
                    }
                }
            }
        }
        let _ = (cuv, mvv, nvv, muv, nuv);
        Ok(())
    }

    // ---- inversion and edits ---------------------------------------------------------------

    /// The parameter of `point_on_surf` in `anal_domain` and its location
    /// (`STEPInversion`): the base surface's inversion with the tolerance widened by the
    /// offset distance, retried on the extended surface (unwidened tolerance) when it
    /// fails or finds the point exterior; a result whose offset point (`EvaluatePoint`,
    /// which may extend the base for this call only, see
    /// [`OffsetSurface::step_inversion_extending`]) is farther than `tol_3d` from
    /// `point_on_surf` fails.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a result off the offset; those of the inversions and of
    /// [`OffsetSurface::evaluate_point`].
    pub fn step_inversion(
        &self,
        k: &Kernel,
        anal_domain: &Extent2d,
        point_on_surf: Point3,
        tol_3d: f64,
        uv_guess: Option<Point2>,
    ) -> Result<(Point2, LocationType)> {
        let offset_tol = tol_3d + self.offset_distance.get().abs();
        let base = self
            .surface
            .step_inversion(k, anal_domain, point_on_surf, offset_tol, uv_guess);
        self.with_extension(|ext| {
            self.step_inversion_with(ext, base, k, anal_domain, point_on_surf, tol_3d, uv_guess)
        })
    }

    /// [`OffsetSurface::step_inversion`], storing an extension its `EvaluatePoint` makes,
    /// and, for an offset base, the one the base's inversion makes (upstream's `const`
    /// evaluators store it in the base offset).
    ///
    /// # Errors
    ///
    /// Those of [`OffsetSurface::step_inversion`].
    pub fn step_inversion_extending(
        &mut self,
        k: &Kernel,
        anal_domain: &Extent2d,
        point_on_surf: Point3,
        tol_3d: f64,
        uv_guess: Option<Point2>,
    ) -> Result<(Point2, LocationType)> {
        let offset_tol = tol_3d + self.offset_distance.get().abs();
        let base = match self.surface.kind_mut() {
            SurfaceKind::OffsetSurface(inner) => {
                inner.step_inversion_extending(k, anal_domain, point_on_surf, offset_tol, uv_guess)
            }
            _ => self
                .surface
                .step_inversion(k, anal_domain, point_on_surf, offset_tol, uv_guess),
        };
        let r = self.with_extension(|ext| {
            self.step_inversion_with(ext, base, k, anal_domain, point_on_surf, tol_3d, uv_guess)
        });
        self.fold_pending_extension();
        r
    }

    /// The body of [`OffsetSurface::step_inversion`] after the base surface's
    /// inversion (`base`), with the extension of the call.
    fn step_inversion_with(
        &self,
        ext: &mut Extension<'_>,
        base: Result<(Point2, LocationType)>,
        k: &Kernel,
        anal_domain: &Extent2d,
        point_on_surf: Point3,
        tol_3d: f64,
        uv_guess: Option<Point2>,
    ) -> Result<(Point2, LocationType)> {
        let mut result = base;
        let retry = match &result {
            Ok((_, location)) => *location == LocationType::Exterior,
            Err(e) if e.is_unported_or_cancelled() => return result,
            Err(_) => true,
        };
        if retry {
            if let Some(e) = ext.current() {
                result = e.step_inversion(k, anal_domain, point_on_surf, tol_3d, uv_guess);
            }
        }
        let (uv, location) = result?;
        let pt = self.point_with(k, ext, uv)?;
        if pt.distance(point_on_surf) > tol_3d {
            return Err(SolidError::surface(
                OP_INV,
                SurfaceFailure::InvertedPointOffOffset,
            ));
        }
        Ok((uv, location))
    }

    /// Reverses the base surface (and the extended surface) in `param`'s direction
    /// (`Reverse`).
    ///
    /// # Errors
    ///
    /// Those of [`Surface::reverse`].
    pub fn reverse(&mut self, k: &Kernel, param: SurfParamType) -> Result<()> {
        self.fold_pending_extension();
        self.surface.reverse(k, param)?;
        if let Some(e) = self.extended_surface.as_deref_mut() {
            e.reverse(k, param)?;
        }
        Ok(())
    }

    /// Swaps `u` and `v` of the extended and the owned base surface, negating the
    /// distance once (`SwapUV`). With an extension present, the base's swap keeps the
    /// extension's one negation, where upstream negates again and leaves the offset on
    /// the wrong side of its base (WR-164).
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the base surface is not owned (after the extended surface was
    /// swapped); those of [`Surface::swap_uv`].
    pub fn swap_uv(&mut self, k: &Kernel) -> Result<()> {
        self.swap_uv_notifying(k, &mut |_, _, _| Ok(()))
    }

    /// [`OffsetSurface::swap_uv`] with the extended and base surfaces' edit
    /// notifications sent through `notify` ([`Surface::swap_uv_notifying`]); the offset
    /// surface notifies nothing itself, as upstream.
    ///
    /// # Errors
    ///
    /// Those of [`OffsetSurface::swap_uv`] and of `notify`.
    pub(crate) fn swap_uv_notifying(
        &mut self,
        k: &Kernel,
        notify: &mut crate::surface::surface::p2::SurfaceEditNotify<'_>,
    ) -> Result<()> {
        self.fold_pending_extension();
        let mut swapped_extension = false;
        if let Some(e) = self.extended_surface.as_deref_mut() {
            e.swap_uv_notifying(k, notify)?;
            self.offset_distance.set(-self.offset_distance.get());
            swapped_extension = true;
        }
        if self.owns_surface {
            self.surface.swap_uv_notifying(k, notify)?;
            // WR-164: the extension's swap already negated the distance (the normal
            // flipped); negating again for the base leaves it on the wrong side.
            if !swapped_extension {
                self.offset_distance.set(-self.offset_distance.get());
            }
        } else {
            // Can not swap UV if I do not own the surface
            return Err(SolidError::surface(
                OP_EDIT,
                SurfaceFailure::BaseSurfaceNotOwned,
            ));
        }
        Ok(())
    }

    /// Scales (optionally, uniform only: the distance scales too) then rotates and
    /// moves the extended and the owned base surface (`Transform`); the identity changes
    /// nothing.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a non-uniform scale, or when the base surface is not owned (after
    /// the distance and the extended surface were changed); those of
    /// [`Surface::transform`].
    pub fn transform(
        &mut self,
        k: &Kernel,
        rotate_n_move: &Axis2Placement,
        scale: Option<Vec3>,
    ) -> Result<()> {
        self.transform_at_depth(k, rotate_n_move, scale, 0)
    }

    pub(crate) fn transform_at_depth(
        &mut self,
        k: &Kernel,
        rotate_n_move: &Axis2Placement,
        scale: Option<Vec3>,
        depth: usize,
    ) -> Result<()> {
        self.fold_pending_extension();
        let identity_scale = Vec3::new(1.0, 1.0, 1.0);
        if rotate_n_move.is_identity(EFF_ZERO) && scale.is_none_or(|s| s.approx_eq(identity_scale))
        {
            return Ok(());
        }
        if let Some(s) = scale {
            if are_same(s.x, s.y) && are_same(s.x, s.z) {
                // (upstream: x * distance; the product is the same either way round)
                self.offset_distance.set(self.offset_distance.get() * s.x);
            } else {
                // OffsetSurface NonUniform scaling not supported
                return Err(SolidError::surface(
                    OP_EDIT,
                    SurfaceFailure::ScaleNotUniform,
                ));
            }
        }
        if let Some(e) = self.extended_surface.as_deref_mut() {
            e.transform_at_depth(k, rotate_n_move, scale, depth + 1)?;
        }
        if self.owns_surface {
            self.surface
                .transform_at_depth(k, rotate_n_move, scale, depth + 1)?;
        } else {
            // Can not transform if I do not own the surface
            return Err(SolidError::surface(
                OP_EDIT,
                SurfaceFailure::BaseSurfaceNotOwned,
            ));
        }
        Ok(())
    }

    /// Trims to `trim_domain` (`TrimWithDomain`): corners outside the base domain are
    /// evaluated first (which may extend and store the extended surface); the extended
    /// surface is trimmed, and the owned base surface when the domain does not grow.
    /// `trim_domain` may be snapped by the trims.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the base surface is not owned (after the other edits); those of
    /// the evaluations and of [`Surface::trim_with_domain`].
    pub fn trim_with_domain(&mut self, k: &Kernel, trim_domain: &mut Extent2d) -> Result<()> {
        self.fold_pending_extension();
        let base_domain = self.surface.natural_uv_domain_with_nurb(k)?;
        let mut gets_bigger = false;
        if !base_domain.contains_point(trim_domain.min(), 0.0) {
            self.evaluate_point_extending(k, trim_domain.min())?;
            gets_bigger = true;
        }
        if !base_domain.contains_point(trim_domain.max(), 0.0) {
            self.evaluate_point_extending(k, trim_domain.max())?;
            gets_bigger = true;
        }
        if let Some(e) = self.extended_surface.as_deref_mut() {
            e.trim_with_domain(k, trim_domain)?;
        }
        if self.owns_surface && !gets_bigger {
            self.surface.trim_with_domain(k, trim_domain)?;
        }
        if !self.owns_surface {
            return Err(SolidError::surface(
                OP_EDIT,
                SurfaceFailure::BaseSurfaceNotOwned,
            ));
        }
        Ok(())
    }

    // ---- database ---------------------------------------------------------------------------

    /// Reads an offset surface written by `WriteToDB` (`ReadFromDB`): the distance, the
    /// extension and periodicity flags, whether an extended surface follows, then the
    /// base (and extended) surface records. The new offset owns its base; its
    /// singularities are the base's `GetSingularities` (not stored in the file).
    ///
    /// # Errors
    ///
    /// Those of the reader and of [`Surface::read_from_db`]; `InvalidInput` for an
    /// unreadable type header (undefined upstream) or nesting too deep; those of
    /// [`Surface::get_singularities`].
    pub fn read_from_db(k: &Kernel, db: &mut DatabaseReader, version: u64) -> Result<Self> {
        db.enter_nested(OP_READ)?;
        let result = read_body(k, db, version);
        db.leave_nested();
        result
    }

    /// `WriteToDB`: writes the offset distance, the extension and periodicity flags
    /// and whether there is an extended surface, then the base surface and the
    /// extended surface (if any), each with its type header. `depth` is this
    /// surface's nesting depth (see [`write_surface_at`]).
    ///
    /// # Errors
    ///
    /// Those of [`write_surface_at`] for the base and extended surfaces.
    pub fn write_to_db(&self, db: &mut DatabaseWriter, version: u64, depth: usize) -> Result<()> {
        let ascii = db.file_type() == FileType::Ascii;
        let distance = self.offset_distance.get();
        let allow = i32::from(self.allow_extension);
        self.with_current_extension(|extended| {
            let has_extended = i32::from(extended.is_some());
            if ascii {
                db.out_f64(distance);
                db.out_str(" SmOffsetSurface Offset Distance \n");
                db.out_i64(allow.into());
                db.out_str(" SmOffsetSurface Allow Extension \n");
                db.out_i64(self.is_periodic_on_u.into());
                db.out_str(" SmOffsetSurface PeriodicOnU \n");
                db.out_i64(self.is_periodic_on_v.into());
                db.out_str(" SmOffsetSurface PeriodicOnV \n");
                db.out_i64(has_extended.into());
                db.out_str(" SmOffsetSurface HasExtendedSurface \n");
            } else {
                db.write_double(distance);
                db.write_boolean(allow);
                db.write_boolean(self.is_periodic_on_u);
                db.write_boolean(self.is_periodic_on_v);
                db.write_boolean(has_extended);
            }

            if ascii {
                db.out_str(" OffsetSurface->BaseSurface \n");
            }
            db.write_type(self.surface.type_code(), None);
            write_surface_at(&self.surface, db, version, depth + 1)?;
            if let Some(e) = extended {
                if ascii {
                    db.out_str(" OffsetSurface->ExtendedSurface \n");
                }
                db.write_type(e.type_code(), None);
                write_surface_at(e, db, version, depth + 1)?;
            } else if ascii {
                db.out_str("Has No OffsetSurface->ExtendedSurface \n");
            }
            Ok(())
        })
    }
}

/// Maximum wrapper depth accepted by offset construction and restoration.
///
/// Bounds recursive domain queries, edits, cloning and destruction on wasm32. The
/// crate-wide [`MAX_GEOMETRY_NESTING`], counted across curves, surfaces and volumes;
/// equal to the database reader's bound
/// ([`MAX_READ_NESTING`](crate::topology::database_io::MAX_READ_NESTING)).
pub const MAX_SURFACE_NESTING: usize = MAX_GEOMETRY_NESTING;

/// Check `surface` (at `depth`) and everything it owns, without recursion.
fn check_surface_nesting(surface: &Surface, depth: usize, op: &'static str) -> Result<()> {
    check_geometry_nesting(NestedGeometry::Surface(surface), depth, op)
}

/// `GetNaturalUVDomain` of an offset over `base` with `extended`.
fn domain_with(base: &Surface, extended: Option<&Surface>) -> Extent2d {
    // (kernel-free: OffsetSurface::natural_uv_domain_with_nurb is the lazy-safe form)
    extended.map_or_else(
        || base.natural_uv_domain_if_built(),
        Surface::natural_uv_domain_if_built,
    )
}

/// An ASCII `SmBoolean`: `0` when the extraction fails.
fn ascii_bool(db: &mut DatabaseReader) -> i32 {
    let v = db
        .in_stream_mut()
        .and_then(InputStream::extract_int)
        .unwrap_or(0);
    db.go_to_next_line();
    v
}

/// A surface type header (`ReadType`).
fn read_surface_type(db: &mut DatabaseReader) -> Result<i64> {
    db.read_type(false)?
        .type_code
        .ok_or_else(|| SolidError::invalid_input(OP_READ, "surface type not read"))
}

/// The body of [`OffsetSurface::read_from_db`].
fn read_body(k: &Kernel, db: &mut DatabaseReader, version: u64) -> Result<OffsetSurface> {
    let ascii = db.file_type() == FileType::Ascii;

    // read the members
    let (offset_distance, allow_extension, is_periodic_on_u, is_periodic_on_v, has_extended) =
        if ascii {
            let d = db
                .in_stream_mut()
                .and_then(InputStream::extract_double)
                .unwrap_or(0.0);
            db.go_to_next_line();
            let allow = ascii_bool(db);
            let pu = ascii_bool(db);
            let pv = ascii_bool(db);
            let has_ext = ascii_bool(db);
            (d, allow, pu, pv, has_ext)
        } else {
            let d = db.read_double()?;
            let allow = db.read_boolean()?;
            let pu = db.read_boolean()?;
            let pv = db.read_boolean()?;
            let has_ext = db.read_boolean()?;
            (d, allow, pu, pv, has_ext)
        };

    // base surface
    if ascii {
        db.go_to_next_line();
    }
    let base_type = read_surface_type(db)?;
    let base_surface = Surface::read_from_db(k, base_type, db, version)?;

    // extended surface
    if ascii {
        db.go_to_next_line();
    }
    let extended_surface = if has_extended != 0 {
        let extended_type = read_surface_type(db)?;
        Some(Box::new(Surface::read_from_db(
            k,
            extended_type,
            db,
            version,
        )?))
    } else {
        None
    };

    check_surface_nesting(&base_surface, 1, OP_READ)?;
    if let Some(extended) = extended_surface.as_deref() {
        check_surface_nesting(extended, 1, OP_READ)?;
    }
    // pOffsetSurface->m_pSurface->SetOwner(pOffsetSurface) (before the singularities)
    let mut base_surface = base_surface;
    base_surface.set_surface_owner(BASE_OWNER, None);
    // regen here - this data is not persistent
    let singularities = base_singularities(k, &base_surface)?;

    Ok(OffsetSurface {
        offset_distance: F64Cell::new(offset_distance),
        allow_extension: allow_extension != 0,
        owns_surface: true,
        surface: Box::new(base_surface),
        extended_surface,
        pending_extension: PendingExtension::default(),
        is_periodic_on_u,
        is_periodic_on_v,
        singularities,
    })
}

// ---- sm_ExtendSurface ------------------------------------------------------------------------

/// The NURB of a B-spline kind surface (`GetOrCreateGwNurbPointer`, which calls the
/// virtual `MakeNurb` when it is missing): the B-spline's (a plain B-spline cannot make
/// one), the plane's (made on a copy when missing), the surface of revolution's (also
/// of a cone, cylinder, sphere or torus) and the surface of extrusion's. A lazy
/// analytic's missing NURB is made with the kernel's tolerances and kept on the surface
/// ([`Surface::kind_with_nurb`], as its evaluations make it); a make that leaves none
/// (a failing `MakeNurb`, whose status upstream ignores) is `SM_ERR_NULL_POINTER`.
fn nurb_of(k: &Kernel, surface: &Surface) -> Result<crate::nurbs::srf_basic::Surface> {
    let missing = || SolidError::surface(OP_EXTEND, SurfaceFailure::NoNurb);
    match surface.kind_with_nurb(k)? {
        SurfaceKind::BSpline(b) => b.gw_nurb().cloned().ok_or_else(missing),
        SurfaceKind::Plane(p) => p.base_with_nurb()?.gw_nurb().cloned().ok_or_else(missing),
        SurfaceKind::SurfOfRevolution(s) => s.base().gw_nurb().cloned().ok_or_else(missing),
        SurfaceKind::SurfOfExtrusion(s) => s.base().gw_nurb().cloned().ok_or_else(missing),
        SurfaceKind::Cone(s) => s.rev().base().gw_nurb().cloned().ok_or_else(missing),
        SurfaceKind::Sphere(s) => s.base().base().gw_nurb().cloned().ok_or_else(missing),
        SurfaceKind::Torus(s) => s.base().base().gw_nurb().cloned().ok_or_else(missing),
        // (the fork's SmProceduralBlend: its net's NURB)
        SurfaceKind::ProceduralBlend(pb) => pb.net().gw_nurb().cloned().ok_or_else(missing),
        // (the fork's SmBallPatch is an SmBSplineSurface too: its net)
        SurfaceKind::BallPatch(pb) => pb.net().gw_nurb().cloned().ok_or_else(missing),
        _ => Err(missing()),
    }
}

/// One NLib G1R extension of `surface` reaching `uv` (the fork's `sm_ExtendToward`).
///
/// A first evaluation that fails once it has stored the copy to extend is evaluated
/// again on that copy, as upstream's `sm_ExtendSurface` does with its second
/// `N_SrfEvalPtDerivsUnbounded` call: the closedness test of a base with a degenerate
/// side (a cone's apex row) fails its derivative angle there after storing the closed
/// directions, and the second call extends the stored copy (#18921).
fn extend_toward(k: &Kernel, surface: &Surface, uv: Point2) -> Result<Surface> {
    let sur = nurb_of(k, surface)?;
    let mut esur: Option<UnboundedExtension> = None;
    let mut made = eval_pt_derivs_unbounded(&sur, uv.x, uv.y, 0, ExtendContinuity::G1R, &mut esur);
    if let Err(e) = &made {
        if !e.is_unported_or_cancelled() && esur.is_some() {
            made = eval_pt_derivs_unbounded(&sur, uv.x, uv.y, 0, ExtendContinuity::G1R, &mut esur);
        }
    }
    match made {
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(e) => {
            return Err(
                Failure::new(OP_EXTEND, SurfaceFailure::ExtensionTowardFailed)
                    .caused_by(e)
                    .into_error(),
            )
        }
        Ok(_) => {}
    }
    let ext = esur.ok_or_else(|| {
        SolidError::invalid_input(
            OP_EXTEND,
            "no extension made (upstream reads an empty NURB)",
        )
    })?;
    Ok(Surface::from(BSplineSurface::from_gw_nurb(&ext.surface)))
}

/// `smos_Min(a, b)`: `a < b ? a : b`.
fn smos_min(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// `smos_Max(a, b)`: `a > b ? a : b`.
fn smos_max(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// `a > b` (false for a `NaN` operand), as the fork's `!(a > b)` tests read it.
fn gt(a: f64, b: f64) -> bool {
    a.partial_cmp(&b) == Some(core::cmp::Ordering::Greater)
}

/// `a <= b` (false for a `NaN` operand).
fn le(a: f64, b: f64) -> bool {
    matches!(
        a.partial_cmp(&b),
        Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal)
    )
}

/// A control point and its weight (the fork's `sm_CPt`).
#[derive(Debug, Clone, Copy)]
pub(super) struct WeightedPoint {
    pub(super) p: Point3,
    pub(super) w: f64,
}

/// `x` turned by `t` (radians) about the line through `o` along unit `a` (the fork's
/// `sm_TurnAbout`).
fn turn_about(x: Point3, o: Point3, a: Vec3, t: f64) -> Point3 {
    let v = x - o;
    o + v * det::cos(t) + a.cross(v) * det::sin(t) + a * (a.dot(v) * (1.0 - det::cos(t)))
}

/// The control points of `n` spans of `angle` (a quarter turn at most) carrying on, about
/// the line through `o` along unit `a`, the circle that ends at `e`: middle, end, middle,
/// end, ... (the fork's `sm_ArcSpans`; the rational quadratic arc, its middle point where
/// the end tangents meet at weight `cos(angle / 2)` times the end's).
pub(super) fn arc_spans(
    e: WeightedPoint,
    o: Point3,
    a: Vec3,
    n: usize,
    angle: f64,
) -> Vec<WeightedPoint> {
    let c = det::cos(0.5 * angle);
    let foot = o + a * a.dot(e.p - o);
    let mut out = Vec::new();
    for k in 1..=n {
        let mid = turn_about(e.p, o, a, (k as f64 - 0.5) * angle);
        out.push(WeightedPoint {
            p: foot + (mid - foot) * (1.0 / c),
            w: e.w * c,
        });
        out.push(WeightedPoint {
            p: turn_about(e.p, o, a, k as f64 * angle),
            w: e.w,
        });
    }
    out
}

/// The radial part of `x` about the line through `o` along unit `z` (the fork's
/// `sm_Radial`).
fn radial(x: Point3, o: Point3, z: Vec3) -> Vec3 {
    let v = x - o;
    v - z * z.dot(v)
}

/// How a cylinder's, cone's, sphere's or torus's NURB is carried on round its axis (the
/// fork's `sm_RotTurn`, tangency-labs/smlib@b298cc2).
#[derive(Debug, Clone, Copy, Default)]
struct RotTurn {
    /// The NURB direction round the axis: 0 = u, 1 = v.
    rot: usize,
    /// Each extension span's angle, radians: a quarter turn at most.
    angle: f64,
    /// Each extension span's parameter length (the base domain's per radian).
    span: f64,
    /// The spans on either side that close the turn.
    close: usize,
    /// The closed turn's parameters: `close` spans past either end of the base.
    lo: f64,
    /// See [`RotTurn::lo`].
    hi: f64,
    /// The base domain's parameters round the axis, from which the extension's spans count.
    min: f64,
    /// See [`RotTurn::min`].
    max: f64,
}

impl RotTurn {
    /// Whether the extension that reaches `lo` and `hi` round the axis, in whole spans
    /// ([`as_itself_spans`]) from the base's ends, reaches round the turn: as many spans as
    /// close it on both sides together, an extension as wide as the turn or wider. Counted
    /// on the spans themselves, not on `lo` and `hi`: a partial turn's spans past one end
    /// overshoot it, and spans that together go round the turn would otherwise build an
    /// extension that covers part of it twice (an 80 deg arc asked for 180 deg: 430 deg).
    fn closed_by(&self, lo: f64, hi: f64) -> bool {
        let below = spans_past(self.span, self.min, lo, -1.0);
        let above = spans_past(self.span, self.max, hi, 1.0);
        below.saturating_add(above) >= self.close.saturating_mul(2)
    }
}

/// How the generator of a surface [`extend_as_itself`] continues is carried on.
#[derive(Debug, Clone, Copy)]
enum Generator {
    /// A cone's or cylinder's: a line.
    Line,
    /// A sphere's: a circle about the axis's origin.
    Sphere,
    /// A torus's: a circle about the tube's centre, `major` from the axis.
    Torus {
        /// The torus's major radius.
        major: f64,
    },
    /// A surface of revolution's whose generator is an arc of one circle
    /// ([`generator_is_circle`], the fork's tangency-labs/smlib@43fd6b6): about `centre`,
    /// the arc `angle` radians.
    Circle {
        /// The circle's centre, in the first column's meridian plane.
        centre: Point3,
        /// The arc's angle, radians.
        angle: f64,
    },
}

/// The defect of [`revolution_of`] on a surface that is not one it reads: every caller asks
/// it only of a surface that continues as itself ([`OffsetSurface::continues_as_itself`]
/// or [`extends_as_itself`]), each of which it reads.
const fn not_as_itself() -> SurfaceFailure {
    SurfaceFailure::Defect {
        why: "the surface is not a cylinder, cone, sphere or torus, nor a surface of revolution whose generator is a circle, though every caller checked it continues as itself, which only those do",
    }
}

/// The surface of revolution of a cylinder, cone, sphere or torus (its NURB made), or of a
/// surface of revolution whose generator is a circle ([`generator_is_circle`]), and how
/// its generator continues.
fn revolution_of<'a>(
    k: &Kernel,
    surface: &'a Surface,
) -> Result<(&'a SurfOfRevolution, Generator)> {
    match surface.kind_with_nurb(k)? {
        SurfaceKind::Cone(c) => Ok((c.rev(), Generator::Line)),
        SurfaceKind::Sphere(s) => Ok((s.base(), Generator::Sphere)),
        SurfaceKind::Torus(t) => Ok((
            t.base(),
            Generator::Torus {
                major: t.major_radius(),
            },
        )),
        SurfaceKind::SurfOfRevolution(r) => match generator_is_circle(r) {
            Some((centre, angle)) => Ok((r, Generator::Circle { centre, angle })),
            None => Err(SolidError::surface(OP_EXTEND, not_as_itself())),
        },
        _ => Err(SolidError::surface(OP_EXTEND, not_as_itself())),
    }
}

/// Whether `sm_ExtendSurface` extends `surface` as itself (`extend_as_itself`, its
/// `bAsItself`): a cylinder, cone, sphere or torus, or (the fork's tangency-labs/smlib@43fd6b6) a surface of revolution whose
/// generator is an arc of one circle. A NURB that cannot be made is not one.
pub(crate) fn extends_as_itself(k: &Kernel, surface: &Surface) -> bool {
    match surface.kind() {
        SurfaceKind::Cone(_) | SurfaceKind::Sphere(_) | SurfaceKind::Torus(_) => true,
        SurfaceKind::SurfOfRevolution(_) => match surface.kind_with_nurb(k) {
            Ok(SurfaceKind::SurfOfRevolution(r)) => generator_is_circle(r).is_some(),
            _ => false,
        },
        _ => false,
    }
}

/// One parameter direction of [`closed_turn`]: its interval, and whether it wraps there.
pub(crate) type ClosedDirection = (Extent1d, bool);

/// The parameters a surface whose offset continues as itself ([`extends_as_itself`])
/// holds each of its points at once, in `(u, v)`: each direction's interval and whether it
/// wraps there.
/// - Round the axis, the closed turn ([`RotTurn`]): past it the extension wraps like a
///   periodic direction (WR-650).
/// - Along a generator that is an arc of a circle (a torus's, or a revolved circle's), the
///   circle closed the same way: half the gap past either end, in the quarter-turn spans the
///   extension continues it by. The extension carries those spans on without end, so a
///   parameter past the closure names a point the closed circle already holds; that
///   direction is bounded there, not wrapped (its spans past the base are quarter turns, the
///   base's need not be). A line, a sphere's generator (ending in its poles) and a whole
///   circle keep their direction as it is (`None`).
///
/// `None` for a surface whose offset does not continue as itself.
///
/// # Errors
///
/// Those of reading the surface of revolution and its turn.
pub fn closed_turn(k: &Kernel, surface: &Surface) -> Result<Option<[Option<ClosedDirection>; 2]>> {
    if !extends_as_itself(k, surface) {
        return Ok(None);
    }
    let (rev, generator) = revolution_of(k, surface)?;
    let turn = rot_turn(rev)?;
    let mut out = [None, None];
    if let Some(slot) = out.get_mut(turn.rot) {
        *slot = Some((Extent1d::from_min_max(turn.lo, turn.hi), true));
    }
    let gen_angle = match generator {
        Generator::Circle { angle, .. } => Some(angle),
        Generator::Torus { .. } => Some(rev.step_uv_domain().size().y * (PI / 180.0)),
        Generator::Line | Generator::Sphere => None,
    };
    let domain = rev.base().natural_uv_domain();
    let gen_dir = 1 - turn.rot;
    let gen_ivl = if gen_dir == 0 {
        domain.u_interval()
    } else {
        domain.v_interval()
    };
    if let Some(angle) = gen_angle {
        let length = gen_ivl.max() - gen_ivl.min();
        if gt(angle, 0.0) && gt(2.0 * PI, angle) && gt(length, 0.0) {
            let half_gap = (2.0 * PI - angle) * 0.5 * (length / angle);
            if let Some(slot) = out.get_mut(gen_dir) {
                *slot = Some((
                    Extent1d::from_min_max(gen_ivl.min() - half_gap, gen_ivl.max() + half_gap),
                    false,
                ));
            }
        }
    }
    Ok(Some(out))
}

/// The fork's `sm_GeneratorIsCircle` (tangency-labs/smlib@43fd6b6): whether a surface of
/// revolution's generator is an arc of one circle, and if so that circle's centre (in the
/// first column's meridian plane) and the arc's angle. A circle's NURB spans are rational
/// quadratic arcs: per span (interior knots of multiplicity 2), end points `P0`, `P2` and
/// middle `P1` where the end tangents meet, `|P0 P1| = |P1 P2|`, and the middle weight over
/// the ends' geometric mean the cosine of half the span's angle, which is also half the
/// turn at `P1`. Every span on one circle: one centre and radius. (A round's cross section
/// revolved round a boss's axis, the surface SMLib's concave round of an arc is.)
pub(crate) fn generator_is_circle(rev: &SurfOfRevolution) -> Option<(Point3, f64)> {
    let turn = rot_turn(rev).ok()?;
    let l_gen = 1 - turn.rot;
    let e_gen = if l_gen == 0 {
        SurfParamType::U
    } else {
        SurfParamType::V
    };
    let b = rev.base();
    if b.degree(e_gen) != 2 {
        return None;
    }
    let net = b.control_point_net().ok()?;
    let (num_u, num_v) = (net.u_count, net.v_count);
    if net.points.len() != num_u * num_v
        || (!net.weights.is_empty() && net.weights.len() != net.points.len())
    {
        return None;
    }
    let (knots, mults) = b.knots(e_gen, None).ok()?;
    if knots.len() < 2 {
        return None;
    }
    for m in mults.iter().take(mults.len().saturating_sub(1)).skip(1) {
        if *m != 2 {
            return None;
        }
    }
    let spans = knots.len() - 1;
    let num = if l_gen == 0 { num_u } else { num_v };
    if num != 2 * spans + 1 {
        return None;
    }
    // the first column along the generator
    let at = |g: usize| -> Option<WeightedPoint> {
        let (i, j) = if l_gen == 0 { (g, 0) } else { (0, g) };
        let idx = i * num_v + j;
        let p = net.points.get(idx).copied()?;
        let w = if net.weights.is_empty() {
            1.0
        } else {
            net.weights.get(idx).copied()?
        };
        Some(WeightedPoint { p, w })
    };
    let mut centre = Point3::default();
    let mut angle = 0.0;
    let mut radius = 0.0;
    for sp in 0..spans {
        let (a, m, b) = (at(2 * sp)?, at(2 * sp + 1)?, at(2 * sp + 2)?);
        let la = (m.p - a.p).length();
        let lb = (b.p - m.p).length();
        let tol = 1.0e-9 * (1.0 + la + lb);
        if !gt(a.w, 0.0) || !gt(b.w, 0.0) || !gt(m.w, 0.0) || !gt(la, tol) || (la - lb).abs() > tol
        {
            return None;
        }
        let cos = m.w / (a.w * b.w).sqrt();
        if !gt(cos, 0.0) || !gt(1.0, cos) {
            return None;
        }
        let ta = (m.p - a.p).unitize().ok()?;
        let tb = (b.p - m.p).unitize().ok()?;
        // half the turn of the tangent at P1 is half the span's angle
        let d = ta.dot(tb);
        let d = if 1.0 < d { 1.0 } else { d };
        let d = if -1.0 > d { -1.0 } else { d };
        let half = 0.5 * det::acos(d);
        if (det::cos(half) - cos).abs() > 1.0e-9 {
            return None;
        }
        // the centre: from P0 square to its tangent, toward P2, a radius |P0 P1| / tan(half) away
        let inward = ((b.p - a.p) - ta * ta.dot(b.p - a.p)).unitize().ok()?;
        let r = la / det::tan(half);
        let c = a.p + inward * r;
        if sp == 0 {
            centre = c;
            radius = r;
        } else if c.distance(centre) > 1.0e-9 * (1.0 + radius)
            || (r - radius).abs() > 1.0e-9 * (1.0 + radius)
        {
            return None;
        }
        angle += 2.0 * half;
    }
    if angle > 0.0 {
        Some((centre, angle))
    } else {
        None
    }
}

/// The fork's `sm_GetRotTurn` (tangency-labs/smlib@b298cc2): the gap that closes the turn
/// split in two, one half past either end, each half into equal spans of a quarter turn
/// at most, each span the base domain's parameter length per radian.
///
/// # Errors
///
/// `SM_ERR` for an arc outside `(0, 360]` degrees or a rotation interval of no length.
fn rot_turn(rev: &SurfOfRevolution) -> Result<RotTurn> {
    // GetRotateParamExtent
    let domain = rev.base().natural_uv_domain();
    let (ivl, rot) = if rev.swap_uv() {
        (domain.v_interval(), 1)
    } else {
        (domain.u_interval(), 0)
    };
    let arc = (rev.end_angle_deg() - rev.start_angle_deg()) * (PI / 180.0);
    let length = ivl.max() - ivl.min();
    if !gt(arc, 0.0) || !le(arc, 2.0 * PI) || !gt(length, 0.0) {
        return Err(SolidError::surface(
            OP_EXTEND,
            SurfaceFailure::RevolutionArcOutOfRange,
        ));
    }
    let half_gap = PI - 0.5 * arc;
    let close = (half_gap / (0.5 * PI)).ceil() as usize;
    let angle = if close > 0 {
        half_gap / close as f64
    } else {
        0.5 * PI
    };
    let span = length / arc * angle;
    Ok(RotTurn {
        rot,
        angle,
        span,
        close,
        lo: ivl.min() + -(close as f64 * span),
        hi: ivl.max() + (close as f64 * span),
        min: ivl.min(),
        max: ivl.max(),
    })
}

/// One NURB direction of [`extend_as_itself`]: its degree, distinct knots and their
/// multiplicities.
struct AsItselfDir {
    deg: usize,
    knots: Vec<f64>,
    mults: Vec<usize>,
}

impl AsItselfDir {
    /// The first knot (`NaN` for none; [`extend_as_itself`] checks there are two).
    fn front(&self) -> f64 {
        self.knots.first().copied().unwrap_or(f64::NAN)
    }

    /// The last knot (`NaN` for none).
    fn back(&self) -> f64 {
        self.knots.last().copied().unwrap_or(f64::NAN)
    }

    /// The knot `i` (`NaN` past the end).
    fn at(&self, i: usize) -> f64 {
        self.knots.get(i).copied().unwrap_or(f64::NAN)
    }

    /// The knots appended at one end, outward: the end becomes a knot of the degree's
    /// multiplicity, each new span ends at one, the last at one more (the fork's `Join`).
    fn join(&mut self, high: bool, new: &[f64]) {
        if new.is_empty() {
            return;
        }
        let deg = self.deg;
        if high {
            if let Some(m) = self.mults.last_mut() {
                *m = deg;
            }
            for &t in new {
                self.knots.push(t);
                self.mults.push(deg);
            }
            if let Some(m) = self.mults.last_mut() {
                *m = deg + 1;
            }
        } else {
            if let Some(m) = self.mults.first_mut() {
                *m = deg;
            }
            for &t in new {
                self.knots.insert(0, t);
                self.mults.insert(0, deg);
            }
            if let Some(m) = self.mults.first_mut() {
                *m = deg + 1;
            }
        }
    }
}

/// The most spans [`extend_as_itself`] adds at one end of a direction (the fork's bound).
const AS_ITSELF_MAX_SPANS: usize = 4096;

/// The spans of parameter length `span` from parameter `from` to past `goal` (outward,
/// `sign`), their knots appended to `knots`: at least one where the goal lies past `from`
/// (the fork's `Spans`).
fn as_itself_spans(span: f64, from: f64, goal: f64, sign: f64, knots: &mut Vec<f64>) -> Result<()> {
    if !gt(span, 0.0) {
        return Err(SolidError::surface(
            OP_EXTEND,
            SurfaceFailure::ExtensionSpanNotPositive,
        ));
    }
    let n = spans_past(span, from, goal, sign);
    if n > AS_ITSELF_MAX_SPANS {
        return Err(SolidError::surface(
            OP_EXTEND,
            SurfaceFailure::ExtensionSpansPastBound,
        ));
    }
    for k in 1..=n {
        knots.push(from + sign * (k as f64 * span));
    }
    Ok(())
}

/// How many spans of parameter length `span` [`as_itself_spans`] takes from `from` to past
/// `goal` (outward, `sign`): `(ULONG)ceil(...)`, saturating (none for a goal that is not
/// past `from`, `usize::MAX` far out, so a reach past the bound fails there).
fn spans_past(span: f64, from: f64, goal: f64, sign: f64) -> usize {
    ((goal - from) * sign / span).ceil() as usize
}

/// The point `i` of row `r` of the net `g` (`SM_ERR` past its end; never reached).
fn net_at(g: &[Vec<WeightedPoint>], r: usize, i: usize) -> Result<WeightedPoint> {
    g.get(r).and_then(|row| row.get(i)).copied().ok_or_else(|| {
        SolidError::surface(
            OP_EXTEND,
            SurfaceFailure::Defect {
                why: "a net point past the end of the net was asked for, though every row and column read is below the counts the net was checked or grown to",
            },
        )
    })
}

/// Not the fork's: the angle (radians) from `end` along its generator circle (about
/// `centre`, turning about unit `axis` outward) to where the circle first meets the
/// revolution's axis (through `o` along unit `z`), the meridian half-plane being the one
/// unit `m` (radial, square to `z`) points into: `None` where it never does (a torus's
/// tube clear of the axis), `0` for an end on the axis already. The circle's distance into
/// the half-plane `s(t) = A + B cos t + C sin t` is zero at `t = phi +- acos(-A / R)`.
fn angle_to_axis(end: Point3, centre: Point3, axis: Vec3, o: Point3, m: Vec3) -> Option<f64> {
    let e0 = end - centre;
    let a = (centre - o).dot(m);
    let b = e0.dot(m);
    let c = axis.cross(e0).dot(m);
    if !gt(a + b, 0.0) {
        return Some(0.0);
    }
    let r = (b * b + c * c).sqrt();
    // a touch (`-A / R` at -1, a double root) is no crossing: the circle stays on its side
    if !gt(r, 0.0) || -a / r <= -1.0 || -a / r > 1.0 {
        return None;
    }
    let phi = det::atan2(c, b);
    let alpha = det::acos(-a / r);
    let turn = 2.0 * PI;
    let first = (phi + alpha)
        .rem_euclid(turn)
        .min((phi - alpha).rem_euclid(turn));
    Some(first)
}

/// Not the fork's: where the extension of a circular generator stops, `t` (radians,
/// [`angle_to_axis`]) from its end: the quarter-turn spans that end short of the axis,
/// then one span to the axis itself; the spans' count and the stop's angle (`0`, no span,
/// for an axis within a hair of the end).
fn axis_stop(t: f64) -> (usize, f64) {
    let n = (t / (0.5 * PI) - 1.0e-9).ceil();
    if n >= 1.0 {
        (n as usize, t)
    } else {
        (0, 0.0)
    }
}

/// The fork's `sm_ExtendAsItself` (WR-633 and WR-650;
/// tangency-labs/smlib@de0a6b8 as rebuilt by @93db777 and @b298cc2): the NURB of a
/// cylinder, cone, sphere or torus extended as itself so that its domain reaches `lo` and
/// `hi`, built directly from the surface it is tagged as. Its spans are kept, and new
/// spans are joined at its ends by a knot of full multiplicity, so over its own domain it
/// is the same surface at the same parameters.
///
/// Round the axis every row of control points is a circle about it, carried on by rational
/// quadratic arc spans ([`arc_spans`]) of [`RotTurn::angle`] and [`RotTurn::span`]; with
/// `close_turn` it reaches exactly the turn's closure ([`RotTurn::lo`], [`RotTurn::hi`]),
/// `lo` and `hi` aside. A torus's or sphere's generator is a circle too (about the tube's
/// centre, the sphere's centre), carried on in quarter turns in the rotation's first
/// column and taken to every other column by that column's turn and scale about the axis;
/// a cone's or cylinder's generator (degree 1) carries its last span's homogeneous control
/// points on, the same line. `oriented` (not the fork's; an offset's extension, which
/// needs its normal) stops a generator circle where it meets the axis, a sphere's pole
/// ([`angle_to_axis`]): past it the surface folds back over itself.
///
/// # Errors
///
/// `SM_ERR` for a surface that is not a cylinder, cone, sphere or torus (nor a surface
/// of revolution whose generator is a circle, [`generator_is_circle`]), a net or knot
/// vector of an unexpected shape or degree, a degenerate axis or circle, a non-positive
/// weight, or more than [`AS_ITSELF_MAX_SPANS`] spans at one end; those of the NURB
/// queries and of [`BSplineSurface::create_canonical`].
fn extend_as_itself(
    k: &Kernel,
    surface: &Surface,
    lo: Point2,
    hi: Point2,
    close_turn: bool,
    oriented: bool,
) -> Result<Surface> {
    let fail = |cause: SurfaceFailure| SolidError::surface(OP_EXTEND, cause);
    // a named cause that keeps the refusing routine's error as its cause
    let fail_from = |cause: SurfaceFailure, e: SolidError| {
        Failure::new(OP_EXTEND, cause).caused_by(e).into_error()
    };
    let shape = || fail(SurfaceFailure::AsItselfNetUnexpected);
    let defect = |why: &'static str| fail(SurfaceFailure::Defect { why });
    let (rev, generator) = revolution_of(k, surface)?;
    let gen_circle = !matches!(generator, Generator::Line);
    let turn = rot_turn(rev)?;
    let l_rot = turn.rot;
    let b = rev.base();

    // The net as g[r][i]: r along the rotation, i along the generator.
    let net = b.control_point_net()?;
    let (num_u, num_v) = (net.u_count, net.v_count);
    if num_u < 2
        || num_v < 2
        || net.points.len() != num_u * num_v
        || (!net.weights.is_empty() && net.weights.len() != net.points.len())
    {
        return Err(shape());
    }
    let (num_rot, num_gen) = if l_rot == 0 {
        (num_u, num_v)
    } else {
        (num_v, num_u)
    };
    let mut g: Vec<Vec<WeightedPoint>> = Vec::new();
    for r in 0..num_rot {
        let mut row = Vec::new();
        for i in 0..num_gen {
            let at = if l_rot == 0 {
                r * num_v + i
            } else {
                i * num_v + r
            };
            let p = net.points.get(at).copied().ok_or_else(|| {
                defect("a control point index is past the net's points, though it is below num_u * num_v, which the net's points were checked to number")
            })?;
            let w = if net.weights.is_empty() {
                1.0
            } else {
                net.weights.get(at).copied().ok_or_else(|| {
                    defect("a control point index is past the net's weights, though the net was checked to hold a weight per point")
                })?
            };
            row.push(WeightedPoint { p, w });
        }
        g.push(row);
    }
    let (knots_u, mults_u) = b.knots(SurfParamType::U, None)?;
    let (knots_v, mults_v) = b.knots(SurfParamType::V, None)?;
    let mut dir_u = AsItselfDir {
        deg: b.degree(SurfParamType::U),
        knots: knots_u,
        mults: mults_u,
    };
    let mut dir_v = AsItselfDir {
        deg: b.degree(SurfParamType::V),
        knots: knots_v,
        mults: mults_v,
    };
    for d in [&dir_u, &dir_v] {
        if d.knots.len() < 2
            || d.mults.first() != Some(&(d.deg + 1))
            || d.mults.last() != Some(&(d.deg + 1))
        {
            return Err(shape());
        }
    }
    let (rot, gen) = if l_rot == 0 {
        (&mut dir_u, &mut dir_v)
    } else {
        (&mut dir_v, &mut dir_u)
    };
    // Circles are rational quadratics; a cone's generator is a line.
    if rot.deg != 2 || gen.deg != if gen_circle { 2 } else { 1 } {
        return Err(shape());
    }

    let o = rev.position().origin();
    let z = rev
        .position()
        .z_axis()
        .unitize()
        .map_err(|e| fail_from(SurfaceFailure::RevolutionAxisDegenerate, e))?;
    let deg_to_rad = PI / 180.0;
    // the fork's tangency-labs/smlib@43fd6b6: a revolved circle's arc is its generator's
    let gen_angle = match generator {
        Generator::Circle { angle, .. } => angle,
        _ => rev.step_uv_domain().size().y * deg_to_rad,
    };
    let (rot_lo, rot_hi, gen_lo, gen_hi) = if l_rot == 0 {
        (lo.x, hi.x, lo.y, hi.y)
    } else {
        (lo.y, hi.y, lo.x, hi.x)
    };
    // the base domain's
    let gen_length = gen.back() - gen.front();
    // an oriented extension's meridian half-plane: that of the first column's point
    // farthest from the axis (none for a column on the axis)
    let far = g
        .first()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .fold(Vec3::ZERO, |a, c| {
            let r = radial(c.p, o, z);
            if r.length() > a.length() {
                r
            } else {
                a
            }
        });
    let meridian = far.unitize().ok().filter(|_| oriented);

    // The generator first, in the rotation's first column, then carried to every column.
    for high in [false, true] {
        let from = if high { gen.back() } else { gen.front() };
        let goal = if high { gen_hi } else { gen_lo };
        let sign = if high { 1.0 } else { -1.0 };
        if !gt((goal - from) * sign, 0.0) {
            continue;
        }
        let lg = g.first().map_or(0, Vec::len);
        let (i_end, i_in) = if high {
            (lg.saturating_sub(1), lg.saturating_sub(2))
        } else {
            (0, 1)
        };
        let mut new_knots = Vec::new();
        let mut new: Vec<Vec<WeightedPoint>> = Vec::new(); // per column, outward
        if gen_circle {
            if !gt(gen_angle, 0.0) {
                return Err(fail(SurfaceFailure::RevolutionArcOutOfRange));
            }
            as_itself_spans(
                gen_length / gen_angle * (0.5 * PI),
                from,
                goal,
                sign,
                &mut new_knots,
            )?;
            // The generator's circle: about the sphere's centre, or the torus's tube
            // centre in the first column's meridian plane.
            let end = net_at(&g, 0, i_end)?;
            let mut centre = o;
            let out = radial(end.p, o, z);
            match generator {
                Generator::Torus { major } => {
                    let out = out
                        .unitize()
                        .map_err(|e| fail_from(SurfaceFailure::PointOnAxis, e))?;
                    centre = o + out * major;
                }
                // the fork's tangency-labs/smlib@43fd6b6: about the revolved circle's centre
                Generator::Circle { centre: c, .. } => centre = c,
                Generator::Line | Generator::Sphere => {}
            }
            // turning outward: from the inner control point through the end
            let inner = net_at(&g, 0, i_in)?;
            let axis = (end.p - centre)
                .cross(end.p - inner.p)
                .unitize()
                .map_err(|e| fail_from(SurfaceFailure::GeneratorCircleUndefined, e))?;
            let mut first = arc_spans(end, centre, axis, new_knots.len(), 0.5 * PI);
            // Not the fork's: an oriented extension stops where the circle meets the axis
            // (a sphere's pole). Carried on past it the circle comes back down the far
            // meridian, the surface folded back over itself with its normal reversed, so
            // an offset there lies on the wrong side (r 5 offset 2 past the pole: r 3).
            // Its quarter turns short of the axis are kept, the span that reaches the axis
            // ends there, and the side ends there as a pole of a whole sphere does.
            let stop = meridian.and_then(|m| angle_to_axis(end.p, centre, axis, o, m));
            if let Some(t) = stop {
                let (n_axis, t_axis) = axis_stop(t);
                if new_knots.len() >= n_axis {
                    new_knots.truncate(n_axis);
                    first = arc_spans(end, centre, axis, n_axis.saturating_sub(1), 0.5 * PI);
                    if n_axis > 0 {
                        let last = first.last().copied().unwrap_or(end);
                        let rest = t_axis - (n_axis - 1) as f64 * (0.5 * PI);
                        first.extend(arc_spans(last, centre, axis, 1, rest));
                        if let Some(knot) = new_knots.last_mut() {
                            *knot = from + sign * (t_axis * (gen_length / gen_angle));
                        }
                    }
                }
            }
            if new_knots.is_empty() {
                continue;
            }
            // Every other column is the first turned about the axis and scaled from it:
            // read off the generator point farthest from the axis.
            let (mut i_ref, mut d_ref) = (0, -1.0);
            for i in 0..lg {
                let r = radial(net_at(&g, 0, i)?.p, o, z).length();
                if r > d_ref {
                    d_ref = r;
                    i_ref = i;
                }
            }
            let ref0 = net_at(&g, 0, i_ref)?;
            if !gt(d_ref, 0.0) {
                return Err(fail(SurfaceFailure::PointOnAxis));
            }
            if !gt(ref0.w, 0.0) {
                return Err(fail(SurfaceFailure::AsItselfWeightNotPositive));
            }
            let rho0 = radial(ref0.p, o, z);
            new.push(first);
            for r in 1..g.len() {
                let at = net_at(&g, r, i_ref)?;
                let rho = radial(at.p, o, z);
                let scale = rho.length() / d_ref;
                let angle = det::atan2(rho0.cross(rho).dot(z), rho0.dot(rho));
                let dw = at.w / ref0.w;
                let column = new
                    .first()
                    .ok_or_else(|| {
                        defect("the first column's extension is missing, though it was pushed just before the other columns are made from it")
                    })?
                    .iter()
                    .map(|c| {
                        let sr = radial(c.p, o, z);
                        let along = c.p - sr;
                        WeightedPoint {
                            p: turn_about(along + sr * scale, along, z, angle),
                            w: c.w * dw,
                        }
                    })
                    .collect();
                new.push(column);
            }
        } else {
            // a line: the last span's homogeneous control points carried on to the goal
            let last = if high {
                gen.back() - gen.at(gen.knots.len().saturating_sub(2))
            } else {
                gen.at(1) - gen.front()
            };
            if !gt(last, 0.0) {
                return Err(shape());
            }
            let f = (goal - from) * sign / last;
            new_knots.push(goal);
            for r in 0..g.len() {
                let (a, b) = (net_at(&g, r, i_end)?, net_at(&g, r, i_in)?);
                let w = a.w + (a.w - b.w) * f;
                if !gt(w, 0.0) {
                    return Err(fail(SurfaceFailure::AsItselfWeightNotPositive));
                }
                new.push(vec![WeightedPoint {
                    p: (a.p * a.w + (a.p * a.w - b.p * b.w) * f) * (1.0 / w),
                    w,
                }]);
            }
        }
        for (row, add) in g.iter_mut().zip(new) {
            if high {
                row.extend(add);
            } else {
                row.splice(0..0, add.into_iter().rev());
            }
        }
        gen.join(high, &new_knots);
    }

    // Round the axis: every row a circle about it.
    for high in [false, true] {
        let from = if high { rot.back() } else { rot.front() };
        let goal = if high { rot_hi } else { rot_lo };
        let sign = if high { 1.0 } else { -1.0 };
        if !gt((goal - from) * sign, 0.0) {
            continue;
        }
        let mut new_knots = Vec::new();
        if close_turn {
            // the turn's closure, exactly `rot_turn`'s `lo` and `hi`
            for k in 1..=turn.close {
                new_knots.push(from + sign * (k as f64 * turn.span));
            }
        } else {
            as_itself_spans(turn.span, from, goal, sign, &mut new_knots)?;
        }
        if new_knots.is_empty() {
            continue;
        }
        let lr = g.len();
        let (r_end, r_in) = if high {
            (lr.saturating_sub(1), lr.saturating_sub(2))
        } else {
            (0, 1)
        };
        let end_row = g.get(r_end).cloned().ok_or_else(|| {
            defect("the net's end row is missing, though the net was checked to have at least two rows round the axis and only grows")
        })?;
        // turning outward, read off the row farthest from the axis
        let (mut i_ref, mut d_ref) = (0, -1.0);
        for (i, c) in end_row.iter().enumerate() {
            let r = radial(c.p, o, z).length();
            if r > d_ref {
                d_ref = r;
                i_ref = i;
            }
        }
        let at_end = net_at(&g, r_end, i_ref)?.p;
        let at_in = net_at(&g, r_in, i_ref)?.p;
        let sense = (at_end - o).cross(at_end - at_in).dot(z);
        if !gt(d_ref, 0.0) {
            return Err(fail(SurfaceFailure::PointOnAxis));
        }
        if sense == 0.0 {
            return Err(fail(SurfaceFailure::RotationSenseUndefined));
        }
        let axis = if sense > 0.0 { z } else { -z };
        let mut new: Vec<Vec<WeightedPoint>> = vec![Vec::new(); 2 * new_knots.len()];
        for c in &end_row {
            let spans = arc_spans(*c, o, axis, new_knots.len(), turn.angle);
            for (row, p) in new.iter_mut().zip(spans) {
                row.push(p);
            }
        }
        if high {
            g.extend(new);
        } else {
            g.splice(0..0, new.into_iter().rev());
        }
        rot.join(high, &new_knots);
    }

    // The extended net, i along u and j along v.
    let (new_u, new_v) = if l_rot == 0 {
        (g.len(), g.first().map_or(0, Vec::len))
    } else {
        (g.first().map_or(0, Vec::len), g.len())
    };
    let mut points = Vec::new();
    let mut weights = Vec::new();
    for i in 0..new_u {
        for j in 0..new_v {
            let c = if l_rot == 0 {
                net_at(&g, i, j)?
            } else {
                net_at(&g, j, i)?
            };
            points.push(c.p);
            weights.push(c.w);
        }
    }
    let extended = BSplineSurface::create_canonical(&CanonicalSurfaceData {
        u_degree: dir_u.deg,
        v_degree: dir_v.deg,
        control_points: &points,
        form: BSplineSurfaceForm::Unspecified,
        u_multiplicities: &dir_u.mults,
        v_multiplicities: &dir_v.mults,
        u_knots: &dir_u.knots,
        v_knots: &dir_v.knots,
        knot_type: KnotType::Unspecified,
        weights: Some(&weights),
        uv_domain: None,
    })?;
    Ok(Surface::from(extended))
}

/// Not upstream: the extension of an offset's base (WR-458, #419; the fork's
/// tangency-labs/smlib@2d7c7ed): `base` is extended on every side that can grow at once,
/// each by the base domain's size times the least power of two that reaches `uv`, and
/// never less than the `current` extension's domain, so one point always gives one
/// extension whatever was evaluated first. `Ok(None)` when `have` already contains `uv`.
///
/// A surface that continues as itself ([`extends_as_itself`]; WR-633 and WR-650, the
/// fork's tangency-labs/smlib@b298cc2): a cylinder's, cone's, sphere's or torus's extension reaches round its axis no further
/// than closing the turn ([`RotTurn`]); once the extension reaches it, that direction is
/// periodic and `uv` is wrapped to the closed turn, as a periodic surface's. Along a
/// generator circle that meets the axis (a sphere's) it stops there, and `uv` is clamped
/// to it as to a singular side.
fn extend_from_base(
    k: &Kernel,
    base: &Surface,
    uv_out: &mut Point2,
    current: Option<Extent2d>,
    periodic: [bool; 2],
    singularities: u32,
) -> Result<Option<Surface>> {
    let domain = base.natural_uv_domain_with_nurb(k)?;
    let size = domain.size();

    // Not upstream (WR-633; the fork's tangency-labs/smlib@de0a6b8): a cylinder, cone, sphere or torus continues as itself
    // (`sm_ExtendAsItself`): its NURB spans are rational arcs and straight lines, whose
    // polynomials carried on stay on the surface. A tangent extension (G1R) leaves it at once.
    // So does (the fork's tangency-labs/smlib@43fd6b6) a surface of revolution whose
    // generator is a circle (a round's cross section revolved, as SMLib's concave round of an
    // arc is): its generator carried on as its own circle.
    let as_itself = extends_as_itself(k, base);
    // WR-650 (the fork's tangency-labs/smlib@b298cc2): round the axis such a surface is a
    // circle, and its extension reaches no further than closing the turn (half the gap past
    // either end, `sm_RotTurn`); from there on that direction is periodic, its parameters
    // wrapped to the closed turn like a periodic surface's. Carried on past it, a 294 deg
    // arc grown a domain either way covered its turn two and a half times over.
    let mut turn = RotTurn::default();
    let mut can_close = false;
    if as_itself {
        turn = rot_turn(revolution_of(k, base)?.0)?;
        let periodic_rot = if turn.rot == 0 {
            periodic[0]
        } else {
            periodic[1]
        };
        let singular = if turn.rot == 0 {
            SS_UMIN | SS_UMAX
        } else {
            SS_VMIN | SS_VMAX
        };
        can_close = !periodic_rot && (singularities & singular) == 0;
    }
    let turn_ivl = Extent1d::from_min_max(turn.lo, turn.hi);
    let rot_of = |p: &Point2| if turn.rot == 0 { p.x } else { p.y };
    let set_rot = |p: &mut Point2, v: f64| {
        if turn.rot == 0 {
            p.x = v;
        } else {
            p.y = v;
        }
    };
    // an extension from `lo` to `hi` round the axis that would reach round the turn
    let closes = |lo: f64, hi: f64| can_close && hi - lo >= turn.hi - turn.lo;

    // if PeriodicWrap or Singularity clamping inserted point into domain - all done
    let have = current.unwrap_or(domain);
    if closes(rot_of(&have.min()), rot_of(&have.max())) {
        set_rot(uv_out, turn_ivl.periodic_wrap(rot_of(uv_out)));
    }
    let uv = *uv_out;
    if domain.contains_point(uv, 0.0) || have.contains_point(uv, 0.0) {
        return Ok(None);
    }
    // the least power of two sizes that takes the end `end` (towards `dir`) past `target`
    let reach = |end: f64, size: f64, target: f64, dir: f64| {
        let mut k = 1.0;
        while k < 1.0e6 && (end + dir * k * size - target) * dir < 0.0 {
            k *= 2.0;
        }
        end + dir * k * size
    };
    let (dmin, dmax) = (domain.min(), domain.max());
    let (mut lo, mut hi) = (have.min(), have.max());
    if !periodic[0] && (singularities & SS_UMIN) == 0 {
        lo.x = lo.x.min(reach(dmin.x, size.x, uv.x, -1.0));
    }
    if !periodic[0] && (singularities & SS_UMAX) == 0 {
        hi.x = hi.x.max(reach(dmax.x, size.x, uv.x, 1.0));
    }
    if !periodic[1] && (singularities & SS_VMIN) == 0 {
        lo.y = lo.y.min(reach(dmin.y, size.y, uv.y, -1.0));
    }
    if !periodic[1] && (singularities & SS_VMAX) == 0 {
        hi.y = hi.y.max(reach(dmax.y, size.y, uv.y, 1.0));
    }
    if as_itself {
        // reaching round the turn: to its closure, and the point wrapped to it (counted on
        // the spans the extension would take, `RotTurn::closed_by`)
        let close = can_close && turn.closed_by(rot_of(&lo), rot_of(&hi));
        if close {
            set_rot(&mut lo, turn.lo);
            set_rot(&mut hi, turn.hi);
            set_rot(uv_out, turn_ivl.periodic_wrap(rot_of(&uv)));
        }
        let extended = extend_as_itself(k, base, lo, hi, close, true)?;
        // Not the fork's: along a generator circle that meets the axis (a sphere's pole)
        // the extension stops there (`extend_as_itself`, `oriented`), and the point is
        // clamped to its domain as to a singular side: its end knot, bit for bit
        let ext = extended.natural_uv_domain_with_nurb(k)?;
        if turn.rot == 0 {
            uv_out.y = uv_out.y.max(ext.min().y).min(ext.max().y);
        } else {
            uv_out.x = uv_out.x.max(ext.min().x).min(ext.max().x);
        }
        return Ok(Some(extended));
    }
    // toward the low corner from the base, then the result toward the high corner (a side
    // that does not grow keeps its middle coordinate)
    let mid = domain.mid();
    let low_uv = Point2::new(
        if lo.x < dmin.x { lo.x } else { mid.x },
        if lo.y < dmin.y { lo.y } else { mid.y },
    );
    let high_uv = Point2::new(
        if hi.x > dmax.x { hi.x } else { mid.x },
        if hi.y > dmax.y { hi.y } else { mid.y },
    );
    let low = if domain.contains_point(low_uv, 0.0) {
        None
    } else {
        Some(extend_toward(k, base, low_uv)?)
    };
    let from = low.as_ref().unwrap_or(base);
    if from
        .natural_uv_domain_with_nurb(k)?
        .contains_point(high_uv, 0.0)
    {
        return Ok(low);
    }
    Ok(Some(extend_toward(k, from, high_uv)?))
}

/// `sm_ExtendSurface`: makes `uv` lie in the domain of `surface` by wrapping it in
/// periodic directions and clamping it at singular sides; if it is still outside,
/// returns the extension of [`extend_from_base`] (never less than `current`, the current
/// extension's domain), `None` otherwise. `uv` is updated in place.
///
/// # Errors
///
/// `SM_ERR_NULL_POINTER` for a surface that is not a B-spline kind (upstream's `NER`
/// in the caller); those of [`extend_from_base`].
fn extend_surface(
    k: &Kernel,
    surface: &Surface,
    uv: &mut Point2,
    is_periodic_on_u: bool,
    is_periodic_on_v: bool,
    singularities: u32,
    current: Option<Extent2d>,
) -> Result<Option<Surface>> {
    // SM_CAST_PTR(SmBSplineSurface, pSurface); NER(pOriginal) (in the caller)
    if !is_b_spline_kind(surface) {
        return Err(SolidError::surface(
            OP_EXTEND,
            SurfaceFailure::SurfaceNotBSplineKind,
        ));
    }

    // locals
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let ivl_u = domain.u_interval();
    let ivl_v = domain.v_interval();

    // when periodic - wrap UV coordinates into the domain
    if is_periodic_on_u {
        uv.x = ivl_u.periodic_wrap(uv.x);
    }
    if is_periodic_on_v {
        uv.y = ivl_v.periodic_wrap(uv.y);
    }

    // when singular - clamp UV coordinates to the singular sides
    if (singularities & SS_UMIN) != 0 && uv.x < ivl_u.min() {
        uv.x = ivl_u.min();
    }
    if (singularities & SS_VMIN) != 0 && uv.y < ivl_v.min() {
        uv.y = ivl_v.min();
    }
    if (singularities & SS_UMAX) != 0 && uv.x > ivl_u.max() {
        uv.x = ivl_u.max();
    }
    if (singularities & SS_VMAX) != 0 && uv.y > ivl_v.max() {
        uv.y = ivl_v.max();
    }

    // when point is in domain - no extension needed
    if domain.contains_point(*uv, 0.0) {
        return Ok(None);
    }
    if !surface.is_kind_of(B_SPLINE_SURFACE_TYPE)? {
        return Err(SolidError::surface(
            OP_EXTEND,
            SurfaceFailure::Defect {
                why: "the surface is not a B-spline surface, though it is of a B-spline kind, each of which is one (is_kind_of reaches its B-spline base)",
            },
        ));
    }

    // Not upstream (WR-458): the base extended by `extend_from_base`, never less than the
    // current extension's domain. Upstream extends the surface it is given (the current
    // extension when there is one) by G1R to a point one domain size past `uv`, so the
    // extension depended on which points were evaluated first.
    let periodic = [is_periodic_on_u, is_periodic_on_v];
    extend_from_base(k, surface, uv, current, periodic, singularities)
}

/// The limit of the base's unit normal at a verified order-1 pole ([`order_one_pole_limit`]),
/// with what the offset's derivatives there are made from.
struct PoleLimit {
    /// The limit unit normal `s N1 / |N1|`, `N1` the first-order cross limit.
    n: Vec3,
    /// `|N1|`.
    n1_len: f64,
    /// The inward parameter sign: +1 at the boundary's minimum, -1 at its maximum.
    s: f64,
    /// Whether u is the collapsed direction (the pole a boundary of constant v).
    u_degen: bool,
    /// The normal's derivative along the collapsed boundary, `s P(N1_t) / |N1|`: zero only where
    /// the normal is constant along it, computed, not assumed.
    collapsed_dn: Vec3,
    /// The base's derivatives there, to third order (upper half).
    m3: Vec<Vec<Vec3>>,
    /// Whether main's gate took the limit ([`order_one_pole_limit`]: a boundary the net does
    /// not prove one point), so the evaluation uses it only as main did.
    main_gate: bool,
}

impl PoleLimit {
    /// The limit direction `s O_uv` of the offset's derivative along the collapsed boundary,
    /// from the base's derivatives `m4` there to fourth order (upper half): the offset's
    /// derivative along the pole is `t O_uv + O(t^2)` at the parameter `t` inward of it (sign
    /// `s`), `O_uv = B_uv + d N_uv`. Where u collapses, the normal near the pole is
    /// `n(u) + t n_v(u) + O(t^2)` ([`Self::regular_dn`]: `n_v = (s / 2) P(N2) / |N1|`, `P` the
    /// part square to `n`, `N1 = B_uv x B_v`, `N2 = B_uvv x B_v + 2 B_uv x B_vv`), so `N_uv =
    /// d n_v / du`: `(s / 2) (P(N2_u) - n' (n . N2) - n (n' . N2)) / |N1| - n_v s (n . N1_u) /
    /// |N1|`, `n'` the normal's derivative along the boundary ([`PoleLimit::collapsed_dn`],
    /// #28777 review), with `N1_u = B_uuv x B_v`
    /// and `N2_u = B_uuvv x B_v + 2 B_uuv x B_vv + B_uv x B_uvv`. Where v collapses, the same with
    /// the roles swapped: `N1 = B_u x B_uv`, `N2 = B_u x B_uuv + 2 B_uu x B_uv`,
    /// `N1_v = B_u x B_uvv`, `N2_v = B_u x B_uuvv + B_uuv x B_uv + 2 B_uu x B_uvv`.
    ///
    /// # Errors
    ///
    /// A derivative missing from `m4` or `self.m3`.
    fn collapsed_direction(&self, m4: &[Vec<Vec3>], d: f64) -> Result<Vec3> {
        let buv = at(m4, 1, 1)?;
        let buuvv = at(m4, 2, 2)?;
        let (regular, n1_t, n2_t) = if self.u_degen {
            let bv = at(m4, 0, 1)?;
            let bvv = at(m4, 0, 2)?;
            let buuv = at(m4, 2, 1)?;
            let buvv = at(m4, 1, 2)?;
            (
                bv,
                buuv.cross(bv),
                buuvv.cross(bv) + 2.0 * buuv.cross(bvv) + buv.cross(buvv),
            )
        } else {
            let bu = at(m4, 1, 0)?;
            let buu = at(m4, 2, 0)?;
            let buuv = at(m4, 2, 1)?;
            let buvv = at(m4, 1, 2)?;
            (
                bu,
                bu.cross(buvv),
                bu.cross(buuvv) + buuv.cross(buv) + 2.0 * buu.cross(buvv),
            )
        };
        let dn = self.regular_dn(regular)?;
        let (n, dn_t) = (self.n, self.collapsed_dn);
        let n2 = self.second_cross(regular)?;
        let p_n2_t = n2_t - n.dot(n2_t) * n - dn_t * n.dot(n2) - n * dn_t.dot(n2);
        let n_uv =
            (0.5 * self.s) * p_n2_t / self.n1_len - dn * (self.s * n.dot(n1_t) / self.n1_len);
        Ok(self.s * (buv + d * n_uv))
    }

    /// The limit normal's derivative across the collapsed boundary, the regular direction,
    /// from its tangent `regular` there (`bv` where u collapses, `bu` where v does): the
    /// second-order term of the cross limit, its part square to the normal.
    ///
    /// # Errors
    ///
    /// Those of reading the derivatives.
    fn regular_dn(&self, regular: Vec3) -> Result<Vec3> {
        let n2 = self.second_cross(regular)?;
        Ok((0.5 * self.s) * (n2 - self.n.dot(n2) * self.n) / self.n1_len)
    }

    /// The second-order term `N2` of the cross limit, from the tangent `regular` across the
    /// boundary: `B_uvv x B_v + 2 B_uv x B_vv` where u collapses, `B_u x B_uuv + 2 B_uu x
    /// B_uv` where v does.
    ///
    /// # Errors
    ///
    /// Those of reading the derivatives.
    fn second_cross(&self, regular: Vec3) -> Result<Vec3> {
        Ok(if self.u_degen {
            let bvv = at(&self.m3, 0, 2)?;
            let buvv = at(&self.m3, 1, 2)?;
            let buv = at(&self.m3, 1, 1)?;
            buvv.cross(regular) + 2.0 * buv.cross(bvv)
        } else {
            let buu = at(&self.m3, 2, 0)?;
            let buuv = at(&self.m3, 2, 1)?;
            let buv = at(&self.m3, 1, 1)?;
            regular.cross(buuv) + 2.0 * buu.cross(buv)
        })
    }
}

/// The net of `surface` where its evaluations read that net ([`as_b_spline`]), the one surface
/// a proof on the net speaks for: a B-spline's, an analytic surface's and a ball patch's always;
/// a procedural blend's only where the net answers ([`ProceduralBlend::net_answers`]: inside a
/// [`NetScope`] that asks for at least the net's bound), its definition elsewhere, of which the
/// net is only within that bound. `None` for the others, and where the net is not read.
///
/// [`as_b_spline`]: crate::blend::fillet_section::station::as_b_spline
/// [`ProceduralBlend::net_answers`]: crate::surface::procedural_blend::ProceduralBlend::net_answers
/// [`NetScope`]: crate::surface::procedural_blend::NetScope
///
/// # Errors
///
/// Those `ignored` passes on (unported work, a cancel) from the NURBS form.
fn evaluated_net<'a>(
    k: &Kernel,
    surface: &'a Surface,
) -> Result<Option<std::borrow::Cow<'a, BSplineSurface>>> {
    use crate::blend::fillet_section::station::as_b_spline;
    if let SurfaceKind::ProceduralBlend(pb) = surface.kind() {
        if !pb.net_answers(k) {
            return Ok(None);
        }
    }
    Ok(ignored(as_b_spline(k, surface))?.flatten())
}

/// (#28776) The base's normal numerator `S_u x S_v` at `uv`, on the spans `sides` picks (the
/// ones the base's partials were read on), where its net proves it nonzero ([`proved_normal`],
/// the partials enclosed about the point `about`): the base is then regular there and its normal
/// that numerator's direction, however short. With it, the base's partials there to the total
/// order `order` from the same enclosures (`m[i][j]`, `i + j <= order`, `m[0][0]` the point less
/// `about`): the normal's derivatives are made from these, whose rounding is the net's size about
/// the point, not the coordinates' (beside a steep pole the coordinates' rounding of `S_u` alone
/// is as large as the short numerator's derivative). `None` where the base's evaluations do not
/// read a net ([`evaluated_net`]) or the proof fails (a pole, or a numerator below the rounding,
/// or one whose direction is not proved to `tol` once displaced by `offset_distance`).
///
/// [`proved_normal`]: crate::offset::construction::sheets::proved_normal
///
/// # Errors
///
/// Those `ignored` passes on (unported work, a cancel) from the NURBS form.
#[allow(clippy::too_many_arguments)]
fn proved_base_normal(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    sides: [Side; 2],
    about: Vec3,
    offset_distance: f64,
    tol: f64,
    order: usize,
) -> Result<Option<(Vec3, Vec<Vec<Vec3>>)>> {
    use crate::offset::construction::sheets::proved_normal;
    let Some(base) = evaluated_net(k, surface)? else {
        return Ok(None);
    };
    let Some(net) = base.gw_nurb() else {
        return Ok(None);
    };
    Ok(proved_normal(
        net,
        uv.x,
        uv.y,
        sides,
        about,
        offset_distance,
        tol,
        order,
    ))
}

/// The exact order-1 L'Hôpital limit of the base's unit normal at `uv`, a point of a
/// collapsed boundary of `surface` (`bu` or `bv` shorter than `tol`), where the boundary is
/// one order-1 pole: (#28776) the evidence is the base's own net ([`collapsed_on_side`]: the
/// boundary's control points coincide to rounding, so the boundary is one point and every
/// derivative along it vanishes), not a tolerance on the derivatives (a short boundary that
/// does not collapse passes those, its normal then flipped), and (#28777 review) the cross
/// product `n0_len = |bu x bv|` there must be zero, or negligible beside `|N1|` over the
/// domain's span across the boundary (`n0_len <= 10 EFF_ZERO |N1| span`, `|N1| >= tol`), as the
/// collapse test's tolerance, relative to the coordinates, also passes a boundary that is merely
/// very short. The limit is `s N1 / |N1|`, `N1` the first-order cross limit, which must not
/// vanish (a pole of higher order is `None`); it
/// may turn along the boundary (#28777 review: its derivative there is the exact `n'`, not a
/// zero a constant normal would give, so no proof that it is constant is asked, and the test
/// is linear in the boundary's patches). `None` where any condition fails or where an
/// evaluation it needs fails.
///
/// [`collapsed_on_side`]: crate::offset::construction::sheets::collapsed_on_side
///
/// # Errors
///
/// Those `ignored` passes on (unported work, a cancel) from the NURBS form, the pole test and
/// the base's evaluation.
fn order_one_pole_limit(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    eval_domain: &Extent2d,
    [bu, bv]: [Vec3; 2],
    n0_len: f64,
    [base_u_side, base_v_side]: [Side; 2],
    tol: f64,
    offset_distance: f64,
) -> Result<Option<PoleLimit>> {
    use crate::offset::construction::sheets::PoleSide;
    let u_degen = bu.length() < tol;
    let u_tol = 10.0 * EFF_ZERO * (1.0 + eval_domain.x_length());
    let v_tol = 10.0 * EFF_ZERO * (1.0 + eval_domain.y_length());
    let boundary = if u_degen {
        let (lo, hi) = (eval_domain.v_min(), eval_domain.v_max());
        if eval_domain.y_length() > 0.0 && (uv.y - lo).abs() <= v_tol {
            Some((
                PoleSide::V0,
                1.0_f64,
                eval_domain.y_length(),
                (uv.y - lo).abs(),
            ))
        } else if eval_domain.y_length() > 0.0 && (uv.y - hi).abs() <= v_tol {
            Some((
                PoleSide::V1,
                -1.0_f64,
                eval_domain.y_length(),
                (uv.y - hi).abs(),
            ))
        } else {
            None
        }
    } else {
        let (lo, hi) = (eval_domain.u_min(), eval_domain.u_max());
        if eval_domain.x_length() > 0.0 && (uv.x - lo).abs() <= u_tol {
            Some((
                PoleSide::U0,
                1.0_f64,
                eval_domain.x_length(),
                (uv.x - lo).abs(),
            ))
        } else if eval_domain.x_length() > 0.0 && (uv.x - hi).abs() <= u_tol {
            Some((
                PoleSide::U1,
                -1.0_f64,
                eval_domain.x_length(),
                (uv.x - hi).abs(),
            ))
        } else {
            None
        }
    };
    let Some((side, s, inward_span, gap)) = boundary else {
        return Ok(None);
    };
    // Where the net does not prove the boundary one point (a boundary collapsed only to its
    // spline's fit, `|S_v| ~ 1e-10` against `|S_u| ~ 1` at the pinched end of a chamfer, or a
    // base read from no net), main's gate still decides, whole: the base's record has that side
    // collapsed, the second derivative along it vanishes, the point's own normal is negligible
    // beside the limit's and the limit normal is constant along the boundary (T-7758 builds
    // on it). Only a boundary the net proves one point takes the wider limit below.
    let main_gate = if net_collapses(k, surface, eval_domain, side)? == Some(true) {
        false
    } else {
        let bit = match side {
            PoleSide::U0 => SS_UMIN,
            PoleSide::U1 => SS_UMAX,
            PoleSide::V0 => SS_VMIN,
            PoleSide::V1 => SS_VMAX,
        };
        if ignored(base_singularities(k, surface))?.is_none_or(|sing| sing & bit == 0) {
            return Ok(None);
        }
        true
    };
    let Some(m3) = ignored(surface.evaluate_simple(
        k,
        uv,
        3,
        3,
        EvaluateFlags {
            u_side: base_u_side,
            v_side: base_v_side,
            only_upper_half: true,
            non_zero_tangents: false,
        },
    ))?
    else {
        return Ok(None);
    };
    // (#28777 review) the limit is taken where the point's own tangents give no normal: their
    // cross product is zero, or negligible beside the first-order cross limit over the span
    // across the boundary (`|N0| <= 10 EFF_ZERO |N1| span`), that limit no shorter than the
    // tolerance, upstream's two conditions. A boundary that is merely very short passes the
    // collapse test, yet its normal is that of its actual tangents, and the limit may point the
    // other way. Where `N0` is zero the limit is the only normal, however short `N1`
    let second_zero = !main_gate
        || (if u_degen {
            at(&m3, 2, 0)?
        } else {
            at(&m3, 0, 2)?
        })
        .length()
            < tol;
    let collapsed_span = if u_degen {
        eval_domain.x_length()
    } else {
        eval_domain.y_length()
    };
    let Some(pole) = PoleLimit::of(m3, [bu, bv], u_degen, s)?.filter(|pole| {
        let negligible =
            pole.n1_len >= tol && n0_len <= 10.0 * EFF_ZERO * pole.n1_len * inward_span;
        if main_gate {
            second_zero
                && negligible
                && pole.collapsed_dn.length() * collapsed_span <= 10.0 * EFF_ZERO
        } else {
            n0_len == 0.0 || negligible
        }
    }) else {
        return Ok(None);
    };
    // (#28776) under main's gate, a base whose net proves its normal there nonzero and opposed
    // to the limit is regular at the point (a short boundary that does not collapse): it keeps
    // its own normal, which the limit would flip
    let pole = if main_gate {
        let about = at(&pole.m3, 0, 0)?;
        let proved = proved_base_normal(
            k,
            surface,
            uv,
            [base_u_side, base_v_side],
            about,
            offset_distance,
            tol,
            1,
        )?;
        if proved.is_some_and(|(c, _)| c.dot(pole.n) <= 0.0) {
            return Ok(None);
        }
        PoleLimit {
            main_gate: true,
            ..pole
        }
    } else {
        pole
    };
    // (#13610) beside the boundary, `gap` off it, the limit's normal is off by about its
    // derivative across the boundary times `gap`: next to a steep pole that moves the offset
    // point off the surface by more than `tol`, and the point keeps its own normal, as
    // [`collapsed_boundary_limit`] decides
    if gap > 0.0 {
        let across = pole.regular_dn(if u_degen { bv } else { bu })?;
        let error = offset_distance.abs() * across.length() * gap;
        if error.is_nan() || error > tol {
            return Ok(None);
        }
    }
    Ok(Some(pole))
}

/// Main's test of a plain evaluation at a pole its gate passed ([`PoleLimit::main_gate`]): the
/// offset's tangent across the boundary, `regular + d n_across`, is no shorter than `tol` (where
/// a derivative is asked for), and
/// where the derivative along the boundary is asked for, `B_uv` is not zero and its inward
/// direction with that tangent keeps the limit normal's side; otherwise main stepped off.
fn main_gate_plain_ok(
    pole: &PoleLimit,
    [bu, bv]: [Vec3; 2],
    [hu, hv]: [usize; 2],
    d: f64,
    tol: f64,
) -> bool {
    let Ok(buv) = at(&pole.m3, 1, 1) else {
        return false;
    };
    let regular = if pole.u_degen { bv } else { bu };
    let Ok(dn) = pole.regular_dn(regular) else {
        return false;
    };
    let across = regular + d * dn;
    let sbuv = pole.s * buv;
    let (wants_along, side) = if pole.u_degen {
        (hu >= 1, sbuv.cross(across).dot(pole.n))
    } else {
        (hv >= 1, across.cross(sbuv).dot(pole.n))
    };
    (hu + hv == 0 || across.length() >= tol)
        && (!wants_along || (buv.length() > EFF_ZERO && side > 0.0))
}

/// (#28776) Whether the base's own net proves its boundary `side` of `domain` one point
/// ([`collapsed_on_side`]: the boundary's control points coincide to rounding, so every
/// derivative along it vanishes), not a tolerance on its derivatives, which a short boundary
/// that does not collapse passes too. `None` where the base's evaluations read no net
/// ([`evaluated_net`]).
///
/// [`collapsed_on_side`]: crate::offset::construction::sheets::collapsed_on_side
///
/// # Errors
///
/// Those `ignored` passes on (unported work, a cancel) from the NURBS form and the test.
fn net_collapses(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    side: crate::offset::construction::sheets::PoleSide,
) -> Result<Option<bool>> {
    use crate::offset::construction::sheets::collapsed_on_side;
    let Some(base) = evaluated_net(k, surface)? else {
        return Ok(None);
    };
    let Some(net) = base.gw_nurb() else {
        return Ok(None);
    };
    let uv_box = [
        domain.u_min(),
        domain.u_max(),
        domain.v_min(),
        domain.v_max(),
    ];
    Ok(Some(
        ignored(collapsed_on_side(k, net, uv_box, side))?
            .flatten()
            .is_some(),
    ))
}

impl PoleLimit {
    /// The limit at a collapsed boundary whose base derivatives there are `m3` (to third order,
    /// upper half) and `[bu, bv]`, u collapsing where `u_degen`, `s` the inward parameter sign:
    /// `None` where the first-order cross limit `N1` vanishes (a pole of higher order).
    ///
    /// # Errors
    ///
    /// A derivative missing from `m3`.
    fn of(m3: Vec<Vec<Vec3>>, [bu, bv]: [Vec3; 2], u_degen: bool, s: f64) -> Result<Option<Self>> {
        let buv = at(&m3, 1, 1)?;
        let n1 = if u_degen {
            buv.cross(bv)
        } else {
            bu.cross(buv)
        };
        let n1_len = n1.length();
        if !(n1_len > 0.0 && n1_len.is_finite()) {
            return Ok(None);
        }
        let n = (s * n1) / n1_len;
        // (#28777 review) the limit normal's derivative along the boundary, exact: `n = s N1 /
        // |N1|` there, so `n_t = s P(N1_t) / |N1|` (`P` the part square to `n`), with `N1_u =
        // B_uuv x B_v` where u collapses (`B_uv x B_uv` vanishes) and `N1_v = B_u x B_uvv` where v
        // does. It vanishes where the normal is constant along the boundary, and is never
        // assumed to
        let n1_t = if u_degen {
            at(&m3, 2, 1)?.cross(bv)
        } else {
            bu.cross(at(&m3, 1, 2)?)
        };
        let collapsed_dn = s * (n1_t - n.dot(n1_t) * n) / n1_len;
        Ok(Some(Self {
            n,
            n1_len,
            s,
            u_degen,
            collapsed_dn,
            m3,
            main_gate: false,
        }))
    }
}

/// `sm_FindNonsingularStepoff`: at a pole of `surface` (a first derivative shorter than
/// `tol`), the parameter step towards the domain middle (first along the
/// non-degenerate direction, then along the degenerate one; `0.001`, `0.01`, `0.1` of
/// the way) at which that derivative is longer than `tol`.
///
/// # Errors
///
/// `SM_ERR` when no step works; those of the base `EvaluateSimple`.
fn find_nonsingular_stepoff(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    domain: &Extent2d,
    bu_len: f64,
    bv_len: f64,
    tol: f64,
) -> Result<Vec2> {
    let u_is_degen = bu_len < bv_len;
    let mid_param = domain.mid();
    let flags = EvaluateFlags {
        u_side: Side::Left,
        v_side: Side::Left,
        only_upper_half: true,
        non_zero_tangents: false,
    };
    // the base derivative a good step must lengthen (Su when u is degenerate)
    let long_enough = |m: &[Vec<Vec3>]| -> Result<bool> {
        Ok(if u_is_degen {
            at(m, 1, 0)?.length() > tol
        } else {
            at(m, 0, 1)?.length() > tol
        })
    };

    // Loop three times, increasing stepoff size: .001, .01, .1.
    let mut step_size = 0.001;
    while step_size < 0.2 {
        // The usual: a pole, step in the other direction.
        let mut param_step = if u_is_degen {
            Vec2::new(0.0, (mid_param.y - uv.y) * step_size)
        } else {
            Vec2::new((mid_param.x - uv.x) * step_size, 0.0)
        };
        let m = surface.evaluate_simple(k, uv + param_step, 1, 1, flags)?;
        if long_enough(&m)? {
            return Ok(param_step);
        }

        // The usual direction didn't work.  Try the other.
        param_step = if u_is_degen {
            Vec2::new((mid_param.x - uv.x) * step_size, 0.0)
        } else {
            Vec2::new(0.0, (mid_param.y - uv.y) * step_size)
        };
        let m = surface.evaluate_simple(k, uv + param_step, 1, 1, flags)?;
        if long_enough(&m)? {
            return Ok(param_step);
        }

        // Try a bigger stepoff size.
        step_size *= 10.0;
    }

    // Neither direction worked.  We can't get an offset direction.
    Err(SolidError::surface(
        OP_STEPOFF,
        SurfaceFailure::NoNonsingularStepoff,
    ))
}

// ---- the offset seen through the generic surface interface ------------------------------

/// The offset as an `SmSurface` for the base-class bodies run on it
/// (`SmSurface::EvaluateNormal` here, and the bodies passed to
/// [`OffsetSurface::with_evaluator`]): its evaluations share the extension made
/// during the call, which upstream stores in `m_pExtendedSurface` at once.
pub struct OffsetEval<'a> {
    off: &'a OffsetSurface,
}

impl<'a> OffsetEval<'a> {
    const fn new(off: &'a OffsetSurface) -> Self {
        Self { off }
    }

    /// Runs `f` on a copy of the offset (with its current extension) as a [`Surface`];
    /// an extension made on the copy is kept by the offset (upstream runs the body on
    /// the offset itself).
    fn on_snapshot<T>(&self, f: impl FnOnce(&Surface) -> T) -> T {
        let snapshot = Surface::from(self.off.clone());
        let r = f(&snapshot);
        if let SurfaceKind::OffsetSurface(o) = snapshot.kind() {
            self.off.keep_extension_made_by(o);
        }
        r
    }

    /// Runs `f` with the extension of the call, keeping a new one it makes.
    fn with_extension<T>(&self, f: impl FnOnce(&mut Extension<'_>) -> T) -> T {
        self.off.with_extension(f)
    }
}

impl SurfaceEvaluate for OffsetEval<'_> {
    fn local_point_solve_minimize(
        &self,
        k: &Kernel,
        domain: &Extent2d,
        point: Point3,
        guess: Point2,
    ) -> Result<(bool, f64, Point2)> {
        self.on_snapshot(|s| s.local_point_solve_minimize(k, domain, point, guess))
    }

    fn drop_point_minimize(
        &self,
        k: &Kernel,
        point: Point3,
        domain: &Extent2d,
        guess: Option<Point2>,
    ) -> Result<Option<(Point2, f64)>> {
        self.on_snapshot(|s| s.drop_point_minimize(k, point, domain, guess))
    }

    fn local_curve_maximize(
        &self,
        k: &Kernel,
        curve: &Curve,
        domain: &Extent2d,
        interval: &Extent1d,
        guess_uv: Point2,
        guess_t: f64,
    ) -> Result<Option<(f64, Point2)>> {
        self.on_snapshot(|s| s.local_curve_maximize(k, curve, domain, interval, guess_uv, guess_t))
    }

    fn natural_uv_domain_if_built(&self) -> Extent2d {
        self.with_extension(|ext| domain_with(&self.off.surface, ext.current()))
    }

    fn natural_uv_domain_with_nurb(&self, k: &Kernel) -> Result<Extent2d> {
        // the extension of the call, else the base (as OffsetSurface::natural_uv_domain_with_nurb)
        self.with_extension(|ext| match ext.current() {
            Some(e) => e.natural_uv_domain_with_nurb(k),
            None => self.off.surface.natural_uv_domain_with_nurb(k),
        })
    }

    fn evaluate(
        &self,
        k: &Kernel,
        uv: Point2,
        highest_u_deriv: usize,
        highest_v_deriv: usize,
        flags: EvaluateFlags,
    ) -> Result<Vec<Vec<Vec3>>> {
        self.with_extension(|ext| {
            self.off.evaluate_with(
                k,
                ext,
                !flags.non_zero_tangents,
                uv,
                highest_u_deriv,
                highest_v_deriv,
                flags,
                DEFAULT_BASE_SIDES,
            )
        })
    }

    fn evaluate_upper_into(
        &self,
        k: &Kernel,
        uv: Point2,
        order: usize,
        flags: EvaluateFlags,
        out: &mut [[Vec3; 4]; 4],
    ) -> Result<bool> {
        if !flags.only_upper_half || order > MAX_DERIVS {
            return Ok(false);
        }
        self.off.evaluate_upper_into(k, uv, order, flags, out)?;
        Ok(true)
    }

    fn second_partials_into(
        &self,
        k: &Kernel,
        uv: Point2,
        u_side: Side,
        v_side: Side,
        non_zero_tangents: bool,
        out: &mut [[Vec3; 3]; 3],
    ) -> Result<bool> {
        let flags = EvaluateFlags {
            u_side,
            v_side,
            only_upper_half: true,
            non_zero_tangents,
        };
        let mut d = [[Vec3::ZERO; 4]; 4];
        self.off.evaluate_upper_into(k, uv, 2, flags, &mut d)?;
        for (row, from) in out.iter_mut().zip(&d) {
            for (slot, value) in row.iter_mut().zip(from) {
                *slot = *value;
            }
        }
        Ok(true)
    }

    fn evaluate_point(&self, k: &Kernel, uv: Point2) -> Result<Point3> {
        self.with_extension(|ext| self.off.point_with(k, ext, uv))
    }

    fn surface_approx_eq(&self, k: &Kernel, other: &Self) -> Result<bool> {
        self.off.approx_eq(k, &Surface::from(other.off.clone()))
    }

    fn knots(
        &self,
        k: &Kernel,
        param: SurfParamType,
        ivl: Option<&Extent1d>,
    ) -> Result<(Vec<f64>, Vec<usize>)> {
        self.with_extension(|ext| match ext.current() {
            Some(e) => e.knots_with_nurb(k, param, ivl),
            None => self.off.surface.knots_with_nurb(k, param, ivl),
        })
    }

    fn is_kind_of(&self, t: i64) -> Result<bool> {
        Ok(OffsetSurface::is_kind_of(t))
    }

    fn evaluate_normal(&self, k: &Kernel, uv: Point2, u_side: Side, v_side: Side) -> Result<Vec3> {
        // the offset's override, with this call's extension
        let domain = self.off.surface.natural_uv_domain_with_nurb(k)?;
        if domain.contains_point(uv, 0.0) {
            self.off.surface.evaluate_normal(k, uv, u_side, v_side)
        } else if let Some(n) = self
            .off
            .with_extension(|ext| self.off.clamped_pole_normal(k, ext, uv, u_side, v_side))
        {
            Ok(n)
        } else {
            base_evaluate_normal(k, self, uv, u_side, v_side)
        }
    }

    fn pole_sides(&self, k: &Kernel) -> Result<u32> {
        self.on_snapshot(|s| s.pole_sides(k))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vector2d::Vec2;
    use crate::surface::plane::Plane;

    fn plane() -> Surface {
        Surface::from(Plane::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ))
    }

    fn flags(non_zero_tangents: bool, only_upper_half: bool) -> EvaluateFlags {
        EvaluateFlags {
            u_side: Side::Left,
            v_side: Side::Left,
            only_upper_half,
            non_zero_tangents,
        }
    }

    fn offset(d: f64) -> OffsetSurface {
        let k = Kernel::default();
        OffsetSurface::new(&k, d, plane(), true, crate::geom::extent2d::SS_NONE).unwrap()
    }

    /// #13610's dome: a quadratic net whose first row is the point (0, 0, 1), offset by 0.2.
    /// Indexed `[u][v]`; its pole is the u = 0 row.
    const DOME_13610_ROWS: [[[f64; 3]; 4]; 4] = [
        [
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0],
            [-0.0, 0.0, 1.0],
            [-0.0, 0.0, 1.0],
        ],
        [
            [0.3333333333333333, 0.0, 0.8888888888888888],
            [0.16666666666666669, 0.28867513459481287, 0.8888888888888888],
            [
                -0.16666666666666657,
                0.28867513459481287,
                0.8888888888888888,
            ],
            [
                -0.3333333333333333,
                4.082155997157844e-17,
                0.8888888888888888,
            ],
        ],
        [
            [0.6666666666666666, 0.0, 0.5555555555555556],
            [0.33333333333333337, 0.5773502691896257, 0.5555555555555556],
            [-0.33333333333333315, 0.5773502691896257, 0.5555555555555556],
            [
                -0.6666666666666666,
                8.164311994315688e-17,
                0.5555555555555556,
            ],
        ],
        [
            [1.0, 0.0, 0.0],
            [0.5000000000000001, 0.8660254037844386, 0.0],
            [-0.4999999999999998, 0.8660254037844387, 0.0],
            [-1.0, 1.2246467991473532e-16, 0.0],
        ],
    ];

    fn dome_13610_with(
        rows: &[[[f64; 3]; 4]; 4],
        distance: f64,
        singularities: u32,
    ) -> OffsetSurface {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        let w = -f64::MAX;
        let net = rows
            .iter()
            .map(|r| r.iter().map(|&[x, y, z]| CPoint::new(x, y, z, w)).collect())
            .collect();
        let knots = vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0];
        let nl = NlSurface::new(net, 2, 2, knots.clone(), knots).unwrap();
        let base = Surface::from(BSplineSurface::from_nurb(nl, false));
        OffsetSurface::new(&Kernel::default(), distance, base, true, singularities).unwrap()
    }

    /// The dome with its pole at u = 0 (`SS_UMIN`).
    fn dome_13610() -> OffsetSurface {
        dome_13610_with(&DOME_13610_ROWS, 0.2, SS_UMIN)
    }

    /// The dome with its rows reversed: the pole at u = 1 (`SS_UMAX`). The base normal flips,
    /// so the distance does too and the offset is the dome's.
    fn dome_13610_reversed() -> OffsetSurface {
        let mut rows = DOME_13610_ROWS;
        rows.reverse();
        dome_13610_with(&rows, -0.2, SS_UMAX)
    }

    /// The dome transposed: the pole at v = 0 (`SS_VMIN`), the distance flipped as above.
    fn dome_13610_transposed() -> OffsetSurface {
        let rows: [[[f64; 3]; 4]; 4] =
            std::array::from_fn(|i| std::array::from_fn(|j| DOME_13610_ROWS[j][i]));
        dome_13610_with(&rows, -0.2, SS_VMIN)
    }

    /// The dome transposed with its columns reversed: the pole at v = 1 (`SS_VMAX`).
    fn dome_13610_transposed_reversed() -> OffsetSurface {
        let rows: [[[f64; 3]; 4]; 4] =
            std::array::from_fn(|i| std::array::from_fn(|j| DOME_13610_ROWS[3 - j][i]));
        dome_13610_with(&rows, 0.2, SS_VMAX)
    }

    /// The dome's limit at its pole (u = 0, v = 0.5): `(0,1).x`, `(1,0).y`, `(1,1).x`.
    const DOME_13610_A: f64 = -0.248_868_406_735_302_2;
    const DOME_13610_B: f64 = 1.279_844_877_855_972;
    const DOME_13610_C: f64 = -3.100_179_375_173_321;

    /// The simple and the exact evaluation at `uv` give `want`, each `((i, j), component,
    /// value)`, within 1e-9.
    fn assert_dome_limit(off: &OffsetSurface, uv: Point2, want: [((usize, usize), usize, f64); 3]) {
        let k = &Kernel::default();
        for m in [
            off.evaluate_simple(k, uv, 1, 1, flags(false, false))
                .unwrap(),
            off.evaluate(k, uv, 1, 1, flags(false, false)).unwrap(),
        ] {
            for ((i, j), c, value) in want {
                let got = [m[i][j].x, m[i][j].y, m[i][j].z][c];
                assert!(
                    (got - value).abs() < 1e-9,
                    "({i},{j})[{c}] = {got}, want {value}"
                );
            }
        }
    }

    /// At a point `uv` of a collapsed boundary, the simple and the exact evaluation give the
    /// regular point, and their first-order outputs are those of the limit (the values at
    /// `inside`, next to the boundary).
    fn assert_collapsed_limit(off: &OffsetSurface, uv: Point2, inside: Point2) {
        let k = &Kernel::default();
        let p = off.evaluate_point(k, uv).unwrap();
        let near = off
            .evaluate_simple(k, inside, 1, 1, flags(false, false))
            .unwrap();
        for m in [
            off.evaluate_simple(k, uv, 1, 1, flags(false, false))
                .unwrap(),
            off.evaluate(k, uv, 1, 1, flags(false, false)).unwrap(),
        ] {
            assert!(
                (p - m[0][0]).length() < 1e-12,
                "the point moved: {:?} vs {p:?}",
                m[0][0]
            );
            for (i, j) in [(1, 0), (0, 1), (1, 1)] {
                assert!(
                    (m[i][j] - near[i][j]).length() < 1e-4,
                    "({i},{j}) not the limit: {:?} vs {:?}",
                    m[i][j],
                    near[i][j]
                );
            }
        }
    }

    #[test]
    fn issue_13610_simple_offset_derivatives_at_a_collapsed_boundary_are_the_limits() {
        let off = dome_13610();
        let uv = Point2::new(0.0, 0.5);
        assert_dome_limit(
            &off,
            uv,
            [
                ((0, 1), 0, DOME_13610_A),
                ((1, 0), 1, DOME_13610_B),
                ((1, 1), 0, DOME_13610_C),
            ],
        );
        assert_collapsed_limit(&off, uv, Point2::new(1e-6, 0.5));
    }

    /// A pole whose side runs on through a knot span of 2e-5, as the extension of a face's
    /// surface past its own domain leaves one (#31522): `S = P + s c(v)` with `c` an arc about
    /// the origin of `z = 0`, so the offset is `S +- d z`. On the side and beside it the
    /// evaluator's derivative along it was the rounding of `P`, 1e-10, which gave the normal.
    #[test]
    fn issue_31522_normal_at_a_pole_in_a_narrow_span_is_the_limits() {
        use crate::nurbs::math::{CPoint, NOW};

        let k = &Kernel::default();
        let (h, d) = (2e-5, 0.15);
        // the arc's blossom, and its control points on the knots 0 0 0 1 1+h 1+h 1+h
        let arc = |s: f64, t: f64| {
            let (a, b, c) = ((1.0 - s) * (1.0 - t), (1.0 - s) * t + s * (1.0 - t), s * t);
            Vec3::new(5.0 * (a + b), 5.0 * (b + c), 0.0)
        };
        let rim = [
            arc(0.0, 0.0),
            arc(0.0, 1.0),
            arc(1.0, 1.0 + h),
            arc(1.0 + h, 1.0 + h),
        ];
        let along = [0.0, 0.0, 0.0, 1.0, 1.0 + h, 1.0 + h, 1.0 + h];
        let across = [0.0, 0.0, 1.0, 1.0];
        for step in 0..40 {
            let p = Vec3::new(25.1 + 0.37 * f64::from(step), 15.3, 0.7);
            let point = |c: Vec3| CPoint::new(p.x + c.x, p.y + c.y, p.z + c.z, NOW);
            // the pole on each of the four sides
            for (swapped, at_max) in [(false, false), (false, true), (true, false), (true, true)] {
                let mut rows = vec![vec![point(Vec3::ZERO); 4], rim.map(point).to_vec()];
                if at_max {
                    rows.reverse();
                }
                let base = if swapped {
                    let net: Vec<Vec<CPoint>> = (0..4)
                        .map(|j| rows.iter().map(|row| row[j]).collect())
                        .collect();
                    BSplineSurface::from_data(3, 1, 2, 1, 6, 3, &net, &along, &across)
                } else {
                    BSplineSurface::from_data(1, 3, 1, 2, 3, 6, &rows, &across, &along)
                };
                let off = OffsetSurface::new(k, d, base.unwrap().into(), true, SS_UNKNOWN).unwrap();
                let up = if swapped == at_max { d } else { -d };
                for gap in [0.0, 1e-16, 1e-11, 3.3e-11, 1e-9, 1e-7] {
                    for v in [0.5, 1.0, 1.0 + 0.5 * h, 1.0 + h] {
                        let u = if at_max { 1.0 - gap } else { gap };
                        let uv = if swapped {
                            Point2::new(v, u)
                        } else {
                            Point2::new(u, v)
                        };
                        let want = p + gap * arc(v, v) + Vec3::new(0.0, 0.0, up);
                        let mut got = vec![off.evaluate_point(k, uv).unwrap()];
                        for order in 0..=2 {
                            let simple =
                                off.evaluate_simple(k, uv, order, order, flags(false, true));
                            let full = off.evaluate(k, uv, order, order, flags(true, true));
                            got.extend([simple.unwrap()[0][0], full.unwrap()[0][0]]);
                        }
                        for q in got {
                            assert!(
                                q.distance(want) < 1e-9,
                                "{p:?} {swapped} {at_max} {gap:e} {v}: {q:?}, want {want:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// A base that is one point all over has no tangents on its sides either: the offset fails
    /// there as the base's own derivatives do, with the same status.
    #[test]
    fn issue_31522_base_that_is_one_point_fails_as_its_derivatives_do() {
        let k = &Kernel::default();
        let net = vec![vec![CPoint::new(1.0, 2.0, 3.0, NOW); 4]; 4];
        let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let base: Surface = BSplineSurface::from_data(3, 3, 3, 3, 7, 7, &net, &knots, &knots)
            .unwrap()
            .into();
        let off = OffsetSurface::new(k, 1.0, base.clone(), true, SS_UNKNOWN).unwrap();
        for (u, v) in [(0.0, 0.5), (1.0, 0.5), (0.5, 0.0), (0.5, 1.0), (0.5, 0.5)] {
            let uv = Point2::new(u, v);
            let want = base
                .evaluate_1st_derivatives(k, uv, true, true)
                .unwrap_err();
            let got = off.evaluate_point(k, uv).unwrap_err();
            assert_eq!(format!("{got:?}"), format!("{want:?}"), "{u} {v}");
        }
    }

    /// Beside a pole the normal's numerator `Bu x Bv` is as short as the distance from it, and
    /// still the normal's direction: `S = (10 u, 1e-4 u v, 0)` has `|Bu x Bv| = 1e-3 u`, below
    /// `EFF_ZERO` for `u < 1e-9`, and its offset is `S + d z`.
    #[test]
    fn issue_31522_short_normal_beside_a_pole_is_not_refused() {
        let k = &Kernel::default();
        let point = |x: f64, y: f64| CPoint::new(x, y, 0.0, NOW);
        let net = [
            vec![point(0.0, 0.0); 2],
            vec![point(10.0, 0.0), point(10.0, 1e-4)],
        ];
        let knots = [0.0, 0.0, 1.0, 1.0];
        let base = BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &net, &knots, &knots).unwrap();
        let off = OffsetSurface::new(k, 1.0, base.into(), true, SS_UNKNOWN).unwrap();
        for u in [0.0, 1e-11, 2.1e-11, 1e-10, 9e-10, 1.1e-9, 1e-7] {
            let uv = Point2::new(u, 0.5);
            for order in 0..=2 {
                let m = off.evaluate_simple(k, uv, order, order, flags(false, true));
                let got = m.unwrap_or_else(|e| panic!("{u:e} order {order}: {e:?}"))[0][0];
                let want = Vec3::new(10.0 * u, 0.5e-4 * u, 1.0);
                assert!(got.distance(want) < 1e-15, "{u:e} order {order}: {got:?}");
            }
        }
    }

    /// Beside a pole, however near, the offset point takes the base's own normal, not the one
    /// of the mixed derivative: `S = (u, u v, a u^2 v)` has the normal `(-a u v, -a u, 1)`,
    /// which with `a = 1e11` turns by 48 degrees within `u = 1e-11` of the pole.
    #[test]
    fn issue_31522_normal_beside_a_pole_is_the_surfaces_own() {
        let k = &Kernel::default();
        let (h, a) = (2e-5, 1e11);
        let point = |x: f64, y: f64, z: f64| CPoint::new(x, y, z, NOW);
        let net = [
            vec![point(0.0, 0.0, 0.0); 2],
            vec![point(0.5 * h, 0.0, 0.0), point(0.5 * h, 0.5 * h, 0.0)],
            vec![point(h, 0.0, 0.0), point(h, h, a * h * h)],
        ];
        let (across, along) = ([0.0, 0.0, 0.0, h, h, h], [0.0, 0.0, 1.0, 1.0]);
        let base = BSplineSurface::from_data(2, 1, 2, 1, 5, 3, &net, &across, &along).unwrap();
        let off = OffsetSurface::new(k, 1.0, base.into(), true, SS_UNKNOWN).unwrap();
        for u in [0.0, 1e-16, 1e-13, 1e-12, 5e-12, 1e-11, 1.1e-11, 1e-9] {
            let v = 0.5;
            let normal = Vec3::new(-a * u * v, -a * u, 1.0);
            let want = Vec3::new(u, u * v, a * u * u * v) + normal / normal.length();
            let got = off.evaluate_point(k, Point2::new(u, v)).unwrap();
            assert!(got.distance(want) < 1e-12, "{u:e}: {got:?}, want {want:?}");
        }
    }

    /// A short side is not a pole: `S = (1e6 + u, 1e-4 v, 1e6 u v)` over `v` in `[0, 1e-6]` has a
    /// side of 1e-10 at `u = 0`, less than the rounding of its coordinates, and a regular normal.
    #[test]
    fn issue_31522_short_side_is_not_a_pole() {
        let k = &Kernel::default();
        let (x0, h) = (1e6, 1e-6);
        let point = |x: f64, y: f64, z: f64| CPoint::new(x, y, z, NOW);
        let net = [
            vec![point(x0, 0.0, 0.0), point(x0, 1e-4 * h, 0.0)],
            vec![
                point(x0 + 1.0, 0.0, 0.0),
                point(x0 + 1.0, 1e-4 * h, 1e6 * h),
            ],
        ];
        let (across, along) = ([0.0, 0.0, 1.0, 1.0], [0.0, 0.0, h, h]);
        let base = BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &net, &across, &along).unwrap();
        let off = OffsetSurface::new(k, 1.0, base.into(), true, SS_UNKNOWN).unwrap();
        for u in [0.0, 1e-11, 1e-10, 1e-9, 1e-7] {
            let v = 0.5 * h;
            let normal = Vec3::new(1.0, 0.0, 1e6 * v).cross(Vec3::new(0.0, 1e-4, 1e6 * u));
            let want = Vec3::new(x0 + u, 1e-4 * v, 1e6 * u * v) + normal / normal.length();
            let uv = Point2::new(u, v);
            let point = off.evaluate_point(k, uv).unwrap();
            let simple = off
                .evaluate_simple(k, uv, 0, 0, flags(false, true))
                .unwrap()[0][0];
            for got in [point, simple] {
                assert!(got.distance(want) < 1e-9, "{u:e}: {got:?}, want {want:?}");
            }
        }
    }

    /// A point within main's boundary tolerance `10 * EFF_ZERO * (1 + span)` of the pole takes
    /// the limit too, where the limit normal is good there.
    #[test]
    fn issue_13610_point_within_the_boundary_tolerance_takes_the_limit() {
        assert_dome_limit(
            &dome_13610(),
            Point2::new(2e-12, 0.5),
            [
                ((0, 1), 0, DOME_13610_A),
                ((1, 0), 1, DOME_13610_B),
                ((1, 1), 0, DOME_13610_C),
            ],
        );
    }

    /// A parameter one rounding step off a pole, on either side of it, gives the offset point
    /// and derivatives of the pole. At `v = 0.5` the dome's generator from the apex is along
    /// `r = (0, sqrt(3) / 6, -1 / 9)` and turns along `(-2 / 3, 0, 0)`, so the base normal
    /// is along their cross product, `(0, 2 / 27, sqrt(3) / 9)`.
    #[test]
    fn issue_13610_point_one_rounding_step_off_a_pole_is_on_the_offset() {
        let k = &Kernel::default();
        let n = Vec3::new(0.0, 2.0 / 27.0, 3.0f64.sqrt() / 9.0)
            .unitize()
            .unwrap();
        let want = Vec3::new(0.0, 0.0, 1.0) + 0.2 * n;
        let (a, b, c) = (DOME_13610_A, DOME_13610_B, DOME_13610_C);
        let tiny = f64::from_bits(1);
        let across_u = |b: f64, c: f64| [((0, 1), 0, a), ((1, 0), 1, b), ((1, 1), 0, c)];
        let across_v = |b: f64, c: f64| [((1, 0), 0, a), ((0, 1), 1, b), ((1, 1), 0, c)];
        for (off, uvs, derivs) in [
            (
                dome_13610(),
                [Point2::new(tiny, 0.5), Point2::new(-tiny, 0.5)],
                across_u(b, c),
            ),
            (
                dome_13610_reversed(),
                [
                    Point2::new(1.0f64.next_down(), 0.5),
                    Point2::new(1.0f64.next_up(), 0.5),
                ],
                across_u(-b, -c),
            ),
            (
                dome_13610_transposed(),
                [Point2::new(0.5, tiny), Point2::new(0.5, -tiny)],
                across_v(b, c),
            ),
            (
                dome_13610_transposed_reversed(),
                [
                    Point2::new(0.5, 1.0f64.next_down()),
                    Point2::new(0.5, 1.0f64.next_up()),
                ],
                across_v(-b, -c),
            ),
        ] {
            for uv in uvs {
                let m = off
                    .evaluate_simple(k, uv, 1, 1, flags(false, false))
                    .unwrap();
                assert!(
                    (m[0][0] - want).length() < 1e-9,
                    "{uv:?}: {:?}, want {want:?}",
                    m[0][0]
                );
                assert_dome_limit(&off, uv, derivs);
            }
        }
    }

    /// Where the normal turns within `10 * EFF_ZERO` of a pole, a point beside it is not given
    /// the pole's limit normal. On the steep patch `B(u, v) = (u v, 100 v, 100 + 5e13 v^2)`,
    /// `[0, 1] x [0, 1e-6]`, whose pole is the `v = 0` row, the unit normal is along
    /// `(0, -a v, 1)` with `a = 1e12`.
    #[test]
    fn issue_13610_point_beside_a_steep_pole_keeps_its_own_normal() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};

        let k = &Kernel::default();
        let c = |x: f64, y: f64, z: f64| CPoint::new(x, y, z, NOW);
        let net = vec![
            vec![c(0.0, 0.0, 100.0), c(0.0, 5e-5, 100.0), c(0.0, 1e-4, 150.0)],
            vec![
                c(0.0, 0.0, 100.0),
                c(5e-7, 5e-5, 100.0),
                c(1e-6, 1e-4, 150.0),
            ],
        ];
        let base = Surface::from(
            BSplineSurface::from_data(
                1,
                2,
                1,
                2,
                3,
                5,
                &net,
                &[0.0, 0.0, 1.0, 1.0],
                &[0.0, 0.0, 0.0, 1e-6, 1e-6, 1e-6],
            )
            .unwrap(),
        );
        let (d, a) = (2.0, 1e12);
        let off = OffsetSurface::new(k, d, base, true, SS_UNKNOWN).unwrap();
        for v in [0.0, 1e-14, 1e-13, 1e-12] {
            let uv = Point2::new(0.5, v);
            let b = Vec3::new(0.5 * v, 100.0 * v, 100.0 + 5e13 * v * v);
            let n = Vec3::new(0.0, -a * v, 1.0).unitize().unwrap();
            // O_u = B_u: the normal does not depend on u. O_v beside the pole is still wrong
            // on the path that runs there (#13610), so it is not asserted.
            let ou = Vec3::new(v, 0.0, 0.0);
            for (hu, hv) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let m = off
                    .evaluate_simple(k, uv, hu, hv, flags(false, false))
                    .unwrap();
                assert!(
                    (m[0][0] - (b + d * n)).length() < 1e-9,
                    "v = {v:e} ({hu},{hv}): {:?}, want {:?}",
                    m[0][0],
                    b + d * n
                );
                if hu == 1 && v > 0.0 {
                    assert!(
                        (m[1][0] - ou).length() < 1e-6,
                        "v = {v:e} ({hu},{hv}): O_u {:?}, want {ou:?}",
                        m[1][0]
                    );
                }
            }
        }
    }

    #[test]
    fn issue_13610_limit_at_the_pole_on_the_upper_u_side() {
        let off = dome_13610_reversed();
        let uv = Point2::new(1.0, 0.5);
        assert_collapsed_limit(&off, uv, Point2::new(1.0 - 1e-6, 0.5));
        assert_dome_limit(
            &off,
            uv,
            [
                ((0, 1), 0, DOME_13610_A),
                ((1, 0), 1, -DOME_13610_B),
                ((1, 1), 0, -DOME_13610_C),
            ],
        );
    }

    #[test]
    fn issue_13610_limit_at_the_pole_on_the_lower_v_side() {
        let off = dome_13610_transposed();
        let uv = Point2::new(0.5, 0.0);
        assert_collapsed_limit(&off, uv, Point2::new(0.5, 1e-6));
        assert_dome_limit(
            &off,
            uv,
            [
                ((1, 0), 0, DOME_13610_A),
                ((0, 1), 1, DOME_13610_B),
                ((1, 1), 0, DOME_13610_C),
            ],
        );
    }

    #[test]
    fn issue_13610_limit_at_the_pole_on_the_upper_v_side() {
        let k = &Kernel::default();
        let off = dome_13610_transposed_reversed();
        let uv = Point2::new(0.5, 1.0);
        let inside = Point2::new(0.5, 1.0 - 1e-6);
        assert_collapsed_limit(&off, uv, inside);
        assert_dome_limit(
            &off,
            uv,
            [
                ((1, 0), 0, DOME_13610_A),
                ((0, 1), 1, -DOME_13610_B),
                ((1, 1), 0, -DOME_13610_C),
            ],
        );
        // the second-order entries, with the upper-half flags that keep the order at two
        let m = off
            .evaluate_simple(k, uv, 2, 2, flags(false, true))
            .unwrap();
        let near = off.evaluate(k, inside, 2, 2, flags(false, true)).unwrap();
        for (i, j) in [(2, 0), (1, 1), (0, 2)] {
            assert!(
                (m[i][j] - near[i][j]).length() <= 1e-4 * (1.0 + near[i][j].length()),
                "({i},{j}) not the limit: {:?} vs {:?}",
                m[i][j],
                near[i][j]
            );
        }
    }

    /// At a corner the record can name the side that is not collapsed: the collapsed side is
    /// read from the base, and the limit is the same.
    #[test]
    fn issue_13610_collapsed_side_at_a_corner_is_read_from_the_base() {
        let off = dome_13610_with(&DOME_13610_ROWS, 0.2, SS_VMIN);
        assert_collapsed_limit(&off, Point2::new(0.0, 0.0), Point2::new(1e-6, 0.0));
        let off = dome_13610_with(&DOME_13610_ROWS, 0.2, SS_UMIN | SS_VMIN);
        assert_collapsed_limit(&off, Point2::new(0.0, 0.0), Point2::new(1e-6, 0.0));
    }

    /// The gate reads the base's record, not the offset's: a record that names no side, its
    /// `copy`, and an offset reversed or swapped after it was built (whose record is not
    /// refreshed) all take the limit.
    #[test]
    fn issue_13610_limit_does_not_depend_on_the_offsets_record() {
        let k = &Kernel::default();
        let dome = [
            ((0, 1), 0, DOME_13610_A),
            ((1, 0), 1, DOME_13610_B),
            ((1, 1), 0, DOME_13610_C),
        ];
        let off = dome_13610_with(&DOME_13610_ROWS, 0.2, crate::geom::extent2d::SS_NONE);
        assert_dome_limit(&off, Point2::new(0.0, 0.5), dome);
        assert_dome_limit(&off.copy(k).unwrap(), Point2::new(0.0, 0.5), dome);

        let mut reversed = dome_13610();
        reversed.reverse(k, SurfParamType::U).unwrap();
        assert_collapsed_limit(
            &reversed,
            Point2::new(1.0, 0.5),
            Point2::new(1.0 - 1e-6, 0.5),
        );

        let mut swapped = dome_13610();
        swapped.swap_uv(k).unwrap();
        assert_dome_limit(
            &swapped,
            Point2::new(0.5, 0.0),
            [
                ((1, 0), 0, DOME_13610_A),
                ((0, 1), 1, DOME_13610_B),
                ((1, 1), 0, DOME_13610_C),
            ],
        );
    }

    type Net13610 = Vec<Vec<[f64; 3]>>;

    fn offset_of_net_13610(net: &Net13610, degree: usize, distance: f64) -> OffsetSurface {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        let w = -f64::MAX;
        let points = net
            .iter()
            .map(|r| r.iter().map(|&[x, y, z]| CPoint::new(x, y, z, w)).collect())
            .collect();
        let inner = net.len() - degree - 1;
        let mut knots = vec![0.0; degree + 1];
        knots.extend((1..=inner).map(|i| i as f64 / (inner + 1) as f64));
        knots.extend(vec![1.0; degree + 1]);
        let nl = NlSurface::new(points, degree, degree, knots.clone(), knots).unwrap();
        let base = Surface::from(BSplineSurface::from_nurb(nl, false));
        OffsetSurface::new(
            &Kernel::default(),
            distance,
            base,
            true,
            crate::geom::extent2d::SS_NONE,
        )
        .unwrap()
    }

    /// A 5 x 5 net whose last row in v is one apex, the rows' other ends on a curve that is
    /// neither a circle nor planar.
    fn cone_net_13610() -> Net13610 {
        let apex = [0.1, -0.2, 0.3];
        (0..5)
            .map(|i| {
                let a = 0.5 * f64::from(i);
                let c = [
                    1.2 * det::cos(a) * (1.0 + 0.25 * det::sin(2.0 * a)),
                    0.8 * det::sin(a),
                    0.6 + 0.4 * det::sin(1.7 * a + 0.3),
                ];
                (0..5)
                    .map(|j| {
                        let t = 1.0 - f64::from(j) / 4.0;
                        std::array::from_fn(|x| apex[x] + t * (c[x] - apex[x]))
                    })
                    .collect()
            })
            .collect()
    }

    /// A 5 x 5 net whose first row in u is one point and that curves in both directions
    /// and is not a surface of revolution.
    fn general_pole_net_13610() -> Net13610 {
        (0..5)
            .map(|i| {
                let r = f64::from(i);
                (0..5)
                    .map(|j| {
                        let a = 0.9 * f64::from(j);
                        [
                            0.5 * r * det::cos(a) + 0.05 * r * r * f64::from(j),
                            0.4 * r * det::sin(a) + 0.1 * r * r * det::cos(0.7 * a),
                            0.3 * r + 0.15 * r * r * det::sin(2.0 * a) + 0.1 * r * det::cos(a),
                        ]
                    })
                    .collect()
            })
            .collect()
    }

    /// The net with its pole carried to each of the four sides.
    fn net_variants_13610(net: &Net13610) -> Vec<Net13610> {
        let transposed: Net13610 = (0..net[0].len())
            .map(|j| net.iter().map(|row| row[j]).collect())
            .collect();
        let mut out = Vec::new();
        for n in [net, &transposed] {
            let mut reversed = n.clone();
            reversed.reverse();
            out.push(n.clone());
            out.push(reversed);
        }
        out
    }

    /// Past the domain at a pole the offset's normal is the base's at the point the offset
    /// evaluates, as inside the domain. At 178b594fd3d4 the generic body read the limit's
    /// derivatives: a cone-like pole came out reversed on one side, a general pole off by
    /// about `d (n_uv . n) / |B_uv|`.
    #[test]
    fn issue_13610_normal_past_a_clamped_pole_is_the_bases() {
        let k = &Kernel::default();
        let l = Side::Left;
        let mut failures = Vec::new();
        for (name, degree, net) in [
            ("cone", 2, cone_net_13610()),
            ("general", 3, general_pole_net_13610()),
        ] {
            for (v, variant) in net_variants_13610(&net).iter().enumerate() {
                for distance in [0.1, -0.1] {
                    for swap in [false, true] {
                        let mut off = offset_of_net_13610(variant, degree, distance);
                        if swap {
                            off.swap_uv(k).unwrap();
                        }
                        let record = base_singularities(k, &off.surface).unwrap();
                        let dom = off.surface.natural_uv_domain_with_nurb(k).unwrap();
                        let (su, sv) = (dom.x_length(), dom.y_length());
                        let (u0, u1) = (dom.u_min(), dom.u_max());
                        let (v0, v1) = (dom.v_min(), dom.v_max());
                        let mut asked = Vec::new();
                        let across_u = [
                            (u0 - 0.5 * su, record & SS_UMIN),
                            (u1 + 0.5 * su, record & SS_UMAX),
                        ];
                        for (u, bit) in across_u {
                            if bit != 0 {
                                for pv in [0.5 * (v0 + v1), v0 - 0.5 * sv, v1 + 0.5 * sv] {
                                    asked.push(Point2::new(u, pv));
                                }
                            }
                        }
                        let across_v = [
                            (v0 - 0.5 * sv, record & SS_VMIN),
                            (v1 + 0.5 * sv, record & SS_VMAX),
                        ];
                        for (pv, bit) in across_v {
                            if bit != 0 {
                                for u in [0.5 * (u0 + u1), u0 - 0.5 * su, u1 + 0.5 * su] {
                                    asked.push(Point2::new(u, pv));
                                }
                            }
                        }
                        if asked.is_empty() {
                            failures.push(format!(
                                "{name} variant {v} d {distance} swap {swap}: no pole recorded"
                            ));
                        }
                        for uv in asked {
                            let eu = off.evaluated_uv(k, uv).unwrap();
                            let want = off.evaluate_normal(k, eu, l, l).unwrap();
                            let inward = Point2::new(
                                eu.x + if eu.x - u0 < u1 - eu.x {
                                    1e-7 * su
                                } else {
                                    -1e-7 * su
                                },
                                eu.y + if eu.y - v0 < v1 - eu.y {
                                    1e-7 * sv
                                } else {
                                    -1e-7 * sv
                                },
                            );
                            let inside = off.evaluate_normal(k, inward, l, l).unwrap();
                            let mut ext = off.copy(k).unwrap();
                            let got = [
                                off.evaluate_normal(k, uv, l, l).unwrap(),
                                ext.evaluate_normal_extending(k, uv, l, l).unwrap(),
                                OffsetEval::new(&off).evaluate_normal(k, uv, l, l).unwrap(),
                            ];
                            for (which, n) in got.into_iter().enumerate() {
                                if (n - want).length() > 1e-12 || (n - inside).length() > 1e-5 {
                                    failures.push(format!(
                                        "{name} variant {v} d {distance} swap {swap} at ({:.3}, {:.3}) path {which}: {n:?} want {want:?}",
                                        uv.x, uv.y
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(
            failures.is_empty(),
            "{} failures:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    /// Past the domain at a regular boundary point nothing is taken from a limit: the
    /// generic body answers, as before.
    #[test]
    fn issue_13610_normal_past_a_regular_boundary_is_the_generic_bodys() {
        let k = &Kernel::default();
        let off = dome_13610();
        let uv = Point2::new(1.5, 0.5);
        let want =
            base_evaluate_normal(k, &OffsetEval::new(&off), uv, Side::Left, Side::Left).unwrap();
        let got = off.evaluate_normal(k, uv, Side::Left, Side::Left).unwrap();
        assert!((got - want).length() < 1e-15, "{got:?} want {want:?}");
    }

    /// Where the pole probe cannot run (offsets nested three deep: the nested base is
    /// refused) the generic body answers or reports as before, never the probe's error.
    #[test]
    fn issue_13610_normal_past_a_pole_the_probe_cannot_take_is_the_generic_bodys() {
        let k = &Kernel::default();
        let inner = OffsetSurface::new(
            k,
            0.1,
            Surface::from(dome_13610()),
            true,
            crate::geom::extent2d::SS_NONE,
        )
        .unwrap();
        let off = OffsetSurface::new(
            k,
            0.1,
            Surface::from(inner),
            true,
            crate::geom::extent2d::SS_NONE,
        )
        .unwrap();
        for uv in [Point2::new(-0.5, 0.5), Point2::new(-0.5, 1.5)] {
            let want = base_evaluate_normal(k, &OffsetEval::new(&off), uv, Side::Left, Side::Left);
            let got = off.evaluate_normal(k, uv, Side::Left, Side::Left);
            assert_eq!(format!("{got:?}"), format!("{want:?}"));
        }
    }

    /// A third-order limit needs base derivatives of order 5, past the evaluator's largest
    /// order: the request keeps main's path and values (not the limits, #13610 stays open
    /// for them), recorded on main cc04a168c4e.
    #[test]
    fn issue_13610_third_order_request_at_a_pole_keeps_its_status() {
        let k = &Kernel::default();
        let off = dome_13610();
        let uv = Point2::new(0.0, 0.5);
        let m = off
            .evaluate_simple(k, uv, 3, 0, flags(false, false))
            .unwrap();
        assert!((m[0][0] - off.evaluate_point(k, uv).unwrap()).length() < 1e-12);
        assert!(
            (m[1][0].y - 1.154_697_275_438_388).abs() < 1e-12,
            "{:?}",
            m[1][0]
        );
        let d3 = -1.103_243_879_687_360_9e22;
        assert!((m[3][0].y - d3).abs() < 1e-9 * d3.abs(), "{:?}", m[3][0]);
    }

    /// An offset of the dome in a twist volume (`SrfInVolume`, which reports its order cap 3
    /// as invalid input): first order takes the limit; second order keeps main's values,
    /// recorded on main cc04a168c4e, instead of failing.
    #[test]
    fn issue_13610_srf_in_volume_pole_declines_where_the_base_stops_at_order_3() {
        use crate::surface::srf_in_volume::SrfInVolume;
        use crate::surface::twist_volume::TwistVolume;
        let k = &Kernel::default();
        let volume = TwistVolume::create(Vec3::ZERO, Vec3::Z, Vec3::X, 4.0, 1e-3);
        let base = SrfInVolume::new(k, dome_13610().base_surface().clone(), true, volume, 0, 3);
        let base = Surface::from(base.unwrap());
        let off = OffsetSurface::new(k, 0.2, base, true, SS_UMIN).unwrap();
        let uv = Point2::new(0.0, 0.5);
        let e = off
            .base_surface()
            .evaluate_simple(k, uv, 4, 4, flags(false, true))
            .unwrap_err();
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        let near = off
            .evaluate_simple(k, Point2::new(1e-6, 0.5), 1, 1, flags(false, false))
            .unwrap();
        for (hu, hv) in [(1, 0), (0, 1)] {
            let m = off
                .evaluate_simple(k, uv, hu, hv, flags(false, false))
                .unwrap();
            assert!(
                (m[hu][hv] - near[hu][hv]).length() < 1e-4,
                "({hu},{hv}) {:?} vs {:?}",
                m[hu][hv],
                near[hu][hv]
            );
        }
        let m = off
            .evaluate_simple(k, uv, 1, 1, flags(false, false))
            .unwrap();
        let main_d11 = -30_165_867_485.733_59;
        assert!(
            (m[1][1].y - main_d11).abs() < 1e-9 * main_d11.abs(),
            "{:?}",
            m[1][1]
        );
    }

    /// The same decline when the `SrfInVolume` base is wrapped in a `CurveBounded`.
    #[test]
    fn issue_13610_wrapped_srf_in_volume_pole_declines_where_the_base_stops_at_order_3() {
        use crate::surface::curve_bounded_surface::CurveBoundedSurface;
        use crate::surface::srf_in_volume::SrfInVolume;
        use crate::surface::twist_volume::TwistVolume;
        let k = &Kernel::default();
        let volume = TwistVolume::create(Vec3::ZERO, Vec3::Z, Vec3::X, 4.0, 1e-3);
        let base = SrfInVolume::new(k, dome_13610().base_surface().clone(), true, volume, 0, 3);
        let wrapped =
            CurveBoundedSurface::new(Surface::from(base.unwrap()), Vec::new(), Vec::new(), true)
                .unwrap();
        let off = OffsetSurface::new(k, 0.2, Surface::from(wrapped), true, SS_UMIN).unwrap();
        let m = off
            .evaluate_simple(k, Point2::new(0.0, 0.5), 1, 1, flags(false, false))
            .unwrap();
        let main_d11 = -30_165_867_485.733_59;
        assert!(
            (m[1][1].y - main_d11).abs() < 1e-9 * main_d11.abs(),
            "{:?}",
            m[1][1]
        );
    }

    /// Where the limit declines, the request keeps main's status, recorded on main
    /// cc04a168c4e: `|G|` below the tolerance (a pole whose first two rows coincide), both
    /// sides collapsed (a corner), and neither side collapsed (`Bu` vanishing at one boundary
    /// point only, where main's values are huge).
    #[test]
    fn issue_13610_limit_declines_keep_mains_status() {
        let k = &Kernel::default();
        let no_normal = |off: &OffsetSurface, uv: Point2| {
            for (hu, hv, upper) in [(1, 1, false), (2, 2, true)] {
                let e = off
                    .evaluate_simple(k, uv, hu, hv, flags(false, upper))
                    .unwrap_err();
                assert_eq!(
                    e.surface_failure(),
                    Some(&SurfaceFailure::NoNormal),
                    "({hu},{hv},{upper})"
                );
            }
        };
        let mut rows = DOME_13610_ROWS;
        rows[1] = rows[0];
        no_normal(&dome_13610_with(&rows, 0.2, SS_UMIN), Point2::new(0.0, 0.5));

        let mut rows = DOME_13610_ROWS;
        for row in &mut rows {
            row[0] = DOME_13610_ROWS[0][0];
        }
        no_normal(
            &dome_13610_with(&rows, 0.2, SS_UMIN | SS_VMIN),
            Point2::new(0.0, 0.0),
        );

        let c = [0.0, 1.0, 2.0, 3.0];
        let mut rows: [[[f64; 3]; 4]; 4] =
            std::array::from_fn(|i| std::array::from_fn(|j| [c[i], c[j], 0.0]));
        for (j, p) in rows[1].iter_mut().enumerate() {
            let s = if j >= 2 { -1.0 } else { 1.0 };
            *p = [s * 0.25, c[j], s * 0.1];
        }
        let off = dome_13610_with(&rows, 0.2, SS_UMIN);
        let m = off
            .evaluate_simple(k, Point2::new(0.0, 0.5), 1, 1, flags(false, false))
            .unwrap();
        let main_d10 = 20_062_695_924.764_893;
        assert!(
            (m[1][0].x - main_d10).abs() < 1e-9 * main_d10,
            "{:?}",
            m[1][0]
        );
    }

    /// An offset by 2 of a Step-wrapped base, whose evaluator stops at order 3, with its
    /// record built from the base.
    fn step_offset_13610(base: Surface) -> OffsetSurface {
        use crate::surface::surface::p1::StepSurface;
        let k = Kernel::default();
        let base = Surface::from(StepSurface::new(base, true).unwrap());
        OffsetSurface::new(&k, 2.0, base, true, SS_UNKNOWN).unwrap()
    }

    /// At a pole of a base that stops at order 3: `evaluate_point` is within 1e-6 of
    /// `want_point`; requests of orders 0 and 1 succeed with that point (to 1e-12) and first
    /// derivatives within 1e-6 of those at `inside`; second-order ones need the base's order
    /// 4, so the limit declines and they keep main's status, `NoNormal`.
    fn assert_capped_base_pole(off: &OffsetSurface, uv: Point2, inside: Point2, want_point: Vec3) {
        let k = &Kernel::default();
        assert_eq!(
            off.base_surface()
                .evaluate_simple(k, uv, 4, 4, flags(false, true))
                .unwrap_err()
                .surface_failure(),
            Some(&SurfaceFailure::DerivativeOrderTooHigh { max: 3 })
        );
        let point = off.evaluate_point(k, uv).unwrap();
        assert!((point - want_point).length() < 1e-6, "point {point:?}");
        for (hu, hv, upper) in [(0, 0, false), (1, 0, false), (0, 1, false), (1, 1, true)] {
            let m = off
                .evaluate_simple(k, uv, hu, hv, flags(false, upper))
                .unwrap();
            let near = off
                .evaluate_simple(k, inside, hu, hv, flags(false, upper))
                .unwrap();
            assert!(
                (m[0][0] - point).length() < 1e-12,
                "({hu},{hv}) point {:?} vs {point:?}",
                m[0][0]
            );
            for (i, j) in [(1, 0), (0, 1)] {
                if i <= hu && j <= hv {
                    assert!(
                        (m[i][j] - near[i][j]).length() < 1e-6,
                        "({hu},{hv}): ({i},{j}) {:?} vs {:?}",
                        m[i][j],
                        near[i][j]
                    );
                }
            }
        }
        for (hu, hv, upper) in [(1, 1, false), (2, 2, true), (2, 0, true), (0, 2, true)] {
            let e = off
                .evaluate_simple(k, uv, hu, hv, flags(false, upper))
                .unwrap_err();
            assert_eq!(
                e.surface_failure(),
                Some(&SurfaceFailure::NoNormal),
                "({hu},{hv},{upper})"
            );
        }
    }

    #[test]
    fn issue_13610_step_wrapped_sphere_pole_declines_where_the_base_stops_at_order_3() {
        use crate::surface::sphere::{Sphere, SphereOptions};
        let sphere = Sphere::new(
            &Kernel::default(),
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Extent2d::from_bounds(0.0, -90.0, 360.0, 90.0),
            5.0,
            SphereOptions::default(),
        )
        .unwrap();
        let off = step_offset_13610(Surface::from(sphere));
        assert_eq!(off.singularities() & (SS_VMIN | SS_VMAX), SS_VMIN | SS_VMAX);
        assert_capped_base_pole(
            &off,
            Point2::new(60.0, 90.0),
            Point2::new(60.0, 90.0 - 1e-6),
            Vec3::new(0.0, 0.0, 7.0),
        );
        assert_capped_base_pole(
            &off,
            Point2::new(60.0, -90.0),
            Point2::new(60.0, -90.0 + 1e-6),
            Vec3::new(0.0, 0.0, -7.0),
        );
    }

    /// The apex of a Step-wrapped cone: main's `evaluate_simple` fails there at every order
    /// (`NoNormal`) while its `evaluate_point` succeeds; orders 0 and 1 now take the limit
    /// along the ruling and agree with `evaluate_point`.
    #[test]
    fn issue_13610_step_wrapped_cone_apex_declines_where_the_base_stops_at_order_3() {
        use crate::surface::cone::Cone;
        let cone = Cone::new_bounded(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            3.0,
            0.0,
            0.0,
            360.0,
            4.0,
            false,
            false,
            false,
        );
        let off = step_offset_13610(Surface::from(cone));
        assert_ne!(off.singularities() & SS_VMAX, 0);
        // the apex (0, 0, 4) plus 2 along the ruling's normal (4 cos 60, 4 sin 60, 3) / 5
        let (c, s) = (0.5, 0.866_025_403_784_438_6);
        assert_capped_base_pole(
            &off,
            Point2::new(60.0, 4.0),
            Point2::new(60.0, 4.0 - 1e-6),
            Vec3::new(1.6 * c, 1.6 * s, 5.2),
        );
    }

    #[test]
    fn plane_offset_point_and_derivatives() {
        let k = &Kernel::default();
        let off = offset(2.0);
        let p = off.evaluate_point(k, Point2::new(0.25, 0.5)).unwrap();
        assert_eq!(p, Vec3::new(0.25, 0.5, 2.0));
        let d = off
            .evaluate(k, Point2::new(0.25, 0.5), 1, 1, flags(true, false))
            .unwrap();
        assert_eq!(d[0][0], Vec3::new(0.25, 0.5, 2.0));
        assert_eq!(d[1][0], Vec3::new(1.0, 0.0, 0.0));
        assert_eq!(d[0][1], Vec3::new(0.0, 1.0, 0.0));
        assert_eq!(d[1][1], Vec3::ZERO);
    }

    #[test]
    fn too_many_derivatives_and_clamping() {
        let k = &Kernel::default();
        let off = offset(-1.0);
        assert!(off
            .evaluate(k, Point2::new(0.5, 0.5), 2, 2, flags(true, false))
            .is_err());
        // outside the domain without extension: clamped
        let p = off.evaluate_point(k, Point2::new(2.0, -1.0)).unwrap();
        assert_eq!(p, Vec3::new(1.0, 0.0, -1.0));
        assert_eq!(off.degree(), 3);
    }

    #[test]
    fn upper_half_with_unequal_orders_writes_past_the_array() {
        let k = &Kernel::default();
        let off = offset(1.0);
        let r = off.evaluate(k, Point2::new(0.5, 0.5), 0, 2, flags(true, true));
        assert!(matches!(r, Err(SolidError::InvalidInput { .. })));
    }

    /// check-once: an offset surface has a content and an evaluation digest, so an edge's gap
    /// to a face on it is sampled once and the body check keeps the face clean: the same for its
    /// copy, another for another distance, base or extension.
    #[test]
    fn an_offset_surface_has_a_digest() {
        use crate::geom::content::{Content, Digest};
        let k = Kernel::default();
        let content = |s: &Surface| {
            let mut d = Digest::new();
            s.content(&mut d).map(|()| d.finish())
        };
        let eval = |s: &Surface| {
            let mut d = Digest::new();
            s.eval_content(&mut d).map(|()| d.finish())
        };
        let a = Surface::from(offset(2.0));
        assert!(content(&a).is_some(), "an offset of a plane has a digest");
        assert!(eval(&a).is_some(), "and an evaluation digest");
        assert_eq!(content(&a), content(&a.clone()), "its copy has the same");
        assert_eq!(eval(&a), eval(&a.clone()));
        let other = Surface::from(offset(3.0));
        assert_ne!(content(&a), content(&other), "another distance");
        assert_ne!(eval(&a), eval(&other));
        let moved = Surface::from(
            OffsetSurface::new(
                &k,
                2.0,
                Surface::from(Plane::new(
                    Vec3::new(0.0, 0.0, 1.0),
                    Vec3::new(1.0, 0.0, 0.0),
                    Vec3::new(0.0, 1.0, 0.0),
                    Vec2::new(1.0, 1.0),
                    &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
                )),
                true,
                crate::geom::extent2d::SS_NONE,
            )
            .unwrap(),
        );
        assert_ne!(content(&a), content(&moved), "another base");
        assert_ne!(eval(&a), eval(&moved));
        let extended = offset(2.0);
        extended.pending_extension.set(Some(Box::new(plane())));
        let extended = Surface::from(extended);
        assert_ne!(content(&a), content(&extended), "another extension");
        assert_ne!(eval(&a), eval(&extended));
    }

    #[test]
    fn nested_offsets_add_and_twice_nested_fails() {
        let k = Kernel::default();
        let inner = offset(1.0);
        let outer = OffsetSurface::new(&k, 2.0, Surface::from(inner), true, SS_UNKNOWN).unwrap();
        let p = outer.evaluate_point(&k, Point2::new(0.5, 0.5)).unwrap();
        assert_eq!(p, Vec3::new(0.5, 0.5, 3.0));
        let twice = OffsetSurface::new(&k, 1.0, Surface::from(outer), true, SS_UNKNOWN).unwrap();
        assert!(twice.evaluate_point(&k, Point2::new(0.5, 0.5)).is_err());
    }

    /// A nested offset's base point is the inner offset's point, where its flattened distance
    /// (here zero) would put the centre.
    #[test]
    fn a_nested_offsets_base_point_is_the_inner_offset_not_the_flattened_one() {
        let k = Kernel::default();
        let inner = OffsetSurface::new(&k, 2.0, plane(), true, SS_UNKNOWN).unwrap();
        let outer = OffsetSurface::new(&k, -2.0, Surface::from(inner), true, SS_UNKNOWN).unwrap();
        let uv = Point2::new(0.5, 0.5);
        let centre = outer.evaluate_point(&k, uv).unwrap();
        assert!(
            (centre - Vec3::new(0.5, 0.5, 0.0)).length() < 1e-12,
            "{centre:?}"
        );
        let base = outer.base_point_extending_for_call(&k, uv).unwrap();
        assert!(
            (base - Vec3::new(0.5, 0.5, 2.0)).length() < 1e-12,
            "{base:?}"
        );
    }

    #[test]
    fn constructor_bounds_nesting_before_domain_queries() {
        let k = Kernel::default();
        let mut surface = plane();
        for _ in 0..MAX_SURFACE_NESTING {
            surface = OffsetSurface::new(&k, 1.0, surface, true, 0)
                .unwrap()
                .into();
        }
        assert_eq!(
            surface.natural_uv_domain_if_built(),
            plane().natural_uv_domain_if_built()
        );
        let copy = surface.clone();
        assert!(matches!(
            OffsetSurface::new(&k, 1.0, surface, true, 0),
            Err(SolidError::InvalidInput { .. })
        ));
        assert!(matches!(
            crate::surface::surface::p1::StepSurface::new(copy, true),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    fn face_owned(s: Surface) -> Surface {
        let mut s = s;
        s.set_owner(Some(ObjectRef {
            type_code: crate::geom::assert_array::labels::FACE_TYPE,
            key: ObjectKey(0),
        }));
        s
    }

    fn is_face_tolerance<T>(r: &Result<T>) -> bool {
        matches!(
            r,
            Err(SolidError::Unported {
                unit: "topology.face_p2",
                ..
            })
        )
    }

    /// A face-owned offset asks its face for the box expansion (through the base's
    /// owner chain upstream), as a face-owned B-spline does; it never falls back to
    /// the default zone tolerance.
    #[test]
    fn face_owned_box_expansion_needs_the_face_tolerance() {
        let k = Kernel::default();
        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let off = face_owned(Surface::from(offset(2.0)));
        assert!(is_face_tolerance(&off.calculate_bounding_box(
            &k,
            &dom,
            [true, false, false],
            true
        )));
        assert!(is_face_tolerance(&off.calculate_bounding_box(
            &k,
            &dom,
            [false, false, true],
            true
        )));
        // no expansion, no tolerance: the box is computed
        assert!(off.is_planar(&k, 1e-6).is_ok());
        assert!(off
            .calculate_bounding_box(&k, &dom, [true, true, true], false)
            .is_ok());

        // a nested offset passes the face down to its base
        let nested = OffsetSurface::new(&k, 1.0, Surface::from(offset(2.0)), true, 0).unwrap();
        let nested = face_owned(Surface::from(nested));
        assert!(is_face_tolerance(&nested.calculate_bounding_box(
            &k,
            &dom,
            [true, false, false],
            true
        )));

        // without a face the base's default expansion is used
        let free = Surface::from(offset(2.0));
        assert!(free
            .calculate_bounding_box(&k, &dom, [true, true, true], true)
            .is_ok());
    }

    fn base_of(s: &Surface) -> &Surface {
        match s.kind() {
            SurfaceKind::OffsetSurface(o) => o.base_surface(),
            _ => panic!("not an offset"),
        }
    }

    /// An owning offset is its base's owner (`m_pSurface->SetOwner(this)`), so the
    /// base's `GetFace()` follows the offset's owner chain at every nesting level; a
    /// copy re-owns its base without a face; a shared base keeps its caller's owner.
    #[test]
    fn owned_base_follows_the_owner_chain() {
        use crate::surface::surface::p1::zone_tol_3d;
        let k = Kernel::default();
        let face = ObjectRef {
            type_code: crate::geom::assert_array::labels::FACE_TYPE,
            key: ObjectKey(3),
        };
        let inner = Surface::from(OffsetSurface::new(&k, 1.0, plane(), true, 0).unwrap());
        assert_eq!(base_of(&inner).owner(), Some(BASE_OWNER));
        assert_eq!(base_of(&inner).face().unwrap(), None);

        let mut outer = Surface::from(OffsetSurface::new(&k, 1.0, inner, true, 0).unwrap());
        outer.set_owner(Some(face));
        let mid = base_of(&outer);
        assert_eq!(mid.owner(), Some(BASE_OWNER));
        assert_eq!(mid.face().unwrap(), Some(face));
        assert_eq!(base_of(mid).face().unwrap(), Some(face));
        // the solver's loose tolerance asks the face (GetZoneTol3d(GetOwner()))
        assert!(is_face_tolerance(&zone_tol_3d(&k, base_of(mid))));

        // the copy constructor resets the owner; the copy still owns its bases
        let copy = outer.clone();
        assert_eq!(copy.owner(), None);
        assert_eq!(base_of(&copy).owner(), Some(BASE_OWNER));
        assert_eq!(base_of(base_of(&copy)).face().unwrap(), None);

        outer.set_owner(None);
        assert_eq!(base_of(base_of(&outer)).face().unwrap(), None);

        // a non-owning offset shares its caller's surface, owner included; its copy
        // reruns GetSingularities on that surface, which asks the caller's face
        let mut caller = plane();
        caller.set_owner(Some(face));
        let shared = OffsetSurface::new(&k, 1.0, caller.clone_keeping_owner(), false, 0).unwrap();
        assert_eq!(shared.base_surface().owner(), Some(face));
        assert!(is_face_tolerance(&shared.copy(&k)));
        caller.set_owner(Some(BASE_OWNER));
        let shared = OffsetSurface::new(&k, 1.0, caller.clone_keeping_owner(), false, 0).unwrap();
        let copy = shared.copy(&k).unwrap();
        assert_eq!(copy.base_surface().owner(), Some(BASE_OWNER));
    }

    #[test]
    fn default_singularities_come_from_the_base() {
        let k = Kernel::default();
        let off = OffsetSurface::new(&k, 1.0, plane(), true, SS_UNKNOWN).unwrap();
        let base = plane()
            .get_singularities(&k, false, false)
            .unwrap()
            .singular;
        assert_eq!(off.singularities(), base);
        assert_eq!(off.singularities(), crate::geom::extent2d::SS_NONE);
    }

    #[test]
    fn transform_needs_an_owned_base_and_uniform_scale() {
        let k = Kernel::default();
        let mut off =
            OffsetSurface::new(&k, 1.0, plane(), false, crate::geom::extent2d::SS_NONE).unwrap();
        let id = Axis2Placement::default();
        assert!(off.transform(&k, &id, None).is_ok());
        assert!(off
            .transform(&k, &id, Some(Vec3::new(1.0, 2.0, 1.0)))
            .is_err());
        assert!(off.swap_uv(&k).is_err());
    }

    /// An offset over a lazy analytic base (a cylinder or torus built without its NURB,
    /// as the B-rep reader's recogniser leaves them) answers the natural domain of the
    /// NURB its base makes, as upstream's `GetNaturalUVDomain` does through the base's
    /// `GetOrCreateGwNurbPointer`; the kernel-free path would answer the NURB-less base's
    /// empty domain.
    #[test]
    fn offset_of_a_lazy_base_reads_the_made_nurb_domain() {
        use crate::surface::cone::Cone;
        use crate::surface::torus::{Torus, TorusOptions};
        let k = Kernel::default();
        let (o, x, y) = (
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let cylinder = Surface::from(Cone::new_bounded(
            o, x, y, 2.0, 2.0, 0.0, 270.0, 3.0, false, false, false,
        ));
        let torus = Surface::from(
            Torus::new(
                &k,
                o,
                x,
                y,
                Extent2d::from_bounds(0.0, 0.0, 180.0, 180.0),
                3.0,
                1.0,
                TorusOptions {
                    swap_uv: false,
                    inside_out: false,
                    circle_nurb: None,
                },
            )
            .unwrap(),
        );
        let empty = Extent2d::from_bounds(0.0, 0.0, 0.0, 0.0);
        for (name, base) in [("cylinder", cylinder), ("torus", torus)] {
            assert_eq!(
                base.natural_uv_domain_if_built(),
                empty,
                "{name}: the base starts lazy"
            );
            let want = base.natural_uv_domain_with_nurb(&k).unwrap();
            assert_ne!(want, empty, "{name}: the made NURB has a domain");
            let off = Surface::from(OffsetSurface::new(&k, 0.5, base, true, SS_UNKNOWN).unwrap());
            assert_eq!(off.natural_uv_domain_with_nurb(&k).unwrap(), want, "{name}");
        }
    }

    /// Two copies of one offset of a half cylinder (r 5, offset 4) evaluated beyond both
    /// ends of its arc, one straight at the farther points, the other after two nearer
    /// ones first (tangency-labs/solidcore#419, WR-458): upstream's extension reached
    /// one domain size past the first point, so the copies disagreed; extended from the
    /// base, the same points give the same extension.
    fn offset_extension_gap() -> f64 {
        use crate::surface::cone::Cone;
        let k = Kernel::default();
        let mut half = Cone::new_cylinder_bounded(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            5.0,
            0.0,
            180.0,
            10.0,
            false,
            false,
            false,
        );
        half.make_nurb(&k).unwrap();
        let half = Surface::from(half);
        let d = half.natural_uv_domain_with_nurb(&k).unwrap();
        let len = d.max().x - d.min().x;
        let v = 0.5 * (d.min().y + d.max().y);
        let make = || {
            let mut o =
                OffsetSurface::new(&k, 4.0, half.clone(), true, crate::geom::extent2d::SS_NONE)
                    .unwrap();
            o.set_allow_extension(true);
            o
        };
        let (mut first, mut second) = (make(), make());
        for u in [d.max().x + 0.067 * len, d.min().x - 0.067 * len] {
            first
                .evaluate_point_extending(&k, Point2::new(u, v))
                .unwrap();
        }
        let mut gap: f64 = 0.0;
        for u in [d.max().x + 0.116 * len, d.min().x - 0.116 * len] {
            let uv = Point2::new(u, v);
            let b = second.evaluate_point_extending(&k, uv).unwrap();
            let a = first.evaluate_point_extending(&k, uv).unwrap();
            gap = gap.max((a - b).length());
        }
        gap
    }

    #[test]
    fn issue_419_offset_extension_does_not_depend_on_evaluation_order() {
        let fixed = offset_extension_gap();
        assert!(fixed < 1e-9, "fixed copies disagree by {fixed}");
    }

    /// The farthest two copies of an offset (4) of `base` disagree at points 0.3 and 0.9
    /// domains past each end of `u`, one copy first extended 1.5 domains out (two domains
    /// each side), the other only as far as the point asked (one domain): whether the
    /// extension's parameters depend on how far it reaches.
    fn extent_gap(base: &Surface) -> f64 {
        let k = Kernel::default();
        let d = base.natural_uv_domain_with_nurb(&k).unwrap();
        let len = d.max().x - d.min().x;
        let v = 0.5 * (d.min().y + d.max().y);
        let make = || {
            let mut o =
                OffsetSurface::new(&k, 4.0, base.clone(), true, crate::geom::extent2d::SS_NONE)
                    .unwrap();
            o.set_allow_extension(true);
            o
        };
        let mut far = make();
        for u in [d.max().x + 1.5 * len, d.min().x - 1.5 * len] {
            far.evaluate_point_extending(&k, Point2::new(u, v)).unwrap();
        }
        let mut gap: f64 = 0.0;
        for f in [0.3, 0.9] {
            for u in [d.max().x + f * len, d.min().x - f * len] {
                let uv = Point2::new(u, v);
                let mut near = make();
                let b = near.evaluate_point_extending(&k, uv).unwrap();
                let a = far.evaluate_point_extending(&k, uv).unwrap();
                let apart = (a - b).length();
                assert!(apart.is_finite(), "{a:?} and {b:?} at {uv:?}");
                gap = gap.max(apart);
            }
        }
        gap
    }

    /// #18921, #21274: an extension evaluates the same at a point however far it was
    /// extended before, on both paths (a cylinder continuing as itself, a B-spline by G1R):
    /// a copy first extended 1.5 domains each way against a fresh one at 0.3 and 0.9.
    #[test]
    fn offset_extension_parameters_do_not_depend_on_its_extent() {
        use crate::surface::cone::Cone;
        let k = Kernel::default();
        let mut quarter = Cone::new_cylinder_bounded(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            5.0,
            0.0,
            90.0,
            10.0,
            false,
            false,
            false,
        );
        quarter.make_nurb(&k).unwrap();
        let cyl = extent_gap(&Surface::from(quarter));
        let bspline = extent_gap(&biquadratic_base());
        assert!(
            cyl < 1e-9 && bspline < 1e-9,
            "cylinder {cyl}, B-spline {bspline}"
        );
    }

    /// #18921: the offset of a B-spline cone whose `u = 0` row is its apex extends past
    /// its domain. The closedness test of the extension fails its derivative angle at
    /// the apex once it has stored the copy to extend; as upstream's second call, the
    /// extension carries on with that copy rather than refusing the point.
    #[test]
    fn offset_of_a_cone_with_an_apex_row_extends() {
        use crate::nurbs::math::{CPoint, NOW};
        let k = Kernel::default();
        let rows = [
            [[0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]],
            [
                [0.5, 0.0, 0.5],
                [0.353_553_390_593_273_8, 0.353_553_390_593_273_73, 0.5],
                [3.061_616_997_868_383e-17, 0.5, 0.5],
            ],
            [
                [1.0, 0.0, 0.0],
                [
                    core::f64::consts::FRAC_1_SQRT_2,
                    0.707_106_781_186_547_5,
                    0.0,
                ],
                [6.123_233_995_736_766e-17, 1.0, 0.0],
            ],
        ];
        let net: Vec<Vec<CPoint>> = rows
            .iter()
            .map(|r| {
                r.iter()
                    .map(|p| CPoint::new(p[0], p[1], p[2], NOW))
                    .collect()
            })
            .collect();
        let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let base = Surface::from(
            BSplineSurface::from_data(2, 2, 2, 2, 5, 5, &net, &knots, &knots).unwrap(),
        );
        for d in [0.1, -0.1] {
            for (u, v) in [(1.3, -0.2), (0.5, -0.3), (1.2, 0.5), (0.5, 1.4)] {
                let mut o = OffsetSurface::new(&k, d, base.clone(), true, SS_UNKNOWN).unwrap();
                o.set_allow_extension(true);
                let p = o.evaluate_point_extending(&k, Point2::new(u, v));
                assert!(p.is_ok(), "d {d} at ({u}, {v}): {p:?}");
            }
        }
    }

    // ---- WR-160 / WR-161: corrected third-derivative terms --------------------------------

    /// The biquadratic Bezier base `B(u, v) = (u + u^2 v, v + u v^2, u v)` over
    /// `[0, 1]^2`. Its `Bu x Bv = (1 + uv) * q` with `q = (-v, -u, 1 + 3uv)`, so on the
    /// positive domain the unit normal is `q / sqrt(L)` and both `Buuv x Buv` and
    /// `Buvv x Buv` are non-zero (a torus alone cannot reach the `Cuvv` coefficient).
    fn biquadratic_base() -> Surface {
        use crate::nurbs::math::{CPoint, NOW};
        let mut net = Vec::new();
        for i in 0..3 {
            let mut row = Vec::new();
            for j in 0..3 {
                let fi = f64::from(i) / 2.0;
                let fj = f64::from(j) / 2.0;
                let x = fi + if i == 2 { fj } else { 0.0 };
                let y = fj + if j == 2 { fi } else { 0.0 };
                row.push(CPoint::new(x, y, fi * fj, NOW));
            }
            net.push(row);
        }
        let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        Surface::from(BSplineSurface::from_data(2, 2, 2, 2, 5, 5, &net, &knots, &knots).unwrap())
    }

    /// The closed-form derivatives of `B + d * (q / sqrt(L))`, derived independently of
    /// the kernel's cross-product/quotient recurrence.
    #[derive(Clone, Copy)]
    struct ClosedForm {
        s: Vec3,
        su: Vec3,
        sv: Vec3,
        suu: Vec3,
        suv: Vec3,
        svv: Vec3,
        suuu: Vec3,
        suuv: Vec3,
        suvv: Vec3,
        svvv: Vec3,
    }

    fn closed_form(u: f64, v: f64, d: f64) -> ClosedForm {
        let q = Vec3::new(-v, -u, 1.0 + 3.0 * u * v);
        let qu = Vec3::new(0.0, -1.0, 3.0 * v);
        let qv = Vec3::new(-1.0, 0.0, 3.0 * u);
        let quv = Vec3::new(0.0, 0.0, 3.0);
        let l = 1.0 + u * u + v * v + 6.0 * u * v + 9.0 * u * u * v * v;
        let lu = 2.0 * u + 6.0 * v + 18.0 * u * v * v;
        let lv = 2.0 * v + 6.0 * u + 18.0 * u * u * v;
        let luu = 2.0 + 18.0 * v * v;
        let lvv = 2.0 + 18.0 * u * u;
        let luv = 6.0 + 36.0 * u * v;
        let luuv = 36.0 * v;
        let luvv = 36.0 * u;
        let w = det::powf(l, -0.5);
        let a = -0.5 * det::powf(l, -1.5);
        let b = 0.75 * det::powf(l, -2.5);
        let c = -1.875 * det::powf(l, -3.5);
        let w_u = a * lu;
        let w_v = a * lv;
        let w_uu = b * lu * lu + a * luu;
        let w_uv = b * lu * lv + a * luv;
        let w_vv = b * lv * lv + a * lvv;
        let w_uuu = c * lu * lu * lu + 3.0 * b * lu * luu;
        let w_uuv = c * lu * lu * lv + b * (2.0 * lu * luv + lv * luu) + a * luuv;
        let w_uvv = c * lu * lv * lv + b * (lu * lvv + 2.0 * lv * luv) + a * luvv;
        let w_vvv = c * lv * lv * lv + 3.0 * b * lv * lvv;

        let n = q * w;
        let n_u = qu * w + q * w_u;
        let n_v = qv * w + q * w_v;
        let n_uu = 2.0 * (qu * w_u) + q * w_uu;
        let n_uv = quv * w + qu * w_v + qv * w_u + q * w_uv;
        let n_vv = 2.0 * (qv * w_v) + q * w_vv;
        let n_uuu = q * w_uuu + 3.0 * (qu * w_uu);
        let n_uuv = q * w_uuv + 2.0 * (qu * w_uv) + qv * w_uu + 2.0 * (quv * w_u);
        let n_uvv = q * w_uvv + qu * w_vv + 2.0 * (qv * w_uv) + 2.0 * (quv * w_v);
        let n_vvv = q * w_vvv + 3.0 * (qv * w_vv);

        let b0 = Vec3::new(u + u * u * v, v + u * v * v, u * v);
        let bu = Vec3::new(1.0 + 2.0 * u * v, v * v, v);
        let bv = Vec3::new(u * u, 1.0 + 2.0 * u * v, u);
        let buu = Vec3::new(2.0 * v, 0.0, 0.0);
        let buv = Vec3::new(2.0 * u, 2.0 * v, 1.0);
        let buvv = Vec3::new(0.0, 2.0, 0.0);
        let bvv = Vec3::new(0.0, 2.0 * u, 0.0);
        let buuv = Vec3::new(2.0, 0.0, 0.0);
        let buuu = Vec3::ZERO;
        let bvvv = Vec3::ZERO;

        ClosedForm {
            s: b0 + d * n,
            su: bu + d * n_u,
            sv: bv + d * n_v,
            suu: buu + d * n_uu,
            suv: buv + d * n_uv,
            svv: bvv + d * n_vv,
            suuu: buuu + d * n_uuu,
            suuv: buuv + d * n_uuv,
            suvv: buvv + d * n_uvv,
            svvv: bvvv + d * n_vvv,
        }
    }

    fn assert_component_close(got: Vec3, want: Vec3, tol: f64, what: &str) {
        for (axis, g, w) in [
            ("x", got.x, want.x),
            ("y", got.y, want.y),
            ("z", got.z, want.z),
        ] {
            let scale = g.abs().max(w.abs());
            assert!(
                (g - w).abs() <= tol * scale,
                "{what}.{axis}: got {g:?}, want {w:?}"
            );
        }
    }

    fn offset_evaluates(d: f64) -> (Kernel, OffsetSurface) {
        let k = Kernel::default();
        let off = OffsetSurface::new(&k, d, biquadratic_base(), true, SS_UNKNOWN).unwrap();
        (k, off)
    }

    #[test]
    fn biquadratic_base_matches_its_closed_form() {
        let k = &Kernel::default();
        let base = biquadratic_base();
        for (u, v) in [(0.25, 0.5), (0.5, 0.25)] {
            let m = base
                .evaluate(k, Point2::new(u, v), 2, 2, flags(true, false))
                .unwrap();
            let cf = closed_form(u, v, 0.0);
            assert_component_close(m[0][0], cf.s, 1e-12, "B");
            assert_component_close(m[1][0], cf.su, 1e-12, "Bu");
            assert_component_close(m[0][1], cf.sv, 1e-12, "Bv");
            assert_component_close(m[2][0], cf.suu, 1e-12, "Buu");
            assert_component_close(m[1][1], cf.suv, 1e-12, "Buv");
            assert_component_close(m[0][2], cf.svv, 1e-12, "Bvv");
        }
    }

    fn bits(p: Vec3) -> [u64; 3] {
        [p.x, p.y, p.z].map(f64::to_bits)
    }

    /// Splines on a pseudo-random net: degrees 1 to 5, polynomial and rational, inner knots
    /// single and repeated up to the degree.
    fn random_splines() -> Vec<Surface> {
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::srf_basic::Surface as NlSurface;
        let mut state = 1_u64;
        let mut random = move || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 11) as f64 / (1_u64 << 53) as f64
        };
        let knots = |degree: usize, repeat: usize| -> Vec<f64> {
            let mut k = vec![0.0; degree + 1];
            k.extend(vec![0.3; repeat]);
            k.push(0.7);
            k.extend(vec![1.0; degree + 1]);
            k
        };
        let mut made = Vec::new();
        for (p, q) in [(1, 1), (2, 1), (2, 2), (3, 1), (3, 3), (5, 3), (3, 5)] {
            for repeated in [false, true] {
                for rational in [false, true] {
                    let run = |degree: usize| if repeated { degree } else { 1 };
                    let (u, v) = (knots(p, run(p)), knots(q, run(q)));
                    let net = (0..u.len() - p - 1)
                        .map(|i| {
                            (0..v.len() - q - 1)
                                .map(|j| {
                                    let w = if rational { 0.5 + random() } else { NOW };
                                    let f = if rational { w } else { 1.0 };
                                    let x = 10.0 * i as f64 + random();
                                    let y = 10.0 * j as f64 + random();
                                    CPoint::new(x * f, y * f, 4.0 * random() * f, w)
                                })
                                .collect()
                        })
                        .collect();
                    let nl = NlSurface::new(net, p, q, u, v).unwrap();
                    made.push(Surface::from(BSplineSurface::from_nurb(nl, false)));
                }
            }
        }
        made
    }

    /// Both ends of the domain, its inner knots, inside the spans and past the domain.
    const RANDOM_SPLINE_PARAMS: [f64; 8] = [-0.2, 0.0, 0.11, 0.3, 0.52, 0.7, 1.0, 1.3];

    /// The derivatives an offset reads of its base, held in place, against the general
    /// evaluation, which full third derivatives still go through.
    #[test]
    fn base_rows_are_the_general_evaluations_bit_for_bit() {
        let k = &Kernel::default();
        for s in random_splines() {
            let SurfaceKind::BSpline(b) = s.kind() else {
                panic!("not a B-spline");
            };
            let net = b.gw_nurb().unwrap();
            for u in RANDOM_SPLINE_PARAMS {
                for v in RANDOM_SPLINE_PARAMS {
                    for sides in [[Side::Left, Side::Right], [Side::Right, Side::Left]] {
                        let (on_u, on_v) = (u.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
                        let want = net
                            .derivs(on_u, on_v, sides[0], sides[1], false, 3, 3)
                            .unwrap();
                        let uv = Point2::new(u, v);
                        for order in 1..=3 {
                            let got = simple_upper(k, &s, uv, order, sides).unwrap();
                            for (i, row) in got.iter().enumerate() {
                                for (j, value) in row.iter().enumerate() {
                                    let want = if i + j <= order {
                                        want[i][j]
                                    } else {
                                        Vec3::ZERO
                                    };
                                    assert_eq!(
                                        bits(*value),
                                        bits(want),
                                        "degrees {:?} at ({u}, {v}), order {order}, [{i}][{j}]",
                                        net.degrees()
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// An offset's derivatives without its arrays are those with them, on random splines, a
    /// plane and a base with a pole.
    #[test]
    fn an_offsets_upper_half_in_place_is_its_evaluation_bit_for_bit() {
        let k = &Kernel::default();
        let mut offsets: Vec<OffsetSurface> = random_splines()
            .into_iter()
            .map(|s| OffsetSurface::new(k, 0.4, s, false, SS_UNKNOWN).unwrap())
            .collect();
        offsets.push(offset(2.0));
        offsets.push(dome_13610());
        for off in &offsets {
            for u in RANDOM_SPLINE_PARAMS {
                for v in RANDOM_SPLINE_PARAMS {
                    let uv = Point2::new(u, v);
                    for non_zero in [false, true] {
                        let f = flags(non_zero, true);
                        for order in 0..=MAX_DERIVS {
                            let want = off.evaluate(k, uv, order, order, f);
                            let mut got = [[Vec3::UNDEF; 4]; 4];
                            let status = off.evaluate_upper_into(k, uv, order, f, &mut got);
                            let want = match want {
                                Ok(want) => want,
                                Err(e) => {
                                    assert_eq!(status.err(), Some(e));
                                    continue;
                                }
                            };
                            status.unwrap();
                            for (i, row) in got.iter().enumerate() {
                                for (j, value) in row.iter().enumerate() {
                                    let want = if i + j <= order {
                                        want[i][j]
                                    } else {
                                        Vec3::ZERO
                                    };
                                    assert_eq!(bits(*value), bits(want), "({u}, {v}) [{i}][{j}]");
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// The same through [`Surface`], as the rail trace and the curve solves read an offset.
    #[test]
    fn a_surfaces_offset_in_place_is_its_evaluation_bit_for_bit() {
        let k = &Kernel::default();
        let same = |s: &Surface, uv: Point2| {
            for non_zero in [false, true] {
                let f = flags(non_zero, true);
                for order in 0..=MAX_DERIVS {
                    let want = s.evaluate(k, uv, order, order, f);
                    let mut got = [[Vec3::UNDEF; 4]; 4];
                    let status = s.evaluate_upper_into(k, uv, order, f, &mut got);
                    let mut second = [[Vec3::UNDEF; 3]; 3];
                    let second_status = (order == 2).then(|| {
                        s.second_partials_fast_into(
                            k,
                            uv,
                            f.u_side,
                            f.v_side,
                            non_zero,
                            &mut second,
                        )
                    });
                    let want = match want {
                        Ok(want) => want,
                        Err(e) => {
                            if let Some(second_status) = second_status {
                                assert_eq!(second_status, Err(e.clone()));
                            }
                            assert_eq!(status, Err(e));
                            continue;
                        }
                    };
                    assert_eq!(status, Ok(true));
                    for (i, row) in want.iter().enumerate() {
                        for (j, want) in row.iter().enumerate().take(order + 1 - i) {
                            assert_eq!(bits(got[i][j]), bits(*want), "{uv:?} [{i}][{j}]");
                            if let Some(status) = &second_status {
                                assert_eq!(*status, Ok(true));
                                assert_eq!(bits(second[i][j]), bits(*want), "{uv:?} [{i}][{j}]");
                            }
                        }
                    }
                }
            }
            assert_eq!(
                s.first_partials_fast(k, uv, Side::Left, Side::Left),
                Ok(None)
            );
        };
        let mut offsets: Vec<OffsetSurface> = random_splines()
            .into_iter()
            .map(|s| OffsetSurface::new(k, 0.4, s, false, SS_UNKNOWN).unwrap())
            .collect();
        offsets.push(offset(2.0));
        offsets.push(dome_13610());
        for s in offsets.into_iter().map(Surface::from) {
            for u in RANDOM_SPLINE_PARAMS {
                for v in RANDOM_SPLINE_PARAMS {
                    same(&s, Point2::new(u, v));
                }
            }
        }

        // a point that needs a new extension is left to the evaluation, which makes it; from
        // then on it is read in place
        let extending = Surface::from(wr_164_offset(k, 0.25));
        let past = Point2::new(1.4, 0.5);
        let mut d = [[Vec3::ZERO; 4]; 4];
        assert_eq!(
            extending.evaluate_upper_into(k, past, 2, flags(true, true), &mut d),
            Ok(false)
        );
        let SurfaceKind::OffsetSurface(off) = extending.kind() else {
            panic!("not an offset");
        };
        assert!(off.with_extended_base_surface(|e| e.is_none()));
        extending
            .evaluate(k, past, 2, 2, flags(true, true))
            .unwrap();
        same(&extending, past);
    }

    #[test]
    fn offset_third_derivatives_match_closed_form_by_default() {
        // The public bound permits total order 3: equal highest orders with
        // `only_upper_half = true` fill the i + j <= 3 entries of the 4x4 matrix.
        // A full rectangular (3, 3) request exceeds MAX_DERIVS and is not this test.
        for d in [0.125, -0.125] {
            for (u, v) in [(0.25, 0.5), (0.5, 0.25)] {
                let (k, off) = offset_evaluates(d);
                let m = off
                    .evaluate(&k, Point2::new(u, v), 3, 3, flags(true, true))
                    .unwrap();
                let cf = closed_form(u, v, d);
                assert_component_close(m[0][0], cf.s, 1e-10, "S");
                assert_component_close(m[1][0], cf.su, 1e-10, "Su");
                assert_component_close(m[0][1], cf.sv, 1e-10, "Sv");
                assert_component_close(m[2][0], cf.suu, 1e-10, "Suu");
                assert_component_close(m[1][1], cf.suv, 1e-10, "Suv");
                assert_component_close(m[0][2], cf.svv, 1e-10, "Svv");
                assert_component_close(m[3][0], cf.suuu, 1e-10, "Suuu");
                assert_component_close(m[2][1], cf.suuv, 1e-10, "Suuv");
                assert_component_close(m[1][2], cf.suvv, 1e-10, "Suvv");
                assert_component_close(m[0][3], cf.svvv, 1e-10, "Svvv");
            }
        }
    }

    #[test]
    fn offset_unchanged_partials_default_bits() {
        // Sampled pre-fix bits, not a universal bit-identity proof.
        let expected: [[[u64; 3]; 7]; 4] = [
            [
                [
                    4597784033420957231,
                    4603052133372172998,
                    4597843606503600894,
                ],
                [
                    4608507369001728780,
                    4595937248662427790,
                    4602721857074240154,
                ],
                [
                    4575355825046357480,
                    4608374220493674685,
                    4597551169972174395,
                ],
                [
                    4606488318174322130,
                    4594149428474944805,
                    13811210086974777617,
                ],
                [
                    4603548734204850756,
                    4607464454410458233,
                    4607524890612695553,
                ],
                [
                    4590854552892320701,
                    4602398157112256935,
                    13790382657961158572,
                ],
                [
                    4594342907449483204,
                    13824079142491288122,
                    4599049961336867727,
                ],
            ],
            [
                [
                    4603052133372172998,
                    4597784033420957231,
                    4597843606503600894,
                ],
                [
                    4608374220493674685,
                    4575355825046357480,
                    4597551169972174395,
                ],
                [
                    4595937248662427790,
                    4608507369001728780,
                    4602721857074240154,
                ],
                [
                    4602398157112256935,
                    4590854552892320701,
                    13790382657961158572,
                ],
                [
                    4607464454410458233,
                    4603548734204850756,
                    4607524890612695553,
                ],
                [
                    4594149428474944805,
                    4606488318174322130,
                    13811210086974777617,
                ],
                [
                    4578434541086050647,
                    13818365831681546033,
                    4589762622815018533,
                ],
            ],
            [
                [
                    4599496712514278632,
                    4603431404879963450,
                    4576459430447861784,
                ],
                [
                    4608109268411991284,
                    4599294204986700729,
                    4602592743369460427,
                ],
                [
                    4593127507237113762,
                    4608242416920045379,
                    4598487244331827426,
                ],
                [
                    4607529469112865047,
                    13817521465329720613,
                    4587838050120001809,
                ],
                [
                    4600938989108239225,
                    4606618347579135758,
                    4606497475174661117,
                ],
                [
                    13814226589747096509,
                    4602819150202841901,
                    4567010621106382764,
                ],
                [
                    13817714944304259012,
                    4600707105636512314,
                    13822421998191643535,
                ],
            ],
            [
                [
                    4603431404879963450,
                    4599496712514278632,
                    4576459430447861784,
                ],
                [
                    4608242416920045379,
                    4593127507237113762,
                    4598487244331827426,
                ],
                [
                    4599294204986700729,
                    4608109268411991284,
                    4602592743369460427,
                ],
                [
                    4602819150202841901,
                    13814226589747096509,
                    4567010621106382764,
                ],
                [
                    4606618347579135758,
                    4600938989108239224,
                    4606497475174661117,
                ],
                [
                    13817521465329720613,
                    4607529469112865047,
                    4587838050120001809,
                ],
                [
                    13801806577940826455,
                    4594993794826770225,
                    13813134659669794341,
                ],
            ],
        ];
        let mut sample = 0;
        for d in [0.125, -0.125] {
            for (u, v) in [(0.25, 0.5), (0.5, 0.25)] {
                let (k, off) = offset_evaluates(d);
                let m = off
                    .evaluate(&k, Point2::new(u, v), 3, 3, flags(true, true))
                    .unwrap();
                for (n, (i, j)) in [(0, 0), (1, 0), (0, 1), (2, 0), (1, 1), (0, 2), (3, 0)]
                    .into_iter()
                    .enumerate()
                {
                    let p = m[i][j];
                    assert_eq!(
                        [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()],
                        expected[sample][n],
                        "sample {sample}, D[{i}][{j}]"
                    );
                }
                sample += 1;
            }
        }
    }

    /// The B-spline base of the `extension_sequence` fixture (WR-164): degree 3 x 3,
    /// a 5 x 5 net of non-rational (`NOW`) control points and knots
    /// `[0,0,0,0,.5,1,1,1,1]`, built through the public `from_data`.
    fn wr_164_base() -> Surface {
        use crate::nurbs::math::{CPoint, NOW};
        let net = vec![
            vec![
                CPoint::new(0.0, 0.0, 0.11682550269259515, NOW),
                CPoint::new(0.0, 0.375, 0.10643255794977993, NOW),
                CPoint::new(0.0, 0.75, 0.0771028627866534, NOW),
                CPoint::new(0.0, 1.125, 0.034054830890782935, NOW),
                CPoint::new(0.0, 1.5, -0.015052322815247873, NOW),
            ],
            vec![
                CPoint::new(0.5, 0.0, 0.23958622895964427, NOW),
                CPoint::new(0.5, 0.375, 0.21827233446462932, NOW),
                CPoint::new(0.5, 0.75, 0.15812287309950565, NOW),
                CPoint::new(0.5, 1.125, 0.06983978945462085, NOW),
                CPoint::new(0.5, 1.5, -0.030869366510477145, NOW),
            ],
            vec![
                CPoint::new(1.0, 0.0, 0.29781389731127655, NOW),
                CPoint::new(1.0, 0.375, 0.2713199956625681, NOW),
                CPoint::new(1.0, 0.75, 0.19655215283576333, NOW),
                CPoint::new(1.0, 1.125, 0.08681325289519475, NOW),
                CPoint::new(1.0, 1.5, -0.03837168099325073, NOW),
            ],
            vec![
                CPoint::new(1.5, 0.0, 0.2758247620233231, NOW),
                CPoint::new(1.5, 0.375, 0.2512870417110762, NOW),
                CPoint::new(1.5, 0.75, 0.18203969415312937, NOW),
                CPoint::new(1.5, 1.125, 0.08040338290613742, NOW),
                CPoint::new(1.5, 1.5, -0.035538501977078495, NOW),
            ],
            vec![
                CPoint::new(2.0, 0.0, 0.17954164323118696, NOW),
                CPoint::new(2.0, 0.375, 0.16356939116182573, NOW),
                CPoint::new(2.0, 0.75, 0.11849445851707789, NOW),
                CPoint::new(2.0, 1.125, 0.05233669153712017, NOW),
                CPoint::new(2.0, 1.5, -0.023132952227109788, NOW),
            ],
        ];
        let knots = [0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
        Surface::from(BSplineSurface::from_data(4, 4, 3, 3, 8, 8, &net, &knots, &knots).unwrap())
    }

    fn wr_164_offset(k: &Kernel, d: f64) -> OffsetSurface {
        let mut o =
            OffsetSurface::new(k, d, wr_164_base(), true, crate::geom::extent2d::SS_NONE).unwrap();
        o.set_allow_extension(true);
        o
    }

    /// The fixture's public out-of-domain point evaluations; they make the B-spline
    /// extension upstream stores in `m_pExtendedSurface` (no private injection).
    fn wr_164_extend(o: &OffsetSurface, k: &Kernel) {
        for uv in [
            Point2::new(1.4, 0.5),
            Point2::new(2.6, 0.5),
            Point2::new(1.2, 0.3),
        ] {
            o.evaluate_point(k, uv).unwrap();
        }
        assert!(
            o.with_extended_base_surface(|e| e.is_some()),
            "the public evaluations made an extension"
        );
    }

    /// Pure relative 1e-9 agreement (no absolute floor; two exact zeros agree).
    fn same_point(a: Point3, b: Point3) -> bool {
        [(a.x, b.x), (a.y, b.y), (a.z, b.z)]
            .iter()
            .all(|(x, y)| (x - y).abs() <= 1e-9 * x.abs().max(y.abs()))
    }

    fn assert_same_point(a: Point3, b: Point3, ctx: &str) {
        assert!(same_point(a, b), "{ctx}: {a:?} vs {b:?}");
    }

    /// WR-164: with a stored extension, upstream's `SwapUV` negates the distance for the
    /// extension and again for the base, leaving the distance and putting the offset on
    /// the other side. The base's swap keeps the extension's one negation, so
    /// `Offset(uv)` after the swap is the pre-swap `Offset(vu)`, and a second swap
    /// restores the distance and the evaluations. Measured here: the distance, the
    /// stored extension's presence and public point evaluations at asymmetric
    /// inside-domain parameters, for both signs of the distance.
    #[test]
    fn wr_164_swap_uv_with_an_extension_negates_once() {
        const POINTS: [Point2; 3] = [
            Point2::new(0.2, 0.7),
            Point2::new(0.8, 0.15),
            Point2::new(0.35, 0.55),
        ];
        let before_and_swapped = |off: &OffsetSurface, k: &Kernel| {
            let before: Vec<Point3> = POINTS
                .iter()
                .map(|&uv| off.evaluate_point(k, uv).unwrap())
                .collect();
            let swapped: Vec<Point3> = POINTS
                .iter()
                .map(|&uv| off.evaluate_point(k, Point2::new(uv.y, uv.x)).unwrap())
                .collect();
            (before, swapped)
        };

        for d in [0.4, -0.3] {
            // One negation: the swapped offset is the pre-swap one with its parameters
            // exchanged, and a second swap restores both.
            let k = Kernel::default();
            let mut off = wr_164_offset(&k, d);
            wr_164_extend(&off, &k);
            let (before, before_swapped) = before_and_swapped(&off, &k);
            off.swap_uv(&k).unwrap();
            assert_eq!(off.offset_distance(), -d, "d {d} is negated once");
            assert!(off.extended_base_surface().is_some());
            for (i, &uv) in POINTS.iter().enumerate() {
                assert_same_point(
                    off.evaluate_point(&k, uv).unwrap(),
                    before_swapped[i],
                    "the swap maps uv to vu",
                );
            }
            off.swap_uv(&k).unwrap();
            assert_eq!(off.offset_distance(), d, "double swap restores d {d}");
            for (i, &uv) in POINTS.iter().enumerate() {
                assert_same_point(
                    off.evaluate_point(&k, uv).unwrap(),
                    before[i],
                    "double swap restores the evaluations",
                );
            }
        }
    }

    /// WR-164 control: an owned offset with no extension negates once, as upstream.
    #[test]
    fn wr_164_swap_uv_without_an_extension_negates_once() {
        let k = Kernel::default();
        let mut off = wr_164_offset(&k, 0.4);
        assert!(off.extended_base_surface().is_none());
        off.swap_uv(&k).unwrap();
        assert_eq!(off.offset_distance(), -0.4);
        assert!(off.extended_base_surface().is_none());
    }

    /// WR-164 partial state: a non-owned offset still swaps (and negates for) its
    /// extension before refusing the base with `SM_ERR`; the fix does not hide that
    /// error or the one negation already made. Measured: the error's operation, the
    /// distance and the stored extension, not the whole edit.
    #[test]
    fn wr_164_swap_uv_non_owned_keeps_the_extension_negation_and_error() {
        let k = Kernel::default();
        let mut off = OffsetSurface::new(&k, 0.4, wr_164_base(), false, SS_UNKNOWN).unwrap();
        off.set_allow_extension(true);
        wr_164_extend(&off, &k);
        let err = off.swap_uv(&k).unwrap_err();
        assert_eq!(err.operation(), OP_EDIT);
        assert_eq!(err.upstream_status(), Some(crate::error::SM_ERR));
        assert_eq!(
            err.surface_failure(),
            Some(&SurfaceFailure::BaseSurfaceNotOwned)
        );
        assert_eq!(off.offset_distance(), -0.4);
        assert!(off.extended_base_surface().is_some());
    }

    /// WR-164 failure precedence: the extension is swapped and negated, then the base's
    /// edit notification fails before the base is swapped, so the second negation does
    /// not run. Measured: the notification order, the propagated error operation, the
    /// distance, the stored extension and an unchanged base point.
    #[test]
    fn wr_164_swap_uv_failed_base_edit_keeps_the_extension_negation() {
        use crate::geom::object::NotifyOperation;
        let k = Kernel::default();
        let mut off = wr_164_offset(&k, 0.4);
        wr_164_extend(&off, &k);
        let base_point = off
            .base_surface()
            .evaluate_point(&k, Point2::new(0.3, 0.7))
            .unwrap();
        let mut events = Vec::new();
        let err = off
            .swap_uv_notifying(&k, &mut |_, _, op| {
                events.push(op);
                if events.len() == 3 {
                    return Err(SolidError::sm_err("test::wr164::notify"));
                }
                Ok(())
            })
            .unwrap_err();
        assert_eq!(err.operation(), "test::wr164::notify");
        assert_eq!(err, SolidError::sm_err("test::wr164::notify"));
        assert_eq!(
            events,
            [
                NotifyOperation::PreEdit,
                NotifyOperation::PostEdit,
                NotifyOperation::PreEdit
            ]
        );
        assert_eq!(off.offset_distance(), -0.4);
        assert!(off.extended_base_surface().is_some());
        let base_after = off
            .base_surface()
            .evaluate_point(&k, Point2::new(0.3, 0.7))
            .unwrap();
        assert_same_point(base_after, base_point, "the base was not swapped");
    }

    /// The farthest an offset (4) of a half cylinder (r 5, its axis the z axis) evaluated
    /// from 0.07 to 3 domains of turn past both ends of its arc lies from 9 off its axis
    /// (WR-633, the fork's tangency-labs/smlib@de0a6b8).
    fn as_itself_off_circle() -> f64 {
        use crate::surface::cone::Cone;
        let k = Kernel::default();
        let mut half = Cone::new_cylinder_bounded(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            5.0,
            0.0,
            180.0,
            10.0,
            false,
            false,
            false,
        );
        half.make_nurb(&k).unwrap();
        let half = Surface::from(half);
        let d = half.natural_uv_domain_with_nurb(&k).unwrap();
        let len = d.max().x - d.min().x;
        let v = 0.5 * (d.min().y + d.max().y);
        let mut worst: f64 = 0.0;
        for f in [0.07, 0.25, 0.5, 1.0, 2.0, 3.0] {
            let mut o =
                OffsetSurface::new(&k, 4.0, half.clone(), true, crate::geom::extent2d::SS_NONE)
                    .unwrap();
            o.set_allow_extension(true);
            for u in [d.max().x + f * len, d.min().x - f * len] {
                let p = o.evaluate_point_extending(&k, Point2::new(u, v)).unwrap();
                let r = (p.x * p.x + p.y * p.y).sqrt();
                worst = worst.max((r - 9.0).abs());
            }
        }
        worst
    }

    #[test]
    fn wr633_offset_of_a_cylinder_continues_as_itself_past_its_domain() {
        let fixed = as_itself_off_circle();
        assert!(
            fixed < 1e-9,
            "the continuation leaves the circle by {fixed}"
        );
    }

    /// A partial cylinder (r 5, its axis the z axis, from 0 degrees to `end_deg`), its NURB
    /// made, and an offset 4 of it that may extend.
    fn wr650_offset(end_deg: f64) -> (Kernel, Surface, OffsetSurface) {
        use crate::surface::cone::Cone;
        let k = Kernel::default();
        let mut arc = Cone::new_cylinder_bounded(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            5.0,
            0.0,
            end_deg,
            10.0,
            false,
            false,
            false,
        );
        arc.make_nurb(&k).unwrap();
        let arc = Surface::from(arc);
        let mut o =
            OffsetSurface::new(&k, 4.0, arc.clone(), true, crate::geom::extent2d::SS_NONE).unwrap();
        o.set_allow_extension(true);
        (k, arc, o)
    }

    /// The angle of `p` about the z axis, in degrees.
    fn wr650_deg(p: Point3) -> f64 {
        det::atan2(p.y, p.x).to_degrees()
    }

    /// The half cylinder r 5 offset 4 of the fork's tangency-labs/smlib@93db777 (WR-650):
    /// its extension keeps the base's spans and joins quarter-turn spans of half a domain
    /// each, so half a domain past its end lies at 270 degrees and a domain past it at 360;
    /// inside its arc the points are the same before and after it is extended.
    fn wr650_half_cylinder() -> (f64, f64, f64) {
        let (k, arc, mut o) = wr650_offset(180.0);
        let d = arc.natural_uv_domain_with_nurb(&k).unwrap();
        let len = d.max().x - d.min().x;
        let v = 0.5 * (d.min().y + d.max().y);
        let inside: Vec<Point2> = [0.0, 0.1, 0.37, 0.5, 0.81, 1.0]
            .iter()
            .map(|f| Point2::new(d.min().x + f * len, v))
            .collect();
        let before: Vec<Point3> = inside
            .iter()
            .map(|&uv| o.evaluate_point_extending(&k, uv).unwrap())
            .collect();
        let half = o
            .evaluate_point_extending(&k, Point2::new(d.max().x + 0.5 * len, v))
            .unwrap();
        let whole = o
            .evaluate_point_extending(&k, Point2::new(d.max().x + len, v))
            .unwrap();
        let mut moved: f64 = 0.0;
        for (uv, b) in inside.iter().zip(&before) {
            moved = moved.max((o.evaluate_point_extending(&k, *uv).unwrap() - *b).length());
        }
        // 270 deg is -90 from atan2; 360 deg is 0
        (
            (wr650_deg(half) + 90.0).abs(),
            wr650_deg(whole).abs(),
            moved,
        )
    }

    #[test]
    fn wr650_half_cylinder_extension_continues_in_quarter_turns() {
        let (half, whole, moved) = wr650_half_cylinder();
        assert!(
            half < 1e-9,
            "half a domain past the end is {half} deg off 270"
        );
        assert!(whole < 1e-9, "a domain past the end is {whole} deg off 360");
        assert!(
            moved < 1e-12,
            "inside the arc the extension moved a point {moved}"
        );
    }

    /// The 294 deg partial cylinder r 5 offset 4 of the fork's tangency-labs/smlib@b298cc2
    /// (WR-650), evaluated from 4.5 to 900 degrees (of the base's parameter per degree)
    /// past either end: the farthest off radius 9 and off the same point a turn back, the
    /// extension's reach round the axis less the turn's, the farthest the closure (the
    /// extension's ends) lies from -33 degrees, and the farthest a point inside the arc
    /// moved once extended.
    fn wr650_partial_cylinder() -> [f64; 5] {
        let (k, arc, mut o) = wr650_offset(294.0);
        let d = arc.natural_uv_domain_with_nurb(&k).unwrap();
        let len = d.max().x - d.min().x;
        let per_deg = len / 294.0;
        let turn = 360.0 * per_deg;
        let v = 0.5 * (d.min().y + d.max().y);
        let inside: Vec<Point2> = [0.0, 0.2, 0.5, 0.77, 1.0]
            .iter()
            .map(|f| Point2::new(d.min().x + f * len, v))
            .collect();
        let before: Vec<Point3> = inside
            .iter()
            .map(|&uv| o.evaluate_point_extending(&k, uv).unwrap())
            .collect();
        let (mut off_radius, mut off_turn): (f64, f64) = (0.0, 0.0);
        for deg in [4.5, 18.0, 45.0, 100.0, 300.0, 500.0, 900.0] {
            for (u, back) in [
                (d.max().x + deg * per_deg, -turn),
                (d.min().x - deg * per_deg, turn),
            ] {
                let p = o.evaluate_point_extending(&k, Point2::new(u, v)).unwrap();
                let q = o
                    .evaluate_point_extending(&k, Point2::new(u + back, v))
                    .unwrap();
                off_radius = off_radius.max(((p.x * p.x + p.y * p.y).sqrt() - 9.0).abs());
                off_turn = off_turn.max((p - q).length());
            }
        }
        let e = o.extended_base_surface().unwrap();
        let ed = e.natural_uv_domain_with_nurb(&k).unwrap();
        let reach = ((ed.max().x - ed.min().x) - turn).abs();
        let mut closure: f64 = 0.0;
        for u in [ed.min().x, ed.max().x] {
            let p = o.evaluate_point_extending(&k, Point2::new(u, v)).unwrap();
            closure = closure.max((wr650_deg(p) + 33.0).abs());
        }
        let mut moved: f64 = 0.0;
        for (uv, b) in inside.iter().zip(&before) {
            moved = moved.max((o.evaluate_point_extending(&k, *uv).unwrap() - *b).length());
        }
        [off_radius, off_turn, reach / turn, closure, moved]
    }

    #[test]
    fn wr650_partial_cylinder_extension_closes_its_turn() {
        let [off_radius, off_turn, reach, closure, moved] = wr650_partial_cylinder();
        assert!(off_radius < 1e-9, "{off_radius} off radius 9");
        assert!(off_turn < 1e-9, "{off_turn} off the point a turn back");
        assert!(
            reach < 1e-12,
            "the extension reaches {reach} turns past one turn"
        );
        assert!(closure < 1e-9, "the closure lies {closure} deg off -33");
        assert!(
            moved < 1e-12,
            "inside the arc the extension moved a point {moved}"
        );
    }

    /// The farthest an offset `d` of `base` evaluated 0.3 and 0.6 domains past each side
    /// (and past both sides at once) lies off the surface `off` measures (WR-650: a
    /// sphere's or torus's generator continues as a circle).
    fn wr650_off_surface(base: Surface, d: f64, off: impl Fn(Point3) -> f64) -> f64 {
        let k = Kernel::default();
        let dom = base.natural_uv_domain_with_nurb(&k).unwrap();
        let (lo, hi, size) = (dom.min(), dom.max(), dom.size());
        let mut o = OffsetSurface::new(&k, d, base, true, crate::geom::extent2d::SS_NONE).unwrap();
        o.set_allow_extension(true);
        let mid = dom.mid();
        let mut worst: f64 = 0.0;
        for f in [0.3, 0.6] {
            let (du, dv) = (f * size.x, f * size.y);
            for uv in [
                Point2::new(hi.x + du, mid.y),
                Point2::new(lo.x - du, mid.y),
                Point2::new(mid.x, hi.y + dv),
                Point2::new(mid.x, lo.y - dv),
                Point2::new(hi.x + du, hi.y + dv),
                Point2::new(lo.x - du, lo.y - dv),
            ] {
                let p = o.evaluate_point_extending(&k, uv).unwrap();
                assert!(off(p).is_finite(), "{p:?} at {uv:?}");
                worst = worst.max(off(p).abs());
            }
        }
        worst
    }

    #[test]
    fn wr650_sphere_and_torus_generators_continue_as_circles() {
        use crate::surface::sphere::{Sphere, SphereOptions};
        use crate::surface::torus::{Torus, TorusOptions};
        let k = Kernel::default();
        let torus = Torus::new(
            &k,
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Extent2d::from_bounds(0.0, -60.0, 200.0, 60.0),
            10.0,
            3.0,
            TorusOptions::default(),
        )
        .unwrap();
        let off = wr650_off_surface(Surface::from(torus), 1.0, |p| {
            let r = (p.x * p.x + p.y * p.y).sqrt() - 10.0;
            (r * r + p.z * p.z).sqrt() - 4.0
        });
        assert!(
            off < 1e-9,
            "the torus's extension is {off} off the tube r 4"
        );
        let sphere = Sphere::new(
            &k,
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Extent2d::from_bounds(0.0, -30.0, 120.0, 40.0),
            5.0,
            SphereOptions::default(),
        )
        .unwrap();
        let off = wr650_off_surface(Surface::from(sphere), 2.0, |p| p.length() - 7.0);
        assert!(off < 1e-9, "the sphere's extension is {off} off radius 7");
    }

    /// A plain surface of revolution (not a torus) of a semicircle r 2 about (10, 0, 0) in
    /// the x/z plane, two rational quadratic quarter arcs, revolved a quarter turn about z:
    /// the concave round of a circular edge SMLib builds is such a surface.
    fn revolved_semicircle() -> Surface {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::CPoint;
        use crate::surface::surf_of_revolution::SurfOfRevolution;
        let k = Kernel::default();
        let h = core::f64::consts::FRAC_1_SQRT_2;
        let cp = |x: f64, z: f64, w: f64| CPoint::new(x * w, 0.0, z * w, w);
        let pts = vec![
            cp(10.0, -2.0, 1.0),
            cp(12.0, -2.0, h),
            cp(12.0, 0.0, 1.0),
            cp(12.0, 2.0, h),
            cp(10.0, 2.0, 1.0),
        ];
        let arc = NlCurve::new(pts, 2, vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0]).unwrap();
        let gen = Curve::from(BSplineCurve::from_nurb(arc, 3, false));
        let d = Extent2d::from_bounds(0.0, 0.0, 90.0, 1.0);
        let mut rev =
            SurfOfRevolution::new(&k, gen, Vec3::ZERO, Vec3::X, Vec3::Y, d, false).unwrap();
        rev.make_nurb(&k).unwrap();
        Surface::from(rev)
    }

    /// #21288 (review): a horn torus's tube only touches its axis, so its offset's
    /// extension does not stop there (a stop is where the generator circle crosses the
    /// axis); the offset 1 of the torus R 4 r 4 past it is its point 1 out along the
    /// tube's radius, as for a tube a hair clear of the axis.
    #[test]
    fn horn_torus_offset_extension_carries_on_past_its_touch() {
        use crate::surface::torus::{Torus, TorusOptions};
        let k = Kernel::default();
        let torus = Torus::new(
            &k,
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Extent2d::from_bounds(0.0, -60.0, 200.0, 60.0),
            4.0,
            4.0,
            TorusOptions::default(),
        )
        .unwrap();
        let base = Surface::from(torus);
        let dom = base.natural_uv_domain_with_nurb(&k).unwrap();
        for f in [0.3, 0.6, 0.8, 1.0, 1.5] {
            let mut o =
                OffsetSurface::new(&k, 1.0, base.clone(), true, crate::geom::extent2d::SS_NONE)
                    .unwrap();
            o.set_allow_extension(true);
            let uv = Point2::new(dom.mid().x, dom.max().y + f * dom.size().y);
            let p = o.evaluate_point_extending(&k, uv).unwrap();
            // the base point on its tube, and the offset 1 along the tube's outward
            // radius there (past the axis, near the touch)
            let q = o
                .extended_base_surface()
                .unwrap()
                .evaluate_point(&k, uv)
                .unwrap();
            let m = Vec3::new(q.x, q.y, 0.0);
            let radius = q - (Point3::new(0.0, 0.0, 0.0) + m * (4.0 / m.length()));
            assert!(
                (radius.length() - 4.0).abs() < 1e-9 * 4.0,
                "f {f}: {q:?} off the tube"
            );
            let want = q + radius * (1.0 / radius.length());
            assert!(p.distance(want) < 1e-9 * 5.0, "f {f}: {p:?}, not {want:?}");
            let ed = o
                .extended_base_surface()
                .unwrap()
                .natural_uv_domain_with_nurb(&k)
                .unwrap();
            assert!(
                ed.max().y >= uv.y,
                "f {f}: the extension stops at {} short of {}",
                ed.max().y,
                uv.y
            );
        }
    }

    /// #21288 (review): the offset 2 of the sphere r 5 between latitudes -30 and 40 is the
    /// sphere r 7 however far past its generator's ends it is evaluated. Its extension
    /// stops at the poles (and the points past them are taken at the pole): carried on
    /// through a pole the generator circle comes back down the far meridian, the surface's
    /// normal reversed, and the offset there lay inside at r 3 (0.9 domains and more past
    /// latitude 40, the pole 50 deg on).
    #[test]
    fn sphere_offset_extension_stops_at_its_poles() {
        use crate::surface::sphere::{Sphere, SphereOptions};
        let k = Kernel::default();
        let sphere = Sphere::new(
            &k,
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Extent2d::from_bounds(0.0, -30.0, 120.0, 40.0),
            5.0,
            SphereOptions::default(),
        )
        .unwrap();
        let base = Surface::from(sphere);
        let dom = base.natural_uv_domain_with_nurb(&k).unwrap();
        for high in [false, true] {
            for f in [0.3, 0.6, 0.9, 1.0, 1.2, 1.5, 4.0] {
                let mut o =
                    OffsetSurface::new(&k, 2.0, base.clone(), true, crate::geom::extent2d::SS_NONE)
                        .unwrap();
                o.set_allow_extension(true);
                let v = if high {
                    dom.max().y + f * dom.size().y
                } else {
                    dom.min().y - f * dom.size().y
                };
                let p = o
                    .evaluate_point_extending(&k, Point2::new(dom.mid().x, v))
                    .unwrap();
                assert!(
                    (p.length() - 7.0).abs() < 1e-9 * 7.0,
                    "high {high} f {f}: the offset point {p:?} lies at r {}",
                    p.length()
                );
                // and its normal points out of the sphere, there and just short of it
                let out = p * (1.0 / p.length());
                for side in [Side::Left, Side::Right] {
                    let n = o
                        .evaluate_normal_extending(&k, Point2::new(dom.mid().x, v), side, side)
                        .unwrap();
                    assert!(
                        (n - out).length() < 1e-9,
                        "high {high} f {f} {side:?}: the normal {n:?} at {p:?}"
                    );
                }
                // the extension ends at the pole: its end is on the axis, r 5
                let ext = o.extended_base_surface().unwrap();
                let ed = ext.natural_uv_domain_with_nurb(&k).unwrap();
                let end = if high { ed.max().y } else { ed.min().y };
                let q = ext
                    .evaluate_point(&k, Point2::new(dom.mid().x, end))
                    .unwrap();
                if f >= 0.9 {
                    let pole = if high { 5.0 } else { -5.0 };
                    assert!(
                        q.distance(Point3::new(0.0, 0.0, pole)) < 1e-9 * 5.0,
                        "high {high} f {f}: the extension ends at {q:?}, not the pole"
                    );
                    let inward = if high { -1.0 } else { 1.0 };
                    for dv in [0.0, 1e-9, 1e-6] {
                        let uv = Point2::new(dom.mid().x, end + inward * dv);
                        let n = o.evaluate_normal(&k, uv, Side::Left, Side::Left).unwrap();
                        let p = o.evaluate_point(&k, uv).unwrap();
                        assert!(
                            (n - p * (1.0 / p.length())).length() < 1e-6,
                            "high {high} f {f} dv {dv}: the normal {n:?} at {p:?}"
                        );
                    }
                }
            }
        }
    }

    /// #21288 (review): an 80 deg partial cylinder evaluated 180 deg on closes its turn
    /// exactly (360 deg, the turn's closure), the point on its offset. Its
    /// spans (70 deg, two closing either side) reach 2 below and 3 above for the asked
    /// -80 to 240 deg, which is short of a turn: decided on the asked interval the
    /// extension did not close and covered -140 to 290 deg, 430 deg, part of it twice.
    #[test]
    fn partial_turn_closes_on_the_spans_it_takes() {
        let (k, arc, mut o) = wr650_offset(80.0);
        let d = arc.natural_uv_domain_with_nurb(&k).unwrap();
        let per_deg = (d.max().x - d.min().x) / 80.0;
        let v = 0.5 * (d.min().y + d.max().y);
        let p = o
            .evaluate_point_extending(&k, Point2::new(d.min().x + 180.0 * per_deg, v))
            .unwrap();
        let ed = o
            .extended_base_surface()
            .unwrap()
            .natural_uv_domain_with_nurb(&k)
            .unwrap();
        let width = (ed.max().x - ed.min().x) / per_deg;
        assert!(
            (width - 360.0).abs() < 1e-9 * 360.0,
            "the extension is {width} deg wide"
        );
        let lo = (ed.min().x - d.min().x) / per_deg;
        assert!(
            (lo + 140.0).abs() < 1e-9 * 140.0,
            "the closure starts at {lo} deg"
        );
        // in the closure's last span above, 150 to 220 deg (its rational arc is not
        // uniform in angle, so the parameter of 180 deg lies near, not at, 180 deg)
        let deg = wr650_deg(p).rem_euclid(360.0);
        assert!(150.0 < deg && deg < 220.0, "the point lies at {deg} deg");
        assert!(
            (det::hypot(p.x, p.y) - 9.0).abs() < 1e-9 * 9.0,
            "{p:?} off r 9"
        );
    }

    /// The fork's tangency-labs/smlib@43fd6b6 (WR-633): a surface of revolution whose
    /// generator is a circle continues it as its own circle, so the offset 0.5 of the
    /// revolved semicircle r 2 stays on its tube r 2.5 past every end.
    #[test]
    fn wr633_43fd6b6_revolved_circle_continues_as_its_circle() {
        let tube = |p: Point3| {
            let r = (p.x * p.x + p.y * p.y).sqrt() - 10.0;
            let d = (r * r + p.z * p.z).sqrt();
            // the offset's side of the tube: r 2.5 outward, 1.5 inward
            (d - 2.5).abs().min((d - 1.5).abs())
        };
        let k = Kernel::default();
        let base = revolved_semicircle();
        assert!(matches!(base.kind(), SurfaceKind::SurfOfRevolution(_)));
        assert!(extends_as_itself(&k, &base));
        let fixed = wr650_off_surface(base, 0.5, tube);
        assert!(fixed < 1e-9, "the continuation is {fixed} off the tube");
    }

    /// The offset surface's named causes, met through its routines: each keeps the operation
    /// and the status of the phrase cause it replaced, with the kind its condition is (the
    /// caller's surface or derivative order: `InvalidInput`).
    #[test]
    fn the_offset_surface_causes_keep_their_operation_and_status() {
        use crate::error::surface::SurfaceFailure;
        use crate::error::{ErrorKind, SM_ERR};
        let k = Kernel::default();
        let check = |e: SolidError, op: &str, failure: SurfaceFailure, kind: ErrorKind| {
            assert_eq!(e.operation(), op, "{e:?}");
            assert_eq!(e.sm_status(), Some(SM_ERR), "{e:?}");
            assert_eq!(e.upstream_status(), Some(SM_ERR), "{e:?}");
            assert_eq!(e.kind(), kind, "{e:?}");
            assert!(!e.is_defect(), "{e:?}");
            assert_eq!(e.surface_failure(), Some(&failure), "{e:?}");
        };
        // a B-spline does not continue as itself
        let e = OffsetSurface::continue_as_itself(
            &k,
            &wr_164_base(),
            Point2::new(-1.0, -1.0),
            Point2::new(2.0, 2.0),
        )
        .unwrap_err();
        check(
            e,
            OP_EXTEND,
            SurfaceFailure::DoesNotContinueAsItself,
            ErrorKind::InvalidInput,
        );
        let off = OffsetSurface::new(&k, 0.4, wr_164_base(), true, SS_UNKNOWN).unwrap();
        // past the third derivative the offset does not evaluate
        let e = off
            .evaluate(&k, Point2::new(0.5, 0.5), 4, 0, EvaluateFlags::default())
            .unwrap_err();
        check(
            e,
            OP_EVAL,
            SurfaceFailure::DerivativeOrderTooHigh { max: MAX_DERIVS },
            ErrorKind::InvalidInput,
        );
        // a non-uniform scale
        let mut off = off;
        let e = off
            .transform(
                &k,
                &Axis2Placement::default(),
                Some(Vec3::new(1.0, 2.0, 1.0)),
            )
            .unwrap_err();
        check(
            e,
            OP_EDIT,
            SurfaceFailure::ScaleNotUniform,
            ErrorKind::InvalidInput,
        );
    }

    /// [`OffsetSurface::evaluate_on_sides`] evaluates the base on the sides asked for.
    /// The base is a plane patch that is only `C0` in u across `u = 1` (`x = u` before
    /// it, `x = 1 + 3 (u - 1)` past it; `y = v`), so on that line `Su` is `(1, 0, 0)`
    /// from below and `(3, 0, 0)` from above, and the offset of a plane has its base's
    /// derivatives. (`evaluate` answers from the base's default side for every distance
    /// but zero, as upstream: `(3, 0, 0)` from both sides.)
    #[test]
    fn an_offset_evaluated_on_sides_answers_from_the_side_asked_at_a_c0_knot_of_its_base() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        let k = Kernel::default();
        let net: Vec<Vec<CPoint>> = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0, 2.0, 3.0, 4.0]
            .iter()
            .map(|&x| vec![CPoint::new(x, 0.0, 0.0, NOW), CPoint::new(x, 2.0, 0.0, NOW)])
            .collect();
        let u = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0];
        let v = [0.0, 0.0, 2.0, 2.0];
        let base =
            Surface::from(BSplineSurface::from_data(6, 1, 3, 1, 10, 3, &net, &u, &v).unwrap());
        for distance in [0.0, 0.25, -1e-9] {
            let offset = OffsetSurface::new(
                &k,
                distance,
                base.clone(),
                true,
                crate::geom::extent2d::SS_NONE,
            )
            .unwrap();
            for (u_side, speed) in [(Side::Right, 1.0), (Side::Left, 3.0)] {
                let flags = EvaluateFlags {
                    u_side,
                    v_side: Side::Left,
                    only_upper_half: true,
                    non_zero_tangents: true,
                };
                let d = offset
                    .evaluate_on_sides(&k, Point2::new(1.0, 0.5), 1, 1, flags)
                    .unwrap();
                let (point, du, dv) = (d[0][0], d[1][0], d[0][1]);
                assert!(
                    (du - Vec3::new(speed, 0.0, 0.0)).length() < 1e-12,
                    "offset {distance}, {u_side:?}: {du:?}"
                );
                assert!((dv - Vec3::new(0.0, 1.0, 0.0)).length() < 1e-12, "{dv:?}");
                assert!(
                    (point - Vec3::new(1.0, 0.5, distance)).length() < 1e-12,
                    "offset {distance}: {point:?}"
                );
            }
        }
    }

    /// The offset of a smooth order-1 polar cap (a rational biquadratic cap whose `v = 0` pole row
    /// has non-uniform weights `[1, cos(pi/4), 1]`) evaluates its exact limit point and first
    /// derivatives in `evaluate_simple` and preserves the `SS_V_MIN` pole singularity in
    /// `get_singularities` and `is_singularity`.
    #[test]
    fn an_offset_of_a_smooth_order1_pole_preserves_the_pole_singularity() {
        use crate::geom::extent2d::SS_VMIN;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        use crate::surface::offset_surface::SurfParamType;

        let k = Kernel::default();
        let c = core::f64::consts::FRAC_1_SQRT_2;
        let pt = |x: f64, y: f64, z: f64, w: f64| CPoint::new(x * w, y * w, z * w, w);
        // Smooth order-1 3x3 rational biquadratic polar cap: v = 0 collapses to P = (5, 5, 0)
        // with base tangent plane z = 0 (outward normal -z) and upper arc radius r = 2 on z = 5.
        let net = vec![
            vec![
                pt(5.0, 5.0, 0.0, 1.0),
                pt(0.0, 2.0, 0.0, c),
                pt(0.0, 2.0, 5.0, 1.0),
            ],
            vec![
                pt(5.0, 5.0, 0.0, c),
                pt(0.0, 0.0, 0.0, c * c),
                pt(0.0, 0.0, 5.0, c),
            ],
            vec![
                pt(5.0, 5.0, 0.0, 1.0),
                pt(2.0, 0.0, 0.0, c),
                pt(2.0, 0.0, 5.0, 1.0),
            ],
        ];
        let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let base = Surface::from(
            BSplineSurface::from_data(2, 2, 2, 2, 5, 5, &net, &knots, &knots).unwrap(),
        );
        for d in [-0.5_f64, 0.5_f64] {
            let off =
                Surface::from(OffsetSurface::new(&k, d, base.clone(), true, SS_UNKNOWN).unwrap());
            let sing = off.get_singularities(&k, true, false).unwrap();
            assert_eq!(sing.singular & SS_VMIN, SS_VMIN, "d={d}: {sing:?}");
            let pole_uv = Point2::new(0.5, 0.0);
            let is_s = off.is_singularity(&k, pole_uv, 1e-6, false).unwrap();
            assert!(
                is_s.singular && is_s.direction == SurfParamType::U,
                "d={d}: pole not flagged by is_singularity: {is_s:?}"
            );
            let flags = EvaluateFlags {
                only_upper_half: true,
                ..EvaluateFlags::default()
            };
            let ev = off.evaluate_simple(&k, pole_uv, 1, 1, flags).unwrap();
            // Limit point is (5, 5, -d) (normal is -z), O_u vanishes, and O_v agrees with
            // a finite difference along v.
            assert!(
                (ev[0][0] - Vec3::new(5.0, 5.0, -d)).length() < 1e-12,
                "d={d}: point {:?}",
                ev[0][0]
            );
            assert!(ev[1][0].length() < 1e-12, "d={d}: O_u {:?}", ev[1][0]);
            let h = 1e-6;
            let p_step = off
                .evaluate_simple(&k, Point2::new(0.5, h), 0, 0, EvaluateFlags::default())
                .unwrap()[0][0];
            let fd_v = (p_step - ev[0][0]) / h;
            assert!(
                (ev[0][1] - fd_v).length() < 1e-4,
                "d={d}: O_v {:?} vs fd {:?}",
                ev[0][1],
                fd_v
            );
        }
    }

    /// #28776: a plain evaluation (`evaluate`, which never returns a vanishing first derivative)
    /// of the offset of a smooth order-1 polar cap gives the exact limit point at every parameter
    /// of the pole row, and the limit derivative across it, as the simple evaluation does. It
    /// extrapolated both from two step-off points before, so the pole row of the offset did not
    /// meet in one point and a face on it could not close its loop there.
    #[test]
    fn a_plain_evaluation_of_an_offset_of_a_smooth_pole_meets_at_its_limit_point() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;

        let k = Kernel::default();
        let c = core::f64::consts::FRAC_1_SQRT_2;
        let pt = |x: f64, y: f64, z: f64, w: f64| CPoint::new(x * w, y * w, z * w, w);
        // the cap of `an_offset_of_a_smooth_order1_pole_preserves_the_pole_singularity`
        let net = vec![
            vec![
                pt(5.0, 5.0, 0.0, 1.0),
                pt(0.0, 2.0, 0.0, c),
                pt(0.0, 2.0, 5.0, 1.0),
            ],
            vec![
                pt(5.0, 5.0, 0.0, c),
                pt(0.0, 0.0, 0.0, c * c),
                pt(0.0, 0.0, 5.0, c),
            ],
            vec![
                pt(5.0, 5.0, 0.0, 1.0),
                pt(2.0, 0.0, 0.0, c),
                pt(2.0, 0.0, 5.0, 1.0),
            ],
        ];
        let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let base = Surface::from(
            BSplineSurface::from_data(2, 2, 2, 2, 5, 5, &net, &knots, &knots).unwrap(),
        );
        for d in [-0.5_f64, 0.5_f64] {
            let off =
                Surface::from(OffsetSurface::new(&k, d, base.clone(), true, SS_UNKNOWN).unwrap());
            for u in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let uv = Point2::new(u, 0.0);
                let flags = EvaluateFlags {
                    only_upper_half: true,
                    ..EvaluateFlags::default()
                };
                let plain = off.evaluate(&k, uv, 1, 1, flags).unwrap();
                let simple = off.evaluate_simple(&k, uv, 1, 1, flags).unwrap();
                assert!(
                    (plain[0][0] - Vec3::new(5.0, 5.0, -d)).length() < 1e-12,
                    "d={d}, u={u}: point {:?}",
                    plain[0][0]
                );
                assert!(
                    (plain[0][1] - simple[0][1]).length() < 1e-12,
                    "d={d}, u={u}: O_v {:?} vs the limit {:?}",
                    plain[0][1],
                    simple[0][1]
                );
                assert!(plain[1][0].length() > 0.0, "d={d}, u={u}: O_u vanishes");
            }
        }
    }

    /// Regression test (PR #24407 review): a regular parameter `(u, v) = (0, 3/4)` on
    /// `S(u, v) = (a (1/4 + v) u, 100 (v - 3/4), 0)` with `a = EFF_ZERO` has `|S_u| < tol` and
    /// `S_uu = 0`, yet is regular with normal `+Z` (`S_u x S_v = (0, 0, 100 a)`). `evaluate_simple`
    /// must NOT invoke the pole limit or flip the normal to `-Z`.
    #[test]
    fn regular_small_tangent_point_does_not_trigger_pole_limit() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};

        let k = Kernel::default();
        let a = EFF_ZERO;
        // Bilinear surface S(u, v) = (a (1/4 + v) u, 100 (v - 3/4), 0) on [0, 1] x [0, 1].
        let p = |u: f64, v: f64| CPoint::new(a * (0.25 + v) * u, 100.0 * (v - 0.75), 0.0, NOW);
        let net = vec![
            vec![p(0.0, 0.0), p(0.0, 1.0)],
            vec![p(1.0, 0.0), p(1.0, 1.0)],
        ];
        let knots = [0.0, 0.0, 1.0, 1.0];
        let base = Surface::from(
            BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &net, &knots, &knots).unwrap(),
        );
        let d = 2.0;
        let off = Surface::from(OffsetSurface::new(&k, d, base, true, SS_UNKNOWN).unwrap());
        let uv = Point2::new(0.0, 0.75);
        let ev = off
            .evaluate_simple(&k, uv, 0, 0, EvaluateFlags::default())
            .unwrap();
        assert!(
            (ev[0][0] - Vec3::new(0.0, 0.0, d)).length() < 1e-12,
            "regular point must offset along +Z to (0, 0, {d}), got {:?}",
            ev[0][0]
        );

        // Even on a boundary where `S_u` is tiny enough for `get_singularities` to flag `SS_VMIN`,
        // `S(u, v) = (a (1 - 2 v) u, 100 v, 0)` at `v = 0` has regular normal `+Z` (`|S_u x S_v| =
        // 100 a >= tol`) while `S_uv x S_v` points along `-Z`. Retain `+Z` from actual tangents.
        let p_bdy = |u: f64, v: f64| CPoint::new(a * (1.0 - 2.0 * v) * u, 100.0 * v, 0.0, NOW);
        let net_bdy = vec![
            vec![p_bdy(0.0, 0.0), p_bdy(0.0, 1.0)],
            vec![p_bdy(1.0, 0.0), p_bdy(1.0, 1.0)],
        ];
        let base_bdy = Surface::from(
            BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &net_bdy, &knots, &knots).unwrap(),
        );
        let off_bdy = Surface::from(OffsetSurface::new(&k, d, base_bdy, true, SS_UNKNOWN).unwrap());
        let ev_bdy = off_bdy
            .evaluate_simple(&k, Point2::new(0.5, 0.0), 0, 0, EvaluateFlags::default())
            .unwrap();
        assert!(
            (ev_bdy[0][0] - Vec3::new(0.5 * a, 0.0, d)).length() < 1e-12,
            "regular boundary point must keep +Z normal to ({}, 0, {d}), got {:?}",
            0.5 * a,
            ev_bdy[0][0]
        );

        // The same boundary 100 up, where `|S_u x S_v| = 100 a` falls under `tol` and the base's
        // record flags `SS_VMIN`: the collapsed-side limit must not take it for a pole either.
        let p_up = |u: f64, v: f64| CPoint::new(a * (1.0 - 2.0 * v) * u, 100.0 * v, 100.0, NOW);
        let net_up = vec![
            vec![p_up(0.0, 0.0), p_up(0.0, 1.0)],
            vec![p_up(1.0, 0.0), p_up(1.0, 1.0)],
        ];
        let base_up = Surface::from(
            BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &net_up, &knots, &knots).unwrap(),
        );
        assert_ne!(base_singularities(&k, &base_up).unwrap() & SS_VMIN, 0);
        let off_up = Surface::from(OffsetSurface::new(&k, d, base_up, true, SS_VMIN).unwrap());
        let ev_up = off_up
            .evaluate_simple(&k, Point2::new(0.5, 0.0), 0, 0, EvaluateFlags::default())
            .unwrap();
        assert!(
            (ev_up[0][0] - Vec3::new(0.5 * a, 0.0, 100.0 + d)).length() < 1e-9,
            "regular boundary point must keep +Z normal, got {:?}",
            ev_up[0][0]
        );
    }

    /// #28776 review: a boundary that is short but does not collapse is not a pole. On
    /// `S(u, v) = (u f(v), v, 0)`, `f(v) = 2^-71 - 2^-34 v + 4 v^2` (positive, so the normal is
    /// `+Z` everywhere), `(0, 0)` has `|S_u| = 2^-71` and `N0 = 2^-71 Z` beside the cross limit
    /// `N1 = -2^-34 Z`: every tolerance on the derivatives takes it for a pole and the limit
    /// flips the normal to `-Z`, as does the base's zero-tangent repair (its tangent along
    /// `S_uv`). The boundary's control points do not coincide, so it is no pole, and the net
    /// proves `N0 = 2^-71 Z` nonzero (at `v = 0` the `v` basis is exact, `S_u = P10 - P00`), so
    /// the offset by `+1` is at `z = +1` in both evaluations.
    #[test]
    fn a_short_boundary_that_does_not_collapse_keeps_its_normal() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};

        let k = Kernel::default();
        let (a, b, c) = (det::powi(2.0_f64, -71), -(det::powi(2.0_f64, -34)), 4.0);
        // `f` and `y = v` as quadratic Bezier coefficients in v; S is linear in u
        let f = [a, a + 0.5 * b, a + b + c];
        let y = [0.0, 0.5, 1.0];
        let net = vec![
            (0..3).map(|j| CPoint::new(0.0, y[j], 0.0, NOW)).collect(),
            (0..3).map(|j| CPoint::new(f[j], y[j], 0.0, NOW)).collect(),
        ];
        let base = Surface::from(
            BSplineSurface::from_data(
                1,
                2,
                1,
                2,
                3,
                5,
                &net,
                &[0.0, 0.0, 1.0, 1.0],
                &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
        );
        let off = Surface::from(OffsetSurface::new(&k, 1.0, base, true, SS_UNKNOWN).unwrap());
        let uv = Point2::new(0.0, 0.0);
        let plain = off
            .evaluate(&k, uv, 0, 0, EvaluateFlags::default())
            .unwrap();
        let simple = off
            .evaluate_simple(&k, uv, 0, 0, EvaluateFlags::default())
            .unwrap();
        for (how, point) in [("plain", plain[0][0]), ("simple", simple[0][0])] {
            assert!(
                (point - Vec3::new(0.0, 0.0, 1.0)).length() < 1e-9,
                "{how}: {point:?}"
            );
        }
    }

    /// #28777 review: a boundary that is merely very short is no pole, though its control points
    /// coincide to the collapse test's tolerance (relative to the coordinates, about 1). On
    /// `S(u, v) = (1 + u f(v), v, 0)`, `f(v) = 2^-48 - 2^-23 v + 4 v^2` (positive: its
    /// discriminant `2^-46 - 2^-44` is negative, so the normal is `+Z` everywhere), `(u, 0)` has
    /// `|S_u| = 2^-48` and `N0 = 2^-48 Z` beside the cross limit `N1 = -2^-23 Z`, `|N0|` far above
    /// `10 EFF_ZERO |N1|` times the span across the boundary: the limit `s N1 / |N1|` is `-Z`, the
    /// true normal `+Z`, so the offset by `+1` is at `z = +1`, not `-1`: in a plain evaluation,
    /// which steps off the boundary, and in a `Simple` one, whose normal is the base's numerator,
    /// proved nonzero from the net ([`proved_base_normal`]).
    #[test]
    fn a_very_short_boundary_is_no_pole_where_its_cross_product_is_not_negligible() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};

        let k = Kernel::default();
        let (a, b, c) = (det::powi(2.0_f64, -48), -(det::powi(2.0_f64, -23)), 4.0);
        // `f` and `y = v` as quadratic Bezier coefficients in v; S is linear in u
        let f = [a, a + 0.5 * b, a + b + c];
        let y = [0.0, 0.5, 1.0];
        let net = vec![
            (0..3).map(|j| CPoint::new(1.0, y[j], 0.0, NOW)).collect(),
            (0..3)
                .map(|j| CPoint::new(1.0 + f[j], y[j], 0.0, NOW))
                .collect(),
        ];
        let base = Surface::from(
            BSplineSurface::from_data(
                1,
                2,
                1,
                2,
                3,
                5,
                &net,
                &[0.0, 0.0, 1.0, 1.0],
                &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
        );
        let off = Surface::from(OffsetSurface::new(&k, 1.0, base, true, SS_UNKNOWN).unwrap());
        for u in [0.0, 0.5] {
            let uv = Point2::new(u, 0.0);
            let plain = off
                .evaluate(&k, uv, 0, 0, EvaluateFlags::default())
                .unwrap();
            // the offset's side is the point of this test: `z = +1` at every `u`; a plain
            // evaluation's step-off extrapolation is only second-order exact along the
            // boundary, so the whole point is asserted at `u = 0` alone, where it is exact
            let at = plain[0][0];
            assert!((at.z - 1.0).abs() < 1e-9, "plain at u = {u}: {at:?}");
            if u == 0.0 {
                assert!((at - Vec3::new(1.0, 0.0, 1.0)).length() < 1e-9, "{at:?}");
            }
            let simple = off
                .evaluate_simple(&k, uv, 0, 0, EvaluateFlags::default())
                .unwrap()[0][0];
            assert!(
                (simple - Vec3::new(1.0, 0.0, 1.0)).length() < 1e-9,
                "simple at u = {u}: {simple:?}"
            );
        }
    }

    /// #28776 review: at a smooth pole the exact offset derivative across the boundary is taken
    /// only where it does not vanish, as a plain evaluation never returns a vanishing first
    /// derivative. `S(u, v) = (v, u v, v^2 / 2)` collapses at `v = 0` with normal `-Z` there;
    /// its row `u = 0` is the parabola `z = x^2 / 2`, of radius of curvature 1 at the pole, so
    /// the offset by `-1` passes through its centre `(0, 0, 1)` with `O_v = 0`. The point is the
    /// exact limit for every `u`; `O_v` is the exact `(0, u, 0)` where `u > 0` and the
    /// step-off's nonzero one at `u = 0`.
    #[test]
    fn a_plain_evaluation_at_a_smooth_pole_keeps_a_nonzero_tangent() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};

        let k = Kernel::default();
        let x = [0.0, 0.5, 1.0];
        let z = [0.0, 0.0, 0.5];
        let net = vec![
            (0..3).map(|j| CPoint::new(x[j], 0.0, z[j], NOW)).collect(),
            (0..3).map(|j| CPoint::new(x[j], x[j], z[j], NOW)).collect(),
        ];
        let base = Surface::from(
            BSplineSurface::from_data(
                1,
                2,
                1,
                2,
                3,
                5,
                &net,
                &[0.0, 0.0, 1.0, 1.0],
                &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
        );
        let off = Surface::from(OffsetSurface::new(&k, -1.0, base, true, SS_UNKNOWN).unwrap());
        let flags = EvaluateFlags {
            only_upper_half: true,
            ..EvaluateFlags::default()
        };
        for u in [0.0, 0.5, 1.0] {
            let plain = off.evaluate(&k, Point2::new(u, 0.0), 1, 1, flags).unwrap();
            assert!(
                (plain[0][0] - Vec3::new(0.0, 0.0, 1.0)).length() < 1e-12,
                "u={u}: point {:?}",
                plain[0][0]
            );
            let o_v = plain[0][1];
            assert!(o_v.length() > 0.0, "u={u}: O_v vanishes");
            if u > 0.0 {
                assert!(
                    (o_v - Vec3::new(0.0, u, 0.0)).length() < 1e-12,
                    "u={u}: O_v {o_v:?}"
                );
            }
        }
    }

    /// #30453 merged with #28776: a plain evaluation's derivative along a smooth pole is
    /// upstream's nonzero length along the exact limit direction `s O_uv = s (B_uv + d N_uv)`,
    /// which leaves `B_uv` where that is no principal direction. `S(u, v) = (v, u v, v^2 / 2 +
    /// c u v^2)` is the graph `z = x^2 / 2 + c x y`, collapsed at `v = 0` with normal `-Z`;
    /// `B_uv = (0, 1, 0)` is no eigenvector of the Hessian `[[1, c], [c, 0]]` for `c = 1`. The
    /// direction at the pole is that of `O_u(u, h) / h` at `h = 1e-6` (they differ by `O(h)`),
    /// and `B_uv`'s lies `atan(1/2)` off it at `d = -0.5`: `N_uv = (c, 0, 0)` (the normal
    /// `(f_x, f_y, -1) / |..|` turns along `y = u v`), `O_uv = (-1/2, 1, 0)`.
    #[test]
    fn a_plain_evaluation_along_a_smooth_pole_takes_the_offsets_limit_direction() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};

        let k = Kernel::default();
        let c = 1.0;
        let net = vec![
            vec![
                CPoint::new(0.0, 0.0, 0.0, NOW),
                CPoint::new(0.5, 0.0, 0.0, NOW),
                CPoint::new(1.0, 0.0, 0.5, NOW),
            ],
            vec![
                CPoint::new(0.0, 0.0, 0.0, NOW),
                CPoint::new(0.5, 0.5, 0.0, NOW),
                CPoint::new(1.0, 1.0, 0.5 + c, NOW),
            ],
        ];
        let base = Surface::from(
            BSplineSurface::from_data(
                1,
                2,
                1,
                2,
                3,
                5,
                &net,
                &[0.0, 0.0, 1.0, 1.0],
                &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
        );
        let d = -0.5;
        let off = Surface::from(OffsetSurface::new(&k, d, base, true, SS_UNKNOWN).unwrap());
        let flags = EvaluateFlags {
            only_upper_half: true,
            non_zero_tangents: true,
            ..EvaluateFlags::default()
        };
        let angle = |a: Vec3, b: Vec3| a.unitize().unwrap().cross(b.unitize().unwrap()).length();
        for u in [0.0, 0.5, 1.0] {
            let at_pole = off.evaluate(&k, Point2::new(u, 0.0), 1, 1, flags).unwrap();
            assert!(
                (at_pole[0][0] - Vec3::new(0.0, 0.0, -d)).length() < 1e-12,
                "u={u}: point {:?}",
                at_pole[0][0]
            );
            let o_u = at_pole[1][0];
            assert!(o_u.length() > 0.0, "u={u}: O_u vanishes");
            let beside = off.evaluate(&k, Point2::new(u, 1e-6), 1, 1, flags).unwrap();
            let limit = beside[1][0];
            assert!(o_u.dot(limit) > 0.0, "u={u}: O_u {o_u:?} against {limit:?}");
            assert!(angle(o_u, limit) < 1e-5, "u={u}: O_u {o_u:?} off {limit:?}");
            assert!(
                angle(Vec3::new(-0.5, 1.0, 0.0), o_u) < 1e-12,
                "u={u}: O_u {o_u:?} not along O_uv = (-1/2, 1, 0)"
            );
            assert!(
                angle(Vec3::new(0.0, 1.0, 0.0), limit) > 0.4,
                "u={u}: B_uv along {limit:?}"
            );
        }
    }

    /// #28777 (review): the limit normal's derivative along a pole, `n' = s P(N1_t) / |N1|`, and
    /// the limit direction `s O_uv` that takes it in, against central differences of the exact
    /// normal. `S(u, v) = v C(u) + v^2 E(u)`, `C = (1, a u, a u^2)`, `E = (0.2 u, 0.1, 0.3 + 0.4
    /// u)`, collapses at `v = 0`, where its normal `N(u, v) = (C' + v E') x (C + 2 v E) / |..|`
    /// (the cross product over `v`) turns along the boundary: `n' = N_u(u, 0)`, `O_uv = B_uv + d
    /// N_uv(u, 0)`. The review's `a = 2^-50` at `u = 0` gives `n' = (0, 2, 0)` exactly, not the
    /// zero a smooth pole's constant normal would.
    #[test]
    fn a_poles_normal_derivatives_are_the_exact_limits() {
        let derivatives = |a: f64, u: f64| {
            let mut m = vec![vec![Vec3::ZERO; 5]; 5];
            m[0][1] = Vec3::new(1.0, a * u, a * u * u);
            m[1][1] = Vec3::new(0.0, a, 2.0 * a * u);
            m[2][1] = Vec3::new(0.0, 0.0, 2.0 * a);
            m[0][2] = 2.0 * Vec3::new(0.2 * u, 0.1, 0.3 + 0.4 * u);
            m[1][2] = 2.0 * Vec3::new(0.2, 0.0, 0.4);
            m
        };
        let normal = |a: f64, u: f64, v: f64| {
            let c = Vec3::new(1.0, a * u, a * u * u);
            let c_u = Vec3::new(0.0, a, 2.0 * a * u);
            let e = Vec3::new(0.2 * u, 0.1, 0.3 + 0.4 * u);
            let e_u = Vec3::new(0.2, 0.0, 0.4);
            (c_u + v * e_u).cross(c + 2.0 * v * e).unitize().unwrap()
        };
        let d = 0.7;
        let (a, u, h) = (0.5, 0.3, 1e-4);
        let m = derivatives(a, u);
        let pole = PoleLimit::of(m.clone(), [m[1][0], m[0][1]], true, 1.0)
            .unwrap()
            .expect("an order-1 pole");
        let n_u = (normal(a, u + h, 0.0) - normal(a, u - h, 0.0)) / (2.0 * h);
        assert!(
            (pole.collapsed_dn - n_u).length() < 1e-7,
            "{:?} against {n_u:?}",
            pole.collapsed_dn
        );
        let n_v = (normal(a, u, h) - normal(a, u, -h)) / (2.0 * h);
        let regular = pole.regular_dn(m[0][1]).unwrap();
        assert!(
            (regular - n_v).length() < 1e-7,
            "{regular:?} against {n_v:?}"
        );
        let n_uv = (normal(a, u + h, h) - normal(a, u - h, h) - normal(a, u + h, -h)
            + normal(a, u - h, -h))
            / (4.0 * h * h);
        let o_uv = m[1][1] + d * n_uv;
        let along = pole.collapsed_direction(&m, d).unwrap();
        assert!((along - o_uv).length() < 1e-6, "{along:?} against {o_uv:?}");
        // `n'` is far from zero here, so the terms in it are exercised
        assert!(pole.collapsed_dn.length() > 0.1);

        let a = det::powi(2.0, -50);
        let m = derivatives(a, 0.0);
        let pole = PoleLimit::of(m.clone(), [m[1][0], m[0][1]], true, 1.0)
            .unwrap()
            .expect("an order-1 pole");
        assert!(
            (pole.collapsed_dn - Vec3::new(0.0, 2.0, 0.0)).length() < 1e-12,
            "{:?}",
            pole.collapsed_dn
        );
    }

    /// #28777 (review): an offset of a collapsed boundary whose normal turns along it, evaluated
    /// there, takes the exact limits, not the repaired normal's zero derivative. `S(u, v) = v
    /// C(u)`, `C = (1, a u, a u^2)` (a quadratic in u, linear in v), collapses at `v = 0`; its
    /// normal `C' x C / |..| = g / |g|`, `g = (-a u^2, 2 u, -1)`, does not depend on `v`, so the
    /// offset by `d` is `O(u, 0) = d g / |g|` there, `O_u = d (g / |g|)'` and `O_v = C(u)`. At
    /// `a = 1` the leaving tangents are no plane's; at the review's `a = 2^-50` they lie within
    /// their rounding of one, and at `u = 0` its `O_u = (0, 2, 0)` (`d = 1`), not zero. A Simple
    /// evaluation with the mixed derivative takes it too, `O_uv = C'(u)`.
    #[test]
    fn an_offset_at_a_collapsed_boundary_whose_normal_turns_takes_its_limits() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};

        let k = Kernel::default();
        let d = 1.0;
        for a in [1.0, det::powi(2.0, -50)] {
            let c = [(1.0, 0.0, 0.0), (1.0, 0.5 * a, 0.0), (1.0, a, a)];
            let net: Vec<Vec<CPoint>> = c
                .iter()
                .map(|&(x, y, z)| vec![CPoint::new(0.0, 0.0, 0.0, NOW), CPoint::new(x, y, z, NOW)])
                .collect();
            let base = Surface::from(
                BSplineSurface::from_data(
                    2,
                    1,
                    2,
                    1,
                    5,
                    3,
                    &net,
                    &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    &[0.0, 0.0, 1.0, 1.0],
                )
                .unwrap(),
            );
            let off = Surface::from(OffsetSurface::new(&k, d, base, true, SS_UNKNOWN).unwrap());
            for u in [0.0, 0.5, 1.0] {
                let g = Vec3::new(-a * u * u, 2.0 * u, -1.0);
                let g_u = Vec3::new(-2.0 * a * u, 2.0, 0.0);
                let r = g.length();
                let r_u = g.dot(g_u) / r;
                let point = d * g / r;
                let o_u = d * (g_u * r - g * r_u) / (r * r);
                let o_v = Vec3::new(1.0, a * u, a * u * u);
                let uv = Point2::new(u, 0.0);
                let simple = off
                    .evaluate_simple(&k, uv, 1, 1, EvaluateFlags::default())
                    .unwrap();
                let plain = off
                    .evaluate(
                        &k,
                        uv,
                        1,
                        1,
                        EvaluateFlags {
                            only_upper_half: true,
                            ..EvaluateFlags::default()
                        },
                    )
                    .unwrap();
                for (how, m) in [("simple", &simple), ("plain", &plain)] {
                    assert!(
                        (m[0][0] - point).length() < 1e-12,
                        "a={a} u={u} {how}: point {:?} against {point:?}",
                        m[0][0]
                    );
                    assert!(
                        (m[1][0] - o_u).length() < 1e-12,
                        "a={a} u={u} {how}: O_u {:?} against {o_u:?}",
                        m[1][0]
                    );
                    assert!(
                        (m[0][1] - o_v).length() < 1e-12,
                        "a={a} u={u} {how}: O_v {:?} against {o_v:?}",
                        m[0][1]
                    );
                }
                // the normal does not depend on `v`: `O_uv = B_uv = C'(u)`
                let o_uv = Vec3::new(0.0, a, 2.0 * a * u);
                assert!(
                    (simple[1][1] - o_uv).length() < 1e-12,
                    "a={a} u={u}: O_uv {:?} against {o_uv:?}",
                    simple[1][1]
                );
            }
        }
    }

    /// #28777 (review): an offset where the base's tangents are nearly parallel, the net's proof
    /// of the normal (`proved_base_normal`) not bounding its direction to the tolerance, is
    /// either within the tolerance of the exact offset or refused typed, never displaced along
    /// the proof's unbounded direction. The parallelogram `S(u, v) = u p + v q`,
    /// `p = (1/2, 1/2, 1/2)`, `q = (1/2, 1/2 + a, 1/2 - a)`, `a = 2^-40`, has the normal
    /// `(-2, 1, 1) / sqrt 6` everywhere (`p x q = a (-1, 1/2, 1/2)`), so its offset by `d = 1000`
    /// is `S + d (-2, 1, 1) / sqrt 6`. Every corner is exact in doubles, the far one
    /// `p + q = (1, 1 + a, 1 - a)` too (#28777 review: with `p = (1, 1, 1)` it was
    /// `(2, 2 + a, 2 - a)`, which rounds to `(2, 2, 2 - a)`, and the net was no parallelogram).
    /// `|p x q| = a sqrt(3/2) ~ 1.1e-12` lies below the evaluator's tolerance, so the proof is
    /// asked, and its enclosure excludes zero (with `a = 2^-52` it did not, and the proof's guard
    /// on the direction was never reached); its width `rho ~ 3e-14` turns the direction by up to
    /// `rho / |p x q| ~ 3e-2`, which the guard (`2 |d| rho <= tol |p x q|`) refuses: without it
    /// the point at `(1, 1/4)` is `0.019` off. The parameters are dyadic, where the tangents the
    /// evaluator falls back to are exact.
    #[test]
    fn an_offset_of_nearly_parallel_tangents_is_exact_or_refused_typed() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};

        let k = Kernel::default();
        let a = det::powi(2.0, -40);
        let (p, q) = (Vec3::new(0.5, 0.5, 0.5), Vec3::new(0.5, 0.5 + a, 0.5 - a));
        // the net is the parallelogram itself: its far corner is `p + q` without rounding
        assert_eq!(p + q, Vec3::new(1.0, 1.0 + a, 1.0 - a));
        assert_eq!((p + q) - p, q);
        assert_eq!((p + q) - q, p);
        let corner = |v: Vec3| CPoint::new(v.x, v.y, v.z, NOW);
        let net = vec![
            vec![corner(Vec3::ZERO), corner(q)],
            vec![corner(p), corner(p + q)],
        ];
        let base = Surface::from(
            BSplineSurface::from_data(
                1,
                1,
                1,
                1,
                3,
                3,
                &net,
                &[0.0, 0.0, 1.0, 1.0],
                &[0.0, 0.0, 1.0, 1.0],
            )
            .unwrap(),
        );
        let d = 1000.0;
        let off = Surface::from(OffsetSurface::new(&k, d, base, true, SS_UNKNOWN).unwrap());
        let n = Vec3::new(-2.0, 1.0, 1.0) / 6.0_f64.sqrt();
        let refused = SolidError::surface(OP_EVAL, SurfaceFailure::NoNormal).to_string();
        let (mut exact, mut typed) = (0, 0);
        for (u, v) in [(0.0, 0.0), (0.5, 0.5), (1.0, 0.25), (0.25, 1.0)] {
            let at = p * u + q * v + d * n;
            for plain in [false, true] {
                let flags = EvaluateFlags {
                    only_upper_half: true,
                    ..EvaluateFlags::default()
                };
                let m = if plain {
                    off.evaluate(&k, Point2::new(u, v), 0, 0, flags)
                } else {
                    off.evaluate_simple(&k, Point2::new(u, v), 0, 0, flags)
                };
                match m {
                    Ok(m) => {
                        assert!(
                            (m[0][0] - at).length() <= 1e-9,
                            "({u}, {v}) plain={plain}: {:?} against {at:?}",
                            m[0][0]
                        );
                        exact += 1;
                    }
                    Err(e) => {
                        assert_eq!(e.to_string(), refused, "({u}, {v}) plain={plain}");
                        typed += 1;
                    }
                }
            }
        }
        assert_eq!(exact + typed, 8);
    }

    /// Regression for #30042: `signed_offset_along` recovers the exact signed offset distance
    /// along the base surface's unit normal without adding and subtracting large base-point
    /// coordinates (which loses ULP precision far from the origin).
    #[test]
    fn signed_offset_along_preserves_exact_distance_far_from_origin() {
        use crate::surface::cone::Cone;
        use crate::surface::sphere::{Sphere, SphereOptions};

        let k = Kernel::default();
        for origin in [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(100_000.0, -200_000.0, 50_000.0),
            Point3::new(1e8, -2e8, 5e7),
        ] {
            let cyl = Surface::from(
                Cone::new_cylinder_unbounded(&k, origin, Vec3::X, Vec3::Y, 5.0, false, false)
                    .unwrap(),
            );
            let mut off = OffsetSurface::new(&k, -5.0, cyl.clone(), true, SS_UNKNOWN).unwrap();
            let uv = Point2::new(0.25, 0.5);
            let n = cyl.evaluate_normal(&k, uv, Side::Left, Side::Left).unwrap();
            let dist = off.signed_offset_along_extending(&k, uv, n).unwrap();
            assert!(
                (dist - (-5.0)).abs() == 0.0,
                "origin {origin:?}: expected exact -5.0, got {dist:.17e}"
            );

            // Nested offset: outer step is exact even when outer + inner cancels to 0.
            let nested =
                OffsetSurface::new(&k, 5.0, Surface::from(off.clone()), true, SS_UNKNOWN).unwrap();
            let n_inner = Surface::from(off)
                .evaluate_normal(&k, uv, Side::Left, Side::Left)
                .unwrap();
            let step = nested.signed_offset_along(&k, uv, n_inner).unwrap();
            assert!(
                (step - 5.0).abs() == 0.0,
                "origin {origin:?}: nested expected exact +5.0, got {step:.17e}"
            );

            // Zero offset returns 0.0 directly.
            let zero = OffsetSurface::new(&k, 0.0, cyl.clone(), true, SS_UNKNOWN).unwrap();
            assert_eq!(zero.signed_offset_along(&k, uv, n).unwrap(), 0.0);

            // Inside-out sphere: sign matches `(q - p).dot(n)` and magnitude is exact.
            let domain = Extent2d::from_bounds(0.0, -90.0, 360.0, 90.0);
            let sphere = Sphere::new(
                &k,
                origin,
                Vec3::X,
                Vec3::Y,
                domain,
                5.0,
                SphereOptions {
                    swap_uv: false,
                    inside_out: true,
                    circle_nurb: None,
                },
            )
            .unwrap();
            let s_surf = Surface::from(sphere);
            let s_off = OffsetSurface::new(&k, -5.0, s_surf.clone(), true, SS_UNKNOWN).unwrap();
            let s_uv = Point2::new(0.25, 0.5);
            let s_p = s_surf.evaluate_point(&k, s_uv).unwrap();
            let s_q = s_off.evaluate_point(&k, s_uv).unwrap();
            let s_n = s_surf
                .evaluate_normal(&k, s_uv, Side::Left, Side::Left)
                .unwrap();
            let s_dist = s_off.signed_offset_along(&k, s_uv, s_n).unwrap();
            let approx = (s_q - s_p).dot(s_n);
            assert_eq!(s_dist.abs(), 5.0);
            assert_eq!(
                s_dist.signum(),
                approx.signum(),
                "origin {origin:?}: sign mismatch s_dist={s_dist} approx={approx}"
            );
        }
    }

    /// Regression for #30453: non-Simple evaluation (`non_zero_tangents = true`) of an offset
    /// ellipsoid at its smooth collapsed boundary poles must return the exact limit point
    /// (for both `hod = 1` and `hod = 2`), and near-pole `hod = 2` evaluation must avoid
    /// `O(eps / d^2)` normal-derivative cancellation so `is_singularity(..., pt_test_only = true)`
    /// still recognizes the pole.
    #[test]
    fn non_simple_smooth_pole_evaluation_is_exact_and_near_pole_stays_singular() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::surface::sphere::{Sphere, SphereOptions};

        let k = Kernel::default();
        let domain = Extent2d::from_bounds(0.0, -90.0, 360.0, 90.0);
        let mut sphere = Sphere::new(
            &k,
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            domain,
            10.0,
            SphereOptions {
                swap_uv: false,
                inside_out: false,
                circle_nurb: None,
            },
        )
        .unwrap();
        sphere.make_nurb(&k).unwrap();
        let mut bspline = sphere.base().base().clone();
        bspline
            .transform(&Axis2Placement::default(), Some(Vec3::new(1.0, 1.0, 2.0)))
            .unwrap();
        let base = Surface::from(bspline);

        for d in [1.0_f64, -1.0_f64] {
            let off =
                Surface::from(OffsetSurface::new(&k, d, base.clone(), true, SS_UNKNOWN).unwrap());
            for (v, expected_z, expected_nz) in [(0.0, -(20.0 + d), -1.0), (1.0, 20.0 + d, 1.0)] {
                let uv = Point2::new(0.0, v);
                let expected_pt = Point3::new(0.0, 0.0, expected_z);

                // IsoCurve meridian evaluation: (hu=0, hv=1, only_upper_half=false, non_zero_tangents=true).
                let ev_iso = off
                    .evaluate(
                        &k,
                        uv,
                        0,
                        1,
                        EvaluateFlags {
                            u_side: Side::Left,
                            v_side: Side::Left,
                            only_upper_half: false,
                            non_zero_tangents: true,
                        },
                    )
                    .unwrap();
                assert!(
                    (ev_iso[0][0] - expected_pt).length() < 1e-12,
                    "d={d} v={v}: iso pole point {:?} vs {expected_pt:?}",
                    ev_iso[0][0]
                );

                // 1st-derivative evaluation: exact pole point, non-zero tangents with outward normal.
                let ev_d1 = off
                    .evaluate(
                        &k,
                        uv,
                        1,
                        1,
                        EvaluateFlags {
                            u_side: Side::Left,
                            v_side: Side::Left,
                            only_upper_half: true,
                            non_zero_tangents: true,
                        },
                    )
                    .unwrap();
                assert!(
                    (ev_d1[0][0] - expected_pt).length() < 1e-12,
                    "d={d} v={v}: d1 pole point {:?} vs {expected_pt:?}",
                    ev_d1[0][0]
                );
                let n_dir = ev_d1[1][0].cross(ev_d1[0][1]).unitize().unwrap();
                assert!(
                    (n_dir.z - expected_nz).abs() < 1e-10,
                    "d={d} v={v}: d1 normal {n_dir:?} vs z={expected_nz}"
                );

                // 2nd-derivative evaluation (local_point_solve): exact pole point.
                let ev_d2 = off
                    .evaluate(
                        &k,
                        uv,
                        2,
                        2,
                        EvaluateFlags {
                            u_side: Side::Left,
                            v_side: Side::Left,
                            only_upper_half: true,
                            non_zero_tangents: true,
                        },
                    )
                    .unwrap();
                assert!(
                    (ev_d2[0][0] - expected_pt).length() < 1e-12,
                    "d={d} v={v}: d2 pole point {:?} vs {expected_pt:?}",
                    ev_d2[0][0]
                );
            }

            // Near-pole parameters (e.g. a dropped trim curve 1e-9 from the pole):
            // `is_singularity(..., pt_test_only = true)` must still flag the pole.
            for v_near in [1.0e-9, 1.0 - 1.0e-9] {
                let sing = off
                    .is_singularity(&k, Point2::new(0.0, v_near), 2.0e-5, true)
                    .unwrap();
                assert!(
                    sing.singular && sing.direction == SurfParamType::U,
                    "d={d} v_near={v_near}: expected U singularity, got {sing:?}"
                );
            }
        }
    }

    /// Regression for #30660 review: a regular degree-1x2 B-spline
    /// `S(u, v) = ((1e-7 + v) u, v, 10000 v^2)` on `[0, 1]^2` has no collapsed pole at `v = 0`
    /// (`S(1, 0) - S(0, 0) = 1e-7 >> EFF_ZERO`), so evaluating `(0, 0)` with `(hu, hv) = (0, 2)`
    /// and `non_zero_tangents = true` must stay on the direct recurrence (exact `O_vv = (0, 0,
    /// 4_020_000)` at `d = -0.01`, and non-zero repaired `O_v` at `d = 0.00005` where `O_v = 0`).
    #[test]
    fn regular_narrow_strip_keeps_direct_second_derivative_and_nonzero_tangent_repair() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};

        let k = Kernel::default();
        // Bezier control points in v for (1e-7 + v) u, v, 10000 v^2 on v in [0, 1]:
        // v = 0 -> (1e-7 u, 0, 0); v_mid -> ((1e-7 + 0.5) u, 0.5, 0); v = 1 -> ((1e-7 + 1) u, 1, 10000).
        let row = |u: f64| {
            vec![
                CPoint::new(1.0e-7 * u, 0.0, 0.0, NOW),
                CPoint::new((1.0e-7 + 0.5) * u, 0.5, 0.0, NOW),
                CPoint::new((1.0e-7 + 1.0) * u, 1.0, 10_000.0, NOW),
            ]
        };
        let net = vec![row(0.0), row(1.0)];
        let u_knots = [0.0, 0.0, 1.0, 1.0];
        let v_knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let base = Surface::from(
            BSplineSurface::from_data(1, 2, 1, 2, 3, 5, &net, &u_knots, &v_knots).unwrap(),
        );
        let flags = EvaluateFlags {
            u_side: Side::Left,
            v_side: Side::Left,
            only_upper_half: false,
            non_zero_tangents: true,
        };

        // Direct recurrence at d = -0.01: B_vv = (0, 0, 20000), N_vv = (0, 0, -4e8) =>
        // O_vv = (0, 0, 20000 + (-0.01) * (-4e8)) = (0, 0, 4_020_000).
        let off =
            Surface::from(OffsetSurface::new(&k, -0.01, base.clone(), true, SS_UNKNOWN).unwrap());
        let ev = off
            .evaluate(&k, Point2::new(0.0, 0.0), 0, 2, flags)
            .unwrap();
        assert!(
            (ev[0][2] - Vec3::new(0.0, 0.0, 4_020_000.0)).length() < 1.0,
            "expected direct O_vv ≈ (0, 0, 4_020_000), got {:?}",
            ev[0][2]
        );

        // Offset d = 0.00005 makes raw O_v = 0 at (0, 0); non_zero_tangents = true must still
        // pass through tangent repair and return a non-zero O_v.
        let off_zero =
            Surface::from(OffsetSurface::new(&k, 0.00005, base, true, SS_UNKNOWN).unwrap());
        let ev_zero = off_zero
            .evaluate(&k, Point2::new(0.0, 0.0), 0, 2, flags)
            .unwrap();
        assert!(
            ev_zero[0][1].length() > EFF_ZERO,
            "expected repaired non-zero O_v, got {:?}",
            ev_zero[0][1]
        );
    }
}
