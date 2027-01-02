//! The solver core of the SolidCraft fork's tangential surface/surface intersection
//! curve tracer: contact points (the surfaces meet with parallel normals) solved by
//! Levenberg-Marquardt, marched along tangential curves and along crossing branches
//! through tangent contact nodes, and probed for the directions a contact continues in.
//!
//! Not upstream: the fork's `SmTangentCurveTracer.cpp` (tangency-labs/smlib@ef4ab25,
//! @e9fde8f, @d8c61db, @1693c9d), its anonymous namespace. The pass that uses it,
//! `SmSurfaceIntersector::FindTangentCurves` (WR-75), runs on every intersection but a
//! self intersection whose two domains overlap or touch.
//!
//! | Rust                          | Fork                         |
//! |-------------------------------|------------------------------|
//! | [`TcSrfEval`]                 | `TcSrfEval`                  |
//! | [`TcPt`]                      | `TcPt`                       |
//! | [`SolveMode`]                 | `TC_FREE` .. `TC_PLANEFIX`   |
//! | [`TangentTracer`]             | `TcTracer`                   |
//! | [`TangentTracer::eval`]       | `TcTracer::Eval`             |
//! | `clamp` (private)             | `TcTracer::Clamp`            |
//! | `residual` (private)          | `TcTracer::Residual`         |
//! | `solve4` (private)            | `TcTracer::Solve4`           |
//! | [`TangentTracer::solve`]      | `TcTracer::Solve`            |
//! | [`TangentTracer::drop_dir`]   | `TcTracer::DropDir`          |
//! | `exit_fraction` (private)     | `TcTracer::ExitFraction`     |
//! | `step` (private)              | `TcTracer::Step`             |
//! | `solve_node` (private)        | `TcTracer::SolveNode`        |
//! | [`TangentTracer::march`]      | `TcTracer::March`            |
//! | [`TangentTracer::probe`]      | `TcTracer::Probe`            |
//! | [`tc_uv_der`]                 | `sm_TcUVDer`                 |
//! | [`tc_poly_dist`]              | `sm_TcPolyDist`              |
//! | [`tc_near_poly`]              | `sm_TcNearPoly`              |
//! | [`tc_tangents`]               | `sm_TcTangents`              |
//!
//! Deviations: the fork's `TcV` is [`Vec3`] (the same component order in `dot` and
//! `cross`); its `len` and `unit` are `len` and `unit` here (`std::sqrt`, a reciprocal
//! multiply). `m_pNodes` is the `nodes` argument of [`TangentTracer::march`];
//! `m_iFix2` is a [`Cell`] reset when `Step` returns, as the fork's guard does.
//! Outputs are return values (`None` for the fork's `FALSE`; a failed surface
//! evaluation is `None`, [`SolidError::Unported`] is passed on). The solver's
//! residual has at most 10 rows and is kept in `Vec`s. Every loop is bounded as in
//! the fork (200 iterations of 12 tries, 20000 march steps or 5000 points, 20 node
//! passes, 24 probe directions); there is no recursion. `Step` drops the
//! predictor component that leaves a domain by no more than the tolerance from within
//! the tolerance of the bound (#31011, not the fork's).

use crate::math::det;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::error::{Result, SolidError};
use crate::geom::certified::next_up;
use crate::geom::extent2d::Extent2d;
use crate::kernel::{ContactReading, Kernel};
use crate::math::{Point2, Vec3, BIG_DOUBLE, PI};
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::knots::Side;
use crate::nurbs::math::gamma;
use crate::surface::plane::Plane;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::p8::point_rounding;
use crate::surface::surface::Surface;

const OP: &str = "intersect::surface_intersector::tangent_tracer";

/// The largest gap between the two surfaces at a contact ([`TangentTracer::solve`]), as a
/// share of the approximation tolerance: farther apart, parallel surfaces do not meet there.
pub(crate) const CONTACT_GAP: f64 = 0.1;

/// The directions `Probe` tries on its circle.
const PROBE_DIRS: i32 = 24;

/// The most surface evaluations a tracer keeps ([`TangentTracer::eval`]); past it the
/// evaluations it has are still answered and new ones are not kept.
const EVALS_KEPT: usize = 1 << 16;

/// The surface evaluations a tracer made, by surface and the bits of `(u, v)`.
type Evals = HashMap<(usize, u64, u64), Option<TcSrfEval>>;

fn oob() -> SolidError {
    SolidError::invalid_input(OP, "index out of range")
}

fn at<T: Copy>(a: &[T], i: usize) -> Result<T> {
    a.get(i).copied().ok_or_else(oob)
}

fn at_mut<T>(a: &mut [T], i: usize) -> Result<&mut T> {
    a.get_mut(i).ok_or_else(oob)
}

/// `TcV::len`.
fn len(v: Vec3) -> f64 {
    v.dot(v).sqrt()
}

/// `TcV::unit`: `v` scaled by the reciprocal of its length, `v` itself when it is zero.
fn unit(v: Vec3) -> Vec3 {
    let l = len(v);
    if l > 0.0 {
        v * (1.0 / l)
    } else {
        v
    }
}

/// `SM_DEG2RAD`.
fn deg2rad(d: f64) -> f64 {
    d * (PI / 180.0)
}

/// `smos_Max`.
fn smax(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// `smos_Min`.
fn smin(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// Component `k` of `v` (0 x, 1 y, else z).
fn comp(v: Vec3, k: usize) -> f64 {
    match k {
        0 => v.x,
        1 => v.y,
        _ => v.z,
    }
}

/// One surface evaluation with what the solver needs (`TcSrfEval`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TcSrfEval {
    /// The point.
    pub p: Vec3,
    /// First partial in u.
    pub su: Vec3,
    /// First partial in v.
    pub sv: Vec3,
    /// Second partial in u.
    pub suu: Vec3,
    /// Mixed partial.
    pub suv: Vec3,
    /// Second partial in v.
    pub svv: Vec3,
    /// The unit normal.
    pub n: Vec3,
    /// The unit normal's derivative in u.
    pub nu: Vec3,
    /// The unit normal's derivative in v.
    pub nv: Vec3,
}

/// A point of a tangential curve (`TcPt`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TcPt {
    /// `u1 v1 u2 v2`.
    pub x: [f64; 4],
    /// The 3D point: the mean of the two surface points.
    pub p: Vec3,
    /// The unit normal of surface 1.
    pub n: Vec3,
    /// The unit normal of surface 2.
    pub n2: Vec3,
    /// `|S1 - S2|`.
    pub gap: f64,
    /// The angle between the tangent planes.
    pub ang: f64,
}

/// The constraints of [`TangentTracer::solve`] besides the contact rows
/// (`TC_FREE`, `TC_PLANE`, `TC_FIX`, `TC_PLANEFIX`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SolveMode {
    /// No constraint.
    Free,
    /// Both surface points on the plane through `q` normal to `t`.
    Plane,
    /// One parameter held at a value.
    Fix,
    /// Both.
    PlaneFix,
}

impl SolveMode {
    const fn plane(self) -> bool {
        matches!(self, Self::Plane | Self::PlaneFix)
    }

    const fn fix(self) -> bool {
        matches!(self, Self::Fix | Self::PlaneFix)
    }
}

/// The residual rows and Jacobian of one solver evaluation, and the two surface
/// evaluations they come from.
struct ResidualEval {
    r: Vec<f64>,
    j: Vec<[f64; 4]>,
    e: [TcSrfEval; 2],
}

/// Not the fork's (T-4885): [`TangentTracer::solve`] stops a solve that cuts its cost by
/// less than this ratio per step when that rate cannot bring it to an accepted point in the
/// iterations left (`STALL_MARGIN`), after at least `STALL_MIN_ITS` iterations.
const STALL_RATIO: f64 = 0.5;
/// The first and the least damping of [`TangentTracer::solve`]'s Levenberg-Marquardt steps,
/// as the fork.
const FORK_DAMPING: (f64, f64) = (1e-3, 1e-12);
/// Not the fork's (#33606): the first and the least damping of [`TangentTracer::solve`]'s
/// steps once [`TangentTracer::probe`] has found a contact of higher order on the pair. The
/// damping scales each parameter's own diagonal, so a direction that moves several parameters
/// at once is damped by their full diagonals: across a tangential curve of higher order (a
/// quartic touching a plane along a line) the residual's curvature in that direction is some
/// 1e-9 of theirs, the fork's damping left the steps there a thousandth of Gauss-Newton's or
/// less, and the solve stopped 1e-3 off the curve (within the tolerance, a fourth-order
/// contact's gap there being 1e-12), which the march then could not follow. The solve then
/// starts as Gauss-Newton (its start is a predicted point near the curve) and damps more only
/// where a step fails, eightfold each time. A pair with no such contact is solved as the fork.
const HIGHER_ORDER_DAMPING: (f64, f64) = (1e-12, 1e-24);
/// How far above the largest accepted cost the extrapolated cost must stay.
const STALL_MARGIN: f64 = 1e4;
/// Iterations a solve always runs before the stall test.
const STALL_MIN_ITS: usize = 20;

/// The tracer (`TcTracer`) over two surfaces and their domains.
#[derive(Debug, Clone)]
pub(crate) struct TangentTracer<'a> {
    surfaces: [&'a Surface; 2],
    domains: [Extent2d; 2],
    /// `m_dTol`: the 3D approximation tolerance.
    tol: f64,
    /// `m_dSize`: the model size.
    size: f64,
    /// `m_dL`: the weight of the normal residual (a length).
    l: f64,
    /// `m_dSign`: the orientation of `n2` relative to `n1` on the current curve.
    pub sign: f64,
    /// `m_bTangent`: tangential curves (normals parallel), else crossing curves.
    pub tangent: bool,
    /// `m_iFix2` / `m_dFix2`: a second parameter held on a domain boundary.
    fix2: Cell<Option<(usize, f64)>>,
    /// Not the fork's (#33606): [`Self::probe`] found a contact of higher order on the pair, so
    /// [`Self::solve`] damps its steps by [`HIGHER_ORDER_DAMPING`].
    higher_order: Cell<bool>,
    /// Not the fork's: the evaluations [`Self::eval`] made, shared with the tracer's
    /// copies ([`Self::solve_node`]'s). An evaluation depends only on the surface and the
    /// point, so a point asked for again (a step's start, the centre of a probe's
    /// directions, a span's ends on every refinement pass, a solve started where an
    /// earlier one was) is answered with the same evaluation, bit for bit, without
    /// evaluating the surface again: a procedural blend's is a station solve.
    evals: Rc<RefCell<Evals>>,
}

/// Resets the second held parameter when a step returns (the fork's `TcFix2Guard`).
struct Fix2Guard<'t> {
    cell: &'t Cell<Option<(usize, f64)>>,
}

impl Drop for Fix2Guard<'_> {
    fn drop(&mut self) {
        self.cell.set(None);
    }
}

impl<'a> TangentTracer<'a> {
    /// `TcTracer(apSrf, aDom, dTol, dSize)`.
    pub fn new(surfaces: [&'a Surface; 2], domains: [Extent2d; 2], tol: f64, size: f64) -> Self {
        Self {
            surfaces,
            domains,
            tol,
            size,
            l: 0.05 * size,
            sign: 1.0,
            tangent: true,
            fix2: Cell::new(None),
            higher_order: Cell::new(false),
            evals: Rc::new(RefCell::new(HashMap::new())),
        }
    }

    /// `Eval`: surface `s` at `(u, v)` with its second derivatives, unit normal and the
    /// normal's derivatives; at a degenerate point (a pole, a collapsed or folded edge)
    /// the limit normal with zero derivatives. `None` where the surface cannot be
    /// evaluated. A point evaluated before is answered with that evaluation (not the
    /// fork's: the tracer's `evals`); an error is not kept.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from the evaluations.
    pub fn eval(&self, k: &Kernel, s: usize, u: f64, v: f64) -> Result<Option<TcSrfEval>> {
        let key = (s, u.to_bits(), v.to_bits());
        if let Some(&kept) = self.evals.borrow().get(&key) {
            return Ok(kept);
        }
        let e = self.evaluate(k, s, u, v)?;
        let mut evals = self.evals.borrow_mut();
        if evals.len() < EVALS_KEPT {
            evals.insert(key, e);
        }
        Ok(e)
    }

    /// The evaluation [`Self::eval`] answers with, made.
    fn evaluate(&self, k: &Kernel, s: usize, u: f64, v: f64) -> Result<Option<TcSrfEval>> {
        let srf = *self.surfaces.get(s).ok_or_else(oob)?;
        let uv = Point2::new(u, v);
        let flags = EvaluateFlags {
            u_side: Side::Left,
            v_side: Side::Left,
            only_upper_half: true,
            non_zero_tangents: true,
        };
        let d = match srf.evaluate(k, uv, 2, 2, flags) {
            Ok(d) => d,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(None),
        };
        let g = |i: usize, j: usize| -> Result<Vec3> {
            d.get(i).and_then(|r| r.get(j)).copied().ok_or_else(oob)
        };
        let p = g(0, 0)?;
        let sv = g(0, 1)?;
        let svv = g(0, 2)?;
        let su = g(1, 0)?;
        let suv = g(1, 1)?;
        let suu = g(2, 0)?;
        let big_n = su.cross(sv);
        let d_len = len(big_n);
        let regular = d_len > 1e-12 * (su.dot(su) + sv.dot(sv)) && d_len > 1e-300;
        if !regular {
            // degenerate point (pole, collapsed or folded edge): the limit normal
            let sn = match srf.evaluate_normal(k, uv, Side::Left, Side::Left) {
                Ok(n) => n,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => return Ok(None),
            };
            let n = unit(sn);
            if len(n) <= 0.5 || len(n).is_nan() {
                return Ok(None);
            }
            return Ok(Some(TcSrfEval {
                p,
                su,
                sv,
                suu,
                suv,
                svv,
                n,
                nu: Vec3::ZERO,
                nv: Vec3::ZERO,
            }));
        }
        let n = big_n * (1.0 / d_len);
        let n_u = suu.cross(sv) + su.cross(suv);
        let n_v = suv.cross(sv) + su.cross(svv);
        // d(N/|N|) = (I - n n^T) dN / |N|
        let nu = (n_u - n * n.dot(n_u)) * (1.0 / d_len);
        let nv = (n_v - n * n.dot(n_v)) * (1.0 / d_len);
        Ok(Some(TcSrfEval {
            p,
            su,
            sv,
            suu,
            suv,
            svv,
            n,
            nu,
            nv,
        }))
    }

    /// Not the fork's (#18930): whether surface `s`'s parametrization is regular at `(u, v)`,
    /// its first partials as evaluated (no tangent put in for one that vanishes, as
    /// [`Self::eval`] puts in) spanning the tangent plane by the test [`Self::eval`] makes.
    /// `false` where the surface cannot be evaluated.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from the evaluation.
    fn regular_at(&self, k: &Kernel, s: usize, u: f64, v: f64) -> Result<bool> {
        let srf = *self.surfaces.get(s).ok_or_else(oob)?;
        let flags = EvaluateFlags {
            u_side: Side::Left,
            v_side: Side::Left,
            only_upper_half: true,
            non_zero_tangents: false,
        };
        let d = match srf.evaluate(k, Point2::new(u, v), 1, 1, flags) {
            Ok(d) => d,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(false),
        };
        let g = |i: usize, j: usize| -> Result<Vec3> {
            d.get(i).and_then(|r| r.get(j)).copied().ok_or_else(oob)
        };
        let (su, sv) = (g(1, 0)?, g(0, 1)?);
        let d_len = len(su.cross(sv));
        Ok(d_len > 1e-12 * (su.dot(su) + sv.dot(sv)) && d_len > 1e-300)
    }

    /// Not the fork's (#18930): whether the two surfaces meet at `x`: their points, as
    /// [`Surface::evaluate_point`] gives them, within the counted rounding of those two
    /// evaluations ([`point_rounding`]; a plane's here; a curve bounded surface's that
    /// of its basis, which evaluates it) plus one ulp step of each parameter, and at
    /// least the gap at which [`Self::solve`] stops (cost `1e-34`). The test is of `x`
    /// as the solver leaves it: a solution farther from the surfaces' meeting than that
    /// reads as not meeting (on the tracer's tests the accepted ones lie within 0.055 of
    /// the bound, WR-75 addendum of 2026-11-19). Surfaces closer than the rounding of
    /// their evaluations read as meeting; the bound grows with the coordinates, as that
    /// rounding does. `None` where a surface has no counted bound (a cone, offset,
    /// procedural or STEP surface, a surface in a volume, a power-basis net) or cannot be
    /// evaluated.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from the evaluations.
    pub(crate) fn meets(&self, k: &Kernel, x: &[f64; 4]) -> Result<Option<bool>> {
        let mut pts = [Vec3::ZERO; 2];
        let mut bound = 0.0;
        for (s, pt) in pts.iter_mut().enumerate() {
            let mut srf = *self.surfaces.get(s).ok_or_else(oob)?;
            let (u, v) = (at(x, 2 * s)?, at(x, 2 * s + 1)?);
            let uv = Point2::new(u, v);
            let p = match srf.evaluate_point(k, uv) {
                Ok(p) => p,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => return Ok(None),
            };
            // a curve bounded surface evaluates by its basis (nested ones end at one)
            while let SurfaceKind::CurveBounded(c) = srf.kind() {
                srf = c.basis();
            }
            let rounding = match srf.kind() {
                SurfaceKind::Plane(plane) => Some(plane_point_rounding(plane, p)),
                _ => point_rounding(k, srf, uv)?,
            };
            let Some(rounding) = rounding else {
                return Ok(None);
            };
            let Some(e) = self.eval(k, s, u, v)? else {
                return Ok(None);
            };
            let ulp = |t: f64| next_up(t) - t;
            bound += rounding + len(e.su) * ulp(u) + len(e.sv) * ulp(v);
            *pt = p;
        }
        // the difference and its length round by at most `gamma(4)` of the gap
        let gap = len(pts[0] - pts[1]);
        Ok(Some(gap <= smax(bound * (1.0 + gamma(4)), 1e-17)))
    }

    /// `Clamp`: both parameter pairs clamped to their domains.
    fn clamp(&self, x: &mut [f64; 4]) {
        for (s, dom) in self.domains.iter().enumerate() {
            let (i, j) = (2 * s, 2 * s + 1);
            let (Some(&u), Some(&v)) = (x.get(i), x.get(j)) else {
                continue;
            };
            let p = dom.clamp_point(Point2::new(u, v));
            if let Some(xu) = x.get_mut(i) {
                *xu = p.x;
            }
            if let Some(xv) = x.get_mut(j) {
                *xv = p.y;
            }
        }
    }

    /// The partial a held parameter is weighted by: 0 `S1_u`, 1 `S1_v`, 2 `S2_u`,
    /// else `S2_v`.
    fn fix_partial(e: &[TcSrfEval; 2], i: usize) -> Vec3 {
        match i {
            0 => e[0].su,
            1 => e[0].sv,
            2 => e[1].su,
            _ => e[1].sv,
        }
    }

    /// `Residual`: the residual rows and Jacobian at `x`; `None` (the fork's 0 rows)
    /// when a surface cannot be evaluated.
    fn residual(
        &self,
        k: &Kernel,
        x: &[f64; 4],
        mode: SolveMode,
        q: Vec3,
        t: Vec3,
        i_fix: Option<usize>,
        d_fix: f64,
    ) -> Result<Option<ResidualEval>> {
        let Some(e0) = self.eval(k, 0, x[0], x[1])? else {
            return Ok(None);
        };
        let Some(e1) = self.eval(k, 1, x[2], x[3])? else {
            return Ok(None);
        };
        let e = [e0, e1];
        let mut r: Vec<f64> = Vec::with_capacity(10);
        let mut j: Vec<[f64; 4]> = Vec::with_capacity(10);
        let d = e0.p - e1.p;
        for kk in 0..3 {
            r.push(comp(d, kk));
            j.push([
                comp(e0.su, kk),
                comp(e0.sv, kk),
                -comp(e1.su, kk),
                -comp(e1.sv, kk),
            ]);
        }
        let dn = e0.n - e1.n * self.sign;
        if self.tangent {
            for kk in 0..3 {
                r.push(self.l * comp(dn, kk));
                j.push([
                    self.l * comp(e0.nu, kk),
                    self.l * comp(e0.nv, kk),
                    -self.sign * self.l * comp(e1.nu, kk),
                    -self.sign * self.l * comp(e1.nv, kk),
                ]);
            }
        }
        if mode.plane() {
            r.push((e0.p - q).dot(t));
            j.push([e0.su.dot(t), e0.sv.dot(t), 0.0, 0.0]);
            r.push((e1.p - q).dot(t));
            j.push([0.0, 0.0, e1.su.dot(t), e1.sv.dot(t)]);
        }
        let mut fix_row = |i: usize, value: f64| -> Result<()> {
            // weight the parameter residual to a length
            let w = smax(len(Self::fix_partial(&e, i)), 1e-12);
            r.push(w * (at(x, i)? - value));
            let mut row = [0.0; 4];
            *at_mut(&mut row, i)? = w;
            j.push(row);
            Ok(())
        };
        if mode.fix() {
            fix_row(i_fix.ok_or_else(oob)?, d_fix)?;
        }
        if let Some((i2, d2)) = self.fix2.get() {
            fix_row(i2, d2)?;
        }
        Ok(Some(ResidualEval { r, j, e }))
    }

    /// `Solve4`: `A z = b` by Gaussian elimination with partial pivoting; `None` for a
    /// singular pivot.
    fn solve4(a: &[[f64; 4]; 4], b: &[f64; 4]) -> Result<Option<[f64; 4]>> {
        let mut m = [[0.0_f64; 5]; 4];
        for ((row, ar), &bi) in m.iter_mut().zip(a).zip(b) {
            for (dst, &src) in row.iter_mut().zip(ar) {
                *dst = src;
            }
            row[4] = bi;
        }
        for c in 0..4 {
            let mut p = c;
            for i in c + 1..4 {
                if at(&at(&m, i)?, c)?.abs() > at(&at(&m, p)?, c)?.abs() {
                    p = i;
                }
            }
            let pivot = at(&at(&m, p)?, c)?;
            if pivot.abs() <= 1e-300 || pivot.is_nan() {
                return Ok(None);
            }
            if p != c {
                m.swap(c, p);
            }
            let mc = at(&m, c)?;
            let mcc = at(&mc, c)?;
            for i in c + 1..4 {
                let mi = at_mut(&mut m, i)?;
                let f = at(mi, c)? / mcc;
                for jj in c..5 {
                    *at_mut(mi, jj)? -= f * at(&mc, jj)?;
                }
            }
        }
        let mut z = [0.0_f64; 4];
        for i in (0..4).rev() {
            let mi = at(&m, i)?;
            let mut s = mi[4];
            for jj in i + 1..4 {
                s -= at(&mi, jj)? * at(&z, jj)?;
            }
            *at_mut(&mut z, i)? = s / at(&mi, i)?;
        }
        Ok(Some(z))
    }

    /// `Solve`: Levenberg-Marquardt on the residual from `x` (in/out), then the
    /// acceptance tests; the contact point, or `None` (the fork's `FALSE`).
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from the evaluations.
    pub fn solve(
        &self,
        k: &Kernel,
        x: &mut [f64; 4],
        mode: SolveMode,
        q: Vec3,
        t: Vec3,
        i_fix: Option<usize>,
        d_fix: f64,
    ) -> Result<Option<TcPt>> {
        self.clamp(x);
        let Some(mut cur) = self.residual(k, x, mode, q, t, i_fix, d_fix)? else {
            return Ok(None);
        };
        let mut cost = 0.0;
        for &ri in &cur.r {
            cost += ri * ri;
        }
        let (lambda_start, lambda_floor) = if self.higher_order.get() {
            HIGHER_ORDER_DAMPING
        } else {
            FORK_DAMPING
        };
        let mut lambda = lambda_start;
        let mut it = 0;
        while it < 200 && cost > 1e-34 {
            let mut a = [[0.0_f64; 4]; 4];
            let mut g = [0.0_f64; 4];
            for (aa, (arow, ga)) in a.iter_mut().zip(g.iter_mut()).enumerate() {
                for (ji, &ri) in cur.j.iter().zip(&cur.r) {
                    *ga += at(ji, aa)? * ri;
                }
                for (bb, ab) in arow.iter_mut().enumerate() {
                    for ji in &cur.j {
                        *ab += at(ji, aa)? * at(ji, bb)?;
                    }
                }
            }
            let mut diag_max = 0.0;
            for (aa, arow) in a.iter().enumerate() {
                diag_max = smax(diag_max, at(arow, aa)?);
            }
            let mut stepped = false;
            let mut converged = false;
            let mut stalled = false;
            for _tries in 0..12 {
                let mut bm = a;
                let mut nb = [0.0_f64; 4];
                for (aa, (brow, nba)) in bm.iter_mut().zip(nb.iter_mut()).enumerate() {
                    let ad = at(&at(&a, aa)?, aa)?;
                    *at_mut(brow, aa)? += lambda * (ad + 1e-12 * diag_max) + 1e-30;
                    *nba = -at(&g, aa)?;
                }
                let Some(z) = Self::solve4(&bm, &nb)? else {
                    lambda *= 10.0;
                    continue;
                };
                let mut xt = [x[0] + z[0], x[1] + z[1], x[2] + z[2], x[3] + z[3]];
                self.clamp(&mut xt);
                let Some(trial) = self.residual(k, &xt, mode, q, t, i_fix, d_fix)? else {
                    lambda *= 10.0;
                    continue;
                };
                let mut cost_t = 0.0;
                for &ri in &trial.r {
                    cost_t += ri * ri;
                }
                if cost_t < cost {
                    let step = (xt[0] - x[0]).abs()
                        + (xt[1] - x[1]).abs()
                        + (xt[2] - x[2]).abs()
                        + (xt[3] - x[3]).abs();
                    let ratio = cost_t / cost;
                    *x = xt;
                    cur = trial;
                    cost = cost_t;
                    // Not the fork's (T-4885): a solve settling on a minimum where the
                    // surfaces do not meet cuts the cost by a near-constant ratio per step
                    // and runs all 200 iterations (about 330 residual evaluations) to be
                    // refused. Once the cost, cut at this step's ratio for every iteration
                    // left, still stays above `STALL_MARGIN` times the largest cost a point
                    // the judge accepts can have, the solve stops.
                    if ratio > STALL_RATIO && it >= STALL_MIN_ITS {
                        let left = 200 - it - 1;
                        let reach =
                            cost * det::powi(ratio, i32::try_from(left).unwrap_or(i32::MAX));
                        if reach > STALL_MARGIN * self.accepted_cost(&cur.e, mode, i_fix, d_fix)? {
                            stalled = true;
                            break;
                        }
                    }
                    lambda = smax(lambda / 4.0, lambda_floor);
                    stepped = true;
                    if step < 1e-15 {
                        converged = true;
                    }
                    break;
                }
                lambda *= 8.0;
            }
            if !stepped || converged || stalled {
                break;
            }
            it += 1;
        }

        // judge
        let [e0, e1] = cur.e;
        let gap = len(e0.p - e1.p);
        let dn = e0.n - e1.n * self.sign;
        if gap > CONTACT_GAP * self.tol {
            return Ok(None);
        }
        if self.tangent && len(dn) > 1e-8 {
            return Ok(None);
        }
        if mode.plane() && (e0.p - q).dot(t).abs() > 0.1 * self.tol {
            return Ok(None);
        }
        if mode.fix() {
            let i = i_fix.ok_or_else(oob)?;
            if (at(x, i)? - d_fix).abs() > 1e-9 * (1.0 + d_fix.abs()) {
                return Ok(None);
            }
        }
        if let Some((i2, d2)) = self.fix2.get() {
            if (at(x, i2)? - d2).abs() > 1e-9 * (1.0 + d2.abs()) {
                return Ok(None);
            }
        }
        Ok(Some(TcPt {
            x: *x,
            p: (e0.p + e1.p) * 0.5,
            n: e0.n,
            n2: e1.n,
            gap,
            ang: det::asin(smin(1.0, len(e0.n.cross(e1.n)))),
        }))
    }

    /// The largest cost [`Self::solve`]'s residual can have at a point its judge accepts:
    /// a gap of a tenth of the tolerance, normals `1e-8` apart (weighted by `l`), in plane
    /// mode the first point a tenth of the tolerance off the plane and the second that plus
    /// the gap, and each held parameter `1e-9` relative off its value, weighted by its
    /// partial at `e`.
    ///
    /// # Errors
    ///
    /// An index out of range.
    fn accepted_cost(
        &self,
        e: &[TcSrfEval; 2],
        mode: SolveMode,
        i_fix: Option<usize>,
        d_fix: f64,
    ) -> Result<f64> {
        let gap = CONTACT_GAP * self.tol;
        let mut c = gap * gap;
        if self.tangent {
            let dn = self.l * 1e-8;
            c += dn * dn;
        }
        if mode.plane() {
            c += gap * gap + (2.0 * gap) * (2.0 * gap);
        }
        let mut fix_cost = |i: usize, d: f64| {
            let r = smax(len(Self::fix_partial(e, i)), 1e-12) * 1e-9 * (1.0 + d.abs());
            c += r * r;
        };
        if mode.fix() {
            fix_cost(i_fix.ok_or_else(oob)?, d_fix);
        }
        if let Some((i2, d2)) = self.fix2.get() {
            fix_cost(i2, d2);
        }
        Ok(c)
    }

    /// `DropDir`: a 3D tangent vector dropped into both parameter spaces; `None` where
    /// a surface cannot be evaluated or its first fundamental form is singular.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from the evaluations.
    pub fn drop_dir(&self, k: &Kernel, x: &[f64; 4], t: Vec3) -> Result<Option<[f64; 4]>> {
        let mut duv = [0.0_f64; 4];
        for s in 0..2 {
            let Some(e) = self.eval(k, s, at(x, 2 * s)?, at(x, 2 * s + 1)?)? else {
                return Ok(None);
            };
            let a = e.su.dot(e.su);
            let b = e.su.dot(e.sv);
            let c = e.sv.dot(e.sv);
            let p = e.su.dot(t);
            let q = e.sv.dot(t);
            let det = a * c - b * b;
            if det.abs() <= 1e-300 || det.is_nan() {
                return Ok(None);
            }
            *at_mut(&mut duv, 2 * s)? = (c * p - b * q) / det;
            *at_mut(&mut duv, 2 * s + 1)? = (-b * p + a * q) / det;
        }
        Ok(Some(duv))
    }

    /// `ExitFraction`: the largest `t` in `[0, 1]` with `x + t dx` inside both domains,
    /// and the parameter and bound that limit it.
    fn exit_fraction(&self, x: &[f64; 4], dx: &[f64; 4]) -> Result<(f64, Option<(usize, f64)>)> {
        let mut t = 1.0;
        let mut fix = None;
        for (s, dom) in self.domains.iter().enumerate() {
            let lo = [dom.min().x, dom.min().y];
            let hi = [dom.max().x, dom.max().y];
            for kk in 0..2 {
                let i = 2 * s + kk;
                let (xi, dxi) = (at(x, i)?, at(dx, i)?);
                let (lok, hik) = (at(&lo, kk)?, at(&hi, kk)?);
                if xi + dxi > hik && dxi > 0.0 {
                    let f = (hik - xi) / dxi;
                    if f < t {
                        t = smax(f, 0.0);
                        fix = Some((i, hik));
                    }
                }
                if xi + dxi < lok && dxi < 0.0 {
                    let f = (lok - xi) / dxi;
                    if f < t {
                        t = smax(f, 0.0);
                        fix = Some((i, lok));
                    }
                }
            }
        }
        Ok((t, fix))
    }

    /// `Step`: one predictor/corrector step from `from` along `t` with step `h`:
    /// 1 a point found, 2 an end point on a domain boundary found, 3 on the boundary
    /// heading out, 0 failed.
    ///
    /// Not the fork's (#31011): a predictor that leaves the domain from a point within
    /// the tolerance, in space, of a bound, to a point no further than the tolerance
    /// past it, runs along the bound within the tolerance and does not cross it. Its
    /// component across the bound is dropped and the parameter stays free in the solve,
    /// which keeps it where the contact is. The fork looked for an end point on the
    /// bound, which is refused when the contact lies beside the bound, and the march
    /// halved its step until the predictor stayed inside (a screwed frustum's groove:
    /// 2 300 steps of 1.3e-4 for a contact 1.2 long). A predictor that leaves by more
    /// than the tolerance still ends on the bound.
    fn step(&self, k: &Kernel, from: &TcPt, t: Vec3, h: f64) -> Result<(i32, Option<TcPt>)> {
        let Some(duv) = self.drop_dir(k, &from.x, t)? else {
            return Ok((0, None));
        };
        let mut dx = [h * duv[0], h * duv[1], h * duv[2], h * duv[3]];
        // a curve running along a domain boundary (an edge of one surface lying
        // on the other) keeps that parameter on the boundary
        let mut along: Option<(usize, f64)> = None;
        let mut along2: Option<(usize, f64)> = None;
        for i in 0..4 {
            let ls = i / 2;
            let dom = self.domains.get(ls).ok_or_else(oob)?;
            let (lo, hi) = if i % 2 == 1 {
                (dom.min().y, dom.max().y)
            } else {
                (dom.min().x, dom.max().x)
            };
            let eps = 1e-10 * (1.0 + hi - lo);
            let (xi, dxi) = (at(&from.x, i)?, at(&dx, i)?);
            let out = (xi >= hi - eps && dxi > 0.0) || (xi <= lo + eps && dxi < 0.0);
            if !out {
                let past = if dxi > 0.0 {
                    xi + dxi - hi
                } else {
                    lo - xi - dxi
                };
                if past > 0.0 {
                    let Some(e) =
                        self.eval(k, ls, at(&from.x, 2 * ls)?, at(&from.x, 2 * ls + 1)?)?
                    else {
                        return Ok((0, None));
                    };
                    let gap = if dxi > 0.0 { hi - xi } else { xi - lo };
                    let across = len(if i % 2 == 1 { e.sv } else { e.su });
                    if across * gap <= self.tol && across * past <= self.tol {
                        *at_mut(&mut dx, i)? = 0.0;
                    }
                }
                continue;
            }
            let (d0, d1) = (at(&dx, 2 * ls)?, at(&dx, 2 * ls + 1)?);
            let dl = (d0 * d0 + d1 * d1).sqrt();
            if dxi.abs() > 0.2 * dl || along2.is_some() {
                return Ok((3, None)); // on the boundary heading out
            }
            let bound = if dxi > 0.0 { hi } else { lo };
            if along.is_some() {
                along2 = Some((i, bound));
            } else {
                along = Some((i, bound));
            }
            *at_mut(&mut dx, i)? = 0.0;
        }
        // holds the second boundary parameter in the solves below
        self.fix2.set(along2);
        let _guard = Fix2Guard { cell: &self.fix2 };
        let (f, fix) = self.exit_fraction(&from.x, &dx)?;
        if let Some((i_fix, d_fix)) = fix {
            if f * h < 1e-3 * self.tol {
                return Ok((3, None)); // already on the boundary heading out
            }
            let mut xg = [
                from.x[0] + f * dx[0],
                from.x[1] + f * dx[1],
                from.x[2] + f * dx[2],
                from.x[3] + f * dx[3],
            ];
            *at_mut(&mut xg, i_fix)? = d_fix;
            if along.is_some() && along2.is_none() {
                self.fix2.set(along);
            }
            if let Some(end) = self.solve(
                k,
                &mut xg,
                SolveMode::Fix,
                Vec3::ZERO,
                Vec3::ZERO,
                Some(i_fix),
                d_fix,
            )? {
                let dp = end.p - from.p;
                let d_len = len(dp);
                if d_len < 1e-3 * self.tol {
                    return Ok((3, None));
                }
                if dp.dot(t) > 0.7 * d_len && d_len < 2.0 * f * h + 10.0 * self.tol {
                    return Ok((2, Some(end)));
                }
            }
            return Ok((0, None));
        }
        let mut xg = [
            from.x[0] + dx[0],
            from.x[1] + dx[1],
            from.x[2] + dx[2],
            from.x[3] + dx[3],
        ];
        let q = from.p + t * h;
        let next = match along {
            Some((i_along, d_along)) => self.solve(
                k,
                &mut xg,
                SolveMode::PlaneFix,
                q,
                t,
                Some(i_along),
                d_along,
            )?,
            None => self.solve(k, &mut xg, SolveMode::Plane, q, t, None, 0.0)?,
        };
        let Some(next) = next else {
            return Ok((0, None));
        };
        let dp = next.p - from.p;
        if len(next.p - q) > 0.3 * h {
            return Ok((0, None));
        }
        if dp.dot(t) < 0.9 * len(dp) {
            return Ok((0, None));
        }
        Ok((1, Some(next)))
    }

    /// `SolveNode`: the contact point (normals parallel) near a point of a crossing
    /// curve.
    fn solve_node(&self, k: &Kernel, from: &TcPt) -> Result<Option<TcPt>> {
        let mut tr = self.clone();
        tr.tangent = true;
        tr.sign = if from.n.dot(from.n2) < 0.0 { -1.0 } else { 1.0 };
        let mut x = from.x;
        tr.solve(
            k,
            &mut x,
            SolveMode::Free,
            Vec3::ZERO,
            Vec3::ZERO,
            None,
            0.0,
        )
    }

    /// Not the fork's (solidcraft#41868): whether the step from `cur` to `nxt`, on two sides of
    /// which `n1 x n2` runs opposite ways, goes over a point where two branches meet: a contact
    /// ([`Self::solve_node`]) on the step. The sine between the normals falls evenly to 0 there and
    /// rises again, so the contact is looked for from where it is 0 on the line between the two; from
    /// `cur` it is seldom found. Two branches that pass each other a hair apart have a point with
    /// parallel normals between them too, and there the surfaces do not meet ([`Self::meets`]).
    ///
    /// Only a second try of an operation steps over it ([`Self::steps_over`]).
    ///
    /// The contact is not one of the march's nodes: with those of a loft's walls moved in added to
    /// them, the curves traced from each got its Shell refused, as the small steps did.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from the evaluations.
    fn branches_meet_between(&self, k: &Kernel, cur: &TcPt, nxt: &TcPt) -> Result<bool> {
        let (before, after) = (len(cur.n.cross(cur.n2)), len(nxt.n.cross(nxt.n2)));
        let share = before / (before + after);
        let mut from = *cur;
        for (x, end) in from.x.iter_mut().zip(nxt.x) {
            *x += (end - *x) * share;
        }
        let Some(m) = self.solve_node(k, &from)? else {
            return Ok(false);
        };
        let step = len(nxt.p - cur.p);
        Ok(len(m.p - cur.p) <= step
            && len(m.p - nxt.p) <= step
            && self.meets(k, &m.x)? != Some(false))
    }

    /// Whether the march is to go on over the step from `cur` to `nxt`, which its direction says left
    /// the branch: only where two branches meet on it ([`Self::branches_meet_between`]) and the
    /// operation is made again to step over such points ([`crate::kernel::Meetings`]). By default the
    /// step is halved there as at any other, and that is noted, once for the operation: a failure to
    /// tell whether the branches meet is then no failure of the march.
    ///
    /// # Errors
    ///
    /// Stepping over: those of [`Self::branches_meet_between`].
    fn steps_over(&self, k: &Kernel, cur: &TcPt, nxt: &TcPt) -> Result<bool> {
        let meetings = k.contact_readings().meetings();
        if meetings.are_stepped_over() {
            return self.branches_meet_between(k, cur, nxt);
        }
        if !meetings.turned_aside() && matches!(self.branches_meet_between(k, cur, nxt), Ok(true)) {
            meetings.note_turned_aside();
        }
        Ok(false)
    }

    /// `March`: marches from `p0` in direction `t0`, appending the points (not `p0`)
    /// to `pts`; `true` when the curve closed back onto `start`. In crossing mode
    /// (`tangent` false) with `nodes` (the fork's `m_pNodes`) the curve runs on
    /// through the contact points where it meets other branches, adding the ones it
    /// finds.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from the evaluations; [`SolidError::Cancelled`], polled
    /// at every step (not the fork's: the pass runs on every intersection, #18930).
    pub fn march(
        &self,
        k: &Kernel,
        p0: &TcPt,
        t0: Vec3,
        start: &TcPt,
        pts: &mut Vec<TcPt>,
        mut nodes: Option<&mut Vec<TcPt>>,
    ) -> Result<bool> {
        crate::profile::profile_scope!(k, "intersect::ssi::tangent_march");
        let h0 = 2e-3 * self.size;
        let h_max = 0.05 * self.size;
        let h_min = smax(1e-7 * self.size, 10.0 * self.tol);
        let mut h = h0;
        let mut cur = *p0;
        let mut t = t0;
        let mut travel = 0.0;
        let mut node_passes = 0;
        let mut cur_is_node = p0.ang < deg2rad(0.01);
        // whether a step has left its branch for the one beside it ([`crossing_way`])
        let mut beside = false;
        let mut iter = 0;
        while iter < 20000 && pts.len() < 5000 {
            k.check_cancelled(OP)?;
            iter += 1;
            crate::profile::profile_count!(k, MarchSteps, 1);
            let (res, nxt) = self.step(k, &cur, t, h)?;
            if res == 3 {
                return Ok(false);
            }
            let Some(nxt) = nxt.filter(|_| res != 0) else {
                h *= 0.5;
                if h < h_min {
                    return Ok(false);
                }
                continue;
            };
            let dp = nxt.p - cur.p;
            let d_len = len(dp);
            if d_len < 1e-3 * self.tol {
                return Ok(false);
            }
            let c = dp * (1.0 / d_len);
            // the chord direction is close to the mean of the end tangents
            let tn = c * 2.0 - t;
            let tn = unit(tn - nxt.n * nxt.n.dot(tn));
            let d_cos = tn.dot(t);
            if d_cos < det::cos(deg2rad(6.0)) && h > h_min {
                h *= 0.5;
                continue;
            }
            // crossing curves pass through the contact points where they meet other
            // branches: the curve continues along the branch leaving the node in the
            // arrival direction (and ends there when no branch does)
            if let (false, Some(nodes)) = (self.tangent, nodes.as_deref_mut()) {
                let mut at_node: Option<TcPt> = None;
                for r_m in nodes.iter() {
                    if at_node.is_some() {
                        break;
                    }
                    if len(r_m.p - cur.p) < 10.0 * self.tol {
                        continue; // just left it
                    }
                    let dm = r_m.p - cur.p;
                    let dd = len(dm);
                    if dd <= 1.05 * d_len + 10.0 * self.tol && dm.dot(t) > 0.5 * dd {
                        // the node in this curve's parameter chart (periodic seams)
                        let Some(m) = self.solve_node(k, &cur)? else {
                            return Ok(false);
                        };
                        if len(m.p - r_m.p) > 100.0 * self.tol {
                            return Ok(false);
                        }
                        at_node = Some(m);
                        pts.push(m);
                    }
                }
                if at_node.is_none() && !cur_is_node && pts.len() >= 2 {
                    let a = at(pts, pts.len() - 2)?.ang;
                    let b = cur.ang;
                    let cc = nxt.ang;
                    if b < a && b <= cc && b < deg2rad(3.0) {
                        if let Some(m) = self.solve_node(k, &cur)? {
                            // a node is where the surfaces meet (#18930)
                            if len(m.p - cur.p) < 2.0 * d_len && self.meets(k, &m.x)? != Some(false)
                            {
                                if (m.p - cur.p).dot(t) > 0.0 {
                                    pts.push(m);
                                } else if let Some(last) = pts.last_mut() {
                                    *last = m;
                                }
                                let mut known = false;
                                for node in nodes.iter() {
                                    if len(node.p - m.p) < 100.0 * self.tol {
                                        known = true;
                                    }
                                }
                                if !known {
                                    nodes.push(m);
                                }
                                at_node = Some(m);
                            }
                        }
                    }
                }
                if let Some(m) = at_node {
                    let back = if pts.len() >= 2 { pts.len() - 2 } else { 0 };
                    let mut t_in = unit(m.p - at(pts, back)?.p);
                    if pts.len() < 2 {
                        t_in = t;
                    }
                    if len(m.p - start.p) < 100.0 * self.tol && t_in.dot(t0) > 0.5 {
                        // closed through the start node
                        if let Some(last) = pts.last_mut() {
                            *last = *start;
                        }
                        return Ok(true);
                    }
                    node_passes += 1;
                    if node_passes > 20 {
                        return Ok(false);
                    }
                    let mut out = Vec::new();
                    if self.probe(k, &m, &mut out)? < 0 {
                        return Ok(false);
                    }
                    let mut best = det::cos(deg2rad(45.0));
                    let mut cont = false;
                    for o in &out {
                        if o.dot(t_in) > best {
                            best = o.dot(t_in);
                            t = *o;
                            cont = true;
                        }
                    }
                    if !cont {
                        return Ok(false);
                    }
                    travel += len(m.p - cur.p);
                    cur = m;
                    h = h0;
                    cur_is_node = true;
                    continue;
                }
            }
            // Not the fork's (solidcraft#38652): a crossing curve's direction is known, and a step
            // that left its branch for the one beside it is seen by it. The march goes on by it
            // only from the first such step: elsewhere its points stay the fork's. Where two
            // branches meet the direction turns about on each of them: a second try of the
            // operation goes on over such a point (solidcraft#41868).
            let mut heading = tn;
            if let (false, Some(way)) = (self.tangent, crossing_way(&nxt)) {
                let side = |way: Vec3, t: Vec3| if way.dot(t) < 0.0 { -1.0 } else { 1.0 };
                let ahead = side(way, tn);
                let came = crossing_way(&cur).filter(|_| !cur_is_node);
                if h > h_min
                    && came.is_some_and(|w| side(w, t) * ahead < 0.0)
                    && !self.steps_over(k, &cur, &nxt)?
                {
                    h *= 0.5;
                    beside = true;
                    continue;
                }
                if beside {
                    heading = way * ahead;
                }
            }
            // closing back onto the start point
            if res == 1 && pts.len() >= 3 && travel > 4.0 * h {
                let ds = start.p - cur.p;
                let dist = len(ds);
                if dist < 1.5 * h && ds.dot(t) > 0.5 * dist {
                    pts.push(*start);
                    return Ok(true);
                }
            }
            pts.push(nxt);
            travel += d_len;
            if res == 2 {
                return Ok(false);
            }
            cur = nxt;
            cur_is_node = false;
            t = heading;
            if d_cos > det::cos(deg2rad(1.5)) {
                h = smin(h * 1.5, h_max);
            }
        }
        Ok(false)
    }

    /// One pass of [`Self::probe`] at radius `r`: the contact found along each of the
    /// probe's directions into `hits`, and whether three neighbouring directions found it
    /// along themselves (the surfaces read as coincident around `p`).
    ///
    /// # Errors
    ///
    /// Those of the evaluations and the solves.
    fn probe_pass(
        &self,
        k: &Kernel,
        p: &TcPt,
        e1: Vec3,
        e2: Vec3,
        r: f64,
        hits: &mut Vec<Vec3>,
    ) -> Result<bool> {
        let n = p.n;
        hits.clear();
        // whether the contact found in each direction lies along it
        let mut along = [false; PROBE_DIRS as usize];
        let cos_half_step = det::cos(PI / f64::from(PROBE_DIRS));
        for (jj, along_jj) in (0..PROBE_DIRS).zip(along.iter_mut()) {
            let th = 2.0 * PI * f64::from(jj) / f64::from(PROBE_DIRS);
            let d = e1 * det::cos(th) + e2 * det::sin(th);
            let Some(duv) = self.drop_dir(k, &p.x, d)? else {
                continue;
            };
            let mut xg = [
                p.x[0] + r * duv[0],
                p.x[1] + r * duv[1],
                p.x[2] + r * duv[2],
                p.x[3] + r * duv[3],
            ];
            let q_pt = p.p + d * r;
            let Some(q) = self.solve(k, &mut xg, SolveMode::Plane, q_pt, d, None, 0.0)? else {
                continue;
            };
            let off = len(q.p - q_pt);
            if off > 0.35 * r {
                continue;
            }
            // a point where the surfaces are only within tolerance of each other is on
            // no crossing to continue along (#18930)
            if !self.tangent && self.meets(k, &q.x)? == Some(false) {
                continue;
            }
            let h = q.p - p.p;
            let h_t = h - n * n.dot(h);
            *along_jj = h_t.dot(d) > cos_half_step * len(h_t);
            hits.push(unit(h));
        }
        Ok(along
            .iter()
            .zip(along.iter().cycle().skip(1))
            .zip(along.iter().cycle().skip(2))
            .any(|((&a, &b), &c)| a && b && c))
    }

    /// Not the fork's (#33606): whether the contact around `p`, where every direction reads as
    /// coincident, is read as a line along which the surfaces touch. Surfaces that do not part
    /// within `r` ([`Self::parts_within`]) coincide. Where they do, the kernel's
    /// [`ContactReading`] decides; [`ContactReading::Measured`] by
    /// [`Self::touches_in_higher_order`], and notes the answer.
    ///
    /// # Errors
    ///
    /// [`SolidError::Cancelled`] (and `OutOfFuel`) from the evaluations and the drops.
    fn reads_as_touching(&self, k: &Kernel, p: &TcPt, e1: Vec3, e2: Vec3, r: f64) -> Result<bool> {
        if !self.parts_within(k, p, e1, e2, r)? {
            return Ok(false);
        }
        let contacts = k.contact_readings();
        match contacts.reading() {
            ContactReading::Coincident => Ok(false),
            ContactReading::Touching => Ok(true),
            ContactReading::Measured
            | ContactReading::Exact
            | ContactReading::Between
            | ContactReading::CrossedStrips => {
                let touching = self.touches_in_higher_order(k, p, e1, e2, r)?;
                contacts.note(touching);
                Ok(touching)
            }
        }
    }

    /// Not the fork's (#33606): whether the first surface, stepped from `p` by `r` both ways
    /// along some direction of the plane of `e1` and `e2` (unit, across the normal), lies
    /// farther than the tolerance from the second surface on both sides.
    ///
    /// # Errors
    ///
    /// [`SolidError::Cancelled`] (and `OutOfFuel`) from the evaluations and the drops.
    fn parts_within(&self, k: &Kernel, p: &TcPt, e1: Vec3, e2: Vec3, r: f64) -> Result<bool> {
        for d in probe_lines(e1, e2) {
            if self.gaps_beside(k, p, d, r, self.tol)?.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Not the fork's (#36480): the signed gaps ([`Self::gap_along`]) at `r` from `p` along `d`
    /// and against it, where both are larger than `least`.
    ///
    /// # Errors
    ///
    /// [`SolidError::Cancelled`] (and `OutOfFuel`) from the evaluations and the drops.
    fn gaps_beside(
        &self,
        k: &Kernel,
        p: &TcPt,
        d: Vec3,
        r: f64,
        least: f64,
    ) -> Result<Option<(f64, f64)>> {
        let beyond = |g: &f64| g.abs() > least;
        let Some(ahead) = self.gap_along(k, p, d, r)?.filter(beyond) else {
            return Ok(None);
        };
        let behind = self.gap_along(k, p, d * -1.0, r)?.filter(beyond);
        Ok(behind.map(|behind| (ahead, behind)))
    }

    /// Not the fork's (#33606): whether the surfaces touch around `p` in a contact of higher
    /// order, from their gaps at `r`, `r / 4` and `r / 16` both ways along some direction of
    /// the plane of `e1` and `e2` (unit, across the normal). At such a contact the gap passes
    /// the tolerance within `r` on both sides, falls towards `p` at least as the distance to
    /// the power 2.5 (equal curvatures leave the third power or a higher one), and the
    /// surfaces meet once across it. Surfaces that coincide around `p` and part farther out (a
    /// spline that runs along a plane for some spans and then leaves it, #36480) pass the
    /// tolerance within `r` too, but meet all across the coincident region
    /// ([`Self::meets_twice`]); of a surface fitted to the other within the tolerance the gap
    /// does not fall. A surface that goes through the other, on one side of it ahead and on the
    /// other side behind, crosses it once however flat it runs on the way, so it reads as a
    /// line too. Only steps that stay inside the first surface's domain and drop inside
    /// the second's count: a step past the end of a coincident region parts from it on one
    /// side, at the edge of a domain.
    ///
    /// # Errors
    ///
    /// [`SolidError::Cancelled`] (and `OutOfFuel`) from the evaluations and the drops.
    fn touches_in_higher_order(
        &self,
        k: &Kernel,
        p: &TcPt,
        e1: Vec3,
        e2: Vec3,
        r: f64,
    ) -> Result<bool> {
        // the rounding of a gap between two points of the model's size
        let floor = gamma(64) * (len(p.p) + self.size);
        for d in probe_lines(e1, e2) {
            // the products of the two sides' gaps, from the farthest pair to the nearest
            let Some((ahead, behind)) = self.gaps_beside(k, p, d, r, self.tol)? else {
                continue;
            };
            let far = ahead * behind;
            if far < 0.0 {
                return Ok(true);
            }
            let Some((ahead, behind)) = self.gaps_beside(k, p, d, r / 4.0, floor)? else {
                continue;
            };
            let mid = (ahead * behind).abs();
            let Some((ahead, behind)) = self.gaps_beside(k, p, d, r / 16.0, floor)? else {
                continue;
            };
            let near = (ahead * behind).abs();
            // the gap's fall from `r` to `r / 4` and on to `r / 16`, the mean of the two sides,
            // so that a point a little off the contact changes it only in the second degree
            let (outer, inner) = ((mid / far).sqrt(), (near / mid).sqrt());
            // (4^-2.5: the third power falls to 1/64)
            if inner >= 1.0 / 32.0 {
                continue;
            }
            // Towards the edge of a coincident region the fall steepens without bound; at a
            // contact it settles at one power, up to three powers steeper than farther out
            // being taken for that.
            let steeper = outer / inner;
            let fall = smax(outer, inner);
            let foretold = near.sqrt() * fall;
            return Ok(if foretold > 1e3 * floor {
                steeper < 64.0 && !self.meets_twice(k, p, d, r / 64.0, foretold, fall, floor)?
            } else {
                // too near rounding to look closer: one power all the way, within a quarter
                steeper < std::f64::consts::SQRT_2
            });
        }
        Ok(false)
    }

    /// Not the fork's (#36480): whether the surfaces meet at more than one point of the line
    /// through `p` along `d`, within `s` of `p`: a coincident region about that narrow, where
    /// a contact along a curve meets that line once. The points are `p` and those at `s`,
    /// `s / 4` and so on both ways, as long as the gap `foretold` there (at `s`, falling by
    /// `fall` at each step) is well above `floor`, its rounding. The surfaces meet where the
    /// gap is within `floor`.
    ///
    /// # Errors
    ///
    /// [`SolidError::Cancelled`] (and `OutOfFuel`) from the evaluations and the drops.
    fn meets_twice(
        &self,
        k: &Kernel,
        p: &TcPt,
        d: Vec3,
        mut s: f64,
        mut foretold: f64,
        fall: f64,
        floor: f64,
    ) -> Result<bool> {
        let meets = |s: f64| -> Result<usize> {
            Ok(usize::from(
                self.gap_along(k, p, d, s)?
                    .is_some_and(|g| g.abs() <= floor),
            ))
        };
        let mut met = meets(0.0)?;
        while met < 2 && foretold > 1e3 * floor {
            met += meets(s)? + meets(-s)?;
            s /= 4.0;
            foretold *= fall;
        }
        Ok(met >= 2)
    }

    /// Not the fork's (#33606): for [`Self::touches_in_higher_order`], how far the first
    /// surface stepped from `p` by `r` along `d` lies from the second, negative on the side
    /// against the normal at `p`; `None` where the step
    /// leaves the first surface's domain, its point or drop cannot be made, or the drop lands
    /// on the second surface's domain edge, or an evaluation or the drop fails (main's probe
    /// read the point as coincident without them, #35153).
    ///
    /// # Errors
    ///
    /// [`SolidError::Cancelled`] (and `OutOfFuel`) from the evaluations and the drops; every
    /// other error reads as `None`.
    fn gap_along(&self, k: &Kernel, p: &TcPt, d: Vec3, r: f64) -> Result<Option<f64>> {
        let (Some(&first), Some(other), Some(&dom_a), Some(&dom_b)) = (
            self.surfaces.first(),
            self.surfaces.get(1),
            self.domains.first(),
            self.domains.get(1),
        ) else {
            return Ok(None);
        };
        let Some(duv) = unless_cancelled(self.drop_dir(k, &p.x, d))?.flatten() else {
            return Ok(None);
        };
        let uv = Point2::new(p.x[0] + r * duv[0], p.x[1] + r * duv[1]);
        if !dom_a.contains_point(uv, 0.0) {
            return Ok(None);
        }
        let Some(q) = unless_cancelled(first.evaluate_point(k, uv))? else {
            return Ok(None);
        };
        let Some(drop) =
            unless_cancelled(other.drop_point::<crate::surface::surface::p4::NoObject>(
                k,
                q,
                &dom_b,
                &crate::surface::surface::p5::DropPointOptions::default(),
            ))?
        else {
            return Ok(None);
        };
        let edge = 1e-9 * dom_b.max_dimension();
        if !drop.success || dom_b.is_point_on_boundary(drop.result_uv, edge).0 {
            return Ok(None);
        }
        let Some(foot) = unless_cancelled(other.evaluate_point(k, drop.result_uv))? else {
            return Ok(None);
        };
        Ok(Some(if (q - foot).dot(p.n) < 0.0 {
            -drop.gap
        } else {
            drop.gap
        }))
    }

    /// `Probe`: the tangent-plane directions in which the contact continues from `p`
    /// (24 directions on a circle of radius `2e-3` model sizes, clustered within 30
    /// degrees) into `dirs`; their number, or -1 when the surfaces coincide around `p`.
    /// None at a degenerate point of either parametrization.
    ///
    /// Not the fork's test (#18930): the surfaces coincide when three neighbouring
    /// directions each find the contact along themselves, within half the angle between
    /// two directions, measured in the tangent plane. A tangential curve gives a contact
    /// along a direction only where it runs within that half angle, so one direction on
    /// each side of `p` per curve through it; three neighbours need three curves through
    /// `p` within 30 degrees of each other. A coincident region gives one in every
    /// direction that stays in both domains: three neighbours wherever the region's
    /// corner at `p` is at least 45 degrees wide in the tangent plane (a right-angled
    /// domain corner holds seven). The fork asked for a contact exactly at the probe
    /// point (`num_exact >= 5`), which lies in the tangent plane and misses a surface
    /// curved by more than `0.02 / r`, or for more than half the directions (`hits >
    /// 12`), which a contact on a domain edge or corner cannot have. Both tests judge
    /// from 24 sampled directions, not from a certificate; the crossing mode
    /// (`tangent` false) uses the same test.
    ///
    /// Not the fork's either (#18930): in the crossing mode a direction's solution counts
    /// only where the surfaces meet ([`Self::meets`]), not where they are only within
    /// tolerance of each other, as the fork's acceptance (a gap of a tenth of the
    /// tolerance) lets them. Two touching points closer than the probe's radius, with the
    /// surfaces within tolerance between them, gave the crossing mode three or four such
    /// directions; the contact became a node, and a crossing branch was traced through
    /// both points. A surface with no counted rounding bound is judged as the fork
    /// judges, and so is the tangential mode, whose solutions also have parallel normals
    /// and whose curves may lie within tolerance (a surface fitted to another).
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from the evaluations.
    pub fn probe(&self, k: &Kernel, p: &TcPt, dirs: &mut Vec<Vec3>) -> Result<i32> {
        dirs.clear();
        // at a degenerate point of either parametrization (a sphere's pole) the drop of a
        // direction into the parameters is not determined, so no direction can be judged
        // there (#18930): the probe of a pole on two coincident spheres found the contact
        // only along the one direction its parameters keep, and a tangential curve was
        // traced along the coincident region's boundary
        for s in 0..2 {
            if !self.regular_at(k, s, at(&p.x, 2 * s)?, at(&p.x, 2 * s + 1)?)? {
                return Ok(0);
            }
        }
        let n = p.n;
        let a = if n.x.abs() < 0.6 {
            Vec3::new(1.0, 0.0, 0.0)
        } else {
            Vec3::new(0.0, 1.0, 0.0)
        };
        let e1 = unit(a - n * n.dot(a));
        let e2 = n.cross(e1);
        // Not the fork's (#33606): a contact of higher order (a quartic touching a plane
        // along a line) keeps the surfaces within tolerance of each other a long way
        // across the curve, so at the first radius every direction finds a contact along
        // it and the point reads as coincident. A coincident region stays coincident at a
        // larger radius; a high-order contact does not: the radius grows fourfold, up to
        // three times, while the probe reads coincidence, where the surfaces' gap within the
        // largest radius is a high-order contact's ([`Self::reads_as_touching`]).
        let mut r = 2e-3 * self.size;
        let mut hits: Vec<Vec3> = Vec::new();
        let was_higher_order = self.higher_order.get();
        for attempt in 0..4 {
            let coincident = match self.probe_pass(k, p, e1, e2, r, &mut hits) {
                Ok(coincident) => coincident,
                // past the first radius the point already read as coincident, main's answer
                // (#35153): a pass that fails there keeps it, as any error but a cancellation
                Err(e) if attempt > 0 && !e.is_cancelled() => {
                    self.higher_order.set(was_higher_order);
                    return Ok(-1);
                }
                Err(e) => return Err(e),
            };
            if !coincident {
                break;
            }
            // a coincident region, even one narrower than the largest radius, has no gap that
            // grows from `p` in both directions; a contact of higher order has
            if attempt == 3 || (attempt == 0 && !self.reads_as_touching(k, p, e1, e2, 64.0 * r)?) {
                return Ok(-1);
            }
            self.higher_order.set(true);
            r *= 4.0;
        }
        // cluster
        let cos30 = det::cos(deg2rad(30.0));
        for hit in &hits {
            if !dirs.iter().any(|d| d.dot(*hit) > cos30) {
                dirs.push(*hit);
            }
        }
        i32::try_from(dirs.len()).map_err(|_| oob())
    }
}

/// The sine between the two normals below which the direction of their cross product is not read
/// ([`crossing_way`]), as the singular-point splits read it.
const BRANCH_SINE: f64 = 1e-6;

/// The direction of the crossing curve through `p`, `n1 x n2` (not the fork's; solidcraft#38652);
/// `None` where the surfaces are too near tangent to read it.
///
/// Along one branch the surfaces cross at an angle, so it never vanishes and keeps its side of the
/// way travelled, but for a point where another branch meets it: there it is 0 and changes sides
/// ([`TangentTracer::branches_meet_between`]). The branch next to it bounds the same strip of the
/// surfaces from its other side, and there it runs against the way travelled. Two cylinders of
/// nearly equal radius that touch on one side pass each other on the other side in two branches a
/// neck apart: a step longer than the neck went from one branch to the other, straight across it.
/// The direction the march otherwise goes on in, its last chord's turned on by as much again,
/// swings from side to side where a branch turns that tightly, and held the step at its least for
/// thousands of points.
fn crossing_way(p: &TcPt) -> Option<Vec3> {
    let c = p.n.cross(p.n2);
    (len(c) > BRANCH_SINE).then(|| unit(c))
}

/// Not the fork's (#18930): a bound on `|computed - exact|` of [`Plane::evaluate_point`]'s
/// point `p` (the evaluated point). Each coordinate is `o + (u su) x + (v sv) y` (`o`
/// the origin, `x`, `y` the unit axes, `su`, `sv` the uv scales): two products per
/// term and two sums, so within `gamma(4) (|o| + |u su x| + |v sv y|)`. The axes are
/// orthonormal, so `|u su|` and `|v sv|` are at most `|p - o|`, with room for `p`'s own
/// rounding; the coordinate bound times 2 (above `sqrt 3`) bounds the point.
fn plane_point_rounding(plane: &Plane, p: Vec3) -> f64 {
    let o = plane.position().origin();
    let o_max = o.x.abs().max(o.y.abs()).max(o.z.abs());
    let reach = len(p - o) * (1.0 + gamma(8)) + gamma(4) * o_max;
    2.0 * gamma(4) * (o_max + 2.0 * reach) * (1.0 + gamma(8))
}

/// `sm_TcUVDer`: the uv derivatives (per unit 3D arc length) at point `i` of a traced
/// curve: the exact tangent `tan[i]` dropped into both parameter planes, or the
/// finite difference one `fd[4 i ..]` where that is unreliable (degenerate
/// parametrisation at poles and corners).
///
/// # Errors
///
/// `InvalidInput` for an index past the arrays; [`SolidError::Unported`] from the
/// evaluations.
pub(crate) fn tc_uv_der(
    tr: &TangentTracer<'_>,
    k: &Kernel,
    c: &[TcPt],
    tan: &[Vec3],
    fd: &[f64],
    i: usize,
) -> Result<[f64; 4]> {
    let dropped = tr.drop_dir(k, &at(c, i)?.x, at(tan, i)?)?;
    let mut ok = dropped.is_some();
    let d = dropped.unwrap_or([0.0; 4]);
    for ls in 0..2 {
        if !ok {
            break;
        }
        let (d0, d1) = (at(&d, 2 * ls)?, at(&d, 2 * ls + 1)?);
        let de = (d0 * d0 + d1 * d1).sqrt();
        let (f0, f1) = (at(fd, 4 * i + 2 * ls)?, at(fd, 4 * i + 2 * ls + 1)?);
        let df = (f0 * f0 + f1 * f1).sqrt();
        let fine = de <= 2.0 * df + 1e-12;
        if !fine {
            ok = false;
        }
    }
    let mut duv = [0.0; 4];
    for (a, slot) in duv.iter_mut().enumerate() {
        *slot = if ok { at(&d, a)? } else { at(fd, 4 * i + a)? };
    }
    Ok(duv)
}

/// `sm_TcPolyDist`: the distance from `x` to the polyline of `poly`, the segment it
/// is nearest and the parameter on that segment.
#[must_use]
pub(crate) fn tc_poly_dist(x: Vec3, poly: &[TcPt]) -> (f64, usize, f64) {
    if let [only] = poly {
        return (len(x - only.p), 0, 0.0);
    }
    let mut best = (BIG_DOUBLE, 0, 0.0);
    for (i, seg) in poly.windows(2).enumerate() {
        let [p0, p1] = seg else {
            continue;
        };
        let a = p0.p;
        let d = p1.p - a;
        let dd = d.dot(d);
        let t = if dd > 0.0 { (x - a).dot(d) / dd } else { 0.0 };
        let t = smax(0.0, smin(1.0, t));
        let dist = len(x - (a + d * t));
        if dist < best.0 {
            best = (dist, i, t);
        }
    }
    best
}

/// `sm_TcNearPoly`: whether `x` is on a traced curve: within `tol` of its polyline,
/// allowing for the chord error of its spans (a span turns by a few degrees at most).
#[must_use]
pub(crate) fn tc_near_poly(x: Vec3, poly: &[TcPt], tol: f64) -> bool {
    if let [only] = poly {
        return len(x - only.p) < tol;
    }
    for seg in poly.windows(2) {
        let [p0, p1] = seg else {
            continue;
        };
        let a = p0.p;
        let d = p1.p - a;
        let dd = d.dot(d);
        let t = if dd > 0.0 { (x - a).dot(d) / dd } else { 0.0 };
        let t = smax(0.0, smin(1.0, t));
        if len(x - (a + d * t)) < smax(tol, 0.02 * dd.sqrt()) {
            return true;
        }
    }
    false
}

/// `sm_TcTangents`: the unit tangents of the polyline of `c` by the derivative of the
/// parabola through three neighbours (across the closure for a closed curve), and
/// the uv derivatives the same way (`pOptUVDer`, four per point).
///
/// # Errors
///
/// `InvalidInput` for a curve of fewer than three points that is not two (the fork
/// reads past its points).
pub(crate) fn tc_tangents(c: &[TcPt], closed: bool) -> Result<(Vec<Vec3>, Vec<f64>)> {
    let n = c.len();
    let mut tan = vec![Vec3::ZERO; n];
    let mut fd = vec![0.0; 4 * n];
    let mut s = vec![0.0; n];
    for i in 1..n {
        *at_mut(&mut s, i)? = at(&s, i - 1)? + len(at(c, i)?.p - at(c, i - 1)?.p);
    }
    if n == 2 {
        let t = unit(at(c, 1)?.p - at(c, 0)?.p);
        *at_mut(&mut tan, 0)? = t;
        *at_mut(&mut tan, 1)? = t;
        let s1 = at(&s, 1)?;
        if s1 > 0.0 {
            for a in 0..4 {
                let v = (at(&at(c, 1)?.x, a)? - at(&at(c, 0)?.x, a)?) / s1;
                *at_mut(&mut fd, a)? = v;
                *at_mut(&mut fd, 4 + a)? = v;
            }
        }
        return Ok((tan, fd));
    }
    for i in 0..n {
        let (ja, jb, jc, ta, tb, tc, t);
        if closed && n > 3 && (i == 0 || i == n - 1) {
            ja = n - 2;
            jb = 0;
            jc = 1;
            ta = -(at(&s, n - 1)? - at(&s, n - 2)?);
            tb = 0.0;
            tc = at(&s, 1)?;
            t = 0.0;
        } else {
            let i0 = if i == 0 {
                0
            } else if i == n - 1 {
                n.checked_sub(3).ok_or_else(oob)?
            } else {
                i - 1
            };
            ja = i0;
            jb = i0 + 1;
            jc = i0 + 2;
            ta = at(&s, i0)?;
            tb = at(&s, i0 + 1)?;
            tc = at(&s, i0 + 2)?;
            t = at(&s, i)?;
        }
        let (pa, pb, pc) = (at(c, ja)?, at(c, jb)?, at(c, jc)?);
        let w0 = ((t - tb) + (t - tc)) / ((ta - tb) * (ta - tc));
        let w1 = ((t - ta) + (t - tc)) / ((tb - ta) * (tb - tc));
        let w2 = ((t - ta) + (t - tb)) / ((tc - ta) * (tc - tb));
        *at_mut(&mut tan, i)? = unit(pa.p * w0 + pb.p * w1 + pc.p * w2);
        for a in 0..4 {
            *at_mut(&mut fd, 4 * i + a)? =
                at(&pa.x, a)? * w0 + at(&pb.x, a)? * w1 + at(&pc.x, a)? * w2;
        }
    }
    Ok((tan, fd))
}

/// Unit directions of the plane of `e1` and `e2`, one for each line through a point that
/// [`TangentTracer::probe`] looks along.
fn probe_lines(e1: Vec3, e2: Vec3) -> impl Iterator<Item = Vec3> {
    (0..PROBE_DIRS / 2).map(move |jj| {
        let th = 2.0 * PI * f64::from(jj) / f64::from(PROBE_DIRS);
        e1 * det::cos(th) + e2 * det::sin(th)
    })
}

/// `r`, with any error but a cancellation (or `OutOfFuel`) as `None`.
fn unless_cancelled<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::kernel::{ContactReadings, Meetings};
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::CPoint;
    use crate::nurbs::srf_basic::Surface as NurbSurface;
    use crate::surface::sphere::Sphere;

    fn plane_z(z: f64) -> Surface {
        Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(-1.0, -1.0, z),
                Vec3::new(1.0, -1.0, z),
                Vec3::new(-1.0, 1.0, z),
                Vec3::new(1.0, 1.0, z),
            )
            .unwrap(),
        )
    }

    /// A unit sphere resting on the plane z = -1 touches it at its south pole only:
    /// the contact point is found, and no direction continues from it.
    #[test]
    fn sphere_on_plane_is_a_touching_point() {
        let k = Kernel::default();
        let sphere =
            Surface::from(Sphere::create_canonical(&k, &Axis2Placement::default(), 1.0).unwrap());
        let plane = plane_z(-1.0);
        let doms = [
            sphere.natural_uv_domain_with_nurb(&k).unwrap(),
            plane.natural_uv_domain_with_nurb(&k).unwrap(),
        ];
        let mut tr = TangentTracer::new([&sphere, &plane], doms, 1e-6, 2.0);
        tr.sign = -1.0;
        // near the south pole (v = -90 on the sphere) and the plane's middle
        let mut x = [10.0, -85.0, 0.5, 0.5];
        let p = tr
            .solve(
                &k,
                &mut x,
                SolveMode::Free,
                Vec3::ZERO,
                Vec3::ZERO,
                None,
                0.0,
            )
            .unwrap()
            .unwrap();
        assert!(len(p.p - Vec3::new(0.0, 0.0, -1.0)) < 1e-6, "{:?}", p.p);
        let mut dirs = Vec::new();
        assert_eq!(tr.probe(&k, &p, &mut dirs).unwrap(), 0);
    }

    /// A bilinear patch over `[cx - 1, cx + 1] x [cy - 1, cy + 1]` at height
    /// `z + slope (x - cx)`.
    fn tilted(cx: f64, cy: f64, z: f64, slope: f64) -> Surface {
        let at = |dx: f64, dy: f64| Vec3::new(cx + dx, cy + dy, z + slope * dx);
        Surface::from(
            BSplineSurface::create_bilinear_surface(
                at(-1.0, -1.0),
                at(1.0, -1.0),
                at(-1.0, 1.0),
                at(1.0, 1.0),
            )
            .unwrap(),
        )
    }

    /// The crossing mode's probe at the middle of two patches, from the contact the free
    /// solve finds there.
    fn crossing_probe(a: &Surface, b: &Surface) -> (i32, Vec<Vec3>) {
        let k = Kernel::default();
        let doms = [
            a.natural_uv_domain_with_nurb(&k).unwrap(),
            b.natural_uv_domain_with_nurb(&k).unwrap(),
        ];
        let mut tr = TangentTracer::new([a, b], doms, 1e-6, 2.0);
        tr.tangent = false;
        let mut x = [0.5; 4];
        let p = tr
            .solve(
                &k,
                &mut x,
                SolveMode::Free,
                Vec3::ZERO,
                Vec3::ZERO,
                None,
                0.0,
            )
            .unwrap()
            .unwrap();
        let mut dirs = Vec::new();
        let n = tr.probe(&k, &p, &mut dirs).unwrap();
        (n, dirs)
    }

    /// A spline strip over `[-1, 1]^2` of the given degree in x, straight in y, its control
    /// heights over the Greville abscissae of `knots`: `z` is a function of x alone.
    fn strip(p: usize, knots: &[f64], heights: &[f64]) -> Surface {
        let net = heights
            .iter()
            .enumerate()
            .map(|(i, &z)| {
                let x =
                    knots[i + 1..=i + p].iter().sum::<f64>() / f64::from(u32::try_from(p).unwrap());
                vec![CPoint::new(x, -1.0, z, 1.0), CPoint::new(x, 1.0, z, 1.0)]
            })
            .collect();
        let nurb = NurbSurface::new(net, p, 1, knots.to_vec(), vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        Surface::from(BSplineSurface::from_nurb(nurb, false))
    }

    /// The tangential mode's probe where `strip` meets the plane `z = 0` at the origin, in
    /// both orders of the pair, on a kernel reading contacts by `readings`.
    fn probes_read(strip: &Surface, readings: &ContactReadings) -> [(i32, bool); 2] {
        let mut k = Kernel::default();
        k.set_contact_readings(readings.clone());
        let plane = plane_at(0.0, 0.0);
        [
            ([strip, &plane], [0.0, 0.5, 0.0, 0.0]),
            ([&plane, strip], [0.0, 0.0, 0.0, 0.5]),
        ]
        .map(|(pair, mut x)| {
            let doms = pair.map(|s| s.natural_uv_domain_with_nurb(&k).unwrap());
            let tr = TangentTracer::new(pair, doms, 1e-6, 2.0);
            let p = tr
                .solve(
                    &k,
                    &mut x,
                    SolveMode::Free,
                    Vec3::ZERO,
                    Vec3::ZERO,
                    None,
                    0.0,
                )
                .unwrap()
                .expect("they meet at the origin");
            (
                tr.probe(&k, &p, &mut Vec::new()).unwrap(),
                tr.higher_order.get(),
            )
        })
    }

    /// [`probes_read`] by the gap's measure.
    fn probes_at_origin(strip: &Surface) -> [(i32, bool); 2] {
        probes_read(strip, &ContactReadings::default())
    }

    /// A cubic strip flat over `|x| <= w / 2`, its two ends at the heights `ends`.
    fn flat_strip(w: f64, ends: [f64; 2]) -> Surface {
        let h = w / 2.0;
        let knots = [-1.0, -1.0, -1.0, -1.0, -0.6, -h, h, 0.6, 1.0, 1.0, 1.0, 1.0];
        let [a, b] = ends;
        strip(3, &knots, &[a, a, 0.0, 0.0, 0.0, 0.0, b, b])
    }

    /// #36480: a contact one reading may get wrong can be read the other way, and the record
    /// names the readings that differ from what was measured. Where the surfaces do not part
    /// (a strip flat past the largest radius, 0.256) no contact is in doubt.
    #[test]
    fn a_contact_in_doubt_can_be_read_either_way() {
        use ContactReading::{Coincident, Measured, Touching};
        // whether the probe looked for a line past its first radius, in both orders of the pair
        const LINE: [bool; 2] = [true; 2];
        const REGION: [bool; 2] = [false; 2];
        let quartic = strip(
            4,
            &[-1.0, -1.0, -1.0, -1.0, -1.0, 1.0, 1.0, 1.0, 1.0, 1.0],
            &[1.0, -1.0, 1.0, -1.0, 1.0],
        );
        let read = |s: &Surface, by| {
            let readings = ContactReadings::by(by);
            let looked = probes_read(s, &readings).map(|(_, higher_order)| higher_order);
            (looked, readings.others().collect::<Vec<_>>())
        };
        for (what, s, measured, other) in [
            ("x^4", &quartic, LINE, Coincident),
            ("a strip", &flat_strip(0.1, [1.0, 1.0]), REGION, Touching),
            (
                "a crossing",
                &flat_strip(0.1, [1.0, -1.0]),
                LINE,
                Coincident,
            ),
        ] {
            assert_eq!(read(s, Measured), (measured, vec![other]), "{what}");
            assert_eq!(read(s, Coincident), (REGION, Vec::new()), "{what}");
            assert_eq!(read(s, Touching), (LINE, Vec::new()), "{what}");
        }
        let wide = flat_strip(0.6, [1.0, 1.0]);
        for by in [Measured, Coincident, Touching] {
            assert_eq!(read(&wide, by), (REGION, Vec::new()), "{by:?}");
        }
    }

    /// #36480: a cubic strip that lies in the plane for `|x| <= w / 2` (the four control
    /// heights of that span are 0) and leaves it on both sides with equal curvature
    /// coincides with it at the origin, also where that span is narrower than the probe's
    /// largest radius (0.256) or its smallest (0.004): it was read as touching along a line.
    /// One that leaves the plane upwards on one side and downwards on the other crosses it
    /// once, and is read as a line is.
    /// `z = x^4`, `z = x^6` and the rational `z = x^4 / (1 + 1000 x^2)`, whose growth falls
    /// from the fourth power to the second away from the line, do touch along the line `x = 0`
    /// (#33606): two directions.
    #[test]
    fn a_strip_flat_over_one_span_is_coincident_and_a_quartic_touches_along_a_line() {
        for (w, high) in [
            (0.3, 1.0),
            (0.1, 1.0),
            (0.031, 1.0),
            (0.02, 1.0),
            (0.008, 1.0),
            (0.002, 1.0),
            (0.1, 1e-3),
            (0.031, 1e-3),
            (0.008, 1e-3),
        ] {
            assert_eq!(
                probes_at_origin(&flat_strip(w, [high, high])),
                [(-1, false); 2],
                "w {w}, {high}"
            );
            let crossing = flat_strip(w, [high, -high]);
            let line = ContactReadings::by(ContactReading::Touching);
            assert_eq!(
                probes_at_origin(&crossing),
                probes_read(&crossing, &line),
                "w {w}, {high}, crossing"
            );
        }
        for p in [4, 6] {
            let knots = [vec![-1.0; p + 1], vec![1.0; p + 1]].concat();
            // the Bezier heights of x^p over [-1, 1], p even
            let heights: Vec<f64> = (0..=p)
                .map(|i| if i % 2 == 0 { 1.0 } else { -1.0 })
                .collect();
            let line = strip(p, &knots, &heights);
            assert_eq!(probes_at_origin(&line), [(2, true); 2], "x^{p}");
        }
        // over [-1, 1] the degree 4 Bezier values of 1, x, x^2, x^3 and x^4
        let ones = [1.0; 5];
        let x1 = [-1.0, -0.5, 0.0, 0.5, 1.0];
        let x2 = [1.0, 0.0, -1.0 / 3.0, 0.0, 1.0];
        let x3 = [-1.0, 0.5, 0.0, -0.5, 1.0];
        let x4 = [1.0, -1.0, 1.0, -1.0, 1.0];
        let net = (0..5)
            .map(|i| {
                let w = ones[i] + 1000.0 * x2[i];
                let x = x1[i] + 1000.0 * x3[i];
                vec![CPoint::new(x, -w, x4[i], w), CPoint::new(x, w, x4[i], w)]
            })
            .collect();
        let knots = [vec![-1.0; 5], vec![1.0; 5]].concat();
        let nurb = NurbSurface::new(net, 4, 1, knots, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        let rational = Surface::from(BSplineSurface::from_nurb(nurb, false));
        assert_eq!(probes_at_origin(&rational), [(2, true); 2], "rational");
    }

    /// #35153: two coincident patches read as coincident at the probe's first radius, as on
    /// main. The second has a bare face owner, so its drops fail (`Unported`: the face's
    /// tolerance cannot be reached); the higher-order test's drops failing must keep main's
    /// answer, -1, not fail the probe. A cancellation is still let through.
    #[test]
    fn a_failed_drop_keeps_the_probe_coincident_but_a_cancellation_passes() {
        use crate::geom::assert_array::labels::FACE_TYPE;
        use crate::geom::attribute::ObjectKey;
        use crate::geom::object::ObjectRef;
        let a = plane_z(0.0);
        let mut b = plane_z(0.0);
        b.set_owner(Some(ObjectRef {
            type_code: FACE_TYPE,
            key: ObjectKey(1),
        }));
        let probe = |k: &Kernel| -> Result<i32> {
            let doms = [
                a.natural_uv_domain_with_nurb(k)?,
                b.natural_uv_domain_with_nurb(k)?,
            ];
            // the drop the higher-order test makes does fail
            assert!(matches!(
                b.drop_point::<crate::surface::surface::p4::NoObject>(
                    k,
                    Vec3::ZERO,
                    &doms[1],
                    &crate::surface::surface::p5::DropPointOptions::default(),
                ),
                Err(SolidError::Unported { .. })
            ));
            let tr = TangentTracer::new([&a, &b], doms, 1e-6, 2.0);
            let mut x = [0.5; 4];
            let p = tr
                .solve(
                    k,
                    &mut x,
                    SolveMode::Free,
                    Vec3::ZERO,
                    Vec3::ZERO,
                    None,
                    0.0,
                )?
                .expect("the coincident patches meet");
            let n = tr.probe(k, &p, &mut Vec::new())?;
            // main's answer keeps the solves undamped
            assert!(!tr.higher_order.get());
            Ok(n)
        };
        assert_eq!(probe(&Kernel::default()).unwrap(), -1);
        // that drop polls no cancellation before it fails; one that does is let through
        assert!(matches!(
            unless_cancelled::<()>(Err(SolidError::cancelled("drop"))),
            Err(SolidError::Cancelled { .. })
        ));
        assert!(matches!(
            unless_cancelled::<()>(Err(SolidError::unported("drop", "test"))),
            Ok(None)
        ));
    }

    /// The points of a crossing march over `[-1, 1]^2` from `x = -0.5` towards positive `x` along the
    /// branch where `z = x y + lift` meets the plane `z = 0`, points where two branches meet taken as
    /// `meetings` says.
    fn marched_along_a_saddle(lift: f64, meetings: &Meetings) -> Vec<TcPt> {
        let mut k = Kernel::default();
        k.set_contact_readings(ContactReadings::default().with_meetings(meetings.clone()));
        let saddle = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(-1.0, -1.0, 1.0 + lift),
                Vec3::new(1.0, -1.0, -1.0 + lift),
                Vec3::new(-1.0, 1.0, -1.0 + lift),
                Vec3::new(1.0, 1.0, 1.0 + lift),
            )
            .unwrap(),
        );
        let plane = plane_z(0.0);
        let doms = [&saddle, &plane].map(|s| s.natural_uv_domain_with_nurb(&k).unwrap());
        let mut tr = TangentTracer::new([&saddle, &plane], doms, 1e-6, 2.0);
        tr.tangent = false;
        let start = Vec3::new(-0.5, 2.0 * lift, 0.0);
        let mut x = [0.0; 4];
        for (s, dom) in doms.iter().enumerate() {
            let uv = dom.evaluate(0.25, 0.5 + lift);
            x[2 * s] = uv.x;
            x[2 * s + 1] = uv.y;
        }
        let along = unit(Vec3::new(1.0, 4.0 * lift, 0.0));
        let from = tr
            .solve(&k, &mut x, SolveMode::Plane, start, along, None, 0.0)
            .unwrap()
            .unwrap();
        assert!(len(from.p - start) < 1e-9, "{:?}", from.p);
        let mut pts = Vec::new();
        assert!(!tr.march(&k, &from, along, &from, &mut pts, None).unwrap());
        pts
    }

    /// solidcraft#41868: `z = x y` meets the plane `z = 0` in the two axes. The direction of the
    /// crossing turns about on each of them where they cross, and the march along one goes over that
    /// point as over any other where it is told to. By default it takes it for a step onto the branch
    /// beside it, comes to it in ever smaller steps and leaves it in as small ones, 47 points for 22,
    /// and that is noted for a second try. solidcraft#38652: with `z = x y + 2e-5` the two branches
    /// pass each other 0.013 apart, and a step across is one: the march turns with its own, towards
    /// positive `y`. With 5e-8, a twentieth of the tolerance, too: the solve takes the point between
    /// them for a contact, and the surfaces do not meet there.
    #[test]
    fn a_march_goes_over_a_meeting_of_branches_and_not_across_a_neck() {
        let over = marched_along_a_saddle(0.0, &Meetings::stepped_over());
        let last = over.last().unwrap().p;
        assert!((last.x - 1.0).abs() < 1e-6, "{last:?}");
        assert!(over.iter().all(|p| p.p.y.abs() < 1e-9), "{last:?}");
        // h from h0 = 0.004, 1.5 times as long each step up to 0.1: the first 9 cover 0.3, then
        // 13 more the rest of the 1.5
        assert!(over.len() <= 25, "{} points", over.len());

        for lift in [2e-5, 5e-8] {
            for meetings in [Meetings::stepped_over(), Meetings::default()] {
                let beside = marched_along_a_saddle(lift, &meetings);
                let last = beside.last().unwrap().p;
                assert!((last.y - 1.0).abs() < 1e-6, "{lift}: {last:?}");
                assert!(beside.iter().all(|p| p.p.x < 0.0), "{lift}: {last:?}");
                assert!(!meetings.turned_aside(), "{lift}: no branches meet");
            }
        }

        let first = Meetings::default();
        let aside = marched_along_a_saddle(0.0, &first);
        let last = aside.last().unwrap().p;
        assert!((last.x - 1.0).abs() < 1e-6, "{last:?}");
        assert!(aside.len() > 40, "{} points", aside.len());
        assert!(first.turned_aside());
    }

    /// The plane `z = 0` over `[cx - 1, cx + 1] x [cy - 1, cy + 1]`, as a plane.
    fn plane_at(cx: f64, cy: f64) -> Surface {
        Surface::from(Plane::new(
            Vec3::new(cx, cy, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Point2::new(1.0, 1.0),
            &Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0),
        ))
    }

    /// #18930: two parallel patches 1e-9 apart, within the tolerance 1e-6 but not
    /// meeting, give the crossing probe no direction (it took every direction, and
    /// called them coincident); a patch crossing the plane `z = 0` at 1e-3 rad along
    /// x = cx gives it the two directions of their crossing line, at the origin and 1e6
    /// from it, with the plane as a B-spline patch and as a plane.
    #[test]
    fn the_probe_continues_only_where_the_surfaces_meet() {
        let (n, dirs) = crossing_probe(&tilted(0.0, 0.0, 0.0, 0.0), &tilted(0.0, 0.0, 1e-9, 0.0));
        assert_eq!((n, dirs.len()), (0, 0), "{dirs:?}");
        for c in [0.0, 1e6] {
            for flat in [tilted(c, c, 0.0, 0.0), plane_at(c, c)] {
                let (n, dirs) = crossing_probe(&flat, &tilted(c, c, 0.0, 1e-3));
                assert_eq!(n, 2, "at {c}: {dirs:?}");
                for d in &dirs {
                    assert!(d.y.abs() > 1.0 - 1e-6, "at {c}: {dirs:?}");
                }
                assert!(dirs[0].y * dirs[1].y < 0.0, "at {c}: {dirs:?}");
            }
        }
    }

    /// A point asked for again is answered with its first evaluation, bit for bit, by the
    /// tracer and its copies, without solving the round's station again; the point one
    /// ulp beside it is evaluated.
    #[test]
    fn a_point_asked_for_again_is_not_evaluated_again() {
        let (k, round) = crate::surface::extend::test_support::round_blend(1, true);
        let round = Surface::from(round);
        let plane = plane_z(0.0);
        let doms = [
            round.natural_uv_domain_with_nurb(&k).unwrap(),
            plane.natural_uv_domain_with_nurb(&k).unwrap(),
        ];
        let tr = TangentTracer::new([&round, &plane], doms, 1e-6, 20.0);
        let mid = doms[0].evaluate(0.5, 0.5);
        let evaluations = || k.blend_counts.get().evaluations;
        let n = evaluations();
        let first = tr.eval(&k, 0, mid.x, mid.y).unwrap().unwrap();
        assert_eq!(evaluations(), n + 1);
        assert_eq!(tr.eval(&k, 0, mid.x, mid.y).unwrap(), Some(first));
        assert_eq!(tr.clone().eval(&k, 0, mid.x, mid.y).unwrap(), Some(first));
        assert_eq!(evaluations(), n + 1);
        // what the surface itself gives there
        assert_eq!(tr.evaluate(&k, 0, mid.x, mid.y).unwrap(), Some(first));
        assert_eq!(evaluations(), n + 2);
        let beside = next_up(mid.x);
        assert!(tr.eval(&k, 0, beside, mid.y).unwrap().is_some());
        assert_eq!(evaluations(), n + 3);
    }

    /// `z = (x - shear y)^2` over `[-1, 1]^2`: it touches the plane `z = 0` along the
    /// line `x = shear y`.
    fn parabolic_cylinder(shear: f64) -> Surface {
        let net = [[-1.0, 1.0], [0.0, -1.0], [1.0, 1.0]]
            .iter()
            .map(|&[x, z]| {
                vec![
                    CPoint::new(x - shear, -1.0, z, 1.0),
                    CPoint::new(x + shear, 1.0, z, 1.0),
                ]
            })
            .collect();
        let knots = |p: usize| [vec![0.0; p + 1], vec![1.0; p + 1]].concat();
        let nurb = NurbSurface::new(net, 2, 1, knots(2), knots(1)).unwrap();
        Surface::from(BSplineSurface::from_nurb(nurb, false))
    }

    /// #31011: a parabolic cylinder touches a plane along the line `x = 0`, and the plane
    /// ends at `x = 5e-7`, half the tolerance past the contact. A step of 0.05 whose
    /// tangent leans `2e-5` rad toward that edge has its predictor leave the plane's
    /// domain by 5e-7, within the tolerance: it is stepped along the contact. It was
    /// refused, the surfaces not touching on the edge itself. A march started with that
    /// tangent runs to the plane's far end, and a contact that leaves through the edge
    /// 1e-5 further on (its predictor 2.5e-3 past it) still ends on it.
    #[test]
    fn a_contact_just_inside_an_edge_is_stepped_along_it() {
        let k = Kernel::default();
        let trough = parabolic_cylinder(0.0);
        let edged = || {
            Surface::from(Plane::new(
                Vec3::ZERO,
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Point2::new(1.0, 1.0),
                &Extent2d::from_bounds(-1.0, -1.0, 5e-7, 1.0),
            ))
        };
        let plane = edged();
        let doms = [
            trough.natural_uv_domain_with_nurb(&k).unwrap(),
            plane.natural_uv_domain_with_nurb(&k).unwrap(),
        ];
        let tr = TangentTracer::new([&trough, &plane], doms, 1e-6, 2.0);
        let mut x = [0.5, 0.5, 0.0, 0.0];
        let from = tr
            .solve(
                &k,
                &mut x,
                SolveMode::Free,
                Vec3::ZERO,
                Vec3::ZERO,
                None,
                0.0,
            )
            .unwrap()
            .unwrap();
        assert!(
            from.p.x.abs() < 1e-9 && from.p.y.abs() < 1e-9,
            "{:?}",
            from.p
        );
        let t = unit(Vec3::new(2e-5, 1.0, 0.0));
        let (res, next) = tr.step(&k, &from, t, 0.05).unwrap();
        let next = next.unwrap();
        assert_eq!(res, 1, "{next:?}");
        assert!(next.p.x.abs() < 1e-9, "{:?}", next.p);
        assert!((next.p.y - 0.05).abs() < 1e-6, "{:?}", next.p);
        assert!(next.x[2] <= 5e-7, "{:?}", next.x);

        let mut pts = Vec::new();
        assert!(!tr.march(&k, &from, t, &from, &mut pts, None).unwrap());
        let last = pts.last().unwrap();
        assert!(
            (last.p.y - 1.0).abs() < 1e-6 && last.p.x.abs() < 1e-6,
            "{:?}",
            last.p
        );
        // h from h0 = 0.004 times 1.5 a step: 8 steps cover 0.197. The chord rule
        // mirrors the tangent's lean at each step, so every other step leans 2e-5 toward
        // the edge and stays within the tolerance of it only up to h = 0.075: no step
        // after the eighth is shorter than 0.05, so at most 17 more reach the end
        assert!(pts.len() <= 25, "{} points", pts.len());

        // a contact that does leave through the edge, at 0.05 rad to it, 1e-5 further
        // on, still ends on the edge
        let sheared = parabolic_cylinder(0.05);
        let tr = TangentTracer::new([&sheared, &plane], doms, 1e-6, 2.0);
        let mut x = [0.5, 0.5, 0.0, 0.0];
        let from = tr
            .solve(
                &k,
                &mut x,
                SolveMode::Plane,
                Vec3::ZERO,
                Vec3::new(0.0, 1.0, 0.0),
                None,
                0.0,
            )
            .unwrap()
            .unwrap();
        assert!(
            from.p.x.abs() < 1e-9 && from.p.y.abs() < 1e-9,
            "{:?}",
            from.p
        );
        let (res, end) = tr
            .step(&k, &from, unit(Vec3::new(0.05, 1.0, 0.0)), 0.05)
            .unwrap();
        let end = end.unwrap();
        assert_eq!(res, 2, "{end:?}");
        assert_eq!(end.x[2], 5e-7);
        assert!((end.p.y - 1e-5).abs() < 1e-7, "{:?}", end.p);
    }

    /// The parabola tangents of three points, the polyline distance and the near test.
    #[test]
    fn tangent_tangents_of_three_points() {
        let pt = |x: f64, y: f64| TcPt {
            x: [x, y, x, y],
            p: Vec3::new(x, y, 0.0),
            n: Vec3::new(0.0, 0.0, 1.0),
            n2: Vec3::new(0.0, 0.0, 1.0),
            gap: 0.0,
            ang: 0.0,
        };
        let c = [pt(0.0, 0.0), pt(1.0, 1.0), pt(2.0, 0.0)];
        let (tan, fd) = tc_tangents(&c, false).unwrap();
        assert!(len(tan[1] - Vec3::new(1.0, 0.0, 0.0)) < 1e-12);
        assert_eq!(fd.len(), 12);
        let (d, seg, _) = tc_poly_dist(Vec3::new(1.5, 0.5, 0.0), &c);
        assert!(d < 1e-12 && seg == 1);
        assert!(tc_near_poly(Vec3::new(0.5, 0.5, 0.0), &c, 1e-9));
    }
}
