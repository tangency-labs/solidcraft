//! The rolling ball's local regularity along a blend (the blend design's §6): each face
//! encloses the ball, and every point of its section is progressive; where it is not,
//! the radius that works.
//!
//! Upstream: not in SMLib at the pinned commit. SolidCraft's fork (tangency-labs/smlib#79,
//! merged at 5e8c9c1) adds `SmBallStation` and `SmFilletSolver::JudgeBallAt` /
//! `BallIsRegular` (`SmFilletSolver.cpp`, `SmFilletSolver.h`) and the virtuals
//! `GetBallLaw`, `SetBallRadius` and `RollsABall` (`SmFilletStandardSolver.h/.cpp`) in
//! commits 410dfe1, 20ba5a9, 8c40818 and a34b5e8 (the last deletes the transversality check
//! 410dfe1 added, so it has no port).
//!
//! | Rust                       | Upstream (fork)                                   |
//! |----------------------------|---------------------------------------------------|
//! | [`BallStation`]            | `SmBallStation`                                   |
//! | [`BallCheck`]              | `SmBallStation::SM_BS_*`                          |
//! | [`judge_ball_at`]          | `SmFilletSolver::JudgeBallAt`                     |
//! | [`ball_is_regular`]        | `SmFilletSolver::BallIsRegular`                   |
//! | [`ball_law`]               | `GetBallLaw` (base, `SmConstantRadiusFS`, `SmVariableRadiusFS`) |
//! | [`set_ball_radius`]        | `SetBallRadius` (base, `SmConstantRadiusFS`)      |
//! | [`rolls_a_ball`]           | `RollsABall` (base, `SmConstantRadiusFS`, `SmVariableRadiusFS`) |
//! | `face_jet_at` (private)    | `sm_FaceJetAt`                                    |
//! | `largest_curvature_toward_ball` (private) | `sm_LargestCurvatureTowardBall`    |
//! | `solve4` (private)         | `sm_Solve4`                                       |
//! | `ball_section_at` (private) | `sm_BallSectionAt`                               |
//! | `solve_section` (private)  | none (`sm_BallSectionAt`'s solves, wrapping a closed base's seam) |
//! | `regular_at` (private)     | `sm_RegularAt`                                    |
//! | `dip_pass` (private)       | none (#3459: the ball where the faces' wedge dips) |
//!
//! Deviations: the solver's virtuals are a match on the session's concrete solver
//! (`SmConstantRadiusAssistedFS` and `SmSurfaceSurfaceFS` inherit `SmConstantRadiusFS`'s;
//! `SmConstantDistanceFS` the base's). A variable-radius solver always holds its law in
//! the port, so it always rolls a ball (the fork's `m_rLaw != NULL`). The fork's
//! `EvaluatePoint` on the solver's offset keeps an extension it makes (a `const` cast);
//! the port's [`OffsetSurface::evaluate_point_extending`] keeps it the same way, so the
//! acting surface `GetExtendedBaseSurface` names is the fork's. Every loop is bounded by
//! fixed counts (32 steps, 40 bisections, 80 golden-section steps, 24 steps out, and
//! halvings down to a millionth of the radius; the dip pass's 25 golden-section steps, 6
//! halvings, 24 steps up and 24 bisections); there is no recursion.

// the fork's NaN-safe tests (`!(a > b)`) are kept as written
#![allow(clippy::neg_cmp_op_on_partial_ord)]
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Mutex;

use solidcore_kernel::{count_apart, work_out_beside, works_alone, Beside};

use crate::blend::fillet_exact::{ball_zone_state, CollapsedBallZone};
use crate::blend::fillet_executive::session::SolverObject;
use crate::blend::fillet_solver::p1::{
    FilletSolver, FilletSolverOps, FilletSurfaceGeneratorType, SeamDomain,
};
use crate::curve::curve::{Curve, CurveKind};
use crate::error::blend::{BlendFailure, SolverFailure};
use crate::error::{EntityRef, Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::vector2d::Point2;
use crate::intersect::surface_intersector::p1::{SrfIndex, TsectPnt};
use crate::intersect::topology_solver::p2::face_box_holds_surface;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point3, Vec3, BIG_DOUBLE, EFF_ZERO};
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::knots::Side;
use crate::surface::offset_surface::OffsetSurface;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as eu;
use crate::topology::{edge, Brep, EdgeId, EdgeuseId};

const OP: &str = "blend::fillet_executive::session::ball_regular";

/// The caller's solver without an offset surface it reads
/// ([`SolverFailure::OffsetSurfaceMissing`]): the solver is the caller's, passed in through
/// the public entry points, so its state is the caller's input. Status
/// `SM_ERR_NULL_POINTER`, the fork's `NER`, as the phrase cause it replaces had.
fn offset_surface_missing() -> SolidError {
    Failure::new(
        OP,
        BlendFailure::Solver(SolverFailure::OffsetSurfaceMissing),
    )
    .with_status(SM_ERR_NULL_POINTER)
    .into_error()
}

/// A reviewed defect: [`judge_ball_at`] reads an offset surface of the solver after checking
/// both are there, and nothing between removes one (status `SM_ERR_NULL_POINTER`, the fork's
/// `NER`, as the phrase cause it replaces had).
fn surfaces_checked() -> SolidError {
    Failure::new(
        OP,
        BlendFailure::Defect {
            why: "both offset surfaces of the solver are checked present before the station reads one, and setting its offsets removes none",
        },
    )
    .with_status(SM_ERR_NULL_POINTER)
    .into_error()
}

/// `lSteps`: the sections along the edge.
const STEPS: usize = 32;

/// `lBisections`: the bisection (and half the golden-section) steps.
const BISECTIONS: usize = 40;

/// Not the fork's: how far below a constant ball's least limit found so far (relative) a
/// section, or the stretch about the least one, is first tried at. A section whose ball of
/// that radius is regular has its limit bisected only between there and the least (a few
/// solves); the least itself is bisected in full once per solver. Where the stretch about the
/// least holds at that radius, that radius is the size named: the largest one shown regular at
/// every section tried, never a bisection's upper end or a probe that was not tried. Some 450
/// rounding units: above the noise of a section's solves (a ball a few units over a face's own
/// radius can read as regular), far below any tolerance a size is read to.
const LIMIT_SLACK: f64 = 1.0e-13;

/// Not the fork's: the relative width the bisection of a section's limit within
/// [`LIMIT_SLACK`] of the least stops at, a sixteenth of what the [`BISECTIONS`] halvings of a
/// whole limit's bracket end at.
const RESOLUTION: f64 = 1.0 / (1u64 << (BISECTIONS + 4)) as f64;

/// Not the fork's: how closely (relative) the two sections of a regular solver's margin search
/// agree once that search has found the margin's least to its rounding.
const MARGIN_SETTLED: f64 = 1.0e-10;

/// Not the fork's: the golden-section steps after which the search for a limit's least may stop,
/// once its two sections agree to [`MARGIN_SETTLED`]. The stretch left is a millionth of the one
/// searched (0.618^28), and a limit is flat at its least, so that is within the square of it.
const REFINE_SETTLED_STEPS: usize = 28;

/// Not the fork's: the sections the stretch about the failing section is tried at, a ball of
/// the least limit less [`LIMIT_SLACK`], before its golden-section search.
const REFINE_PROBES: usize = 16;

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

/// The first check of a station that fails (`SmBallStation::SM_BS_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BallCheck {
    /// `SM_BS_UNJUDGED`: not judged (a pole, a section not found, contacts that meet).
    #[default]
    Unjudged,
    /// `SM_BS_REGULAR`: every check passes.
    Regular,
    /// `SM_BS_NOT_ENCLOSED`: a face curves tighter than the ball (`1 - r k < 0`).
    NotEnclosed,
    /// `SM_BS_REGRESSIVE`: a point of the section is not progressive (`f_tt <= 0`).
    Regressive,
    /// Not the fork's (#16768): no section of the ball is found at any station along the
    /// edge, and one of its faces is as wide as the ball by its definition, its offset by the
    /// ball collapsed
    /// ([`ball_as_wide_as_a_face_along_the_edge`](crate::blend::fillet_exact::ball_as_wide_as_a_face_along_the_edge)).
    Collapsed,
    /// Not the fork's (#16768): as [`BallCheck::Collapsed`], but sections of the ball are
    /// found at some stations, none of them judged (a singular face jet, contacts that meet):
    /// the face's offset collapses all the same, by its definition.
    CollapsedUnjudged,
}

/// `SmBallStation`: the rolling ball's local regularity at a station of a blend.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BallStation {
    /// `m_lCheck`: the first check that fails, or [`BallCheck::Regular`].
    pub check: BallCheck,
    /// `m_dRadius`: the ball's radius there.
    pub radius: f64,
    /// `m_dEnclosed`: the least over the two faces of `1 - r k` (`BIG_DOUBLE`: not judged).
    pub enclosed: f64,
    /// `m_dProgress`: the least of `f_tt / |c'|^2` over the section's points.
    pub progress: f64,
    /// `m_dWorks`: the radius that works.
    pub works: f64,
    /// `m_dFits`: the least over the faces of `1 / k`.
    pub fits: f64,
    /// `m_bLaw`: the radius follows a law along the edge.
    pub law: bool,
    /// `m_bBall`: one ball rolls on both faces (`false`: unequal offsets, check 1 only).
    pub ball: bool,
}

impl Default for BallStation {
    fn default() -> Self {
        Self {
            check: BallCheck::Unjudged,
            radius: 0.0,
            enclosed: BIG_DOUBLE,
            progress: BIG_DOUBLE,
            works: 0.0,
            fits: BIG_DOUBLE,
            law: false,
            ball: true,
        }
    }
}

/// `GetBallLaw`'s outputs: whether one ball rolls on both faces, whether its radius
/// follows a law along the edge, `r, r', r''` and, on the edge, `C, C', C'', C'''`.
#[derive(Debug, Clone, Copy)]
pub struct BallLaw {
    /// `rbBall`.
    pub ball: bool,
    /// `rbOnEdge`.
    pub on_edge: bool,
    /// `adR`.
    pub r: [f64; 3],
    /// `asC`.
    pub c: [Vec3; 4],
}

/// The solver's base (`SmFilletSolver`) of a session solver.
pub(crate) fn ops_of(solver: &mut SolverObject) -> &mut dyn FilletSolverOps {
    match solver {
        SolverObject::ConstantRadius(s) => s.as_mut(),
        SolverObject::VariableRadius(s) => s.as_mut(),
        SolverObject::ConstantDistance(s) => s.as_mut(),
        SolverObject::SurfaceSurface(s) => s.as_mut(),
    }
}

/// `m_dFilletRadii` of a solver of `SmConstantRadiusFS`'s class.
pub(super) fn constant_radii(solver: &SolverObject) -> Option<[f64; 2]> {
    match solver {
        SolverObject::ConstantRadius(s) => Some(s.fillet_radii),
        SolverObject::SurfaceSurface(s) => Some(s.base.fillet_radii),
        SolverObject::VariableRadius(_) | SolverObject::ConstantDistance(_) => None,
    }
}

/// `RollsABall(rbOnEdge)`: `(rolls, on_edge)`. `SmConstantRadiusFS`: one ball when both
/// radii are equal and positive; `SmVariableRadiusFS`: its law's ball, on the edge; the
/// base: none.
#[must_use]
pub fn rolls_a_ball(solver: &SolverObject) -> (bool, bool) {
    if let Some([r0, r1]) = constant_radii(solver) {
        return (r0 > 0.0 && (r1 - r0).abs() <= EFF_ZERO * (1.0 + r0), false);
    }
    match solver {
        SolverObject::VariableRadius(_) => (true, true),
        _ => (false, false),
    }
}

/// `GetBallLaw(crPnt, ...)`: the ball the solver rolls at `pnt`.
///
/// # Errors
///
/// Those of the law's and the base curve's evaluations.
pub fn ball_law(k: &Kernel, solver: &mut SolverObject, pnt: &TsectPnt) -> Result<BallLaw> {
    let mut law = BallLaw {
        ball: false,
        on_edge: false,
        r: [0.0; 3],
        c: [Vec3::UNDEF; 4],
    };
    if let Some([r0, r1]) = constant_radii(solver) {
        // SmConstantRadiusFS::GetBallLaw
        let d_r = r0;
        law.on_edge = false;
        law.ball = d_r > 0.0 && (r1 - d_r).abs() <= EFF_ZERO * (1.0 + d_r);
        law.r = [d_r, 0.0, 0.0];
        return Ok(law);
    }
    if let SolverObject::VariableRadius(vr) = solver {
        // SmVariableRadiusFS::GetBallLaw
        let t = pnt.user_doubles.first().copied().unwrap_or(0.0);
        law.r = vr.law.evaluate(t, &vr.law_interval, vr.law_orientation)?;
        let c = vr.curve_based.evaluate_base_curve(k, t, 3)?;
        for (dst, src) in law.c.iter_mut().zip(c) {
            *dst = src;
        }
        law.ball = true;
        law.on_edge = true;
    }
    Ok(law)
}

/// `SetBallRadius(dRadius)`: a constant ball's radius set to `radius` (both faces'
/// offsets); `false` where the solver has no constant ball.
///
/// # Errors
///
/// A missing offset surface ([`SolverFailure::OffsetSurfaceMissing`], status
/// `SM_ERR_NULL_POINTER`; the fork dereferences it).
pub fn set_ball_radius(solver: &mut SolverObject, radius: f64) -> Result<bool> {
    let (radii, base): (&mut [f64; 2], &mut FilletSolver) = match solver {
        SolverObject::ConstantRadius(s) => (&mut s.fillet_radii, &mut s.solver),
        SolverObject::SurfaceSurface(s) => (&mut s.base.fillet_radii, &mut s.base.solver),
        SolverObject::VariableRadius(_) | SolverObject::ConstantDistance(_) => return Ok(false),
    };
    *radii = [radius, radius];
    let orientations = base.orientations;
    for (rail, orientation) in orientations.into_iter().enumerate() {
        let slot = base.surface_mut(rail)?.ok_or_else(offset_surface_missing)?;
        slot.surface.set_offset_distance(radius * orientation);
    }
    Ok(true)
}

/// A face's surface, its normal's derivatives and its fundamental forms at a contact
/// (`sm_FaceJet`), the normal toward the ball.
#[derive(Debug, Clone, Copy)]
struct FaceJet {
    s: Vec3,
    su: Vec3,
    sv: Vec3,
    suu: Vec3,
    suv: Vec3,
    svv: Vec3,
    n: Vec3,
    nu: Vec3,
    nv: Vec3,
    nuu: Vec3,
    nuv: Vec3,
    nvv: Vec3,
    e: f64,
    f: f64,
    g: f64,
    l: f64,
    m: f64,
    nn: f64,
    /// The jet of an edge support: its base is singular across the fan, so the curvature
    /// toward the centre is the curve's ([`edge_curvature_toward_ball`]).
    edge: bool,
}

/// `D[i][j]` of an evaluation, `Vec3::UNDEF` where it is missing.
fn d_at(d: &[Vec<Vec3>], i: usize, j: usize) -> Vec3 {
    d.get(i)
        .and_then(|row| row.get(j))
        .copied()
        .unwrap_or(Vec3::UNDEF)
}

/// `sm_FaceJetAt`: the face's jet at `uv` with its normal toward `centre`; `None` at a
/// pole (`Su x Sv = 0`).
fn face_jet_at(k: &Kernel, surface: &Surface, uv: Point2, centre: Vec3) -> Result<Option<FaceJet>> {
    // Evaluate with three derivatives each way, upper half
    let flags = EvaluateFlags {
        u_side: Side::Left,
        v_side: Side::Left,
        only_upper_half: true,
        non_zero_tangents: false,
    };
    let d = surface.evaluate(k, uv, 3, 3, flags)?;
    let s = d_at(&d, 0, 0);
    let sv = d_at(&d, 0, 1);
    let svv = d_at(&d, 0, 2);
    let su = d_at(&d, 1, 0);
    let suv = d_at(&d, 1, 1);
    let suu = d_at(&d, 2, 0);
    let s_vvv = d_at(&d, 0, 3);
    let s_uvv = d_at(&d, 1, 2);
    let s_uuv = d_at(&d, 2, 1);
    let s_uuu = d_at(&d, 3, 0);

    let m = su.cross(sv);
    let dl = m.length();
    if !(dl > EFF_ZERO * su.length() * sv.length()) || !(dl > 0.0) {
        return Ok(None);
    }
    let mu = suu.cross(sv) + su.cross(suv);
    let mv = suv.cross(sv) + su.cross(svv);
    let muu = s_uuu.cross(sv) + 2.0 * suu.cross(suv) + su.cross(s_uuv);
    let muv = s_uuv.cross(sv) + suu.cross(svv) + su.cross(s_uvv);
    let mvv = s_uvv.cross(sv) + 2.0 * suv.cross(svv) + su.cross(s_vvv);

    let n = m / dl;
    let dlu = n.dot(mu);
    let dlv = n.dot(mv);
    let nu = (mu - n * dlu) / dl;
    let nv = (mv - n * dlv) / dl;
    let dluu = nu.dot(mu) + n.dot(muu);
    let dluv = nv.dot(mu) + n.dot(muv);
    let dlvv = nv.dot(mv) + n.dot(mvv);
    let nuu = (muu - nu * (2.0 * dlu) - n * dluu) / dl;
    let nuv = (muv - nu * dlv - nv * dlu - n * dluv) / dl;
    let nvv = (mvv - nv * (2.0 * dlv) - n * dlvv) / dl;

    let side = if n.dot(centre - s) < 0.0 { -1.0 } else { 1.0 };
    let n = n * side;
    Ok(Some(FaceJet {
        s,
        su,
        sv,
        suu,
        suv,
        svv,
        n,
        nu: nu * side,
        nv: nv * side,
        nuu: nuu * side,
        nuv: nuv * side,
        nvv: nvv * side,
        e: su.dot(su),
        f: su.dot(sv),
        g: sv.dot(sv),
        l: suu.dot(n),
        m: suv.dot(n),
        nn: svv.dot(n),
        edge: false,
    }))
}

/// The jet of `surface` at `uv` for the ball `centre`: [`face_jet_at`], or for an edge support
/// (`onto_edge`: an offset over a base singular across the fan, so no jet at its pole) the pipe's
/// jet moved in onto the edge. The pipe's point at `uv` is the centre, so its normal points from
/// the edge to the centre whatever the offset's sign.
fn support_jet(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    centre: Vec3,
    onto_edge: bool,
) -> Result<Option<FaceJet>> {
    let SurfaceKind::OffsetSurface(off) = surface.kind() else {
        return face_jet_at(k, surface, uv, centre);
    };
    if !onto_edge {
        return face_jet_at(k, surface, uv, centre);
    }
    let foot = surface.evaluate_point(k, uv)?;
    let Some(p) = face_jet_at(k, off.base_surface(), uv, centre * 2.0 - foot)? else {
        return Ok(None);
    };
    let d = off.offset_distance().abs();
    let su = p.su - p.nu * d;
    let sv = p.sv - p.nv * d;
    let suu = p.suu - p.nuu * d;
    let suv = p.suv - p.nuv * d;
    let svv = p.svv - p.nvv * d;
    let n = p.n;
    Ok(Some(FaceJet {
        s: p.s - n * d,
        su,
        sv,
        suu,
        suv,
        svv,
        n,
        nu: p.nu,
        nv: p.nv,
        nuu: p.nuu,
        nuv: p.nuv,
        nvv: p.nvv,
        e: su.dot(su),
        f: su.dot(sv),
        g: sv.dot(sv),
        l: suu.dot(n),
        m: suv.dot(n),
        nn: svv.dot(n),
        edge: true,
    }))
}

/// The curvature toward the centre of an edge jet along its curve: `sv` vanishes there, so
/// [`largest_curvature_toward_ball`] would divide by zero.
fn edge_curvature_toward_ball(j: &FaceJet) -> f64 {
    if j.e >= j.g {
        j.l / j.e
    } else {
        j.nn / j.g
    }
}

/// `sm_LargestCurvatureTowardBall`: the largest root `k` of
/// `(L - k E)(N - k G) - (M - k F)^2 = 0`.
fn largest_curvature_toward_ball(j: &FaceJet) -> f64 {
    let a = j.l * j.nn - j.m * j.m;
    let b = j.e * j.nn + j.g * j.l - 2.0 * j.f * j.m;
    let c = j.e * j.g - j.f * j.f;
    let disc = b * b - 4.0 * a * c;
    (b + (if disc > 0.0 { disc } else { 0.0 }).sqrt()) / (2.0 * c)
}

/// `sm_Solve4`: `A x = b` by Gaussian elimination with partial pivoting; `None` where `A`
/// is singular to working precision (its determinant over Hadamard's bound at most
/// `SM_EFF_ZERO`).
fn solve4(a: &[[f64; 4]; 4], b: &[f64; 4]) -> Option<[f64; 4]> {
    let mut hadamard = 1.0;
    for j in 0..4 {
        let mut col = 0.0;
        for row in a {
            let v = row.get(j).copied().unwrap_or(0.0);
            col += v * v;
        }
        hadamard *= f64::sqrt(col);
    }
    let mut mm = [[0.0_f64; 5]; 4];
    for ((dst, src), &bi) in mm.iter_mut().zip(a).zip(b) {
        for (d, s) in dst.iter_mut().zip(src) {
            *d = *s;
        }
        if let Some(last) = dst.get_mut(4) {
            *last = bi;
        }
    }
    let at = |mm: &[[f64; 5]; 4], i: usize, j: usize| -> f64 {
        mm.get(i).and_then(|r| r.get(j)).copied().unwrap_or(0.0)
    };
    let mut det = 1.0;
    for kk in 0..4 {
        let mut pivot = kk;
        for i in kk + 1..4 {
            if at(&mm, i, kk).abs() > at(&mm, pivot, kk).abs() {
                pivot = i;
            }
        }
        if pivot != kk {
            mm.swap(kk, pivot);
            det = -det;
        }
        let diag = at(&mm, kk, kk);
        det *= diag;
        if diag == 0.0 {
            break;
        }
        let pivot_row = mm.get(kk).copied().unwrap_or([0.0; 5]);
        for row in mm.iter_mut().skip(kk + 1) {
            let f = row.get(kk).copied().unwrap_or(0.0) / diag;
            for (j, v) in row.iter_mut().enumerate().skip(kk) {
                *v -= f * pivot_row.get(j).copied().unwrap_or(0.0);
            }
        }
    }
    let singular = !(hadamard > 0.0) || !(det.abs() > EFF_ZERO * hadamard);
    if singular {
        return None;
    }
    let mut x = [0.0_f64; 4];
    for i in (0..4).rev() {
        let mut d = at(&mm, i, 4);
        for j in i + 1..4 {
            d -= at(&mm, i, j) * x.get(j).copied().unwrap_or(0.0);
        }
        if let Some(xi) = x.get_mut(i) {
            *xi = d / at(&mm, i, i);
        }
    }
    Some(x)
}

/// `SmFilletSolver::JudgeBallAt`: the rolling ball's local regularity at the station
/// `pnt` (its contacts' uv on the solver's two faces and, for a law, its `t`).
///
/// # Errors
///
/// Those of the law's, the offsets' and the surfaces' evaluations; a missing offset
/// surface ([`SolverFailure::OffsetSurfaceMissing`], status `SM_ERR_NULL_POINTER`).
pub fn judge_ball_at(k: &Kernel, solver: &mut SolverObject, pnt: &TsectPnt) -> Result<BallStation> {
    let mut station = BallStation::default();
    let law = ball_law(k, solver, pnt)?;
    let (ball, on_edge, ar, ac) = (law.ball, law.on_edge, law.r, law.c);
    let fsg_circular = solver
        .base()
        .fillet_surface_generator()
        .is_some_and(|g| g.fillet_surface_generator_type() == FilletSurfaceGeneratorType::Circular);
    let approx_tol = solver.base().this_approx_tol_3d();
    let ops = ops_of(solver);
    if ops.solver().surface(0)?.is_none() || ops.solver().surface(1)?.is_none() {
        return Err(offset_surface_missing());
    }
    station.law = on_edge;
    station.ball = ball;
    let uvs = [pnt.uv_pos(SrfIndex::First), pnt.uv_pos(SrfIndex::Second)];

    // each face's offset point at the station's offsets: the ball's centre (both the same), or
    // where no ball rolls (unequal offsets) each face's own
    let radius_changes = ops.offset_radii_can_change()?;
    if radius_changes {
        ops.setup_offset_values(pnt, None)?;
    }
    let on = (|| -> Result<[Point3; 2]> {
        let mut on = [Point3::UNDEF; 2];
        for (rail, (dst, uv)) in on.iter_mut().zip(uvs).enumerate() {
            let slot = ops
                .solver_mut()
                .surface_mut(rail)?
                .ok_or_else(surfaces_checked)?;
            *dst = slot.surface.surface.evaluate_point_extending(k, uv)?;
        }
        Ok(on)
    })();
    if radius_changes {
        ops.solver_mut().reload_surface_offsets()?;
    }
    let on = on?;
    let c = on[0];

    // each face's surface as its offset evaluates it there: the base, or past the base's
    // domain its extension
    let mut jets: [Option<FaceJet>; 2] = [None, None];
    let mut offsets = [0.0_f64; 2];
    for rail in 0..2 {
        let slot = ops.solver().surface(rail)?.ok_or_else(surfaces_checked)?;
        let offset: &OffsetSurface = &slot.surface.surface;
        let uv = uvs.get(rail).copied().unwrap_or(Point2::UNDEF);
        let base = offset.base_surface();
        let mut acting = base;
        if let Some(extended) = offset.extended_base_surface() {
            if !base.natural_uv_domain_with_nurb(k)?.contains_point(uv, 0.0)
                && extended
                    .natural_uv_domain_with_nurb(k)?
                    .contains_point(uv, 0.0)
            {
                acting = extended;
            }
        }
        // a ball's centre is the first face's offset point, for both faces
        let own = if ball {
            c
        } else {
            on.get(rail).copied().unwrap_or(Point3::UNDEF)
        };
        let onto_edge = ops
            .solver()
            .rolled_edges
            .get(rail)
            .copied()
            .flatten()
            .is_some();
        let Some(jet) = support_jet(k, acting, uv, own, onto_edge)? else {
            return Ok(station);
        };
        // a ball's radius is the solver's there (the law's, or its constant), for both faces
        let r0 = ar.first().copied().unwrap_or(0.0);
        if let (Some(dst), Some(o)) = (jets.get_mut(rail), offsets.get_mut(rail)) {
            *o = if ball && r0 > 0.0 {
                r0
            } else {
                (own - jet.s).length()
            };
            *dst = Some(jet);
        }
    }
    let [Some(j0), Some(j1)] = jets else {
        return Ok(station);
    };
    let jets = [j0, j1];
    let d_r = offsets[0];
    let chord = j1.s - j0.s;
    station.radius = if ball {
        d_r
    } else {
        smos_max(offsets[0], offsets[1])
    };
    if !(station.radius > EFF_ZERO) {
        return Ok(station);
    }

    // 1. each face encloses the ball: 1 - d k > 0 for its offset d
    let focal = 1.0e-6;
    station.enclosed = BIG_DOUBLE;
    for (jet, &offset) in jets.iter().zip(&offsets) {
        let kk = if jet.edge {
            edge_curvature_toward_ball(jet)
        } else {
            largest_curvature_toward_ball(jet)
        };
        let margin = 1.0 - offset * kk;
        if margin < station.enclosed {
            station.enclosed = margin;
            if !ball {
                station.radius = offset;
            }
        }
        if kk > 0.0 && 1.0 / kk < station.fits {
            station.fits = 1.0 / kk;
        }
    }
    if station.enclosed < -focal {
        station.check = BallCheck::NotEnclosed;
        return Ok(station);
    }
    station.check = BallCheck::Regular;
    if !ball {
        return Ok(station); // no ball: its spine and section are not a rolling ball's
    }
    // a focal station, or contacts that meet, judge nothing further
    if station.enclosed <= focal || !(chord.length() > approx_tol) {
        return Ok(station);
    }

    // 2. the spine's tangent: O_i = s_i + r n_i
    let (rp, rpp) = (ar[1], ar[2]);
    let ou = [j0.su + j0.nu * d_r, j1.su + j1.nu * d_r];
    let ov = [j0.sv + j0.nv * d_r, j1.sv + j1.nv * d_r];
    let (w, a1) = if on_edge {
        (ac[1], ac[1].dot(ac[1]) + ac[2].dot(ac[0] - c))
    } else {
        let w0 = j0.n.cross(j1.n);
        let dw = w0.length();
        if !(dw > EFF_ZERO) {
            return Ok(station); // antipodal contacts: the section solve is singular here too
        }
        (w0 / dw, 1.0)
    };
    let mut a = [[0.0_f64; 4]; 4];
    let mut b = [0.0_f64; 4];
    for (i, (row, bi)) in a.iter_mut().zip(b.iter_mut()).take(3).enumerate() {
        *row = [
            ou[0].component(i),
            ov[0].component(i),
            -ou[1].component(i),
            -ov[1].component(i),
        ];
        *bi = -rp * (j0.n.component(i) - j1.n.component(i));
    }
    a[3] = [w.dot(ou[0]), w.dot(ov[0]), 0.0, 0.0];
    b[3] = a1 - rp * w.dot(j0.n);
    let x = solve4(&a, &b);
    let xs = x.unwrap_or([0.0; 4]);
    let cp = ou[0] * xs[0] + ov[0] * xs[1] + j0.n * rp;
    let cp2 = cp.length_squared();
    if x.is_none() || !(cp2 > 0.0) {
        return Ok(station); // the offsets tangent: no c'
    }

    // 3. c'': the equations differentiated twice, K_i the terms without u_i'', v_i''
    let uvp = [[xs[0], xs[1]], [xs[2], xs[3]]];
    let mut kv = [Vec3::UNDEF; 2];
    for ((dst, jet), [du, dv]) in kv.iter_mut().zip(&jets).zip(uvp) {
        let ouu = jet.suu + jet.nuu * d_r;
        let ouv = jet.suv + jet.nuv * d_r;
        let ovv = jet.svv + jet.nvv * d_r;
        *dst = ouu * (du * du)
            + ouv * (2.0 * du * dv)
            + ovv * (dv * dv)
            + (jet.nu * du + jet.nv * dv) * (2.0 * rp)
            + jet.n * rpp;
    }
    let mut a2 = 0.0;
    if on_edge {
        a2 = ac[3].dot(ac[0] - c) + 2.0 * ac[2].dot(ac[1] - cp) + ac[1].dot(ac[2]);
    }
    for (i, bi) in b.iter_mut().take(3).enumerate() {
        *bi = -(kv[0].component(i) - kv[1].component(i));
    }
    b[3] = a2 - w.dot(kv[0]);
    let Some(x) = solve4(&a, &b) else {
        return Ok(station);
    };
    let cpp = kv[0] + ou[0] * x[0] + ov[0] * x[1];

    // f_tt on the section: A0 - <p - c, c''>
    let a0 = cp2 - rp * rp - d_r * rpp;
    let mut least = BIG_DOUBLE;
    for jet in &jets {
        let end = a0 - (jet.s - c).dot(cpp);
        if end < least {
            least = end;
        }
    }
    if fsg_circular {
        // the touch circle: centre m on the centre line, through s1 and s2
        let mm = c + cp * ((j0.s - c).dot(cp) / cp2);
        let e1_raw = j0.s - mm;
        let rho = e1_raw.length();
        if rho > EFF_ZERO * d_r {
            let e1 = e1_raw / rho;
            let q = j1.s - mm;
            let e2_raw = q - e1 * q.dot(e1);
            let de2 = e2_raw.length();
            let e2 = if de2 > EFF_ZERO * d_r {
                e2_raw / de2
            } else {
                cp.cross(e1).unitize()?
            };
            let phi = det::atan2(q.dot(e2), q.dot(e1));
            // the most of a cos(phi) + b sin(phi) over [0, phi]
            let da = e1.dot(cpp);
            let db = e2.dot(cpp);
            let mut most = da;
            let at_end = da * det::cos(phi) + db * det::sin(phi);
            if at_end > most {
                most = at_end;
            }
            let star = det::atan2(db, da);
            if star > 0.0 && star < phi {
                most = f64::sqrt(da * da + db * db);
            }
            let arc = a0 - (mm - c).dot(cpp) - rho * most;
            if arc < least {
                least = arc;
            }
        }
    }
    station.progress = least / cp2;
    if !(station.progress > 0.0) {
        station.check = BallCheck::Regressive;
    }
    Ok(station)
}

/// `sm_BallSectionAt`: the solver's section in the plane square to its filleted edge at
/// the edge's `t`, on the faces' surfaces extended as the trace extends them; its guess
/// is the edge point dropped on each face, or where that finds none, `guess`'s contacts.
/// Not the fork's: for a rail rolled over a smooth far edge of its face, the whole length
/// (`fillet_tangent_rollover`), the point dropped is that edge's point nearest the edge
/// point ([`rolled_edge_point`]), on the face beyond: the edge point lies off that face, and
/// dropped on its surface extended it may land on another sheet of it (the far side of a
/// boss), where the solve finds the ball rolling there (#15767). On a seam of that surface the
/// point is taken on the side the ball rolls onto (`fillet_tangent_rollover::section_seeds`).
/// Also not the fork's: with `seam` [`SeamDomain::Wrapped`], a face's surface that closes on
/// itself in a direction is solved over its natural interval there, wrapping across its seam
/// (`FilletSolver::seam_domain`), not over that interval extended past the seam, where the
/// extension is not the closed surface: a contact just past the seam of the face it rolls on
/// is found on the same surface (#15767). [`SeamDomain::Extended`] solves as the trace does,
/// the domain extended past the seam: the proposal of a rollover of a round in a blend of
/// several (`rails_wholly_past`) asks for it: a proposal there that is not accepted after the
/// trace is refused, and the acceptance refuses a rolled rail that comes within the gap of a
/// face across its face's edges (as one ending on such a face does), so wrapping would refuse
/// rails rolled across a seam that the rollover recovery after the trace builds on main.
///
/// [`rolled_edge_point`]: crate::blend::fillet_tangent_rollover::rolled_edge_point
pub(crate) fn ball_section_at(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    edge_curve: &Curve,
    t: f64,
    guess: Option<&TsectPnt>,
    seam: SeamDomain,
) -> Result<Option<TsectPnt>> {
    ball_section_solved(k, target, solver, edge_curve, t, guess, seam, true, None)
}

/// [`ball_zone_state`] for the solver's ball (of `radius`, `None`: its own), its faces read
/// where the ball touches them (solidcraft #23594). Read first at the edge's points, as
/// before; only where that finds the zone open (the refusal of `refuse_collapsed_offsets`
/// and the hand-off to it in `refuse_irregular_balls`; the size a ball refused there names
/// is read at the edge's points alone) are the ball's sections solved
/// ([`ball_contacts_along_edge`]) and the faces read again at their contacts. A face is as
/// wide as the ball where the ball touches it, not on the strip beside the edge the round
/// takes away. The second reading only lifts the first: where it finds the zone open too,
/// the first reading's answer (its radius named) stands, so a refusal that stays names the
/// size the edge's points allow, as before; a zone unclassified or closed at the edge's
/// points stays so without the solves.
///
/// [`ball_zone_state`]: crate::blend::fillet_exact::ball_zone_state
///
/// # Errors
/// Those of [`ball_zone_state`] and the section solves.
pub(crate) fn ball_zone(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    radius: Option<f64>,
    joined: &[EdgeId],
) -> Result<CollapsedBallZone> {
    let at_edge = ball_zone_state(ops_of(solver), k, target, radius, joined, &[])?;
    if !matches!(at_edge, CollapsedBallZone::Open(_)) {
        return Ok(at_edge);
    }
    let contacts = ball_contacts_along_edge(k, target, solver, radius)?;
    if contacts.iter().all(Option::is_none) {
        return Ok(at_edge);
    }
    Ok(
        match ball_zone_state(ops_of(solver), k, target, radius, joined, &contacts)? {
            CollapsedBallZone::Open(_) => at_edge,
            lifted => lifted,
        },
    )
}

/// Not the fork's (solidcraft #23594): the ball's contacts with its two faces (each face's
/// uv) at the [`EDGE_STATIONS`]` + 1` equally spaced stations of the solver's edge, with a
/// ball of `radius` (`None`: the solver's own, which it has again after), each section solved
/// from the one before ([`ball_section_at`]); `None` at a station without a section or whose
/// solve fails (an error other than an unported step or a cancel, which are returned). Empty
/// where both faces are a plane, cone, cylinder, sphere or torus, which
/// [`ball_zone_open_at_an_end`] reads by their quadric, not at the contacts, or where the
/// solver has no edge or rolls no constant ball.
///
/// [`EDGE_STATIONS`]: crate::blend::fillet_exact::EDGE_STATIONS
/// [`ball_zone_open_at_an_end`]: crate::blend::fillet_exact::ball_zone_open_at_an_end
///
/// # Errors
/// Those of the section solves.
pub(crate) fn ball_contacts_along_edge(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    radius: Option<f64>,
) -> Result<Vec<Option<[Point2; 2]>>> {
    let analytic = |s: &Surface| {
        matches!(
            s.kind(),
            SurfaceKind::Plane(_)
                | SurfaceKind::Cone(_)
                | SurfaceKind::Sphere(_)
                | SurfaceKind::Torus(_)
        )
    };
    let base = solver.base();
    let (Some(s0), Some(s1)) = (base.surface(0)?, base.surface(1)?) else {
        return Ok(Vec::new());
    };
    if analytic(s0.surface.base_surface()) && analytic(s1.surface.base_surface()) {
        return Ok(Vec::new());
    }
    let Some((curve, ivl, _)) = edge_of(target, solver)? else {
        return Ok(Vec::new());
    };
    let own = match radius {
        Some(r) => {
            let own = ball_law(k, solver, &TsectPnt::new())?.r[0];
            if !set_ball_radius(solver, r)? {
                return Ok(Vec::new());
            }
            Some(own)
        }
        None => None,
    };
    let stations = crate::blend::fillet_exact::EDGE_STATIONS;
    let mut contacts = Vec::new();
    let mut near: Option<TsectPnt> = None;
    let solved = (|| -> Result<()> {
        for i in 0..=stations {
            let t = ivl.evaluate(f64::from(i) / f64::from(stations));
            // a station whose solve fails has no section: the edge's point reads it
            let section = match ball_section_at(
                k,
                target,
                solver,
                &curve,
                t,
                near.as_ref(),
                SeamDomain::Wrapped,
            ) {
                Ok(section) => section,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => None,
            };
            contacts.push(section.as_ref().map(|p| {
                let [[a, _], [b, _]] = p.uv_curve_pv;
                [Point2::new(a.x, a.y), Point2::new(b.x, b.y)]
            }));
            if section.is_some() {
                near = section;
            }
        }
        Ok(())
    })();
    if let Some(own) = own {
        // the solver's own radius back, whatever the solves did
        set_ball_radius(solver, own)?;
    }
    solved?;
    Ok(contacts)
}

/// [`ball_section_at`] solved from `guess`'s contacts alone, not from the edge's point dropped
/// on each face first: the section the band reaches from a neighbouring section, where the
/// solve from the edge's point can converge on another section in the same plane (one far
/// along the faces' extensions, T-4812). `None` without a guess or where it finds none.
///
/// # Errors
/// As [`ball_section_at`].
pub(crate) fn ball_section_from(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    edge_curve: &Curve,
    t: f64,
    guess: &TsectPnt,
    seam: SeamDomain,
) -> Result<Option<TsectPnt>> {
    ball_section_solved(
        k,
        target,
        solver,
        edge_curve,
        t,
        Some(guess),
        seam,
        false,
        None,
    )
}

/// [`ball_section_at`] (`seeded`: from the edge's point dropped on each face first) or
/// [`ball_section_from`] (from `guess` alone). `seeds`: the drops of one check of this solver's
/// edge ([`Seeds`]), found once for each edge point and pair of domains.
#[allow(clippy::too_many_arguments)]
fn ball_section_solved(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    edge_curve: &Curve,
    t: f64,
    guess: Option<&TsectPnt>,
    seam: SeamDomain,
    seeded: bool,
    seeds: Option<&Seeds>,
) -> Result<Option<TsectPnt>> {
    k.work_counters.add_ball_section();
    let ops = ops_of(solver);
    let (bases, domains) = bases_and_domains(k, &mut *ops)?;
    let pv = edge_curve.evaluate(k, t, 1, true, false)?;
    let (Some(&point), Some(&tangent)) = (pv.first(), pv.get(1)) else {
        return Ok(None);
    };
    if !(tangent.length() > EFF_ZERO) {
        return Ok(None);
    }
    let normal = tangent.unitize()?;
    let feet = if seeded {
        // the contacts of a section beside this one, or of another radius here, lie near the
        // feet; where the domain runs on past a seam a foot has two parameters, and the drop picks
        let near = guess
            .filter(|_| seam == SeamDomain::Wrapped)
            .map(|g| [g.uv_pos(SrfIndex::First), g.uv_pos(SrfIndex::Second)]);
        edge_feet(k, target, &mut *ops, &bases, &domains, point, near, seeds)?
    } else {
        None
    };
    // the plane solves on the caller's domain (`FilletSolver::seam_domain`): wrapped, a closed
    // base across its seam, as a contact just past the seam lies on the same surface, where the
    // domain extended past the seam is no longer it; the solver's own flag back after, whatever
    // the solves did
    let saved = ops.solver().seam_domain;
    ops.solver_mut().seam_domain = seam;
    let solved = solve_section(ops, k, target, (point, normal), &domains, feet, guess);
    ops.solver_mut().seam_domain = saved;
    solved
}

/// The solver's two base surfaces and the domains the trace solves on: the natural ones, extended
/// as for the trace.
///
/// # Errors
/// A missing offset surface ([`SolverFailure::OffsetSurfaceMissing`]); those of the domains.
fn bases_and_domains(
    k: &Kernel,
    ops: &mut dyn FilletSolverOps,
) -> Result<([Surface; 2], [Extent2d; 2])> {
    let bases: [Surface; 2] = {
        let s0 = ops
            .solver()
            .surface(0)?
            .ok_or_else(offset_surface_missing)?;
        let s1 = ops
            .solver()
            .surface(1)?
            .ok_or_else(offset_surface_missing)?;
        [
            s0.surface.base_surface().clone(),
            s1.surface.base_surface().clone(),
        ]
    };
    let mut domains: [Extent2d; 2] = [
        bases[0].natural_uv_domain_with_nurb(k)?,
        bases[1].natural_uv_domain_with_nurb(k)?,
    ];
    for (base, domain) in bases.iter().zip(domains.iter_mut()) {
        ops.setup_offset_extension(k, base, domain)?;
    }
    Ok((bases, domains))
}

/// The seeds of one check of a solver's edge ([`ball_is_regular`]): [`dropped_feet`]'s answer for
/// each edge point and pair of domains it was asked for. The scan asks again at one point for
/// each radius it tries there (a limit's bisection: some 40 radii) and the dip pass at the scan's
/// own points, and the answer does not depend on the radius: the edge's point and the faces' base
/// surfaces are the solver's own whatever its ball's radius, and the domains the drops run on,
/// which may, are part of the key. A drop on a free-form face is a global solve, most of such a
/// scan's time (`every-fillet-after-fillet-curvature-front-then-side-r3`: 95% of its seeds asked
/// again). Kept only for the check: its solver, target and edge stay the same throughout.
/// Ordered, so that [`Seeds::nearest`] gives the same answer in every run.
#[derive(Default)]
struct Seeds(RefCell<BTreeMap<SeedKey, Option<[Point2; 2]>>>);

/// [`Seeds`]' key: the bits of the edge point and of the two domains.
type SeedKey = [u64; 11];

impl Seeds {
    /// The key of `point` dropped on the two `domains`: their bits.
    fn key(point: Point3, domains: &[Extent2d; 2]) -> SeedKey {
        let [d0, d1] = domains;
        [
            point.x.to_bits(),
            point.y.to_bits(),
            point.z.to_bits(),
            d0.min.x.to_bits(),
            d0.min.y.to_bits(),
            d0.max.x.to_bits(),
            d0.max.y.to_bits(),
            d1.min.x.to_bits(),
            d1.min.y.to_bits(),
            d1.max.x.to_bits(),
            d1.max.y.to_bits(),
        ]
    }

    fn keep(&self, key: SeedKey, feet: Option<[Point2; 2]>) {
        self.0.borrow_mut().insert(key, feet);
    }

    /// The feet kept for the edge point nearest `point`.
    fn nearest(&self, point: Point3) -> Option<[Point2; 2]> {
        self.0
            .borrow()
            .iter()
            .filter_map(|(key, feet)| {
                let [x, y, z, ..] = *key;
                let at = Point3::new(f64::from_bits(x), f64::from_bits(y), f64::from_bits(z));
                feet.map(|feet| (point.distance(at), feet))
            })
            .min_by(|(a, _), (b, _)| a.total_cmp(b))
            .map(|(_, feet)| feet)
    }
}

/// [`dropped_feet`] at the edge's `point`, kept in `seeds` where given; the drops start near the
/// feet kept for the nearest edge point, else at `near`.
///
/// # Errors
/// Those of [`dropped_feet`].
#[allow(clippy::too_many_arguments)]
fn edge_feet(
    k: &Kernel,
    target: &mut Brep,
    ops: &mut dyn FilletSolverOps,
    bases: &[Surface; 2],
    domains: &[Extent2d; 2],
    point: Point3,
    near: Option<[Point2; 2]>,
    seeds: Option<&Seeds>,
) -> Result<Option<[Point2; 2]>> {
    let Some(seeds) = seeds else {
        return dropped_feet(k, target, ops, bases, domains, point, near);
    };
    let key = Seeds::key(point, domains);
    let kept = seeds.0.borrow().get(&key).copied();
    if let Some(kept) = kept {
        return Ok(kept);
    }
    let near = seeds.nearest(point).or(near);
    let feet = dropped_feet(k, target, ops, bases, domains, point, near)?;
    seeds.keep(key, feet);
    Ok(feet)
}

/// [`ball_section_at`]'s guesses: where a ball of radius 0 touches each face, dropped on its
/// base; `None` where a drop fails. `near`: about where the feet are ([`foot_near`]).
///
/// # Errors
/// Those of the seeds and the drops.
fn dropped_feet(
    k: &Kernel,
    target: &mut Brep,
    ops: &mut dyn FilletSolverOps,
    bases: &[Surface; 2],
    domains: &[Extent2d; 2],
    point: Point3,
    near: Option<[Point2; 2]>,
) -> Result<Option<[Point2; 2]>> {
    // where a ball of radius 0 touches each face: the edge's point, or for a rail rolled over a
    // smooth far edge of its face (`fillet_tangent_rollover`) that edge's point nearest it, on
    // the face beyond
    let seeds =
        crate::blend::fillet_tangent_rollover::section_seeds(k, target, ops.solver(), point)?;
    let tol = ops.solver().approx_tol_3d;
    let mut feet = [Point2::UNDEF; 2];
    for (rail, (((base, domain), foot), seed)) in bases
        .iter()
        .zip(domains)
        .zip(feet.iter_mut())
        .zip(seeds)
        .enumerate()
    {
        let fan = ops
            .solver()
            .rolled_edges
            .get(rail)
            .copied()
            .flatten()
            .map(|rolled| rolled.fan);
        if let Some(guess) =
            crate::blend::fillet_standard_solver::p2::edge_support_guess(k, base, fan, seed.point)?
        {
            *foot = guess;
            continue;
        }
        let near = near
            .and_then(|near| near.get(rail).copied())
            .filter(|_| seed.seam_side.is_none());
        if let Some(near) = near {
            if let Some(found) = foot_near(k, base, seed.point, near, tol)? {
                *foot = found;
                continue;
            }
        }
        let drop = base.drop_point::<NoObject>(
            k,
            seed.point,
            domain,
            &DropPointOptions {
                tgt_seam_side: seed.seam_side,
                ..DropPointOptions::default()
            },
        )?;
        if !drop.success {
            return Ok(None);
        }
        *foot = drop.result_uv;
    }
    Ok(Some(feet))
}

/// The foot of `point` on the face's surface `base` by a local solve from `near`, a place on it
/// near by, in place of a drop's search of the whole surface. Taken only where the foot lies on
/// the point, within `tol` (what a section is solved to): no other foot is nearer by more than
/// that. `None` where it does not, or for a plane, whose drop is a projection.
///
/// # Errors
/// A cancellation; a solve that fails otherwise finds nothing, and the drop decides.
fn foot_near(
    k: &Kernel,
    base: &Surface,
    point: Point3,
    near: Point2,
    tol: f64,
) -> Result<Option<Point2>> {
    if matches!(base.kind(), SurfaceKind::Plane(_)) {
        return Ok(None);
    }
    let domain = base.natural_uv_domain_with_nurb(k)?;
    let solve = match base.local_point_solve::<NoObject>(
        k,
        &domain,
        SolverOperation::Minimize,
        point,
        near,
    ) {
        Ok(solve) => solve,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let foot = &solve.solution.start;
    if solve.found && foot.solution_value <= tol {
        return Ok(Some(Point2::new(foot.param(0)?, foot.param(1)?)));
    }
    Ok(None)
}

/// [`ball_section_at`]'s plane solves through `plane` (its point and normal) on `domains`: from
/// `guesses` (the dropped feet), and where that finds none, from `guess`'s contacts.
///
/// # Errors
/// Those of the solves.
fn solve_section(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    target: &mut Brep,
    (point, normal): (Point3, Vec3),
    domains: &[Extent2d; 2],
    guesses: Option<[Point2; 2]>,
    guess: Option<&TsectPnt>,
) -> Result<Option<TsectPnt>> {
    let [d0, d1] = domains;
    let mut found = false;
    let mut section = TsectPnt::new();
    if let Some([g0, g1]) = guesses {
        found = ops.point_on_plane_solve(
            k,
            Some(&mut *target),
            point,
            normal,
            d0,
            d1,
            g0,
            g1,
            &mut section,
        )?;
    }
    if !found {
        if let Some(g) = guess {
            section = TsectPnt::new();
            found = ops.point_on_plane_solve(
                k,
                Some(&mut *target),
                point,
                normal,
                d0,
                d1,
                g.uv_pos(SrfIndex::First),
                g.uv_pos(SrfIndex::Second),
                &mut section,
            )?;
        }
    }
    Ok(found.then_some(section))
}

/// The section near the next one (`rNear`, `rbNear` of the fork), and whether the last
/// [`regular_at`] found it (not one before it).
#[derive(Debug, Clone, Default)]
struct Near(Option<TsectPnt>, bool);

/// `sm_RegularAt`: whether the solver's ball is regular at the section at the edge's `t`,
/// with the ball's radius `radius` for a constant ball (0: the solver's own), its
/// surfaces' offsets back at the solver's own after. `near` is the guess, then this
/// section if found. `seeds`: the scan's drops of the edge's points ([`Seeds`]).
#[allow(clippy::too_many_arguments)] // the scan's state, as `ball_section_solved` takes it
fn regular_at(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    edge_curve: &Curve,
    t: f64,
    radius: f64,
    near: &mut Near,
    seeds: &Seeds,
) -> Result<(bool, BallStation)> {
    near.1 = false;
    let mut station = BallStation::default();
    let mut own = 0.0;
    if radius > 0.0 {
        let (rolls, on_edge) = rolls_a_ball(solver);
        if !rolls || on_edge {
            return Ok((true, station));
        }
        let any = TsectPnt::new();
        own = ball_law(k, solver, &any)?.r[0];
        if !set_ball_radius(solver, radius)? {
            return Ok((true, station));
        }
    }
    let mut found = false;
    let result = (|| -> Result<()> {
        if let Some(pnt) = ball_section_solved(
            k,
            target,
            solver,
            edge_curve,
            t,
            near.0.as_ref(),
            SeamDomain::Wrapped,
            true,
            Some(seeds),
        )? {
            found = true;
            let judged = judge_ball_at(k, solver, &pnt);
            near.0 = Some(pnt);
            station = judged?;
        }
        Ok(())
    })();
    if radius > 0.0 {
        // the solver's own radius back, whatever the solve did
        let _ = set_ball_radius(solver, own);
    }
    result?;
    near.1 = found;
    let regular = if radius > 0.0 && !found {
        false // no section at the trial radius: not one that works
    } else {
        !(station.check != BallCheck::Unjudged && station.check != BallCheck::Regular)
    };
    Ok((regular, station))
}

/// Exact rigid symmetry of a constant-ball blend's sections along its edge (not upstream):
/// when the edge and both base surfaces are invariant under a 1-parameter rigid group
/// (translation along a line, or rotation about a circle's axis), every station along the
/// edge has congruent differential geometry and a rigidly transformed ball section.
#[derive(Debug, Clone, Copy)]
pub(super) enum SectionSymmetry {
    /// Straight edge between two planes parallel to the edge.
    Translational,
    /// Circular edge between two surfaces (planes and/or cones/cylinders) invariant under
    /// rotation about `(center, axis)`.
    Rotational { center: Point3, axis: Vec3 },
}

impl SectionSymmetry {
    /// Maps a section `[centre, rail1, rail2]` solved at edge point `p_ref` onto the station
    /// at edge point `p_at` by the exact rigid isometry of this symmetry.
    pub(super) fn transform_section(
        self,
        p_ref: Point3,
        p_at: Point3,
        pts: [Point3; 3],
    ) -> Option<[Point3; 3]> {
        match self {
            Self::Translational => {
                let shift = p_at - p_ref;
                Some([pts[0] + shift, pts[1] + shift, pts[2] + shift])
            }
            Self::Rotational { center, axis } => {
                let u0 = (p_ref - center) - axis * (p_ref - center).dot(axis);
                let u1 = (p_at - center) - axis * (p_at - center).dot(axis);
                let (len0, e0) = u0.length_and_unit()?;
                let (len1, e1) = u1.length_and_unit()?;
                if (len0 - len1).abs() > EFF_ZERO * (1.0 + len0) {
                    return None;
                }
                let cos_a = e0.dot(e1).clamp(-1.0, 1.0);
                let sin_a = axis.dot(e0.cross(e1));
                let rot = |pt: Point3| {
                    let v = pt - center;
                    center
                        + v * cos_a
                        + axis.cross(v) * sin_a
                        + axis * (axis.dot(v) * (1.0 - cos_a))
                };
                Some([rot(pts[0]), rot(pts[1]), rot(pts[2])])
            }
        }
    }
}

/// Whether `surface` is globally invariant under rotation about the line through `center`
/// along unit `axis`: a plane orthogonal to `axis`, or a cone/cylinder coaxial with it.
pub(crate) fn is_rotationally_invariant(surface: &Surface, center: Point3, axis: Vec3) -> bool {
    match surface.kind() {
        SurfaceKind::Plane(pl) => pl
            .evaluate_normal()
            .unitize()
            .is_ok_and(|n| n.cross(axis).length() <= EFF_ZERO),
        SurfaceKind::Cone(co) => {
            let can = co.canonical();
            let Ok(co_axis) = can.origin.z_axis().unitize() else {
                return false;
            };
            if co_axis.cross(axis).length() > EFF_ZERO {
                return false;
            }
            let diff = can.origin.origin() - center;
            diff.cross(axis).length() <= EFF_ZERO * (1.0 + diff.length())
        }
        _ => false,
    }
}

/// Extracts the active NURB sub-curve of `curve` restricted to `ivl`, borrowing when `ivl`
/// already matches the curve's full knot domain. Edges on composite sketches often share a
/// multi-span B-spline whose individual edge spans are straight lines or circular arcs.
fn bspline_segment_on<'a>(
    curve: &'a crate::nurbs::b_spline_curve::BSplineCurve,
    ivl: &Extent1d,
) -> Option<Cow<'a, crate::nurbs::crv_basic::Curve>> {
    let cur = curve.nurb_ref().ok()?;
    let knots = cur.knots();
    let p = cur.degree();
    let u_min = *knots.get(p)?;
    let u_max = *knots.get(knots.len().checked_sub(p + 1)?)?;
    let ul = ivl.min();
    let ur = ivl.max();
    if !(ul.is_finite() && ur.is_finite() && ul < ur) {
        return None;
    }
    if (ul - u_min).abs() <= EFF_ZERO * (1.0 + u_min.abs())
        && (ur - u_max).abs() <= EFF_ZERO * (1.0 + u_max.abs())
    {
        return Some(Cow::Borrowed(cur));
    }
    let ul = ul.max(u_min).min(u_max);
    let ur = ur.max(u_min).min(u_max);
    if !(ul < ur) {
        return None;
    }
    cur.extract_seg(ul, ur).ok().map(Cow::Owned)
}

/// Unit direction of a straight NURB curve of any degree (finite positive weights and all
/// control points collinear on the line through its ends, so by the convex hull property the
/// entire curve lies on that line); `None` for any curved or degenerate NURB.
fn straight_nurb_direction(cur: &crate::nurbs::crv_basic::Curve) -> Option<Vec3> {
    let cpts = cur.cpts();
    if cpts.len() < 2 {
        return None;
    }
    let euclid = |i: usize| -> Option<Point3> {
        let (p, w) = cpts.get(i)?.to_euclid_and_w();
        let w = if w == crate::nurbs::math::NOW { 1.0 } else { w };
        (w.is_finite() && w > 0.0 && p.x.is_finite() && p.y.is_finite() && p.z.is_finite())
            .then_some(p)
    };
    let p0 = euclid(0)?;
    let p_last = euclid(cpts.len() - 1)?;
    let dir = (p_last - p0).unitize().ok()?;
    for i in 1..cpts.len() {
        let p = euclid(i)?;
        let d = p - p0;
        let len = d.length();
        if d.cross(dir).length() > EFF_ZERO * (1.0 + len) {
            return None;
        }
    }
    Some(dir)
}

/// Bernstein-enclosed check that a degree-2 clamped rational Bezier-span NURB `cur`
/// (interior knots all multiplicity 2, as built by `BSplineCurve::create_circle_segment`
/// and `Ellipse::make_nurb`) is a circular arc coaxial with `(center, axis)` in a plane
/// orthogonal to unit `axis`.
///
/// Because every control weight is positive, the rational Bezier span lies in the convex
/// hull of its control points, so the maximum axial deviation over the full span is
/// enclosed by `max_i |(P_i - plane_center) · axis|`. Likewise, the squared radial error
/// `|C_perp(t)|^2 - R^2 = Q(t) / D(t)^2` is enclosed over the full span by the five
/// degree-4 Bernstein coefficients of `Q(t)` divided by `min_i(w_i)^2`. Both enclosed
/// deviations (including outward Higham rounding) must stay within `EFF_ZERO * (1 + R)`.
fn nurb_is_coaxial_circle(
    cur: &crate::nurbs::crv_basic::Curve,
    center: Point3,
    axis: Vec3,
) -> bool {
    use crate::geom::certified::{gamma, next_down, next_up};

    if cur.degree() != 2 {
        return false;
    }
    let knots = cur.knots();
    let cpts = cur.cpts();
    // Distinct knots with multiplicities: clamped ends (3), interior Bezier breaks (2).
    let mut mults: Vec<(f64, usize)> = Vec::new();
    for &u in knots {
        if !u.is_finite() {
            return false;
        }
        match mults.last_mut() {
            Some((v, count)) if *v == u => *count += 1,
            _ => mults.push((u, 1)),
        }
    }
    let Some(last) = mults.len().checked_sub(1) else {
        return false;
    };
    if last == 0
        || !mults
            .iter()
            .enumerate()
            .all(|(i, &(_, c))| c == if i == 0 || i == last { 3 } else { 2 })
        || cpts.len() != 2 * last + 1
    {
        return false;
    }
    let point = |i: usize| -> Option<(Point3, f64, f64)> {
        let (p, w) = cpts.get(i)?.to_euclid_and_w();
        let w = if w == crate::nurbs::math::NOW { 1.0 } else { w };
        if !(w.is_finite() && w > 0.0 && p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return None;
        }
        // Coordinate rounding from `to_euclid_and_w` (`1/w` multiply per coordinate).
        let p_err = next_up(gamma(4) * p.length());
        p_err.is_finite().then_some((p, w, p_err))
    };
    let Some((first_p, _, _)) = point(0) else {
        return false;
    };
    let plane_h = (first_p - center).dot(axis);
    let plane_center = center + axis * plane_h;
    let radius = (first_p - plane_center).length();
    if !(radius.is_finite() && radius > EFF_ZERO) {
        return false;
    }
    let r2 = radius * radius;
    let limit = EFF_ZERO * (1.0 + radius);
    if !(r2.is_finite() && limit.is_finite()) {
        return false;
    }
    for s in 0..last {
        let (Some((p0, w0, e0)), Some((p1, w1, e1)), Some((p2, w2, e2))) =
            (point(2 * s), point(2 * s + 1), point(2 * s + 2))
        else {
            return false;
        };
        // Full-span axial enclosure via positive-weight convex hull property.
        let mut r_perp = [Vec3::ZERO; 3];
        let mut r_hi = [0.0_f64; 3];
        let mut r_err = [0.0_f64; 3];
        for (idx, (p, pe)) in [(p0, e0), (p1, e1), (p2, e2)].into_iter().enumerate() {
            let diff = p - plane_center;
            let diff_len = diff.length();
            let h = diff.dot(axis);
            let axial_hi = next_up(next_up(h.abs() + next_up(gamma(8) * diff_len)) + pe);
            if !(axial_hi.is_finite() && axial_hi <= limit) {
                return false;
            }
            let rp = diff - axis * h;
            let rp_err = next_up(next_up(gamma(8) * diff_len) + pe);
            let rp_hi = next_up(rp.length() + rp_err);
            if !(rp_err.is_finite() && rp_hi.is_finite()) {
                return false;
            }
            if let Some(slot) = r_perp.get_mut(idx) {
                *slot = rp;
            }
            if let Some(slot) = r_hi.get_mut(idx) {
                *slot = rp_hi;
            }
            if let Some(slot) = r_err.get_mut(idx) {
                *slot = rp_err;
            }
        }
        // Require positive-arc orientation (middle control on the same half-space as both ends).
        if !(r_perp[0].dot(r_perp[1]) > 0.0 && r_perp[2].dot(r_perp[1]) > 0.0) {
            return false;
        }
        let ws = [w0, w1, w2];
        // Outward error bound on `w_i * w_j * (r_i · r_j - R^2)`.
        let term = |i: usize, j: usize| -> Option<(f64, f64)> {
            let wi = *ws.get(i)?;
            let wj = *ws.get(j)?;
            let ri = *r_perp.get(i)?;
            let rj = *r_perp.get(j)?;
            let hi_i = *r_hi.get(i)?;
            let hi_j = *r_hi.get(j)?;
            let er_i = *r_err.get(i)?;
            let er_j = *r_err.get(j)?;
            let ww = wi * wj;
            let val = ww * (ri.dot(rj) - r2);
            let mag = next_up(next_up(ww) * next_up(next_up(hi_i * hi_j) + r2));
            let pert = next_up(next_up(ww) * next_up(next_up(er_i * hi_j) + next_up(er_j * hi_i)));
            let err = next_up(next_up(gamma(24) * mag) + pert);
            (val.is_finite() && err.is_finite()).then_some((val, err))
        };
        let (
            Some((a00, e00)),
            Some((a01, e01)),
            Some((a02, e02)),
            Some((a11, e11)),
            Some((a12, e12)),
            Some((a22, e22)),
        ) = (
            term(0, 0),
            term(0, 1),
            term(0, 2),
            term(1, 1),
            term(1, 2),
            term(2, 2),
        )
        else {
            return false;
        };
        // Degree-4 Bernstein coefficients of Q(t) = |N_perp(t)|^2 - R^2 D(t)^2:
        // q0 = a00, q1 = a01, q2 = (1/3) a02 + (2/3) a11, q3 = a12, q4 = a22.
        let q0_hi = next_up(a00.abs() + e00);
        let q1_hi = next_up(a01.abs() + e01);
        let q2_val = (a02 + 2.0 * a11) / 3.0;
        let q2_err = next_up(
            next_up(next_up(e02 + next_up(2.0 * e11)) / 3.0) + next_up(gamma(4) * q2_val.abs()),
        );
        let q2_hi = next_up(q2_val.abs() + q2_err);
        let q3_hi = next_up(a12.abs() + e12);
        let q4_hi = next_up(a22.abs() + e22);
        let q_max_hi = q0_hi.max(q1_hi).max(q2_hi).max(q3_hi).max(q4_hi);
        let w_min = w0.min(w1).min(w2);
        let w_min_sq = next_down(w_min * w_min);
        if !(q_max_hi.is_finite() && w_min_sq > 0.0) {
            return false;
        }
        // | |C_perp(t)| - R | <= | |C_perp(t)|^2 - R^2 | / R <= q_max_hi / (w_min^2 * R).
        let radial_err = next_up(next_up(q_max_hi / w_min_sq) / radius);
        if !(radial_err.is_finite() && radial_err <= limit) {
            return false;
        }
    }
    true
}

/// Detects exact [`SectionSymmetry`] for a constant equal-radius ball solver without tangent
/// rollover over the edge interval `ivl`. Returns `Ok(None)` for any solver or geometry that
/// does not prove exact symmetry.
pub(super) fn section_symmetry(
    solver: &SolverObject,
    edge_curve: &Curve,
    ivl: &Extent1d,
) -> Result<Option<SectionSymmetry>> {
    let (rolls, on_edge) = rolls_a_ball(solver);
    if !rolls || on_edge {
        return Ok(None);
    }
    let base = solver.base();
    if base.rolled_faces.iter().any(Option::is_some) {
        return Ok(None);
    }
    let (Some(s0), Some(s1)) = (base.surface(0)?, base.surface(1)?) else {
        return Ok(None);
    };
    let b0 = s0.surface.base_surface();
    let b1 = s1.surface.base_surface();
    let bspline_seg = match edge_curve.kind() {
        CurveKind::BSpline(c) => bspline_segment_on(c, ivl),
        _ => None,
    };
    let straight_dir = match edge_curve.kind() {
        CurveKind::Line(l) => l.canonical_unit().vector.unitize().ok(),
        CurveKind::BSpline(_) => bspline_seg.as_deref().and_then(straight_nurb_direction),
        _ => None,
    };
    if let Some(dir) = straight_dir {
        let (SurfaceKind::Plane(p0), SurfaceKind::Plane(p1)) = (b0.kind(), b1.kind()) else {
            return Ok(None);
        };
        let (Ok(n0), Ok(n1)) = (
            p0.evaluate_normal().unitize(),
            p1.evaluate_normal().unitize(),
        ) else {
            return Ok(None);
        };
        if n0.dot(dir).abs() <= EFF_ZERO && n1.dot(dir).abs() <= EFF_ZERO {
            return Ok(Some(SectionSymmetry::Translational));
        }
        return Ok(None);
    }
    match edge_curve.kind() {
        CurveKind::Ellipse(el) => {
            let can = el.canonical();
            let (rx, ry) = (can.radius_x, can.radius_y);
            if !(rx.is_finite()
                && ry.is_finite()
                && rx > EFF_ZERO
                && (rx - ry).abs() <= EFF_ZERO * (1.0 + rx))
            {
                return Ok(None);
            }
            let x = can.position.x_axis();
            let y = can.position.y_axis();
            if (x.length() - 1.0).abs() > EFF_ZERO
                || (y.length() - 1.0).abs() > EFF_ZERO
                || x.dot(y).abs() > EFF_ZERO
            {
                return Ok(None);
            }
            let Ok(axis) = can.position.z_axis().unitize() else {
                return Ok(None);
            };
            let center = can.position.origin();
            if is_rotationally_invariant(b0, center, axis)
                && is_rotationally_invariant(b1, center, axis)
            {
                Ok(Some(SectionSymmetry::Rotational { center, axis }))
            } else {
                Ok(None)
            }
        }
        CurveKind::BSpline(_) => {
            let Some(seg) = bspline_seg.as_deref() else {
                return Ok(None);
            };
            // Circular B-spline edge span between a coaxial cone/cylinder and an orthogonal
            // plane (or two coaxial cones).
            let ((SurfaceKind::Cone(cone), _) | (_, SurfaceKind::Cone(cone))) =
                (b0.kind(), b1.kind())
            else {
                return Ok(None);
            };
            let can = cone.canonical();
            let Ok(axis) = can.origin.z_axis().unitize() else {
                return Ok(None);
            };
            let center = can.origin.origin();
            if is_rotationally_invariant(b0, center, axis)
                && is_rotationally_invariant(b1, center, axis)
                && nurb_is_coaxial_circle(seg, center, axis)
            {
                Ok(Some(SectionSymmetry::Rotational { center, axis }))
            } else {
                Ok(None)
            }
        }
        _ => Ok(None),
    }
}

/// Fast O(1) containment check verifying that rigidly transformed contacts `[rail1, rail2]`
/// lie inside the same extended UV domains [`ball_section_at`] solves on.
pub(super) struct SymmetryDomains {
    checks: [FaceDomainCheck; 2],
}

enum FaceDomainCheck {
    Plane {
        p_mid: Point3,
        uv_mid: Point2,
        du: Vec3,
        dv: Vec3,
        e: f64,
        f: f64,
        g: f64,
        inv_det: f64,
        domain: Extent2d,
        natural_domain: Extent2d,
    },
    /// Coaxial cone/cylinder where `rail_mid` lies in the same meridian half-plane as
    /// `p_mid`: every rotated contact keeps the exact same height and shares the edge's
    /// meridian angle, so it stays inside the extended domain automatically.
    CoaxialCone,
}

impl SymmetryDomains {
    /// Builds O(1) domain checks from the solver's base surfaces and the midpoint witness
    /// `(p_mid, uv_mid, [rail1_mid, rail2_mid])`. Works for any planar parameterization
    /// (including reparameterized or UV-swapped planes) via its exact affine first derivatives.
    pub(super) fn try_new(
        k: &Kernel,
        solver: &mut SolverObject,
        sym: SectionSymmetry,
        p_mid: Point3,
        uvs_mid: [Point2; 2],
        rails_mid: [Point3; 2],
    ) -> Result<Option<Self>> {
        let ops = ops_of(solver);
        let bases: [Surface; 2] = {
            let s0 = ops
                .solver()
                .surface(0)?
                .ok_or_else(offset_surface_missing)?;
            let s1 = ops
                .solver()
                .surface(1)?
                .ok_or_else(offset_surface_missing)?;
            [
                s0.surface.base_surface().clone(),
                s1.surface.base_surface().clone(),
            ]
        };
        // Keep both the unextended natural UV domain and the solver's extended trace domain:
        // full-interval regularity is certified strictly inside `domains` (extended), while
        // requiring every station to stay within `natural_domains` guarantees no station would
        // have triggered an in-place `OffsetSurface` extension inside `point_on_plane_solve`
        // (`take_extension_of`) that downstream tracing or corner-ball solves depend on.
        let natural_domains: [Extent2d; 2] = [
            bases[0].natural_uv_domain_with_nurb(k)?,
            bases[1].natural_uv_domain_with_nurb(k)?,
        ];
        let mut domains = natural_domains;
        for (base, domain) in bases.iter().zip(domains.iter_mut()) {
            ops.setup_offset_extension(k, base, domain)?;
        }
        let mut built: [Option<FaceDomainCheck>; 2] = [None, None];
        for (((((base, domain), natural_domain), &uv_mid), &rail_mid), slot) in bases
            .iter()
            .zip(domains)
            .zip(natural_domains)
            .zip(&uvs_mid)
            .zip(&rails_mid)
            .zip(built.iter_mut())
        {
            match base.kind() {
                SurfaceKind::Plane(_) => {
                    if !natural_domain.contains_point(uv_mid, 0.0)
                        || !domain.contains_point(uv_mid, 0.0)
                    {
                        return Ok(None);
                    }
                    let (eval_p, du, dv) = base.evaluate_1st_derivatives(k, uv_mid, true, true)?;
                    if eval_p.distance(rail_mid) > 1.0e-9 * (1.0 + rail_mid.length()) {
                        return Ok(None);
                    }
                    let (e, f, g) = (du.dot(du), du.dot(dv), dv.dot(dv));
                    let det = e * g - f * f;
                    if !(det.is_finite() && det > EFF_ZERO * e * g) {
                        return Ok(None);
                    }
                    *slot = Some(FaceDomainCheck::Plane {
                        p_mid: eval_p,
                        uv_mid,
                        du,
                        dv,
                        e,
                        f,
                        g,
                        inv_det: 1.0 / det,
                        domain,
                        natural_domain,
                    });
                }
                SurfaceKind::Cone(_) => {
                    if !natural_domain.contains_point(uv_mid, 0.0)
                        || !domain.contains_point(uv_mid, 0.0)
                    {
                        return Ok(None);
                    }
                    let SectionSymmetry::Rotational { center, axis } = sym else {
                        return Ok(None);
                    };
                    let rp = (p_mid - center) - axis * (p_mid - center).dot(axis);
                    let rr = (rail_mid - center) - axis * (rail_mid - center).dot(axis);
                    let rp_len = rp.length();
                    let rr_len = rr.length();
                    if !(rp_len > EFF_ZERO
                        && rr_len > EFF_ZERO
                        && rp.dot(rr) > EFF_ZERO * rp_len * rr_len
                        && rp.cross(rr).length() <= 1.0e-9 * rp_len * rr_len)
                    {
                        return Ok(None);
                    }
                    *slot = Some(FaceDomainCheck::CoaxialCone);
                }
                _ => return Ok(None),
            }
        }
        let [Some(c0), Some(c1)] = built else {
            return Ok(None);
        };
        Ok(Some(Self { checks: [c0, c1] }))
    }

    /// Whether both transformed rail contacts lie inside the solver's natural and extended
    /// domains (used for interior stations in `band_cuts`, guaranteeing no station triggers
    /// an unperformed in-place `OffsetSurface` extension).
    pub(super) fn contains(&self, rails: [Point3; 2]) -> bool {
        self.checks
            .iter()
            .zip(rails)
            .all(|(check, pt)| match *check {
                FaceDomainCheck::Plane {
                    p_mid,
                    uv_mid,
                    du,
                    dv,
                    e,
                    f,
                    g,
                    inv_det,
                    domain,
                    natural_domain,
                } => {
                    let w = pt - p_mid;
                    let (wu, wv) = (w.dot(du), w.dot(dv));
                    let uv = Point2::new(
                        uv_mid.x + (g * wu - f * wv) * inv_det,
                        uv_mid.y + (e * wv - f * wu) * inv_det,
                    );
                    if !(uv.x.is_finite() && uv.y.is_finite()) {
                        return false;
                    }
                    let margin = crate::geom::certified::next_up(
                        crate::geom::certified::gamma(12) * (1.0 + uv.x.abs().max(uv.y.abs())),
                    );
                    margin.is_finite()
                        && domain.contains_point(uv, -margin)
                        && natural_domain.contains_point(uv, -margin)
                }
                FaceDomainCheck::CoaxialCone => true,
            })
    }

    /// Certifies over the ENTIRE edge interval `ivl` (with zero sampling) that both
    /// rigidly transformed rail contacts stay inside their extended UV domains.
    ///
    /// Uses `curve.piece_hull_points(ivl)` (certified convex-hull enclosure of `E(t)` over
    /// all `t in ivl`) together with the fact that for both `Translational` and `Rotational`
    /// symmetry, the map from edge point `p` to the planar rail contact `r(p)` is affine,
    /// and a plane's `(u, v)` coordinates are affine functions of `r(p)`. By convexity of
    /// the UV rectangle `domain`, proving every hull vertex (widened outward by its hull
    /// slack, circle radial tolerance, and Higham rounding) lies inside `domain` proves
    /// containment for every `t in ivl`.
    ///
    /// Returns `false` whenever the hull cannot be obtained or any widened vertex exits
    /// `domain`, so the caller falls through to the existing full validation loop.
    pub(super) fn contains_curve_enclosure(
        &self,
        sym: SectionSymmetry,
        curve: &Curve,
        ivl: &Extent1d,
        p_mid: Point3,
        rails_mid: [Point3; 2],
    ) -> bool {
        use crate::geom::certified::{gamma, next_up};

        let Some(hull) = curve.piece_hull_points(ivl) else {
            return false;
        };
        if hull.is_empty() {
            return false;
        }
        for (check, rail_mid) in self.checks.iter().zip(rails_mid) {
            let FaceDomainCheck::Plane {
                p_mid: eval_p,
                uv_mid,
                du,
                dv,
                e,
                f,
                g,
                inv_det,
                domain,
                natural_domain,
            } = *check
            else {
                continue;
            };
            let au = (du * g - dv * f) * inv_det;
            let av = (dv * e - du * f) * inv_det;
            let au_l1 = au.x.abs() + au.y.abs() + au.z.abs();
            let av_l1 = av.x.abs() + av.y.abs() + av.z.abs();
            let au_l2 = au.length();
            let av_l2 = av.length();
            let eval_err = eval_p.distance(rail_mid);
            if !(au_l1.is_finite()
                && av_l1.is_finite()
                && au_l2.is_finite()
                && av_l2.is_finite()
                && eval_err.is_finite())
            {
                return false;
            }
            let dom_min = domain.min();
            let dom_max = domain.max();
            let nat_min = natural_domain.min();
            let nat_max = natural_domain.max();
            match sym {
                SectionSymmetry::Translational => {
                    for &(h_pt, slack) in &hull {
                        if !(h_pt.x.is_finite()
                            && h_pt.y.is_finite()
                            && h_pt.z.is_finite()
                            && slack.is_finite()
                            && slack >= 0.0)
                        {
                            return false;
                        }
                        let q = rail_mid + (h_pt - p_mid);
                        let w = q - eval_p;
                        let uv = Point2::new(uv_mid.x + w.dot(au), uv_mid.y + w.dot(av));
                        if !(uv.x.is_finite() && uv.y.is_finite()) {
                            return false;
                        }
                        let w_len = w.length();
                        let pos_scale = next_up(
                            1.0 + p_mid
                                .length()
                                .max(h_pt.length())
                                .max(rail_mid.length())
                                .max(w_len),
                        );
                        let mu = next_up(
                            next_up(au_l1 * slack)
                                + next_up(
                                    next_up(au_l2 * eval_err)
                                        + next_up(
                                            gamma(32)
                                                * next_up(
                                                    1.0 + uv.x.abs() + next_up(au_l2 * pos_scale),
                                                ),
                                        ),
                                ),
                        );
                        let mv = next_up(
                            next_up(av_l1 * slack)
                                + next_up(
                                    next_up(av_l2 * eval_err)
                                        + next_up(
                                            gamma(32)
                                                * next_up(
                                                    1.0 + uv.y.abs() + next_up(av_l2 * pos_scale),
                                                ),
                                        ),
                                ),
                        );
                        if !(mu.is_finite()
                            && mv.is_finite()
                            && uv.x - mu >= dom_min.x
                            && uv.x + mu <= dom_max.x
                            && uv.y - mv >= dom_min.y
                            && uv.y + mv <= dom_max.y
                            // Hull endpoints may lie on a face's natural boundary (e.g. a
                            // straight box edge running u in [0, L]), while every interior
                            // station stays strictly inside; any excursion past the natural
                            // boundary falls back so `point_on_plane_solve` extends the offset.
                            && uv.x + mu >= nat_min.x
                            && uv.x - mu <= nat_max.x
                            && uv.y + mv >= nat_min.y
                            && uv.y - mv <= nat_max.y)
                        {
                            return false;
                        }
                    }
                }
                SectionSymmetry::Rotational { center, axis } => {
                    let u0 = (p_mid - center) - axis * (p_mid - center).dot(axis);
                    let Some((r_edge, e0)) = u0.length_and_unit() else {
                        return false;
                    };
                    if !(r_edge.is_finite() && r_edge > EFF_ZERO) {
                        return false;
                    }
                    let e1 = axis.cross(e0);
                    let v0 = (rail_mid - center) - axis * (rail_mid - center).dot(axis);
                    let h_rail = (rail_mid - center).dot(axis);
                    let c_rail = center + axis * h_rail;
                    let lam = v0.dot(e0) / r_edge;
                    let mu_rot = v0.dot(e1) / r_edge;
                    let scale_ratio = next_up(v0.length() / r_edge);
                    // Bounds `|r_true(p) - T_aff(p)|` from the circle's enclosed radial error.
                    let radial_slack = next_up(scale_ratio * next_up(EFF_ZERO * (1.0 + r_edge)));
                    if !(lam.is_finite()
                        && mu_rot.is_finite()
                        && scale_ratio.is_finite()
                        && radial_slack.is_finite())
                    {
                        return false;
                    }
                    for &(h_pt, slack) in &hull {
                        if !(h_pt.x.is_finite()
                            && h_pt.y.is_finite()
                            && h_pt.z.is_finite()
                            && slack.is_finite()
                            && slack >= 0.0)
                        {
                            return false;
                        }
                        let up = (h_pt - center) - axis * (h_pt - center).dot(axis);
                        let q = c_rail + up * lam + axis.cross(up) * mu_rot;
                        let w = q - eval_p;
                        let uv = Point2::new(uv_mid.x + w.dot(au), uv_mid.y + w.dot(av));
                        if !(uv.x.is_finite() && uv.y.is_finite()) {
                            return false;
                        }
                        // `|delta_i|_2 <= sqrt(3) * slack < 1.75 * slack`, mapped by linear part
                        // with operator norm `<= scale_ratio`.
                        let pos_slack = next_up(
                            next_up(next_up(1.75 * scale_ratio) * slack)
                                + next_up(radial_slack + eval_err),
                        );
                        let pos_scale = next_up(
                            1.0 + h_pt
                                .length()
                                .max(center.length())
                                .max(q.length())
                                .max(w.length()),
                        );
                        let mu = next_up(
                            next_up(au_l2 * pos_slack)
                                + next_up(
                                    gamma(48)
                                        * next_up(
                                            1.0 + uv.x.abs()
                                                + next_up(
                                                    au_l2
                                                        * next_up(pos_scale * (1.0 + scale_ratio)),
                                                ),
                                        ),
                                ),
                        );
                        let mv = next_up(
                            next_up(av_l2 * pos_slack)
                                + next_up(
                                    gamma(48)
                                        * next_up(
                                            1.0 + uv.y.abs()
                                                + next_up(
                                                    av_l2
                                                        * next_up(pos_scale * (1.0 + scale_ratio)),
                                                ),
                                        ),
                                ),
                        );
                        if !(mu.is_finite()
                            && mv.is_finite()
                            && uv.x - mu >= dom_min.x
                            && uv.x + mu <= dom_max.x
                            && uv.y - mv >= dom_min.y
                            && uv.y + mv <= dom_max.y
                            // Hull endpoints may lie on a face's natural boundary (e.g. a
                            // straight box edge running u in [0, L]), while every interior
                            // station stays strictly inside; any excursion past the natural
                            // boundary falls back so `point_on_plane_solve` extends the offset.
                            && uv.x + mu >= nat_min.x
                            && uv.x - mu <= nat_max.x
                            && uv.y + mv >= nat_min.y
                            && uv.y - mv <= nat_max.y)
                        {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }
}

/// `SmFilletSolver::BallIsRegular`: whether this solver's rolling ball is regular along
/// its edge (judged at the middles of 32 equal steps of the edge's parameter, each
/// margin then minimized about its least section by golden section, unless the section
/// moves rigidly along the edge, #21435), and where it is not, the station that fails
/// with the radius that works (`works`): for a constant ball its largest regular radius
/// by bisection, least along the edge; for a law the radius where it first stops being
/// regular. A [`BallCheck::Regular`] station where none fails.
///
/// Not the fork's (#3459): a constant ball is also judged where the wedge between its faces
/// dips along the edge ([`dip_pass`]), where it may fold over a stretch narrower than the
/// stations' spacing.
///
/// Between planes and cylinders the answer can follow from their radii
/// ([`regular_in_closed_form`]): the sections are then only solved, not judged or searched
/// between.
///
/// `target` holds the solver's edge use.
///
/// # Errors
///
/// Those of the section solves and the evaluations; `SM_ERR_NULL_POINTER` for an edge
/// without a curve.
pub fn ball_is_regular(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
) -> Result<BallStation> {
    ball_is_regular_keeping(k, target, solver, &mut StationSections::default())
}

/// [`ball_is_regular`], the sections it finds at its stations kept in `kept` for the check that
/// asks for the same ones next ([`super::band_cuts::band_sections`]).
///
/// # Errors
/// As [`ball_is_regular`].
pub(crate) fn ball_is_regular_keeping(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    kept: &mut StationSections,
) -> Result<BallStation> {
    let seeds = Seeds::default();
    if let Some(station) = wider_than_its_bore(k, target, solver)? {
        return Ok(station);
    }
    let known = regular_in_closed_form(k, solver)?;
    let first = ball_is_regular_scan(k, target, solver, &seeds, known, kept)?;
    let (rolls, on_edge) = rolls_a_ball(solver);
    let edge = edge_of(target, solver)?;
    // (one section all along has no dip)
    let alike =
        edge.is_some_and(|(curve, _, closed)| closed && turns_between_cones(solver, &curve));
    if known
        || alike
        || !rolls
        || on_edge
        || first.law
        || !matches!(
            first.check,
            BallCheck::Regular | BallCheck::NotEnclosed | BallCheck::Regressive
        )
    {
        return Ok(first);
    }
    dip_pass(k, target, solver, first, &seeds)
}

/// The most copies of the target made for one [`balls_ahead`]: solvers past it share one. A
/// constant, so that the copies do not depend on the machine.
const MOST_SHARES: usize = 8;

/// The most edges of the target a copy may have for each solver judged on it: copying an edge
/// with its faces takes some 6 to 20 us, judging a solver some 2 ms.
const EDGES_A_SOLVER: usize = 100;

/// What [`balls_ahead`] found for a solver: [`ball_is_regular_keeping`]'s answer, and the
/// sections it kept.
pub(crate) type BallAhead = Beside<Result<(BallStation, StationSections)>>;

/// Whether [`ball_is_regular`] reads nothing of the target for this solver but its edge, and
/// takes longer than a copy of the target may: a constant ball on its own two faces, not both
/// planes.
fn judged_apart(solver: &SolverObject) -> Result<bool> {
    let base = solver.base();
    if !matches!(solver, SolverObject::ConstantRadius(_))
        || base.rolled_faces.iter().any(Option::is_some)
        || base.rolled_edges.iter().any(Option::is_some)
    {
        return Ok(false);
    }
    let (Some(s0), Some(s1)) = (base.surface(0)?, base.surface(1)?) else {
        return Ok(false);
    };
    let flat = |s: &Surface| matches!(s.kind(), SurfaceKind::Plane(_));
    Ok(!(flat(s0.surface.base_surface()) && flat(s1.surface.base_surface())))
}

/// [`ball_is_regular_keeping`] of those of `solvers` it judges from the solver and its edge alone
/// ([`judged_apart`]), beside each other, each solver worked on in place as its own call would
/// (a solve may extend its offsets), on copies of the target. The caller takes each answer in
/// its turn. Empty where nothing is worked out beside.
pub(crate) fn balls_ahead<'s>(
    k: &Kernel,
    target: &Brep,
    solvers: impl Iterator<Item = (usize, &'s mut SolverObject)>,
) -> Vec<(usize, BallAhead)> {
    if works_alone(k) {
        return Vec::new();
    }
    let apart: Vec<_> = solvers
        .filter(|(_, solver)| {
            judged_apart(solver).unwrap_or(false)
                && !matches!(wider_than_its_bore(k, target, solver), Ok(Some(_)))
        })
        .collect();
    if apart.len() < 2 {
        return Vec::new();
    }
    let count = apart.len().min(MOST_SHARES);
    // (a few blends on a large part: the copies would take longer than the judging)
    if target.edges().len() > EDGES_A_SOLVER * (apart.len() / count) {
        return Vec::new();
    }
    let mut dealt: Vec<Vec<(usize, &mut SolverObject)>> = Vec::new();
    dealt.resize_with(count, Vec::new);
    for (at, item) in apart.into_iter().enumerate() {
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
        let mut judged = Vec::new();
        if let Some(Ok(mut share)) = shares.get(i).map(Mutex::lock) {
            let (copy, solvers) = &mut *share;
            for (index, solver) in solvers.iter_mut() {
                let answer = count_apart(wk, |wk| {
                    let mut kept = StationSections::default();
                    ball_is_regular_keeping(wk, copy, solver, &mut kept)
                        .map(|station| (station, kept))
                });
                judged.push((*index, answer));
            }
        }
        judged
    });
    made.into_iter()
        .flatten()
        .flat_map(Beside::uncounted)
        .collect()
}

/// What a section of [`StationSections`] was solved from: the solver's edge use and the keys of
/// its two offset surfaces, the edge's `t` and the ball's radius, as bits.
type StationKey = (Option<EdgeuseId>, [Option<u64>; 2], u64, u64);

/// The sections of constant balls at their own radius, solved from the edge's point at the
/// middles of the [`STEPS`] steps of each solver's edge, for the length of one check of the
/// session's blends.
#[derive(Debug, Default)]
pub(crate) struct StationSections(BTreeMap<StationKey, TsectPnt>);

impl StationSections {
    fn key(solver: &SolverObject, t: f64, own: f64) -> Result<StationKey> {
        let base = solver.base();
        let surfaces = [
            base.surface(0)?.map(|s| s.key),
            base.surface(1)?.map(|s| s.key),
        ];
        Ok((base.edgeuse(0)?, surfaces, t.to_bits(), own.to_bits()))
    }

    /// Keeps `section`, the constant ball's at the edge's `t`; another solver's is not kept.
    fn keep(&mut self, solver: &SolverObject, t: f64, section: &TsectPnt) -> Result<()> {
        if let Some([own, _]) = constant_radii(solver) {
            self.0.insert(Self::key(solver, t, own)?, section.clone());
        }
        Ok(())
    }

    /// The sections of `other` kept here too.
    pub(crate) fn add(&mut self, other: Self) {
        self.0.extend(other.0);
    }

    /// The section kept for the ball of radius `own` at the edge's `t`.
    ///
    /// # Errors
    /// Those of the solver's surfaces and edge use.
    pub(crate) fn find(&self, solver: &SolverObject, t: f64, own: f64) -> Result<Option<TsectPnt>> {
        if self.0.is_empty() {
            return Ok(None);
        }
        Ok(self.0.get(&Self::key(solver, t, own)?).cloned())
    }
}

/// A face as [`ball_regular_between`] reads it.
#[derive(Debug, Clone, Copy)]
enum Wall {
    /// A plane, by its unit normal.
    Plane { normal: Vec3 },
    /// A cylinder, by a point of its axis, the axis' unit direction and its radius; `outside`:
    /// the ball rolls on its outer side.
    Cylinder {
        at: Point3,
        axis: Vec3,
        radius: f64,
        outside: bool,
    },
}

impl Wall {
    /// The base surface of an offset towards the ball along its normal times `orientation`;
    /// `None` for any other surface than a plane or a cylinder.
    ///
    /// # Errors
    /// Those of the evaluations.
    fn of(k: &Kernel, surface: &Surface, orientation: f64) -> Result<Option<Self>> {
        if !face_box_holds_surface(surface) {
            return Ok(None);
        }
        match surface.kind() {
            SurfaceKind::Plane(plane) => Ok(plane
                .evaluate_normal()
                .unitize()
                .ok()
                .map(|normal| Self::Plane { normal })),
            SurfaceKind::Cone(cone) if cone.is_cylinder() => {
                let frame = cone.canonical().origin;
                let Ok(axis) = frame.z_axis().unitize() else {
                    return Ok(None);
                };
                let domain = surface.natural_uv_domain_with_nurb(k)?;
                let (lo, hi) = (domain.min(), domain.max());
                let uv = Point2::new(0.5 * (lo.x + hi.x), 0.5 * (lo.y + hi.y));
                if !(uv.x.is_finite() && uv.y.is_finite()) {
                    return Ok(None);
                }
                let from = surface.evaluate_point(k, uv)? - frame.origin();
                let out = from - axis * from.dot(axis);
                let toward = surface.evaluate_normal(k, uv, Side::Left, Side::Left)? * orientation;
                let radius = out.length();
                Ok((radius > EFF_ZERO).then_some(Self::Cylinder {
                    at: frame.origin(),
                    axis,
                    radius,
                    outside: toward.dot(out) > 0.0,
                }))
            }
            _ => Ok(None),
        }
    }
}

/// How far above 0 the bound on a section's progress must stay for [`ball_regular_between`]:
/// far more than the rounding of a judged section.
const PROGRESS_SPARE: f64 = 1.0e-3;

/// Whether every section of a ball of radius `r`, and of any smaller one, rolling on the two
/// walls is regular, by a bound on the two checks of [`judge_ball_at`] that holds at every
/// position of the ball:
///
/// - each face encloses the ball: a plane, and a cylinder the ball rolls outside, always; a
///   cylinder it rolls inside where `r` is less than its radius `R`.
/// - every point of the section is progressive. On the path of the centre `c`, run at unit speed
///   with curvature vector `q`, a point `c + r u` of the section progresses by `1 - r u.q`. `u`
///   lies between the contacts' directions `-n1` and `-n2` (`n` a face's unit normal towards the
///   centre): `u = -(a n1 + b n2)`, `a, b >= 0`, and `a + b <= 1 / cos(f / 2)`, `f` the angle
///   between `n1` and `n2`. The path lies on both faces' offsets, so `q.n` is the offset's
///   curvature along it: 0 on a plane, 0 to `1 / (R - r)` inside a cylinder, and
///   `-1 / (R + r)` to 0 outside. So `r u.q <= m / cos(f / 2)`, `m` the larger `r / (R + r)` of
///   the cylinders rolled outside, 0 with none.
///
/// The angle `f` is bounded wherever the ball may lie. Against a plane the cylinder's normal is
/// square to its axis `d`, so `|n1.n2| <= |n1 x d|`. Of two cylinders rolled outside, `w` the
/// common perpendicular of the axes and `s` their distance, the part of `n1.n2` along `w` is
/// `h (h - s) / ((R1 + r)(R2 + r)) >= -s^2 / (4 R1 R2)`, the rest at most `|d1.d2|`.
/// `false` proves nothing.
fn ball_regular_between(walls: [Wall; 2], r: f64) -> bool {
    let mut most = 0.0;
    for wall in walls {
        if let Wall::Cylinder {
            radius, outside, ..
        } = wall
        {
            if outside {
                most = smos_max(most, r / (radius + r));
            } else if !(r < radius * (1.0 - 1.0e-6)) {
                return false;
            }
        }
    }
    if !(most > 0.0) {
        return r > 0.0;
    }
    let least_cos = match walls {
        [Wall::Plane { normal }, Wall::Cylinder { axis, .. }]
        | [Wall::Cylinder { axis, .. }, Wall::Plane { normal }] => -normal.cross(axis).length(),
        [Wall::Cylinder {
            at: p,
            axis: d1,
            radius: r1,
            outside: true,
        }, Wall::Cylinder {
            at: q,
            axis: d2,
            radius: r2,
            outside: true,
        }] => {
            // (near parallel axes have no common perpendicular to measure along)
            let Some((sine, w)) = d1.cross(d2).length_and_unit() else {
                return false;
            };
            if !(sine > 1.0e-3) {
                return false;
            }
            let apart = (q - p).dot(w);
            -apart * apart / (4.0 * r1 * r2) - d1.dot(d2).abs()
        }
        _ => return false,
    };
    let half = 0.5 * (1.0 + least_cos);
    half > 0.0 && 1.0 - most / half.sqrt() > PROGRESS_SPARE
}

/// [`ball_regular_between`] for the solver's constant ball and its two faces; `false` where it
/// rolls none, a rail is rolled onto another face or an edge, or a face is no plane or cylinder.
/// What it proves holds between the stations of [`ball_is_regular`] as at them, and for the
/// smaller balls its [`dip_pass`] tries.
///
/// # Errors
/// Those of the solver's surfaces and the evaluations.
fn regular_in_closed_form(k: &Kernel, solver: &SolverObject) -> Result<bool> {
    let (rolls, on_edge) = rolls_a_ball(solver);
    let Some([r, _]) = constant_radii(solver).filter(|_| rolls && !on_edge) else {
        return Ok(false);
    };
    let base = solver.base();
    if base.rolled_faces.iter().any(Option::is_some)
        || base.rolled_edges.iter().any(Option::is_some)
    {
        return Ok(false);
    }
    let (Some(s0), Some(s1)) = (base.surface(0)?, base.surface(1)?) else {
        return Ok(false);
    };
    let [o0, o1] = base.orientations;
    let (Some(a), Some(b)) = (
        Wall::of(k, s0.surface.base_surface(), o0)?,
        Wall::of(k, s1.surface.base_surface(), o1)?,
    ) else {
        return Ok(false);
    };
    Ok(ball_regular_between([a, b], r))
}

/// The answer of [`ball_is_regular`] for a constant ball wider than the cylinder it rolls inside,
/// from the radii alone: refused, the cylinder's radius `R` the limit. `None` where that is not
/// the case or not proved.
///
/// A ball of radius `r > R` is not enclosed by the cylinder at any position. One of `r < R` is
/// regular against a plane ([`ball_regular_between`]). Against a cone about the cylinder's axis
/// that it rolls inside too, on an edge about that axis, its centre turns at `R - r > 0`
/// from the axis; both contacts lie further out than the centre, so every point of the section
/// between them does too: each moves on along the path, and the cone's radius of curvature at
/// its contact, the way along the normal to the axis, is more than `r`. So every size below `R` is
/// regular and the limit is `R`, given with the slack the bisection's has.
///
/// # Errors
/// Those of the solver's surfaces and the evaluations.
fn wider_than_its_bore(
    k: &Kernel,
    target: &Brep,
    solver: &SolverObject,
) -> Result<Option<BallStation>> {
    let (rolls, on_edge) = rolls_a_ball(solver);
    let Some([r, _]) = constant_radii(solver).filter(|_| rolls && !on_edge) else {
        return Ok(None);
    };
    let base = solver.base();
    if base.rolled_faces.iter().any(Option::is_some)
        || base.rolled_edges.iter().any(Option::is_some)
    {
        return Ok(None);
    }
    let (Some(s0), Some(s1)) = (base.surface(0)?, base.surface(1)?) else {
        return Ok(None);
    };
    let [o0, o1] = base.orientations;
    let sides = [
        (s0.surface.base_surface(), o0),
        (s1.surface.base_surface(), o1),
    ];
    let walls = [
        Wall::of(k, sides[0].0, sides[0].1)?,
        Wall::of(k, sides[1].0, sides[1].1)?,
    ];
    let (bore, other, beside) = match walls {
        [Some(Wall::Cylinder {
            radius,
            outside: false,
            ..
        }), other] => (radius, other, sides[1]),
        [other, Some(Wall::Cylinder {
            radius,
            outside: false,
            ..
        })] => (radius, other, sides[0]),
        _ => return Ok(None),
    };
    if !(r > bore * (1.0 + 1.0e-6)) {
        return Ok(None);
    }
    match other {
        Some(Wall::Plane { .. }) => {}
        None => {
            let SurfaceKind::Cone(cone) = beside.0.kind() else {
                return Ok(None);
            };
            let Some((curve, _, _)) = edge_of(target, solver)? else {
                return Ok(None);
            };
            if cone.is_cylinder() || !section_moves_rigidly(solver, &curve)? {
                return Ok(None);
            }
            // the ball on the cone's inner side: its normal towards the ball leans to the axis
            let frame = cone.canonical().origin;
            let Ok(axis) = frame.z_axis().unitize() else {
                return Ok(None);
            };
            let domain = beside.0.natural_uv_domain_with_nurb(k)?;
            let (lo, hi) = (domain.min(), domain.max());
            let uv = Point2::new(0.5 * (lo.x + hi.x), 0.5 * (lo.y + hi.y));
            if !(uv.x.is_finite() && uv.y.is_finite()) {
                return Ok(None);
            }
            let from = beside.0.evaluate_point(k, uv)? - frame.origin();
            let out = from - axis * from.dot(axis);
            let toward = beside.0.evaluate_normal(k, uv, Side::Left, Side::Left)? * beside.1;
            if !(toward.dot(out) < 0.0) {
                return Ok(None);
            }
        }
        Some(Wall::Cylinder { .. }) => return Ok(None),
    }
    Ok(Some(BallStation {
        check: BallCheck::NotEnclosed,
        radius: r,
        enclosed: 1.0 - r / bore,
        works: bore * (1.0 - LIMIT_SLACK),
        fits: bore,
        ..BallStation::default()
    }))
}

/// The solver's edge (its first edge use's): its evaluation curve, interval and whether it is
/// closed; `None` without both offset surfaces or an edge use.
///
/// # Errors
///
/// `SM_ERR_NULL_POINTER` for an edge use without an edge or an edge without a curve.
fn edge_of(target: &Brep, solver: &SolverObject) -> Result<Option<(Curve, Extent1d, bool)>> {
    let base = solver.base();
    if base.surface(0)?.is_none() || base.surface(1)?.is_none() {
        return Ok(None);
    }
    let Some(edgeuse) = base.edgeuse(0)? else {
        return Ok(None);
    };
    let edge_id = eu::edge(target, edgeuse)?.ok_or_else(|| {
        SolidError::blend_at(
            OP,
            BlendFailure::EdgeUseWithoutEdge,
            EntityRef::Edgeuse(edgeuse),
        )
    })?;
    let curve = edge::evaluation_curve(target, edge_id)?
        .ok_or_else(|| {
            SolidError::blend_at(OP, BlendFailure::EdgeWithoutCurve, EntityRef::Edge(edge_id))
        })?
        .clone();
    let ivl = edge::interval(target, edge_id)?;
    let closed = edge::is_closed(target, edge_id)?;
    Ok(Some((curve, ivl, closed)))
}

/// [`ball_is_regular`]'s scan along the edge: the fork's `BallIsRegular`. `known`: the ball is
/// regular by [`regular_in_closed_form`]. The sections found at the stations go into `kept`.
fn ball_is_regular_scan(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    seeds: &Seeds,
    known: bool,
    kept: &mut StationSections,
) -> Result<BallStation> {
    let mut first = BallStation {
        check: BallCheck::Regular,
        ..BallStation::default()
    };
    let Some((curve, ivl, closed)) = edge_of(target, solver)? else {
        return Ok(first);
    };
    // a solver that rolls no ball (unequal offsets) has only its offsets judged (check 1)
    let (rolls, _) = rolls_a_ball(solver);
    // Exact translational or rotational symmetry: every station along the edge has the same
    // principal curvatures and progressiveness up to a rigid isometry, so one regular midpoint
    // station whose transformed rail contacts are certified over the entire edge interval via
    // `contains_curve_enclosure` (convex-hull enclosure, zero sampling) to stay inside both
    // natural UV domains establishes regularity along the whole edge without 32 samples + 84
    // golden-section solves. If full-interval containment cannot be established (including any
    // edge whose rails leave a face's natural domain into an offset extension), we fall through
    // to the full solver loop below.
    if let Some(sym) = section_symmetry(solver, &curve, &ivl)? {
        let t_mid = ivl.evaluate(0.5);
        let mut mid_near = Near::default();
        let (regular, station) =
            regular_at(k, target, solver, &curve, t_mid, 0.0, &mut mid_near, seeds)?;
        if regular && station.check == BallCheck::Regular {
            if let Some(pnt_mid) = mid_near.0.as_ref() {
                let p_mid = curve.evaluate_point(k, t_mid)?;
                let uvs_mid = [
                    pnt_mid.uv_pos(SrfIndex::First),
                    pnt_mid.uv_pos(SrfIndex::Second),
                ];
                let rails_mid = {
                    let b = solver.base();
                    let s0 = b.surface(0)?.ok_or_else(offset_surface_missing)?;
                    let s1 = b.surface(1)?.ok_or_else(offset_surface_missing)?;
                    [
                        s0.surface.base_surface().evaluate_point(k, uvs_mid[0])?,
                        s1.surface.base_surface().evaluate_point(k, uvs_mid[1])?,
                    ]
                };
                if let Some(domains) =
                    SymmetryDomains::try_new(k, solver, sym, p_mid, uvs_mid, rails_mid)?
                {
                    if domains.contains_curve_enclosure(sym, &curve, &ivl, p_mid, rails_mid) {
                        return Ok(first);
                    }
                }
            }
        }
    }
    let station_t = |j: usize| ivl.evaluate((j as f64 + 0.5) / STEPS as f64);
    if known {
        // the sections are solved all the same: the cut check asks for them, and a solve past a
        // face's domain extends the solver's offset there, as the trace then finds it
        let mut near: Option<TsectPnt> = None;
        for t in (0..STEPS).map(station_t) {
            if let Some(section) = ball_section_solved(
                k,
                target,
                solver,
                &curve,
                t,
                near.as_ref(),
                SeamDomain::Wrapped,
                true,
                Some(seeds),
            )? {
                kept.keep(solver, t, &section)?;
                near = Some(section);
            }
        }
        return Ok(first);
    }
    let mut sections: Vec<Near> = vec![Near::default(); STEPS];

    // a constant ball's largest regular radius at the section t (judged `at` at the ball's
    // own radius)
    let limit_at = |solver: &mut SolverObject,
                    target: &mut Brep,
                    t: f64,
                    at: &BallStation,
                    near: &mut Near|
     -> Result<f64> {
        let radius = at.radius;
        if at.check == BallCheck::Regular || at.check == BallCheck::Unjudged {
            return Ok(radius);
        }
        let (mut lo, mut hi) = (0.0, radius);
        let mut s_lo = BallStation::default();
        let mut tr = 0.5 * radius;
        while tr > 1.0e-6 * radius {
            let (ok, st) = regular_at(k, target, solver, &curve, t, tr, near, seeds)?;
            if ok {
                lo = tr;
                s_lo = st;
                break;
            }
            hi = tr;
            tr *= 0.5;
        }
        let mut i = 0;
        while i < BISECTIONS && lo > 0.0 {
            let mid = 0.5 * (lo + hi);
            let (ok, st) = regular_at(k, target, solver, &curve, t, mid, near, seeds)?;
            if ok {
                lo = mid;
                s_lo = st;
            } else {
                hi = mid;
            }
            i += 1;
        }
        if at.check == BallCheck::NotEnclosed && lo > 0.0 && s_lo.fits < BIG_DOUBLE {
            lo = s_lo.fits;
        }
        Ok(lo)
    };
    let mut worst_t = 0.0;
    let mut worst_near = Near::default();
    // the section of the ball of the least limit found last (at a section skipped below, or the
    // bisected one), the guess for the next section's try at that radius
    let floor_near = RefCell::new(Near::default());
    // the least limit as bisected (before any slack is taken off it)
    let bisected = std::cell::Cell::new(0.0_f64);

    // the radius that works at a failing section t (judged `fail`), from a regular one at
    // `pass_t` below it (`pass`) for a law, the solves continuing from `near`
    let fail_at = |solver: &mut SolverObject,
                   target: &mut Brep,
                   first: &mut BallStation,
                   worst_t: &mut f64,
                   worst_near: &mut Near,
                   t: f64,
                   fail: &BallStation,
                   pass: bool,
                   pass_t: f64,
                   near: &Near|
     -> Result<()> {
        let mut near = near.clone();
        if fail.law {
            let mut onset = *fail;
            if pass {
                let (mut lo, mut hi) = (pass_t, t);
                for _ in 0..BISECTIONS {
                    let mid = 0.5 * (lo + hi);
                    let (ok, st) =
                        regular_at(k, target, solver, &curve, mid, 0.0, &mut near, seeds)?;
                    if ok {
                        lo = mid;
                    } else {
                        hi = mid;
                        onset = st;
                    }
                }
            }
            if first.check == BallCheck::Regular {
                *first = onset;
                first.works = onset.radius;
            }
            return Ok(());
        }
        if !rolls {
            // unequal offsets: the offset that folds must stay below the face's radius of
            // curvature
            if fail.check == BallCheck::NotEnclosed
                && (first.check == BallCheck::Regular || fail.fits < first.works)
            {
                *first = *fail;
                first.works = fail.fits;
            }
            return Ok(());
        }
        // the least limit so far, a constant ball's, bisected once: a section whose ball of that
        // radius is regular has a limit no less, which leaves the least as it is, and one whose
        // ball of that radius less the slack is regular is bisected within the slack only; its
        // own whole bisection (some 40 section solves) is not needed
        if first.check != BallCheck::Regular && first.works > 0.0 {
            let mut probe = floor_near.borrow().clone();
            let least = bisected.get();
            let floor = least * (1.0 - LIMIT_SLACK);
            // the ball of the least itself regular here: this section's limit is no less
            if least > 0.0 && regular_at(k, target, solver, &curve, t, least, &mut probe, seeds)?.0
            {
                *floor_near.borrow_mut() = probe;
                return Ok(());
            }
            let mut probe = floor_near.borrow().clone();
            if floor > 0.0 && regular_at(k, target, solver, &curve, t, floor, &mut probe, seeds)?.0
            {
                // this section's limit lies at or above `floor`: bisected between `floor` and
                // the least, to the bisection's own resolution, it lowers the least only by
                // that slack at most (a few solves, not some 40)
                *floor_near.borrow_mut() = probe.clone();
                let (mut lo, mut hi) = (floor, bisected.get());
                let mut i = 0;
                while i < BISECTIONS && hi - lo > lo * RESOLUTION {
                    let mid = 0.5 * (lo + hi);
                    if regular_at(k, target, solver, &curve, t, mid, &mut probe, seeds)?.0 {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                    i += 1;
                }
                if lo < first.works {
                    first.works = lo;
                }
                return Ok(());
            }
        }
        let lo = limit_at(solver, target, t, fail, &mut near)?;
        if first.check == BallCheck::Regular || lo < first.works {
            *first = *fail;
            first.works = lo;
            *worst_t = t;
            *floor_near.borrow_mut() = near.clone();
            bisected.set(lo);
            *worst_near = near;
        }
        Ok(())
    };

    let refine = |solver: &mut SolverObject,
                  target: &mut Brep,
                  first: &mut BallStation,
                  worst_t: f64,
                  worst_near: &Near|
     -> Result<()> {
        // a constant ball: its limit's least along the edge, about the failing section
        if !rolls || first.law || !(first.works > 0.0) {
            return Ok(());
        }
        let length = ivl.length();
        let wrap = |t: f64| -> f64 {
            if !closed {
                return smos_max(ivl.min(), smos_min(ivl.max(), t));
            }
            let mut d = (t - ivl.min()) % length;
            if d < 0.0 {
                d += length;
            }
            ivl.min() + d
        };
        let limit = |solver: &mut SolverObject, target: &mut Brep, t: f64| -> Result<f64> {
            let mut at = worst_near.clone();
            let (_, station) = regular_at(k, target, solver, &curve, wrap(t), 0.0, &mut at, seeds)?;
            limit_at(solver, target, wrap(t), &station, &mut at)
        };
        // a cheap test first: where the ball of the least limit (less the slack) is regular at
        // sections spread over the stretch between the failing section's neighbours, the
        // limit's least there is the least found, to the slack, and the search is not needed (a
        // face as tight as the ball along the whole stretch, such as a narrow round: some
        // 6,000 section solves per solver otherwise), and the size named is that radius, shown
        // regular at every section tried. Anything else is searched as before.
        let floor = smos_min(first.works, bisected.get() * (1.0 - LIMIT_SLACK));
        let spacing = length / STEPS as f64;
        let mut at = worst_near.clone();
        let mut holds = floor > 0.0;
        for i in 1..=REFINE_PROBES {
            if !holds {
                break;
            }
            let t = worst_t - spacing + 2.0 * spacing * i as f64 / (REFINE_PROBES + 1) as f64;
            if !closed && (t < ivl.min() || t > ivl.max()) {
                continue;
            }
            if !regular_at(k, target, solver, &curve, wrap(t), floor, &mut at, seeds)?.0 {
                holds = false;
                break;
            }
        }
        if holds {
            // the radius every section tried is regular at: the bisected least's own section and
            // those skipped above hold at the least or above, the probes at `floor`
            first.works = floor;
            return Ok(());
        }
        let own = first.radius;
        let (mut da, mut db) = (worst_t, worst_t);
        for side in 0..2 {
            let mut step = length / (64.0 * STEPS as f64);
            for _ in 0..24 {
                let next = if side == 0 {
                    worst_t - step
                } else {
                    worst_t + step
                };
                let end = if side == 0 { &mut da } else { &mut db };
                if !closed && (next < ivl.min() || next > ivl.max()) {
                    *end = if side == 0 { ivl.min() } else { ivl.max() };
                    break;
                }
                *end = next;
                // the limit is below the ball's own radius where that ball is not regular: one
                // solve tells, the limit itself is not needed
                let mut at = worst_near.clone();
                let (regular, station) =
                    regular_at(k, target, solver, &curve, wrap(next), 0.0, &mut at, seeds)?;
                if regular && !(station.radius < own) {
                    break;
                }
                step *= 2.0;
            }
        }
        let golden = 0.5 * (f64::sqrt(5.0) - 1.0);
        let mut x1 = db - golden * (db - da);
        let mut x2 = da + golden * (db - da);
        let mut f1 = limit(solver, target, x1)?;
        let mut f2 = limit(solver, target, x2)?;
        for i in 0..2 * BISECTIONS {
            if i >= REFINE_SETTLED_STEPS
                && f1 > 0.0
                && f2 > 0.0
                && (f1 - f2).abs() <= MARGIN_SETTLED * smos_max(f1, f2)
            {
                break;
            }
            if f1 < f2 {
                db = x2;
                x2 = x1;
                f2 = f1;
                x1 = db - golden * (db - da);
                f1 = limit(solver, target, x1)?;
            } else {
                da = x1;
                x1 = x2;
                f1 = f2;
                x2 = da + golden * (db - da);
                f2 = limit(solver, target, x2)?;
            }
        }
        let least = smos_min(f1, f2);
        if least > 0.0 && least < first.works {
            first.works = least;
        }
        Ok(())
    };

    let alike = closed && turns_between_cones(solver, &curve);
    let mut ts: Vec<f64> = Vec::with_capacity(STEPS);
    let mut margins: [Vec<f64>; 2] = [Vec::with_capacity(STEPS), Vec::with_capacity(STEPS)];
    let mut passed = false;
    let mut passed_t = 0.0;
    let mut near = Near::default();
    for (j, section) in sections.iter_mut().enumerate() {
        // (one place answers for all: the middle one, the seams being at the edge's ends)
        if alike && j != STEPS / 2 {
            continue;
        }
        let t = station_t(j);
        let (regular, station) = regular_at(k, target, solver, &curve, t, 0.0, &mut near, seeds)?;
        if let Near(Some(found), true) = &near {
            kept.keep(solver, t, found)?;
        }
        *section = near.clone(); // this step's section, or the last one found before it
        ts.push(t);
        margins[0].push(station.enclosed);
        margins[1].push(station.progress);
        if regular {
            passed = true;
            passed_t = t;
            continue;
        }
        fail_at(
            solver,
            target,
            &mut first,
            &mut worst_t,
            &mut worst_near,
            t,
            &station,
            passed,
            passed_t,
            &near,
        )?;
        if station.law {
            return Ok(first); // a law: the first failing section along the edge
        }
    }
    if first.check != BallCheck::Regular {
        refine(solver, target, &mut first, worst_t, &worst_near)?;
        return Ok(first);
    }

    // (#16768) no station judged (no section of the ball found, a pole, a singular face jet,
    // or contacts that meet at every one) proves nothing by itself: such an edge goes on to
    // be built, as before. It is refused only where the faces prove in closed form why no
    // ball rolls: one face is as wide as the ball by its definition (an analytic cylinder,
    // sphere or torus of the ball's radius, a surface of revolution that is one, or a round
    // of one ball of that radius), so its
    // offset, the surface the ball's centre rolls on, collapses over the whole face. Any other
    // face is not judged so
    if rolls && !ts.is_empty() && margins[0].iter().all(|&m| m >= BIG_DOUBLE) {
        let (_, on_edge) = rolls_a_ball(solver);
        if !on_edge {
            let radius = ball_law(k, solver, &TsectPnt::new())?.r[0];
            if radius > EFF_ZERO
                && crate::blend::fillet_exact::ball_as_wide_as_a_face_along_the_edge(
                    ops_of(solver),
                    k,
                    target,
                    radius,
                )?
            {
                // no radius is named: sections found at radii a hair under it are the offset's
                // collapsed loop, not a ball that rolls along the edge
                // a section found at some station (the last one found is kept in `near`)
                // that was not judged, or none found at all
                let check = if near.0.is_some() {
                    BallCheck::CollapsedUnjudged
                } else {
                    BallCheck::Collapsed
                };
                return Ok(BallStation {
                    check,
                    radius,
                    fits: radius,
                    ..BallStation::default()
                });
            }
            // The same proof for a ball wider than a face: an analytic cylinder, sphere or
            // torus of a radius less than the ball's with the ball on its inner side curves
            // toward the ball more than the ball does at every point, so no ball of that
            // radius touches it without cutting into it, and none rolls along the edge (the
            // stations found none). A radius below the face's fits it.
            if radius > EFF_ZERO {
                if let Some(width) =
                    crate::blend::fillet_exact::ball_wider_than_a_face_along_the_edge(
                        ops_of(solver),
                        k,
                        target,
                        radius,
                    )?
                {
                    return Ok(BallStation {
                        check: BallCheck::NotEnclosed,
                        radius,
                        works: width,
                        fits: width,
                        ..BallStation::default()
                    });
                }
            }
        }
    }

    // every section regular: each margin's least between the sections about its least one,
    // unless every section is the same one moved along the edge
    if alike || section_moves_rigidly(solver, &curve)? {
        return Ok(first);
    }
    for (m, marg) in margins.iter().enumerate() {
        let mut least_idx = 0;
        for j in 1..ts.len() {
            if marg.get(j) < marg.get(least_idx) {
                least_idx = j;
            }
        }
        let least_val = marg.get(least_idx).copied().unwrap_or(BIG_DOUBLE);
        if ts.is_empty() || !(least_val < BIG_DOUBLE) {
            continue;
        }
        let t_at = |j: usize| ts.get(j).copied().unwrap_or(0.0);
        let mut da = if least_idx > 0 {
            t_at(least_idx - 1)
        } else {
            ivl.min()
        };
        let mut db = if least_idx + 1 < ts.len() {
            t_at(least_idx + 1)
        } else {
            ivl.max()
        };
        let golden = 0.5 * (f64::sqrt(5.0) - 1.0);
        let mut near = sections.get(least_idx).cloned().unwrap_or_default();
        let mut margin =
            |solver: &mut SolverObject, target: &mut Brep, t: f64| -> Result<(f64, BallStation)> {
                let (regular, station) =
                    regular_at(k, target, solver, &curve, t, 0.0, &mut near, seeds)?;
                let mut v = if m == 0 {
                    station.enclosed
                } else {
                    station.progress
                };
                if !regular {
                    v = -BIG_DOUBLE; // failing: as low as it gets
                }
                Ok((v, station))
            };
        let mut x1 = db - golden * (db - da);
        let mut x2 = da + golden * (db - da);
        let (mut f1, mut s1) = margin(solver, target, x1)?;
        let (mut f2, mut s2) = margin(solver, target, x2)?;
        let mut i = 0;
        while i < BISECTIONS && f1 > -BIG_DOUBLE && f2 > -BIG_DOUBLE {
            // Not the fork's: after half the steps, two regular sections whose margins agree
            // to [`MARGIN_SETTLED`] have found the margin's least to its rounding; the steps
            // left would only move the section, some 40 solves per margin of every regular
            // solver. A dip to a failing section between them is narrower than the bracket
            // left, some 1e-4 of the spacing between sections (0.618^20 of two spacings).
            if 2 * i >= BISECTIONS
                && f1 > 0.0
                && f2 > 0.0
                && (f1 - f2).abs() <= MARGIN_SETTLED * smos_max(f1, f2)
            {
                break;
            }
            if f1 < f2 {
                db = x2;
                x2 = x1;
                f2 = f1;
                s2 = s1;
                x1 = db - golden * (db - da);
                (f1, s1) = margin(solver, target, x1)?;
            } else {
                da = x1;
                x1 = x2;
                f1 = f2;
                s1 = s2;
                x2 = da + golden * (db - da);
                (f2, s2) = margin(solver, target, x2)?;
            }
            i += 1;
        }
        let first_fails = f1 <= f2;
        let fail_t = if first_fails { x1 } else { x2 };
        let fail = if first_fails { s1 } else { s2 };
        if fail.check == BallCheck::Unjudged || fail.check == BallCheck::Regular {
            continue;
        }
        // a regular section below the failing one: the least section's, or the one before it
        let t_least = t_at(least_idx);
        let pass_t = if t_least < fail_t {
            t_least
        } else if least_idx > 0 {
            t_at(least_idx - 1)
        } else {
            ivl.min()
        };
        let pass = t_least < fail_t || least_idx > 0;
        let near_least = sections.get(least_idx).cloned().unwrap_or_default();
        fail_at(
            solver,
            target,
            &mut first,
            &mut worst_t,
            &mut worst_near,
            fail_t,
            &fail,
            pass,
            pass_t,
            &near_least,
        )?;
    }
    if first.check != BallCheck::Regular {
        refine(solver, target, &mut first, worst_t, &worst_near)?;
    }
    Ok(first)
}

/// The least depth in degrees of a wedge's dip below the nearer of its neighbouring peaks along
/// the edge for it to be judged (#3459): a shallower one varies as slowly as the scan's
/// stations resolve.
const DIP_DEPTH: f64 = 1.0;

/// The golden-section steps that locate a dip's least wedge, and those of its refine.
const DIP_STEPS: usize = 25;

/// The quick pass's radii, as factors on the ball's: each a step of the climb below the last
/// (0.8 = 1 / [`CLIMB`]).
const QUICK: [f64; 3] = [1.0, 0.8, 0.64];

/// The climb's step up, as a factor on the radius.
const CLIMB: f64 = 1.25;

/// The climb's steps up at most: from r/64 by [`CLIMB`] past r takes 19.
const CLIMB_STEPS: usize = 24;

/// The climb's halvings down from the ball's radius (r/2 ... r/64).
const HALVINGS: usize = 6;

/// The bisection steps between the last regular radius and the first that is not.
const DIP_BISECTIONS: usize = 24;

/// The unit normals of the faces at the edge's `t`, each toward the ball: its base surface's
/// normal at the foot [`ball_section_at`] starts from (the edge point's), by its offset's sign.
/// `None` for a rail rolled over an edge (no face normal there) or a drop that fails.
fn face_normals_at(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    edge_curve: &Curve,
    t: f64,
    seeds: &Seeds,
) -> Result<Option<[Vec3; 2]>> {
    let ops = ops_of(solver);
    if ops.solver().rolled_edges.iter().any(Option::is_some) {
        return Ok(None);
    }
    let orientations = ops.solver().orientations;
    let (bases, domains) = bases_and_domains(k, &mut *ops)?;
    // the point as the scan evaluates it: its feet at this station are kept
    let pv = edge_curve.evaluate(k, t, 1, true, false)?;
    let Some(&point) = pv.first() else {
        return Ok(None);
    };
    let Some(feet) = edge_feet(k, target, ops, &bases, &domains, point, None, Some(seeds))? else {
        return Ok(None);
    };
    let mut normals = [Vec3::UNDEF; 2];
    for (((base, uv), orientation), normal) in bases
        .iter()
        .zip(feet)
        .zip(orientations)
        .zip(normals.iter_mut())
    {
        *normal = base.evaluate_normal(k, uv, Side::Left, Side::Left)? * orientation;
    }
    Ok(Some(normals))
}

/// The wedge between the faces at the edge's `t`, in degrees: 180 less the angle between their
/// normals toward the ball. `None` where [`face_normals_at`] has none.
fn wedge_at(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    edge_curve: &Curve,
    t: f64,
    seeds: &Seeds,
) -> Result<Option<f64>> {
    let Some([n0, n1]) = face_normals_at(k, target, solver, edge_curve, t, seeds)? else {
        return Ok(None);
    };
    let cos = smos_max(-1.0, smos_min(1.0, n0.dot(n1)));
    Ok(Some(180.0 - det::acos(cos).to_degrees()))
}

/// A section of a constant ball tried at a station by the dip pass (#3459).
#[derive(Debug, Clone, Copy)]
struct DipTrial {
    /// Found, its centre in the station's plane (to the solver's tolerance), and judged
    /// [`BallCheck::Regular`].
    good: bool,
    /// Found in the station's plane and judged not regular: a fold (`Regressive`) or a face
    /// curving tighter than the ball (`NotEnclosed`).
    judged_not: Option<BallCheck>,
    /// The ball's centre, the first face's offset point.
    centre: Point3,
}

/// The constant ball's section at the edge's `t` at the trial `radius`, its offsets back at the
/// solver's own after; `near` the guess where the edge point's drops find none, then this
/// section when it is good.
#[allow(clippy::too_many_arguments)] // as `regular_at`
fn dip_trial(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    edge_curve: &Curve,
    t: f64,
    radius: f64,
    near: &mut Near,
    seeds: &Seeds,
) -> Result<DipTrial> {
    let mut trial = DipTrial {
        good: false,
        judged_not: None,
        centre: Point3::UNDEF,
    };
    let own = ball_law(k, solver, &TsectPnt::new())?.r[0];
    if !set_ball_radius(solver, radius)? {
        return Ok(trial);
    }
    let result = (|| -> Result<()> {
        let Some(pnt) = ball_section_solved(
            k,
            target,
            solver,
            edge_curve,
            t,
            near.0.as_ref(),
            SeamDomain::Wrapped,
            true,
            Some(seeds),
        )?
        else {
            return Ok(());
        };
        let pv = edge_curve.evaluate(k, t, 1, true, false)?;
        let (Some(&point), Some(&tangent)) = (pv.first(), pv.get(1)) else {
            return Ok(());
        };
        if !(tangent.length() > EFF_ZERO) {
            return Ok(());
        }
        let normal = tangent.unitize()?;
        let tol = solver.base().this_approx_tol_3d();
        let centre = ops_of(solver)
            .solver_mut()
            .surface_mut(0)?
            .ok_or_else(surfaces_checked)?
            .surface
            .surface
            .evaluate_point_extending(k, pnt.uv_pos(SrfIndex::First))?;
        if !((centre - point).dot(normal).abs() <= tol) {
            return Ok(()); // the plane moved: a ball elsewhere along the edge
        }
        let station = judge_ball_at(k, solver, &pnt)?;
        trial.centre = centre;
        match station.check {
            BallCheck::Regular => {
                trial.good = true;
                near.0 = Some(pnt);
            }
            BallCheck::Regressive | BallCheck::NotEnclosed => {
                trial.judged_not = Some(station.check);
            }
            _ => {}
        }
        Ok(())
    })();
    // the solver's own radius back, whatever the solve did
    let _ = set_ball_radius(solver, own);
    result?;
    Ok(trial)
}

/// The dip pass's limit at the edge's `t`, its wedge `wedge` (degrees), for the constant ball of
/// radius `r`: `None` where the ball is fine there or nothing is proved; else the largest radius
/// below `r` whose section is regular there, with the check that fails just above it.
///
/// A quick pass at r, 0.8 r and 0.64 r, each found in the station's plane, regular, and its
/// centre moving no more than `3 dr / sin(wedge / 2)` from the one before: fine. (In a straight
/// wedge the centre runs along the bisector, `dr / sin(wedge / 2)`; 3 is slack for the faces'
/// curvature.) Otherwise a
/// climb from below: the radius halved until a section is regular, then stepped up by
/// [`CLIMB`] (with the same centre test, which catches a solve onto another branch) to the first
/// that is not regular, then bisected. Inside the bisection a section is judged only by being
/// regular in its plane (the centre runs ever faster near the fold, so the step test would trip
/// there before the fold); one whose centre moves more than a whole step's limit has jumped to
/// another branch, and proves nothing. The limit stands only where the trial just above it was
/// judged: a fold, or a face curving tighter than the ball. No section found is never proof
/// (#16768).
#[allow(clippy::too_many_arguments)] // as `regular_at`
fn dip_limit(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    edge_curve: &Curve,
    t: f64,
    wedge: f64,
    r: f64,
    seeds: &Seeds,
) -> Result<Option<(f64, BallCheck)>> {
    let half = det::sin(0.5 * wedge.to_radians());
    if !(half > EFF_ZERO) {
        return Ok(None);
    }
    let step_limit = |from: f64, to: f64| 3.0 * (from - to).abs() / half;
    let mut near = Near::default();
    let mut fine = true;
    let mut last: Option<(Point3, f64)> = None;
    for factor in QUICK {
        let radius = r * factor;
        let trial = dip_trial(k, target, solver, edge_curve, t, radius, &mut near, seeds)?;
        let steady = last
            .is_none_or(|(centre, from)| centre.distance(trial.centre) <= step_limit(from, radius));
        if !trial.good || !steady {
            fine = false;
            break;
        }
        last = Some((trial.centre, radius));
    }
    if fine {
        return Ok(None);
    }
    let mut near = Near::default();
    let mut lo = 0.0;
    let mut centre = Point3::UNDEF;
    let mut radius = 0.5 * r;
    for _ in 0..HALVINGS {
        let trial = dip_trial(k, target, solver, edge_curve, t, radius, &mut near, seeds)?;
        if trial.good {
            lo = radius;
            centre = trial.centre;
            break;
        }
        radius *= 0.5;
    }
    if !(lo > 0.0) {
        return Ok(None);
    }
    let mut hi = None;
    for _ in 0..CLIMB_STEPS {
        let radius = smos_min(r, lo * CLIMB);
        let trial = dip_trial(k, target, solver, edge_curve, t, radius, &mut near, seeds)?;
        if trial.good && centre.distance(trial.centre) <= step_limit(lo, radius) {
            if radius >= r {
                return Ok(None); // regular up to the ball's radius
            }
            lo = radius;
            centre = trial.centre;
        } else {
            hi = Some((radius, trial.judged_not));
            break;
        }
    }
    let Some((mut hi, mut above)) = hi else {
        return Ok(None);
    };
    for _ in 0..DIP_BISECTIONS {
        let mid = 0.5 * (lo + hi);
        let trial = dip_trial(k, target, solver, edge_curve, t, mid, &mut near, seeds)?;
        if trial.good {
            if centre.distance(trial.centre) > step_limit(lo, lo * CLIMB) {
                return Ok(None); // another branch
            }
            lo = mid;
            centre = trial.centre;
        } else {
            hi = mid;
            above = trial.judged_not;
        }
    }
    Ok(above.filter(|_| lo < r).map(|check| (lo, check)))
}

/// The dip pass of [`ball_is_regular`] (#3459): where the wedge between the faces dips along the
/// edge (a cross hole's opening at its thin wall), the rolling ball can fold over a stretch
/// narrower than the scan's step, and past the radius where its two contacts' offsets touch no
/// section is found in the plane there at all, so the scan sees nothing. At each dip's least
/// wedge, located from the faces' normals on the edge alone, [`dip_limit`] judges the ball; the
/// least limit along the edge within a station of it is the radius that works.
///
/// `first` is the scan's result; it is returned unless a dip's limit is less than its `works`
/// (by more than a thousandth), or the scan passed.
fn dip_pass(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    first: BallStation,
    seeds: &Seeds,
) -> Result<BallStation> {
    let Some((curve, ivl, closed)) = edge_of(target, solver)? else {
        return Ok(first);
    };
    let r = ball_law(k, solver, &TsectPnt::new())?.r[0];
    if !(r > EFF_ZERO) {
        return Ok(first);
    }
    let n = STEPS;
    let t_at = |j: usize| ivl.evaluate((j as f64 + 0.5) / n as f64);
    let mut wedges = Vec::new();
    for j in 0..n {
        let Some(w) = wedge_at(k, target, solver, &curve, t_at(j), seeds)? else {
            return Ok(first);
        };
        wedges.push(w);
    }
    let step = ivl.length() / n as f64;
    let wrap = |t: f64| {
        if closed {
            let mut d = (t - ivl.min()) % ivl.length();
            if d < 0.0 {
                d += ivl.length();
            }
            ivl.min() + d
        } else {
            smos_max(ivl.min(), smos_min(ivl.max(), t))
        }
    };
    let mut result = first;
    for j in dips(&wedges, closed) {
        let (t_w, least) = golden_least(t_at(j) - step, t_at(j) + step, |t| {
            Ok(wedge_at(k, target, solver, &curve, wrap(t), seeds)?.unwrap_or(BIG_DOUBLE))
        })?;
        let t_w = wrap(t_w);
        let Some((works, check)) = dip_limit(k, target, solver, &curve, t_w, least, r, seeds)?
        else {
            continue;
        };
        let (lo, hi) = if closed {
            (t_w - step, t_w + step)
        } else {
            (
                smos_max(ivl.min(), t_w - step),
                smos_min(ivl.max(), t_w + step),
            )
        };
        let (_, near_least) = golden_least(lo, hi, |t| {
            let t = wrap(t);
            let Some(w) = wedge_at(k, target, solver, &curve, t, seeds)? else {
                return Ok(r);
            };
            Ok(dip_limit(k, target, solver, &curve, t, w, r, seeds)?.map_or(r, |(lo, _)| lo))
        })?;
        let works = smos_min(works, near_least);
        if result.check == BallCheck::Regular || works < result.works * (1.0 - 1.0e-3) {
            result = BallStation {
                check,
                radius: r,
                works,
                ..BallStation::default()
            };
        }
    }
    Ok(result)
}

/// The least of `f` over `[a, b]` by [`DIP_STEPS`] golden-section steps: where, and its value.
fn golden_least(a: f64, b: f64, mut f: impl FnMut(f64) -> Result<f64>) -> Result<(f64, f64)> {
    let golden = 0.5 * (f64::sqrt(5.0) - 1.0);
    let (mut da, mut db) = (a, b);
    let mut x1 = db - golden * (db - da);
    let mut x2 = da + golden * (db - da);
    let mut f1 = f(x1)?;
    let mut f2 = f(x2)?;
    for _ in 0..DIP_STEPS {
        if f1 < f2 {
            db = x2;
            x2 = x1;
            f2 = f1;
            x1 = db - golden * (db - da);
            f1 = f(x1)?;
        } else {
            da = x1;
            x1 = x2;
            f1 = f2;
            x2 = da + golden * (db - da);
            f2 = f(x2)?;
        }
    }
    Ok(if f1 < f2 { (x1, f1) } else { (x2, f2) })
}

/// The stations of a dip in `wedges` (the scan's stations' wedges along an edge, `closed` or
/// not): a local least (across the ends of a closed edge; an open edge's interior only; of two
/// equal stations the later) at least [`DIP_DEPTH`] below the nearer of the peaks either side.
fn dips(wedges: &[f64], closed: bool) -> Vec<usize> {
    let n = wedges.len();
    // the station after (`up`) or before `j`, across a closed edge's ends
    let next = |j: usize, up: bool| -> Option<usize> {
        if up {
            if j + 1 < n {
                Some(j + 1)
            } else {
                closed.then_some(0)
            }
        } else if j > 0 {
            Some(j - 1)
        } else if closed {
            n.checked_sub(1)
        } else {
            None
        }
    };
    let wedge = |j: Option<usize>| j.and_then(|j| wedges.get(j)).copied();
    // the peak reached climbing from `j` one way, within one lap
    let peak = |j: usize, up: bool| -> f64 {
        let (mut i, mut most) = (j, wedge(Some(j)).unwrap_or(BIG_DOUBLE));
        for _ in 0..n {
            match next(i, up).and_then(|k| wedge(Some(k)).map(|v| (k, v))) {
                Some((k, v)) if v >= most => (i, most) = (k, v),
                _ => break,
            }
        }
        most
    };
    (0..n)
        .filter(|&j| {
            let (Some(here), Some(before), Some(after)) =
                (wedge(Some(j)), wedge(next(j, false)), wedge(next(j, true)))
            else {
                return false;
            };
            here <= before
                && here < after
                && smos_min(peak(j, false), peak(j, true)) - here >= DIP_DEPTH
        })
        .collect()
}

/// Whether everything [`ball_is_regular`] reads at one section of the edge `curve` it reads at
/// every other: offsets that do not change along the edge, both rolling on cones or cylinders about
/// the axis of the circle `curve`. Turning about the axis takes each section to the next, past the
/// faces' own ends too: a cone is carried on along its axis, by every section alike. (A plane is
/// carried on towards the section asked, so beside one every section is.)
fn turns_between_cones(solver: &SolverObject, curve: &Curve) -> bool {
    let base = solver.base();
    let CurveKind::Ellipse(e) = curve.kind() else {
        return false;
    };
    let Ok(axis) = e.position.z_axis().unitize() else {
        return false;
    };
    let centre = e.position.origin();
    matches!(solver, SolverObject::ConstantRadius(_))
        && !rolls_a_ball(solver).1
        && e.radius_x == e.radius_y
        && base.rolled_faces.iter().all(Option::is_none)
        && base.rolled_edges.iter().all(Option::is_none)
        && (0..2).all(|rail| {
            base.surface(rail).ok().flatten().is_some_and(|s| {
                let support = s.surface.base_surface();
                matches!(support.kind(), SurfaceKind::Cone(_))
                    && is_rotationally_invariant(support, centre, axis)
            })
        })
}

/// Whether the solver's ball section is one section moved along its edge (#21435): a constant
/// ball with no rail rolled onto another face, on two analytic faces that the edge's motion
/// carries onto themselves. A straight edge moves along its line: planes along it and cylinders
/// whose axes run along it. A circular edge turns about its axis: planes square to it, and
/// cylinders, cones, spheres and tori about it. Each margin [`ball_is_regular`] judges is then
/// the same at every section, so no section between its stations is lower.
///
/// An edge whose curve is another kind (a B-spline) between a plane and a cylinder or cone
/// square to it is an arc of a circle about the cone's axis all the same: the plane meets that
/// surface of revolution only in circles about its axis, and the edge lies on both. It turns
/// about that axis like a circular edge ([`circle_axis_of_faces`]).
///
/// # Errors
/// Those of the solver's surfaces.
fn section_moves_rigidly(solver: &SolverObject, curve: &Curve) -> Result<bool> {
    let (rolls, on_edge) = rolls_a_ball(solver);
    let base = solver.base();
    if !rolls
        || on_edge
        || base.rolled_faces.iter().any(Option::is_some)
        || base.rolled_edges.iter().any(Option::is_some)
    {
        return Ok(false);
    }
    // a line moves along `dir`; a circle turns about the axis through `centre` along `dir`
    let (centre, dir, turns) = match curve.kind() {
        CurveKind::Line(line) => {
            let (point, vector) = line.is_line();
            (point, vector, false)
        }
        CurveKind::Ellipse(e) if e.radius_x == e.radius_y => {
            (e.position.origin(), e.position.z_axis(), true)
        }
        _ => match circle_axis_of_faces(solver)? {
            Some((centre, axis)) => (centre, axis, true),
            None => return Ok(false),
        },
    };
    let Ok(dir) = dir.unitize() else {
        return Ok(false);
    };
    // the axes' positions to the resolution their directions are judged to
    let tol = EFF_ZERO * (1.0 + centre.distance(Point3::ZERO));
    let off_axis = |p: Point3| {
        let w = p - centre;
        (w - dir * w.dot(dir)).length()
    };
    let along = |axis: Vec3| axis.cross(dir).length() <= EFF_ZERO;
    for rail in 0..2 {
        let Some(slot) = base.surface(rail)? else {
            return Ok(false);
        };
        let carried = match (slot.surface.base_surface().kind(), turns) {
            (SurfaceKind::Plane(p), false) => p.evaluate_normal().dot(dir).abs() <= EFF_ZERO,
            (SurfaceKind::Plane(p), true) => along(p.evaluate_normal()),
            (SurfaceKind::Cone(c), false) => {
                c.is_cylinder() && along(c.canonical().origin.z_axis())
            }
            (SurfaceKind::Cone(c), true) => {
                let frame = c.canonical().origin;
                along(frame.z_axis()) && off_axis(frame.origin()) <= tol
            }
            (SurfaceKind::Sphere(sphere), true) => {
                off_axis(sphere.base().position().origin()) <= tol
            }
            (SurfaceKind::Torus(torus), true) => {
                let frame = torus.base().position();
                along(frame.z_axis()) && off_axis(frame.origin()) <= tol
            }
            _ => false,
        };
        if !carried {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The axis of the circles a plane meets a cylinder or cone square to it in: the cone's axis
/// (a point on it and its direction), for a solver whose two faces are such a plane and cone
/// (either way round); `None` for any other pair. [`section_moves_rigidly`] then checks that a
/// turn about that axis carries both faces onto themselves, as for a circular edge.
///
/// # Errors
/// Those of the solver's surfaces.
fn circle_axis_of_faces(solver: &SolverObject) -> Result<Option<(Point3, Vec3)>> {
    let base = solver.base();
    let (Some(a), Some(b)) = (base.surface(0)?, base.surface(1)?) else {
        return Ok(None);
    };
    let ((SurfaceKind::Plane(_), SurfaceKind::Cone(cone))
    | (SurfaceKind::Cone(cone), SurfaceKind::Plane(_))) = (
        a.surface.base_surface().kind(),
        b.surface.base_surface().kind(),
    )
    else {
        return Ok(None);
    };
    let frame = cone.canonical().origin;
    Ok(Some((frame.origin(), frame.z_axis())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solve4_solves_and_flags_singular() {
        let a = [
            [2.0, 0.0, 0.0, 1.0],
            [0.0, 3.0, 0.0, 0.0],
            [0.0, 0.0, 4.0, 0.0],
            [1.0, 0.0, 0.0, 5.0],
        ];
        let x = solve4(&a, &[3.0, 3.0, 4.0, 6.0]).unwrap();
        for v in x {
            assert!((v - 1.0).abs() < 1e-14);
        }
        let s = [
            [1.0, 2.0, 0.0, 0.0],
            [2.0, 4.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        assert!(solve4(&s, &[1.0; 4]).is_none());
    }

    /// The bound of [`ball_regular_between`] against the least progress of a ball's sections worked
    /// out along the centre's path of two crossing bores (radii 5 and 4, axes square and `apart`
    /// from each other, the ball outside both): never above it, and close enough to settle the
    /// ball of 2 where the axes meet. A pin (radius 1) on a slope of 45 degrees takes a small ball
    /// and leaves a large one open; a ball inside a bore of its own radius is never settled.
    #[test]
    fn a_ball_between_planes_and_cylinders_is_regular_by_their_radii() {
        let bore = |at: Point3, axis: Vec3, radius: f64, outside: bool| Wall::Cylinder {
            at,
            axis,
            radius,
            outside,
        };
        let o = Point3::ZERO;
        for (apart, r, settled) in [(0.0, 2.0, true), (3.0, 1.0, true), (9.0, 2.0, false)] {
            let walls = [
                bore(o, Vec3::X, 5.0, true),
                bore(Point3::new(0.0, 0.0, apart), Vec3::Y, 4.0, true),
            ];
            assert_eq!(ball_regular_between(walls, r), settled, "{apart} {r}");
            if !settled {
                continue;
            }
            // the centre: y^2 + z^2 = (5 + r)^2, x^2 + (z - apart)^2 = (4 + r)^2
            let (ra, rb) = (5.0 + r, 4.0 + r);
            for i in 1..200 {
                let z = (apart - rb) + 2.0 * rb * f64::from(i) / 200.0;
                let (yy, xx) = (ra * ra - z * z, rb * rb - (z - apart) * (z - apart));
                if !(yy > 1e-3 && xx > 1e-3) {
                    continue;
                }
                let n1 = Vec3::new(0.0, yy.sqrt(), z) / ra;
                let n2 = Vec3::new(xx.sqrt(), 0.0, z - apart) / rb;
                let along = n1.cross(n2).unitize().unwrap();
                // the path's curvature from its two offsets: q.n1 and q.n2
                let q1 = -(along.y * along.y + along.z * along.z) / ra;
                let q2 = -(along.x * along.x + along.z * along.z) / rb;
                let cos = n1.dot(n2);
                let q = (n1 * (q1 - q2 * cos) + n2 * (q2 - q1 * cos)) / (1.0 - cos * cos);
                for j in 0..=16 {
                    let s = f64::from(j) / 16.0;
                    let u = (n1 * (s - 1.0) - n2 * s).unitize().unwrap();
                    assert!(1.0 - r * u.dot(q) > PROGRESS_SPARE, "{apart} {r} {z} {s}");
                }
            }
        }
        let slope = Wall::Plane {
            normal: Vec3::new(0.0, 1.0, 1.0).unitize().unwrap(),
        };
        let pin = bore(o, Vec3::Z, 1.0, true);
        assert!(ball_regular_between([slope, pin], 0.5));
        assert!(!ball_regular_between([pin, slope], 2.5));
        let hole = bore(o, Vec3::Z, 1.0, false);
        assert!(ball_regular_between([slope, hole], 0.9));
        assert!(!ball_regular_between([slope, hole], 1.0));
    }

    /// On the twisted patch `S(u, v) = (2u - 1, 2v - 1, 2 (2u - 1)(2v - 1))` the foot of
    /// `S(0.3, 0.6)` is found from a place beside it; a point 0.1 above the patch is left to the
    /// drop, which searches the whole surface.
    #[test]
    fn a_foot_beside_a_known_one_is_taken_only_on_its_point() {
        use crate::nurbs::b_spline_surface::BSplineSurface;

        let k = Kernel::default();
        let patch = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Point3::new(-1.0, -1.0, 2.0),
                Point3::new(1.0, -1.0, -2.0),
                Point3::new(-1.0, 1.0, -2.0),
                Point3::new(1.0, 1.0, 2.0),
            )
            .unwrap(),
        );
        let (on, near) = (Point3::new(-0.4, 0.2, -0.16), Point2::new(0.25, 0.65));
        let foot = foot_near(&k, &patch, on, near, 1e-6).unwrap().unwrap();
        assert!((foot.x - 0.3).abs() < 1e-9 && (foot.y - 0.6).abs() < 1e-9);
        let above = Point3::new(-0.4, 0.2, -0.06);
        assert!(foot_near(&k, &patch, above, near, 1e-6).unwrap().is_none());
    }

    /// The support of a circle of radius 7 at z 10 over the fan from `normals`, and its pipe.
    fn circle_support(k: &Kernel, normals: [Vec3; 2]) -> (Surface, Surface) {
        use crate::blend::edge_support::{edge_support, FanReach};
        use crate::curve::ellipse::Ellipse;
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::geom::extent1d::Extent1d;
        use crate::surface::offset_surface::SS_UNKNOWN;

        let frame = Axis2Placement::new(Point3::new(0.0, 0.0, 10.0), Vec3::X, Vec3::Y);
        let curve: Curve = Ellipse::create_canonical_circle(k, &frame, 7.0, None, None)
            .unwrap()
            .into();
        let ivl = Extent1d::from_min_max(0.0, 360.0);
        let e = edge_support(k, &curve, ivl, normals, 0.0, 10.0, 1e-9, FanReach::Normals)
            .unwrap()
            .unwrap();
        let base = e.surface.clone();
        let pipe: Surface = OffsetSurface::new(
            k,
            e.offset,
            base.clone_for_evaluation().unwrap(),
            false,
            SS_UNKNOWN,
        )
        .unwrap()
        .into();
        (base, pipe)
    }

    /// The tube angle (radians) of an edge jet's normal about the circle of radius 7 at z 10.
    fn tube_angle(j: &FaceJet) -> f64 {
        let planar = Vec3::new(j.s.x, j.s.y, 0.0).unitize().unwrap();
        let n_radial = j.n.dot(planar);
        det::atan2(j.n.z, n_radial)
    }

    /// An edge support's jet at fan parameters 0.25, 0.5 and 0.75 (u its middle) lies on its
    /// circle, its normal is the pipe's, and its curvature toward the centre is `-cos(a) / 7`.
    #[test]
    fn an_edge_support_s_jet_lies_on_its_circle_with_the_pipe_s_normal() {
        let k = Kernel::default();
        let (base, pipe) = circle_support(&k, [Vec3::Z, Vec3::X]);
        let domain = base.natural_uv_domain_with_nurb(&k).unwrap();
        let u = 0.5 * (domain.min().x + domain.max().x);
        for fraction in [0.25, 0.5, 0.75] {
            let v = domain.min().y + fraction * (domain.max().y - domain.min().y);
            let uv = Point2::new(u, v);
            let centre = pipe.evaluate_point(&k, uv).unwrap();
            let jet = support_jet(&k, &base, uv, centre, true).unwrap().unwrap();
            assert!(jet.edge);
            assert!(((jet.s.x * jet.s.x + jet.s.y * jet.s.y).sqrt() - 7.0).abs() < 1e-9);
            assert!((jet.s.z - 10.0).abs() < 1e-9);
            assert!(((centre - jet.s) - jet.n * 10.0).length() < 1e-9);
            let kk = edge_curvature_toward_ball(&jet);
            assert!((kk + det::cos(tube_angle(&jet)) / 7.0).abs() < 1e-9);
            assert!(1.0 - 10.0 * kk > 0.0);
        }
    }

    /// A fan bending toward the ball by 30 degrees (tube angles 90 to 120) has its middle at 105
    /// degrees, so its margin is `1 + 10 cos(105) / 7`.
    #[test]
    fn an_edge_bending_toward_the_ball_leaves_a_smaller_margin() {
        let k = Kernel::default();
        let bend = Vec3::new(-0.5, 0.0, 3.0_f64.sqrt() / 2.0);
        let (base, pipe) = circle_support(&k, [Vec3::Z, bend]);
        let domain = base.natural_uv_domain_with_nurb(&k).unwrap();
        let uv = Point2::new(
            0.5 * (domain.min().x + domain.max().x),
            0.5 * (domain.min().y + domain.max().y),
        );
        let centre = pipe.evaluate_point(&k, uv).unwrap();
        let jet = support_jet(&k, &base, uv, centre, true).unwrap().unwrap();
        let a = tube_angle(&jet);
        assert!((a - 105.0_f64.to_radians()).abs() < 1e-9);
        let kk = edge_curvature_toward_ball(&jet);
        assert!((kk + det::cos(a) / 7.0).abs() < 1e-9);
        let margin = 1.0 - 10.0 * kk;
        assert!((margin - (1.0 + 10.0 * det::cos(105.0_f64.to_radians()) / 7.0)).abs() < 1e-9);
        assert!(margin > 0.0);
    }

    /// The wall of the cylinder of `radius` about `(cx, cy)`, 15 tall along z, its circle
    /// starting at `seam_deg` (a swept arc, as SolidCraft's cylinders), with its offset sign: the
    /// one that moves the wall away from its axis.
    fn wall(k: &mut Kernel, cx: f64, cy: f64, radius: f64, seam_deg: f64) -> (Surface, f64) {
        use crate::surface::surface::SurfaceKind;
        let circle = Curve::from(
            crate::primitive::api_curves::create_arc(
                Point3::new(cx, cy, 0.0),
                radius,
                seam_deg - 360.0,
                seam_deg,
            )
            .unwrap(),
        );
        let b = crate::sweep::api_brep::create_linear_sweep(
            k,
            &[Some(&circle)],
            Vec3::new(0.0, 0.0, 1.0),
            15.0,
            true,
        )
        .unwrap();
        // the wall's surface, on its own (not owned by the face)
        let mut surface = b
            .face_list()
            .iter()
            .find_map(|&f| {
                let s = crate::topology::face::p2::surface(&b, f).unwrap()?;
                matches!(s.kind(), SurfaceKind::Cone(_)).then(|| s.clone_for_evaluation().unwrap())
            })
            .unwrap();
        surface.set_owner(None);
        let domain = surface.natural_uv_domain_with_nurb(k).unwrap();
        let uv = domain.evaluate(0.5, 0.5);
        let p = surface.evaluate_point(k, uv).unwrap();
        let n = surface
            .evaluate_normal(k, uv, Side::Left, Side::Left)
            .unwrap();
        let outward = (p - Point3::new(cx, cy, p.z)).dot(n);
        (surface, if outward > 0.0 { 1.0 } else { -1.0 })
    }

    /// SolidCraft #17345's lobes (ø82 at (40, 0), ø60 at (-20, 15), each with its seam at 35.13
    /// deg about its axis): the R10 ball along their crossing near (8.036, 25.677) touches the
    /// ø60 wall at 41.16 deg about its axis, 6 deg past its seam, where the wall's domain ends.
    /// The ball's section there is found on the same closed surface across its seam, on either
    /// rail (the solve's own first surface, and the second the solver sets up), at the closed
    /// form's contacts: on each wall towards the ball's centre (10.115, 41.327), its distances
    /// 51 and 40 from the centres. Before, the solve stopped at the domain's end: its contact on
    /// the ø60 wall was the seam's point (4.536, 32.262), not the ball's.
    #[test]
    fn a_ball_section_past_a_closed_surface_s_seam_is_found_across_it() {
        use crate::blend::fillet_custom_solver::{
            ConstantRadiusAssistedFs, OffsetSurface as SolverOffset, SurfaceId,
        };
        use crate::surface::offset_surface::SS_UNKNOWN;
        let mut k = Kernel::default();
        let seam = 0.6131_f64.to_degrees();
        let r = 10.0;
        let lobes = [((-20.0, 15.0), 30.0), ((40.0, 0.0), 41.0)];
        // the crossing on the ball's side and the ball's centre, in closed form
        let cross = |(a, ra): ((f64, f64), f64), (b, rb): ((f64, f64), f64)| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let d = (dx * dx + dy * dy).sqrt();
            let along = (d * d + ra * ra - rb * rb) / (2.0 * d);
            let h = (ra * ra - along * along).sqrt();
            let (ux, uy) = (dx / d, dy / d);
            (a.0 + ux * along - uy * h, a.1 + uy * along + ux * h)
        };
        let p = cross(lobes[0], lobes[1]);
        assert!(
            (p.0 - 8.03584).abs() < 1e-4 && (p.1 - 25.67669).abs() < 1e-4,
            "{p:?}"
        );
        let centre = cross((lobes[0].0, lobes[0].1 + r), (lobes[1].0, lobes[1].1 + r));
        assert!((centre.0 - 10.115).abs() < 1e-3 && (centre.1 - 41.327).abs() < 1e-3);
        let contact = |((cx, cy), radius): ((f64, f64), f64)| {
            let (dx, dy) = (centre.0 - cx, centre.1 - cy);
            let l = (dx * dx + dy * dy).sqrt();
            Point3::new(cx + radius * dx / l, cy + radius * dy / l, 7.5)
        };
        // the premise: the ø60 contact lies past that wall's seam
        let small = contact(lobes[0]);
        let angle = det::atan2(small.y - 15.0, small.x + 20.0).to_degrees();
        assert!(angle > seam + 5.0 && angle < seam + 7.0, "{angle}");
        let edge = Curve::from(
            crate::primitive::api_curves::create_line_segment(
                Point3::new(p.0, p.1, 0.0),
                Point3::new(p.0, p.1, 15.0),
            )
            .unwrap(),
        );
        let walls = lobes.map(|((cx, cy), radius)| wall(&mut k, cx, cy, radius, seam));
        for first in [0, 1] {
            let order = [first, 1 - first];
            let mut surfaces = Vec::new();
            let mut signs = [0.0; 2];
            for (rail, &lobe) in order.iter().enumerate() {
                let (surface, sign) = &walls[lobe];
                let mut s = SolverOffset::new(
                    &k,
                    sign * r,
                    surface.clone_for_evaluation().unwrap(),
                    SurfaceId::Free(rail as u32),
                    SS_UNKNOWN,
                )
                .unwrap();
                s.set_allow_extension(true);
                surfaces.push(Some(s));
                signs[rail] = *sign;
            }
            let s1 = surfaces.pop().unwrap();
            let s0 = surfaces.pop().unwrap();
            let fs = ConstantRadiusAssistedFs::from_parts(
                1e-6,
                30.0_f64.to_radians(),
                2.0_f64.to_radians(),
                [r, r],
                [s0, s1],
                signs,
                [None, None],
            );
            let mut solver = SolverObject::ConstantRadius(Box::new(fs));
            let mut target = crate::sweep::api_brep::create_linear_sweep(
                &mut k,
                &[Some(&edge)],
                Vec3::new(1.0, 0.0, 0.0),
                1.0,
                false,
            )
            .unwrap();
            let t = edge.natural_interval().evaluate(0.5);
            let section = ball_section_at(
                &k,
                &mut target,
                &mut solver,
                &edge,
                t,
                None,
                SeamDomain::Wrapped,
            )
            .unwrap()
            .unwrap_or_else(|| {
                panic!(
                    "ø60 on rail {}: no section",
                    order.iter().position(|&l| l == 0).unwrap()
                )
            });
            assert!(
                ops_of(&mut solver).solver().seam_domain == SeamDomain::Extended,
                "the flag is restored"
            );
            for (rail, &lobe) in order.iter().enumerate() {
                let uv = section.uv_pos(if rail == 0 {
                    SrfIndex::First
                } else {
                    SrfIndex::Second
                });
                let got = walls[lobe].0.evaluate_point(&k, uv).unwrap();
                let want = contact(lobes[lobe]);
                assert!(
                    got.distance(want) < 1e-6,
                    "first {first} rail {rail}: {got:?} vs {want:?}"
                );
            }
        }
    }

    #[test]
    fn section_symmetry_recognizes_translational_and_rotational_spans() {
        use crate::blend::fillet_custom_solver::{
            ConstantRadiusAssistedFs, OffsetSurface as SolverOffset, SurfaceId,
        };
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::math::CPoint;
        use crate::surface::offset_surface::SS_UNKNOWN;
        use crate::surface::plane::Plane;

        let mut k = Kernel::default();
        // Plane z = 0 and plane y = 0 meeting along the x-axis.
        let p_xy = Surface::from(
            Plane::create_canonical(&Axis2Placement::new(
                Point3::new(0.0, 0.0, 0.0),
                Vec3::X,
                Vec3::Y,
            ))
            .unwrap(),
        );
        let p_xz = Surface::from(
            Plane::create_canonical(&Axis2Placement::new(
                Point3::new(0.0, 0.0, 0.0),
                Vec3::X,
                Vec3::Z,
            ))
            .unwrap(),
        );
        let make_solver = |k: &Kernel, a: Surface, b: Surface| -> SolverObject {
            let s0 = Some(SolverOffset::new(k, 1.0, a, SurfaceId::Free(0), SS_UNKNOWN).unwrap());
            let s1 = Some(SolverOffset::new(k, 1.0, b, SurfaceId::Free(1), SS_UNKNOWN).unwrap());
            SolverObject::ConstantRadius(Box::new(ConstantRadiusAssistedFs::from_parts(
                1e-6,
                30.0_f64.to_radians(),
                2.0_f64.to_radians(),
                [1.0, 1.0],
                [s0, s1],
                [1.0, 1.0],
                [None, None],
            )))
        };

        // Two-span degree-2 rational B-spline:
        // span [0, 1]: straight line from (-10, 0, 0) to (0, 0, 0)
        // span [1, 2]: 90-degree circular arc of radius 5 centered at (0, 5, 0) in z = 0
        let w_arc = std::f64::consts::FRAC_1_SQRT_2;
        let cpts = vec![
            CPoint::new(-10.0, 0.0, 0.0, 1.0),
            CPoint::new(-5.0, 0.0, 0.0, 1.0),
            CPoint::new(0.0, 0.0, 0.0, 1.0),
            CPoint::new(5.0 * w_arc, 0.0, 0.0, w_arc),
            CPoint::new(5.0, 5.0, 0.0, 1.0),
        ];
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0];
        let composite = Curve::from(BSplineCurve::from_data(3, 4, 7, 2, &cpts, &knots).unwrap());

        let plane_solver = make_solver(&k, p_xy.clone(), p_xz);
        let straight_ivl = Extent1d::from_min_max(0.0, 1.0);
        let arc_ivl = Extent1d::from_min_max(1.0, 2.0);
        let full_ivl = Extent1d::from_min_max(0.0, 2.0);
        assert!(matches!(
            section_symmetry(&plane_solver, &composite, &straight_ivl).unwrap(),
            Some(SectionSymmetry::Translational)
        ));
        assert!(
            section_symmetry(&plane_solver, &composite, &full_ivl)
                .unwrap()
                .is_none(),
            "whole multi-span composite curve must not be treated as straight"
        );

        let (cyl, _) = wall(&mut k, 0.0, 5.0, 5.0, 0.0);
        let cyl_solver = make_solver(&k, cyl, p_xy);
        assert!(matches!(
            section_symmetry(&cyl_solver, &composite, &arc_ivl).unwrap(),
            Some(SectionSymmetry::Rotational { .. })
        ));
        assert!(
            section_symmetry(&cyl_solver, &composite, &straight_ivl)
                .unwrap()
                .is_none(),
            "straight span against cylinder has no rotational symmetry"
        );
    }

    #[test]
    fn nurb_is_coaxial_circle_accepts_exact_quarter_circle_and_rejects_axial_rise() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::math::CPoint;

        let center = Point3::new(0.0, 0.0, 0.0);
        let axis = Vec3::Z;
        let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];

        // Exact unit quarter circle in z = 0 with standard weights (1, 1/sqrt(2), 1).
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let exact_std = BSplineCurve::from_data(
            3,
            2,
            5,
            2,
            &[
                CPoint::new(1.0, 0.0, 0.0, 1.0),
                CPoint::new(w, w, 0.0, w),
                CPoint::new(0.0, 1.0, 0.0, 1.0),
            ],
            &knots,
        )
        .unwrap();
        assert!(nurb_is_coaxial_circle(
            exact_std.nurb_ref().unwrap(),
            center,
            axis
        ));

        // Exact unit quarter circle in z = 0 with Mobius-reparameterized weights (1, 1, 2).
        let exact_reparam = BSplineCurve::from_data(
            3,
            2,
            5,
            2,
            &[
                CPoint::new(1.0, 0.0, 0.0, 1.0),
                CPoint::new(1.0, 1.0, 0.0, 1.0),
                CPoint::new(0.0, 2.0, 0.0, 2.0),
            ],
            &knots,
        )
        .unwrap();
        assert!(nurb_is_coaxial_circle(
            exact_reparam.nurb_ref().unwrap(),
            center,
            axis
        ));

        // Weighted span with controls (1,0,0), (1,1,1e-9), (0,1,0) and weights (1, 1, 2):
        // rises to z = 4e-10 at its midpoint (400x EFF_ZERO) and must be rejected.
        let lifted = BSplineCurve::from_data(
            3,
            2,
            5,
            2,
            &[
                CPoint::new(1.0, 0.0, 0.0, 1.0),
                CPoint::new(1.0, 1.0, 1.0e-9, 1.0),
                CPoint::new(0.0, 2.0, 0.0, 2.0),
            ],
            &knots,
        )
        .unwrap();
        assert!(
            !nurb_is_coaxial_circle(lifted.nurb_ref().unwrap(), center, axis),
            "span rising 4e-10 off the section plane must not pass coaxial circle check"
        );
    }

    #[test]
    fn symmetry_domains_enclosure_catches_mid_span_circular_peak_outside_plane_domain() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::math::CPoint;

        // Quarter-circle arc of radius 10 centered at origin in z = 0 spanning [-45 deg, +45 deg],
        // so its x coordinate peaks at x = 10 at the midpoint and its middle Bezier control sits
        // at (10 * sqrt(2), 0, 0).
        let s = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let arc = Curve::from(
            BSplineCurve::from_data(
                3,
                2,
                5,
                2,
                &[
                    CPoint::new(s, -s, 0.0, 1.0),
                    CPoint::new(10.0, 0.0, 0.0, w), // Euclidean (10 * sqrt(2), 0, 0)
                    CPoint::new(s, s, 0.0, 1.0),
                ],
                &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
        );
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        let sym = SectionSymmetry::Rotational {
            center: Point3::new(0.0, 0.0, 0.0),
            axis: Vec3::Z,
        };
        let p_mid = Point3::new(10.0, 0.0, 0.0);
        let rail_mid = Point3::new(12.0, 0.0, 0.0);

        let make_domains = |u_max: f64| SymmetryDomains {
            checks: [
                FaceDomainCheck::Plane {
                    p_mid: rail_mid,
                    uv_mid: Point2::new(12.0, 0.0),
                    du: Vec3::X,
                    dv: Vec3::Y,
                    e: 1.0,
                    f: 0.0,
                    g: 1.0,
                    inv_det: 1.0,
                    domain: Extent2d::from_bounds(-20.0, -20.0, u_max, 20.0),
                    natural_domain: Extent2d::from_bounds(-20.0, -20.0, u_max, 20.0),
                },
                FaceDomainCheck::CoaxialCone,
            ],
        };

        // Tight domain cutting off the peak just below x = 12 (or below the hull control at
        // 12 * sqrt(2) ~ 16.97) must NOT certify full-interval containment.
        let cropped = make_domains(11.999);
        assert!(
            !cropped.contains_curve_enclosure(sym, &arc, &ivl, p_mid, [rail_mid, p_mid]),
            "cropped plane domain must fail full-interval enclosure"
        );

        // Domain enclosing the transformed control polygon certifies containment for all t.
        let enclosing = make_domains(17.5);
        assert!(
            enclosing.contains_curve_enclosure(sym, &arc, &ivl, p_mid, [rail_mid, p_mid]),
            "enclosing plane domain should certify full-interval containment"
        );
    }
}
