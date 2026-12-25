//! Not upstream (#20643): a proved bound on the distance from a cone's (or cylinder's) net to
//! the cone as it evaluates its point, at the same parameters, over the whole net.
//!
//! A cone evaluates its point by its STEP formula
//!
//! `S = O + r (cos x° X + sin x° Y) + v Z`, `r = R0 + t v` (`t` the tangent of its semi-angle),
//!
//! at the STEP parameters `(x, v)` it converts from the net's: the angle `x` from the sweep
//! parameter `σ` through its polar circle (`ConvertToPolarParameter`: an end of the circle's
//! NURB snaps to an end of its angular domain, other parameters are evaluated on the circle's
//! NURB and inverted by `atan2`, wrapped into that domain, snapped to its start at the seam
//! and moved by a turn at the ends of the angle table), the height `v` an affine map (or `±`)
//! of the linear parameter `λ`, and both clamped into the cone's domain while out-of-bounds
//! evaluation is off. The net's point is `N = Σ_j B_j(λ) Nw_j(σ) / Σ_j B_j(λ) W_j(σ)` from its
//! stored homogeneous control points (rows `j` along `σ`).
//!
//! With `F = [X Y Z]` the stored frame, `g ≥ ‖FᵀF − I‖` and `E` the formula above evaluated
//! exactly at the evaluation's `(x, v)` (and the stored `R0`, `t`):
//!
//! `|S − N| ≤ |S − E| + √(1+g) (T3 + (|t| + 1) |v − h_N| + |R(v)| min(Δα, 2)) + g |N − O|`,
//!
//! from `N − E = F (Fᵀ(N − O) − (R cos x°, R sin x°, v)) + (I − FFᵀ)(N − O)`:
//!
//! - `|S − E|` the rounding of the formula (each operation's, the radius's and the libm
//!   `cos`/`sin` of the rounded `x π / 180`, within 2 ulps);
//! - `h_N = Σ B_j zz_j / W` the net's height (`zz_j = Z·(Nw_j − O W_j)`): `|v − h_N|` is at
//!   most the map's rounding, the clamp's reach and `|G| / W`, `G = Σ_j B_j (h(λ) W_j − zz_j)`
//!   a polynomial in `(σ, λ)` formed before it is bounded (its near cancellation in its
//!   coefficients);
//! - `T3 = |q − R(h_N) â|`, `q` the net's point in the frame's `(X, Y)` and `â` the unit
//!   direction of the polar circle's exact point `a = ((P − C)·Xc, f (P − C)·Yc)` (`f` the
//!   stored `rx / ry`), whose angle `θ` the inversion computes: its component across `â` is
//!   `Σ B_j cross(a, b_j) / (|a| W)` and along it `Σ B_j (dot(a, b_j) − |a| c_j) / (|a| W)`
//!   (`b_j` the row's `(X, Y)` coordinates, `c_j = R0 W_j + t zz_j`), each bounded by the
//!   largest row's (a mediant: the `B_j` are non-negative and sum to one over the net), the
//!   along part through `dot² − |a|² c²` (a polynomial, so its cancellation is kept);
//! - `Δα` the angle between `â` and the evaluation's `x`: the rounding of the polar point's
//!   evaluation and of the inversion (`A2`, `A3`), the rounding of the wraps and turns
//!   (`A4`), and where the conversion may output a constant instead (a snap, the seam, a
//!   clamp), the farthest that constant is from `θ` over the piece. The atan2 output, made
//!   positive, is followed through each branch of the wrap (kept within `EFF_ZERO_DEG` of the
//!   domain, else wrapped by a turn: into it, down from its end, or left outside), the seam
//!   snap and the two table turns (each with its own end, angle and sign, as the circle is
//!   inside out or not), so only constants the conversion can reach from `θ` are counted.
//!   The seam snap (`Ellipse::step_inversion` on a full turn) needs the rounded polar point
//!   within `τ = zone_tol / 100` of the end point, which bounds its angle off `â` by
//!   `asin(D / rx) ≤ (π/3) D / rx` (`asin x ≤ (π/3) x` on `[0, 1/2]`), `D = L (τ + δP + δE) +
//!   |d|` (`seam_reach`, `L` the operator norm of the map to the circle's frame): a full turn's
//!   net is up to about `(π/3) τ R / rx` (1.05e-7 for a round cylinder at the default zone
//!   tolerance; 9e-8 measured 1e-7 before the end) off the surface it evaluates, a real tear
//!   the bound counts.
//!
//! Every quantity is enclosed in outward-rounded interval arithmetic from the stored data;
//! the polynomials are Taylor expansions about each piece's middle
//! ([`super::polynomial_pieces`]). The sweep direction is cut at the net's and the circle's
//! knots and at the snap windows, and bisected where the angle's hull is not proved or a
//! constant the conversion may output is far from `θ`; a piece left unproved at the caps
//! takes the loose bound `|N − O| + √(1+g)(|r| + |v|) + |S − E|`.
//!
//! | Rust                 | Upstream |
//! |----------------------|----------|
//! | [`cone_net_residual`] | none     |
//!
//! Deviations: none (new code). The bisection is bounded by [`MAX_DEPTH`] and
//! [`MAX_PIECES`]. The libm `atan2`, `atan`, `cos` and `sin` are taken within 2 ulps
//! (ARGUED, as the evaluation's own accuracy), the polar circle's evaluation within
//! `3 γ(8p + 8) max |P_i|` per coordinate (ARGUED: a homogeneous de Boor sum of non-negative
//! basis values, then one division).

use super::polynomial_pieces::{
    add_scaled, curve_taylor_with_ders, inverse_factorial, magnitude, mul, range, square_poly,
    stored_nurbs, with_ders_basis, zero, Poly,
};
use super::{AffineCurveEndpoints, OP};
use crate::blend::fillet_section::certificate::NurbsCurve;
use crate::blend::fillet_section::interval::{sin_cos_certified, Ivl};
use crate::blend::fillet_section::series::V3;
use crate::blend::fillet_section::station::{knot, span, Nurbs};
use crate::curve::ellipse::Ellipse;
use crate::geom::certificates::{self, Proof, Rigor};
use crate::geom::content::{Content, ContentId, Digest};
use crate::geom::tol::{context_zone_tol_3d, SmallTopoType};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Vec3, EFF_ZERO, EFF_ZERO_DEG};
use crate::surface::cone::Cone;
use crate::Result;

/// The deepest bisection of the sweep direction.
const MAX_DEPTH: u32 = 60;

/// The most pieces the sweep direction is cut into.
const MAX_PIECES: usize = 4096;

/// The unit roundoff.
const U: f64 = f64::EPSILON / 2.0;

/// `γ_n = n u / (1 − n u)`, rounded up.
fn gamma(n: f64) -> f64 {
    let nu = Ivl::from(n) * Ivl::from(U);
    (nu / (Ivl::from(1.0) - nu)).hi
}

/// `π`, enclosed (`PI` is the double just below it).
fn pi() -> Ivl {
    Ivl::new(std::f64::consts::PI, std::f64::consts::PI + 4.5e-16)
}

/// The three coordinates of `v`, each held exactly.
fn ivl3(v: Vec3) -> [Ivl; 3] {
    [Ivl::from(v.x), Ivl::from(v.y), Ivl::from(v.z)]
}

/// `a · b`, enclosed.
fn dot3(a: &[Ivl; 3], b: &[Ivl; 3]) -> Ivl {
    a.iter().zip(b).fold(zero(), |acc, (&x, &y)| acc + x * y)
}

/// The circular distance of `d` degrees to a whole number of turns, in `[0, 180]`.
fn circular(d: f64) -> f64 {
    let r = d.rem_euclid(360.0);
    r.min(360.0 - r)
}

/// The rounding allowance of the degree arithmetic below on values of size `s`.
fn slack(s: f64) -> f64 {
    16.0 * U * (s.abs() + 720.0)
}

/// The farthest the angle `c` is, modulo 360, from an angle in `[lo, hi]` (degrees), rounded
/// up.
fn farthest(c: f64, [lo, hi]: [f64; 2]) -> f64 {
    let s = slack(c.abs() + lo.abs() + hi.abs());
    let short = hi - lo < 360.0 - s;
    if !short {
        return 180.0;
    }
    // (the antipode of `c` in the hull: 180 apart)
    let antipode = c + 180.0;
    let k = ((lo - antipode) / 360.0).ceil();
    if antipode + 360.0 * k <= hi + s {
        return 180.0;
    }
    (circular(c - lo).max(circular(c - hi)) + s).min(180.0)
}

/// The nearest the angle `c` is, modulo 360, to an angle in `[lo, hi]` (degrees), rounded
/// down.
fn nearest(c: f64, [lo, hi]: [f64; 2]) -> f64 {
    let s = slack(c.abs() + lo.abs() + hi.abs());
    if hi - lo >= 360.0 - s {
        return 0.0;
    }
    let r = (c - lo).rem_euclid(360.0);
    let d = if r <= hi - lo {
        0.0
    } else {
        (r - (hi - lo)).min(360.0 - r)
    };
    (d - s).max(0.0)
}

/// The angles in `[lo, hi]` modulo 360 that lie in `[jlo, jhi]`, conservatively: one hull
/// per turn, appended to `out` (all of `[jlo, jhi]` for a range of a turn or more).
fn representatives([lo, hi]: [f64; 2], [jlo, jhi]: [f64; 2], out: &mut Vec<[f64; 2]>) {
    let ordered = jlo <= jhi;
    if !ordered {
        return;
    }
    let s = slack(lo.abs() + hi.abs() + jlo.abs() + jhi.abs());
    // NaN takes the hull
    let short = hi - lo < 360.0 - s;
    if !short {
        out.push([jlo, jhi]);
        return;
    }
    let k0 = ((jlo - hi) / 360.0).floor() - 1.0;
    let k1 = ((jhi - lo) / 360.0).ceil() + 1.0;
    // NaN takes the hull
    let few = k1 - k0 <= 8.0;
    if !few {
        out.push([jlo, jhi]);
        return;
    }
    let mut k = k0;
    while k <= k1 {
        let (a, b) = (lo + 360.0 * k - s, hi + 360.0 * k + s);
        let (a, b) = (a.max(jlo), b.min(jhi));
        if a <= b {
            out.push([a, b]);
        }
        k += 1.0;
    }
}

/// How the cone maps its linear parameter to its height.
#[derive(Clone, Copy)]
enum HeightMap {
    /// `h = s0 + (λ − n0) / l · ls` (fp constants), rounded at each operation.
    Affine { s0: f64, n0: f64, l: f64, ls: f64 },
    /// `h = ±λ`, exact.
    Sign(f64),
}

impl HeightMap {
    /// The heights over `λ` in `lam`, enclosed.
    fn at(self, lam: Ivl) -> Ivl {
        match self {
            Self::Affine { s0, n0, l, ls } => {
                Ivl::from(s0) + (lam - Ivl::from(n0)) / Ivl::from(l) * Ivl::from(ls)
            }
            Self::Sign(s) => lam * Ivl::from(s),
        }
    }

    /// `dh / dλ`, enclosed.
    fn slope(self) -> Ivl {
        match self {
            Self::Affine { l, ls, .. } => Ivl::from(ls) / Ivl::from(l),
            Self::Sign(s) => Ivl::from(s),
        }
    }

    /// The evaluation's rounding of the heights `h` (`γ4 (|s0| + |h − s0|)`).
    fn rounding(self, h: Ivl) -> f64 {
        match self {
            Self::Affine { s0, .. } => {
                let off = (h - Ivl::from(s0)).mag();
                (Ivl::from(gamma(4.0)) * (Ivl::from(s0.abs()) + Ivl::from(off))).hi
            }
            Self::Sign(_) => 0.0,
        }
    }
}

/// One row of the net along the sweep direction, at a piece: its Taylor polynomials and the
/// bounds the row gives.
struct Row {
    /// The row's weight `W_j`.
    w: Poly,
    /// `zz_j = Z · (Nw_j − O W_j)`.
    zz: Poly,
    /// A lower bound of `W_j` over the piece.
    w_lo: f64,
    /// `(|cross(a, b_j)| + e_j) / (|a| W_j)` over the piece, rounded up.
    t3: f64,
    /// `|Nw_j − O W_j| / W_j` over the piece, rounded up.
    to_origin: f64,
}

/// What one piece of the sweep direction gives.
enum Piece {
    /// A bound over the piece.
    Bound(f64),
    /// Cut it in two.
    Split,
    /// No proof over it: the loose bound.
    Loose,
}

/// The knot span of `n` holding the piece `[s0, s1]`: the span of its middle `m`, or of `s0`
/// where the piece is a ulp wide and its middle rounds onto `s1`, a knot (as the net's and
/// the polar circle's knots a ulp apart cut it), whose span starts there; `None` where
/// neither holds the piece.
fn span_holding(n: &NurbsCurve, m: f64, [s0, s1]: [f64; 2]) -> Option<usize> {
    [m, s0]
        .into_iter()
        .map(|x| span(&n.u, n.p, n.n, x))
        .find(|&k| knot(&n.u, k as isize) <= s0 && s1 <= knot(&n.u, k as isize + 1))
}

/// The data of the bound, taken once from the cone and the net.
struct Setup<'a> {
    o: [Ivl; 3],
    x: [Ivl; 3],
    y: [Ivl; 3],
    z: [Ivl; 3],
    r0: f64,
    t: f64,
    map: HeightMap,
    /// The cone's angle and height domains, where it clamps into them.
    clamp: Option<([f64; 2], [f64; 2])>,
    /// `√(1 + g)` and `g`.
    frame: (f64, f64),
    /// The net's rows along the sweep direction (one per linear index).
    rows: Vec<NurbsCurve>,
    /// The linear direction's knots, degree and count.
    lam: (&'a [f64], usize, usize),
    /// The polar circle's NURB, centre, axes and `f`.
    polar: NurbsCurve,
    c: [Ivl; 3],
    xc: [Ivl; 3],
    yc: [Ivl; 3],
    f: f64,
    /// The circle NURB's natural interval.
    nat: [f64; 2],
    /// The circle's angular domain `[a0, a1]`, its length, and the snap angles of the
    /// interval's start and end.
    angular: [f64; 2],
    length: f64,
    snaps: [f64; 2],
    /// The farthest (degrees) the polar point's exact direction is from the domain end's
    /// where the inversion snaps to the seam ([`seam_reach`]), when proved.
    seam_reach: Option<f64>,
    /// The ends of the table's knots and angles, and its scaled zero.
    knot_ends: [f64; 2],
    /// The table's turns: near the knot, an angle within `EFF_ZERO_DEG` of the table's angle
    /// is moved by the shift (`ConvertToPolarParameter`'s `move_to_min` / `move_to_max`).
    turns: [(f64, f64, f64); 2],
    scaled_zero: f64,
    /// The rounding of the wraps and turns (degrees), and the largest angle magnitude.
    a4: f64,
    big: f64,
    /// The loose bound.
    loose: f64,
}

/// The rounding of the cone's STEP formula on the frame `[o, x, y, z]` (radius `r0`, tangent
/// of the semi-angle `t`) at angles of size at most `big` degrees and heights of size at most
/// `v`: `|S − E|`, rounded up ([`Setup::evaluation`], [`cone_curve_gap_bound`]).
fn formula_rounding(frame: [&[Ivl; 3]; 4], r0: f64, t: f64, big: f64, v: f64) -> f64 {
    let [o, x, y, z] = frame;
    let g8 = Ivl::from(gamma(8.0));
    let g3 = Ivl::from(gamma(3.0));
    let (r0, t, v) = (Ivl::from(r0.abs()), Ivl::from(t.abs()), Ivl::from(v));
    let radius = (r0 + t * v) * (Ivl::from(1.0) + g3);
    let trig = Ivl::from(big) * pi() / Ivl::from(180.0) * Ivl::from(4.04 * U)
        + Ivl::from(4.0 * U)
        + Ivl::from(1.0e-300);
    let mut sum = zero();
    for k in 0..3 {
        let get = |a: &[Ivl; 3]| Ivl::from(a.get(k).copied().unwrap_or_else(zero).mag());
        let (ok, xy, zk) = (get(o), get(x) + get(y), get(z));
        sum = sum
            + g8 * (ok + radius * xy + v * zk)
            + g3 * (r0 + t * v) * xy
            + radius * trig * xy * (Ivl::from(1.0) + g8);
    }
    if sum.is_finite() {
        sum.hi
    } else {
        f64::INFINITY
    }
}

/// The most degree [`cone_curve_gap_bound`] takes a Bézier piece of.
const CURVE_MAX_DEGREE: usize = 8;

/// Angular reach of the cone over its STEP domain for [`cone_curve_gap_bound`].
#[derive(Clone, Copy)]
enum ConeAngular {
    /// Partial turn (`a1 - a0 < 360 - slack`): each piece's sector (under half a turn) is
    /// measured against `[a0, a1]`.
    Partial { a0: f64, a1: f64 },
    /// Whole turn (`a1 - a0 >= 360 - slack`): every angle is reached by the polar converter
    /// except the seam-snap tear of width `seam_dx_deg` (degrees, rounded up).
    WholeTurn { seam_dx_deg: f64 },
}

/// Cone geometry shared across every Bézier piece bounded by [`cone_curve_gap_bound`].
struct ConeCurveCtx {
    o: [Ivl; 3],
    axes: [[Ivl; 3]; 3],
    g: f64,
    s1g: Ivl,
    r0: f64,
    t: f64,
    angular: ConeAngular,
    h0: f64,
    h1: f64,
    big: f64,
}

/// Bounds one rational Bézier piece `pts` (homogeneous enclosures `[x, y, z, w]`) against
/// `ctx`.
fn cone_bezier_piece_bound(ctx: &ConeCurveCtx, pts: &[[Ivl; 4]]) -> Option<f64> {
    let [ox, oy, oz] = ctx.o;
    let [ax, ay, az] = &ctx.axes;
    let mut cx = Vec::new();
    let mut cy = Vec::new();
    let mut cz = Vec::new();
    let mut w = Vec::new();
    let mut d_max = 0.0_f64;
    let mut v_lo = f64::INFINITY;
    let mut v_hi = f64::NEG_INFINITY;
    let need_sector = matches!(ctx.angular, ConeAngular::Partial { .. });
    let mut sector: Vec<(f64, f64)> = Vec::new();
    for &[px, py, pz, wv] in pts {
        if !(wv.is_finite() && wv.lo > 0.0 && px.is_finite() && py.is_finite() && pz.is_finite()) {
            return None;
        }
        let dh = [px - ox * wv, py - oy * wv, pz - oz * wv];
        let (xi, yi, zi) = (dot3(&dh, ax), dot3(&dh, ay), dot3(&dh, az));
        let height = zi / wv;
        v_lo = v_lo.min(height.lo);
        v_hi = v_hi.max(height.hi);
        let [dx, dy, dz] = dh;
        let dist = (dx * dx + dy * dy + dz * dz).sqrt() / wv;
        d_max = d_max.max(dist.hi);
        if need_sector {
            // the control point's angle (degrees) and how far its enclosure may turn it:
            // asin(s / r) <= (π / 2) s / r, in degrees, and the atan2's and conversion's rounding
            let (mx, my) = (0.5 * (xi.lo + xi.hi), 0.5 * (yi.lo + yi.hi));
            let r = (Ivl::from(mx) * Ivl::from(mx) + Ivl::from(my) * Ivl::from(my))
                .sqrt()
                .lo;
            let spread =
                (Ivl::from((xi.hi - xi.lo).max(0.0)) + Ivl::from((yi.hi - yi.lo).max(0.0))).hi;
            if !(r > 0.0 && spread.is_finite() && 2.0 * spread < r) {
                return None;
            }
            let turn = (Ivl::from(spread) / Ivl::from(r) * Ivl::from(90.0)).hi + slack(360.0);
            sector.push((det::atan2(my, mx).to_degrees(), turn));
        }
        cx.push(xi);
        cy.push(yi);
        cz.push(zi);
        w.push(wv);
    }
    let dx_deg = match ctx.angular {
        ConeAngular::WholeTurn { seam_dx_deg } => seam_dx_deg,
        ConeAngular::Partial { a0, a1 } => {
            // the sector, unwrapped about the first control point's angle
            let (&(first, _), _) = sector.split_first()?;
            let mut s_lo = f64::INFINITY;
            let mut s_hi = f64::NEG_INFINITY;
            for &(a, turn) in &sector {
                let rel = (a - first + 540.0).rem_euclid(360.0) - 180.0;
                s_lo = s_lo.min(first + rel - turn);
                s_hi = s_hi.max(first + rel + turn);
            }
            let width = s_hi - s_lo;
            if width.is_nan() || width >= 180.0 {
                return None;
            }
            let mid = 0.5 * (a0 + a1);
            let shift = ((mid - 0.5 * (s_lo + s_hi)) / 360.0).round() * 360.0;
            (a0 - (s_lo + shift)).max(s_hi + shift - a1).max(0.0) + slack(mid.abs() + 360.0)
        }
    };
    let dv = (ctx.h0 - v_lo).max(v_hi - ctx.h1).max(0.0);
    if !(dx_deg.is_finite() && dv.is_finite()) {
        return None;
    }
    // the radii over the heights
    let (tv, r0v) = (Ivl::from(ctx.t), Ivl::from(ctx.r0));
    let at_lo = r0v + tv * Ivl::from(v_lo);
    let at_hi = r0v + tv * Ivl::from(v_hi);
    let r_min = at_lo.lo.min(at_hi.lo);
    let r_max = at_lo.mag().max(at_hi.mag());
    if !(r_min > 0.0 && r_max.is_finite()) {
        return None;
    }
    // N = c_x² + c_y² − (R0 W + t c_z)², in Bernstein form
    let rw: Vec<Ivl> = w
        .iter()
        .zip(&cz)
        .map(|(&wi, &zi)| r0v * wi + tv * zi)
        .collect();
    let xx = super::bernstein_product(&cx, &cx)?;
    let yy = super::bernstein_product(&cy, &cy)?;
    let rr = super::bernstein_product(&rw, &rw)?;
    // M = N / W² = ρ² − R², within the hull of the coefficient ratios N_k / (W²)_k (a
    // rational Bézier function of positive denominator coefficients is a convex combination of
    // them); then |ρ − R| = |M| / (ρ + R), ρ ≥ √(R_min² + M_lo)
    let ww = super::bernstein_product(&w, &w)?;
    let mut m = None::<Ivl>;
    for (((&a, &b), &c), &d) in xx.iter().zip(&yy).zip(&rr).zip(&ww) {
        if d.lo.is_nan() || d.lo <= 0.0 {
            return None;
        }
        let ratio = (a + b - c) / d;
        m = Some(m.map_or(ratio, |h: Ivl| {
            Ivl::new(h.lo.min(ratio.lo), h.hi.max(ratio.hi))
        }));
    }
    let m = m?;
    let rmin = Ivl::from(r_min);
    let below = (rmin * rmin + Ivl::from(m.lo)).lo;
    let rho_min = if below > 0.0 {
        Ivl::from(below).sqrt().lo
    } else {
        0.0
    };
    let radial = Ivl::from(m.mag()) / (rmin + Ivl::from(rho_min));
    let clamped = Ivl::from(r_max) * Ivl::from(dx_deg) * pi() / Ivl::from(180.0)
        + (Ivl::from(1.0) + Ivl::from(ctx.t.abs())) * Ivl::from(dv);
    let v_mag = v_lo.abs().max(v_hi.abs());
    let rounding = formula_rounding([&ctx.o, ax, ay, az], ctx.r0, ctx.t, ctx.big, v_mag);
    let bound =
        ctx.s1g * (radial + clamped) + Ivl::from(ctx.g) * Ivl::from(d_max) + Ivl::from(rounding);
    (bound.is_finite() && bound.hi.is_finite()).then_some(bound.hi)
}

/// Builds the cone context shared across every Bézier piece of [`cone_curve_gap_bound`].
fn cone_curve_ctx(k: &Kernel, cone: &Cone) -> Option<ConeCurveCtx> {
    let rev = &cone.rev;
    let position = &rev.position;
    let (o, x, y, z) = (
        ivl3(position.origin()),
        ivl3(position.x_axis()),
        ivl3(position.y_axis()),
        ivl3(position.z_axis()),
    );
    let axes = [x, y, z];
    let mut g2 = zero();
    for (i, a) in axes.iter().enumerate() {
        for (j, b) in axes.iter().enumerate() {
            let e = dot3(a, b) - Ivl::from(if i == j { 1.0 } else { 0.0 });
            g2 = g2 + e * e;
        }
    }
    let g = g2.sqrt().hi;
    let s1g = (Ivl::from(1.0) + Ivl::from(g)).sqrt();
    let (r0, t) = (cone.base_radius, cone.tan_semi_angle());
    let angles = rev.anal_uv_domain.u_interval();
    let heights = rev.anal_uv_domain.v_interval();
    let (a0, a1, mut h0, mut h1) = (angles.min(), angles.max(), heights.min(), heights.max());
    if ![r0, t, a0, a1].iter().all(|v| v.is_finite()) || h0.is_nan() || h1.is_nan() {
        return None;
    }
    let mut big = a0.abs().max(a1.abs()) + 721.0;
    let angular = if a1 - a0 >= 360.0 - slack(a0.abs() + a1.abs()) {
        // Whole-turn cone: prove that the NURB sweep covers the full polar circle and add the
        // seam-snap angular tear (`seam_reach`) plus conversion slack.
        rev.base.gw_nurb()?;
        let circle = rev.polar_curve()?;
        let table = &rev.polar;
        if !table.has_curve || table.natural_knots.is_empty() || table.angles.is_empty() {
            return None;
        }
        let polar = stored_nurbs(&circle.base)?;
        let reach = seam_reach(k, circle, &polar)?;
        let (&g0, &g1) = (table.angles.first()?, table.angles.last()?);
        let c_anal = circle.anal_domain;
        let turn_slack = slack(
            a0.abs() + a1.abs() + g0.abs() + g1.abs() + c_anal.min().abs() + c_anal.max().abs(),
        );
        let (u_lo, u_hi) = if rev.is_out_of_bounds_enabled() {
            (c_anal.min(), c_anal.max())
        } else {
            (a0.max(c_anal.min()), a1.min(c_anal.max()))
        };
        let nat = circle.base.natural_interval();
        let nurb_domain = rev.base.natural_uv_domain();
        let (sweep_nurb, height_nurb) = if rev.swap_uv {
            (nurb_domain.v_interval(), nurb_domain.u_interval())
        } else {
            (nurb_domain.u_interval(), nurb_domain.v_interval())
        };
        if !(reach < 90.0
            && c_anal.length() >= 360.0 - turn_slack
            && u_hi - u_lo >= 360.0 - turn_slack
            && (g1 - g0).abs() >= 360.0 - turn_slack
            && sweep_nurb.min() <= nat.min()
            && sweep_nurb.max() >= nat.max())
        {
            return None;
        }
        // Restrict heights to the image of the NURB's linear interval when unbounded without
        // linear mapping (`HeightMap::Sign`).
        let linear = rev.is_bounded().ok()?
            || crate::surface::cone::p1::unbounded_maps_linearly(
                cone.inside_out,
                &heights,
                &height_nurb,
            );
        if !linear {
            let (nh0, nh1) = if cone.inside_out {
                (-height_nurb.max(), -height_nurb.min())
            } else {
                (height_nurb.min(), height_nurb.max())
            };
            h0 = h0.max(nh0);
            h1 = h1.min(nh1);
            if h0 > h1 {
                return None;
            }
        }
        if !(h0.is_finite() && h1.is_finite()) {
            return None;
        }
        big = big.max(c_anal.min().abs().max(c_anal.max().abs()) + 721.0);
        let missing = (360.0 - (u_hi - u_lo)).max(0.0);
        ConeAngular::WholeTurn {
            seam_dx_deg: reach + missing + slack(a0.abs() + a1.abs() + 360.0),
        }
    } else {
        ConeAngular::Partial { a0, a1 }
    };
    Some(ConeCurveCtx {
        o,
        axes,
        g,
        s1g,
        r0,
        t,
        angular,
        h0,
        h1,
        big,
    })
}

/// Proved upper bound on the distance from every point of the piecewise rational Bézier curve
/// `cn` over `[lo, hi]` to the cone (or cylinder) `cone` over its STEP domain, in closed form.
///
/// With `F = [X Y Z]` the stored frame, `g ≥ ‖FᵀF − I‖` and `d = C − O`, the surface's
/// exact formula `E(x, v) = O + F (R(v) cos x°, R(v) sin x°, v)`, `R(v) = R0 + t v`, has
/// `C − E = F (Fᵀd − e) + (I − FFᵀ) d`, `e = (R cos x°, R sin x°, v)` (as in
/// [`cone_net_residual`]). Taken at the curve point's own height `v = (Fᵀd)_z` and angle `x`
/// (that of `((Fᵀd)_x, (Fᵀd)_y)`), `|Fᵀd − e| = |ρ − R(v)|`, `ρ` the length of that pair. In
/// homogeneous form, with `c_i = Fᵀ(P_i − O) w_i` and `W = Σ w_i B_i`,
///
/// `|ρ − R(v)| = |N| / (W² (ρ + R(v)))`, `N = c_x² + c_y² − (R0 W + t c_z)²`,
///
/// a polynomial of degree `2p` in Bernstein form ([`super::bernstein_product`]; Farouki and
/// Rajan, "Algorithms for polynomials in Bernstein form", 1988), as `W²` is with positive
/// coefficients: `M = N / W² = ρ² − R²` lies in the hull of the ratios `N_k / (W²)_k`.
/// `ρ + R(v) ≥ R_min + √(R_min² + M_lo)` over the heights `v`, with `R_min > 0`.
///
/// For a partial-turn cone, each Bézier piece's angular sector (under half a turn) is compared
/// against `[a0, a1]`. For a whole-turn cone whose NURB covers its polar circle over a full
/// turn, every angle is reached by the polar converter except the seam-snap window bounded by
/// [`seam_reach`] (`#31025`), so `Δx` is bounded by `seam_reach + slack`. For a multi-piece
/// Bézier chain (such as a full circle NURBS), each overlapping segment (clipped to `[lo, hi]`
/// with [`super::bezier_part`] when partial) is bounded and the largest bound is returned,
/// polling cancellation between spans.
///
/// Returns `Ok(None)` (the bisection decides) for a curve that is not a clamped piecewise
/// Bézier chain of degree at most [`CURVE_MAX_DEGREE`] with positive finite weights, a
/// partial-turn piece spanning half a turn or more, a whole-turn cone without a proved polar
/// seam reach, `R_min ≤ 0`, or a non-finite bound.
///
/// # Errors
///
/// [`crate::SolidError::Cancelled`] when the kernel's cancel token fires during a multi-span
/// Bézier chain traversal.
pub(super) fn cone_curve_gap_bound(
    k: &Kernel,
    cone: &Cone,
    cn: &NurbsCurve,
    [lo, hi]: [f64; 2],
) -> Result<Option<f64>> {
    let p = cn.p;
    if !(lo.is_finite() && hi.is_finite() && lo < hi) || p == 0 || p > CURVE_MAX_DEGREE {
        return Ok(None);
    }
    if cn.pw.len() != 4 * cn.n
        || !crate::surface::surface::trim_row_gap::bezier_chain(&cn.u, p, cn.n)
    {
        return Ok(None);
    }
    let breaks = super::distinct_knots(&cn.u);
    let (Some(&d0), Some(&d1)) = (breaks.first(), breaks.last()) else {
        return Ok(None);
    };
    if !(d0 <= lo && hi <= d1) {
        return Ok(None);
    }
    let Some(ctx) = cone_curve_ctx(k, cone) else {
        return Ok(None);
    };
    let mut worst = 0.0_f64;
    let mut covered = false;
    for (j, span_ends) in breaks.windows(2).enumerate() {
        if j > 0 {
            k.check_cancelled(OP)?;
        }
        let &[t0, t1] = span_ends else {
            return Ok(None);
        };
        if t1 <= lo || t0 >= hi {
            continue;
        }
        let mut pts = Vec::new();
        for i in 0..=p {
            let Some(idx) = j.checked_mul(p).and_then(|v| v.checked_add(i)) else {
                return Ok(None);
            };
            let Some(s) = cn.pw.get(4 * idx..4 * idx + 4) else {
                return Ok(None);
            };
            let (Some(&px), Some(&py), Some(&pz), Some(&wi)) =
                (s.first(), s.get(1), s.get(2), s.get(3))
            else {
                return Ok(None);
            };
            if !(wi.is_finite() && wi > 0.0 && px.is_finite() && py.is_finite() && pz.is_finite()) {
                return Ok(None);
            }
            pts.push([Ivl::from(px), Ivl::from(py), Ivl::from(pz), Ivl::from(wi)]);
        }
        let piece = if lo > t0 || hi < t1 {
            let Some(clipped) = super::bezier_part(&pts, [t0, t1], [lo.max(t0), hi.min(t1)]) else {
                return Ok(None);
            };
            clipped
        } else {
            pts
        };
        let Some(b) = cone_bezier_piece_bound(&ctx, &piece) else {
            return Ok(None);
        };
        worst = worst.max(b);
        covered = true;
    }
    Ok((covered && worst.is_finite()).then_some(worst))
}

/// Reusable scratch buffers carried across pieces of [`enclose`] / [`bisect`] so
/// [`Setup::piece`], [`Setup::events`], and [`Setup::linear_span`] avoid per-piece heap
/// allocations while keeping every floating-point operation bit-for-bit identical.
#[derive(Default)]
struct PieceScratch {
    xs: Vec<[f64; 2]>,
    vs: Vec<[f64; 2]>,
    constants: Vec<f64>,
    exact: Vec<f64>,
    turned: Vec<[f64; 2]>,
    shifted: Vec<f64>,
    clamps: Vec<f64>,
    rows: Vec<Row>,
    basis: Vec<Poly>,
    g: Vec<Poly>,
}

/// Writes the `j`-th basis of the span `k` (degree `p`) as a polynomial about `m` into `out`.
fn basis_polys_into(knots: &[f64], k: usize, p: usize, m: f64, out: &mut Vec<Poly>) {
    out.clear();
    with_ders_basis(knots, k, p, Ivl::from(m), p, |ders, stride| {
        for i in 0..=p {
            let mut poly = Poly::zeros(p + 1);
            for d in 0..=p {
                let v =
                    ders.get(d * stride + i).copied().unwrap_or_else(zero) * inverse_factorial(d);
                if let Some(slot) = poly.get_mut(d) {
                    *slot = v;
                }
            }
            out.push(poly);
        }
    });
}

/// `Σ_k e_k c_k` of three polynomials.
fn combine(c: &[Poly], e: &[Ivl; 3]) -> Poly {
    let mut out = Poly::new();
    for (ck, &ek) in c.iter().zip(e) {
        add_scaled(&mut out, ck, ek);
    }
    out
}

/// `Σ|c_j| ρ^j`, every power counted.
fn size(c: &[Ivl], rho: f64) -> f64 {
    magnitude(c, rho, 0)
}

impl Setup<'_> {
    /// The rounding of the STEP formula at angles of size at most `big` degrees and heights
    /// of size at most `v`: `|S − E|`, rounded up.
    fn evaluation(&self, big: f64, v: f64) -> f64 {
        formula_rounding(
            [&self.o, &self.x, &self.y, &self.z],
            self.r0,
            self.t,
            big,
            v,
        )
    }

    /// The angle hull, angle error and the circle's `|a|` at a piece: `None` where the piece
    /// must be cut (the hull or the evaluation's accuracy not proved), else `(θ hull in
    /// degrees, |a|_lo, |a|_hi, a's polynomials, |a|² polynomial, the inversion's error in
    /// degrees)`.
    #[allow(clippy::type_complexity)]
    fn angle(
        &self,
        kp: usize,
        ders: &[Ivl],
        stride: usize,
        rho: f64,
    ) -> Option<([f64; 2], f64, f64, [Poly; 2], Poly, f64)> {
        let cp = &self.polar;
        let tp = curve_taylor_with_ders(cp, kp, ders, stride);
        let [px, py, pz, wp] = &tp;
        let shift_coord = |pk: &Poly, ck: Ivl| {
            let mut d = pk.clone();
            add_scaled(&mut d, wp, Ivl::from(0.0) - ck);
            d
        };
        let rel = [
            shift_coord(px, self.c[0]),
            shift_coord(py, self.c[1]),
            shift_coord(pz, self.c[2]),
        ];
        let ax = combine(&rel, &self.xc);
        let mut ay = Poly::new();
        add_scaled(&mut ay, &combine(&rel, &self.yc), Ivl::from(self.f));
        let w = range(wp, rho);
        if !(w.lo > 0.0 && w.is_finite()) {
            return None;
        }
        // the hull of the direction about the middle's
        let reference = [range(&ax, 0.0).mid(), range(&ay, 0.0).mid()];
        let [rx, ry] = reference;
        if !(rx.is_finite() && ry.is_finite()) || (rx == 0.0 && ry == 0.0) {
            return None;
        }
        let mut cr = Poly::new();
        add_scaled(&mut cr, &ay, Ivl::from(rx));
        add_scaled(&mut cr, &ax, Ivl::from(-ry));
        let mut dt = Poly::new();
        add_scaled(&mut dt, &ax, Ivl::from(rx));
        add_scaled(&mut dt, &ay, Ivl::from(ry));
        let (cr, dt) = (range(&cr, rho), range(&dt, rho));
        if !(dt.lo > 0.0 && cr.is_finite() && dt.is_finite()) {
            return None;
        }
        let q = cr / dt;
        if !q.is_finite() {
            return None;
        }
        // (libm atan within 2 ulps; atan2 likewise)
        let widen = |x: f64| 4.5e-16 * x.abs() + 1.0e-300;
        let (plo, phi) = (det::atan(q.lo), det::atan(q.hi));
        let phi_ivl = Ivl::new(plo - widen(plo), phi + widen(phi));
        let base = det::atan2(ry, rx);
        let theta = (Ivl::new(base - 9.0e-16, base + 9.0e-16) + phi_ivl) * Ivl::from(180.0) / pi();
        let norm_ref = (Ivl::from(rx) * Ivl::from(rx) + Ivl::from(ry) * Ivl::from(ry)).sqrt();
        let a_lo = (dt / norm_ref).lo;
        let mut aa = square_poly(&ax);
        let ay2 = square_poly(&ay);
        let a_hi = (range(&aa, rho) + range(&ay2, rho)).sqrt().hi;
        add_scaled(&mut aa, &ay2, Ivl::from(1.0));
        if !(a_lo > 0.0 && theta.is_finite() && a_hi.is_finite()) {
            return None;
        }
        // A2: the evaluated point's error, from the span's control points
        let p = cp.p;
        let gp = Ivl::from(3.0 * gamma(8.0 * p as f64 + 8.0));
        let mut xk = [0.0_f64; 3];
        for i in 0..=p {
            let base = 4 * (kp + i).checked_sub(p)?;
            let w = Ivl::from(*cp.pw.get(base + 3)?);
            for (k, slot) in xk.iter_mut().enumerate() {
                let c = Ivl::from(*cp.pw.get(base + k)?) / w;
                *slot = slot.max(c.mag());
            }
        }
        let u = Ivl::from(U);
        let g3 = Ivl::from(gamma(3.0));
        let (mut e_dx, mut e_dy, mut dy_size) = (zero(), zero(), zero());
        for (k, &x) in xk.iter().enumerate() {
            let eps = gp * Ivl::from(x);
            let ck = Ivl::from(self.c.get(k)?.mag());
            let size = Ivl::from(x) + eps + ck;
            let e_vec = eps + u * size;
            let (xa, ya) = (
                Ivl::from(self.xc.get(k)?.mag()),
                Ivl::from(self.yc.get(k)?.mag()),
            );
            e_dx = e_dx + e_vec * xa + g3 * size * xa;
            e_dy = e_dy + e_vec * ya + g3 * size * ya;
            dy_size = dy_size + size * ya;
        }
        let f = Ivl::from(self.f.abs());
        let e_y = f * e_dy + u * f * (dy_size + e_dy);
        let delta = (e_dx + e_y) * Ivl::from(1.01);
        // |a| Euclidean: the homogeneous one over the weight
        let a_euclid = Ivl::from(a_lo) / Ivl::from(w.hi);
        if !(delta.is_finite() && delta.hi <= 0.5 * a_euclid.lo) {
            return None;
        }
        // asin(Δ/|a|) ≤ (π/3) Δ/|a| radians (Δ ≤ |a|/2), in degrees 60 Δ/|a|; then A3 for
        // atan2, the turn and degrees
        let a2 = (Ivl::from(60.0) * delta / a_euclid * Ivl::from(1.03)).hi;
        let inversion = a2 + 3.0e-13;
        Some(([theta.lo, theta.hi], a_lo, a_hi, [ax, ay], aa, inversion))
    }

    /// Whether `[s0, s1]` meets the window `|σ − c| ≤ w`.
    fn meets([s0, s1]: [f64; 2], c: f64, w: f64) -> bool {
        s0 <= c + w && s1 >= c - w
    }

    /// The half-width of the end-snap window about `c` (inflated past rounding).
    fn snap_window(c: f64) -> f64 {
        EFF_ZERO + 1.0e-15 * (1.0 + c.abs())
    }

    /// The half-width of the table's turn window about `c`.
    fn turn_window(&self, c: f64) -> f64 {
        self.scaled_zero.abs() * (1.0 + 8.0 * U) + 8.0 * U * c.abs() + 1.0e-300
    }

    /// The window edges of the sweep direction: the pieces are cut there.
    fn window_cuts(&self) -> Vec<f64> {
        let mut out = Vec::new();
        // the end-snap windows cut at twice their half-width: far past the rounding of
        // `c ± w` (an ulp of `c`, under `1e-15 (1 + |c|) ≤ w`), so the piece next to a window
        // does not meet it (the window, `1e-12` wide, is under the bisection's floor, and a
        // neighbour meeting it would take the snap's constant over its whole width)
        for c in self.nat {
            let w = 2.0 * Self::snap_window(c);
            out.extend([c - w, c + w]);
        }
        for c in self.knot_ends {
            let w = self.turn_window(c) * (1.0 + 1.0e-6) + 1.0e-300;
            out.extend([c - w, c + w]);
        }
        out
    }

    /// The constants the conversion may output over the piece instead of the inverted angle,
    /// and the largest angle magnitude it may give: `(farthest constant from θ, angles' size,
    /// whether cutting the piece can narrow the farthest)`.
    fn events(
        &self,
        piece: [f64; 2],
        theta: [f64; 2],
        inversion: f64,
        scratch: &mut PieceScratch,
    ) -> (f64, f64, bool) {
        let z = EFF_ZERO_DEG * (1.0 + 1.0e-9) + self.a4;
        let [a0, a1] = self.angular;
        let e = self.a4;
        let err = inversion + e;
        let psi = [theta[0] - err, theta[1] + err];
        // the inverted angles: hulls of values congruent to an angle within `err` of `θ`
        // modulo 360 (`atan2` made positive: `[0, 360]` up to its rounding; kept where
        // within `EFF_ZERO_DEG` of the domain, else wrapped into `[a0, a0 + 360]` or a turn
        // below)
        scratch.xs.clear();
        // (`Extent1d::contains_periodic_value`: an angle within `EFF_ZERO_DEG` of the domain
        // is output as it is; any other is wrapped into `[a0, a0 + 360)`, then output there
        // when within `EFF_ZERO_DEG` of the domain, or a turn down from near `a0 + 360`, into
        // `[a0 − z, a1 + z]`, or else as wrapped, outside the domain)
        scratch.vs.clear();
        representatives(psi, [-e, 360.0 + e], &mut scratch.vs);
        let outside = [
            a1 + EFF_ZERO_DEG - 2.0 * e,
            a0 + 360.0 - EFF_ZERO_DEG + 2.0 * e,
        ];
        // `PolarConverter::convert_to_polar_parameter` (#34632) shifts an angle wrapped above
        // `a1` down by 360° whenever `a0 - (x - 360) < x - a1`, keeping it on the nearer side
        // of `[a0, a1]` (so linear clamping in `Cone::evaluate_step_into` clamps to `a0` instead
        // of jumping across the arc to `a1`). Split `outside` at its midpoint with slack `s_mid`
        // so both branches remain soundly enclosed near the tie.
        let mid_gap = 0.5 * (a1 + a0 + 360.0);
        let s_mid = slack(a0.abs() + a1.abs() + 360.0);
        let outside_ranges: [[f64; 2]; 2] = if outside[0] <= outside[1] && mid_gap.is_finite() {
            let hi = [outside[0], outside[1].min(mid_gap + s_mid)];
            let lo_start = outside[0].max(mid_gap - s_mid);
            let lo = if lo_start <= outside[1] {
                [lo_start - 360.0 - e, outside[1] - 360.0 + e]
            } else {
                [1.0, 0.0]
            };
            [hi, lo]
        } else {
            [outside, [1.0, 0.0]]
        };
        for &[lo, hi] in &scratch.vs {
            let (ilo, ihi) = (lo.max(a0 - z), hi.min(a1 + z));
            if ilo <= ihi {
                scratch.xs.push([ilo, ihi]);
            }
            let below = [lo, hi.min(a0 - EFF_ZERO_DEG + e)];
            let above = [lo.max(a1 + EFF_ZERO_DEG - e), hi];
            for part in [below, above] {
                if part[0] <= part[1] {
                    representatives(part, [a0 - z, a1 + z], &mut scratch.xs);
                    for range in outside_ranges {
                        representatives(part, range, &mut scratch.xs);
                    }
                }
            }
        }
        // the constants the conversion outputs exactly: the end snaps
        scratch.constants.clear();
        let [start, end] = self.nat;
        if Self::meets(piece, start, Self::snap_window(start)) {
            scratch.constants.push(self.snaps[0]);
        }
        if Self::meets(piece, end, Self::snap_window(end)) {
            scratch.constants.push(self.snaps[1]);
        }
        // the seam: the snap needs the evaluated point within the approximation tolerance of
        // the domain end's, so its output `a0` is at most the turn's gap `a0 − a1` and the
        // end's reach from `â`
        let mut seam = (0.0_f64, false);
        let mut seam_out = None;
        if (self.length - 360.0).abs() <= z && nearest(a1, psi) <= z {
            seam_out = Some(a0);
            let (f, n) = (farthest(a0, theta), nearest(a0, theta));
            seam = match self.seam_reach {
                Some(r) => (
                    f.min(circular(a0 - a1) + slack(a0.abs() + a1.abs()) + r),
                    false,
                ),
                None => (f, f > 2.0 * n + inversion + e),
            };
        }
        // the turns at the table's ends (the angle modulo 360 kept): an inverted angle within
        // `EFF_ZERO_DEG` of a table end moved a turn, an exact output moved likewise
        scratch.exact.clear();
        scratch.exact.extend(scratch.constants.iter().copied());
        if let Some(s) = seam_out {
            scratch.exact.push(s);
        }
        for (kt, a, shift) in self.turns {
            if !Self::meets(piece, kt, self.turn_window(kt)) {
                continue;
            }
            scratch.turned.clear();
            for &[lo, hi] in &scratch.xs {
                if lo <= a + z && hi >= a - z {
                    scratch
                        .turned
                        .push([lo.max(a - z) + shift - e, hi.min(a + z) + shift + e]);
                }
            }
            scratch.shifted.clear();
            for &c in &scratch.exact {
                if (c - a).abs() <= z {
                    scratch.shifted.push(c + shift);
                }
            }
            scratch.xs.extend(scratch.turned.iter().copied());
            scratch.exact.extend(scratch.shifted.iter().copied());
        }
        let mut big = 0.0_f64;
        for &[lo, hi] in &scratch.xs {
            big = big.max(lo.abs()).max(hi.abs());
        }
        for &c in &scratch.exact {
            big = big.max(c.abs());
        }
        if !big.is_finite() {
            big = self.big;
        }
        // the clamp into the cone's domain: an inverted angle below `cmin` (above `cmax`)
        // output as `cmin` (`cmax`), at most its farthest from the angles it replaces plus
        // their error from `θ`; an exact output clamped, at most its farthest from `θ`
        scratch.clamps.clear();
        if let Some(([cmin, cmax], _)) = self.clamp {
            for &[lo, hi] in &scratch.xs {
                if lo < cmin {
                    scratch.clamps.push(
                        farthest(cmin, theta).min(farthest(cmin, [lo, hi.min(cmin)]) + err + e),
                    );
                }
                if hi > cmax {
                    scratch.clamps.push(
                        farthest(cmax, theta).min(farthest(cmax, [lo.max(cmax), hi]) + err + e),
                    );
                }
            }
            for &c in &scratch.exact {
                if c < cmin {
                    scratch.constants.push(cmin);
                }
                if c > cmax {
                    scratch.constants.push(cmax);
                }
            }
            big = big.min(cmin.abs().max(cmax.abs()));
        }
        let (mut far, mut narrows) = seam;
        for &f in &scratch.clamps {
            far = far.max(f);
        }
        for &c in &scratch.constants {
            let (f, n) = (farthest(c, theta), nearest(c, theta));
            far = far.max(f);
            // cutting the piece can bring this constant's farthest down to its nearest
            narrows |= f > 2.0 * n + inversion + e;
        }
        (far, big, narrows)
    }

    /// The bound over the sweep piece `[s0, s1]` (inside one span of the net's rows and of
    /// the polar circle) and the whole linear direction.
    fn piece(&self, [s0, s1]: [f64; 2], can_split: bool, scratch: &mut PieceScratch) -> Piece {
        let m = if s0 == s1 { s0 } else { 0.5 * (s0 + s1) };
        let rho = (Ivl::from(s1) - Ivl::from(m))
            .hi
            .max((Ivl::from(m) - Ivl::from(s0)).hi);
        let [n0, n1] = self.nat;
        if !(s0 >= n0 && s1 <= n1 && rho.is_finite()) {
            return Piece::Loose;
        }
        let cp = &self.polar;
        let Some(kp) = span_holding(cp, m, [s0, s1]) else {
            return Piece::Loose;
        };
        with_ders_basis(
            &cp.u,
            kp,
            cp.p,
            Ivl::from(m),
            cp.p,
            |polar_ders, p_stride| {
                let Some((theta, a_lo, a_hi, [ax, ay], aa, inversion)) =
                    self.angle(kp, polar_ders, p_stride, rho)
                else {
                    return if can_split {
                        Piece::Split
                    } else {
                        Piece::Loose
                    };
                };
                let (far, big, narrows) = self.events([s0, s1], theta, inversion, scratch);
                let base = inversion + self.a4;
                if far > 2.0 * base
                    && narrows
                    && can_split
                    && s1 - s0 > 4.0 * EFF_ZERO * (1.0 + m.abs())
                {
                    return Piece::Split;
                }
                let alpha_deg = base.max(far + self.a4);
                let chord = (Ivl::from(alpha_deg) * pi() / Ivl::from(180.0)).hi.min(2.0);
                // the rows
                let Some(first) = self.rows.first() else {
                    return Piece::Loose;
                };
                let Some(ks) = span_holding(first, m, [s0, s1]) else {
                    return Piece::Loose;
                };
                let eval_rows =
                    |row_ders: &[Ivl], r_stride: usize, rows_out: &mut Vec<Row>| -> bool {
                        rows_out.clear();
                        let mut prev_cyl: Option<(Poly, Poly, Poly, f64)> = None;
                        for row in &self.rows {
                            let Some((r, cyl_key)) = self.row(
                                row,
                                ks,
                                row_ders,
                                r_stride,
                                rho,
                                &ax,
                                &ay,
                                &aa,
                                a_lo,
                                a_hi,
                                prev_cyl.as_ref(),
                            ) else {
                                return false;
                            };
                            if let Some(key) = cyl_key {
                                prev_cyl = Some(key);
                            }
                            rows_out.push(r);
                        }
                        true
                    };
                let same_basis = first.p == cp.p && ks == kp && first.u == cp.u;
                let rows_ok = if same_basis {
                    eval_rows(polar_ders, p_stride, &mut scratch.rows)
                } else {
                    with_ders_basis(
                        &first.u,
                        ks,
                        first.p,
                        Ivl::from(m),
                        first.p,
                        |row_ders, r_stride| eval_rows(row_ders, r_stride, &mut scratch.rows),
                    )
                };
                if !rows_ok {
                    return Piece::Loose;
                }
                // the linear direction's spans
                let (lk, q, nl) = self.lam;
                let (e0, e1) = (knot(lk, q as isize), knot(lk, nl as isize));
                let mut worst = 0.0_f64;
                let mut k = q;
                while k < nl {
                    let (l0, l1) = (knot(lk, k as isize), knot(lk, k as isize + 1));
                    k += 1;
                    if !(l0 < l1 && l0 >= e0 && l1 <= e1) {
                        continue;
                    }
                    match self.linear_span(scratch, k - 1, [l0, l1], rho, chord, big) {
                        Some(b) => worst = worst.max(b),
                        None => return Piece::Loose,
                    }
                }
                if worst.is_finite() {
                    Piece::Bound(worst)
                } else {
                    Piece::Loose
                }
            },
        )
    }

    /// One row's polynomials and bounds at a piece. For cylinders (`self.t == 0.0`), rows
    /// sharing identical `(bx, by, w)` reuse `t3` directly without recomputing `cross`,
    /// `dotp`, `dotp²`, `c²`, and `aa * c²`.
    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    fn row(
        &self,
        row: &NurbsCurve,
        ks: usize,
        ders: &[Ivl],
        stride: usize,
        rho: f64,
        ax: &[Ivl],
        ay: &[Ivl],
        aa: &[Ivl],
        a_lo: f64,
        a_hi: f64,
        prev_cyl: Option<&(Poly, Poly, Poly, f64)>,
    ) -> Option<(Row, Option<(Poly, Poly, Poly, f64)>)> {
        let tr = curve_taylor_with_ders(row, ks, ders, stride);
        let [nx, ny, nz, w] = &tr;
        let shift_coord = |nk: &Poly, ok: Ivl| {
            let mut d = nk.clone();
            add_scaled(&mut d, w, Ivl::from(0.0) - ok);
            d
        };
        let d = [
            shift_coord(nx, self.o[0]),
            shift_coord(ny, self.o[1]),
            shift_coord(nz, self.o[2]),
        ];
        let w_lo = range(w, rho).lo;
        let positive = w_lo > 0.0;
        if !positive {
            return None;
        }
        let (bx, by, zz) = (
            combine(&d, &self.x),
            combine(&d, &self.y),
            combine(&d, &self.z),
        );
        let is_cyl = self.t == 0.0;
        let cached_t3 = if is_cyl {
            prev_cyl.and_then(|(pbx, pby, pw, pt3)| {
                (*bx == **pbx && *by == **pby && **w == **pw).then_some(*pt3)
            })
        } else {
            None
        };
        let t3 = if let Some(t3) = cached_t3 {
            t3
        } else {
            // across: cross(a, b_j)
            let mut cross = mul(ax, &by);
            add_scaled(&mut cross, &mul(ay, &bx), Ivl::from(-1.0));
            let perp = range(&cross, rho).mag();
            // along: dot(a, b_j) − |a| c_j, through dot² − |a|² c²
            let mut dotp = mul(ax, &bx);
            add_scaled(&mut dotp, &mul(ay, &by), Ivl::from(1.0));
            let mut c = Poly::new();
            add_scaled(&mut c, w, Ivl::from(self.r0));
            add_scaled(&mut c, &zz, Ivl::from(self.t));
            let mut diff = square_poly(&dotp);
            add_scaled(&mut diff, &mul(aa, &square_poly(&c)), Ivl::from(-1.0));
            let big_m = size(&diff, rho);
            let (dr, crr) = (range(&dotp, rho), range(&c, rho));
            let mut e = (Ivl::from(dr.mag()) + Ivl::from(a_hi) * Ivl::from(crr.mag())).hi;
            let same = (dr.lo >= 0.0 && crr.lo >= 0.0) || (dr.hi <= 0.0 && crr.hi <= 0.0);
            if same && big_m.is_finite() {
                e = e.min(Ivl::from(big_m).sqrt().hi);
                let den = Ivl::from(dr.mig()) + Ivl::from(a_lo) * Ivl::from(crr.mig());
                if den.lo > 0.0 {
                    e = e.min((Ivl::from(big_m) / den).hi);
                }
            }
            ((Ivl::from(perp) + Ivl::from(e)) / (Ivl::from(a_lo) * Ivl::from(w_lo))).hi
        };
        let reach = d
            .iter()
            .fold(zero(), |acc, dk| {
                let r = Ivl::from(range(dk, rho).mag());
                acc + r * r
            })
            .sqrt();
        let to_origin = (reach / Ivl::from(w_lo)).hi;
        if !(t3.is_finite() && to_origin.is_finite()) {
            return None;
        }
        let next_cyl = (is_cyl && prev_cyl.is_none()).then(|| (bx, by, w.clone(), t3));
        Some((
            Row {
                w: w.clone(),
                zz,
                w_lo,
                t3,
                to_origin,
            },
            next_cyl,
        ))
    }

    /// The bound over a sweep piece (`scratch.rows`, `rho`, the chord of its angle error and the
    /// angles' size) and the linear span `k` over `[l0, l1]`.
    fn linear_span(
        &self,
        scratch: &mut PieceScratch,
        k: usize,
        [l0, l1]: [f64; 2],
        rho: f64,
        chord: f64,
        big: f64,
    ) -> Option<f64> {
        let (lk, q, _) = self.lam;
        let lm = 0.5 * (l0 + l1);
        let rl = (Ivl::from(l1) - Ivl::from(lm))
            .hi
            .max((Ivl::from(lm) - Ivl::from(l0)).hi);
        basis_polys_into(lk, k, q, lm, &mut scratch.basis);
        let h_mid = self.map.at(Ivl::from(lm));
        let h_poly = Poly::from_slice(&[h_mid, self.map.slope()]);
        // G = Σ_j B_j (h W_j − zz_j), by powers of μ
        let g_len = q + 2;
        if scratch.g.len() < g_len {
            scratch.g.resize_with(g_len, Poly::new);
        }
        for slot in scratch.g.iter_mut().take(g_len) {
            slot.clear();
        }
        let (mut w_lo, mut t3, mut to_origin) = (f64::INFINITY, 0.0_f64, 0.0_f64);
        for (i, b) in scratch.basis.iter().enumerate() {
            let j = (k + i).checked_sub(q)?;
            let row = scratch.rows.get(j)?;
            w_lo = w_lo.min(row.w_lo);
            t3 = t3.max(row.t3);
            to_origin = to_origin.max(row.to_origin);
            let bh = mul(b, &h_poly);
            for (pw, slot) in scratch.g.iter_mut().take(g_len).enumerate() {
                if let Some(&c) = bh.get(pw) {
                    add_scaled(slot, &row.w, c);
                }
                if let Some(&c) = b.get(pw) {
                    add_scaled(slot, &row.zz, Ivl::from(0.0) - c);
                }
            }
        }
        let mut g_size = zero();
        let mut power = Ivl::from(1.0);
        for slot in scratch.g.iter().take(g_len) {
            g_size = g_size + Ivl::from(size(slot, rho)) * power;
            power = power * Ivl::from(rl);
        }
        // the heights: the map's, its rounding, the clamp's reach
        let h = self.map.at(Ivl::new(l0, l1));
        let e_y = self.map.rounding(h);
        let mut v = h + Ivl::new(-e_y, e_y);
        let mut reach = 0.0_f64;
        if let Some((_, [b0, b1])) = self.clamp {
            reach = (b0 - h.lo).max(h.hi - b1).max(0.0);
            v = Ivl::new(v.lo.max(b0).min(b1), v.hi.min(b1).max(b0));
        }
        let dv = Ivl::from(e_y) + Ivl::from(reach) + g_size / Ivl::from(w_lo);
        let radius = (Ivl::from(self.r0) + Ivl::from(self.t) * v).mag();
        let (s1g, g) = self.frame;
        let total = Ivl::from(self.evaluation(big, v.mag()))
            + Ivl::from(s1g)
                * (Ivl::from(t3)
                    + (Ivl::from(self.t.abs()) + Ivl::from(1.0)) * dv
                    + Ivl::from(radius) * Ivl::from(chord))
            + Ivl::from(g) * Ivl::from(to_origin);
        total.is_finite().then_some(total.hi)
    }
}

/// Not upstream (#20643): an upper bound on `|S(σ, λ) − N(σ, λ)|` over the whole parameter
/// box of `net`, `S` the cone `cone` as it evaluates its point at the net's parameters and `N`
/// the net's exact point (see the module docs). `None` where it is not enclosed: the cone's
/// polar conversion not set up, a weight of the net's not proved positive, or a bound that is
/// not finite.
///
/// # Errors
///
/// The kernel's cancelled status (polled once per piece of the sweep).
#[cfg(test)]
pub(super) fn cone_net_residual(k: &Kernel, cone: &Cone, net: &Nurbs) -> Result<Option<f64>> {
    cone_net_residual_within(k, cone, net, None)
}

/// [`cone_net_residual`] over the net's parameters whose sweep coordinate is in `window`'s
/// (`[[u0, u1], [v0, v1]]`, the net's `(u, v)`; the sweep direction's range taken, the
/// linear direction's whole range kept): the distance from the net to the cone at every
/// parameter of the net in that box. It is taken over the pieces of the whole net's sweep
/// partition (its knots, the polar knots and the snap windows' cuts) that meet that range, so
/// a piece is never cut inside a snap window. A piece reaching past that range is halved
/// toward it (halves outside it dropped), each half's bound capped by the piece's own, so
/// the bound is at most the whole net's. The whole net where `window` is `None`, or where its sweep range
/// does not meet the net's (a bound over the whole net holds over any part of it).
///
/// A bound found is kept in the kernel's certificates ([`Proof::ConeNetResidual`]) under the
/// cone, its out-of-bounds flag, the net and the window's sweep range (all the sweep reads of
/// the window), with the kernel's tolerances (the
/// seam's reach reads its zone tolerance), and given back for the same inputs: a face move
/// carries every trim of its body again, and each trim's bound asks for this residual before
/// it looks for its own kept answer, so a plate's later holes swept the cylinder nets of every
/// hole before them again (#21609, #27064). The sweep reads nothing else (of the kernel, only
/// its cancelled status), so a kept bound is the one the sweep gives. `None` and a cancelled
/// sweep are not kept.
pub(super) fn cone_net_residual_within(
    k: &Kernel,
    cone: &Cone,
    net: &Nurbs,
    window: Option<[[f64; 2]; 2]>,
) -> Result<Option<f64>> {
    let base = residual_base(k, cone, net);
    let key = base.map(|base| residual_key(base, cone, window));
    if let Some(key) = key {
        let kept = certificates::lock(k).get(key, Rigor::Proved);
        if let Some(kept) = kept {
            k.check_cancelled(OP)?;
            return Ok(Some(kept));
        }
    }
    k.work_counters.add_cone_net_residual();
    let mut cancelled = false;
    let bound = enclose(k, cone, net, window, base, &mut cancelled);
    if cancelled {
        k.check_cancelled(OP)?;
    }
    if let (Some(key), Some(value)) = (key, bound) {
        certificates::keep_proved(k, key, value);
    }
    Ok(bound)
}

/// What every key [`cone_net_residual_within`] keeps a bound under starts with: everything the
/// sweep reads but the window (the cone's content, its out-of-bounds flag, which the content
/// leaves out as a solve's scope and which decides the clamp, the net's degrees, counts, knots
/// and control points), with the kernel's tolerances and fixes. `None` for a kernel that keeps
/// no memo or a cone with no digest.
fn residual_base(k: &Kernel, cone: &Cone, net: &Nurbs) -> Option<Digest> {
    certificates::key_digest(k, Proof::ConeNetResidual, true, |d| {
        cone.content(d)?;
        d.bool(cone.rev.is_out_of_bounds_enabled());
        let Nurbs {
            p,
            q,
            nu,
            nv,
            u,
            v,
            pw,
        } = net;
        for count in [*p, *q, *nu, *nv] {
            d.usize(count);
        }
        for numbers in [u, v, pw] {
            d.f64s(numbers);
        }
        Some(())
    })
}

/// The key [`cone_net_residual_within`] keeps its bound under: [`residual_base`] and the
/// window's sweep range.
fn residual_key(base: Digest, cone: &Cone, window: Option<[[f64; 2]; 2]>) -> ContentId {
    let mut d = base;
    // (of the window, the sweep reads only its sweep range: [`enclose`] takes the pieces of
    // the whole net's sweep partition that meet it and keeps the linear direction's whole
    // range. So boxes that differ only along the linear direction, the trims of a thread's
    // turns on its cylinder, share one bound)
    d.bool(window.is_some());
    if let Some([u, v]) = window {
        let swap = cone.rev.swap_uv;
        let [lo, hi] = if swap { v } else { u };
        d.bool(swap);
        d.f64(lo);
        d.f64(hi);
    }
    d.finish()
}

/// The keys a piece `[s0, s1]` of the whole net's sweep partition keeps its bound and its
/// count of cuts under: [`residual_base`], then a word no window key writes there (a window
/// key writes one or eighteen bytes after the base, a piece key twenty-four, so the two never
/// share bytes), and the piece.
fn piece_keys(base: Digest, [s0, s1]: [f64; 2]) -> [ContentId; 2] {
    [PIECE_BOUND, PIECE_CUTS].map(|what| {
        let mut d = base;
        d.u64(what);
        d.f64(s0);
        d.f64(s1);
        d.finish()
    })
}

/// The words [`piece_keys`] writes after the base: a piece's bound, and how many times its
/// bisection cut a piece.
const PIECE_BOUND: u64 = 0x5049_4543_4542_4e44;
const PIECE_CUTS: u64 = 0x5049_4543_4543_5554;

/// [`cone_net_residual`]'s enclosure; `cancelled` set (and `None`) where the kernel was
/// cancelled during the sweep.
fn enclose(
    k: &Kernel,
    cone: &Cone,
    net: &Nurbs,
    window: Option<[[f64; 2]; 2]>,
    base: Option<Digest>,
    cancelled: &mut bool,
) -> Option<f64> {
    let rev = &cone.rev;
    let circle = rev.polar_curve()?;
    let table = &rev.polar;
    if !table.has_curve || table.natural_knots.is_empty() || table.angles.is_empty() {
        return None;
    }
    if circle.radius_y == 0.0 {
        return None;
    }
    let position = &rev.position;
    let (o, x, y, z) = (
        ivl3(position.origin()),
        ivl3(position.x_axis()),
        ivl3(position.y_axis()),
        ivl3(position.z_axis()),
    );
    // g ≥ ‖FᵀF − I‖ (Frobenius)
    let axes = [x, y, z];
    let mut g2 = zero();
    for (i, a) in axes.iter().enumerate() {
        for (j, b) in axes.iter().enumerate() {
            let e = dot3(a, b) - Ivl::from(if i == j { 1.0 } else { 0.0 });
            g2 = g2 + e * e;
        }
    }
    let g = g2.sqrt().hi;
    let s1g = (Ivl::from(1.0) + Ivl::from(g)).sqrt().hi;
    // the height map
    let inside_out = cone.inside_out;
    let step_ivl = rev.anal_uv_domain.v_interval();
    let nurb_domain = rev.base.natural_uv_domain();
    let swap = rev.swap_uv;
    let nurb_ivl = if swap {
        nurb_domain.u_interval()
    } else {
        nurb_domain.v_interval()
    };
    let linear = rev.is_bounded().ok()?
        || crate::surface::cone::p1::unbounded_maps_linearly(inside_out, &step_ivl, &nurb_ivl);
    let map = if linear {
        if inside_out {
            HeightMap::Affine {
                s0: step_ivl.min(),
                n0: nurb_ivl.max(),
                l: -nurb_ivl.length(),
                ls: step_ivl.length(),
            }
        } else {
            HeightMap::Affine {
                s0: step_ivl.min(),
                n0: nurb_ivl.min(),
                l: nurb_ivl.length(),
                ls: step_ivl.length(),
            }
        }
    } else {
        HeightMap::Sign(if inside_out { -1.0 } else { 1.0 })
    };
    let clamp = (!rev.is_out_of_bounds_enabled()).then(|| {
        let u = rev.anal_uv_domain.u_interval();
        ([u.min(), u.max()], [step_ivl.min(), step_ivl.max()])
    });
    // the rows along the sweep direction
    let (sk, sp, sn, lk, lq, ln) = if swap {
        (&net.v, net.q, net.nv, &net.u, net.p, net.nu)
    } else {
        (&net.u, net.p, net.nv, &net.v, net.q, net.nv)
    };
    let sn = if swap { sn } else { net.nu };
    let mut rows = Vec::new();
    for j in 0..ln {
        let mut pw = Vec::new();
        for i in 0..sn {
            let at = if swap { j * net.nv + i } else { i * net.nv + j };
            pw.extend_from_slice(net.pw.get(4 * at..4 * at + 4)?);
        }
        rows.push(NurbsCurve {
            p: sp,
            n: sn,
            u: sk.clone(),
            pw,
        });
    }
    let polar = stored_nurbs(&circle.base)?;
    let seam_reach = seam_reach(k, circle, &polar);
    let nat = circle.base.natural_interval();
    let anal = circle.anal_domain;
    let (a0, a1) = (anal.min(), anal.max());
    let snaps = if circle.inside_out {
        [a1, a0]
    } else {
        [a0, a1]
    };
    let knots = &table.natural_knots;
    let angles = &table.angles;
    let (k0, k1) = (*knots.first()?, *knots.last()?);
    let (g0, g1) = (*angles.first()?, *angles.last()?);
    let scaled_zero = (k1 - k0) / 360.0 * EFF_ZERO_DEG;
    let mut big = a0.abs().max(a1.abs()).max(g0.abs()).max(g1.abs());
    if let Some(([cmin, cmax], _)) = clamp {
        big = big.max(cmin.abs()).max(cmax.abs());
    }
    let big = big + 721.0;
    let a4 = (Ivl::from(4.0 * U)
        * Ivl::from(big)
        * (Ivl::from(4.0) + Ivl::from(big) / Ivl::from(360.0)))
    .hi + 1.0e-12;
    // (#20643 review: a parameter that is NaN or infinite where it is taken as a number gives
    // no bound; an unbounded height or angle range is not taken as one, only checked for NaN)
    let finite = [
        a0,
        a1,
        g0,
        g1,
        k0,
        k1,
        nat.min(),
        nat.max(),
        circle.radius_x / circle.radius_y,
    ]
    .iter()
    .chain([cone.base_radius, cone.tan_semi_angle()].iter())
    .all(|v| v.is_finite());
    let affine = match map {
        HeightMap::Affine { s0, n0, l, ls } => [s0, n0, l, ls].iter().all(|v| v.is_finite()),
        HeightMap::Sign(_) => true,
    };
    let clamp_ok =
        clamp.is_none_or(|([u0, u1], [v0, v1])| ![u0, u1, v0, v1].iter().any(|v| v.is_nan()));
    if !(finite && affine && clamp_ok && !step_ivl.min().is_nan() && !step_ivl.max().is_nan()) {
        return None;
    }
    let position_c = circle.position;
    let mut setup = Setup {
        o,
        x,
        y,
        z,
        r0: cone.base_radius,
        t: cone.tan_semi_angle(),
        map,
        clamp,
        frame: (s1g, g),
        rows,
        lam: (lk, lq, ln),
        polar,
        c: ivl3(position_c.origin()),
        xc: ivl3(position_c.x_axis()),
        yc: ivl3(position_c.y_axis()),
        f: circle.radius_x / circle.radius_y,
        nat: [nat.min(), nat.max()],
        angular: [a0, a1],
        length: anal.length(),
        snaps,
        seam_reach,
        knot_ends: [k0, k1],
        turns: if circle.inside_out {
            [(k1, g0, -360.0), (k0, g1, 360.0)]
        } else {
            [(k0, g1, -360.0), (k1, g0, 360.0)]
        },
        scaled_zero,
        a4,
        big,
        loose: f64::INFINITY,
    };
    setup.loose = loose_bound(&setup, net)?;
    // the sweep pieces: cut at the knots and windows
    let (d0, d1) = (knot(sk, sp as isize), knot(sk, sn as isize));
    if !(d0 < d1 && d0.is_finite() && d1.is_finite()) {
        return None;
    }
    let mut cuts: Vec<f64> = vec![d0, d1];
    cuts.extend(sk.iter().copied());
    cuts.extend(setup.polar.u.iter().copied());
    cuts.extend(setup.window_cuts());
    let mut cuts: Vec<f64> = cuts
        .into_iter()
        .filter(|c| c.is_finite() && *c >= d0 && *c <= d1)
        .collect();
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    // (#20643: only the whole net's pieces that meet the sweep range of the caller's box, so
    // each piece is one the whole net's partition has, never one cut inside a snap window)
    let sweep = window.map(|[u, v]| if swap { v } else { u });
    if let Some([w0, w1]) = sweep {
        let first = cuts.iter().rposition(|c| *c <= w0).unwrap_or(0);
        let last = cuts
            .iter()
            .position(|c| *c >= w1)
            .unwrap_or_else(|| cuts.len().saturating_sub(1));
        if let Some(kept) = cuts.get(first..=last).filter(|kept| kept.len() >= 2) {
            cuts = kept.to_vec();
        }
    }
    let partition: Vec<[f64; 2]> = cuts
        .windows(2)
        .filter_map(|w| match w {
            [a, b] if a < b => Some([*a, *b]),
            _ => None,
        })
        .collect();
    // (#20643 review: a partition past the budget is not evaluated piece by piece; the loose
    // bound holds over the whole net)
    if partition.len() >= MAX_PIECES {
        return setup.loose.is_finite().then_some(setup.loose);
    }
    // a piece reaches past the window's sweep range
    let reaches_past = |[s0, s1]: [f64; 2]| sweep.is_some_and(|[w0, w1]| s0 < w0 || w1 < s1);
    // (the answer is the largest bound of all, so it is the largest of each piece's own, in
    // any order. The pieces inside the window come first, the last first, each with every
    // half cut from it before the next, and the window's two end pieces after them: an end
    // piece is halved toward the window's edge only while its halves' caps are over the
    // largest bound found so far, so with the inside's bounds found first an end piece whose
    // cap falls under them takes one bound, not one for each halving)
    let (inside, ends): (Vec<_>, Vec<_>) =
        partition.into_iter().rev().partition(|p| !reaches_past(*p));
    let mut worst = 0.0_f64;
    let mut pieces = inside.len() + ends.len();
    let mut scratch = PieceScratch::default();
    for piece in inside.into_iter().chain(ends) {
        if k.check_cancelled(OP).is_err() {
            *cancelled = true;
            return None;
        }
        // (a piece inside the window is bounded with no cap and every half of it meets the
        // window, so its bound reads nothing of the window: it is kept for the piece, over the
        // cone and the net, and read back by every window holding it, a thread's helix trims
        // each holding most of the turns' pieces. Its cuts are kept with it: the bisection's
        // budget counts them, so a bound is read back only where the budget let every cut of
        // it be made again, and the count goes on as if it were)
        let keys = base
            .filter(|_| !reaches_past(piece))
            .map(|base| piece_keys(base, piece));
        if let Some([bound_key, cuts_key]) = keys {
            let kept = {
                let mut store = certificates::lock(k);
                store
                    .get(bound_key, Rigor::Proved)
                    .zip(store.get(cuts_key, Rigor::Proved))
            };
            if let Some((b, cuts)) = kept {
                let cuts = cuts as usize;
                if pieces + cuts + 1 < MAX_PIECES {
                    worst = worst.max(b);
                    pieces += cuts;
                    continue;
                }
            }
        }
        let before = pieces;
        k.work_counters.add_cone_residual_piece();
        let (b, budget_cut) = bisect(
            k,
            &setup,
            piece,
            sweep,
            worst,
            &mut pieces,
            &mut scratch,
            cancelled,
        )?;
        worst = worst.max(b);
        if let (Some([bound_key, cuts_key]), false) = (keys, budget_cut) {
            certificates::keep_proved(k, bound_key, b);
            certificates::keep_proved(k, cuts_key, (pieces - before) as f64);
        }
    }
    worst.is_finite().then_some(worst)
}

/// The largest bound over the part of `piece` in the window's sweep range `sweep` (all of it
/// for none), cutting it in halves where [`Setup::piece`] asks (halves outside the range
/// dropped), with `pieces` the count of pieces so far (each cut adds one; no cut past
/// [`MAX_PIECES`]). `floor` is the largest bound of the pieces before it. A piece whose cap is
/// at most the larger of `floor` and the bounds found so far is not bounded: every bound under
/// it is taken at most at its cap, so it cannot raise the answer. That ends the halving toward
/// a window's end once the halves' caps fall below the rest of the window's bounds (halved to
/// depth [`MAX_DEPTH`], a window's end took about a hundred piece bounds). A piece inside the
/// window has no cap and is never skipped, so its own bound, which [`enclose`] keeps, is whole.
/// Also whether the budget may have stopped a cut: some piece was bounded with the count at the
/// budget, so the answer may differ from one with room left. `None` (and `cancelled` set)
/// where the kernel was cancelled.
#[allow(clippy::too_many_arguments)]
fn bisect(
    k: &Kernel,
    setup: &Setup<'_>,
    piece: [f64; 2],
    sweep: Option<[f64; 2]>,
    floor: f64,
    pieces: &mut usize,
    scratch: &mut PieceScratch,
    cancelled: &mut bool,
) -> Option<(f64, bool)> {
    // a piece meets the window's sweep range (closed), or there is none
    let meets = |[s0, s1]: [f64; 2]| sweep.is_none_or(|[w0, w1]| s0 <= w1 && w0 <= s1);
    // a piece reaches past it
    let reaches_past = |[s0, s1]: [f64; 2]| sweep.is_some_and(|[w0, w1]| s0 < w0 || w1 < s1);
    // (each piece with `cap`, the least bound of the pieces it was cut from because they
    // reach past the window: the distance over the piece's part in the window is under both)
    let mut stack: Vec<([f64; 2], u32, f64)> = vec![(piece, 0, f64::INFINITY)];
    let mut worst = 0.0_f64;
    let mut budget_cut = false;
    let mut first = true;
    while let Some(([s0, s1], depth, cap)) = stack.pop() {
        if !first && k.check_cancelled(OP).is_err() {
            *cancelled = true;
            return None;
        }
        first = false;
        // (`worst` and `floor` only grow, and a piece's halves take its cap or less)
        if cap <= worst.max(floor) {
            continue;
        }
        k.work_counters.add_cone_residual_evaluation();
        let m = if s0 == s1 { s0 } else { 0.5 * (s0 + s1) };
        budget_cut |= *pieces + 1 >= MAX_PIECES;
        let can_split = depth < MAX_DEPTH && *pieces + 1 < MAX_PIECES && s0 < m && m < s1;
        match setup.piece([s0, s1], can_split, scratch) {
            Piece::Bound(b) if can_split && reaches_past([s0, s1]) => {
                // We already have a proved bound `cut_cap` over all of `[s0, s1]` (guaranteeing
                // `<= whole`). Rather than halving 35–60 times toward the window edge, clamp
                // directly to `[s0, s1] ∩ [w0, w1]` under `cut_cap`: any bound on the clamped
                // interval is capped by `cut_cap`, so the result stays both sound and `<= whole`.
                let cut_cap = cap.min(b);
                if cut_cap <= worst.max(floor) {
                    continue;
                }
                if let Some([w0, w1]) = sweep {
                    let (c0, c1) = (s0.max(w0), s1.min(w1));
                    if c0 <= c1 {
                        *pieces += 1;
                        stack.push(([c0, c1], depth + 1, cut_cap));
                    }
                }
            }
            Piece::Bound(b) => {
                worst = worst.max(b.min(cap));
            }
            Piece::Loose => {
                worst = worst.max(setup.loose.min(cap));
            }
            Piece::Split => {
                *pieces += 1;
                // (the last pushed is taken first: a half inside the range is bounded before one
                // reaching past it, so its bound can end the other's halving sooner; the answer is
                // the largest bound, whatever the order)
                let halves = if reaches_past([m, s1]) && !reaches_past([s0, m]) {
                    [[m, s1], [s0, m]]
                } else {
                    [[s0, m], [m, s1]]
                };
                for half in halves {
                    if meets(half) {
                        stack.push((half, depth + 1, cap));
                    }
                }
            }
        }
    }
    Some((worst, budget_cut))
}

/// The farthest, in degrees (rounded up), the direction `â` of the polar circle's exact point
/// can be from the direction of its domain's end `a1` where `Ellipse::step_inversion` snaps
/// the point to the seam: the snap needs `|Ẽ − P̃| ≤ τ` (`τ` the approximation tolerance
/// `zone_tol / 100` of the kernel's zone tolerance, as `ConvertToPolarParameter` passes none),
/// `Ẽ` the rounded end point and `P̃` the rounded polar point. With `δE`, `δP` their rounding,
/// `M` the map `P ↦ a` (rows `Xc` and `f Yc`; `‖M‖ ≤ L`, `L²` the larger eigenvalue of
/// `M Mᵀ = [[Xc·Xc, f Xc·Yc], [f Xc·Yc, f² Yc·Yc]]`) and `a(E) = rx (cos a1, sin a1) + d`
/// (`d` the circle frame's skew), `|a(P) − rx (cos a1, sin a1)| ≤ D = L (τ + δP + δE) + |d|`,
/// so the angle is at most `asin(D / rx) ≤ (π/3) D / rx` (`asin x / x` grows on `(0, 1]` and is
/// `π/3` at `1/2`), in degrees `60 D / rx`. `None` (no reach proved: the
/// farthest of `a0` from `θ` is taken instead) for a radius not positive or `D > rx / 2`.
fn seam_reach(k: &Kernel, circle: &Ellipse, polar: &NurbsCurve) -> Option<f64> {
    let (rx, ry) = (circle.radius_x, circle.radius_y);
    if !(rx > 0.0 && ry > 0.0 && rx.is_finite() && ry.is_finite()) {
        return None;
    }
    let z_tol = context_zone_tol_3d(k, None, SmallTopoType::NormalSize);
    let tau = Ivl::from((z_tol / 100.0).abs()) * Ivl::from(1.0 + 1.0e-12);
    // δP: each coordinate within 3 γ(8p + 8) of the largest control point's (as `angle`)
    let gp = Ivl::from(3.0 * gamma(8.0 * polar.p as f64 + 8.0));
    let mut xk = [0.0_f64; 3];
    for cpt in polar.pw.chunks_exact(4) {
        let &[px, py, pz, w] = cpt else {
            return None;
        };
        for (slot, c) in xk.iter_mut().zip([px, py, pz]) {
            *slot = slot.max((Ivl::from(c) / Ivl::from(w)).mag());
        }
    }
    let mut dp = zero();
    for x in xk {
        dp = dp + gp * Ivl::from(x);
    }
    // δE: `C + rx cos(a1 π/180) Xc + ry sin(a1 π/180) Yc`, the argument within 3 roundings
    // and libm's `cos`/`sin` within 2 ulps, then the products and sums
    let pos = &circle.position;
    let (c, xc, yc) = (ivl3(pos.origin()), ivl3(pos.x_axis()), ivl3(pos.y_axis()));
    let a1 = circle.anal_domain.max();
    let g4 = Ivl::from(gamma(4.0));
    let one = Ivl::from(1.0);
    let trig = Ivl::from(a1.abs()) * pi() / Ivl::from(180.0) * Ivl::from(3.01 * U)
        + Ivl::from(4.0 * U)
        + Ivl::from(1.0e-300);
    let (rxi, ryi) = (Ivl::from(rx), Ivl::from(ry));
    let mut de = zero();
    for ((ck, xa), ya) in c.iter().zip(&xc).zip(&yc) {
        let t = rxi * Ivl::from(xa.mag()) + ryi * Ivl::from(ya.mag());
        de = de + g4 * (Ivl::from(ck.mag()) + t) + t * trig * (one + g4);
    }
    // the map's norm and the frame's skew `d`
    let f = Ivl::from(rx / ry);
    let (xx, xy, yy) = (dot3(&xc, &xc), dot3(&xc, &yc), dot3(&yc, &yc));
    // ‖M‖² = (tr + √((xx − f² yy)² + 4 f² xy²)) / 2, the larger eigenvalue of M Mᵀ
    let (tr, diff) = (xx + f * f * yy, xx - f * f * yy);
    let disc = diff * diff + Ivl::from(4.0) * f * f * xy * xy;
    let l = ((tr + disc.sqrt()) * Ivl::from(0.5)).sqrt();
    let skew = rxi * Ivl::from((xx - one).mag())
        + ryi * Ivl::from(xy.mag())
        + Ivl::from((f * rxi).mag()) * Ivl::from(xy.mag())
        + Ivl::from((f * ryi * yy - rxi).mag());
    let d = l * (tau + dp + de) + skew;
    if !(d.is_finite() && d.hi <= 0.5 * rx) {
        return None;
    }
    let reach = (Ivl::from(60.0) * d / rxi * Ivl::from(1.0 + 1.0e-9)).hi;
    reach.is_finite().then_some(reach)
}

/// The loose bound `|N − O| + √(1+g)(|r| + |v|) + |S − E|` over the whole net: `|N − O|` at
/// most the farthest control point's (positive weights, a convex combination), `|S − O|` at
/// most the frame's norm times `|(r cos, r sin, v)|`. `None` for a weight not positive.
fn loose_bound(setup: &Setup<'_>, net: &Nurbs) -> Option<f64> {
    let mut reach = 0.0_f64;
    for c in net.pw.chunks_exact(4) {
        let [px, py, pz, w] = [*c.first()?, *c.get(1)?, *c.get(2)?, *c.get(3)?];
        // (a NaN or infinite coordinate or weight gives no bound: `f64::max` drops a NaN)
        let finite = [px, py, pz, w].iter().all(|v| v.is_finite());
        if !(finite && w > 0.0) {
            return None;
        }
        let w = Ivl::from(w);
        let p = [Ivl::from(px) / w, Ivl::from(py) / w, Ivl::from(pz) / w];
        let d = p
            .iter()
            .zip(&setup.o)
            .fold(zero(), |acc, (&a, &b)| acc + (a - b) * (a - b))
            .sqrt()
            .hi;
        if !d.is_finite() {
            return None;
        }
        reach = reach.max(d);
    }
    let (lk, q, nl) = setup.lam;
    let h = setup
        .map
        .at(Ivl::new(knot(lk, q as isize), knot(lk, nl as isize)));
    let e_y = setup.map.rounding(h);
    let mut v = h + Ivl::new(-e_y, e_y);
    if let Some((_, [b0, b1])) = setup.clamp {
        v = Ivl::new(v.lo.max(b0).min(b1), v.hi.min(b1).max(b0));
    }
    let radius = (Ivl::from(setup.r0) + Ivl::from(setup.t) * v).mag();
    let total = Ivl::from(reach)
        + Ivl::from(setup.frame.0) * (Ivl::from(radius) + Ivl::from(v.mag()))
        + Ivl::from(setup.evaluation(setup.big, v.mag()));
    total.is_finite().then_some(total.hi)
}

/// Certified same-parameter (and therefore Hausdorff) gap bound `sup_{t in [lo, hi]}
/// |C_comp(t) - S_eval(W_comp(t))|` for a [`crate::surface::surface::SurfaceKind::Cone`] along a
/// constant-sweep end-snap ruling (e.g. a cylinder/cone seam edge at `u = u_min` or `u = u_max`),
/// with affine 3D `C` and affine 2D `W`.
///
/// Whenever `W_comp(t)` stays strictly inside one of the polar circle's end-snap windows
/// (`|σ - nat_end| < EFF_ZERO` and away from the opposite end), `ConvertToPolarParameter` snaps
/// every `σ` on the trim to a constant angle `x` (accounting conservatively for any table-end
/// `±360°` seam shift and angle clamping). At a fixed angle, the cone's STEP formula
/// `E(x, v) = O + R_0 u_dir + v (t u_dir + Z)` is affine in `v`, and `v(λ)` is affine in the
/// trim's linear parameter `λ` (with `HeightMap::rounding` and clamping overshoot enclosed as
/// interval error). By convexity of the Euclidean norm on `[lo, hi]`, the maximum gap is
/// rigorously bounded by the larger of the two endpoint interval norms plus `formula_rounding`,
/// without constructing `NetSurface`, `TrimPair`, or sweeping `cone_net_residual_within`.
pub(super) fn cone_ruling_affine_gap_from_endpoints(
    surface: &crate::surface::surface::Surface,
    c: AffineCurveEndpoints,
    w: AffineCurveEndpoints,
) -> Option<f64> {
    use crate::nurbs::b_spline_surface::BSplineSurfaceForm;
    use crate::surface::surface::SurfaceKind;

    let SurfaceKind::Cone(cone) = surface.kind() else {
        return None;
    };
    if surface.procedural_sweep().is_some()
        || cone.rev.base.form() == BSplineSurfaceForm::Polynomial
    {
        return None;
    }
    cone.rev.base.gw_nurb()?;
    let rev = &cone.rev;
    let circle = rev.polar_curve()?;
    let table = &rev.polar;
    if !table.has_curve || table.natural_knots.is_empty() || table.angles.is_empty() {
        return None;
    }
    let swap = rev.swap_uv;
    let (sig_end, sig_eval_err, lam_end, lam_eval_err) = if swap {
        (
            [w.exact[0].y, w.exact[1].y],
            w.eval_err[1],
            [w.exact[0].x, w.exact[1].x],
            w.eval_err[0],
        )
    } else {
        (
            [w.exact[0].x, w.exact[1].x],
            w.eval_err[0],
            [w.exact[0].y, w.exact[1].y],
            w.eval_err[1],
        )
    };
    // Add a conservative evaluation-rounding margin even for degree-1 B-spline trims (where
    // `w.eval_err` is 0) so `BSplineCurve::evaluate_point` rounding cannot leave the snap window.
    let sig_scale = sig_end[0].mag().max(sig_end[1].mag());
    let lam_scale = lam_end[0].mag().max(lam_end[1].mag());
    let sig_err = sig_eval_err.max(16.0 * U * (1.0 + sig_scale));
    let lam_err = lam_eval_err.max(16.0 * U * (1.0 + lam_scale));
    if !(sig_err.is_finite() && lam_err.is_finite()) {
        return None;
    }
    let sigma_box = sig_end[0].hull(sig_end[1]) + Ivl::new(-sig_err, sig_err);
    if !sigma_box.is_finite() {
        return None;
    }

    // Prove that `ConvertToPolarParameter` takes a single end-snap constant over all of `sigma_box`.
    let nat = circle.base.natural_interval();
    let (n0, n1) = (nat.min(), nat.max());
    let anal = circle.anal_domain;
    let (a0, a1) = (anal.min(), anal.max());
    if !([n0, n1, a0, a1].iter().all(|v| v.is_finite()) && n0 < n1) {
        return None;
    }
    let d_start = (sigma_box - Ivl::from(n0)).mag();
    let d_end = (sigma_box - Ivl::from(n1)).mag();
    let far_end = (sigma_box - Ivl::from(n1)).mig();
    let far_start = (sigma_box - Ivl::from(n0)).mig();
    let polar_deg = if d_start < EFF_ZERO && far_end > EFF_ZERO {
        if circle.inside_out {
            a1
        } else {
            a0
        }
    } else if d_end < EFF_ZERO && far_start > EFF_ZERO {
        if circle.inside_out {
            a0
        } else {
            a1
        }
    } else {
        return None;
    };

    // Account conservatively for table-end `±360°` seam turns (`convert_to_polar_parameter`).
    let (&k0, &k1) = (table.natural_knots.first()?, table.natural_knots.last()?);
    let (&g0, &g1) = (table.angles.first()?, table.angles.last()?);
    if ![k0, k1, g0, g1].iter().all(|v| v.is_finite()) {
        return None;
    }
    let scaled_zero = (k1 - k0) / 360.0 * EFF_ZERO_DEG;
    let turn_win = |c: f64| scaled_zero.abs() * (1.0 + 8.0 * U) + 8.0 * U * c.abs() + 1.0e-300;
    let turns = if circle.inside_out {
        [(k1, g0, -360.0), (k0, g1, 360.0)]
    } else {
        [(k0, g1, -360.0), (k1, g0, 360.0)]
    };
    let mut cands = [polar_deg; 3];
    let mut n_cand = 1_usize;
    for (kt, ang, shift) in turns {
        if (sigma_box - Ivl::from(kt)).mig() <= turn_win(kt)
            && (polar_deg - ang).abs() <= EFF_ZERO_DEG * (1.0 + 1.0e-9) + 1.0e-15
        {
            if let Some(slot) = cands.get_mut(n_cand) {
                *slot = polar_deg + shift;
                n_cand += 1;
            }
        }
    }

    // Clamp candidate angles when out-of-bounds is disabled and hull `sin`/`cos`.
    let oob = rev.is_out_of_bounds_enabled();
    let u_dom = rev.anal_uv_domain.u_interval();
    let v_dom = rev.anal_uv_domain.v_interval();
    if !oob
        && (u_dom.min().is_nan()
            || u_dom.max().is_nan()
            || u_dom.min() > u_dom.max()
            || v_dom.min().is_nan()
            || v_dom.max().is_nan()
            || v_dom.min() > v_dom.max())
    {
        return None;
    }
    let mut sin_ivl: Option<Ivl> = None;
    let mut cos_ivl: Option<Ivl> = None;
    let mut big_deg = 0.0_f64;
    for &raw_x in cands.get(..n_cand)? {
        let x = if oob {
            raw_x
        } else {
            raw_x.max(u_dom.min()).min(u_dom.max())
        };
        if !x.is_finite() {
            return None;
        }
        big_deg = big_deg.max(x.abs());
        let rad = Ivl::from(x) * pi() / Ivl::from(180.0);
        let (s_ivl, c_ivl) = sin_cos_certified(rad);
        if !(s_ivl.is_finite() && c_ivl.is_finite()) {
            return None;
        }
        sin_ivl = Some(sin_ivl.map_or(s_ivl, |acc| acc.hull(s_ivl)));
        cos_ivl = Some(cos_ivl.map_or(c_ivl, |acc| acc.hull(c_ivl)));
    }
    let (sin_ivl, cos_ivl) = (sin_ivl?, cos_ivl?);

    // Enclose the linear height map `λ -> v` and any clamping overshoot.
    let nurb_domain = rev.base.natural_uv_domain();
    let nurb_ivl = if swap {
        nurb_domain.u_interval()
    } else {
        nurb_domain.v_interval()
    };
    let linear = rev.is_bounded().ok()?
        || crate::surface::cone::p1::unbounded_maps_linearly(cone.inside_out, &v_dom, &nurb_ivl);
    let map = if linear {
        if cone.inside_out {
            HeightMap::Affine {
                s0: v_dom.min(),
                n0: nurb_ivl.max(),
                l: -nurb_ivl.length(),
                ls: v_dom.length(),
            }
        } else {
            HeightMap::Affine {
                s0: v_dom.min(),
                n0: nurb_ivl.min(),
                l: nurb_ivl.length(),
                ls: v_dom.length(),
            }
        }
    } else {
        HeightMap::Sign(if cone.inside_out { -1.0 } else { 1.0 })
    };
    if let HeightMap::Affine { s0, n0, l, ls } = map {
        if !([s0, n0, l, ls].iter().all(|v| v.is_finite()) && l != 0.0) {
            return None;
        }
    }
    let h_exact = [map.at(lam_end[0]), map.at(lam_end[1])];
    let slope_mag = map.slope().mag();
    if !(h_exact[0].is_finite() && h_exact[1].is_finite() && slope_mag.is_finite()) {
        return None;
    }
    let h_lam_err = (Ivl::from(slope_mag) * Ivl::from(lam_err)).hi;
    let h_pre_hull = h_exact[0].hull(h_exact[1]) + Ivl::new(-h_lam_err, h_lam_err);
    let h_round = map.rounding(h_pre_hull);
    let mut h_err = (Ivl::from(h_lam_err) + Ivl::from(h_round)).hi;
    if !(h_err.is_finite() && h_err >= 0.0) {
        return None;
    }
    let mut h_comp = [
        h_exact[0] + Ivl::new(-h_err, h_err),
        h_exact[1] + Ivl::new(-h_err, h_err),
    ];
    let mut v_hull = h_comp[0].hull(h_comp[1]);
    if !oob {
        let (v0, v1) = (v_dom.min(), v_dom.max());
        let v_slack = 1.0e-9 * (1.0 + v0.abs().max(v1.abs()));
        for &he in &h_exact {
            if he.hi < v0 - v_slack || he.lo > v1 + v_slack {
                return None;
            }
        }
        let overshoot = |ivl: Ivl| -> Option<f64> {
            let below = if ivl.lo < v0 {
                (Ivl::from(v0) - Ivl::from(ivl.lo)).hi
            } else {
                0.0
            };
            let above = if ivl.hi > v1 {
                (Ivl::from(ivl.hi) - Ivl::from(v1)).hi
            } else {
                0.0
            };
            let over = below.max(above);
            (over.is_finite() && over >= 0.0).then_some(over)
        };
        let clamp_v = overshoot(h_comp[0])?.max(overshoot(h_comp[1])?);
        if clamp_v > 0.0 {
            h_err = (Ivl::from(h_err) + Ivl::from(clamp_v)).hi;
            h_comp = [
                h_exact[0] + Ivl::new(-h_err, h_err),
                h_exact[1] + Ivl::new(-h_err, h_err),
            ];
        }
        v_hull = Ivl::new(v_hull.lo.max(v0).min(v1), v_hull.hi.min(v1).max(v0));
    }
    if !(h_comp[0].is_finite() && h_comp[1].is_finite() && v_hull.is_finite()) {
        return None;
    }

    // Frame, radius, and 2-endpoint affine difference bound (origin-subtracted first for
    // far-from-origin precision).
    let pos = &rev.position;
    let (orig, x_ax, y_ax, z_ax) = (pos.origin(), pos.x_axis(), pos.y_axis(), pos.z_axis());
    let (r0, tan_a) = (cone.base_radius, cone.tan_semi_angle());
    if !([
        orig.x, orig.y, orig.z, x_ax.x, x_ax.y, x_ax.z, y_ax.x, y_ax.y, y_ax.z, z_ax.x, z_ax.y,
        z_ax.z, r0, tan_a,
    ]
    .iter()
    .all(|v| v.is_finite()))
    {
        return None;
    }
    let (o, x, y, z) = (ivl3(orig), ivl3(x_ax), ivl3(y_ax), ivl3(z_ax));
    let u_dir = [
        cos_ivl * x[0] + sin_ivl * y[0],
        cos_ivl * x[1] + sin_ivl * y[1],
        cos_ivl * x[2] + sin_ivl * y[2],
    ];
    let r0_u = [
        Ivl::from(r0) * u_dir[0],
        Ivl::from(r0) * u_dir[1],
        Ivl::from(r0) * u_dir[2],
    ];
    let slope_v = [
        Ivl::from(tan_a) * u_dir[0] + z[0],
        Ivl::from(tan_a) * u_dir[1] + z[1],
        Ivl::from(tan_a) * u_dir[2] + z[2],
    ];
    let c_err = [
        Ivl::new(-c.eval_err[0], c.eval_err[0]),
        Ivl::new(-c.eval_err[1], c.eval_err[1]),
        Ivl::new(-c.eval_err[2], c.eval_err[2]),
    ];
    let end_gap = |c_ex: V3<Ivl>, h: Ivl| -> Option<f64> {
        let diff = V3 {
            x: (c_ex.x - o[0]) + c_err[0] - (r0_u[0] + slope_v[0] * h),
            y: (c_ex.y - o[1]) + c_err[1] - (r0_u[1] + slope_v[1] * h),
            z: (c_ex.z - o[2]) + c_err[2] - (r0_u[2] + slope_v[2] * h),
        };
        super::norm_upper(diff)
    };
    let d0 = end_gap(c.exact[0], h_comp[0])?;
    let d1 = end_gap(c.exact[1], h_comp[1])?;
    let eval_round = formula_rounding([&o, &x, &y, &z], r0, tan_a, big_deg, v_hull.mag());
    let total = (Ivl::from(d0.max(d1)) + Ivl::from(eval_round)).hi;
    (total.is_finite() && total >= 0.0).then_some(total)
}

#[cfg(test)]
mod tests {
    use super::super::{net_to_surface_bound, NetSurface};
    use crate::kernel::Kernel;
    use crate::math::det;
    use crate::math::Point2;
    use crate::math::{Point3, Vec3};
    use crate::surface::cone::Cone;
    use crate::surface::surface::Surface;

    /// Bounded cones and cylinders about the z axis through the origin, of every
    /// parameterisation the conversion branches on: `(name, cone, least radius, greatest radius)`.
    fn cones(k: &Kernel) -> Vec<(String, Surface, f64, f64)> {
        let mut out = Vec::new();
        for (bot, top) in [(2.0, 2.0), (2.0, 1.0), (0.5, 3.0), (12.5, 12.5)] {
            for (a0, a1) in [(0.0, 360.0), (0.0, 270.0), (30.0, 100.0), (-90.0, 180.0)] {
                for swap in [false, true] {
                    for inside_out in [false, true] {
                        let mut c = Cone::new_bounded(
                            Point3::ZERO,
                            Vec3::X,
                            Vec3::Y,
                            bot,
                            top,
                            a0,
                            a1,
                            3.0,
                            swap,
                            inside_out,
                            true,
                        );
                        c.make_nurb(k).unwrap();
                        let name =
                            format!("r {bot}..{top} angles {a0}..{a1} swap {swap} io {inside_out}");
                        out.push((
                            name,
                            Surface::from(c),
                            f64::min(bot, top),
                            f64::max(bot, top),
                        ));
                    }
                }
            }
        }
        out
    }

    /// The cone's net, and its net with every control point's `x, y` scaled by `1 + eps`
    /// (about the axis: the lifted net's point is the net's point so scaled, at the same
    /// parameters, its weights unchanged).
    fn nets(k: &Kernel, s: &Surface, eps: f64) -> (super::Nurbs, super::Nurbs) {
        let net = NetSurface::of(k, s, &[]).unwrap().unwrap().net;
        let mut lifted = net.clone();
        for c in lifted.pw.chunks_exact_mut(4) {
            c[0] *= 1.0 + eps;
            c[1] *= 1.0 + eps;
        }
        (net, lifted)
    }

    #[test]
    fn a_cone_net_lifted_off_its_cone_is_counted_in_the_bound() {
        // The lifted net's point is M N (M scales x, y by 1 + eps), N within `b0` (the
        // unlifted bound) of the cone's point S: |S − M N| ≥ |M N − N| − |N − S| ≥
        // eps r − b0, r the least radius over the net (the cone's least, its radius affine
        // in the height and the net's radius within b0 of the cone's).
        let k = Kernel::default();
        for eps in [1.0e-9, 1.0e-6, 1.0e-3] {
            for (name, s, r, _) in cones(&k) {
                let (net, lifted) = nets(&k, &s, eps);
                let b0 = net_to_surface_bound(&k, &s, &net).unwrap().unwrap();
                let b = net_to_surface_bound(&k, &s, &lifted)
                    .unwrap()
                    .unwrap_or_else(|| panic!("{name} eps {eps:e}: no bound"));
                let lift = eps * (r - b0) - b0;
                assert!(
                    b >= lift,
                    "{name} eps {eps:e}: bound {b:e} below the lift {lift:e}"
                );
                // and it is no looser than needed: the lift at the farthest radius, plus
                // the unlifted bound and the rounding (closed form: |M N − S| ≤ eps |N_xy|
                // + |N − S|)
                let reach = eps * (3.0 * 6.0 + 2.0 * r) + b0;
                assert!(b <= 1.0e3 * reach, "{name} eps {eps:e}: bound {b:e} loose");
            }
        }
    }

    #[test]
    fn the_bound_holds_inside_the_end_snap_windows() {
        // Not a proof (the bound is one): the distance measured at parameters inside the
        // windows where the conversion snaps to its domain's ends is under the bound.
        let k = Kernel::default();
        let eps = 1.0e-7;
        for (name, s, _, _) in cones(&k) {
            let (net, lifted) = nets(&k, &s, eps);
            let b = net_to_surface_bound(&k, &s, &lifted).unwrap().unwrap();
            let crate::surface::surface::SurfaceKind::Cone(c) = s.kind() else {
                unreachable!()
            };
            let (u, v) = (net.u.clone(), net.v.clone());
            let (u0, u1) = (u[net.p], u[net.nu]);
            let (v0, v1) = (v[net.q], v[net.nv]);
            for (su, sv) in [(true, false), (false, true)] {
                for t in [0.0, 1.0e-13, 5.0e-13, 9.0e-13, 2.0e-12] {
                    for end in [false, true] {
                        let along = |a: f64, b: f64| if end { b - t } else { a + t };
                        let uv = Point2::new(
                            if su { along(u0, u1) } else { 0.5 * (u0 + u1) },
                            if sv { along(v0, v1) } else { 0.5 * (v0 + v1) },
                        );
                        let p = s.evaluate_point(&k, uv).unwrap();
                        let n = c.rev.base.evaluate_point(uv).unwrap();
                        let m = Vec3::new(n.x * (1.0 + eps), n.y * (1.0 + eps), n.z);
                        let d = (p - m).length();
                        assert!(d <= b, "{name} at {uv:?}: {d:e} over {b:e}");
                    }
                }
            }
        }
    }

    /// The derived allowance a full turn adds: the seam snap of `Ellipse::step_inversion`
    /// moves a point whose rounded polar point is within `τ = 1e-7` (the default zone
    /// tolerance over 100) of the domain's end onto the seam, an angle of at most
    /// `asin(D / rx) ≤ (π/3) D / rx` off its own (`D ≤ rx / 2`), `D = L τ` plus the
    /// roundings (`L = 1`, the map's operator norm for an orthonormal frame and a round
    /// circle; the roundings under `1e-12 (1 + r)`), seen at the radius `r`
    /// (`|S − N| ≤ r Δα`), with 1% over for the `√(1 + g)` frame factor and the bound's own
    /// margins.
    fn seam_allowance(r: f64, rx: f64) -> f64 {
        std::f64::consts::FRAC_PI_3 * (1.0e-7 + 1.0e-12 * (1.0 + r)) * r / rx * 1.01
    }

    #[test]
    fn an_exact_cone_nets_distance_to_its_cone_is_enclosed_tightly() {
        let k = Kernel::default();
        for (name, s, _, r_max) in cones(&k) {
            let (net, _) = nets(&k, &s, 0.0);
            let b = net_to_surface_bound(&k, &s, &net)
                .unwrap()
                .unwrap_or_else(|| panic!("{name}: no bound"));
            let crate::surface::surface::SurfaceKind::Cone(c) = s.kind() else {
                unreachable!()
            };
            let circle = c.rev.polar_curve().unwrap();
            // the stored net is the cone up to its control points' rounding: a few ulps of
            // the size (3 + radius) of its points; the end snaps output the domain's end for
            // `σ` within `w ≈ 1e-12` of the circle's end, a real tear of up to `r ŝ w` (`ŝ`
            // the angle's speed in radians per `σ`: on a rational quadratic arc under 180° at
            // most 1.25 times its arc's mean, the end's `2 sin(φ/2) / φ` under 1; taken as
            // twice the circle's mean), counted over the window's piece (`2 w` wide, cut at
            // twice the window) and the bisection's floor (`4 EFF_ZERO (1 + |σ|)`): `r ŝ 8 w`,
            // `w` taken as `1.01e-12 (1 + |σ|)`; a full turn adds the seam snap's reach
            let nat = circle.base.natural_interval();
            let speed = 2.0 * (circle.anal_domain.length() / nat.length()).to_radians();
            let ends = nat.min().abs().max(nat.max().abs());
            let snap = r_max * speed * 8.0 * 1.01e-12 * (1.0 + ends);
            let seam = if circle.anal_domain.length() >= 360.0 - 1.0e-4 {
                seam_allowance(r_max, circle.radius_x)
            } else {
                0.0
            };
            assert!(
                b <= 1.0e-12 * (3.0 + r_max * 6.0) + snap + seam,
                "{name}: bound {b:e}"
            );
        }
    }

    /// The seam snap is real: on a full-turn cylinder of radius 12.5 the surface evaluated
    /// `5e-8` before its `u` domain's end is snapped onto the seam (its rounded polar point
    /// within `τ = 1e-7` of the end), more than `1e-8` from the exact net's point there
    /// (measured about `4.5e-8`), so no bound of a full-turn net under `1e-8` can hold (the
    /// `1e-9` the trims' tests asked before); the bound covers it.
    #[test]
    fn a_full_turn_cones_seam_snap_is_inside_the_bound() {
        let k = Kernel::default();
        let mut c = Cone::new_bounded(
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            12.5,
            12.5,
            0.0,
            360.0,
            3.0,
            false,
            false,
            true,
        );
        c.make_nurb(&k).unwrap();
        let s = Surface::from(c.clone());
        let net = NetSurface::of(&k, &s, &[]).unwrap().unwrap().net;
        let b = net_to_surface_bound(&k, &s, &net).unwrap().unwrap();
        let d = c.rev.base.natural_uv_domain();
        let v = 0.5 * (d.v_interval().min() + d.v_interval().max());
        let uv = Point2::new(d.u_interval().max() - 5.0e-8, v);
        let p = s.evaluate_point(&k, uv).unwrap();
        let n = c.rev.base.evaluate_point(uv).unwrap();
        let gap = (p - n).length();
        assert!(gap > 1.0e-8, "the snap tears {gap:e}");
        assert!(gap <= b, "{gap:e} over the bound {b:e}");
    }

    #[test]
    fn a_window_edge_at_a_knot_takes_no_more_than_the_whole_net() {
        // #20643: a window is taken as the whole net's pieces that meet it, so a window edge
        // just off a knot or a polar end (inside a snap window) is no piece of its own: the
        // windowed bound is a maximum over a subset of the whole net's pieces, at most the
        // whole net's (a window cut inside a snap window took the snap's constant: 6 for a
        // whole-net bound of 1.5e-11 in heal.stitch file_extrusion2).
        let k = Kernel::default();
        let mut checked = 0;
        for (name, s, _, _) in cones(&k) {
            let crate::surface::surface::SurfaceKind::Cone(c) = s.kind() else {
                unreachable!()
            };
            let net = NetSurface::of(&k, &s, &[]).unwrap().unwrap().net;
            let whole = super::cone_net_residual(&k, c, &net).unwrap().unwrap();
            let (u0, u1) = (net.u[net.p], net.u[net.nu]);
            let (v0, v1) = (net.v[net.q], net.v[net.nv]);
            let mut edges: Vec<f64> = net.u.iter().chain(net.v.iter()).copied().collect();
            edges.sort_by(f64::total_cmp);
            edges.dedup();
            for &e in &edges {
                for t in [0.0, 5.0e-13, 3.6e-12] {
                    for at in [e - t, e + t] {
                        for w in [
                            [[at, u1], [v0, v1]],
                            [[u0, at], [v0, v1]],
                            [[u0, u1], [at, v1]],
                            [[u0, u1], [v0, at]],
                        ] {
                            let b = super::cone_net_residual_within(&k, c, &net, Some(w))
                                .unwrap()
                                .unwrap_or_else(|| panic!("{name} {w:?}: no bound"));
                            assert!(b <= whole, "{name} {w:?}: {b:e} over the whole {whole:e}");
                            checked += 1;
                        }
                    }
                }
            }
        }
        assert!(checked > 1000, "{checked}");
    }

    /// A net with a NaN control point gives no bound (`f64::max` would drop it from the
    /// loose bound's reach).
    #[test]
    fn a_net_cut_past_the_piece_budget_takes_the_loose_bound() {
        // (#20643 review) a cylinder's net as a polyline of 5000 sides along its circle: its
        // knots cut the sweep into more pieces than `MAX_PIECES`, which are not evaluated one
        // by one; the loose bound (past the radius) is taken instead of the chord's sag
        // (about 2.5e-6 here) the pieces would prove
        let k = Kernel::default();
        let mut c = Cone::new_bounded(
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            12.5,
            12.5,
            0.0,
            360.0,
            3.0,
            false,
            false,
            true,
        );
        c.make_nurb(&k).unwrap();
        let s = Surface::from(c.clone());
        let d = c.rev.base.natural_uv_domain();
        let (u0, u1) = (d.u_interval().min(), d.u_interval().max());
        let (v0, v1) = (d.v_interval().min(), d.v_interval().max());
        let n = 5000;
        let us: Vec<f64> = (0..n)
            .map(|i| u0 + (u1 - u0) * i as f64 / (n - 1) as f64)
            .collect();
        let mut knots = vec![u0];
        knots.extend(&us);
        knots.push(u1);
        let mut pw = Vec::new();
        for &u in &us {
            for v in [v0, v1] {
                let p = c.rev.base.evaluate_point(Point2::new(u, v)).unwrap();
                pw.extend_from_slice(&[p.x, p.y, p.z, 1.0]);
            }
        }
        let net = super::Nurbs {
            p: 1,
            q: 1,
            nu: n,
            nv: 2,
            u: knots,
            v: vec![v0, v0, v1, v1],
            pw,
        };
        assert!(n > super::MAX_PIECES);
        let b = net_to_surface_bound(&k, &s, &net).unwrap().unwrap();
        assert!(b > 12.5, "{b:e}");
    }

    #[test]
    fn a_nan_net_gives_no_bound() {
        let k = Kernel::default();
        for (name, s, _, _) in cones(&k) {
            let (mut net, _) = nets(&k, &s, 0.0);
            if let Some(c) = net.pw.get_mut(0) {
                *c = f64::NAN;
            }
            let b = net_to_surface_bound(&k, &s, &net).unwrap();
            assert!(b.is_none(), "{name}: {b:?}");
        }
    }

    /// The kept-trim cover's bound (`trim_distance_bound`) on a full-turn cylinder counts the
    /// cone's distance off its net (#20643 review): the trim `W` is an iso line `e` before the
    /// `u` end, the curve `C` the net's image of it (a straight line along the axis), and
    /// the surface's image of `W` is the formula point, off the net by up to the residual.
    /// The bound holds the formula point's distance from `C` and the residual. (Within the
    /// seam snap, about 1e-7 before the end, no bound is given.)
    #[test]
    fn a_cylinders_kept_trim_bound_counts_its_net_residual() {
        use super::super::polynomial_pieces::trim_distance_bound;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};
        let k = Kernel::default();
        let mut c = Cone::new_bounded(
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            12.5,
            12.5,
            0.0,
            360.0,
            3.0,
            false,
            false,
            true,
        );
        c.make_nurb(&k).unwrap();
        let s = Surface::from(c.clone());
        let residual =
            net_to_surface_bound(&k, &s, &NetSurface::of(&k, &s, &[]).unwrap().unwrap().net)
                .unwrap()
                .unwrap();
        let d = c.rev.base.natural_uv_domain();
        let (v0, v1) = (d.v_interval().min(), d.v_interval().max());
        let line = |a: Point3, b: Point3| {
            let n = NurbCurve::new(
                vec![
                    CPoint::new(a.x, a.y, a.z, NOW),
                    CPoint::new(b.x, b.y, b.z, NOW),
                ],
                1,
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap();
            BSplineCurve::from_nurb(n, 3, false)
        };
        for e in [1e-2, 1e-3, 3e-4, 1e-4, 1e-5, 1e-6, 3e-7, 1.5e-7] {
            let u = d.u_interval().max() - e;
            let n0 = c.rev.base.evaluate_point(Point2::new(u, v0)).unwrap();
            let n1 = c.rev.base.evaluate_point(Point2::new(u, v1)).unwrap();
            let curve = line(n0, n1);
            let uv = line(Point3::new(u, v0, 0.0), Point3::new(u, v1, 0.0));
            let p = s
                .evaluate_point(&k, Point2::new(u, 0.5 * (v0 + v1)))
                .unwrap();
            let axis = (n1 - n0) * (1.0 / (n1 - n0).length());
            let off = p - n0;
            let across = (off - axis * off.dot(axis)).length();
            let g = trim_distance_bound(&k, &curve, [0.0, 1.0], &uv, [0.0, 1.0], &s, 1.0e-14, 0.0)
                .unwrap()
                .unwrap();
            assert!(g >= across, "{e:e}: {g:e} under {across:e}");
            // (the trim's box's residual: the seam's tear counted only near the seam)
            let net = NetSurface::of(&k, &s, &[]).unwrap().unwrap();
            let local = super::super::cone_net_offset(&k, &s, &net, Some(&uv))
                .unwrap()
                .unwrap();
            assert!(g >= local, "{e:e}: {g:e} under the residual {local:e}");
            assert!(local <= residual, "{e:e}: {local:e} over {residual:e}");
            if e >= 1e-4 {
                assert!(
                    local * 100.0 < residual,
                    "{e:e}: {local:e} not local against {residual:e}"
                );
            }
        }
    }

    /// An offset of a cone evaluates the cone's formula point plus the distance along its
    /// net's normal (#20643 review): at a nonzero distance it is off the net's offset by the
    /// base's tear, which the bisections' residual counts (it was `0`).
    #[test]
    fn an_offset_cones_seam_snap_is_inside_its_residual() {
        use super::super::bisection_residual;
        use crate::surface::offset_surface::OffsetSurface;
        let k = Kernel::default();
        let mut c = Cone::new_bounded(
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            12.5,
            12.5,
            0.0,
            360.0,
            3.0,
            false,
            false,
            true,
        );
        c.make_nurb(&k).unwrap();
        let base = Surface::from(c.clone());
        let d = c.rev.base.natural_uv_domain();
        let v = 0.5 * (d.v_interval().min() + d.v_interval().max());
        let uv = Point2::new(d.u_interval().max() - 5.0e-8, v);
        let tear = (base.evaluate_point(&k, uv).unwrap() - c.rev.base.evaluate_point(uv).unwrap())
            .length();
        assert!(tear > 1.0e-8, "the snap tears {tear:e}");
        let s = Surface::from(OffsetSurface::new(&k, 1.5, base.clone(), true, 0).unwrap());
        // (the offset's point is the base's plus the distance along the net's normal)
        let step =
            (s.evaluate_point(&k, uv).unwrap() - base.evaluate_point(&k, uv).unwrap()).length();
        assert!((step - 1.5).abs() < 1.0e-12, "the offset steps {step}");
        let net = NetSurface::of_exact(&k, &s, &[]).unwrap().unwrap();
        assert!(net.offset.is_some());
        let r = bisection_residual(&k, &s, &net, None).unwrap().unwrap();
        assert!(tear <= r, "{tear:e} over the residual {r:e}");
    }

    /// The rational quadratic of the circle of radius `r` about the z axis at height `h` from
    /// `a` to `b` degrees (`b - a` under half a turn): the middle point on the bisector at
    /// `r / cos(θ / 2)`, of weight `cos(θ / 2)`.
    fn arc(
        r: f64,
        h: f64,
        a: f64,
        b: f64,
    ) -> crate::blend::fillet_section::certificate::NurbsCurve {
        let (a, b) = (a.to_radians(), b.to_radians());
        let half = 0.5 * (b - a);
        let m = 0.5 * (a + b);
        let w = det::cos(half);
        let rm = r / w;
        crate::blend::fillet_section::certificate::NurbsCurve {
            p: 2,
            n: 3,
            u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            pw: vec![
                r * det::cos(a),
                r * det::sin(a),
                h,
                1.0,
                rm * det::cos(m) * w,
                rm * det::sin(m) * w,
                h * w,
                w,
                r * det::cos(b),
                r * det::sin(b),
                h,
                1.0,
            ],
        }
    }

    /// The segment from `p` to `q`, of degree 1.
    fn segment(p: Point3, q: Point3) -> crate::blend::fillet_section::certificate::NurbsCurve {
        crate::blend::fillet_section::certificate::NurbsCurve {
            p: 1,
            n: 2,
            u: vec![0.0, 0.0, 1.0, 1.0],
            pw: vec![p.x, p.y, p.z, 1.0, q.x, q.y, q.z, 1.0],
        }
    }

    /// tangency-labs/solidcraft#23213: a circle on its coaxial cone or cylinder, and a segment
    /// along a ruling, are bounded in closed form at the rounding; the same circle lifted off
    /// the surface by `d` across the axis is bounded at least by its distance `d cos α` (`α`
    /// the semi-angle) and at most a rounding past `d`; a whole turn, and a sector of half a
    /// turn or more, are left to the bisection.
    #[test]
    fn a_circle_on_its_cone_and_a_ruling_are_bounded_in_closed_form() {
        use crate::surface::surface::SurfaceKind;
        let k = Kernel::default();
        let mut checked = 0;
        for (name, s, _, _) in cones(&k) {
            let SurfaceKind::Cone(c) = s.kind() else {
                panic!("{name}: not a cone");
            };
            let angles = c.rev.anal_uv_domain.u_interval();
            let (a0, a1) = (angles.min(), angles.max());
            let (r0, t) = (c.base_radius, c.tan_semi_angle());
            let h = 1.5;
            let r = r0 + t * h;
            let cos_alpha = 1.0 / (1.0 + t * t).sqrt();
            if a1 - a0 >= 360.0 {
                // Whole-turn cone (#31025): bounded in closed form including the seam-snap tear.
                let whole = arc(r, h, a0 + 10.0, a0 + 100.0);
                let on = super::cone_curve_gap_bound(&k, c, &whole, [0.0, 1.0])
                    .unwrap()
                    .unwrap_or_else(|| panic!("{name}: no bound on whole-turn cone"));
                assert!(on <= 2e-6 * (1.0 + r / r0.max(1e-3)), "{name}: {on:e}");
                for d in [1e-6, 1e-3, 0.1] {
                    let off = super::cone_curve_gap_bound(
                        &k,
                        c,
                        &arc(r + d, h, a0 + 10.0, a0 + 100.0),
                        [0.0, 1.0],
                    )
                    .unwrap()
                    .unwrap_or_else(|| panic!("{name}: no bound {d:e} off whole-turn cone"));
                    assert!(
                        off >= d * cos_alpha * (1.0 - 1e-9),
                        "{name}: {off:e} under {d:e}"
                    );
                    assert!(
                        off <= d * (1.0 + 1e-9) + on + 1e-12 * (1.0 + r),
                        "{name}: {off:e} over {d:e}"
                    );
                }
                // Full 360-degree multi-piece NURBS circle on the whole-turn cone.
                let full_circle =
                    crate::nurbs::b_spline_curve::BSplineCurve::create_circle_segment(
                        3,
                        &crate::geom::axis2_placement::Axis2Placement::new(
                            Point3::new(0.0, 0.0, h),
                            Vec3::X,
                            Vec3::Y,
                        ),
                        r,
                        0.0,
                        360.0,
                        crate::nurbs::b_spline_curve::p1::NurbCircleParam::Quadratic,
                    )
                    .unwrap();
                let full_cn =
                    crate::blend::fillet_section::certificate::NurbsCurve::of(&full_circle)
                        .unwrap();
                let ivl = full_circle.natural_interval();
                let full_bound =
                    super::cone_curve_gap_bound(&k, c, &full_cn, [ivl.min(), ivl.max()])
                        .unwrap()
                        .unwrap_or_else(|| panic!("{name}: no bound on full circle"));
                assert!(
                    full_bound <= 2e-6 * (1.0 + r / r0.max(1e-3)),
                    "{name}: full circle bound {full_bound:e}"
                );
                // Cancellation fires mid-traversal on a multi-span Bézier chain.
                let mut kc = Kernel::default();
                kc.set_cancel_token(crate::kernel::CancelToken::after_polls(1));
                let stopped = super::cone_curve_gap_bound(&kc, c, &full_cn, [ivl.min(), ivl.max()]);
                assert!(
                    matches!(&stopped, Err(e) if e.is_cancelled()),
                    "{name}: expected Cancelled mid-chain, got {stopped:?}"
                );
                let mut kc2 = Kernel::default();
                kc2.set_cancel_token(crate::kernel::CancelToken::after_polls(2));
                let dom = s.natural_uv_domain_with_nurb(&k).unwrap();
                let stopped_pub = super::super::curve_surface_gap_bound_within(
                    &kc2,
                    &s,
                    &dom,
                    &full_circle,
                    [ivl.min(), ivl.max()],
                    1e-8,
                    [1e-5, f64::INFINITY],
                    false,
                );
                assert!(
                    matches!(&stopped_pub, Err(e) if e.is_cancelled()),
                    "{name}: expected Cancelled through public query, got {stopped_pub:?}"
                );
                continue;
            }
            // the arc over the whole domain where it is under half a turn, else a part of it
            let (b0, b1) = if a1 - a0 < 179.0 {
                (a0, a1)
            } else {
                (a0 + 5.0, a0 + 150.0)
            };
            let on = super::cone_curve_gap_bound(&k, c, &arc(r, h, b0, b1), [0.0, 1.0])
                .unwrap()
                .unwrap_or_else(|| panic!("{name}: no bound on the cone"));
            assert!(on <= 1e-12 * (1.0 + r), "{name}: {on:e}");
            for d in [1e-9, 1e-6, 1e-3, 0.1] {
                let off = super::cone_curve_gap_bound(&k, c, &arc(r + d, h, b0, b1), [0.0, 1.0])
                    .unwrap()
                    .unwrap_or_else(|| panic!("{name}: no bound {d:e} off"));
                assert!(
                    off >= d * cos_alpha * (1.0 - 1e-9),
                    "{name}: {off:e} under {d:e}"
                );
                assert!(
                    off <= d * (1.0 + 1e-9) + 1e-12 * (1.0 + r),
                    "{name}: {off:e} over {d:e}"
                );
            }
            // a ruling at the middle angle, from the bottom to the top
            let m = (0.5 * (b0 + b1)).to_radians();
            let at = |v: f64| {
                let rv = r0 + t * v;
                Point3::new(rv * det::cos(m), rv * det::sin(m), v)
            };
            let ruling = super::cone_curve_gap_bound(&k, c, &segment(at(0.0), at(3.0)), [0.0, 1.0])
                .unwrap()
                .unwrap_or_else(|| panic!("{name}: no bound on the ruling"));
            assert!(ruling <= 1e-12 * (1.0 + r), "{name}: ruling {ruling:e}");
            // half a turn or more spans no sector
            if a1 - a0 > 200.0 {
                let wide = arc(r, h, a0 + 1.0, a0 + 181.0);
                assert_eq!(
                    super::cone_curve_gap_bound(&k, c, &wide, [0.0, 1.0]).unwrap(),
                    None,
                    "{name}"
                );
            }
            checked += 1;
        }
        assert!(checked >= 24, "{checked} partial cones checked");
    }

    /// tangency-labs/solidcraft#23213: a piece of `p + 1` points whose knots are not clamped is not the
    /// Bézier piece its control points would make, so it gets no closed-form bound.
    #[test]
    fn an_unclamped_piece_gets_no_closed_form_bound() {
        use crate::surface::surface::SurfaceKind;
        let k = Kernel::default();
        let (name, s, _, _) = cones(&k)
            .into_iter()
            .find(|(_, s, _, _)| {
                matches!(s.kind(), SurfaceKind::Cone(c)
                    if c.rev.anal_uv_domain.u_interval().length() < 360.0)
            })
            .unwrap();
        let SurfaceKind::Cone(c) = s.kind() else {
            panic!("{name}: not a cone");
        };
        let a0 = c.rev.anal_uv_domain.u_interval().min();
        let r = c.base_radius + c.tan_semi_angle() * 1.5;
        let clamped = arc(r, 1.5, a0 + 5.0, a0 + 60.0);
        assert!(
            super::cone_curve_gap_bound(&k, c, &clamped, [0.0, 1.0])
                .unwrap()
                .is_some(),
            "{name}"
        );
        let mut open = clamped.clone();
        open.u = vec![0.0, 0.1, 0.2, 0.8, 0.9, 1.0];
        assert_eq!(
            super::cone_curve_gap_bound(&k, c, &open, [0.2, 0.8]).unwrap(),
            None,
            "{name}"
        );
    }

    /// (#21609) A residual is kept under everything its sweep reads: asked again with the same
    /// cone, out-of-bounds flag, net and window, it is given back, bit for bit what a kernel
    /// that keeps nothing sweeps, with no second sweep; the cone's flag flipped, the net lifted
    /// or another window is swept on its own. The flag is flipped both ways a kernel flips it:
    /// on the cone and its generator, and on the cone's own surface only, in place, as the
    /// mass integration's unclamped scope does, which leaves the cone's content as it was. A
    /// `None` is never kept. A cancelled kernel gets its error, not the kept bound.
    #[test]
    fn a_kept_residual_is_the_swept_one_for_its_cone_flag_net_and_window() {
        use crate::surface::surface::SurfaceKind;
        let mut k = Kernel::default();
        let keeps_none = Kernel {
            memoize_curve_caches: false,
            ..Kernel::default()
        };
        let bits = |b: Option<f64>| b.map(f64::to_bits);
        let all = cones(&k);
        let mut checked = 0;
        for (name, s, _, _) in &all {
            let SurfaceKind::Cone(c) = s.kind() else {
                unreachable!()
            };
            let (net, lifted) = nets(&k, s, 1.0e-3);
            let (u0, u1) = (net.u[net.p], net.u[net.nu]);
            let (v0, v1) = (net.v[net.q], net.v[net.nv]);
            let mid = 0.5 * (u0 + u1);
            let windows = [
                None,
                Some([[u0, mid], [v0, v1]]),
                Some([[mid, u1], [v0, v1]]),
            ];
            let mut flipped = c.clone();
            flipped.set_out_of_bounds_enabled(!c.rev.is_out_of_bounds_enabled());
            let scoped = c.clone();
            scoped
                .rev
                .base
                .set_out_of_bounds_enabled_in_place(!c.rev.is_out_of_bounds_enabled());
            assert_ne!(
                scoped.rev.is_out_of_bounds_enabled(),
                c.rev.is_out_of_bounds_enabled(),
                "{name}"
            );
            let mut asked = Vec::new();
            for (ci, cone) in [c, &flipped, &scoped].into_iter().enumerate() {
                for (ni, n) in [&net, &lifted].into_iter().enumerate() {
                    for w in windows {
                        let swept = super::cone_net_residual_within(&keeps_none, cone, n, w);
                        let swept = swept.unwrap();
                        let before = k.work_counters.cone_net_residuals();
                        let first = super::cone_net_residual_within(&k, cone, n, w).unwrap();
                        let again = super::cone_net_residual_within(&k, cone, n, w).unwrap();
                        let sweeps = k.work_counters.cone_net_residuals() - before;
                        assert_eq!(bits(first), bits(swept), "{name} {w:?}");
                        assert_eq!(bits(again), bits(swept), "{name} {w:?}");
                        // (a window is keyed by its sweep range: one whose sweep range an
                        // earlier window of this cone and net had reads that one's bound)
                        let sweep = w.map(|[u, v]| {
                            let [lo, hi] = if cone.rev.swap_uv { v } else { u };
                            [lo.to_bits(), hi.to_bits()]
                        });
                        let seen = asked.contains(&(ci, ni, sweep));
                        asked.push((ci, ni, sweep));
                        let expected = match swept {
                            Some(_) if seen => 0,
                            Some(_) => 1,
                            None => 2,
                        };
                        assert_eq!(sweeps, expected, "{name} {w:?}: {swept:?}");
                        checked += 1;
                    }
                }
            }
        }
        assert_eq!(checked, all.len() * 18);

        let (name, s, _, _) = &all[0];
        let SurfaceKind::Cone(c) = s.kind() else {
            unreachable!()
        };
        let (net, _) = nets(&k, s, 0.0);
        let kept = super::cone_net_residual_within(&k, c, &net, None).unwrap();
        assert!(kept.is_some(), "{name}");
        let token = crate::kernel::CancelToken::default();
        k.set_cancel_token(token.clone());
        token.cancel();
        let stopped = super::cone_net_residual_within(&k, c, &net, None);
        assert!(
            matches!(&stopped, Err(e) if e.is_cancelled()),
            "{name}: {stopped:?}"
        );
    }

    /// check-once: windows that differ only along the net's linear direction (the trims of a
    /// thread's turns on its cylinder, one turn above the other) read one kept residual. The
    /// sweep reads only the window's sweep range ([`super::enclose`]), so the second window's
    /// answer is bit for bit what a kernel that keeps nothing sweeps for it, with no second
    /// sweep; a window with another sweep range is swept on its own.
    #[test]
    fn windows_along_the_linear_direction_share_one_residual() {
        use crate::surface::surface::SurfaceKind;
        let k = Kernel::default();
        let keeps_none = Kernel {
            memoize_curve_caches: false,
            ..Kernel::default()
        };
        let bits = |b: Option<f64>| b.map(f64::to_bits);
        let mut checked = 0;
        for (name, s, _, _) in &cones(&k) {
            let SurfaceKind::Cone(c) = s.kind() else {
                unreachable!()
            };
            let (net, _) = nets(&k, s, 1.0e-3);
            let (u0, u1) = (net.u[net.p], net.u[net.nu]);
            let (v0, v1) = (net.v[net.q], net.v[net.nv]);
            let (um, vm) = (0.5 * (u0 + u1), 0.5 * (v0 + v1));
            // the same sweep range, two ranges along the linear direction
            let (low, high) = if c.rev.swap_uv {
                ([[u0, um], [v0, vm]], [[um, u1], [v0, vm]])
            } else {
                ([[u0, um], [v0, vm]], [[u0, um], [vm, v1]])
            };
            let first = super::cone_net_residual_within(&k, c, &net, Some(low)).unwrap();
            if first.is_none() {
                continue;
            }
            let before = k.work_counters.cone_net_residuals();
            let read = super::cone_net_residual_within(&k, c, &net, Some(high)).unwrap();
            assert_eq!(
                k.work_counters.cone_net_residuals(),
                before,
                "{name}: no second sweep"
            );
            let swept = super::cone_net_residual_within(&keeps_none, c, &net, Some(high)).unwrap();
            assert_eq!(bits(read), bits(swept), "{name}");
            assert_eq!(bits(first), bits(swept), "{name}");
            // another sweep range is swept on its own
            let other = if c.rev.swap_uv {
                [[u0, u1], [vm, v1]]
            } else {
                [[um, u1], [v0, v1]]
            };
            super::cone_net_residual_within(&k, c, &net, Some(other)).unwrap();
            assert_eq!(k.work_counters.cone_net_residuals(), before + 1, "{name}");
            checked += 1;
        }
        assert!(checked > 0, "some cone's residual was found");
    }

    /// check-once: a piece of the whole net's sweep partition inside a window is bounded once
    /// and read back by every later window holding it. After the whole net (every piece kept),
    /// a window bisects only the pieces reaching past its sweep range, at most its two ends,
    /// and its bound is bit for bit the one a kernel keeping nothing sweeps.
    #[test]
    fn a_partition_piece_is_bounded_once_for_every_window_holding_it() {
        use crate::surface::surface::SurfaceKind;
        let k = Kernel::default();
        let keeps_none = Kernel {
            memoize_curve_caches: false,
            ..Kernel::default()
        };
        let bits = |b: Option<f64>| b.map(f64::to_bits);
        let mut checked = 0;
        for (name, s, _, _) in &cones(&k) {
            let SurfaceKind::Cone(c) = s.kind() else {
                unreachable!()
            };
            let (net, _) = nets(&k, s, 1.0e-3);
            if super::cone_net_residual(&k, c, &net).unwrap().is_none() {
                continue;
            }
            let (u0, u1) = (net.u[net.p], net.u[net.nu]);
            let (v0, v1) = (net.v[net.q], net.v[net.nv]);
            for f in [0.1, 0.37, 0.5, 0.83] {
                let window = if c.rev.swap_uv {
                    let vm = v0 + f * (v1 - v0);
                    [[u0, u1], [v0 + 0.5 * f * (v1 - v0), vm + 0.1 * (v1 - vm)]]
                } else {
                    let um = u0 + f * (u1 - u0);
                    [[u0 + 0.5 * f * (u1 - u0), um + 0.1 * (u1 - um)], [v0, v1]]
                };
                let before = k.work_counters.cone_residual_pieces();
                let read = super::cone_net_residual_within(&k, c, &net, Some(window)).unwrap();
                let bisected = k.work_counters.cone_residual_pieces() - before;
                assert!(
                    bisected <= 2,
                    "{name} {window:?}: {bisected} pieces bisected"
                );
                let swept =
                    super::cone_net_residual_within(&keeps_none, c, &net, Some(window)).unwrap();
                assert_eq!(bits(read), bits(swept), "{name} {window:?}");
                checked += 1;
            }
        }
        assert!(checked > 0, "some cone's residual was found");
    }

    #[test]
    fn cone_ruling_affine_fast_path_certifies_seams_and_rejects_adversarial_trims() {
        use super::super::{analytic_affine_trim_gap_bound, trim_same_parameter_gap_bound_within};
        use crate::curve::curve::Curve;
        use crate::curve::line::Line;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW, NOZ};

        let k = Kernel::default();
        let make_uv_bspline = |a: Point2, b: Point2, t0: f64, t1: f64| -> Curve {
            let n = NurbCurve::new(
                vec![
                    CPoint::new(a.x, a.y, NOZ, NOW),
                    CPoint::new(b.x, b.y, NOZ, NOW),
                ],
                1,
                vec![t0, t0, t1, t1],
            )
            .unwrap();
            Curve::from(BSplineCurve::from_nurb(n, 2, false))
        };
        let make_3d_line = |p0: Point3, p1: Point3| -> Curve {
            let mut l = Line::from_points(p0, p1, 3);
            l.make_nurb().unwrap();
            Curve::from(l)
        };

        for origin in [Point3::ZERO, Point3::new(1.0e5, -2.0e5, 3.0e4)] {
            for (bot, top) in [(2.0, 2.0), (2.0, 0.5)] {
                for (a0, a1) in [(0.0, 360.0), (30.0, 190.0)] {
                    for swap in [false, true] {
                        for inside_out in [false, true] {
                            let mut c = Cone::new_bounded(
                                origin,
                                Vec3::X,
                                Vec3::Y,
                                bot,
                                top,
                                a0,
                                a1,
                                12.0,
                                swap,
                                inside_out,
                                true,
                            );
                            c.make_nurb(&k).unwrap();
                            let dom = c.rev.base.natural_uv_domain();
                            let s = Surface::from(c.clone());
                            let (sig0, sig1, lam0, lam1) = if swap {
                                (dom.min().y, dom.max().y, dom.min().x, dom.max().x)
                            } else {
                                (dom.min().x, dom.max().x, dom.min().y, dom.max().y)
                            };
                            let mk_uv = |sig: f64, lam: f64| {
                                if swap {
                                    Point2::new(lam, sig)
                                } else {
                                    Point2::new(sig, lam)
                                }
                            };
                            for sig_end in [sig0, sig1] {
                                // 1. Exact seam ruling (both full domain & sub-interval)
                                let uv0 = mk_uv(sig_end, lam0);
                                let uv1 = mk_uv(sig_end, lam1);
                                let p0 = s.evaluate_point(&k, uv0).unwrap();
                                let p1 = s.evaluate_point(&k, uv1).unwrap();
                                let c3 = make_3d_line(p0, p1);
                                let uv = make_uv_bspline(uv0, uv1, 0.0, 1.0);

                                let bound =
                                    analytic_affine_trim_gap_bound(&s, &c3, &uv, [0.0, 1.0], 1e-5)
                                        .expect("exact seam ruling should certify");
                                assert!(bound <= 1.0e-9, "seam bound too loose: {bound:e}");
                                for m in 0..=8 {
                                    let t = f64::from(m) / 8.0;
                                    let cp = c3.evaluate_point(&k, t).unwrap();
                                    let wp = uv.evaluate_point(&k, t).unwrap();
                                    let sp = s.evaluate_point(&k, Point2::new(wp.x, wp.y)).unwrap();
                                    let gap = (cp - sp).length();
                                    assert!(gap <= bound, "sampled gap {gap:e} > bound {bound:e}");
                                }

                                // 2. `trim_same_parameter_gap_bound_within` certifies with 0 cone_net_residual sweeps
                                let before = k.work_counters.cone_net_residuals();
                                let res = trim_same_parameter_gap_bound_within(
                                    &k,
                                    &s,
                                    &c3,
                                    &uv,
                                    [0.0, 1.0],
                                    1.0e-7,
                                    [1.0e-5, 1.0e-5],
                                    Some(64),
                                )
                                .unwrap();
                                assert!(res.is_some_and(|g| g <= 1.0e-5));
                                assert_eq!(
                                    k.work_counters.cone_net_residuals(),
                                    before,
                                    "cone ruling fast path should avoid cone_net_residual sweep"
                                );

                                // 3. Off-surface ruling shifted by 1e-3 must report >= 1e-3
                                let shifted = make_3d_line(
                                    p0 + Vec3::new(1.0e-3, 0.0, 0.0),
                                    p1 + Vec3::new(1.0e-3, 0.0, 0.0),
                                );
                                let off_bound = analytic_affine_trim_gap_bound(
                                    &s,
                                    &shifted,
                                    &uv,
                                    [0.0, 1.0],
                                    1e-5,
                                )
                                .expect("shifted seam ruling still gives valid upper bound");
                                assert!(
                                    off_bound >= 0.99e-3,
                                    "shifted bound {off_bound:e} failed soundness"
                                );
                            }

                            // 4. Non-seam interior ruling returns None (clean fallback)
                            let sig_mid = 0.5 * (sig0 + sig1);
                            let uv0 = mk_uv(sig_mid, lam0);
                            let uv1 = mk_uv(sig_mid, lam1);
                            let c3 = make_3d_line(
                                s.evaluate_point(&k, uv0).unwrap(),
                                s.evaluate_point(&k, uv1).unwrap(),
                            );
                            let uv_mid = make_uv_bspline(uv0, uv1, 0.0, 1.0);
                            assert!(analytic_affine_trim_gap_bound(
                                &s,
                                &c3,
                                &uv_mid,
                                [0.0, 1.0],
                                1e-5
                            )
                            .is_none());

                            // 5. Diagonal trim across sweep returns None (clean fallback)
                            let uv_diag =
                                make_uv_bspline(mk_uv(sig0, lam0), mk_uv(sig1, lam1), 0.0, 1.0);
                            assert!(analytic_affine_trim_gap_bound(
                                &s,
                                &c3,
                                &uv_diag,
                                [0.0, 1.0],
                                1e-5
                            )
                            .is_none());

                            // 6. Height genuinely outside clamping domain returns None
                            let uv_oob = make_uv_bspline(
                                mk_uv(sig0, lam0 - 1.0),
                                mk_uv(sig0, lam1 + 1.0),
                                0.0,
                                1.0,
                            );
                            assert!(analytic_affine_trim_gap_bound(
                                &s,
                                &c3,
                                &uv_oob,
                                [0.0, 1.0],
                                1e-5
                            )
                            .is_none());
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn cone_fitted_within_and_bound_stay_consistent_on_scale_1000_tiny_radius_cylinder() {
        use super::super::{
            trim_image_gap_bound_within_any, trim_image_gap_within,
            trim_same_parameter_gap_bound_within,
        };
        use crate::curve::curve::Curve;
        use crate::curve::line::Line;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW, NOZ};

        let k = Kernel::default();
        // Scale-1000 r=1e-4 quarter cylinder (as on crown at scale 1000, d=1e-4):
        // `cone_net_residual_within` (~1.57e-4) exceeds tol=4e-5 and the cylinder's width
        // (~1.41e-4), so `keep_trim_covered`'s fitted before/after checks must evaluate both
        // the exact ruling and a slightly nudged trim under the same `TrimPair` prover while
        // `trim_same_parameter_gap_bound_within` still certifies the ruling with zero residual
        // sweeps.
        let mut c = Cone::new_bounded(
            Point3::new(57_000.0, 37_000.0, 22_000.0),
            Vec3::X,
            Vec3::Z,
            1.0e-4,
            1.0e-4,
            0.0,
            90.0,
            44_000.0,
            false,
            false,
            true,
        );
        c.make_nurb(&k).unwrap();
        let s = Surface::from(c.clone());
        let dom = c.rev.base.natural_uv_domain();
        let uv0 = Point2::new(dom.min().x, dom.min().y);
        let uv1 = Point2::new(dom.min().x, dom.max().y);
        let p0 = s.evaluate_point(&k, uv0).unwrap();
        let p1 = s.evaluate_point(&k, uv1).unwrap();
        let mut l = Line::from_points(p0, p1, 3);
        l.make_nurb().unwrap();
        let c3 = Curve::from(l);
        let uv = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(
                vec![
                    CPoint::new(uv0.x, uv0.y, NOZ, NOW),
                    CPoint::new(uv1.x, uv1.y, NOZ, NOW),
                ],
                1,
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap(),
            2,
            false,
        ));
        let uv_nudged = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(
                vec![
                    CPoint::new(uv0.x + 1.0e-6, uv0.y, NOZ, NOW),
                    CPoint::new(uv1.x, uv1.y, NOZ, NOW),
                ],
                1,
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap(),
            2,
            false,
        ));
        let tol = 4.0e-5;
        let floor = 4.0e-8;

        // 1. Same-parameter path keeps the zero-sweep cone-ruling fast path.
        let before_sweeps = k.work_counters.cone_net_residuals();
        let same_param = trim_same_parameter_gap_bound_within(
            &k,
            &s,
            &c3,
            &uv,
            [0.0, 1.0],
            floor,
            [tol, tol],
            Some(64),
        )
        .unwrap();
        assert!(
            same_param.is_some_and(|g| g <= tol),
            "same_param={same_param:?}"
        );
        assert_eq!(k.work_counters.cone_net_residuals(), before_sweeps);

        // 2. Fitted `within` and `bound_within_any` agree on the exact ruling and stay
        // consistent with the nudged trim (no false `keep_trim_covered` tolerance inflation).
        let within = trim_image_gap_within(&k, &s, &c3, &uv, [0.0, 1.0], floor, tol).unwrap();
        let bound_exact = trim_image_gap_bound_within_any(
            &k,
            &s,
            &c3,
            &uv,
            [0.0, 1.0],
            floor,
            [tol, f64::INFINITY],
            Some(64),
            false,
        )
        .unwrap();
        let bound_nudged = trim_image_gap_bound_within_any(
            &k,
            &s,
            &c3,
            &uv_nudged,
            [0.0, 1.0],
            floor,
            [tol, f64::INFINITY],
            Some(64),
            false,
        )
        .unwrap();
        assert_eq!(
            within,
            bound_exact.is_some_and(|b| b <= tol),
            "within={within} bound_exact={bound_exact:?}"
        );
        assert!(
            within,
            "the exact ruling lies on the r=1e-4 cylinder, bound={bound_exact:?}"
        );
        assert!(
            bound_nudged.is_some_and(|b| b <= tol),
            "nudged trim bound={bound_nudged:?}"
        );
    }

    /// #34632: a tiny partial cylinder (`r = 1e-4`, `[0°, 90°]`) far from the origin or at
    /// large coordinates must not have its polar conversion wrap an angle just below `a0` to
    /// `a0 + 360°` and clamp to `a1` (jumping across the entire 90° arc, `r * pi/2 = 1.57e-4`).
    #[test]
    fn tiny_partial_cylinder_far_from_origin_keeps_tight_residual() {
        use crate::surface::surface::{Surface, SurfaceKind};
        let k = Kernel::default();
        for (label, origin) in [
            ("60 m", Vec3::new(57_000.0, 37_000.0, 12_500.0)),
            ("far origin", Vec3::new(100_003.0, -199_997.0, 50_000.0)),
        ] {
            for (s0, s1) in [(0.0, 90.0), (270.0, 360.0), (-45.0, 45.0)] {
                let mut cyl = Cone::new_cylinder_bounded(
                    origin,
                    Vec3::X,
                    Vec3::Y,
                    1.0e-4,
                    s0,
                    s1,
                    22.0,
                    false,
                    false,
                    true,
                );
                cyl.make_nurb(&k).unwrap();
                let s = Surface::from(cyl);
                let SurfaceKind::Cone(c) = s.kind() else {
                    unreachable!()
                };
                let (net, _) = nets(&k, &s, 1.0e-5);
                let bound = super::cone_net_residual(&k, c, &net)
                    .unwrap()
                    .expect("bound must exist");
                assert!(
                    bound < 1.0e-6,
                    "{label} [{s0}, {s1}]: residual {bound:e} jumped across the arc"
                );
            }
        }
    }
}
