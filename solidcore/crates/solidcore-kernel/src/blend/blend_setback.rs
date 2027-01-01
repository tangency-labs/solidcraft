//! The setback corner: where rounds meet at a vertex and stop short of it, each at its
//! setback, the hole they leave is filled by patches that meet the rounds and the faces to
//! the order asked (tangent, G1, or curvature continuous, G2).
//!
//! Not in the pinned upstream: the SolidCraft fork's `source/SMLib/src/SmBlendSetback.cpp`
//! and `source/SMLib/inc/SmBlendSetback.h` (tangency-labs/smlib PR #79: `870c970` the module,
//! the setback distances and the ease moved out of the executive; `beba428` the fill by the
//! setback split; `3fdb76b` a refusal's reason handed back; `52da453` a setback patch leaves its
//! round at the speed of its whole spoke). tangency-labs/solidcore#2273.
//!
//! The pieces, each usable on its own:
//! - [`distances`]: each round's setback, by the owner's rule (the larger of `1.5 r` and the
//!   least setback, where the rails of the rounds beside it cross on their common face, plus
//!   `0.25 r`);
//! - [`ease_surface`]: a round's sections eased from its own into another section (the
//!   curvature continuous one a G2 fill needs) over a stretch of its rails;
//! - [`fill_hole`]: the hole's patches, by the setback split: one setback patch per round,
//!   between its end section, the two faces and an inner curve, and an n-sided interior region
//!   within the inner curves, split into n quadrilaterals at its centre.
//!
//! The interior region is one polynomial map F of a regular n-gon (the domain) into space,
//! and each of its quadrilaterals F composed with the bilinear map of a quarter of the n-gon
//! onto the unit square: the interior parts meet each other as one surface (no conditions
//! between them, at their centre neither). A setback patch, of degree `2k + 1` across the hole
//! (k the order), takes its first `k + 1` rows from the round's own homogeneous derivatives at
//! its end section and its last `k + 1` from F's derivatives across the n-gon's edge, F
//! composed with the map `(u, v) -> e(v) + (1 - u) d(v)` (e the edge, d a field of directions
//! out of the n-gon along it, the two fields at an n-gon vertex opposite): it meets the round
//! to order k in homogeneous coordinates and the interior parts to order k by that map, both
//! exactly. It meets the faces to order k where its first `k + 1` columns lie on the face's
//! plane: on the round's side the round's do (it meets the face to that order), on the
//! interior's side F is held to it, linear conditions on F's coefficients. F is otherwise the
//! one of least bending energy (the sum over the patches of the integral of
//! `|R_uu|^2 + 2 |R_uv|^2 + |R_vv|^2`), at the least degree whose conditions can be met: the
//! conditions are met exactly, the energy only chooses among the maps that meet them.
//!
//! [`fill_hole_to`] takes the order at the rounds (and between the fill's own parts) and the
//! order at the faces apart ([`FillOrders`]): a circular round meets its faces only to G1, so no
//! regular patch through its end section is G2 to a face where the two meet (Meusnier). A fill
//! of a higher order at the rounds than at the faces takes the rounds' rows from their geometry,
//! the arc about the ball's centre (`geometric_rows`), not their parametrization. A fill G2 to
//! the faces as well takes rounds eased into a curvature-continuous section first
//! ([`ease_surface`]).
//!
//! A round's jets come in the section's standard form across (`round_jets`): a round is one
//! rational span across, so its section is its rows only up to a Moebius map of the parameter
//! across (`w_j -> w_j c^j`) and a reversal; the standard form (the row's end weights equal, at
//! every rail parameter, to the jets' order) removes the map, the cycle the reversal. With the
//! rails' mean arc length along, two parametrizations of one round give the same jets. The
//! planar fills take them as their rounds' rows, except where the fill's order at the rounds is
//! above its faces': there rows 0 to 2 come from `geometric_rows`. The fill beside a curved
//! face takes rows 0 and 1 from its own `geometric_rows` and these jets for the round's
//! curvature. A G2 fill's setback patch measures its spoke on the rows it takes.
//!
//! Faces are planes (a curved face is not filled here yet). Every patch lies in the convex
//! hull of its control points (all weights positive), so [`containment`]'s bound is certified.
//!
//! Nothing in the kernel calls [`distances`], [`fill_hole`] or [`containment`] (neither does
//! anything in the fork's SMLib at `5e8c9c1`: only its capi tests do), so they change no
//! existing result. [`ease_surface`] is the fork's `sm_EaseSurface` moved here unchanged; the
//! executive's ease (`FilletSession::set_corner_ease`) calls it as before.
//!
//! | Rust                         | Fork (`SmBlendSetback`)                    |
//! |------------------------------|--------------------------------------------|
//! | [`EaseRamp`]                 | `SmEaseRamp`                               |
//! | [`ease_surface`]             | `SmBlendSetback::EaseSurface`              |
//! | `split_bezier` (private)     | `sm_SplitBezier`                           |
//! | `restrict_bezier` (private)  | `sm_RestrictBezier`                        |
//! | `ease_law_on_span` (private) | `sm_EaseLawOnSpan`                         |
//! | `binomial` (private)         | `sm_Binomial`                              |
//! | `raise_knot` (private)       | `sm_RaiseKnot`                             |
//! | [`Face`], [`Edge`]           | `SmBlendSetback::Face`, `SmBlendSetback::Edge` |
//! | [`distances`], [`Setbacks`]  | `SmBlendSetback::Distances` (its out-params) |
//! | [`Refusal`]                  | a status with `Fill::m_pReason` / `*ppReason` (`SM_SB_FAIL`) |
//! | [`Round`]                    | `SmBlendSetback::Round`                    |
//! | [`Fill`]                     | `SmBlendSetback::Fill`                     |
//! | [`fill_hole`]                | `SmBlendSetback::FillHole`                 |
//! | [`containment`]              | `SmBlendSetback::Containment`              |
//! | `Hom`, `axpy` (private)      | `sm_SbH`, `sm_SbZero`, `sm_SbAxpy`         |
//! | `bern_mul`, `bern_elevate` (private) | `sm_SbMul`, `sm_SbElevate`         |
//! | `Tensor`, `tensor_mul`, `tensor_elevate` (private) | `sm_SbT`, `sm_SbTMul`, `sm_SbTElevate` |
//! | `basis` (private)            | `sm_SbBasis`                               |
//! | `Net`, `second`, `first` (private) | `sm_SbNet`, `sm_SbSecond`, `sm_SbFirst` |
//! | `round_jets` (private)       | `sm_SbRoundJets`                           |
//! | `monomials`, `along_line`, `over_patch` (private) | `sm_SbMonomials`, `sm_SbAlong`, `sm_SbOver` |
//! | `GX`, `GW` (private)         | `SM_SB_GX`, `SM_SB_GW`                     |
//! | `affine_solutions` (private) | `sm_SbAffineSolutions`                     |
//! | `least_squares` (private)    | `sm_SbLeastSquares`                        |
//!
//! Deviations: out-params are return values; a refusal's status and reason are one
//! [`Refusal`] (the fork's `Fill` is cleared on refusal, so no fill is returned then);
//! `SER`/`NER` of a call is that call's error, with no reason. The context argument of
//! `EaseSurface` is dropped (it uses it only to copy and build surfaces); `FillHole`,
//! `FillHoleProbe` and `CertifiedScale` take the kernel (smlib#104 evaluates the rounds
//! through it). A round's surface is a [`Surface`] that has a B-spline part (the fork's
//! `const SmBSplineSurface *`, of which an exact round's cylinder, cone or torus and a
//! procedural blend are kinds): its evaluations are its own kind's, as the fork's virtual
//! calls are, and its jets come from a copy of its B-spline part. The
//! orientation test of `sm_EaseSurface` evaluates the B-spline (#1376). Where the fork's
//! unsigned arithmetic would wrap into an out-of-bounds read (an index or row below what it
//! subtracts) the port returns `SM_ERR`, and a least-squares system with fewer rows than
//! columns (where the fork would allocate a wrapped size) is not solvable (`FALSE`); the
//! fork's cases never reach these. The moved ease's errors name this module as their
//! operation; their statuses are unchanged. Not the fork's (tangency-labs/solidcore#2697):
//! `round_jets` puts its rows in the section's standard form across and returns no
//! `rdDtDs`; the G2 fill's spokes are measured on the rows the patch takes, not on the round's own
//! evaluation at the middle of its parameter across. Not the fork's (#16408): a G2 fill's
//! interior map is taken at the least degree that meets its conditions and leaves no patch
//! whose control net turns back (`check_brep`'s `SmBSplineSurface` test #5), and is refused
//! with [`SETBACK_G2_NET_TURNS_BACK`] where no degree up to 9 does. No recursion.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // the fork's NaN-safe tests

use crate::error::blend::{BlendFailure, CornerInput, CornerStep, EaseStop};
use crate::error::{Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::{Point2, Vec2};
use crate::geom::vector3d::sqrt;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point3, Vec3, EFF_ZERO, PI};
use crate::nurbs::b_spline_curve::KnotType;
use crate::nurbs::b_spline_surface::{
    BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData, SurfParamType,
};
use crate::surface::surface::assert_valid::grid_has_non_monotonic_points_to_rounding;
use crate::surface::surface::{Surface, SurfaceKind};

mod certify;
mod convexity;
mod curved;
mod face_plane;
mod graph;
mod kept;
mod qp;
mod saddle;
mod scale;
mod spring;

pub use curved::{no_more_concave, round_end_curvature};
pub use face_plane::{FacePlane, Hom2};
pub use kept::{keep_curved_fills, KeptFills};
pub use spring::{spring_curve, SpringCurve, SpringHalf};

pub use scale::{bisect_thousandths, model_rounds, unequal_radii};
pub use scale::{certified_scale, CertifiedScale};

const OP: &str = "blend::blend_setback";

std::thread_local! {
    /// The stop flag of the search attempt this thread works on ([`with_attempt_stop`]).
    static ATTEMPT_STOP: core::cell::RefCell<Option<std::sync::Arc<core::sync::atomic::AtomicBool>>> =
        const { core::cell::RefCell::new(None) };
}

/// `f` with `stop` as this thread's attempt stop flag ([`attempt_stopped`]), the one before
/// put back after. [`certified_scale`]'s search runs an attempt it may not need so (a
/// node of its look-ahead whose ancestors' verdicts have turned the path away from it): the
/// attempt's programmes and degrees poll the flag and give up with
/// [`SolidError::Cancelled`], an answer nobody reads.
pub(crate) fn with_attempt_stop<R>(
    stop: std::sync::Arc<core::sync::atomic::AtomicBool>,
    f: impl FnOnce() -> R,
) -> R {
    /// Puts the flag before back when dropped: on return and on a panic out of `f` alike, so
    /// a later fill on this thread never reads a stopped attempt's flag.
    struct Restore(Option<std::sync::Arc<core::sync::atomic::AtomicBool>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0.take();
            ATTEMPT_STOP.with(|s| *s.borrow_mut() = before);
        }
    }
    let _restore = Restore(ATTEMPT_STOP.with(|s| s.replace(Some(stop))));
    f()
}

/// Whether this thread's attempt has been told to stop ([`with_attempt_stop`]); false where
/// no attempt flag is set (every fill but a look-ahead attempt of the scale search).
pub(crate) fn attempt_stopped() -> bool {
    ATTEMPT_STOP.with(|s| {
        s.borrow()
            .as_ref()
            .is_some_and(|f| f.load(core::sync::atomic::Ordering::Relaxed))
    })
}

/// The error of an attempt told to stop ([`attempt_stopped`]).
fn attempt_stop_error() -> SolidError {
    SolidError::Cancelled {
        operation: "blend::blend_setback: a search attempt off the search's path",
    }
}

/// An index or size past a table of the setback fill ([`WHY_TABLE`], status `SM_ERR`): one
/// condition at every index helper and size step of the fill and its child modules. Cold
/// and out of line, so that the helpers ([`el`], [`el_ref`], [`el_mut`]) stay small enough to
/// inline into the fill's coefficient loops.
#[cold]
#[inline(never)]
#[track_caller]
fn past_table() -> SolidError {
    defect(WHY_TABLE)
}

/// The setback fill's tables (its jets, nets, Bernstein and tensor coefficients, programme
/// rows and the per-round and per-face lists) are built at the sizes its order, degrees
/// and round count give, from the canonical B-spline data of its rounds and patches. The
/// indices a caller passes into a list are checked on entry: an edge's faces
/// ([`distances`], `model_rounds`), a fill's faces ([`containment_kept`]). A caller's fill
/// patch need not hold the points a one-span net of its degrees has (a NURBS net built as
/// given does not bound a knot's multiplicity by the degree): where its points are read into
/// such a net ([`containment`]'s plane bound, the curved containment, `first` and `comps`)
/// a count past it is [`CornerInput::FillNotFromSetbackSplit`] instead.
const WHY_TABLE: &str = "an index or size is past a table of the setback fill, though every table is built at the size its order, degrees and round count give, from the canonical B-spline data of its rounds and patches, the indices a caller passes (an edge's faces, a fill's faces) checked on entry and a caller's fill patches' point counts checked where they are read";

/// `round_jets` inserts the round's end parameter to the round's degree (`raise_knot`,
/// which takes a knot within `param_tol` as that knot) once the end is checked inside the
/// rails' interval, so a knot within `param_tol` of it is there, with one before it when
/// the corner lies above the end.
const WHY_END_KNOT: &str = "a round's end parameter is a knot of its rails once raise_knot has inserted it to the round's degree, with a knot before it when the corner lies above it, the end checked inside the rails' interval just before";

/// The setback corner's construction has no result at `step` for its geometry
/// ([`BlendFailure::CornerUnbuildable`], status `SM_ERR`), with no reason given.
#[track_caller]
fn corner_step(step: CornerStep) -> SolidError {
    SolidError::blend(OP, BlendFailure::CornerUnbuildable(step))
}

/// A defect of the setback corner (`why`: why no caller reaches it), status `SM_ERR`.
#[track_caller]
fn defect(why: &'static str) -> SolidError {
    SolidError::blend(OP, BlendFailure::Defect { why })
}

/// [`defect`] with the `SM_ERR_NULL_POINTER` status of the `NER` it replaces.
#[track_caller]
fn missing_defect(why: &'static str) -> SolidError {
    Failure::new(OP, BlendFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// A fill given to [`containment`] or [`containment_kept`] that is not one [`fill_hole`]
/// builds ([`CornerInput::FillNotFromSetbackSplit`], status `SM_ERR`): the functions are
/// public and take the fill as it is.
#[track_caller]
fn fill_not_from_split() -> SolidError {
    SolidError::blend(
        OP,
        BlendFailure::CornerInputInvalid {
            input: CornerInput::FillNotFromSetbackSplit,
            entity: None,
        },
    )
}

/// An ease of the setback corner that stops at `stop` ([`BlendFailure::EaseNotBuilt`],
/// status `SM_ERR`).
#[track_caller]
fn ease_stop(stop: EaseStop) -> SolidError {
    SolidError::blend(OP, BlendFailure::EaseNotBuilt(stop))
}

/// [`fill_hole_counted`] refuses an order other than 1 or 2, and its rounds' jets are taken
/// to at most 2 and hold a row per order.
const WHY_ORDER: &str =
    "the setback fill's order, checked on entry, is 1 or 2, and its jets are taken to it";
/// [`affine_solutions`]'s one caller sizes `b` with a row per row of `A`, and the pivot row
/// is one of them.
const WHY_PIVOT: &str =
    "the setback fill's conditions give b one entry per row of A, and the pivot row is one of those rows";

// ---- the ease of a round into another section before its setback ----------------------

/// `SmEaseRamp`: a stretch of a fillet surface's rail parameter over which its sections ease:
/// `w = 0` at `from` (the round's own section), `w = 1` at `to` (the curvature-continuous
/// one), by the C2 law `w(s) = 10 s^3 - 15 s^4 + 6 s^5` (its Bernstein coefficients
/// `0, 0, 0, 1, 1, 1`), which is flat to second order at both ends; `w` stays 1 beyond `to`.
#[derive(Debug, Clone, Copy)]
pub struct EaseRamp {
    /// Where `w = 0`: the round's own section (`m_dFrom`).
    pub from: f64,
    /// Where `w = 1`: the section eased into (`m_dTo`).
    pub to: f64,
}

fn at(v: &[f64], i: usize) -> Result<f64> {
    v.get(i).copied().ok_or_else(past_table)
}

fn put(v: &mut [f64], i: usize, x: f64) -> Result<()> {
    *v.get_mut(i).ok_or_else(past_table)? = x;
    Ok(())
}

/// `sm_SplitBezier`: the Bezier coefficients `coef` (degree `coef.len() - 1`) split at `t`
/// by de Casteljau: the left part on `[0, t]`, the right on `[t, 1]`.
fn split_bezier(coef: &[f64], t: f64) -> Result<(Vec<f64>, Vec<f64>)> {
    let n = coef.len().checked_sub(1).ok_or_else(past_table)?;
    let mut work = coef.to_vec();
    let mut left = coef.to_vec();
    let mut right = coef.to_vec();
    put(&mut left, 0, at(&work, 0)?)?;
    put(&mut right, n, at(&work, n)?)?;
    for k in 1..=n {
        for j in 0..=(n - k) {
            let x = (1.0 - t) * at(&work, j)? + t * at(&work, j + 1)?;
            put(&mut work, j, x)?;
        }
        put(&mut left, k, at(&work, 0)?)?;
        put(&mut right, n - k, at(&work, n - k)?)?;
    }
    Ok((left, right))
}

/// `sm_RestrictBezier`: the Bernstein coefficients on `[s0, s1]` (`0 <= s0 < s1 <= 1`) of the
/// polynomial whose coefficients on `[0, 1]` are `coef`: its part left of `s1`, then that
/// part's right of `s0 / s1`.
fn restrict_bezier(coef: &mut Vec<f64>, s0: f64, s1: f64) -> Result<()> {
    let (left, _) = split_bezier(coef, s1)?;
    let (_, right2) = split_bezier(&left, if s1 > 0.0 { s0 / s1 } else { 0.0 })?;
    *coef = right2;
    Ok(())
}

/// `sm_EaseLawOnSpan`: the law's Bernstein coefficients (degree 5) on the span `[a, b]` of the
/// rail parameter, given the ramps: on a span inside one ramp its smoothstep restricted
/// there; elsewhere the constant `w` is 1 on the side of a ramp's `to`, 0 on the side of its
/// `from`, the largest over the ramps. A span where two ramps disagree (one easing, another
/// already 1) is refused (`SM_ERR`).
fn ease_law_on_span(ramps: &[EaseRamp], a: f64, b: f64) -> Result<Vec<f64>> {
    let mut coef = vec![0.0; 6];
    let mut constant = 0.0;
    let mut easing = false;
    let m = 0.5 * (a + b);
    for ramp in ramps {
        let lo = ramp.from.min(ramp.to);
        let hi = ramp.from.max(ramp.to);
        let rising = ramp.from < ramp.to;
        if m > lo && m < hi {
            if easing {
                return Err(ease_stop(EaseStop::RampsOverlap)); // two ramps over one span
            }
            easing = true;
            let mut ramp_coef: Vec<f64> = (0..6)
                .map(|i| if (i >= 3) == rising { 1.0 } else { 0.0 })
                .collect();
            restrict_bezier(&mut ramp_coef, (a - lo) / (hi - lo), (b - lo) / (hi - lo))?;
            coef = ramp_coef;
        } else {
            let beyond_to = if rising { m >= hi } else { m <= lo };
            if beyond_to {
                constant = 1.0;
            }
        }
    }
    if easing {
        if constant != 0.0 {
            // a ramp easing where another is already through
            return Err(ease_stop(EaseStop::RampsOverlap));
        }
        return Ok(coef);
    }
    coef.fill(constant);
    Ok(coef)
}

/// `sm_Binomial`: `n` choose `k` as a double, by the running product.
fn binomial(n: usize, k: usize) -> Result<f64> {
    let mut d = 1.0;
    for i in 1..=k {
        let top = (n + i).checked_sub(k).ok_or_else(past_table)?;
        d = d * top as f64 / i as f64;
    }
    Ok(d)
}

/// `sm_RaiseKnot`: inserts into `surf`, in direction `dir`, the knot `knot` up to
/// multiplicity `mult` (counting knots within `tol` of it as the same).
fn raise_knot(
    surf: &mut BSplineSurface,
    dir: SurfParamType,
    knot: f64,
    mult: usize,
    tol: f64,
) -> Result<()> {
    let canonical = surf.canonical()?;
    let (knots, mults) = if dir == SurfParamType::U {
        (&canonical.u_knots, &canonical.u_multiplicities)
    } else {
        (&canonical.v_knots, &canonical.v_multiplicities)
    };
    let mut have = 0;
    let mut knot = knot;
    for (i, &existing) in knots.iter().enumerate() {
        if (existing - knot).abs() <= tol {
            have = mults.get(i).copied().ok_or_else(past_table)?;
            knot = existing;
        }
    }
    if have < mult {
        surf.insert_one_knot(knot, mult - have, dir)?;
    }
    Ok(())
}

/// The interval of `domain` in `dir` (u for [`SurfParamType::U`], else v).
pub fn interval_in(domain: &Extent2d, dir: SurfParamType) -> crate::geom::extent1d::Extent1d {
    if dir == SurfParamType::U {
        domain.u_interval()
    } else {
        domain.v_interval()
    }
}

/// The UV point at `along` in the rails' direction `dir` and `across` in the other.
pub fn uv_at(dir: SurfParamType, along: f64, across: f64) -> Point2 {
    if dir == SurfParamType::U {
        Point2::new(along, across)
    } else {
        Point2::new(across, along)
    }
}

/// `SmBlendSetback::EaseSurface` (the fork's `sm_EaseSurface`, moved here unchanged): the
/// surface whose sections ease from `from`'s to `to`'s over the ramps along `along`, the
/// rails' direction, in which both run over the same interval with the same rail parameter: `P = (1 - w) From + w To` in homogeneous coordinates, `w` the C2 law,
/// so `P` is `From` to second order where `w` is 0 and `To` where it is 1. Exact: both
/// surfaces are raised to common degrees and knots, put in Bezier form along the rails, and
/// each span's net multiplied by the law's Bernstein form. The span ends keep their knots at
/// the new degree's multiplicity.
///
/// # Errors
/// `SM_ERR` where the fork `SER(SM_ERR)`s, each an [`EaseStop`]
/// ([`BlendFailure::EaseNotBuilt`]): other rail intervals, a turned `to` that does not
/// turn, a ramp end outside the surface, nets that do not match, an interior knot below full
/// multiplicity, two ramps over one span or a weight not above `SM_EFF_ZERO`; those of the
/// surface operations.
#[allow(clippy::too_many_lines)] // one fork routine
pub fn ease_surface(
    from: &BSplineSurface,
    to: &BSplineSurface,
    along: SurfParamType,
    ramps: &[EaseRamp],
) -> Result<BSplineSurface> {
    let across = if along == SurfParamType::U {
        SurfParamType::V
    } else {
        SurfParamType::U
    };
    let (a, b) = ease_prologue(
        EaseSide::Net(Box::new(from.clone())),
        EaseSide::Net(Box::new(to.clone())),
        along,
        across,
    )?;
    ease_nets(a, b, along, across, ramps)
}

/// [`ease_surface`] of two fillet surfaces that may be the fork's procedural blends
/// (`SmProceduralBlend`): the fork's `EaseSurface`
/// takes them as `SmBSplineSurface`s, and its copies' `Reparameterize`, `Reverse` and
/// `EvaluatePoint` are a blend's own (its map follows, its points are its
/// definition's); the ease itself is made of the nets. Surfaces that are not blends go
/// through [`ease_surface`] on their B-spline parts, as before.
///
/// # Errors
///
/// Those of [`ease_surface`]; `SM_ERR_NULL_POINTER` for a surface with no B-spline part.
pub fn ease_surface_of(
    k: &Kernel,
    from: &Surface,
    to: &Surface,
    along: SurfParamType,
    ramps: &[EaseRamp],
) -> Result<BSplineSurface> {
    let part = |s: &Surface| -> Result<BSplineSurface> {
        Ok(nurb_form(k, s)?
            .ok_or_else(|| {
                SolidError::blend(
                    OP,
                    BlendFailure::EaseGeometryNotBSpline(
                        crate::error::blend::EaseGeometry::RoundSurface,
                    ),
                )
            })?
            .into_owned())
    };
    let blend = |s: &Surface| matches!(s.kind(), SurfaceKind::ProceduralBlend(_));
    if !blend(from) && !blend(to) {
        return ease_surface(&part(from)?, &part(to)?, along, ramps);
    }
    let across = if along == SurfParamType::U {
        SurfParamType::V
    } else {
        SurfParamType::U
    };
    // (crFrom.Copy, crTo.Copy: a blend's copy keeps its definition)
    let side = |s: &Surface| -> Result<EaseSide<'_>> {
        Ok(if blend(s) {
            EaseSide::Blend(k, Box::new(s.copy(k)?))
        } else {
            EaseSide::Net(Box::new(part(s)?))
        })
    };
    let (a, b) = ease_prologue(side(from)?, side(to)?, along, across)?;
    ease_nets(a, b, along, across, ramps)
}

/// A surface `EaseSurface` orients: a B-spline, or a procedural blend whose
/// reparametrization, reversal and points are its own.
enum EaseSide<'k> {
    /// An `SmBSplineSurface` (or the B-spline part of an analytic one).
    Net(Box<BSplineSurface>),
    /// The fork's `SmProceduralBlend`.
    Blend(&'k Kernel, Box<Surface>),
}

impl EaseSide<'_> {
    fn natural_uv_domain(&self) -> Result<Extent2d> {
        match self {
            Self::Net(b) => Ok(b.natural_uv_domain()),
            Self::Blend(k, s) => s.natural_uv_domain_with_nurb(k),
        }
    }

    fn reparameterize(&mut self, domain: &Extent2d) -> Result<()> {
        match self {
            Self::Net(b) => b.reparameterize(domain),
            Self::Blend(k, s) => s.reparameterize(k, domain),
        }
    }

    fn reverse(&mut self, dir: SurfParamType) -> Result<()> {
        match self {
            Self::Net(b) => b.reverse(dir),
            Self::Blend(k, s) => s.reverse(k, dir),
        }
    }

    fn evaluate_point(&self, uv: Point2) -> Result<Point3> {
        match self {
            Self::Net(b) => b.evaluate_point(uv),
            Self::Blend(k, s) => s.evaluate_point(k, uv),
        }
    }

    /// The net the ease is made of.
    fn into_net(self) -> Result<BSplineSurface> {
        match self {
            Self::Net(b) => Ok(*b),
            Self::Blend(_, s) => match s.into_kind() {
                SurfaceKind::ProceduralBlend(pb) => Ok(pb.net),
                _ => Err(missing_defect(
                    "a blend side is made only of a procedural blend, and its copy keeps its kind",
                )),
            },
        }
    }
}

/// `EaseSurface`'s first block: `to` on `from`'s domain, turned across when it runs the
/// other way; returns the two nets.
fn ease_prologue(
    a: EaseSide<'_>,
    mut b: EaseSide<'_>,
    along: SurfParamType,
    across: SurfParamType,
) -> Result<(BSplineSurface, BSplineSurface)> {
    // the same domain: along, the rail parameter in both; across, crFrom's
    let dom_a = a.natural_uv_domain()?;
    let dom_b = b.natural_uv_domain()?;
    let along_a = interval_in(&dom_a, along);
    let along_b = interval_in(&dom_b, along);
    let param_tol = 1.0e-9 * (1.0 + along_a.length());
    if (along_a.min() - along_b.min()).abs() > param_tol
        || (along_a.max() - along_b.max()).abs() > param_tol
    {
        return Err(ease_stop(EaseStop::RailIntervalsDiffer));
    }
    let across_a = interval_in(&dom_a, across);
    let new_b = Extent2d::from_points(
        uv_at(along, along_a.min(), across_a.min()),
        uv_at(along, along_a.max(), across_a.max()),
    );
    b.reparameterize(&new_b)?;
    // the same rail at the across direction's start in both: crTo's turned if it runs the
    // other way
    {
        let t = along_a.evaluate(0.5);
        let at0 = uv_at(along, t, across_a.min());
        let at1 = uv_at(along, t, across_a.max());
        let a0 = a.evaluate_point(at0)?;
        let b0 = b.evaluate_point(at0)?;
        let b1 = b.evaluate_point(at1)?;
        if a0.distance(b1) < a0.distance(b0) {
            b.reverse(across)?;
            b.reparameterize(&new_b)?;
            let now = b.evaluate_point(at0)?;
            if now.distance(b1) > 1.0e-9 * (1.0 + b0.distance(b1)) {
                return Err(ease_stop(EaseStop::TurnedSurfaceNotTurned));
            }
        }
    }

    Ok((a.into_net()?, b.into_net()?))
}

/// The rest of `EaseSurface`, on the two nets.
fn ease_nets(
    mut a: BSplineSurface,
    mut b: BSplineSurface,
    along: SurfParamType,
    across: SurfParamType,
    ramps: &[EaseRamp],
) -> Result<BSplineSurface> {
    // (the prologue's, from `a`, which it does not change)
    let along_a = interval_in(&a.natural_uv_domain(), along);
    let param_tol = 1.0e-9 * (1.0 + along_a.length());

    // common degrees, the law's 5 added along
    let along_deg = a.degree(along).max(b.degree(along));
    let across_deg = a.degree(across).max(b.degree(across));
    for s in [&mut a, &mut b] {
        if s.degree(along) < along_deg {
            s.degree_elevate(along, along_deg)?;
        }
        if s.degree(across) < across_deg {
            s.degree_elevate(across, across_deg)?;
        }
    }

    // common knots: each surface gets the other's; along, every knot and the ramps' ends
    // raised to the degree (Bezier form)
    for pass in 0..2 {
        let other = if pass == 0 {
            b.canonical()?
        } else {
            a.canonical()?
        };
        let s = if pass == 0 { &mut a } else { &mut b };
        let inner = |n: usize| 1..n.saturating_sub(1);
        for i in inner(other.u_knots.len()) {
            let knot = at(&other.u_knots, i)?;
            let mult = other
                .u_multiplicities
                .get(i)
                .copied()
                .ok_or_else(past_table)?;
            raise_knot(s, SurfParamType::U, knot, mult, param_tol)?;
        }
        for i in inner(other.v_knots.len()) {
            let knot = at(&other.v_knots, i)?;
            let mult = other
                .v_multiplicities
                .get(i)
                .copied()
                .ok_or_else(past_table)?;
            raise_knot(s, SurfParamType::V, knot, mult, param_tol)?;
        }
    }
    for s in [&mut a, &mut b] {
        for ramp in ramps {
            for d in [ramp.from, ramp.to] {
                // a ramp ends inside the surface or on its end (the setback, where the trace
                // stopped)
                if d < along_a.min() - param_tol || d > along_a.max() + param_tol {
                    return Err(ease_stop(EaseStop::RampPastSurface));
                }
                if d > along_a.min() + param_tol && d < along_a.max() - param_tol {
                    raise_knot(s, along, d, along_deg, param_tol)?;
                }
            }
        }
    }
    for s in [&mut a, &mut b] {
        let canonical = s.canonical()?;
        let knots = if along == SurfParamType::U {
            canonical.u_knots
        } else {
            canonical.v_knots
        };
        for i in 1..knots.len().saturating_sub(1) {
            raise_knot(s, along, at(&knots, i)?, along_deg, param_tol)?;
        }
    }

    // the two nets, which now have the same structure
    let ca = a.canonical()?;
    let cb = b.canonical()?;
    if ca.u_degree != cb.u_degree
        || ca.v_degree != cb.v_degree
        || ca.control_points.len() != cb.control_points.len()
        || ca.u_knots.len() != cb.u_knots.len()
        || ca.v_knots.len() != cb.v_knots.len()
    {
        return Err(ease_stop(EaseStop::NetsNotOneStructure));
    }
    for (i, (&ka, &kb)) in ca.u_knots.iter().zip(&cb.u_knots).enumerate() {
        if ca.u_multiplicities.get(i) != cb.u_multiplicities.get(i) || (ka - kb).abs() > param_tol {
            return Err(ease_stop(EaseStop::NetsNotOneStructure));
        }
    }
    for (i, (&ka, &kb)) in ca.v_knots.iter().zip(&cb.v_knots).enumerate() {
        if ca.v_multiplicities.get(i) != cb.v_multiplicities.get(i) || (ka - kb).abs() > param_tol {
            return Err(ease_stop(EaseStop::NetsNotOneStructure));
        }
    }
    let rational = !ca.weights.is_empty() || !cb.weights.is_empty();
    let (along_knots, along_mult, across_knots, across_mult) = if along == SurfParamType::U {
        (
            &ca.u_knots,
            &ca.u_multiplicities,
            &ca.v_knots,
            &ca.v_multiplicities,
        )
    } else {
        (
            &ca.v_knots,
            &ca.v_multiplicities,
            &ca.u_knots,
            &ca.u_multiplicities,
        )
    };
    let spans = along_knots.len().checked_sub(1).ok_or_else(past_table)?;
    let across_count = across_mult
        .iter()
        .sum::<usize>()
        .checked_sub(across_deg + 1)
        .ok_or_else(past_table)?;
    let along_count = spans * along_deg + 1;
    if along_count * across_count != ca.control_points.len() {
        return Err(ease_stop(EaseStop::NetsNotOneStructure));
    }
    for i in 1..spans {
        if along_mult.get(i).copied() != Some(along_deg) {
            return Err(ease_stop(EaseStop::NetsNotOneStructure));
        }
    }
    // the homogeneous control point [along i][across j] of a net (U-major lists)
    let homog = |pts: &[Point3], w: &[f64], i: usize, j: usize| -> Result<[f64; 4]> {
        let k = if along == SurfParamType::U {
            i * across_count + j
        } else {
            j * along_count + i
        };
        let w = if w.is_empty() { 1.0 } else { at(w, k)? };
        let p = pts.get(k).copied().ok_or_else(past_table)?;
        Ok([p.x * w, p.y * w, p.z * w, w])
    };

    // each span's product with the law
    let p = along_deg;
    let new_deg = p + 5;
    let new_along_count = spans * new_deg + 1;
    let mut net = vec![0.0; new_along_count * across_count * 4];
    for k in 0..spans {
        let w = ease_law_on_span(ramps, at(along_knots, k)?, at(along_knots, k + 1)?)?;
        for j in 0..across_count {
            for m in 0..=new_deg {
                let mut h = [0.0; 4];
                let i_min = m.saturating_sub(5);
                let i_max = p.min(m);
                for i in i_min..=i_max {
                    let l = m - i;
                    let beta = binomial(p, i)? * binomial(5, l)? / binomial(new_deg, m)?;
                    let ha = homog(&ca.control_points, &ca.weights, k * p + i, j)?;
                    let hb = homog(&cb.control_points, &cb.weights, k * p + i, j)?;
                    let wl = at(&w, l)?;
                    for c in 0..4 {
                        let (ha_c, hb_c) = (
                            ha.get(c).copied().ok_or_else(past_table)?,
                            hb.get(c).copied().ok_or_else(past_table)?,
                        );
                        let hc = h.get_mut(c).ok_or_else(past_table)?;
                        *hc += beta * ((1.0 - wl) * ha_c + wl * hb_c);
                    }
                }
                let row = k * new_deg + m;
                for (c, &hc) in h.iter().enumerate() {
                    put(&mut net, (row * across_count + j) * 4 + c, hc)?;
                }
            }
        }
    }

    // the eased surface, back in Euclidean form
    let mut new_pts = vec![Point3::new(0.0, 0.0, 0.0); new_along_count * across_count];
    let mut new_weights = if rational {
        vec![1.0; new_along_count * across_count]
    } else {
        Vec::new()
    };
    for i in 0..new_along_count {
        for j in 0..across_count {
            let base = (i * across_count + j) * 4;
            let h = [
                at(&net, base)?,
                at(&net, base + 1)?,
                at(&net, base + 2)?,
                at(&net, base + 3)?,
            ];
            if !(h[3] > EFF_ZERO) {
                return Err(ease_stop(EaseStop::EasedWeightNotPositive));
            }
            let k = if along == SurfParamType::U {
                i * across_count + j
            } else {
                j * new_along_count + i
            };
            *new_pts.get_mut(k).ok_or_else(past_table)? =
                Point3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]);
            if rational {
                put(&mut new_weights, k, h[3])?;
            }
        }
    }
    let new_along_mult: Vec<usize> = (0..=spans)
        .map(|i| {
            if i == 0 || i == spans {
                new_deg + 1
            } else {
                new_deg
            }
        })
        .collect();
    let weights = if rational {
        Some(new_weights.as_slice())
    } else {
        None
    };
    let data = if along == SurfParamType::U {
        CanonicalSurfaceData {
            u_degree: new_deg,
            v_degree: across_deg,
            control_points: &new_pts,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &new_along_mult,
            v_multiplicities: across_mult,
            u_knots: along_knots,
            v_knots: across_knots,
            knot_type: KnotType::Unspecified,
            weights,
            uv_domain: None,
        }
    } else {
        CanonicalSurfaceData {
            u_degree: across_deg,
            v_degree: new_deg,
            control_points: &new_pts,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: across_mult,
            v_multiplicities: &new_along_mult,
            u_knots: across_knots,
            v_knots: along_knots,
            knot_type: KnotType::Unspecified,
            weights,
            uv_domain: None,
        }
    };
    BSplineSurface::create_canonical(&data)
}

// ---- the setback distances ------------------------------------------------------------

/// `smos_Max`: the larger, `b` when they compare false (NaN).
/// `smos_Max` on sizes.
fn smax_usize(a: usize, b: usize) -> usize {
    if a > b {
        a
    } else {
        b
    }
}

fn smax(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// `smos_Min`: the smaller, `b` when they compare false (NaN).
fn smin(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// An element of a slice, [`past_table`] past its end.
#[inline]
fn el<T: Copy>(v: &[T], i: usize) -> Result<T> {
    v.get(i).copied().ok_or_else(past_table)
}

/// A reference to an element of a slice, [`past_table`] past its end.
#[inline]
fn el_ref<T>(v: &[T], i: usize) -> Result<&T> {
    v.get(i).ok_or_else(past_table)
}

/// A mutable reference to an element of a slice, [`past_table`] past its end.
#[inline]
fn el_mut<T>(v: &mut [T], i: usize) -> Result<&mut T> {
    v.get_mut(i).ok_or_else(past_table)
}

/// Why the setback corner refused, or the failure of a call it made (`SM_SB_FAIL`: the
/// status the fork returns and the reason it leaves in `Fill::m_pReason` or `*ppReason`).
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    /// The status: `SM_ERR_INVALID_INPUT` ([`SolidError::InvalidInput`], with the reason) or
    /// `SM_ERR` for a refusal; that of the call for a failure of one (`SER`, `NER`).
    pub error: SolidError,
    /// The refusal's reason; `None` for the failure of a call (the fork leaves it `NULL`).
    pub reason: Option<&'static str>,
}

impl From<SolidError> for Refusal {
    fn from(error: SolidError) -> Self {
        Self {
            error,
            reason: None,
        }
    }
}

impl Refusal {
    /// `SM_SB_FAIL(.., SM_ERR_INVALID_INPUT, reason)`.
    fn invalid(reason: &'static str) -> Self {
        Self {
            error: SolidError::invalid_input(OP, reason),
            reason: Some(reason),
        }
    }

    /// `SM_SB_FAIL(.., SM_ERR, reason)` where the corner's construction has no result for
    /// its geometry (`step`, [`BlendFailure::CornerUnbuildable`]); the reason is kept.
    fn unbuildable(step: CornerStep, reason: &'static str) -> Self {
        Self {
            error: SolidError::blend(OP, BlendFailure::CornerUnbuildable(step)),
            reason: Some(reason),
        }
    }
}

/// `SmBlendSetback::Kind`: what a face at the corner is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FaceKind {
    /// `SM_SB_PLANE`: a plane through the face's point, its normal the face's.
    #[default]
    Plane,
    /// `SM_SB_CYLINDER`: about the axis through the face's point along its unit axis, of
    /// its radius.
    Cylinder,
    /// `SM_SB_CONE`: about the axis through the face's point along its unit axis, of radius
    /// `radius + slope h` at `h` along the axis.
    Cone,
    /// `SM_SB_SPHERE`: about the face's point, of its radius.
    Sphere,
}

/// `SmBlendSetback::Face`: a face at the corner, a plane through `point`, `normal` its unit
/// normal out of the material; or a natural quadric ([`FaceKind`]): a cylinder or cone about
/// the axis through `point` along the unit `axis`, of `radius` there and `radius + slope h`
/// at `h` along the axis (a cylinder's slope 0), or a sphere about `point` of `radius`;
/// `side` `+1` where the material is inside it, `-1` outside. (`normal` is a curved face's
/// normal out of the material at the corner's vertex.)
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Face {
    /// A point of the plane; a quadric's axis point or centre (`m_sPoint`).
    pub point: Point3,
    /// Its unit normal out of the material (`m_sNormal`; a quadric's at the vertex).
    pub normal: Vec3,
    /// What it is (`m_eKind`).
    pub kind: FaceKind,
    /// A cylinder's or cone's unit axis (`m_sAxis`).
    pub axis: Vec3,
    /// A quadric's radius at `point` (`m_dRadius`).
    pub radius: f64,
    /// A cone's change of radius along its axis (`m_dSlope`).
    pub slope: f64,
    /// `+1` where the material is inside the quadric, `-1` outside (`m_dSide`).
    pub side: f64,
}

impl Default for Face {
    /// The fork's member initialisers: a plane, the axis `(0, 0, 1)`, radius and slope 0,
    /// side `+1`.
    fn default() -> Self {
        Self {
            point: Point3::ZERO,
            normal: Vec3::ZERO,
            kind: FaceKind::Plane,
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius: 0.0,
            slope: 0.0,
            side: 1.0,
        }
    }
}

impl Face {
    /// A plane through `point`, `normal` its unit normal out of the material.
    #[must_use]
    pub fn plane(point: Point3, normal: Vec3) -> Self {
        Self {
            point,
            normal,
            ..Self::default()
        }
    }

    /// `SmBlendSetback::Distance`: the face's signed distance at `x` (negative in the
    /// material; a cone's in the plane through its axis) and its unit normal out of the
    /// material there (zero on a quadric's centre or axis).
    #[must_use]
    pub fn distance(&self, x: Point3) -> (f64, Vec3) {
        let u = x - self.point;
        match self.kind {
            FaceKind::Plane => (u.dot(self.normal), self.normal),
            FaceKind::Sphere => {
                let len = u.length();
                let n = if len > 0.0 {
                    u * (self.side / len)
                } else {
                    Vec3::ZERO
                };
                (self.side * (len - self.radius), n)
            }
            FaceKind::Cylinder | FaceKind::Cone => {
                let h = u.dot(self.axis);
                let r = u - self.axis * h;
                let rho = r.length();
                let cos = 1.0 / sqrt(1.0 + self.slope * self.slope);
                let sin = self.slope * cos;
                let n = if rho > 0.0 {
                    (r * (cos / rho) - self.axis * sin) * self.side
                } else {
                    Vec3::ZERO
                };
                (self.side * (rho - (self.radius + self.slope * h)) * cos, n)
            }
        }
    }

    /// Whether the face is a natural quadric, not a plane.
    #[must_use]
    pub fn is_curved(&self) -> bool {
        self.kind != FaceKind::Plane
    }
}

/// `SmBlendSetback::Edge`: a rounded edge at the corner, for the setbacks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Edge {
    /// Its unit direction away from the vertex (`m_sAway`).
    pub away: Vec3,
    /// The round's radius there (`m_dRadius`).
    pub radius: f64,
    /// Its two faces, indices into the faces (`m_alFaces`).
    pub faces: [usize; 2],
}

/// What [`distances`] works out, one per edge in the edges' order.
#[derive(Debug, Clone, PartialEq)]
pub struct Setbacks {
    /// Each edge's setback (`rvSetbacks`).
    pub setbacks: Vec<f64>,
    /// Each edge's least setback (`*pvLeast`).
    pub least: Vec<f64>,
}

/// The setback just past rails that cross `least` along an edge from its corner: a millionth
/// of `least` past it (of a unit, below one). A setback at the crossing leaves the rails
/// crossing at their ends, with no corner region between them, and the corner's graph finds
/// the crossing from the rails as traced, to their accuracy: one a millionth past it is the
/// least to try for a corner refused as short of the crossing.
#[must_use]
pub fn past_crossing(least: f64) -> f64 {
    least + 1.0e-6 * least.abs().max(1.0)
}

/// `SmBlendSetback::Distances`: each edge's setback, the owner's rule: the larger of `1.5 r`
/// and its least setback plus `0.25 r`. Its least setback is the farthest along it, over its
/// two faces, that its rail crosses the rail of the other edge on that face: a round between
/// planes whose normals are `psi` apart has its rails `r tan(psi / 2)` from its edge, and on a
/// face where edges i, j meet at the angle `alpha`, rails `d_i`, `d_j` from them cross
/// `(d_j + d_i cos alpha) / sin alpha` along edge i.
///
/// # Errors
/// [`Refusal`] with `SM_ERR_INVALID_INPUT` and its reason: an edge whose faces are not two of
/// the faces given or whose radius is not positive and finite, a face not shared by exactly
/// two of the edges, two edges along one line on a face.
pub fn distances(faces: &[Face], edges: &[Edge]) -> core::result::Result<Setbacks, Refusal> {
    let lf = faces.len();
    let le = edges.len();
    // each edge's rail distance from it, the same on both its faces (a round between planes)
    let mut rail = vec![0.0; le];
    for (i, e) in edges.iter().enumerate() {
        let [f0, f1] = e.faces;
        if !(e.radius > 0.0) || !e.radius.is_finite() || f0 >= lf || f1 >= lf || f0 == f1 {
            return Err(Refusal::invalid(
                "SmBlendSetback: an edge needs a positive radius and two of the faces given",
            ));
        }
        let cos = smax(
            -1.0,
            smin(
                1.0,
                el_ref(faces, f0)?.normal.dot(el_ref(faces, f1)?.normal),
            ),
        );
        *el_mut(&mut rail, i)? = e.radius * det::tan(0.5 * det::acos(cos));
    }
    let mut least = vec![0.0; le];
    for f in 0..lf {
        let beside: Vec<usize> = edges
            .iter()
            .enumerate()
            .filter(|(_, e)| e.faces[0] == f || e.faces[1] == f)
            .map(|(i, _)| i)
            .collect();
        let (Some(&i), Some(&j), 2) = (beside.first(), beside.get(1), beside.len()) else {
            return Err(Refusal::invalid(
                "SmBlendSetback: a face at the corner must lie between exactly two of its rounded edges",
            ));
        };
        let cos = smax(
            -1.0,
            smin(1.0, el_ref(edges, i)?.away.dot(el_ref(edges, j)?.away)),
        );
        let sin = sqrt(smax(0.0, 1.0 - cos * cos));
        if !(sin > 1.0e-9) {
            return Err(Refusal::invalid(
                "SmBlendSetback: two edges on a face run along one line",
            ));
        }
        let (rail_i, rail_j) = (el(&rail, i)?, el(&rail, j)?);
        let least_i = el_mut(&mut least, i)?;
        *least_i = smax(*least_i, (rail_j + rail_i * cos) / sin);
        let least_j = el_mut(&mut least, j)?;
        *least_j = smax(*least_j, (rail_i + rail_j * cos) / sin);
    }
    let mut setbacks = Vec::with_capacity(le);
    for (e, &l) in edges.iter().zip(&least) {
        let r = e.radius;
        setbacks.push(smax(1.5 * r, l + 0.25 * r));
    }
    Ok(Setbacks { setbacks, least })
}

// ---- the hole's fill ------------------------------------------------------------------

/// `sm_SbH`: a point in homogeneous coordinates `(x w, y w, z w, w)`.
type Hom = [f64; 4];

/// `sm_SbZero`.
const HOM_ZERO: Hom = [0.0; 4];

/// `sm_SbAxpy`: `y + s x`.
fn axpy(y: &Hom, s: f64, x: &Hom) -> Hom {
    let mut h = *y;
    for (hc, xc) in h.iter_mut().zip(x) {
        *hc += s * xc;
    }
    h
}

/// The Euclidean point of a homogeneous one.
fn euclid(h: &Hom) -> Point3 {
    Point3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])
}

/// `sm_SbB`: Bernstein coefficients of a polynomial on `[0, 1]` (degree `len - 1`).
type Bern = Vec<f64>;

/// `sm_SbMul`: the product of two Bernstein polynomials.
fn bern_mul(a: &[f64], b: &[f64]) -> Result<Bern> {
    let p = a.len().checked_sub(1).ok_or_else(past_table)?;
    let q = b.len().checked_sub(1).ok_or_else(past_table)?;
    let mut c = vec![0.0; p + q + 1];
    for (i, &ai) in a.iter().enumerate() {
        for (j, &bj) in b.iter().enumerate() {
            let f = binomial(p, i)? * binomial(q, j)? / binomial(p + q, i + j)?;
            *el_mut(&mut c, i + j)? += f * ai * bj;
        }
    }
    Ok(c)
}

/// `sm_SbElevate`: raised to degree `deg` (at least its own).
fn bern_elevate(a: &[f64], deg: usize) -> Result<Bern> {
    let mut a = a.to_vec();
    loop {
        let p = a.len().checked_sub(1).ok_or_else(past_table)?;
        if p >= deg {
            return Ok(a);
        }
        let mut b = vec![0.0; p + 2];
        *el_mut(&mut b, 0)? = el(&a, 0)?;
        *el_mut(&mut b, p + 1)? = el(&a, p)?;
        for i in 1..=p {
            *el_mut(&mut b, i)? = (i as f64 / (p + 1) as f64) * el(&a, i - 1)?
                + (1.0 - i as f64 / (p + 1) as f64) * el(&a, i)?;
        }
        a = b;
    }
}

/// `sm_SbT`: tensor-product Bernstein coefficients, degree `(p, q)`, `c[i (q + 1) + j]`.
#[derive(Debug, Clone, Default)]
struct Tensor {
    p: usize,
    q: usize,
    c: Vec<f64>,
}

/// `sm_SbTMul`: the product of two tensor-product Bernstein polynomials.
fn tensor_mul(a: &Tensor, b: &Tensor) -> Result<Tensor> {
    let (cp, cq) = (a.p + b.p, a.q + b.q);
    let mut c = vec![0.0; (cp + 1) * (cq + 1)];
    for i in 0..=a.p {
        for j in 0..=a.q {
            for k in 0..=b.p {
                for l in 0..=b.q {
                    let f = binomial(a.p, i)? * binomial(b.p, k)? / binomial(cp, i + k)?
                        * binomial(a.q, j)?
                        * binomial(b.q, l)?
                        / binomial(cq, j + l)?;
                    let x = f * el(&a.c, i * (a.q + 1) + j)? * el(&b.c, k * (b.q + 1) + l)?;
                    *el_mut(&mut c, (i + k) * (cq + 1) + (j + l))? += x;
                }
            }
        }
    }
    Ok(Tensor { p: cp, q: cq, c })
}

/// `sm_SbTElevate`: raised to degree `(lp, lq)`.
fn tensor_elevate(a: &Tensor, lp: usize, lq: usize) -> Result<Tensor> {
    let mut sa = vec![0.0; (lp + 1) * (a.q + 1)];
    for j in 0..=a.q {
        let mut col = vec![0.0; a.p + 1];
        for (i, ci) in col.iter_mut().enumerate() {
            *ci = el(&a.c, i * (a.q + 1) + j)?;
        }
        let col = bern_elevate(&col, lp)?;
        for i in 0..=lp {
            *el_mut(&mut sa, i * (a.q + 1) + j)? = el(&col, i)?;
        }
    }
    let mut c = vec![0.0; (lp + 1) * (lq + 1)];
    for i in 0..=lp {
        let row = sa
            .get(i * (a.q + 1)..(i + 1) * (a.q + 1))
            .ok_or_else(past_table)?;
        let row = bern_elevate(row, lq)?;
        for j in 0..=lq {
            *el_mut(&mut c, i * (lq + 1) + j)? = el(&row, j)?;
        }
    }
    Ok(Tensor { p: lp, q: lq, c })
}

/// `sm_SbBasis`: the Bernstein basis of degree `p` at `t`, and its first and second
/// derivatives.
fn basis(p: usize, t: f64) -> Result<(Vec<f64>, Vec<f64>, Vec<f64>)> {
    // the basis of every degree up to p, by the recurrence
    let mut all: Vec<Vec<f64>> = Vec::with_capacity(p + 1);
    all.push(vec![1.0]);
    for d in 1..=p {
        let prev = el_ref(&all, d - 1)?;
        let mut row = vec![0.0; d + 1];
        for (i, ri) in row.iter_mut().enumerate() {
            let left = if i > 0 { el(prev, i - 1)? } else { 0.0 };
            let here = if i < d { el(prev, i)? } else { 0.0 };
            *ri = t * left + (1.0 - t) * here;
        }
        all.push(row);
    }
    let b0 = el_ref(&all, p)?.clone();
    let mut b1 = vec![0.0; p + 1];
    let mut b2 = vec![0.0; p + 1];
    let dp = p as f64;
    if p >= 1 {
        let prev = el_ref(&all, p - 1)?;
        for (i, b) in b1.iter_mut().enumerate() {
            let left = if i > 0 { el(prev, i - 1)? } else { 0.0 };
            let here = if i < p { el(prev, i)? } else { 0.0 };
            *b = dp * (left - here);
        }
    }
    if p >= 2 {
        let prev = el_ref(&all, p - 2)?;
        for (i, b) in b2.iter_mut().enumerate() {
            let d2 = if i >= 2 { el(prev, i - 2)? } else { 0.0 };
            let d1 = if i >= 1 && i - 1 <= p - 2 {
                el(prev, i - 1)?
            } else {
                0.0
            };
            let d0 = if i <= p - 2 { el(prev, i)? } else { 0.0 };
            *b = dp * (dp - 1.0) * (d2 - 2.0 * d1 + d0);
        }
    }
    Ok((b0, b1, b2))
}

/// `sm_SbNet`: a homogeneous tensor-product Bezier net, `(p + 1) x (q + 1)` points,
/// `pts[i (q + 1) + j]`, i along u.
#[derive(Debug, Clone, Default)]
struct Net {
    p: usize,
    q: usize,
    pts: Vec<Hom>,
}

/// The first three components of a homogeneous point, as a vector.
fn xyz(h: &Hom) -> Vec3 {
    Vec3::new(h[0], h[1], h[2])
}

/// `sm_SbSecond`: the second derivatives `R_uu`, `R_uv`, `R_vv` (Euclidean) at `(u, v)`, one
/// point at a time: [`GaussBases::energy_rows`] takes all its points at once, to these bits.
#[cfg(test)]
fn second(net: &Net, u: f64, v: f64) -> Result<[Vec3; 3]> {
    let (bu, bv) = (basis(net.p, u)?, basis(net.q, v)?);
    let mut h = [HOM_ZERO; 6];
    for i in 0..=net.p {
        for j in 0..=net.q {
            let a = el_ref(&net.pts, i * (net.q + 1) + j)?;
            for (hk, bk) in h.iter_mut().zip(second_products(&bu, &bv, i, j)?) {
                for (hkc, ac) in hk.iter_mut().zip(a) {
                    *hkc += bk * ac;
                }
            }
        }
    }
    Ok(euclidean_second(h))
}

/// A degree's [`basis`] (value, first and second derivatives) at one parameter.
type Basis = (Vec<f64>, Vec<f64>, Vec<f64>);

/// Control point `(i, j)`'s factor in each homogeneous derivative at the point of the bases
/// `u` and `v`: the value, by u, by v, by uu, uv and vv.
fn second_products(
    (u0, u1, u2): &Basis,
    (v0, v1, v2): &Basis,
    i: usize,
    j: usize,
) -> Result<[f64; 6]> {
    let (ui0, ui1, ui2) = (el(u0, i)?, el(u1, i)?, el(u2, i)?);
    let (vj0, vj1, vj2) = (el(v0, j)?, el(v1, j)?, el(v2, j)?);
    Ok([
        ui0 * vj0,
        ui1 * vj0,
        ui0 * vj1,
        ui2 * vj0,
        ui1 * vj1,
        ui0 * vj2,
    ])
}

/// `R_uu`, `R_uv`, `R_vv` from the homogeneous derivatives in [`second_products`]' order.
fn euclidean_second([h0, h1, h2, h3, h4, h5]: [Hom; 6]) -> [Vec3; 3] {
    let w = h0[3];
    let r = xyz(&h0) / w;
    let ru = (xyz(&h1) - r * h1[3]) / w;
    let rv = (xyz(&h2) - r * h2[3]) / w;
    [
        (xyz(&h3) - ru * 2.0 * h1[3] - r * h3[3]) / w,
        (xyz(&h4) - ru * h2[3] - rv * h1[3] - r * h4[3]) / w,
        (xyz(&h5) - rv * 2.0 * h2[3] - r * h5[3]) / w,
    ]
}

/// `sm_SbFirst`: the point and its first derivatives (Euclidean) at `(u, v)`.
/// [`CornerInput::FillNotFromSetbackSplit`] for a net with fewer points than its degrees
/// give: only a caller's fill patch ([`containment_kept`]) can be one, the kernel's nets
/// being built at their size.
fn first(net: &Net, u: f64, v: f64) -> Result<(Vec3, Vec3, Vec3)> {
    let (u0, u1, _) = basis(net.p, u)?;
    let (v0, v1, _) = basis(net.q, v)?;
    let mut h = [HOM_ZERO; 3];
    for i in 0..=net.p {
        for j in 0..=net.q {
            let a = net
                .pts
                .get(i * (net.q + 1) + j)
                .ok_or_else(fill_not_from_split)?;
            let (ui0, ui1, vj0, vj1) = (el(&u0, i)?, el(&u1, i)?, el(&v0, j)?, el(&v1, j)?);
            let [ha, hb, hc] = &mut h;
            for (c, &ac) in a.iter().enumerate() {
                *el_mut(ha, c)? += ui0 * vj0 * ac;
                *el_mut(hb, c)? += ui1 * vj0 * ac;
                *el_mut(hc, c)? += ui0 * vj1 * ac;
            }
        }
    }
    let [h0, h1, h2] = h;
    let w = h0[3];
    let p = xyz(&h0) / w;
    Ok((p, (xyz(&h1) - p * h1[3]) / w, (xyz(&h2) - p * h2[3]) / w))
}

/// A round's homogeneous jets at its end section (`sm_SbRoundJets`'s out-params).
struct RoundJets {
    /// `H[j]` (`j = 0 ..= k`): the across Bezier curve of the j-th derivative by s, the mean
    /// arc length of its rails, columns from its across start, in the section's standard
    /// form across ([`standard_form_across`]).
    h: Vec<Vec<Hom>>,
    /// Its across degree.
    q: usize,
}

/// `sm_SbRoundJets`: a round's homogeneous derivatives along its rails at its end section,
/// to order `k`, by the mean arc length of its rails, and its across degree; the rows in the
/// section's standard form across, so that they are the round's geometry's, not its
/// parametrization's (not the fork's, tangency-labs/solidcore#2697).
fn round_jets(
    kernel: &Kernel,
    round: &Round<'_>,
    k: usize,
) -> core::result::Result<RoundJets, Refusal> {
    let along = round.along;
    if along != SurfParamType::U && along != SurfParamType::V {
        return Err(Refusal::invalid(
            "SmBlendSetback: a round's rails run along u or v",
        ));
    }
    let across = if along == SurfParamType::U {
        SurfParamType::V
    } else {
        SurfParamType::U
    };
    // Copy, then SM_CAST_PTR(SmBSplineSurface, pCopy) (NER): an analytic round's NURB, a
    // procedural blend's net
    let mut s = nurb_form(kernel, round.surface)?
        .ok_or_else(|| {
            Refusal::from(
                Failure::new(
                    OP,
                    BlendFailure::CornerUnbuildable(CornerStep::RoundSurfaceNotBSpline),
                )
                .with_status(SM_ERR_NULL_POINTER)
                .into_error(),
            )
        })?
        .into_owned();
    let p = s.degree(along);
    let dom = s.natural_uv_domain();
    let along_ivl = interval_in(&dom, along);
    let end = round.end;
    let param_tol = 1.0e-12 * (1.0 + along_ivl.length() + end.abs());
    // the round lies below its end when the corner lies above it
    let inside = if round.corner_above {
        end > along_ivl.min() + param_tol && end <= along_ivl.max() + param_tol
    } else {
        end >= along_ivl.min() - param_tol && end < along_ivl.max() - param_tol
    };
    if !inside {
        return Err(Refusal::invalid(
            "SmBlendSetback: a round's end section lies outside its rails' interval",
        ));
    }
    raise_knot(&mut s, along, end, p, param_tol)?;

    let find_end = |knots: &[f64]| knots.iter().position(|&x| !((x - end).abs() > param_tol));
    {
        let canonical = s.canonical()?;
        let knots = if along == SurfParamType::U {
            &canonical.u_knots
        } else {
            &canonical.v_knots
        };
        let ia = find_end(knots).ok_or_else(|| defect(WHY_END_KNOT))?;
        // the span on the round's side, raised to Bezier form at its other end
        let ib = if round.corner_above {
            ia.checked_sub(1).ok_or_else(|| defect(WHY_END_KNOT))?
        } else {
            ia + 1
        };
        let other = el(knots, ib)?;
        raise_knot(&mut s, along, other, p, param_tol)?;
    }
    let canonical = s.canonical()?;
    let (knots, mults, across_knots) = if along == SurfParamType::U {
        (
            &canonical.u_knots,
            &canonical.u_multiplicities,
            &canonical.v_knots,
        )
    } else {
        (
            &canonical.v_knots,
            &canonical.v_multiplicities,
            &canonical.u_knots,
        )
    };
    if across_knots.len() != 2 {
        return Err(Refusal::invalid(
            "SmBlendSetback: a round must be one Bezier span across its rails",
        ));
    }
    let ia = find_end(knots).ok_or_else(|| defect(WHY_END_KNOT))?;
    let row_of = |knot: usize| -> Result<usize> {
        if knot == 0 {
            return Ok(0);
        }
        let s: usize = mults.get(..knot).ok_or_else(past_table)?.iter().sum();
        s.checked_sub(1).ok_or_else(past_table)
    };
    let lq = s.degree(across);
    let pts = &canonical.control_points;
    let weights = &canonical.weights;
    let along_count = pts.len() / (lq + 1);
    let at_net = |i: usize, j: usize| -> Result<Hom> {
        let idx = if along == SurfParamType::U {
            i * (lq + 1) + j
        } else {
            j * along_count + i
        };
        let w = if weights.is_empty() {
            1.0
        } else {
            el(weights, idx)?
        };
        let pt = el(pts, idx)?;
        Ok([pt.x * w, pt.y * w, pt.z * w, w])
    };
    let row = row_of(ia)?;
    let delta = if round.corner_above {
        el(knots, ia)?
            - el(
                knots,
                ia.checked_sub(1).ok_or_else(|| defect(WHY_END_KNOT))?,
            )?
    } else {
        el(knots, ia + 1)? - el(knots, ia)?
    };
    let not_bezier = || {
        SolidError::blend(
            OP,
            BlendFailure::CornerUnbuildable(CornerStep::RoundEndSpanNotBezier),
        )
    };
    if !(delta > 0.0) {
        return Err(not_bezier().into());
    }
    // the span's rows in increasing rail parameter, Q[0 ..= p]
    let first_row = if round.corner_above {
        row.checked_sub(p).ok_or_else(past_table)?
    } else {
        row
    };
    let mut rows = vec![vec![HOM_ZERO; lq + 1]; p + 1];
    for (i, qi) in rows.iter_mut().enumerate() {
        for (j, qij) in qi.iter_mut().enumerate() {
            if first_row + i >= along_count {
                return Err(not_bezier().into());
            }
            *qij = at_net(first_row + i, j)?;
        }
    }
    let mut h = vec![vec![HOM_ZERO; lq + 1]; k + 1];
    for j in 0..=lq {
        // derivatives at the span's end the round meets its end section at: forward
        // differences from that end, signed by the parameter
        let at_top = round.corner_above;
        for d in 0..=k {
            if d > p {
                continue;
            }
            let mut hd = HOM_ZERO;
            let mut fall = 1.0;
            for l in 0..d {
                fall *= (p - l) as f64 / delta;
            }
            for l in 0..=d {
                let sign = if (d - l) % 2 == 0 { 1.0 } else { -1.0 };
                let c = fall * binomial(d, l)? * sign;
                // at the top: sum_l (-1)^(d-l) C(d,l) Q[p - d + l]; at the bottom:
                // sum_l (-1)^(d-l) C(d,l) Q[l]
                let qi = if at_top { p - d + l } else { l };
                hd = axpy(&hd, c, el_ref(el_ref(&rows, qi)?, j)?);
            }
            *el_mut(el_mut(&mut h, d)?, j)? = hd;
        }
    }

    // the weights' share: G = H / W, W the rails' mean weight (the fork's d1de555), once the
    // section is in its standard form across (tangency-labs/solidcore#2697)
    if k > 2 {
        // the jets are taken to second order
        return Err(defect(WHY_ORDER).into());
    }
    standard_form_across(&mut h, lq, k)?;
    let mut sw = [0.0; 3];
    for (d, swd) in sw.iter_mut().enumerate().take(k + 1) {
        let hd = el_ref(&h, d)?;
        *swd = 0.5 * (el_ref(hd, 0)?[3] + el_ref(hd, lq)?[3]);
    }
    if !(sw[0] > 0.0) {
        return Err(Refusal::invalid(
            "SmBlendSetback: a round's weights must be positive",
        ));
    }
    let rho0 = 1.0 / sw[0];
    let rho1 = -sw[1] / (sw[0] * sw[0]);
    let rho2 = (2.0 * sw[1] * sw[1] - sw[0] * sw[2]) / (sw[0] * sw[0] * sw[0]);
    let mut g = h.clone();
    for j in 0..=lq {
        let h0j = el(el_ref(&h, 0)?, j)?;
        let mut g0 = HOM_ZERO;
        let mut g1 = HOM_ZERO;
        let mut g2 = HOM_ZERO;
        g0 = axpy(&g0, rho0, &h0j);
        if k >= 1 {
            g1 = axpy(&g1, rho1, &h0j);
            g1 = axpy(&g1, rho0, el_ref(el_ref(&h, 1)?, j)?);
        }
        if k >= 2 {
            g2 = axpy(&g2, rho2, &h0j);
            g2 = axpy(&g2, 2.0 * rho1, el_ref(el_ref(&h, 1)?, j)?);
            g2 = axpy(&g2, rho0, el_ref(el_ref(&h, 2)?, j)?);
        }
        *el_mut(el_mut(&mut g, 0)?, j)? = g0;
        if k >= 1 {
            *el_mut(el_mut(&mut g, 1)?, j)? = g1;
        }
        if k >= 2 {
            *el_mut(el_mut(&mut g, 2)?, j)? = g2;
        }
    }
    // the rails' points and their first two derivatives by t, from the homogeneous ones
    let mut speed = 0.0;
    let mut accel = 0.0;
    for e in 0..2 {
        let c = if e == 0 { 0 } else { lq };
        let a0 = el(el_ref(&g, 0)?, c)?;
        let w0 = a0[3];
        let w1 = if k >= 1 {
            el(el_ref(&g, 1)?, c)?[3]
        } else {
            0.0
        };
        let w2 = if k >= 2 {
            el(el_ref(&g, 2)?, c)?[3]
        } else {
            0.0
        };
        let p0 = Vec3::new(a0[0] / w0, a0[1] / w0, a0[2] / w0);
        let mut p1 = Vec3::ZERO;
        let mut p2 = Vec3::ZERO;
        if k >= 1 {
            let a1 = el(el_ref(&g, 1)?, c)?;
            p1 = (Vec3::new(a1[0], a1[1], a1[2]) - p0 * w1) / w0;
        }
        if k >= 2 {
            let a2 = el(el_ref(&g, 2)?, c)?;
            p2 = (Vec3::new(a2[0], a2[1], a2[2]) - p1 * (2.0 * w1) - p0 * w2) / w0;
        }
        let len = p1.length();
        if !(len > 0.0) {
            return Err(Refusal::invalid(
                "SmBlendSetback: a round's rails do not move along it at its end",
            ));
        }
        speed += 0.5 * len;
        accel += 0.5 * p1.dot(p2) / len;
    }
    // the parameter along: s, ds/dt = speed; dt/ds = 1 / speed, d2t/ds2 = -accel / speed^3
    let ts = 1.0 / speed;
    let tss = -accel / (speed * speed * speed);
    for j in 0..=lq {
        let g0 = el(el_ref(&g, 0)?, j)?;
        *el_mut(el_mut(&mut h, 0)?, j)? = g0;
        if k >= 1 {
            let g1 = el(el_ref(&g, 1)?, j)?;
            *el_mut(el_mut(&mut h, 1)?, j)? = axpy(&HOM_ZERO, ts, &g1);
        }
        if k >= 2 {
            let g1 = el(el_ref(&g, 1)?, j)?;
            let g2 = el(el_ref(&g, 2)?, j)?;
            *el_mut(el_mut(&mut h, 2)?, j)? = axpy(&axpy(&HOM_ZERO, ts * ts, &g2), tss, &g1);
        }
    }
    Ok(RoundJets { h, q: lq })
}

/// Whether the built round runs across its end opposite to the model.
/// Returns no orientation if the boundary jets do not agree to working roundoff.
pub fn model_end_reversal(
    kernel: &Kernel,
    model: &Round<'_>,
    actual: &Round<'_>,
    origin: Point3,
) -> core::result::Result<Option<bool>, Refusal> {
    let model_jets = round_jets(kernel, model, 1)?;
    let actual_jets = round_jets(kernel, actual, 1)?;
    if model_jets.q != actual_jets.q {
        return Ok(None);
    }
    let at_origin = |h: &Hom| {
        [
            h[0] - origin.x * h[3],
            h[1] - origin.y * h[3],
            h[2] - origin.z * h[3],
            h[3],
        ]
    };
    let same = |a: &Hom, b: &Hom, direction: f64| {
        at_origin(a).into_iter().zip(at_origin(b)).all(|(x, y)| {
            x.is_finite()
                && y.is_finite()
                && (x - direction * y).abs() <= EFF_ZERO * (1.0 + x.abs().max(y.abs()))
        })
    };
    let direction = if model.corner_above == actual.corner_above {
        1.0
    } else {
        -1.0
    };
    Ok([false, true].into_iter().find(|&reverse| {
        model_jets
            .h
            .iter()
            .zip(&actual_jets.h)
            .enumerate()
            .all(|(order, (m, a))| {
                m.iter().enumerate().all(|(i, point)| {
                    let j = if reverse { model_jets.q - i } else { i };
                    a.get(j).is_some_and(|other| {
                        same(point, other, if order == 0 { 1.0 } else { direction })
                    })
                })
            })
    }))
}

/// A round's raw jets at its end (`h[d][j]`: column j's d-th homogeneous derivative along,
/// `d = 0 ..= k`, `k <= 2`) put in the section's standard form across at every rail parameter,
/// to order k: column j times `c^j`, `c = (W_0 / W_q)^(1 / q)` the ratio of the row's end
/// weights, its derivatives along by Leibniz' rule, so that both end weights are `W_0` all
/// along. A one-span rational section of degree q is its rows only up to a Moebius map of its
/// parameter across (the weights `w_j c^j`), so two parametrizations of one round give the
/// same rows. Where the end weights are equal to order k the rows are kept as they are.
///
/// # Errors
/// [`Refusal`] with `SM_ERR_INVALID_INPUT` for an end weight that is not positive;
/// [`CornerInput::RoundOfDegreeZeroAcross`] (`SM_ERR`) for a section of degree 0; a
/// `Defect` (`SM_ERR`) for jets past the second order.
fn standard_form_across(
    h: &mut [Vec<Hom>],
    q: usize,
    k: usize,
) -> core::result::Result<(), Refusal> {
    if q == 0 {
        // the caller's round: a B-spline surface made from data keeps the degree it is given
        return Err(SolidError::blend(
            OP,
            BlendFailure::CornerInputInvalid {
                input: CornerInput::RoundOfDegreeZeroAcross,
                entity: None,
            },
        )
        .into());
    }
    if k > 2 || h.len() <= k {
        // its jets are taken to k, one row per order
        return Err(defect(WHY_ORDER).into());
    }
    // the end weights W_0, W_q and their derivatives along (0 past the jets' order)
    let mut w0 = [0.0; 3];
    let mut wq = [0.0; 3];
    for d in 0..=k {
        let row = el_ref(h, d)?;
        *el_mut(&mut w0, d)? = el_ref(row, 0)?[3];
        *el_mut(&mut wq, d)? = el_ref(row, q)?[3];
    }
    if !(w0[0] > 0.0) || !(wq[0] > 0.0) {
        return Err(Refusal::invalid(
            "SmBlendSetback: a round's weights must be positive",
        ));
    }
    // ln c = (ln W_0 - ln W_q) / q, and its first two derivatives along
    let qf = q as f64;
    let l1 = (w0[1] / w0[0] - wq[1] / wq[0]) / qf;
    let l2 = ((w0[2] * w0[0] - w0[1] * w0[1]) / (w0[0] * w0[0])
        - (wq[2] * wq[0] - wq[1] * wq[1]) / (wq[0] * wq[0]))
        / qf;
    let c = det::powf(w0[0] / wq[0], 1.0 / qf);
    let (c1, c2) = (c * l1, c * (l2 + l1 * l1));
    // c^j, c^(j - 1), c^(j - 2) (the last two only where j reaches them: their factors are 0
    // below)
    let (mut cj, mut cj1, mut cj2) = (1.0, 0.0, 0.0);
    for j in 0..=q {
        let jf = j as f64;
        // (c^j)' and (c^j)''
        let d1 = jf * cj1 * c1;
        let d2 = jf * (jf - 1.0) * cj2 * c1 * c1 + jf * cj1 * c2;
        let h0 = el(el_ref(h, 0)?, j)?;
        *el_mut(el_mut(h, 0)?, j)? = axpy(&HOM_ZERO, cj, &h0);
        if k >= 1 {
            let h1 = el(el_ref(h, 1)?, j)?;
            *el_mut(el_mut(h, 1)?, j)? = axpy(&axpy(&HOM_ZERO, cj, &h1), d1, &h0);
            if k >= 2 {
                let h2 = el(el_ref(h, 2)?, j)?;
                let s2 = axpy(&axpy(&HOM_ZERO, cj, &h2), 2.0 * d1, &h1);
                *el_mut(el_mut(h, 2)?, j)? = axpy(&s2, d2, &h0);
            }
        }
        cj2 = cj1;
        cj1 = cj;
        cj *= c;
    }
    Ok(())
}

/// A row's homogeneous point at the middle of its parameter across: its Bernstein mean,
/// `sum_j C(q, j) / 2^q H_j`.
fn row_middle(row: &[Hom]) -> Result<Hom> {
    let q = row.len().checked_sub(1).ok_or_else(past_table)?;
    let mut m = HOM_ZERO;
    for (j, h) in row.iter().enumerate() {
        m = axpy(&m, binomial(q, j)? / det::powf(2.0_f64, q as f64), h);
    }
    Ok(m)
}

/// A circular round's end rows to order `k` (at most 2) from its GEOMETRY, not its
/// parametrization (the role of the fork's `sm_SbGeometricRows`, archive/wip/85c-curved-setback,
/// extended to the second row): `jets` (a round's jets at its end, [`round_jets`]'s, of across
/// degree `q`) give way to its end section as the rational quadratic arc about its ball's centre
/// C (raised to the degree of the derivative's), its derivative across the end `T + beta(t)
/// V(t)` (T the unit normal of the section's plane toward the rails' increasing parameter, V
/// the arc's homogeneous tangent, beta linear, set so that it runs along the rails at the ends),
/// and for `k = 2` the second derivative 0: the round is a straight sweep of its end section
/// there, so its normal curvature along `T + beta V` is that of the section at `beta^2`, and
/// beta is 0 (the rails square to the section). Two parametrizations of one round give the same
/// rows. Returns the rows and their across degree.
///
/// # Errors
/// [`Refusal`] with `SM_ERR_INVALID_INPUT` and its reason: an end section that is not a circular
/// arc or spans half its ball or more, a rail that turns back across the end, and for `k = 2` a
/// round that is not a straight sweep of its end section there or whose rails are not square
/// to it.
fn geometric_rows(
    jets: &[Vec<Hom>],
    q: usize,
    k: usize,
) -> core::result::Result<(Vec<Vec<Hom>>, usize), Refusal> {
    if k == 0 || k > 2 {
        return Err(defect(WHY_ORDER).into());
    }
    let row0 = el_ref(jets, 0)?;
    let row1 = el_ref(jets, 1)?;
    // a row's homogeneous point at `s` in [0, 1] (Bernstein form)
    let at = |row: &[Hom], s: f64| -> Result<Hom> {
        let mut h = HOM_ZERO;
        for j in 0..=q {
            let mut b = binomial(q, j)?;
            for _ in 0..j {
                b *= s;
            }
            for _ in j..q {
                b *= 1.0 - s;
            }
            h = axpy(&h, b, el_ref(row, j)?);
        }
        Ok(h)
    };
    let mid_of = |row: &[Hom]| at(row, 0.5);
    let a = euclid(el_ref(row0, 0)?);
    let m = euclid(&mid_of(row0)?);
    let b = euclid(el_ref(row0, q)?);
    let (a0, b0) = (a - b, m - b);
    let axb = a0.cross(b0);
    let axb2 = axb.dot(axb);
    if !(axb2 > 0.0) {
        return Err(Refusal::invalid(
            "SmBlendSetback: a round's end section is not a circular arc",
        ));
    }
    let c = b + (b0 * a0.dot(a0) - a0 * b0.dot(b0)).cross(axb) * (0.5 / axb2);
    let r = (a - c).length();
    // C is the circle through the ends and the middle: the section is that circle's arc where
    // its quarter points lie on it too (a section that is not an arc leaves it there)
    for s in [0.25, 0.75] {
        let p = euclid(&at(row0, s)?);
        if !(((p - c).length() - r).abs() <= 1.0e-9 * (1.0 + r))
            || !((p - c).dot(axb).abs() <= 1.0e-9 * (1.0 + r) * axb2.sqrt())
        {
            return Err(Refusal::invalid(
                "SmBlendSetback: a round's end section is not a circular arc",
            ));
        }
    }
    let ua = (a - c).unitize()?;
    let ub = (b - c).unitize()?;
    let cos = ua.dot(ub);
    if !(cos > -1.0 + 1.0e-9) {
        return Err(Refusal::invalid(
            "SmBlendSetback: a round's end section spans half its ball or more",
        ));
    }
    let mut t = ua.cross(ub).unitize()?;
    // T toward the round's rails' increasing parameter (its raw derivative along, at the middle)
    let d = mid_of(row1)?;
    let dx = Vec3::new(d[0] - d[3] * m.x, d[1] - d[3] * m.y, d[2] - d[3] * m.z);
    if dx.dot(t) < 0.0 {
        t = -t;
    }
    let w1 = (0.5 * (1.0 + cos)).sqrt();
    let p1 = c + (ua + ub) * (r / (1.0 + cos));
    // the arc, degree 2, and its homogeneous tangent V = w H' - w' H (spatial, degree 2 after
    // the cancellation, computed as degree 3)
    let arc = [(a, 1.0), (p1, w1), (b, 1.0)];
    let hx: Bern = arc.iter().map(|(p, w)| p.x * w).collect();
    let hy: Bern = arc.iter().map(|(p, w)| p.y * w).collect();
    let hz: Bern = arc.iter().map(|(p, w)| p.z * w).collect();
    let hw: Bern = arc.iter().map(|(_, w)| *w).collect();
    let deriv = |b: &[f64]| -> Bern {
        let n = b.len().saturating_sub(1) as f64;
        b.iter()
            .zip(b.iter().skip(1))
            .map(|(x0, x1)| n * (x1 - x0))
            .collect()
    };
    let tangent = |hc: &[f64]| -> Result<Bern> {
        let t1 = bern_mul(&hw, &deriv(hc))?;
        let t2 = bern_mul(&deriv(&hw), hc)?;
        Ok(t1.iter().zip(&t2).map(|(x, y)| x - y).collect())
    };
    let v = [tangent(&hx)?, tangent(&hy)?, tangent(&hz)?];
    let [vx, vy, vz] = &v;
    let lv = vx.len();
    // the derivative across the end: T + beta(t) V(t), beta linear, its ends set so that it runs
    // along the rails there (the raw derivative's direction at each rail end: the rail's
    // tangent, a direction of the geometry): T + beta V in the round's tangent plane all along
    let mut beta = [0.0; 2];
    for (e, be) in beta.iter_mut().enumerate() {
        let col = if e == 0 { 0 } else { q };
        let (h0, h1) = (el(row0, col)?, el(row1, col)?);
        let p0 = euclid(&h0);
        let d1 = Vec3::new(
            h1[0] - h1[3] * p0.x,
            h1[1] - h1[3] * p0.y,
            h1[2] - h1[3] * p0.z,
        );
        let i = if e == 0 {
            0
        } else {
            lv.checked_sub(1).ok_or_else(past_table)?
        };
        let v0 = Vec3::new(el(vx, i)?, el(vy, i)?, el(vz, i)?);
        let along = d1.dot(t);
        if !(along > 0.0) {
            return Err(Refusal::invalid(
                "SmBlendSetback: a round's rail turns back across its end section",
            ));
        }
        *be = d1.dot(v0) / (v0.dot(v0) * along);
    }
    let deg = lv; // beta V's degree
    let mut out = vec![vec![HOM_ZERO; deg + 1]; k + 1];
    for (cc, hc) in [&hx, &hy, &hz, &hw].into_iter().enumerate() {
        let up = bern_elevate(hc, deg)?;
        for (j, h) in el_mut(&mut out, 0)?.iter_mut().enumerate() {
            *el_mut(h, cc)? = el(&up, j)?;
        }
    }
    for (cc, (tc, vc)) in [t.x, t.y, t.z].into_iter().zip(&v).enumerate() {
        let bv = bern_mul(&beta, vc)?;
        for (j, h) in el_mut(&mut out, 1)?.iter_mut().enumerate() {
            *el_mut(h, cc)? = tc + el(&bv, j)?;
        }
    }
    if k == 2 {
        // the round a straight sweep of its section at its end: its raw first derivative the
        // same translation at every column, its second (by the rails' mean arc length) none,
        // and its rails square to the section (beta 0)
        let row2 = el_ref(jets, 2)?;
        let size = 1.0 + r;
        let mut first: Option<Vec3> = None;
        for col in 0..=q {
            let (h0, h1, h2) = (el(row0, col)?, el(row1, col)?, el(row2, col)?);
            let w0 = h0[3];
            let p0 = euclid(&h0);
            let p1 = (xyz(&h1) - p0 * h1[3]) / w0;
            let p2 = (xyz(&h2) - p1 * (2.0 * h1[3]) - p0 * h2[3]) / w0;
            let f = *first.get_or_insert(p1);
            if !((p1 - f).length() <= 1.0e-9 * f.length()) || !(p2.length() <= 1.0e-9 * size) {
                return Err(Refusal::invalid(
                    "SmBlendSetback: a G2 fill's rows beside a circular round are built where it is a straight sweep of its end section only",
                ));
            }
        }
        let beta_max = beta.iter().fold(0.0f64, |x, y| x.max(y.abs()));
        let v_max = vx
            .iter()
            .chain(vy)
            .chain(vz)
            .fold(0.0f64, |x, y| x.max(y.abs()));
        let beta_v = beta_max * v_max;
        if !(beta_v <= 1.0e-9) {
            return Err(Refusal::invalid(
                "SmBlendSetback: a G2 fill's rows beside a circular round need its rails square to its end section",
            ));
        }
    }
    Ok((out, deg))
}

/// `sm_SbMonomials`: the monomials `x^a y^b`, `a + b <= d`, in a fixed order.
fn monomials(d: usize) -> Vec<(usize, usize)> {
    let mut m = Vec::new();
    for t in 0..=d {
        for a in (0..=t).rev() {
            m.push((a, t - a));
        }
    }
    m
}

/// `sm_SbAlong`: `x^a y^b` along the line `(x(v), y(v))` (Bernstein, degree 1 each), raised
/// to degree `deg`.
fn along_line(a: usize, b: usize, x: &[f64], y: &[f64], deg: usize) -> Result<Bern> {
    let mut s = vec![1.0];
    for _ in 0..a {
        s = bern_mul(&s, x)?;
    }
    for _ in 0..b {
        s = bern_mul(&s, y)?;
    }
    bern_elevate(&s, deg)
}

/// `sm_SbOver`: `x^a y^b` over the bilinear patch `(x(s, t), y(s, t))`, raised to degree
/// `(deg, deg)`.
fn over_patch(a: usize, b: usize, x: &Tensor, y: &Tensor, deg: usize) -> Result<Tensor> {
    let mut s = Tensor {
        p: 0,
        q: 0,
        c: vec![1.0],
    };
    for _ in 0..a {
        s = tensor_mul(&s, x)?;
    }
    for _ in 0..b {
        s = tensor_mul(&s, y)?;
    }
    tensor_elevate(&s, deg, deg)
}

/// `SM_SB_GX`: Gauss-Legendre, 8 points on `[0, 1]`.
const GX: [f64; 8] = [
    0.019855071751231856,
    0.10166676129318664,
    0.2372337950418355,
    0.4082826787521751,
    0.5917173212478249,
    0.7627662049581645,
    0.8983332387068134,
    0.9801449282487681,
];

/// `SM_SB_GW`: their weights.
const GW: [f64; 8] = [
    0.05061426814518813,
    0.11119051722668724,
    0.15685332293894363,
    0.18134189168918100,
    0.18134189168918100,
    0.15685332293894363,
    0.11119051722668724,
    0.05061426814518813,
];

/// [`basis`] at the quadrature's points [`GX`], per degree, worked out once a degree is
/// asked: the energy rows of every net of a fill read the same bases.
#[derive(Debug, Default)]
struct GaussBases {
    by_degree: Vec<Option<Vec<Basis>>>,
    /// Per pair of degrees asked: [`second_products`] of each control point in turn, each of
    /// its six over all points of [`GX`] squared.
    products: Vec<((usize, usize), Vec<f64>)>,
}

/// The points of [`GX`] squared.
const GAUSS_POINTS: usize = GX.len() * GX.len();

impl GaussBases {
    /// Works out degree `p`'s bases where not yet.
    fn ensure(&mut self, p: usize) -> Result<()> {
        if self.by_degree.len() <= p {
            self.by_degree.resize_with(p + 1, || None);
        }
        let slot = el_mut(&mut self.by_degree, p)?;
        if slot.is_none() {
            *slot = Some(GX.iter().map(|&t| basis(p, t)).collect::<Result<_>>()?);
        }
        Ok(())
    }

    /// The products of degrees `p` and `q`, worked out where not yet.
    fn products(&mut self, p: usize, q: usize) -> Result<&[f64]> {
        if !self.products.iter().any(|(d, _)| *d == (p, q)) {
            self.ensure(p)?;
            self.ensure(q)?;
            let (bu, bv) = (self.at(p)?, self.at(q)?);
            let mut all = vec![0.0; (p + 1) * (q + 1) * 6 * GAUSS_POINTS];
            for (ij, of) in all.chunks_exact_mut(6 * GAUSS_POINTS).enumerate() {
                let points = bu.iter().flat_map(|u| bv.iter().map(move |v| (u, v)));
                for (g, (u, v)) in points.enumerate() {
                    let six = second_products(u, v, ij / (q + 1), ij % (q + 1))?;
                    for (k, b) in six.into_iter().enumerate() {
                        *el_mut(of, k * GAUSS_POINTS + g)? = b;
                    }
                }
            }
            self.products.push(((p, q), all));
        }
        let found = self.products.iter().find(|(d, _)| *d == (p, q));
        found.map(|(_, all)| &all[..]).ok_or_else(past_table)
    }

    /// A net's bending energy as rows, each to be squared and summed: per point of [`GX`]
    /// squared `R_uu`, `sqrt 2 R_uv`, `R_vv` of each coordinate, times the point's weight.
    ///
    /// Each point's sums run over the control points in their order, as they would one point at
    /// a time, so the bits are the same. Here the inner loop runs over the points, whose sums
    /// don't wait on each other.
    fn energy_rows(&mut self, net: &Net) -> Result<Vec<f64>> {
        if net.pts.len() < (net.p + 1) * (net.q + 1) {
            return Err(past_table());
        }
        // per derivative, per coordinate: one sum per point
        let mut sums = vec![0.0; 6 * 4 * GAUSS_POINTS];
        let products = self.products(net.p, net.q)?;
        for (a, six) in net.pts.iter().zip(products.chunks_exact(6 * GAUSS_POINTS)) {
            for (of, b) in sums
                .chunks_exact_mut(4 * GAUSS_POINTS)
                .zip(six.chunks_exact(GAUSS_POINTS))
            {
                add_to_sums(of, b, a);
            }
        }
        let mut rows = Vec::with_capacity(9 * GAUSS_POINTS);
        let weights = GW
            .iter()
            .flat_map(|g1| GW.iter().map(move |g2| sqrt(g1 * g2)));
        for (g, w) in weights.enumerate() {
            let mut h = [HOM_ZERO; 6];
            for (k, hk) in h.iter_mut().enumerate() {
                for (c, hkc) in hk.iter_mut().enumerate() {
                    *hkc = el(&sums, (4 * k + c) * GAUSS_POINTS + g)?;
                }
            }
            let [ruu, ruv, rvv] = euclidean_second(h);
            for c in 0..3 {
                rows.push(w * ruu.component(c));
                rows.push(w * sqrt(2.0) * ruv.component(c));
                rows.push(w * rvv.component(c));
            }
        }
        Ok(rows)
    }

    /// Degree `p`'s bases, one per point of [`GX`] ([`Self::ensure`] first).
    fn at(&self, p: usize) -> Result<&[Basis]> {
        self.by_degree
            .get(p)
            .and_then(Option::as_deref)
            .ok_or_else(past_table)
    }
}

/// Adds `b[g] a` to each point `g`'s sums: `of` holds the four coordinates' one after another.
fn add_to_sums(of: &mut [f64], b: &[f64], a: &Hom) {
    let (x, rest) = of.split_at_mut(b.len());
    let (y, rest) = rest.split_at_mut(b.len());
    let (z, w) = rest.split_at_mut(b.len());
    for ((((x, y), z), w), &b) in x.iter_mut().zip(y).zip(z).zip(w).zip(b) {
        *x += b * a[0];
        *y += b * a[1];
        *z += b * a[2];
        *w += b * a[3];
    }
}

/// A net's energy rows ([`GX`] squared, as the G2 fill's `energy` lays them out: per point
/// `R_uu`, `sqrt 2 R_uv`, `R_vv` of each coordinate, times the point's weight) as a linear map of
/// its control points' coordinates, its weights held: with the weights fixed, the Euclidean
/// second derivatives are linear in the homogeneous coordinates, so a change of the points
/// changes the rows by this map applied to the change. `coef[g * pts + i]`: control point i's
/// share in point g's three rows.
struct EnergyMap {
    weights: Vec<f64>,
    coef: Vec<[f64; 3]>,
}

impl EnergyMap {
    /// The map at `net`'s weights.
    fn of(net: &Net, bases: &mut GaussBases) -> Result<Self> {
        bases.ensure(net.p)?;
        bases.ensure(net.q)?;
        let (bu, bv) = (bases.at(net.p)?, bases.at(net.q)?);
        let count = net.pts.len();
        if count != (net.p + 1) * (net.q + 1) {
            return Err(past_table());
        }
        let weights: Vec<f64> = net.pts.iter().map(|h| h[3]).collect();
        let mut coef = Vec::new();
        let mut b = vec![[0.0; 6]; count];
        for ((u0, u1, u2), &gw1) in bu.iter().zip(&GW) {
            for ((v0, v1, v2), &gw2) in bv.iter().zip(&GW) {
                // the weight and its derivatives at the point, and each basis product
                let mut hw = [0.0; 6];
                for i in 0..=net.p {
                    let (ui0, ui1, ui2) = (el(u0, i)?, el(u1, i)?, el(u2, i)?);
                    for j in 0..=net.q {
                        let (vj0, vj1, vj2) = (el(v0, j)?, el(v1, j)?, el(v2, j)?);
                        let at = i * (net.q + 1) + j;
                        let bk = [
                            ui0 * vj0,
                            ui1 * vj0,
                            ui0 * vj1,
                            ui2 * vj0,
                            ui1 * vj1,
                            ui0 * vj2,
                        ];
                        let wt = el(&weights, at)?;
                        for (h, &x) in hw.iter_mut().zip(&bk) {
                            *h += x * wt;
                        }
                        *el_mut(&mut b, at)? = bk;
                    }
                }
                let [w, w1, w2, w3, w4, w5] = hw;
                let g = sqrt(gw1 * gw2);
                for bk in &b {
                    let cr = bk[0] / w;
                    let cu = (bk[1] - w1 * cr) / w;
                    let cv = (bk[2] - w2 * cr) / w;
                    let cuu = (bk[3] - 2.0 * w1 * cu - w3 * cr) / w;
                    let cuv = (bk[4] - w2 * cu - w1 * cv - w4 * cr) / w;
                    let cvv = (bk[5] - 2.0 * w2 * cv - w5 * cr) / w;
                    coef.push([g * cuu, g * sqrt(2.0) * cuv, g * cvv]);
                }
            }
        }
        Ok(Self { weights, coef })
    }

    /// The change of the energy rows from `from` to `to` (the map's net and one whose weights
    /// are its own), into `out` (`GX.len()^2 * 9` rows): `None` where a weight differs.
    fn change(&self, from: &Net, to: &Net, out: &mut [f64]) -> Result<Option<()>> {
        let count = self.weights.len();
        if from.pts.len() != count || to.pts.len() != count {
            return Err(past_table());
        }
        let mut moved: Vec<(usize, [f64; 3])> = Vec::new();
        for (i, (a, b)) in from.pts.iter().zip(&to.pts).enumerate() {
            if b[3].to_bits() != el(&self.weights, i)?.to_bits() {
                return Ok(None);
            }
            let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            if d != [0.0; 3] {
                moved.push((i, d));
            }
        }
        self.apply(&moved, out)?;
        Ok(Some(()))
    }

    /// The change of the energy rows where control points `moved` move by their vectors (the
    /// weights held), into `out` (`GX.len()^2 * 9` rows).
    fn apply(&self, moved: &[(usize, [f64; 3])], out: &mut [f64]) -> Result<()> {
        let count = self.weights.len();
        if out.len() != GX.len() * GX.len() * 9 {
            return Err(past_table());
        }
        for g in 0..GX.len() * GX.len() {
            let rows = out.get_mut(9 * g..9 * g + 9).ok_or_else(past_table)?;
            let mut sum = [[0.0; 3]; 3];
            for &(i, d) in moved {
                let k = el(&self.coef, g * count + i)?;
                for (sc, &dc) in sum.iter_mut().zip(&d) {
                    for (s, &kt) in sc.iter_mut().zip(&k) {
                        *s += kt * dc;
                    }
                }
            }
            for (r, &x) in rows.iter_mut().zip(sum.iter().flatten()) {
                *r = x;
            }
        }
        Ok(())
    }
}

/// The solutions of `A x = b` ([`affine_solutions`]): `x = x0 + Z y`, the columns of `Z`
/// (`n - rank` of them).
struct Affine {
    x0: Vec<f64>,
    z: Vec<Vec<f64>>,
}

/// `sm_SbAffineSolutions`: the rows of `A` (`m x n`, row-major) reduced by Gaussian
/// elimination with complete pivoting: the solutions of `A x = b`. `None` (`FALSE`) when the
/// equations are inconsistent beyond `tol` (rows scaled to unit largest entry).
fn affine_solutions(
    mut a: Vec<f64>,
    mut b: Vec<f64>,
    m: usize,
    n: usize,
    tol: f64,
) -> Result<Option<Affine>> {
    for i in 0..m {
        let mut max = 0.0;
        for j in 0..n {
            max = smax(max, el(&a, i * n + j)?.abs());
        }
        if max > 0.0 {
            for j in 0..n {
                *el_mut(&mut a, i * n + j)? /= max;
            }
            *el_mut(&mut b, i)? /= max;
        }
    }
    let mut col: Vec<usize> = (0..n).collect();
    let mut r = 0;
    while r < m && r < n {
        let (mut pi, mut pj) = (r, r);
        let mut best = 0.0;
        for i in r..m {
            for j in r..n {
                let x = el(&a, i * n + j)?.abs();
                if x > best {
                    best = x;
                    pi = i;
                    pj = j;
                }
            }
        }
        if !(best > 1.0e-10) {
            break;
        }
        if pi != r {
            for j in 0..n {
                a.swap(pi * n + j, r * n + j);
            }
            if b.get(pi).is_none() || b.get(r).is_none() {
                return Err(defect(WHY_PIVOT));
            }
            b.swap(pi, r);
        }
        if pj != r {
            for i in 0..m {
                a.swap(i * n + pj, i * n + r);
            }
            col.swap(pj, r);
        }
        for i in 0..m {
            if i == r {
                continue;
            }
            let f = el(&a, i * n + r)? / el(&a, r * n + r)?;
            if f == 0.0 {
                continue;
            }
            for j in r..n {
                let arj = el(&a, r * n + j)?;
                *el_mut(&mut a, i * n + j)? -= f * arj;
            }
            let br = el(&b, r)?;
            *el_mut(&mut b, i)? -= f * br;
        }
        r += 1;
    }
    for i in r..m {
        if el(&b, i)?.abs() > tol {
            return Ok(None);
        }
    }
    // pivot rows: A[i][i] x_i + sum_{free j} A[i][j] x_j = b_i
    let mut x0 = vec![0.0; n];
    for i in 0..r {
        *el_mut(&mut x0, el(&col, i)?)? = el(&b, i)? / el(&a, i * n + i)?;
    }
    let mut z = Vec::new();
    for f in r..n {
        let mut zf = vec![0.0; n];
        *el_mut(&mut zf, el(&col, f)?)? = 1.0;
        for i in 0..r {
            *el_mut(&mut zf, el(&col, i)?)? = -el(&a, i * n + f)? / el(&a, i * n + i)?;
        }
        z.push(zf);
    }
    Ok(Some(Affine { x0, z }))
}

/// The energy's rows over `x = xp + Z y` (`ae` is `le x unknowns`, row-major, `le` =
/// `e0.len()`): `mm = ae Z` (`le x free`, row-major, `free` = `z.len()`) and
/// `rr = -(e0 + ae xp)`. Every entry is the same sum, its terms added in the order of `u`
/// from the same start, as a dot product of `ae`'s row with the column would give: the
/// columns of `Z` are laid side by side (`zt`, `unknowns x free`) so that one pass over a
/// row of `ae` adds its terms to every column's sum at once.
fn energy_over(
    ae: &[f64],
    e0: &[f64],
    xp: &[f64],
    z: &[Vec<f64>],
    unknowns: usize,
) -> Result<(Vec<f64>, Vec<f64>)> {
    let (le, free) = (e0.len(), z.len());
    let fits = |len: usize, rows: usize, cols: usize| rows.checked_mul(cols) == Some(len);
    if !fits(ae.len(), le, unknowns)
        || xp.len() != unknowns
        || z.iter().any(|zf| zf.len() != unknowns)
    {
        return Err(past_table());
    }
    let mut mm = vec![0.0; le * free];
    let mut rr: Vec<f64> = e0.iter().map(|&e| -e).collect();
    if unknowns == 0 {
        return Ok((mm, rr));
    }
    for (arow, (ri, &e)) in ae.chunks_exact(unknowns).zip(rr.iter_mut().zip(e0)) {
        let mut s = e;
        for (&a, &x) in arow.iter().zip(xp) {
            s += a * x;
        }
        *ri = -s;
    }
    if free == 0 {
        return Ok((mm, rr));
    }
    let mut zt = vec![0.0; unknowns * free];
    for (f, zf) in z.iter().enumerate() {
        for (zrow, &zu) in zt.chunks_exact_mut(free).zip(zf) {
            *el_mut(zrow, f)? = zu;
        }
    }
    for (arow, mrow) in ae.chunks_exact(unknowns).zip(mm.chunks_exact_mut(free)) {
        for (&a, zrow) in arow.iter().zip(zt.chunks_exact(free)) {
            for (t, &zu) in mrow.iter_mut().zip(zrow) {
                *t += a * zu;
            }
        }
    }
    Ok((mm, rr))
}

/// `sm_SbLeastSquares`: the least squares solution of `M y = c` (`rows x cols`, row-major,
/// `rows >= cols`) by Householder QR; `None` (`FALSE`) when `M`'s columns are dependent
/// (relative to `tol`), and for fewer rows than columns.
fn least_squares(
    mut mm: Vec<f64>,
    mut c: Vec<f64>,
    rows: usize,
    cols: usize,
    tol: f64,
) -> Result<Option<Vec<f64>>> {
    if rows < cols {
        return Ok(None);
    }
    if rows.checked_mul(cols).is_none_or(|len| mm.len() < len) || c.len() < rows {
        return Err(past_table());
    }
    let mut diag = vec![0.0; cols];
    for k in 0..cols {
        let mut norm = 0.0;
        for i in k..rows {
            let x = el(&mm, i * cols + k)?;
            norm += x * x;
        }
        let norm = sqrt(norm);
        if !(norm > 0.0) {
            return Ok(None);
        }
        let alpha = if el(&mm, k * cols + k)? > 0.0 {
            -norm
        } else {
            norm
        };
        let mut v = vec![0.0; rows - k];
        for i in k..rows {
            *el_mut(&mut v, i - k)? = el(&mm, i * cols + k)?;
        }
        *el_mut(&mut v, 0)? -= alpha;
        let mut dv = 0.0;
        for &vi in &v {
            dv += vi * vi;
        }
        if dv > 0.0 {
            // column j's s_j = 2 (v . M[k.., j]) / dv and M[k.., j] -= s_j v: each column's
            // sum reads only that column, so all of them are summed in one pass down the
            // rows, each term by term in the order of i, then each column updated
            let width = cols - k;
            let mut s = vec![0.0; width];
            for (mrow, &vi) in mm.chunks_exact(cols).skip(k).zip(&v) {
                let tail = mrow.get(k..).ok_or_else(past_table)?;
                for (sj, &x) in s.iter_mut().zip(tail) {
                    *sj += vi * x;
                }
            }
            for sj in &mut s {
                *sj = 2.0 * *sj / dv;
            }
            for (mrow, &vi) in mm.chunks_exact_mut(cols).skip(k).zip(&v) {
                let tail = mrow.get_mut(k..).ok_or_else(past_table)?;
                for (x, &sj) in tail.iter_mut().zip(&s) {
                    *x -= sj * vi;
                }
            }
            let mut s = 0.0;
            for i in k..rows {
                s += el(&v, i - k)? * el(&c, i)?;
            }
            let s = 2.0 * s / dv;
            for i in k..rows {
                let vi = el(&v, i - k)?;
                *el_mut(&mut c, i)? -= s * vi;
            }
        }
        *el_mut(&mut diag, k)? = el(&mm, k * cols + k)?;
    }
    let mut max = 0.0;
    for &d in &diag {
        max = smax(max, d.abs());
    }
    for &d in &diag {
        if !(d.abs() > tol * max) {
            return Ok(None);
        }
    }
    let mut y = vec![0.0; cols];
    for k in (0..cols).rev() {
        let mut s = el(&c, k)?;
        for j in k + 1..cols {
            s -= el(&mm, k * cols + j)? * el(&y, j)?;
        }
        *el_mut(&mut y, k)? = s / el(&mm, k * cols + k)?;
    }
    Ok(Some(y))
}

/// `SmBlendSetback::Round`: a round at the corner, ending at its setback. The round must
/// meet its faces to the fill's order at the faces at its end section (a G1 round eased first
/// for a fill G2 to the faces).
#[derive(Debug, Clone, Copy)]
pub struct Round<'a> {
    /// Its surface, one Bezier span across its rails, any along them (`m_pSurface`, a
    /// `const SmBSplineSurface *`): a B-spline, or an analytic surface or procedural blend
    /// upstream derives from it, which evaluates as its own kind.
    pub surface: &'a Surface,
    /// Its rails' direction (`m_eAlong`).
    pub along: SurfParamType,
    /// The rail parameter of its end section (`m_dEnd`).
    pub end: f64,
    /// Whether the corner lies at rail parameters above `end`, the round below
    /// (`m_bCornerAbove`).
    pub corner_above: bool,
}

/// `SmBlendSetback::Fill`: the patches of a filled hole, in the cycle's order: rounds
/// `m = 0 .. n - 1` round the vertex, round m between faces m and `m + 1` (mod n).
///
/// `patches[m]`, `m < n`, round m's setback patch, `(u, v)` in `[0, 1]^2`:
/// - `u = 0`: round m's end section, v running from face m to face `m + 1`
///   (`reversed[m]`: its across parameter runs the other way);
/// - `v = 0`: on face m (a spring curve's half), `v = 1`: on face `m + 1`;
/// - `u = 1`: the inner curve from face m's base point (`v = 0`) to face `m + 1`'s
///   (`v = 1`), its half `v <= 1/2` interior part m's side `s = 1` (`t = 1 - 2 v`), its half
///   `v >= 1/2` interior part `m + 1`'s side `t = 1` (`s = 2 v - 1`).
///
/// `patches[n + q]`, interior part q, `(s, t)` in `[0, 1]^2`: `(0, 0)` the centre, `(1, 1)`
/// face q's base point; `t = 0` the spoke to the middle of inner curve q, which interior part
/// `q + 1` has as its side `s = 0` (its t the same as part q's s).
#[derive(Debug, Clone, Default)]
pub struct Fill {
    /// The setback patches, then the interior parts (`m_vPatches`).
    pub patches: Vec<BSplineSurface>,
    /// The caller's index of the cycle's round m (`m_vRound`).
    pub round: Vec<usize>,
    /// The caller's index of face m (`m_vFace`).
    pub face: Vec<usize>,
    /// Whether round m's across parameter runs from face `m + 1` to face m (`m_vReversed`).
    pub reversed: Vec<bool>,
    /// The interior map's degree (`m_lDegree`).
    pub degree: usize,
}

/// `SmBlendSetback::FillHole`: the hole the rounds leave at a corner of the faces, filled to
/// `order` (1: G1, 2: G2) by the setback split (module docs). `tol`: the length the faces and
/// the rounds' ends are matched to (the rounds' rails on their faces, their end rows' first
/// columns on the faces' planes). The fill is not held to the faces' half-spaces here:
/// [`containment`] bounds that.
///
/// The cycle: round m between faces m (its setback patch's `v = 0`) and `m + 1`. The domain:
/// the regular n-gon with vertices `B_m = (cos 2 pi m / n, sin 2 pi m / n)`, `B_m` the base
/// point of face m; its edge m from `B_m` to `B_m+1` is the inner curve of setback patch m; at
/// `B_m` the direction field of edge m starts as `sigma_m = t_m + t_m-1` (t the edges' unit
/// directions) and that of edge `m - 1` ends as `-sigma_m`, so the two setback patches leave
/// face m's base point along one line (the spring curve is tangent there).
///
/// # Errors
/// [`Refusal`] with `SM_ERR_INVALID_INPUT` and its reason: rounds that do not close round the
/// vertex face to face, a round with more than one span across, a round that does not meet
/// its faces to `order` at its end, an order other than 1 or 2. With `SM_ERR` and its reason:
/// conditions on the interior map no degree up to 9 can meet, or a fill that folds. A failing
/// call's error, without a reason.
pub fn fill_hole(
    kernel: &Kernel,
    faces: &[Face],
    rounds: &[Round<'_>],
    order: usize,
    tol: f64,
) -> core::result::Result<Fill, Refusal> {
    fill_hole_to(
        kernel,
        faces,
        rounds,
        FillOrders {
            rounds: order,
            faces: order,
        },
        tol,
    )
}

/// The orders a fill meets its neighbours to: the rounds (and its own parts to each other)
/// and the faces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FillOrders {
    /// The order at the rounds' end sections, the inner curves and the spokes (1: G1, 2: G2).
    pub rounds: usize,
    /// The order at the faces (1: G1, 2: G2), at most `rounds`.
    pub faces: usize,
}

/// [`fill_hole`] to the orders `orders`. A circular round meets its faces only to G1 (its
/// curvature across is `1/r` against a plane's 0), so where its end section meets a face a
/// patch through that section has normal curvature `1/r` along it (Meusnier) and cannot
/// meet the plane to G2 there: beside circular rounds a curvature-continuous fill is G2 to the
/// rounds and to itself and G1 to the faces (`rounds: 2, faces: 1`), as the rounds are. Its
/// rounds' rows then come from their geometry (`geometric_rows`: the arc about the ball's centre,
/// curvature `1/r` across). For a fill G2 everywhere, ease the rounds into a curvature-continuous
/// section before their ends ([`ease_surface`]) and fill to order 2 at the faces too.
///
/// # Errors
/// As [`fill_hole`]'s; [`Refusal`] with `SM_ERR_INVALID_INPUT` for orders other than 1 or 2
/// or a face order above the rounds', and for a round that does not meet its faces to
/// `orders.faces` at its end.
pub fn fill_hole_to(
    kernel: &Kernel,
    faces: &[Face],
    rounds: &[Round<'_>],
    orders: FillOrders,
    tol: f64,
) -> core::result::Result<Fill, Refusal> {
    fill_hole_with(
        kernel,
        faces,
        rounds,
        orders,
        tol,
        None,
        true,
        &[],
        &mut FillStats::default(),
    )
}

/// [`fill_hole`], with its work and whether a G1 fill was refused as uncertified
/// (`stats`; the fork's `Fill::m_bUncertified`, which the corner reads on refusal).
///
/// # Errors
/// As [`fill_hole`]'s.
pub fn fill_hole_counted(
    kernel: &Kernel,
    faces: &[Face],
    rounds: &[Round<'_>],
    order: usize,
    tol: f64,
    certify_convexity: bool,
    stats: &mut FillStats,
) -> core::result::Result<Fill, Refusal> {
    fill_hole_with_spring_lifts(
        kernel,
        faces,
        rounds,
        order,
        tol,
        certify_convexity,
        &[],
        stats,
    )
}

/// Build the fill with the axial changes certified on its cylindrical faces, in input face
/// order. An empty slice means the unshifted spring curves.
///
/// # Errors
/// As [`fill_hole`]'s, or a non-finite lift or a lift assigned to a non-cylindrical face.
#[allow(clippy::too_many_arguments)]
pub fn fill_hole_with_spring_lifts(
    kernel: &Kernel,
    faces: &[Face],
    rounds: &[Round<'_>],
    order: usize,
    tol: f64,
    certify_convexity: bool,
    spring_lifts: &[f64],
    stats: &mut FillStats,
) -> core::result::Result<Fill, Refusal> {
    let orders = FillOrders {
        rounds: order,
        faces: order,
    };
    fill_hole_with(
        kernel,
        faces,
        rounds,
        orders,
        tol,
        None,
        certify_convexity,
        spring_lifts,
        stats,
    )
}

/// `SmBlendSetback::Probe` (the fork's 250cb3f, f1d81f4): [`certified_scale`]'s probe of a
/// G1 fill at degree 9: whether its conditions can be met (`feasible`), and the least
/// uniform violation of its normalized sector conditions over the heights (`margin_value`:
/// `<= 0` where met; `margin` asks it), one quadratic programme each; or (`fill`) the fill as
/// [`fill_hole`]'s, its degrees tried in the same order.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // the fork's three switches and solidcore's margin
pub struct Probe {
    /// `m_bFill`: the fill itself, its degrees in [`fill_hole`]'s order: between planes 9
    /// first, and where 9 proves the conditions unmet no other (the fork's 3843ddb);
    /// beside a curved face from the least degree up.
    pub fill: bool,
    /// `m_bMargin`.
    pub margin: bool,
    /// `m_bFeasible`.
    pub feasible: bool,
    /// `m_dMargin`.
    pub margin_value: f64,
    /// Beside a curved face (#2343, not the fork): the fill certified only where its
    /// certificate holds by more than its own rounding bound, so that the same corner built
    /// afresh is certified too (the growth names its setback so).
    pub rounding_margin: bool,
    /// With `fill`, between planes: only whether some degree is certified. The search
    /// stops at the first degree that is (9, tried first, where it is) and gives back an
    /// empty fill: the scale search's attempts read nothing else, and the fill at the
    /// least degree is built once, where the setbacks are taken.
    pub certify_only: bool,
    /// With `fill`, between planes: the degrees below 9 are tried on a second thread while
    /// 9 is (never on wasm), and taken in the same order as one at a time; dropped where 9
    /// ends the search. The fill, its refusal and its work are the same; for a caller that
    /// runs one fill at a time (not the scale search's workers).
    pub lower_beside: bool,
}

/// The fork's `Fill::m_lSolves` and `m_bUncertified` (f1d81f4), kept on refusal too, and the
/// work of a fill beside a curved face (the fork's process-wide `CurvedCounts`, 37c9e1d, kept
/// per fill here: counts, never timings).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FillStats {
    /// `m_lSolves`: the quadratic programmes a G1 fill solved (its count, not its time).
    pub solves: usize,
    /// `m_bUncertified`: the G1 fill was refused as no fill up to degree 9 is certified
    /// convex (beside a curved face: no more concave than its faces).
    pub uncertified: bool,
    /// `CurvedCounts[0]`: the fills made beside a curved face (0 or 1).
    pub curved_fills: usize,
    /// `CurvedCounts[1]`: their degrees tried, one quadratic programme each.
    pub curved_degrees: usize,
    /// Exact sector-row construction attempts for curved fills, including skipped rows.
    /// Counts violation scans and selection; a row rebuilt later is counted again,
    /// unlike the former stored-row count. Work is retained on refusal or error.
    pub curved_rows: usize,
    /// Exact row construction attempts in planar, curved and margin-probe solvers.
    /// Includes skipped rows and repeated construction during scans and selection;
    /// cheap-bound rejections do not count. Work is retained on refusal or error.
    pub qp_rows_built: usize,
    /// Maximum number of constraint rows retained in a solver's working set.
    pub qp_peak_rows_held: usize,
    /// Dual active-set iterations across the fill's quadratic programmes.
    pub qp_steps: usize,
}

impl FillStats {
    fn record_qp_work(&mut self, work: qp::QpStats) {
        self.qp_rows_built = self.qp_rows_built.saturating_add(work.rows_built);
        self.qp_peak_rows_held = self.qp_peak_rows_held.max(work.peak_rows_held);
        self.qp_steps = self.qp_steps.saturating_add(work.steps);
    }
}

/// Whether two round surfaces have the same NURBS form, number for number (degrees, knots,
/// points and weights): all a setback fill's rule takes of a round's surface
/// ([`SetbackFill::holds`](crate::surface::procedural_blend::corner::SetbackFill::holds)).
/// False where either has none.
///
/// # Errors
/// Those of making a surface's NURBS form.
pub fn same_nurb_form(k: &Kernel, a: &Surface, b: &Surface) -> Result<bool> {
    Ok(match (nurb_form(k, a)?, nurb_form(k, b)?) {
        (Some(a), Some(b)) => crate::surface::procedural_blend::corner::same_form(&a, &b),
        _ => false,
    })
}

/// A round surface's NURBS form (the B-rep layer's `with_nurb`): this module's
/// one way in to it.
fn nurb_form<'a>(
    k: &Kernel,
    s: &'a Surface,
) -> Result<Option<std::borrow::Cow<'a, BSplineSurface>>> {
    crate::topology::brep::p3::with_nurb(k, s)
}

/// `SmBlendSetback::FillHoleProbe`: the G1 fill (order 1) probed as `probe` asks, or built
/// (`probe.fill`). A probe that asks no fill returns an empty one.
///
/// # Errors
/// As [`fill_hole`]'s.
pub fn fill_hole_probe(
    kernel: &Kernel,
    faces: &[Face],
    rounds: &[Round<'_>],
    tol: f64,
    probe: &mut Probe,
    stats: &mut FillStats,
) -> core::result::Result<Fill, Refusal> {
    fill_hole_probe_with_spring_lifts(kernel, faces, rounds, tol, probe, &[], stats)
}

/// Probe the G1 fill using the selected cylindrical spring lifts in input face order.
///
/// # Errors
/// As [`fill_hole_with_spring_lifts`]'s.
pub fn fill_hole_probe_with_spring_lifts(
    kernel: &Kernel,
    faces: &[Face],
    rounds: &[Round<'_>],
    tol: f64,
    probe: &mut Probe,
    lifts: &[f64],
    stats: &mut FillStats,
) -> core::result::Result<Fill, Refusal> {
    let g1 = FillOrders {
        rounds: 1,
        faces: 1,
    };
    fill_hole_with(
        kernel,
        faces,
        rounds,
        g1,
        tol,
        Some(probe),
        true,
        lifts,
        stats,
    )
}

/// [`fill_hole_probe`] to `orders` (a corner's growth tries its own fill's order, not only
/// the G1's, #13775).
pub fn fill_hole_probe_orders(
    kernel: &Kernel,
    faces: &[Face],
    rounds: &[Round<'_>],
    orders: FillOrders,
    tol: f64,
    probe: &mut Probe,
    stats: &mut FillStats,
) -> core::result::Result<Fill, Refusal> {
    fill_hole_with(
        kernel,
        faces,
        rounds,
        orders,
        tol,
        Some(probe),
        true,
        &[],
        stats,
    )
}

pub(crate) fn valid_spring_lifts(faces: &[Face], lifts: &[f64]) -> bool {
    lifts.is_empty()
        || (lifts.len() == faces.len()
            && lifts.iter().zip(faces).all(|(&lift, face)| {
                lift.is_finite() && (lift == 0.0 || face.kind == FaceKind::Cylinder)
            }))
}

/// `sm_SbFillHole`: [`fill_hole`] with the probe and the statistics.
#[allow(clippy::too_many_arguments)]
fn fill_hole_with(
    kernel: &Kernel,
    faces: &[Face],
    rounds: &[Round<'_>],
    orders: FillOrders,
    tol: f64,
    probe: Option<&mut Probe>,
    certify_convexity: bool,
    spring_lifts: &[f64],
    stats: &mut FillStats,
) -> core::result::Result<Fill, Refusal> {
    *stats = FillStats::default();
    let order = orders.rounds;
    if order != 1 && order != 2 {
        return Err(Refusal::invalid(
            "SmBlendSetback: a setback fill is of order 1 (G1) or 2 (G2)",
        ));
    }
    if (orders.faces != 1 && orders.faces != 2) || orders.faces > order {
        return Err(Refusal::invalid(
            "SmBlendSetback: a setback fill meets its faces to order 1 or 2, at most its rounds' order",
        ));
    }
    if !(tol > 0.0) || rounds.len() < 3 || faces.len() != rounds.len() {
        return Err(Refusal::invalid(
            "SmBlendSetback: a setback fill needs three or more rounds, as many faces, and a positive tolerance",
        ));
    }
    if !valid_spring_lifts(faces, spring_lifts) {
        return Err(Refusal::invalid(
            "a setback needs one finite spring lift per face, zero off cylinders",
        ));
    }
    let n = rounds.len();
    let k = order;
    let kf = orders.faces; // the order at the faces
    let big_n = 2 * k + 1; // the setback patches' degree across the hole
                           // beside a curved face the rounds' second derivatives along too (their k)
    let any_curved = faces.iter().any(Face::is_curved);

    // each round's jets at its end, and the faces its across ends lie on
    let mut jets: Vec<Vec<Vec<Hom>>> = Vec::with_capacity(n);
    let mut qs: Vec<usize> = Vec::with_capacity(n);
    let mut face_at = [vec![n; n], vec![n; n]];
    for (r, round) in rounds.iter().enumerate() {
        let RoundJets { h, q } =
            round_jets(kernel, round, if any_curved { smax_usize(k, 2) } else { k })?;
        // beside circular rounds a fill of a higher order than its faces' (G2 to the rounds,
        // G1 to the faces) takes their rows from their geometry
        let (h, q) = if kf < k {
            geometric_rows(&h, q, k)?
        } else {
            (h, q)
        };
        for (e, at_e) in face_at.iter_mut().enumerate() {
            let hp = el_ref(el_ref(&h, 0)?, if e == 0 { 0 } else { q })?;
            let p = euclid(hp);
            let slot = el_mut(at_e, r)?;
            for (f, face) in faces.iter().enumerate() {
                if face.distance(p).0.abs() <= tol {
                    if *slot != n {
                        return Err(Refusal::invalid(
                            "SmBlendSetback: a round's rail lies on two of the faces",
                        ));
                    }
                    *slot = f;
                }
            }
            if *slot == n {
                return Err(Refusal::invalid(
                    "SmBlendSetback: a round's rail lies on none of the faces",
                ));
            }
        }
        jets.push(h);
        qs.push(q);
    }
    // the cycle, face to face
    let mut cycle_round: Vec<usize> = Vec::with_capacity(n);
    let mut cycle_face: Vec<usize> = Vec::with_capacity(n);
    let mut cycle_rev: Vec<bool> = Vec::with_capacity(n);
    {
        let not_closed = || {
            Refusal::invalid(
                "SmBlendSetback: the rounds do not close round the vertex face to face",
            )
        };
        let [at0, at1] = &face_at;
        let mut used = vec![false; n];
        let mut r = 0;
        let mut rev = false;
        cycle_face.push(el(at0, 0)?);
        for m in 0..n {
            *el_mut(&mut used, r)? = true;
            cycle_round.push(r);
            cycle_rev.push(rev);
            let next = if rev { el(at0, r)? } else { el(at1, r)? };
            if m + 1 == n {
                if next != el(&cycle_face, 0)? {
                    return Err(not_closed());
                }
                break;
            }
            cycle_face.push(next);
            let mut found = n;
            for o in 0..n {
                if !el(&used, o)? && (el(at0, o)? == next || el(at1, o)? == next) {
                    if found != n {
                        return Err(Refusal::invalid(
                            "SmBlendSetback: a face lies between more than two of the rounds",
                        ));
                    }
                    found = o;
                }
            }
            if found == n {
                return Err(not_closed());
            }
            rev = el(at1, found)? == next;
            r = found;
        }
        let mut face_used = vec![false; n];
        for &f in &cycle_face {
            let slot = el_mut(&mut face_used, f)?;
            if *slot {
                return Err(not_closed());
            }
            *slot = true;
        }
    }
    if any_curved {
        if k != 1 || probe.as_ref().is_some_and(|p| !p.fill) {
            return Err(Refusal::invalid(
                "SmBlendSetback: beside a curved face only a G1 fill is built, and probed only as the fill itself",
            ));
        }
        stats.curved_fills += 1;
        let margin = probe.as_ref().is_some_and(|p| p.rounding_margin);
        let above: Vec<bool> = rounds.iter().map(|r| r.corner_above).collect();
        let input = curved::CurvedInput {
            faces,
            above: &above,
            jets: &jets,
            qs: &qs,
            round: &cycle_round,
            face: &cycle_face,
            rev: &cycle_rev,
            spring_lifts,
            tol,
            margin,
        };
        return kept::kept_or(&input, stats, |stats| {
            curved::graph_g1_curved(&input, stats)
        });
    }
    if k == 1 {
        return graph::graph_g1(
            &graph::GraphInput {
                faces,
                rounds,
                jets: &jets,
                qs: &qs,
                round: &cycle_round,
                face: &cycle_face,
                rev: &cycle_rev,
                tol,
            },
            stats,
            probe,
        );
    }
    let face_of = |m: usize| -> Result<&Face> { el_ref(faces, el(&cycle_face, m % n)?) };

    // the domain
    let nf = n as f64;
    let bs: Vec<Point2> = (0..n)
        .map(|m| {
            Point2::new(
                det::cos(2.0 * PI * m as f64 / nf),
                det::sin(2.0 * PI * m as f64 / nf),
            )
        })
        .collect();
    let mut ts: Vec<Vec2> = Vec::with_capacity(n);
    for m in 0..n {
        ts.push((el(&bs, (m + 1) % n)? - el(&bs, m)?).unitize()?);
    }
    let mut sigma: Vec<Vec2> = Vec::with_capacity(n);
    for m in 0..n {
        sigma.push(el(&ts, m)? + el(&ts, (m + n - 1) % n)?);
    }

    // the setback patches' first k + 1 rows, from the rounds: homogeneous Hermite data at
    // u = 0, the rail parameter run toward the corner at a speed lambda giving the patch a
    // speed across of its spoke (from its end section's middle to the middle of the end
    // sections' middles). Half that left saddles in the box corner's setback patches
    // (Gaussian curvature down to -0.82 at r 2, against the corner ball's 0.25); the whole
    // spoke, -0.25
    let mut round_rows: Vec<Vec<Vec<Hom>>> = Vec::with_capacity(n); // [m][i][j], i = 0 ..= k
    {
        let mut mids: Vec<Point3> = Vec::with_capacity(n);
        let mut centre = Vec3::ZERO;
        let mut speeds: Vec<f64> = Vec::with_capacity(n);
        for &r in &cycle_round {
            // the end section's middle and its speed along there on the rows the patch takes:
            // by s in the section's standard form, or `geometric_rows`' beside circles of a fill
            // G1 to its faces; the middle of the geometry's parameter across, not of the round's
            // own (tangency-labs/solidcore#2697)
            let jets_r = el_ref(&jets, r)?;
            let m0 = row_middle(el_ref(jets_r, 0)?)?;
            let m1 = row_middle(el_ref(jets_r, 1)?)?;
            let point = euclid(&m0);
            let speed = (xyz(&m1) - point * m1[3]) / m0[3];
            mids.push(point);
            speeds.push(speed.length());
            centre += point * (1.0 / nf);
        }
        for m in 0..n {
            let r = el(&cycle_round, m)?;
            let round = el_ref(rounds, r)?;
            let speed = el(&speeds, m)?;
            if !(speed > 0.0) {
                return Err(Refusal::invalid(
                    "SmBlendSetback: a round does not move along its rails at its end",
                ));
            }
            let mut lambda = (el(&mids, m)? - centre).length() / speed;
            if !round.corner_above {
                lambda = -lambda;
            }
            let q = el(&qs, r)?;
            let rev = el(&cycle_rev, m)?;
            let jets_r = el_ref(&jets, r)?;
            let mut hs = vec![vec![HOM_ZERO; q + 1]; k + 1];
            let mut scale = 1.0;
            for (j, hj) in hs.iter_mut().enumerate() {
                let jet = el_ref(jets_r, j)?;
                for (c, hjc) in hj.iter_mut().enumerate() {
                    let cc = if rev { q - c } else { c };
                    *hjc = el(jet, cc)?;
                    for x in hjc.iter_mut() {
                        *x *= scale;
                    }
                }
                scale *= lambda;
            }
            let mut rows = vec![vec![HOM_ZERO; q + 1]; k + 1];
            for c in 0..=q {
                let r0 = el(el_ref(&hs, 0)?, c)?;
                *el_mut(el_mut(&mut rows, 0)?, c)? = r0;
                if k >= 1 {
                    let r1 = axpy(&r0, 1.0 / big_n as f64, el_ref(el_ref(&hs, 1)?, c)?);
                    *el_mut(el_mut(&mut rows, 1)?, c)? = r1;
                    if k >= 2 {
                        let mut h = axpy(&HOM_ZERO, 2.0, &r1);
                        h = axpy(&h, -1.0, &r0);
                        let r2 = axpy(
                            &h,
                            1.0 / (big_n * (big_n - 1)) as f64,
                            el_ref(el_ref(&hs, 2)?, c)?,
                        );
                        *el_mut(el_mut(&mut rows, 2)?, c)? = r2;
                    }
                }
            }
            // they must meet the faces to the faces' order kf: their first and last kf + 1
            // columns on the faces' planes
            for row in &rows {
                for c in 0..=kf {
                    for e in 0..2 {
                        let col = if e == 0 {
                            c
                        } else {
                            q.checked_sub(c).ok_or_else(past_table)?
                        };
                        let h = el_ref(row, col)?;
                        let face = face_of(m + e)?;
                        if !(h[3] > 0.0) {
                            return Err(Refusal::invalid(
                                "SmBlendSetback: a round's weights must be positive",
                            ));
                        }
                        if (euclid(h) - face.point).dot(face.normal).abs() > tol {
                            return Err(Refusal::invalid(
                                "SmBlendSetback: a round does not meet its faces to the fill's order at its end (a G1 round is eased first for a G2 fill)",
                            ));
                        }
                    }
                }
            }
            round_rows.push(rows);
        }
    }

    // the corner's convexity and the certificate's axis e (the graph fill's rule): each
    // round's section midpoint against its faces, e into the material at a convex corner
    // and out of it at a concave one; a corner of mixed convexity has its own ruling (the
    // lifted normal field) and is not certified here
    let mut sum_axis = Vec3::ZERO;
    let mut convex = 0i32;
    for m in 0..n {
        let face = face_of(m)?;
        sum_axis += face.normal;
        let rows_m = el_ref(&round_rows, m)?;
        let h0 = el_ref(rows_m, 0)?;
        let q = h0.len() - 1;
        let mut mh = HOM_ZERO;
        for (c, hc) in h0.iter().enumerate() {
            mh = axpy(&mh, binomial(q, c)? / det::powf(2.0_f64, q as f64), hc);
        }
        let mid = Point3::new(mh[0] / mh[3], mh[1] / mh[3], mh[2] / mh[3]);
        let side = if (mid - face.point).dot(face.normal) < 0.0 {
            1i32
        } else {
            -1i32
        };
        if convex != 0 && side != convex {
            convex = 0;
            break;
        }
        convex = side;
    }
    let cert_axis = if convex != 0 {
        Some((sum_axis * if convex > 0 { -1.0 } else { 1.0 }).unitize()?)
    } else {
        None
    };

    // the interior map's degree: the least from 2k + 1 at which its conditions can be met
    // and no patch's control net turns back
    let mut turned_back = false;
    for d in big_n..=9 {
        let mono = monomials(d);
        let mc = mono.len();
        let unknowns = 3 * mc;

        // each edge's rows from F per monomial: D0, D1, D2 (degree d across)
        let mut edge_basis: Vec<Vec<Vec<Bern>>> = vec![vec![vec![Vec::new(); mc]; k + 1]; n];
        for (m, eb) in edge_basis.iter_mut().enumerate() {
            let b0 = el(&bs, m)?;
            let b1 = el(&bs, (m + 1) % n)?;
            let x = [b0.x, b1.x];
            let y = [b0.y, b1.y];
            let d0 = el(&sigma, m)?;
            let d1 = -el(&sigma, (m + 1) % n)?;
            let dx = [d0.x, d1.x];
            let dy = [d0.y, d1.y];
            let dxx = bern_mul(&dx, &dx)?;
            let dxy = bern_mul(&dx, &dy)?;
            let dyy = bern_mul(&dy, &dy)?;
            for (j, &(a, b)) in mono.iter().enumerate() {
                *el_mut(el_mut(eb, 0)?, j)? = along_line(a, b, &x, &y, d)?;
                // D1: x^a y^b differentiated along the field: a x^(a-1) y^b dx + b x^a
                // y^(b-1) dy
                let mut s1 = vec![0.0; d + 1];
                if a >= 1 {
                    let t =
                        bern_elevate(&bern_mul(&along_line(a - 1, b, &x, &y, d - 1)?, &dx)?, d)?;
                    for (si, &ti) in s1.iter_mut().zip(&t) {
                        *si += a as f64 * ti;
                    }
                }
                if b >= 1 {
                    let t =
                        bern_elevate(&bern_mul(&along_line(a, b - 1, &x, &y, d - 1)?, &dy)?, d)?;
                    for (si, &ti) in s1.iter_mut().zip(&t) {
                        *si += b as f64 * ti;
                    }
                }
                *el_mut(el_mut(eb, 1)?, j)? = s1;
                if k >= 2 {
                    let mut s2 = vec![0.0; d + 1];
                    if a >= 2 {
                        let t = bern_elevate(
                            &bern_mul(&along_line(a - 2, b, &x, &y, d - 2)?, &dxx)?,
                            d,
                        )?;
                        for (si, &ti) in s2.iter_mut().zip(&t) {
                            *si += (a * (a - 1)) as f64 * ti;
                        }
                    }
                    if a >= 1 && b >= 1 {
                        let t = bern_elevate(
                            &bern_mul(&along_line(a - 1, b - 1, &x, &y, d - 2)?, &dxy)?,
                            d,
                        )?;
                        for (si, &ti) in s2.iter_mut().zip(&t) {
                            *si += 2.0 * a as f64 * b as f64 * ti;
                        }
                    }
                    if b >= 2 {
                        let t = bern_elevate(
                            &bern_mul(&along_line(a, b - 2, &x, &y, d - 2)?, &dyy)?,
                            d,
                        )?;
                        for (si, &ti) in s2.iter_mut().zip(&t) {
                            *si += (b * (b - 1)) as f64 * ti;
                        }
                    }
                    *el_mut(el_mut(eb, 2)?, j)? = s2;
                }
            }
        }
        // each interior part's net per monomial, degree (d, d): corners (0, 0) the centre,
        // (1, 0) the middle of edge q, (1, 1) B_q, (0, 1) the middle of edge q - 1
        let mut part_basis: Vec<Vec<Tensor>> = Vec::with_capacity(n);
        for q in 0..n {
            let c = Point2::new(0.0, 0.0);
            let bq = el(&bs, q)?;
            let bn = el(&bs, (q + 1) % n)?;
            let bp = el(&bs, (q + n - 1) % n)?;
            let mq = Point2::new((bq.x + bn.x) * 0.5, (bq.y + bn.y) * 0.5);
            let mp = Point2::new((bq.x + bp.x) * 0.5, (bq.y + bp.y) * 0.5);
            let tx = Tensor {
                p: 1,
                q: 1,
                c: vec![c.x, mp.x, mq.x, bq.x],
            };
            let ty = Tensor {
                p: 1,
                q: 1,
                c: vec![c.y, mp.y, mq.y, bq.y],
            };
            let mut parts = Vec::with_capacity(mc);
            for &(a, b) in &mono {
                parts.push(over_patch(a, b, &tx, &ty, d)?);
            }
            part_basis.push(parts);
        }

        // the nets for a given vector of F's coefficients x[c M + j]
        let nets = |xs: &[f64]| -> Result<Vec<Net>> {
            let mut out: Vec<Net> = Vec::with_capacity(2 * n);
            for m in 0..n {
                let qv = el(&qs, el(&cycle_round, m)?)?.max(d);
                let mut net = Net {
                    p: big_n,
                    q: qv,
                    pts: vec![HOM_ZERO; (big_n + 1) * (qv + 1)],
                };
                // the round's rows, raised across to qv
                let rows_m = el_ref(&round_rows, m)?;
                for i in 0..=k {
                    let row = el_ref(rows_m, i)?;
                    for c in 0..4 {
                        let mut s: Bern = Vec::with_capacity(row.len());
                        for h in row {
                            s.push(el(h, c)?);
                        }
                        let s = bern_elevate(&s, qv)?;
                        for j in 0..=qv {
                            *el_mut(el_mut(&mut net.pts, i * (qv + 1) + j)?, c)? = el(&s, j)?;
                        }
                    }
                }
                // F's: E0 = D0, E1 = -D1, E2 = D2 at u = 1
                let eb = el_ref(&edge_basis, m)?;
                let mut es = vec![vec![HOM_ZERO; qv + 1]; k + 1];
                for (l, el_row) in es.iter_mut().enumerate() {
                    let ebl = el_ref(eb, l)?;
                    for c in 0..3 {
                        let mut s = vec![0.0; d + 1];
                        for j in 0..mc {
                            let x = el(xs, c * mc + j)?;
                            if x == 0.0 {
                                continue;
                            }
                            let ebj = el_ref(ebl, j)?;
                            for (i, si) in s.iter_mut().enumerate() {
                                *si += x * el(ebj, i)?;
                            }
                        }
                        let s = bern_elevate(&s, qv)?;
                        let sign = if l == 1 { -1.0 } else { 1.0 };
                        for (j, h) in el_row.iter_mut().enumerate() {
                            *el_mut(h, c)? = sign * el(&s, j)?;
                        }
                    }
                }
                for j in 0..=qv {
                    let mut pn = el(el_ref(&es, 0)?, j)?;
                    pn[3] = 1.0;
                    *el_mut(&mut net.pts, big_n * (qv + 1) + j)? = pn;
                    let pn1 = axpy(&pn, -1.0 / big_n as f64, el_ref(el_ref(&es, 1)?, j)?);
                    *el_mut(&mut net.pts, (big_n - 1) * (qv + 1) + j)? = pn1;
                    if k >= 2 {
                        let mut h = axpy(&HOM_ZERO, 2.0, &pn1);
                        h = axpy(&h, -1.0, &pn);
                        *el_mut(&mut net.pts, (big_n - 2) * (qv + 1) + j)? = axpy(
                            &h,
                            1.0 / (big_n * (big_n - 1)) as f64,
                            el_ref(el_ref(&es, 2)?, j)?,
                        );
                    }
                }
                out.push(net);
            }
            for parts in &part_basis {
                let mut net = Net {
                    p: d,
                    q: d,
                    pts: vec![[0.0, 0.0, 0.0, 1.0]; (d + 1) * (d + 1)],
                };
                for c in 0..3 {
                    for (j, part) in parts.iter().enumerate() {
                        let x = el(xs, c * mc + j)?;
                        if x == 0.0 {
                            continue;
                        }
                        for (h, &pc) in net.pts.iter_mut().zip(&part.c) {
                            *el_mut(h, c)? += x * pc;
                        }
                    }
                }
                out.push(net);
            }
            Ok(out)
        };
        // the conditions: F's rows of each setback patch, their first kf + 1 columns on face
        // m's plane and their last kf + 1 on face m + 1's
        let conditions = |nets: &[Net]| -> Result<Vec<f64>> {
            let mut out = Vec::new();
            for m in 0..n {
                let net = el_ref(nets, m)?;
                for i in big_n - k..=big_n {
                    for c in 0..=kf {
                        for e in 0..2 {
                            let col = if e == 0 {
                                c
                            } else {
                                net.q.checked_sub(c).ok_or_else(past_table)?
                            };
                            let h = el_ref(&net.pts, i * (net.q + 1) + col)?;
                            let face = face_of(m + e)?;
                            let nrm = face.normal;
                            out.push(
                                nrm.x * h[0] + nrm.y * h[1] + nrm.z * h[2]
                                    - nrm.dot(face.point) * h[3],
                            );
                        }
                    }
                }
            }
            Ok(out)
        };

        // both affine in x: their matrices column by column
        let mut bases = GaussBases::default();
        let x0 = vec![0.0; unknowns];
        let nets0 = nets(&x0)?;
        let c0 = conditions(&nets0)?;
        // the bending energy's terms, each squared and summed
        let mut e0 = Vec::new();
        for net in &nets0 {
            e0.extend(bases.energy_rows(net)?);
        }
        let (lc, le) = (c0.len(), e0.len());
        let mut ac = vec![0.0; lc * unknowns];
        let mut ae = vec![0.0; le * unknowns];
        // the energy's change per unknown by each net's map (EnergyMap: the unknowns move
        // only coordinates, never a weight), not the energy worked out again at every unknown
        let maps = nets0
            .iter()
            .map(|net| EnergyMap::of(net, &mut bases))
            .collect::<Result<Vec<_>>>()?;
        let per_net = GX.len() * GX.len() * 9;
        if le != per_net * nets0.len() {
            return Err(past_table().into());
        }
        let mut col = vec![0.0; le];
        for u in 0..unknowns {
            let mut xs = vec![0.0; unknowns];
            *el_mut(&mut xs, u)? = 1.0;
            let nets_u = nets(&xs)?;
            let cu = conditions(&nets_u)?;
            for i in 0..lc {
                *el_mut(&mut ac, i * unknowns + u)? = el(&cu, i)? - el(&c0, i)?;
            }
            for (p, ((map, from), to)) in maps.iter().zip(&nets0).zip(&nets_u).enumerate() {
                let out = col
                    .get_mut(p * per_net..(p + 1) * per_net)
                    .ok_or_else(past_table)?;
                if map.change(from, to, out)?.is_none() {
                    // a weight moved (none does): the energy's difference, as worked out at both
                    let (e_to, e_from) = (bases.energy_rows(to)?, bases.energy_rows(from)?);
                    for ((o, &a), &b) in out.iter_mut().zip(&e_to).zip(&e_from) {
                        *o = a - b;
                    }
                }
            }
            for (i, &x) in col.iter().enumerate() {
                *el_mut(&mut ae, i * unknowns + u)? = x;
            }
        }
        let mut rhs = vec![0.0; lc];
        let mut size = 0.0;
        for (ri, &ci) in rhs.iter_mut().zip(&c0) {
            *ri = -ci;
            size = smax(size, ci.abs());
        }
        let Some(Affine { x0: xp, z }) =
            affine_solutions(ac, rhs, lc, unknowns, 1.0e-9 * (1.0 + size))?
        else {
            continue;
        };
        if z.is_empty() {
            continue;
        }
        // the energy over x = xp + Z y
        let free = z.len();
        let (mm, rr) = energy_over(&ae, &e0, &xp, &z, unknowns)?;
        let Some(y) = least_squares(mm, rr, le, free, 1.0e-12)? else {
            continue;
        };
        let mut xs = xp;
        for (zf, &yf) in z.iter().zip(&y) {
            for (xu, &zu) in xs.iter_mut().zip(zf) {
                *xu += zu * yf;
            }
        }
        let fill_nets = nets(&xs)?;
        let cs = conditions(&fill_nets)?;
        let mut worst = 0.0;
        for &c in &cs {
            worst = smax(worst, c.abs());
        }
        if !(worst <= 1.0e-3 * tol) {
            continue;
        }

        // no fold, at any convexity mix (owner, 2026-11-13): every patch's normal certified
        // regular and one-signed against the outward normal of its round (a setback patch:
        // the round's at its section's middle, the bisector of its faces' outward normals)
        // or of the corner (an interior part: the faces' outward normals summed), and of one
        // sign over the whole fill, so that its parts face one way (saddle::certified_side)
        let mut outward = Vec3::ZERO;
        for m in 0..n {
            outward += face_of(m)?.normal;
        }
        let outward = outward.unitize()?;
        let mut facing = 0.0;
        for (i, net) in fill_nets.iter().enumerate() {
            let d = if i < n {
                (face_of(i)?.normal + face_of(i + 1)?.normal).unitize()?
            } else {
                outward
            };
            let side = saddle::certified_side(net, d)?;
            if side == 0.0 || (facing != 0.0 && side != facing) {
                return Err(Refusal::unbuildable(
                    CornerStep::SetbackFillMayFold,
                    "SmBlendSetback: the fill's normal is not certified regular and to one side of its rounds' (the fill may fold)",
                ));
            }
            facing = side;
        }
        for m in 0..n {
            let (sp, _, _) = first(el_ref(&fill_nets, m)?, 1.0, 0.25)?;
            let (qp, _, _) = first(el_ref(&fill_nets, n + m)?, 1.0, 0.5)?;
            if !((sp - qp).length() <= tol) {
                return Err(Refusal::unbuildable(
                    CornerStep::SetbackPatchMissesInterior,
                    "SmBlendSetback: a setback patch does not meet the interior",
                ));
            }
        }

        // the fill's convexity certified (the issue's ask), as the G1 fill's is: every
        // patch's curvature forms positive semidefinite to the certificate's tolerance.
        // A degree that does not certify leaves the next to try; none does and the
        // refusal below names it. A corner of mixed convexity keeps the fold certificate
        // above (its ruling is the lifted normal field's, not this one).
        if let Some(e_axis) = cert_axis
            .filter(|_| certify_convexity && order == 2 && faces.iter().all(|f| !f.is_curved()))
        {
            let marks = certify::sides_on_planes(&fill_nets, n, faces, &cycle_face);
            if certify::certified_convex(&fill_nets, &marks, e_axis, 6)?.is_err() {
                stats.uncertified = true;
                continue;
            }
        }

        // the surfaces
        let mut patches = Vec::with_capacity(2 * n);
        for net in &fill_nets {
            let mut pts = Vec::with_capacity(net.pts.len());
            let mut ws = Vec::with_capacity(net.pts.len());
            let mut rational = false;
            for h in &net.pts {
                if !(h[3] > 0.0) {
                    return Err(SolidError::blend(
                        OP,
                        BlendFailure::CornerUnbuildable(CornerStep::SetbackPatchWeightNotPositive),
                    )
                    .into());
                }
                pts.push(euclid(h));
                ws.push(h[3]);
                if h[3] != 1.0 {
                    rational = true;
                }
            }
            let um = [net.p + 1, net.p + 1];
            let vm = [net.q + 1, net.q + 1];
            let knots = [0.0, 1.0];
            patches.push(BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: net.p,
                v_degree: net.q,
                control_points: &pts,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &um,
                v_multiplicities: &vm,
                u_knots: &knots,
                v_knots: &knots,
                knot_type: KnotType::Unspecified,
                weights: if rational { Some(ws.as_slice()) } else { None },
                uv_domain: None,
            })?);
        }
        // a patch whose control net turns back is not taken (#16408): `check_brep` refuses
        // the body it makes (its `SmBSplineSurface` test #5), so the next degree is tried, as
        // the G1 fill beside a curved face holds its nets to the same test
        // (`curved::net_monotone`)
        if !nets_never_turn_back(&patches)? {
            turned_back = true;
            continue;
        }
        return Ok(Fill {
            patches,
            round: cycle_round,
            face: cycle_face,
            reversed: cycle_rev,
            degree: d,
        });
    }
    Err(if turned_back {
        Refusal::unbuildable(CornerStep::SetbackG2NetTurnsBack, SETBACK_G2_NET_TURNS_BACK)
    } else if stats.uncertified {
        Refusal::unbuildable(
            CornerStep::SetbackNoInteriorMap,
            "SmBlendSetback: no G2 fill up to degree 9 is certified convex at these setbacks",
        )
    } else {
        Refusal::unbuildable(
            CornerStep::SetbackNoInteriorMap,
            "SmBlendSetback: no interior map up to degree 9 meets the setback patches' conditions",
        )
    })
}

/// The refusal of a G2 fill whose every interior map up to degree 9 that meets the setback
/// patches' conditions leaves a patch whose control net turns back (#16408).
pub const SETBACK_G2_NET_TURNS_BACK: &str =
    "SmBlendSetback: every G2 fill up to degree 9 has a patch whose control net turns back";

/// Whether no patch has a control net whose rows or columns turn back: the predicate of
/// `check_brep`'s `SmBSplineSurface` test #5
/// ([`grid_has_non_monotonic_points_to_rounding`]), each patch open both ways.
fn nets_never_turn_back(patches: &[BSplineSurface]) -> Result<bool> {
    for patch in patches {
        let net = patch.control_point_net()?;
        if grid_has_non_monotonic_points_to_rounding(&net.points, net.v_count, false, false)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `SmBlendSetback::Containment`: the most any patch of `fill` stands past a face out of the
/// corner (positive: past it): out of the material for a convex corner (`convex`), into it
/// for a concave one. A certified bound: every patch lies in the convex hull of its control
/// points (weights positive). Not the fork (solidcore#2904): where that hull stands more than
/// `tol` past a plane, the bound is tightened on the patch itself ([`plane_bound`], polling
/// `k`'s cancel token), so a fill on the material's side is not refused for its control net. Beside a curved face
/// (solidcore#2343): 0 where every patch is certified on the material's side of every face,
/// by the faces' implicit forms, else `f64::INFINITY` (the fork's `HUGE_VAL`, 37c9e1d).
///
/// # Errors
/// `SM_ERR_INVALID_INPUT` for an empty fill; [`CornerInput::FillNotFromSetbackSplit`]
/// (`SM_ERR`) for a patch with a weight not positive or with more control points than a
/// one-span net holds (beside a curved face also: of more than one span, with fewer control
/// points than that net, or of degree below 2 across a face it lies on).
pub fn containment(k: &Kernel, fill: &Fill, faces: &[Face], convex: bool, tol: f64) -> Result<f64> {
    if fill.patches.is_empty() {
        return Err(SolidError::invalid_input(
            OP,
            "SmBlendSetback: an empty fill",
        ));
    }
    if faces.iter().any(Face::is_curved) {
        return curved::containment_curved(fill, faces, convex);
    }
    let side = if convex { 1.0 } else { -1.0 };
    let mut worst = f64::NEG_INFINITY;
    for patch in &fill.patches {
        let canonical = patch.canonical()?;
        if canonical.weights.iter().any(|&w| !(w > 0.0)) {
            return Err(fill_not_from_split()); // a patch with a weight not positive
        }
        let one_span = canonical.u_knots.len() == 2 && canonical.v_knots.len() == 2;
        for face in faces {
            let mut hull = f64::NEG_INFINITY;
            for &pt in &canonical.control_points {
                hull = smax(hull, side * (pt - face.point).dot(face.normal));
            }
            if hull > tol && one_span {
                hull = plane_bound(k, &canonical, face, side, tol)?;
            }
            worst = smax(worst, hull);
        }
    }
    Ok(worst)
}

/// Not the fork's (owner, 2026-11-13): [`containment`] at a corner of any convexity mix, each
/// round's convexity read from the fill (its setback patch's end section's middle on the
/// material's side of its first face: convex). Where every round has one convexity, it is
/// [`containment`]'s. Else each face is held by the rounds beside it: past its plane on
/// their side ([`containment`]'s bound) where they agree; where a convex and a concave round
/// meet on it the fill has no side of it to keep to, and is certified off its kept part
/// instead (`saddle::clear_of_kept_face`), 0 where it is and `f64::INFINITY` where not. A
/// corner of mixed convexity beside a curved face is not taken (`f64::INFINITY`): its kept
/// parts have no test yet.
///
/// # Errors
/// As [`containment`]'s; [`CornerInput::FillNotFromSetbackSplit`] for a fill that is not the
/// setback split's (`2n` patches of one span, its faces among those given),
/// [`CornerStep::SetbackFacesMeetInNoPoint`] (`SM_ERR`) for faces that meet in no one point.
pub fn containment_kept(k: &Kernel, fill: &Fill, faces: &[Face], tol: f64) -> Result<f64> {
    let n = fill.round.len();
    if n < 3
        || fill.patches.len() != 2 * n
        || fill.face.len() != n
        || fill.face.iter().any(|&f| f >= faces.len())
    {
        return Err(fill_not_from_split());
    }
    let mut convex = Vec::new();
    for m in 0..n {
        let patch = el_ref(&fill.patches, m)?;
        let face = el_ref(faces, el(&fill.face, m)?)?;
        let middle = patch.evaluate_point(Point2::new(0.0, 0.5))?;
        convex.push(face.distance(middle).0 < 0.0);
    }
    let first_convex = el(&convex, 0)?;
    if convex.iter().all(|&c| c == first_convex) {
        return containment(k, fill, faces, first_convex, tol);
    }
    if faces.iter().any(Face::is_curved) {
        return Ok(f64::INFINITY);
    }
    let vertex = graph::faces_common_point(faces)
        .ok_or_else(|| corner_step(CornerStep::SetbackFacesMeetInNoPoint))?;
    let mut nets = Vec::new();
    for patch in &fill.patches {
        nets.push(net_of(patch)?);
    }
    let mut worst = f64::NEG_INFINITY;
    for m in 0..n {
        let face = el_ref(faces, el(&fill.face, m)?)?;
        // the round before face m in the cycle (n >= 3)
        let prev = if m == 0 { n - 1 } else { m - 1 };
        let (before, after) = (el(&convex, prev)?, el(&convex, m)?);
        if before == after {
            let side = if after { 1.0 } else { -1.0 };
            for patch in &fill.patches {
                let canonical = patch.canonical()?;
                let mut hull = f64::NEG_INFINITY;
                for &pt in &canonical.control_points {
                    hull = smax(hull, side * (pt - face.point).dot(face.normal));
                }
                if hull > tol {
                    hull = plane_bound(k, &canonical, face, side, tol)?;
                }
                worst = smax(worst, hull);
            }
        } else if saddle::clear_of_kept_face(k, &nets, m, face, vertex, tol)? {
            worst = smax(worst, 0.0);
        } else {
            return Ok(f64::INFINITY);
        }
    }
    Ok(worst)
}

/// A one-span patch's homogeneous net (a stage failure for more than one span or a weight
/// not positive).
fn net_of(patch: &BSplineSurface) -> Result<Net> {
    let canonical = patch.canonical()?;
    if canonical.u_knots.len() != 2 || canonical.v_knots.len() != 2 {
        return Err(fill_not_from_split());
    }
    let rational = canonical.weights.len() == canonical.control_points.len();
    let mut pts = Vec::new();
    for (i, &pt) in canonical.control_points.iter().enumerate() {
        let w = if rational {
            el(&canonical.weights, i)?
        } else {
            1.0
        };
        if !(w > 0.0) {
            return Err(fill_not_from_split());
        }
        pts.push([pt.x * w, pt.y * w, pt.z * w, w]);
    }
    Ok(Net {
        p: canonical.u_degree,
        q: canonical.v_degree,
        pts,
    })
}

/// A certified bound of how far a one-span patch (`canonical`, weights positive) stands past
/// the plane `face` on `side`, tighter than its control net's: the distance is `f / w`, `f`
/// the homogeneous form `w ((X - X0) . N) side` and `w` the weight, both in Bernstein form.
/// Each piece's coefficients bound it there (`f_k / w_k`, the weights positive); a piece
/// bounded past `tol` is halved each way by de Casteljau, up to [`graph::GRAPH_DEPTH`] times,
/// so the bound converges on the patch's own distance [48]. Past `tol` at that depth the bound
/// stands, and the fill is refused by its caller. The pieces are kept on a stack of at most
/// `3 GRAPH_DEPTH + 1`, each polling the kernel's cancel token.
///
/// The bound carries its rounding. With `M` the largest `w_k sum_c |P_kc - X0_c| |N_c|` and
/// `K = 8 + GRAPH_DEPTH (p + q)`: each coefficient of `f` is computed in 8 operations on
/// terms of at most `M`, and a halving's de Casteljau takes `n` rounded sums of convex pairs
/// along a direction of degree `n` (its products by 1/2 exact), so every piece's `f_k` is
/// within `gamma_K M` of its exact value and its `w_k`, convex combinations of the positive
/// weights, within a relative `gamma_K`, at least `w_min (1 - gamma_K)`. The ratio, its
/// division and the final sum then move at most `3 gamma_(K + 2) M / (w_min (1 - gamma_K))`.
/// A computed weight not positive refuses the bound (`f64::INFINITY`).
fn plane_bound(
    k: &Kernel,
    canonical: &crate::nurbs::b_spline_surface::p1::SurfaceCanonical,
    face: &Face,
    side: f64,
    tol: f64,
) -> Result<f64> {
    let (p, q) = (canonical.u_degree, canonical.v_degree);
    let rational = canonical.weights.len() == canonical.control_points.len();
    let mut f = certify::t_make(p, q);
    let mut w = certify::t_make(p, q);
    let (mut most, mut w_min) = (0.0f64, f64::INFINITY);
    for (i, &pt) in canonical.control_points.iter().enumerate() {
        let wi = if rational {
            el(&canonical.weights, i)?
        } else {
            1.0
        };
        let d = pt - face.point;
        let terms = d.x.abs() * face.normal.x.abs()
            + d.y.abs() * face.normal.y.abs()
            + d.z.abs() * face.normal.z.abs();
        most = smax(most, wi * terms);
        w_min = smin(w_min, wi);
        // more control points than a one-span net of degrees (p, q) holds: the caller's fill
        // (a NURBS net built as given does not bound a knot's multiplicity by the degree)
        *w.c.get_mut(i).ok_or_else(fill_not_from_split)? = wi;
        *el_mut(&mut f.c, i)? = wi * side * d.dot(face.normal);
    }
    let ops = 8 + graph::GRAPH_DEPTH * (p + q);
    let shrink = 1.0 - crate::nurbs::math::gamma(ops);
    if !(w_min > 0.0 && shrink > 0.0) {
        return Ok(f64::INFINITY);
    }
    let rounding = 3.0 * crate::nurbs::math::gamma(ops + 2) * most / (w_min * shrink);
    let mut worst = f64::NEG_INFINITY;
    let mut pieces = vec![(f, w, graph::GRAPH_DEPTH)];
    while let Some((f, w, depth)) = pieces.pop() {
        k.check_cancelled(OP)?;
        let mut hull = f64::NEG_INFINITY;
        for (&fi, &wi) in f.c.iter().zip(&w.c) {
            if !(wi > 0.0) {
                return Ok(f64::INFINITY);
            }
            hull = smax(hull, fi / wi);
        }
        if !(hull + rounding > tol) || depth == 0 {
            worst = smax(worst, hull);
            continue;
        }
        let (fa, fb) = certify::t_split(&f, 0)?;
        let (wa, wb) = certify::t_split(&w, 0)?;
        for (fh, wh) in [(&fb, &wb), (&fa, &wa)] {
            let (f0, f1) = certify::t_split(fh, 1)?;
            let (w0, w1) = certify::t_split(wh, 1)?;
            pieces.push((f1, w1, depth - 1));
            pieces.push((f0, w0, depth - 1));
        }
    }
    Ok(worst + rounding)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The energy rows of a net as the G2 fill lays them out (its `energy`): per Gauss
    /// point, `R_uu`, `sqrt 2 R_uv`, `R_vv` of each coordinate times the point's weight.
    fn energy_rows(net: &Net) -> Vec<f64> {
        let mut out = Vec::new();
        for (&gx1, &gw1) in GX.iter().zip(&GW) {
            for (&gx2, &gw2) in GX.iter().zip(&GW) {
                let [ruu, ruv, rvv] = second(net, gx1, gx2).unwrap();
                let w = sqrt(gw1 * gw2);
                for c in 0..3 {
                    out.push(w * ruu.component(c));
                    out.push(w * sqrt(2.0) * ruv.component(c));
                    out.push(w * rvv.component(c));
                }
            }
        }
        out
    }

    #[test]
    fn energy_rows_have_the_bits_of_their_points_taken_one_by_one() {
        let mut bases = GaussBases::default();
        for seed in 1..=20 {
            let (net, moved) = net_and_moved(seed);
            let turned = Net {
                p: net.q,
                q: net.p,
                pts: net.pts.clone(),
            };
            for net in [&net, &moved, &turned] {
                let got = bases.energy_rows(net).unwrap();
                let want = energy_rows(net);
                assert_eq!(got.len(), want.len());
                let same = got
                    .iter()
                    .zip(&want)
                    .all(|(a, b)| a.to_bits() == b.to_bits());
                assert!(same, "seed {seed}, degree ({}, {})", net.p, net.q);
            }
        }
        let short = Net {
            p: 2,
            q: 2,
            pts: vec![[0.0, 0.0, 0.0, 1.0]; 8],
        };
        assert!(bases.energy_rows(&short).is_err());
    }

    /// A rational net of degree (5, 7) with weights of 0.6 .. 1.4 and points spread over a
    /// few units, and one moved in some of its points' coordinates, its weights kept.
    fn net_and_moved(seed: u64) -> (Net, Net) {
        let mut x = seed;
        let mut next = move || {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((x >> 11) as f64) / ((1u64 << 53) as f64)
        };
        let (p, q) = (5, 7);
        let mut pts = Vec::new();
        for _ in 0..(p + 1) * (q + 1) {
            let w = 0.6 + 0.8 * next();
            pts.push([4.0 * next() * w, 4.0 * next() * w, 4.0 * next() * w, w]);
        }
        let net = Net { p, q, pts };
        let mut moved = net.clone();
        for (i, h) in moved.pts.iter_mut().enumerate() {
            if i % 3 == 0 {
                h[i % 2] += 2.0 * next() - 1.0;
            }
            if i % 7 == 0 {
                h[2] -= next();
            }
        }
        (net, moved)
    }

    /// The G2 fill's energy columns by [`EnergyMap`]: the energy's change from a net to one
    /// whose points moved and weights did not is the map applied to the move, to the
    /// rounding of the energies themselves (their difference, as the fill worked it out
    /// before); a net whose weight moved is left to that difference.
    #[test]
    fn an_energy_map_s_change_is_the_change_of_the_energy() {
        for seed in 1..6 {
            let (net, moved) = net_and_moved(seed);
            let mut bases = GaussBases::default();
            let map = EnergyMap::of(&net, &mut bases).unwrap();
            let mut out = vec![0.0; GX.len() * GX.len() * 9];
            assert!(map.change(&net, &moved, &mut out).unwrap().is_some());
            let (e1, e0) = (energy_rows(&moved), energy_rows(&net));
            let scale = e1.iter().chain(&e0).fold(0.0f64, |m, x| m.max(x.abs()));
            assert!(scale > 1.0);
            let mut moved_rows = 0;
            for (i, ((&o, &a), &b)) in out.iter().zip(&e1).zip(&e0).enumerate() {
                assert!(
                    (o - (a - b)).abs() <= 1e-12 * scale,
                    "seed {seed} row {i}: {o} vs {}",
                    a - b
                );
                if (a - b).abs() > 1e-6 * scale {
                    moved_rows += 1;
                }
            }
            assert!(moved_rows > out.len() / 4, "{moved_rows}");
            // no move, no change
            assert!(map.change(&net, &net, &mut out).unwrap().is_some());
            assert!(out.iter().all(|&x| x == 0.0));
            // a weight moved: not the map's
            let mut heavier = moved.clone();
            heavier.pts[5][3] *= 1.5;
            assert!(map.change(&net, &heavier, &mut out).unwrap().is_none());
        }
    }

    fn smoothstep(s: f64) -> f64 {
        10.0 * s * s * s - 15.0 * s * s * s * s + 6.0 * s * s * s * s * s
    }

    fn bernstein(coef: &[f64], s: f64) -> f64 {
        let n = coef.len() - 1;
        coef.iter()
            .enumerate()
            .map(|(i, c)| {
                c * binomial(n, i).unwrap()
                    * det::powi(s, i as i32)
                    * det::powi(1.0 - s, (n - i) as i32)
            })
            .sum()
    }

    /// A quarter of the unit circle about the z axis from (1, 0) to (0, 1), as the rational
    /// quadratic arc, carried up z from 0 to 1: a one-span patch of degree (2, 1).
    fn quarter_cylinder() -> BSplineSurface {
        let h = 0.5f64.sqrt();
        let mut pts = Vec::new();
        let mut ws = Vec::new();
        for (x, y, w) in [(1.0, 0.0, 1.0), (1.0, 1.0, h), (0.0, 1.0, 1.0)] {
            for z in [0.0, 1.0] {
                pts.push(Point3::new(x, y, z));
                ws.push(w);
            }
        }
        BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 2,
            v_degree: 1,
            control_points: &pts,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[3, 3],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(ws.as_slice()),
            uv_domain: None,
        })
        .unwrap()
    }

    /// The quarter cylinder stands at most 1 past the plane through the axis square to
    /// (1, 1, 0) / sqrt 2 (at 45 degrees), its control net sqrt 2 (the arc's middle point). The
    /// bound is the net's where that is within the tolerance; past it, it is taken on the patch:
    /// never below the patch's own 1, within a tolerance a thousandth above 1 (the halved nets
    /// close in on the arc quadratically), and still past one below.
    #[test]
    fn a_patch_past_a_plane_is_bounded_on_itself_where_its_net_passes_the_tolerance() {
        let fill = Fill {
            patches: vec![quarter_cylinder()],
            round: Vec::new(),
            face: Vec::new(),
            reversed: Vec::new(),
            degree: 2,
        };
        let k = Kernel::default();
        let n = Vec3::new(1.0, 1.0, 0.0) * 0.5f64.sqrt();
        let plane = [Face::plane(Point3::new(0.0, 0.0, 0.0), n)];
        let net = containment(&k, &fill, &plane, true, 2.0).unwrap();
        assert!((net - 2f64.sqrt()).abs() < 1e-15, "{net}");
        let within = containment(&k, &fill, &plane, true, 1.001).unwrap();
        assert!((1.0..=1.001).contains(&within), "{within}");
        let past = containment(&k, &fill, &plane, true, 0.9).unwrap();
        assert!(past >= 1.0 && past < 2f64.sqrt(), "{past}");
        // on a concave corner's side the net is within any tolerance: its ends, -1 / sqrt 2
        let concave = containment(&k, &fill, &plane, false, 1e-6).unwrap();
        assert!((concave + 0.5f64.sqrt()).abs() < 1e-15, "{concave}");
        // the halving polls the kernel's cancel token; the net's bound needs none
        let mut k = Kernel::default();
        let token = crate::kernel::CancelToken::new();
        k.set_cancel_token(token.clone());
        token.cancel();
        assert_eq!(
            containment(&k, &fill, &plane, true, 0.9),
            Err(SolidError::cancelled(OP))
        );
        assert!(containment(&k, &fill, &plane, true, 2.0).is_ok());
    }

    #[test]
    fn the_law_restricted_to_a_span_is_the_smoothstep_there() {
        let ramps = [EaseRamp { from: 2.0, to: 6.0 }];
        let coef = ease_law_on_span(&ramps, 3.0, 5.0).unwrap();
        for s in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let x = 3.0 + 2.0 * s;
            let w = smoothstep((x - 2.0) / 4.0);
            assert!((bernstein(&coef, s) - w).abs() < 1e-14, "{s}");
        }
        // falling ramp: 1 at its `to` (the smaller parameter)
        let ramps = [EaseRamp { from: 6.0, to: 2.0 }];
        let coef = ease_law_on_span(&ramps, 2.0, 6.0).unwrap();
        assert!((bernstein(&coef, 0.0) - 1.0).abs() < 1e-15);
        assert!(bernstein(&coef, 1.0).abs() < 1e-15);
        // beyond `to` the law is 1, before `from` 0
        assert_eq!(ease_law_on_span(&ramps, 0.0, 2.0).unwrap(), vec![1.0; 6]);
        assert_eq!(ease_law_on_span(&ramps, 6.0, 9.0).unwrap(), vec![0.0; 6]);
    }

    #[test]
    fn two_ramps_over_one_span_are_refused() {
        let ramps = [
            EaseRamp { from: 0.0, to: 4.0 },
            EaseRamp { from: 1.0, to: 5.0 },
        ];
        assert!(ease_law_on_span(&ramps, 2.0, 3.0).is_err());
        // one easing where another is already through
        let ramps = [
            EaseRamp { from: 0.0, to: 1.0 },
            EaseRamp { from: 2.0, to: 4.0 },
        ];
        assert!(ease_law_on_span(&ramps, 2.5, 3.0).is_err());
    }

    /// Two ramps over one span are a typed `Failed`, with the `SM_ERR` status the bare
    /// status had; a refusal's error carries its reason.
    #[test]
    fn a_round_of_degree_zero_across_is_invalid_input() {
        let mut h = vec![vec![[0.0, 0.0, 0.0, 1.0]; 1]; 2];
        let refusal = standard_form_across(&mut h, 0, 1).unwrap_err();
        assert_eq!(
            refusal.error.blend_failure(),
            Some(&BlendFailure::CornerInputInvalid {
                input: CornerInput::RoundOfDegreeZeroAcross,
                entity: None,
            })
        );
        assert_eq!(refusal.error.kind(), crate::error::ErrorKind::InvalidInput);
        assert_eq!(
            crate::error::upstream_status(&refusal.error),
            Some(crate::error::SM_ERR)
        );
    }

    #[test]
    fn two_ramps_over_one_span_overlap() {
        let ramps = [
            EaseRamp { from: 0.0, to: 4.0 },
            EaseRamp { from: 1.0, to: 5.0 },
        ];
        let err = ease_law_on_span(&ramps, 2.0, 3.0).unwrap_err();
        assert!(matches!(
            err.blend_failure(),
            Some(BlendFailure::EaseNotBuilt(EaseStop::RampsOverlap))
        ));
        assert_eq!(
            crate::error::upstream_status(&err),
            Some(crate::error::SM_ERR)
        );
        let refusal = Refusal::unbuildable(CornerStep::SetbackFillNotCertified, "why");
        assert_eq!(refusal.reason, Some("why"));
        assert_eq!(
            refusal.error.blend_failure(),
            Some(&BlendFailure::CornerUnbuildable(
                CornerStep::SetbackFillNotCertified
            ))
        );
        assert_eq!(
            crate::error::upstream_status(&refusal.error),
            Some(crate::error::SM_ERR)
        );
    }

    /// The setback corner's geometric stops are named steps of its construction, refusals
    /// of the geometry, each with the `SM_ERR` status the bare status had.
    #[test]
    fn the_setback_stops_are_named_steps_with_their_status() {
        use crate::error::ErrorKind;
        for (step, kind) in [
            (CornerStep::RoundEndCurvatureUnbounded, ErrorKind::NotFound),
            (CornerStep::SetbackBasePointsCoincide, ErrorKind::Degenerate),
            (CornerStep::SetbackBaseSidesParallel, ErrorKind::Degenerate),
            (
                CornerStep::SetbackFacePointOffFace,
                ErrorKind::NotWithinTolerance,
            ),
            (CornerStep::SetbackFacesMeetInNoPoint, ErrorKind::Degenerate),
            (CornerStep::SetbackFillNotCertified, ErrorKind::NotFound),
            (CornerStep::SetbackMarginInfeasible, ErrorKind::NotFound),
            (CornerStep::SetbackMarginUnresolved, ErrorKind::NotFound),
            (CornerStep::SetbackRailEndsCoincide, ErrorKind::Degenerate),
            (
                CornerStep::SetbackSpringEndsHalfTurnApart,
                ErrorKind::Unsupported,
            ),
            (CornerStep::SetbackSpringPointAtPole, ErrorKind::Degenerate),
            (CornerStep::SetbackSpringPointOnAxis, ErrorKind::Degenerate),
        ] {
            let err = corner_step(step);
            assert_eq!(
                err.blend_failure(),
                Some(&BlendFailure::CornerUnbuildable(step))
            );
            assert_eq!(err.kind(), kind, "{step:?}");
            assert!(!err.is_defect(), "{step:?}");
            assert_eq!(
                crate::error::upstream_status(&err),
                Some(crate::error::SM_ERR),
                "{step:?}"
            );
            // a refusal from a step keeps no reason, as the bare status's did
            assert_eq!(Refusal::from(err).reason, None);
        }
    }

    /// An index past one of the fill's tables is a `Defect` with the `SM_ERR` status the
    /// bare status had.
    #[test]
    fn an_index_past_a_table_is_a_defect() {
        let err = el(&[1.0, 2.0], 2).unwrap_err();
        assert_eq!(err, past_table());
        assert_eq!(
            err.blend_failure(),
            Some(&BlendFailure::Defect { why: WHY_TABLE })
        );
        assert_eq!(
            crate::error::upstream_status(&err),
            Some(crate::error::SM_ERR)
        );
    }

    /// A fill whose face indices are past the faces given is not the setback split's: the
    /// caller's input, checked on entry, not an index past a table.
    #[test]
    fn a_kept_containment_with_a_face_past_the_faces_is_invalid_input() {
        let fill = Fill {
            patches: vec![quarter_cylinder(); 6],
            round: vec![0, 1, 2],
            face: vec![0, 0, 1],
            reversed: vec![false; 3],
            degree: 2,
        };
        let plane = [Face::plane(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        )];
        let err = containment_kept(&Kernel::default(), &fill, &plane, 1e-6).unwrap_err();
        assert_eq!(err, fill_not_from_split());
        assert_eq!(err.kind(), crate::error::ErrorKind::InvalidInput);
        assert_eq!(
            crate::error::upstream_status(&err),
            Some(crate::error::SM_ERR)
        );
    }

    /// A patch whose knots repeat past its degree has more control points than a one-span
    /// net of its degrees holds: the caller's fill, invalid input with `SM_ERR`, not an index
    /// past a table.
    #[test]
    fn a_patch_with_more_points_than_its_net_is_invalid_input() {
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        // knots 0^4 1^4 at degree 2: one span with 5 points in u, where (p+1) is 3 (the
        // NLib net takes them as given; create_canonical would clamp them away)
        let net = (0..5)
            .map(|i| {
                [0.0, 1.0]
                    .into_iter()
                    .map(|z| CPoint::new(f64::from(i), 1.0, z, NOW))
                    .collect()
            })
            .collect();
        let u = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let v = vec![0.0, 0.0, 1.0, 1.0];
        let patch = BSplineSurface::from_gw_nurb(&NurbSurface::new(net, 2, 1, u, v).unwrap());
        let canonical = patch.canonical().unwrap();
        assert_eq!(canonical.u_multiplicities, vec![4, 4]);
        assert_eq!(canonical.control_points.len(), 10);
        let fill = Fill {
            patches: vec![patch],
            round: Vec::new(),
            face: Vec::new(),
            reversed: Vec::new(),
            degree: 2,
        };
        let plane = [Face::plane(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        )];
        // the hull stands 1 past the plane, past the tolerance: the bound is taken on the net
        let err = containment(&Kernel::default(), &fill, &plane, true, 0.5).unwrap_err();
        assert_eq!(err, fill_not_from_split());
        assert_eq!(
            crate::error::upstream_status(&err),
            Some(crate::error::SM_ERR)
        );
    }

    /// Faces whose planes are parallel meet in no one point: a degenerate corner, with the
    /// `SM_ERR` status the bare status had.
    #[test]
    fn faces_meeting_in_no_point_are_degenerate() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let faces = [
            Face::plane(Point3::new(0.0, 0.0, 0.0), z),
            Face::plane(Point3::new(0.0, 0.0, 1.0), z),
            Face::plane(Point3::new(0.0, 0.0, 2.0), z),
        ];
        assert_eq!(graph::faces_common_point(&faces), None);
        let err = corner_step(CornerStep::SetbackFacesMeetInNoPoint);
        assert_eq!(err.kind(), crate::error::ErrorKind::Degenerate);
        assert_eq!(
            crate::error::upstream_status(&err),
            Some(crate::error::SM_ERR)
        );
    }

    /// A bilinear patch over the unit square in the plane through `c` square to z; its
    /// `(0, 0.5)` is `c + (0, 0.5, 0)`.
    fn flat_patch(c: Point3) -> BSplineSurface {
        let mut pts = Vec::new();
        for x in [0.0, 1.0] {
            for y in [0.0, 1.0] {
                pts.push(Point3::new(c.x + x, c.y + y, c.z));
            }
        }
        BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 1,
            control_points: &pts,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[2, 2],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })
        .unwrap()
    }

    /// A fill of three rounds whose first and third setback patches lie behind their faces
    /// (convex) and whose second lies in front (concave): a corner of mixed convexity, so
    /// [`containment_kept`] looks for the faces' common point. With the faces of a box corner
    /// it has one and the saddle test runs; with three parallel planes it has none, and the
    /// stop is the degenerate step [`CornerStep::SetbackFacesMeetInNoPoint`].
    #[test]
    fn a_mixed_convexity_fill_on_faces_with_no_common_point_is_a_degenerate_step() {
        let mixed = |c: [Point3; 3]| Fill {
            patches: (0..6).map(|m| flat_patch(c[m % 3])).collect(),
            round: vec![0, 1, 2],
            face: vec![0, 1, 2],
            reversed: vec![false; 3],
            degree: 2,
        };
        let k = Kernel::default();
        let origin = Point3::new(0.0, 0.0, 0.0);

        let corner = [
            Face::plane(origin, Vec3::new(1.0, 0.0, 0.0)),
            Face::plane(origin, Vec3::new(0.0, 1.0, 0.0)),
            Face::plane(origin, Vec3::new(0.0, 0.0, 1.0)),
        ];
        let fill = mixed([
            Point3::new(-1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(0.0, 0.0, -1.0),
        ]);
        // the control: a common point exists, so the stop is not taken
        assert!(containment_kept(&k, &fill, &corner, 1e-9).is_ok());

        let z = Vec3::new(0.0, 0.0, 1.0);
        let parallel = [
            Face::plane(Point3::new(0.0, 0.0, 0.0), z),
            Face::plane(Point3::new(0.0, 0.0, 1.0), z),
            Face::plane(Point3::new(0.0, 0.0, 2.0), z),
        ];
        let fill = mixed([
            Point3::new(0.0, 0.0, -1.0),
            Point3::new(0.0, 0.0, 2.0),
            Point3::new(0.0, 0.0, 1.0),
        ]);
        let err = containment_kept(&k, &fill, &parallel, 1e-9).unwrap_err();
        assert_eq!(err, corner_step(CornerStep::SetbackFacesMeetInNoPoint));
        assert_eq!(err.kind(), crate::error::ErrorKind::Degenerate);
        assert_eq!(
            crate::error::upstream_status(&err),
            Some(crate::error::SM_ERR)
        );
    }

    /// The round of radius r along axis a of the box corner `x, y, z >= 0` over `[s, s + len]`,
    /// u along it, v across from its rail on face `(a + 1) % 3` to its rail on face
    /// `(a + 2) % 3`. Order 1: the ball's circle, the rational quadratic arc (`along` 1: linear
    /// along; 2: quadratic along, its middle row at a quarter of the way, so its speed varies;
    /// `c`: the arc's weights `1, c sqrt(1/2), c^2`, the same arc at another parameter). Order 2:
    /// the order-2 section at thumbweight 0, linear along.
    fn box_corner_round(
        a: usize,
        r: f64,
        s: f64,
        len: f64,
        order: usize,
        along: usize,
        c: f64,
    ) -> Surface {
        let (f, g) = ((a + 1) % 3, (a + 2) % 3);
        let at = |t: f64, at_f: f64, at_g: f64| {
            let mut p = [0.0; 3];
            p[a] = t;
            p[f] = at_f;
            p[g] = at_g;
            Point3::new(p[0], p[1], p[2])
        };
        let ts: Vec<f64> = if along == 1 {
            vec![s, s + len]
        } else {
            vec![s, s + 0.25 * len, s + len]
        };
        let (mut pts, mut w) = (Vec::new(), Vec::new());
        let nv = if order == 1 { 3 } else { 6 };
        for &t in &ts {
            let (r1, e, r2) = (at(t, 0.0, r), at(t, 0.0, 0.0), at(t, r, 0.0));
            if order == 1 {
                pts.extend([r1, e, r2]);
                w.extend([1.0, c * 0.5f64.sqrt(), c * c]);
            } else {
                pts.extend([r1, (r1 + e) * 0.5, e, e, (e + r2) * 0.5, r2]);
                w.extend([1.0, 0.4, 0.1, 0.1, 0.4, 1.0]);
            }
        }
        Surface::from(
            BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: ts.len() - 1,
                v_degree: nv - 1,
                control_points: &pts,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &[ts.len(), ts.len()],
                v_multiplicities: &[nv, nv],
                u_knots: &[s, s + len],
                v_knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: Some(&w),
                uv_domain: None,
            })
            .unwrap(),
        )
    }

    fn box_corner_faces() -> Vec<Face> {
        (0..3)
            .map(|f| {
                let mut n = [0.0; 3];
                n[f] = -1.0;
                Face {
                    point: Point3::new(0.0, 0.0, 0.0),
                    normal: Vec3::new(n[0], n[1], n[2]),
                    ..Face::default()
                }
            })
            .collect()
    }

    fn box_corner_edges(r: f64) -> Vec<Edge> {
        (0..3)
            .map(|a| {
                let mut d = [0.0; 3];
                d[a] = 1.0;
                Edge {
                    away: Vec3::new(d[0], d[1], d[2]),
                    radius: r,
                    faces: [(a + 1) % 3, (a + 2) % 3],
                }
            })
            .collect()
    }

    fn same_fill(a: &Fill, b: &Fill) {
        assert_eq!(a.round, b.round);
        assert_eq!(a.face, b.face);
        assert_eq!(a.reversed, b.reversed);
        assert_eq!(a.degree, b.degree);
        assert_eq!(a.patches.len(), b.patches.len());
        for (pa, pb) in a.patches.iter().zip(&b.patches) {
            let (ca, cb) = (pa.canonical().unwrap(), pb.canonical().unwrap());
            assert_eq!(ca.control_points, cb.control_points);
            assert_eq!(ca.weights, cb.weights);
        }
    }

    /// `fill_hole(k)` is `fill_hole_to` with both orders k: the G1 fill of three r 2 rounds
    /// set back by the rule at the least certifying scale, and the G2 fill of three order-2
    /// rounds.
    #[test]
    fn fill_hole_is_fill_hole_to_both_orders() {
        let k = Kernel::default();
        let faces = box_corner_faces();
        for order in [1, 2] {
            let r = 2.0;
            let mut setbacks = distances(&faces, &box_corner_edges(r)).unwrap().setbacks;
            if order == 1 {
                let scale = certified_scale(&k, &faces, &box_corner_edges(r), &setbacks, None)
                    .unwrap()
                    .scale;
                for x in &mut setbacks {
                    *x *= scale;
                }
            } else {
                // the G2 fill is certified convex only past the least scale of the
                // setbacks that certifies it (about five radii, #13775): the first on
                // this grid that does
                for scale in [4.0f64, 5.0, 5.5, 6.0, 8.0, 12.0] {
                    let grown: Vec<f64> = setbacks.iter().map(|&x| x * scale).collect();
                    let probe_rounds: Vec<Surface> = (0..3)
                        .map(|a| box_corner_round(a, r, grown[a], 10.0, order, 1, 1.0))
                        .collect();
                    let input: Vec<Round<'_>> = probe_rounds
                        .iter()
                        .zip(&grown)
                        .map(|(surface, &end)| Round {
                            surface,
                            along: SurfParamType::U,
                            end,
                            corner_above: false,
                        })
                        .collect();
                    if fill_hole(&k, &faces, &input, order, 1e-9).is_ok() {
                        setbacks = grown;
                        break;
                    }
                }
            }
            let rounds: Vec<Surface> = (0..3)
                .map(|a| box_corner_round(a, r, setbacks[a], 10.0, order, 1, 1.0))
                .collect();
            let input: Vec<Round<'_>> = rounds
                .iter()
                .zip(&setbacks)
                .map(|(surface, &end)| Round {
                    surface,
                    along: SurfParamType::U,
                    end,
                    corner_above: false,
                })
                .collect();
            let both = FillOrders {
                rounds: order,
                faces: order,
            };
            let a = fill_hole(&k, &faces, &input, order, 1e-9).unwrap();
            let b = fill_hole_to(&k, &faces, &input, both, 1e-9).unwrap();
            same_fill(&a, &b);
            if order == 1 {
                let mut stats = FillStats::default();
                let mut probe = Probe {
                    fill: true,
                    ..Probe::default()
                };
                let measured =
                    fill_hole_probe(&k, &faces, &input, 1e-9, &mut probe, &mut stats).unwrap();
                same_fill(&a, &measured);
                assert!(stats.qp_rows_built > 0);
                assert!(stats.qp_peak_rows_held <= stats.qp_rows_built);
                let first = stats;
                let repeated =
                    fill_hole_probe(&k, &faces, &input, 1e-9, &mut probe, &mut stats).unwrap();
                same_fill(&measured, &repeated);
                assert_eq!(
                    first, stats,
                    "work counters reset and repeat deterministically"
                );
            }
        }
        // a face order above the rounds' is refused
        let rounds: Vec<Surface> = (0..3)
            .map(|a| box_corner_round(a, 2.0, 3.0, 10.0, 1, 1, 1.0))
            .collect();
        let input: Vec<Round<'_>> = rounds
            .iter()
            .map(|surface| Round {
                surface,
                along: SurfParamType::U,
                end: 3.0,
                corner_above: false,
            })
            .collect();
        let up = FillOrders {
            rounds: 1,
            faces: 2,
        };
        assert!(fill_hole_to(&k, &faces, &input, up, 1e-9).is_err());
    }

    /// A circular round's geometric rows are its geometry's: two parametrizations of one round
    /// (linear along with the arc's own weights, against quadratic along at an uneven speed with
    /// the arc's weights scaled `1, 2, 4`) give the same rows to order 1 and 2, and the same
    /// jets (by the rails' mean arc length, in the section's standard form across); and a
    /// section that is no circular arc is refused.
    #[test]
    fn geometric_rows_are_the_geometry() {
        let k = Kernel::default();
        let (r, s, len) = (2.0, 3.0, 10.0);
        for order in [1, 2] {
            let mut out = Vec::new();
            let mut raw = Vec::new();
            for (along, c) in [(1, 1.0), (2, 2.0)] {
                let surface = box_corner_round(1, r, s, len, 1, along, c);
                let round = Round {
                    surface: &surface,
                    along: SurfParamType::U,
                    end: s,
                    corner_above: false,
                };
                let jets = round_jets(&k, &round, order).unwrap();
                let (rows, q) = geometric_rows(&jets.h, jets.q, order).unwrap();
                assert_eq!(rows.len(), order + 1);
                raw.push(jets.h);
                out.push((rows, q));
            }
            let ((ra, qa), (rb, qb)) = (&out[0], &out[1]);
            assert_eq!(qa, qb);
            let mut most = 0.0f64;
            for (row_a, row_b) in ra.iter().zip(rb) {
                for (ha, hb) in row_a.iter().zip(row_b) {
                    for c in 0..4 {
                        most = most.max((ha[c] - hb[c]).abs());
                    }
                }
            }
            assert!(
                most <= 1e-12 * (1.0 + r + s),
                "order {order}: rows differ by {most}"
            );
            // and so do their jets, the rows in the section's standard form across
            let mut jet_gap = 0.0f64;
            for (row_a, row_b) in raw[0].iter().zip(&raw[1]) {
                for (ha, hb) in row_a.iter().zip(row_b) {
                    for c in 0..4 {
                        jet_gap = jet_gap.max((ha[c] - hb[c]).abs());
                    }
                }
            }
            assert!(
                jet_gap <= 1e-12 * (1.0 + r + s),
                "order {order}: the jets differ by {jet_gap}"
            );
            // row 0 is the end section: its ends are the rails' ends
            let row0 = &ra[0];
            let (pa, pb) = (euclid(&row0[0]), euclid(&row0[*qa]));
            assert!(pa.distance(Point3::new(r, s, 0.0)) <= 1e-14 * (1.0 + s));
            assert!(pb.distance(Point3::new(0.0, s, r)) <= 1e-14 * (1.0 + s));
        }
        // an order-2 section is no circular arc
        let surface = box_corner_round(1, r, s, len, 2, 1, 1.0);
        let round = Round {
            surface: &surface,
            along: SurfParamType::U,
            end: s,
            corner_above: false,
        };
        let jets = round_jets(&k, &round, 1).unwrap();
        assert!(geometric_rows(&jets.h, jets.q, 1).is_err());
    }

    /// A certified fill's definition, refilled with its own certificate, rebuilds the
    /// fill's own patches (the certified degree is kept, not a lower one the certificate
    /// would have skipped past, #13775).
    #[test]
    fn a_certified_fill_s_refill_keeps_its_degree() {
        let k = Kernel::default();
        let faces = box_corner_faces();
        let r = 2.0;
        // the least setback whose fill certifies convex (bisection, the fork's harness)
        let setback = 10.347_656_25;
        let rounds: Vec<Surface> = (0..3)
            .map(|a| box_corner_round(a, r, setback, 10.0, 2, 1, 1.0))
            .collect();
        let input: Vec<Round<'_>> = rounds
            .iter()
            .zip([setback; 3])
            .map(|(surface, end)| Round {
                surface,
                along: SurfParamType::U,
                end,
                corner_above: false,
            })
            .collect();
        let fill = fill_hole(&k, &faces, &input, 2, 1e-9).unwrap();
        assert!(!fill.patches.is_empty());
        let definition = crate::surface::procedural_blend::corner::SetbackFill::create(
            &k, &faces, &input, 2, 1e-9, true, 0.0, true,
        )
        .unwrap();
        // the refill with the certificate the definition carries rebuilds the same patches
        assert!(
            definition.is_fill(&definition.refill(&k, true).unwrap(), &fill.patches),
            "the certified refill must keep the fill's own degree"
        );
    }

    #[test]
    fn binomials() {
        assert_eq!(binomial(5, 0).unwrap(), 1.0);
        assert_eq!(binomial(5, 2).unwrap(), 10.0);
        assert_eq!(binomial(8, 4).unwrap(), 70.0);
    }

    /// A fixed stream of test values: mixed signs and sizes, with exact zeros (both signs)
    /// and repeats, so the products and sums meet signed zeros and rounding ties.
    struct Values(u64);

    impl Values {
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            let pick = self.0 % 16;
            let unit = (self.0 >> 11) as f64 / (1u64 << 53) as f64 - 0.5;
            match pick {
                0 => 0.0,
                1 => -0.0,
                2 => 1.0,
                3 => -0.5,
                4 => unit * 1.0e-9,
                5 => unit * 1.0e6,
                _ => unit,
            }
        }

        fn many(&mut self, len: usize) -> Vec<f64> {
            (0..len).map(|_| self.next()).collect()
        }
    }

    fn same_bits(a: &[f64], b: &[f64]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
    }

    /// The energy's rows as the fill computed them before [`energy_over`]: each entry its
    /// own dot product, `u` by `u`.
    fn energy_over_by_entry(
        ae: &[f64],
        e0: &[f64],
        xp: &[f64],
        z: &[Vec<f64>],
        unknowns: usize,
    ) -> (Vec<f64>, Vec<f64>) {
        let (le, free) = (e0.len(), z.len());
        let mut mm = vec![0.0; le * free];
        let mut rr = vec![0.0; le];
        for i in 0..le {
            let mut s = e0[i];
            for u in 0..unknowns {
                s += ae[i * unknowns + u] * xp[u];
            }
            rr[i] = -s;
            for (f, zf) in z.iter().enumerate() {
                let mut t = 0.0;
                for u in 0..unknowns {
                    t += ae[i * unknowns + u] * zf[u];
                }
                mm[i * free + f] = t;
            }
        }
        (mm, rr)
    }

    /// [`least_squares`] as it was before its columns were summed in one pass: each
    /// column's reflection summed and applied in turn.
    fn least_squares_by_column(
        mut mm: Vec<f64>,
        mut c: Vec<f64>,
        rows: usize,
        cols: usize,
        tol: f64,
    ) -> Option<Vec<f64>> {
        if rows < cols {
            return None;
        }
        let mut diag = vec![0.0; cols];
        for k in 0..cols {
            let mut norm = 0.0;
            for i in k..rows {
                norm += mm[i * cols + k] * mm[i * cols + k];
            }
            let norm = sqrt(norm);
            if !(norm > 0.0) {
                return None;
            }
            let alpha = if mm[k * cols + k] > 0.0 { -norm } else { norm };
            let mut v: Vec<f64> = (k..rows).map(|i| mm[i * cols + k]).collect();
            v[0] -= alpha;
            let dv: f64 = v.iter().fold(0.0, |d, &vi| d + vi * vi);
            if dv > 0.0 {
                for j in k..cols {
                    let mut s = 0.0;
                    for i in k..rows {
                        s += v[i - k] * mm[i * cols + j];
                    }
                    let s = 2.0 * s / dv;
                    for i in k..rows {
                        mm[i * cols + j] -= s * v[i - k];
                    }
                }
                let mut s = 0.0;
                for i in k..rows {
                    s += v[i - k] * c[i];
                }
                let s = 2.0 * s / dv;
                for i in k..rows {
                    c[i] -= s * v[i - k];
                }
            }
            diag[k] = mm[k * cols + k];
        }
        let max = diag.iter().fold(0.0, |m: f64, d| smax(m, d.abs()));
        if diag.iter().any(|d| !(d.abs() > tol * max)) {
            return None;
        }
        let mut y = vec![0.0; cols];
        for k in (0..cols).rev() {
            let mut s = c[k];
            for j in k + 1..cols {
                s -= mm[k * cols + j] * y[j];
            }
            y[k] = s / mm[k * cols + k];
        }
        Some(y)
    }

    #[test]
    fn energy_rows_have_the_bits_of_their_dot_products() {
        let mut values = Values(0x9e37_79b9_7f4a_7c15);
        for (le, unknowns, free) in [(1, 1, 1), (7, 3, 2), (40, 17, 5), (300, 54, 12), (9, 0, 0)] {
            for _ in 0..4 {
                let ae = values.many(le * unknowns);
                let e0 = values.many(le);
                let xp = values.many(unknowns);
                let z: Vec<Vec<f64>> = (0..free).map(|_| values.many(unknowns)).collect();
                let (mm, rr) = energy_over(&ae, &e0, &xp, &z, unknowns).unwrap();
                let (want_mm, want_rr) = energy_over_by_entry(&ae, &e0, &xp, &z, unknowns);
                assert!(same_bits(&mm, &want_mm), "mm at {le} x {unknowns} x {free}");
                assert!(same_bits(&rr, &want_rr), "rr at {le} x {unknowns} x {free}");
            }
        }
        let mut values = Values(7);
        let (ae, e0, xp) = (values.many(12), values.many(4), values.many(3));
        let (mm, rr) = energy_over(&ae, &e0, &xp, &[], 3).unwrap();
        let (want_mm, want_rr) = energy_over_by_entry(&ae, &e0, &xp, &[], 3);
        assert!(
            same_bits(&mm, &want_mm) && same_bits(&rr, &want_rr),
            "no free unknowns"
        );
        assert!(energy_over(&ae, &e0, &xp, &[vec![0.0; 2]], 3).is_err());
        assert!(energy_over(&ae[1..], &e0, &xp, &[], 3).is_err());
    }

    #[test]
    fn least_squares_has_the_bits_of_its_column_by_column_reflections() {
        let mut values = Values(0x2545_f491_4f6c_dd1d);
        let mut solved = 0;
        for (rows, cols) in [
            (1, 1),
            (3, 2),
            (6, 6),
            (25, 7),
            (120, 18),
            (432, 30),
            (2, 3),
        ] {
            for _ in 0..4 {
                let mm = values.many(rows * cols);
                let c = values.many(rows);
                let got = least_squares(mm.clone(), c.clone(), rows, cols, 1.0e-12).unwrap();
                let want = least_squares_by_column(mm, c, rows, cols, 1.0e-12);
                match (&got, &want) {
                    (Some(g), Some(w)) => {
                        assert!(same_bits(g, w), "{rows} x {cols}");
                        solved += 1;
                    }
                    (None, None) => {}
                    _ => panic!("{rows} x {cols}: {got:?} against {want:?}"),
                }
            }
        }
        assert!(solved >= 20, "only {solved} systems solved");
        assert!(least_squares(vec![1.0; 5], vec![1.0; 3], 3, 2, 1.0e-12).is_err());
    }
}
