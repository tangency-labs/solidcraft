//! A closed bound on the gap between a curve and a ball patch face (not upstream,
//! tangency-labs/solidcraft#21124): the distance from the curve to the patch, shown within a
//! tolerance by a few pieces of one polynomial witness each, where the bisection of
//! [`crate::query::curve_surface_gap::curve_face_gap_bound_within`] cut an edge lying on a corner
//! patch into 2000 to 3300 pieces (`fillet/octahedron-all-edges`, `fillet/rectangular-pyramid-all-edges`).
//!
//! # Why the bisection needed so many pieces
//!
//! Its witness on a piece is the straight segment in the surface's parameters between the
//! nearest points of the piece's ends, and a straight segment is a chord of the curve's image:
//! the second-order term of its error, `h^2 |S_uu| / 8`, is what the pieces' size `h` must
//! bring under the tolerance, whatever the gap is. An edge on a corner patch (a rounds' end
//! arc, tangent to the patch) has a gap of rounding, 1e-12 under a tolerance of 2e-7, and
//! the bisection still cuts it until `h^2` is that small.
//!
//! # The bound
//!
//! `dist(C(t), S) <= |C(t) - S(psi(t))|` for any `psi` whose values are in the patch's parameter
//! box, the net being the surface ([`crate::surface::ball_patch::BallPatch`] evaluates by its
//! net). The witness here is `psi`, a polynomial of degree [`WITNESS_DEGREE`] per piece through
//! the nearest points of [`WITNESS_DEGREE`] + 1 Chebyshev nodes of the piece (computed, so only
//! its quality, never the bound, depends on them), its coefficients clamped into the box (so
//! the witness lies in the patch: the patch's points, not those of the whole sphere or of the
//! net continued, are what the bound measures). For a Bezier piece of the curve `X / X_w` of
//! degree `d` and the patch's single Bezier patch of degrees `p`, `q`, `S(psi) = H / H_w` with
//! `H`, `H_w` polynomials of degree `r (p + q)` in Bernstein form (the product forms of
//! [`crate::query::curve_surface_gap`]'s composed trim bound, which does the same for a trim
//! given with its curve), and
//!
//! `|C - S(psi)| = |X H_w - H X_w| / (X_w H_w) <= max_m |G_m| / min_m D_m`
//!
//! over the Bernstein coefficients `G_m` of `X H_w - H X_w` and `D_m` of `X_w H_w` (the basis
//! is non-negative with sum 1), where `min_m D_m > 0`. Every coefficient is an outward-rounded
//! interval ([`Ivl`]) from the stored data (the curve's control points as the NURB holds them, the
//! net's from its NURB), each point first moved by the piece's first point
//! (which changes no difference). A piece whose bound is above the target is halved, down to
//! [`MAX_DEPTH`], within [`MAX_PIECES`]: the witness' error falls as `h^(r + 1)`, not `h^2`.
//!
//! A corner patch is a triangle made as a quadrilateral with one side collapsed to its pole: at
//! the pole the nearest-point search returns any value of the parameter along the collapsed
//! side, and a witness through such values would swing, so those nodes take the value of the
//! closest node off the side ([`free_collapsed_parameter`]). That changes only how soon the
//! bound shows the gap, never what it proves: any witness in the box is one.
//!
//! What it proves about the patch (not the whole sphere): the witness `psi` has its
//! coefficients clamped into the patch's parameter box, so each point of it is a point of the
//! patch. The points of the patch nearest to the curve need not be found, or shown to lie in the
//! patch as a closest point of the sphere would have to be (an edge tangent to the patch,
//! along its side, has its nearest points on the boundary, where that is hardest to prove): the
//! distance to the patch is at most the distance to any of its points.
//!
//! Where the structure is not met (not one Bezier patch, a curve that is not a chain of Bezier
//! segments, a weight not positive, a degree past [`COMPOSED_MAX_DEGREE`]) or the target is
//! not reached, there is no answer and the caller bisects as before.
//!
//! Deviations: no recursion (an explicit stack, depth-bounded by [`MAX_DEPTH`]).

use super::curve_surface_gap::{
    bezier_chain, binomial, composed_piece_bound, split_bezier, BINOMIAL_MAX_DEGREE,
};
use crate::blend::fillet_section::certificate::NurbsCurve;
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::station::Nurbs;
use crate::error::SolidError;
use crate::geom::context::ProofWork;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::Point2;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::math::{NOW, NOZ};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::Result;

/// The operation the cancellation names.
const OP: &str = "query::ball_patch_gap";

/// The degree of the witness `psi` on each piece.
const WITNESS_DEGREE: usize = 5;

/// Largest composed degree bounded for a ball patch (`WITNESS_DEGREE * (p + q) + d`):
/// `ball_triangle_patch` builds a degree `(4, 2)` patch (`p + q = 6`), so with a degree-5
/// witness a quadratic arc reaches `32` and a cubic B-spline rail reaches `33` (and higher-
/// degree curves up to degree `10` stay within `40`), while `(2, 2)` `sphere_zone` patches
/// reach `22`–`23`.
const BALL_PATCH_MAX_DEGREE: usize = BINOMIAL_MAX_DEGREE;

/// The deepest halving of a curve segment.
const MAX_DEPTH: u32 = 4;

/// The most pieces bounded in one call, answered or not. A curve with more segments than that
/// in the range is declined before any of them is copied: each is one piece at least.
const MAX_PIECES: usize = 64;

/// A side of the patch: whether the free parameter along it is u, the other parameter's value on
/// it, and its control points' indices.
type Side = (bool, f64, Vec<(usize, usize)>);

/// A curve piece's homogeneous Bezier points and depth.
struct Piece {
    points: Vec<[Ivl; 4]>,
    depth: u32,
}

fn de_casteljau_1d(pts: &[[f64; 4]], s: f64) -> Option<([f64; 4], [f64; 4])> {
    let n = pts.len();
    if n == 0 {
        return None;
    }
    if n == 1 {
        return Some((*pts.first()?, [0.0; 4]));
    }
    let d = n - 1;
    let om = 1.0 - s;
    let mut work = pts.to_vec();
    for len in (2..n).rev() {
        for i in 0..len {
            let [a0, a1, a2, a3] = *work.get(i)?;
            let [b0, b1, b2, b3] = *work.get(i + 1)?;
            let slot = work.get_mut(i)?;
            *slot = [
                om * a0 + s * b0,
                om * a1 + s * b1,
                om * a2 + s * b2,
                om * a3 + s * b3,
            ];
        }
    }
    let [a0, a1, a2, a3] = *work.first()?;
    let [b0, b1, b2, b3] = *work.get(1)?;
    let deg = u32::try_from(d).ok().map(f64::from)?;
    let val = [
        om * a0 + s * b0,
        om * a1 + s * b1,
        om * a2 + s * b2,
        om * a3 + s * b3,
    ];
    let der = [
        deg * (b0 - a0),
        deg * (b1 - a1),
        deg * (b2 - a2),
        deg * (b3 - a3),
    ];
    Some((val, der))
}

fn eval_curve_piece(points: &[[Ivl; 4]], s: f64) -> Option<[f64; 3]> {
    let pts: Vec<[f64; 4]> = points
        .iter()
        .map(|p| [p[0].mid(), p[1].mid(), p[2].mid(), p[3].mid()])
        .collect();
    let (h, _) = de_casteljau_1d(&pts, s)?;
    let w = h[3];
    if !(w.is_finite() && w > 0.0) {
        return None;
    }
    let p = [h[0] / w, h[1] / w, h[2] / w];
    p.iter().all(|x| x.is_finite()).then_some(p)
}

fn eval_patch_and_derivs(
    patch: &Patch<'_>,
    u: f64,
    v: f64,
) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    let du_span = patch.u[1] - patch.u[0];
    let dv_span = patch.v[1] - patch.v[0];
    if !(du_span > 0.0 && dv_span > 0.0) {
        return None;
    }
    let su = ((u - patch.u[0]) / du_span).clamp(0.0, 1.0);
    let sv = ((v - patch.v[0]) / dv_span).clamp(0.0, 1.0);
    let mut row_val = Vec::new();
    let mut row_dv = Vec::new();
    let mut row = Vec::new();
    for i in 0..=patch.p {
        row.clear();
        for j in 0..=patch.q {
            let at = i.checked_mul(patch.nv)?.checked_add(j)?;
            let slice = patch.pw.get(4 * at..4 * at + 4)?;
            row.push([
                *slice.first()?,
                *slice.get(1)?,
                *slice.get(2)?,
                *slice.get(3)?,
            ]);
        }
        let (hv, hdv) = de_casteljau_1d(&row, sv)?;
        row_val.push(hv);
        row_dv.push(hdv);
    }
    let (h, h_su) = de_casteljau_1d(&row_val, su)?;
    let (h_sv, _) = de_casteljau_1d(&row_dv, su)?;
    let w = h[3];
    if !(w.is_finite() && w > 0.0) {
        return None;
    }
    let s = [h[0] / w, h[1] / w, h[2] / w];
    let s_u = [
        (h_su[0] - h_su[3] * s[0]) / (w * du_span),
        (h_su[1] - h_su[3] * s[1]) / (w * du_span),
        (h_su[2] - h_su[3] * s[2]) / (w * du_span),
    ];
    let s_v = [
        (h_sv[0] - h_sv[3] * s[0]) / (w * dv_span),
        (h_sv[1] - h_sv[3] * s[1]) / (w * dv_span),
        (h_sv[2] - h_sv[3] * s[2]) / (w * dv_span),
    ];
    (s.iter().all(|x| x.is_finite())
        && s_u.iter().all(|x| x.is_finite())
        && s_v.iter().all(|x| x.is_finite()))
    .then_some((s, s_u, s_v))
}

fn dot3_arr(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub3_arr(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// `x`, brought into the window `win`; as it is where a bound is not a number.
fn within(x: f64, win: [f64; 2]) -> f64 {
    if x < win[0] {
        win[0]
    } else if x > win[1] {
        win[1]
    } else {
        x
    }
}

fn drop_on_patch(
    patch: &Patch<'_>,
    win_u: [f64; 2],
    win_v: [f64; 2],
    target: [f64; 3],
    guess: Option<Point2>,
) -> Option<Point2> {
    let du_win = win_u[1] - win_u[0];
    let dv_win = win_v[1] - win_v[0];
    let mut best_u = 0.5 * (win_u[0] + win_u[1]);
    let mut best_v = 0.5 * (win_v[0] + win_v[1]);
    let mut best_d2 = f64::INFINITY;
    if let Some(g) = guess {
        let gu = within(g.x, win_u);
        let gv = within(g.y, win_v);
        if let Some((p, _, _)) = eval_patch_and_derivs(patch, gu, gv) {
            let r = sub3_arr(target, p);
            let d2 = dot3_arr(r, r);
            if d2 < best_d2 {
                best_d2 = d2;
                best_u = gu;
                best_v = gv;
            }
        }
    }
    for iu in 0..=8_u32 {
        let u = win_u[0] + (f64::from(iu) / 8.0) * du_win;
        for iv in 0..=8_u32 {
            let v = win_v[0] + (f64::from(iv) / 8.0) * dv_win;
            if let Some((p, _, _)) = eval_patch_and_derivs(patch, u, v) {
                let r = sub3_arr(target, p);
                let d2 = dot3_arr(r, r);
                if d2 < best_d2 {
                    best_d2 = d2;
                    best_u = u;
                    best_v = v;
                }
            }
        }
    }
    if !best_d2.is_finite() {
        return None;
    }
    let eps_u = 1.0e-12 * du_win;
    let eps_v = 1.0e-12 * dv_win;
    let (mut u, mut v, mut d2) = (best_u, best_v, best_d2);
    for _ in 0..32 {
        let Some((s, su, sv)) = eval_patch_and_derivs(patch, u, v) else {
            break;
        };
        let r = sub3_arr(target, s);
        let gu = dot3_arr(su, r);
        let gv = dot3_arr(sv, r);
        let auu = dot3_arr(su, su);
        let auv = dot3_arr(su, sv);
        let avv = dot3_arr(sv, sv);
        let reg = 1.0e-14 * (auu + avv + 1.0);
        // Only lock a boundary direction if its gradient is strictly nonzero and pushes outward;
        // at a collapsed pole (`su == 0` or `sv == 0`) the coordinate stays unlocked.
        let u_locked = (u <= win_u[0] + eps_u && gu < 0.0) || (u >= win_u[1] - eps_u && gu > 0.0);
        let v_locked = (v <= win_v[0] + eps_v && gv < 0.0) || (v >= win_v[1] - eps_v && gv > 0.0);
        if u_locked && v_locked {
            break;
        }
        let (du, dv) = if u_locked {
            (0.0, gv / (avv + reg))
        } else if v_locked {
            (gu / (auu + reg), 0.0)
        } else {
            let a00 = auu + reg;
            let a11 = avv + reg;
            let det = a00 * a11 - auv * auv;
            if det.abs() > 1.0e-28 * (a00 * a11 + 1.0) {
                ((a11 * gu - auv * gv) / det, (a00 * gv - auv * gu) / det)
            } else {
                (gu / a00, gv / a11)
            }
        };
        let mut try_step = |step_u: f64, step_v: f64, max_halves: usize| -> bool {
            if !(step_u.is_finite() && step_v.is_finite()) {
                return false;
            }
            let mut alpha = 1.0;
            for _ in 0..max_halves {
                let nu = within(u + alpha * step_u, win_u);
                let nv = within(v + alpha * step_v, win_v);
                if (nu - u).abs() <= 1.0e-15 * du_win && (nv - v).abs() <= 1.0e-15 * dv_win {
                    break;
                }
                if let Some((np, _, _)) = eval_patch_and_derivs(patch, nu, nv) {
                    let nr = sub3_arr(target, np);
                    let nd2 = dot3_arr(nr, nr);
                    if nd2 < d2 {
                        u = nu;
                        v = nv;
                        d2 = nd2;
                        return true;
                    }
                }
                alpha *= 0.5;
            }
            false
        };
        if !try_step(du, dv, 12) {
            // Projected steepest-descent fallback: guaranteed descent on box constraints even when
            // boundary clamping misaligned the 2x2 Gauss-Newton step.
            let scale = 1.0 / (auu + avv + reg);
            let sd_u = if u_locked { 0.0 } else { gu * scale };
            let sd_v = if v_locked { 0.0 } else { gv * scale };
            if !try_step(sd_u, sd_v, 24) {
                break;
            }
        }
    }
    Some(Point2::new(u, v))
}

/// The patch as one rational Bezier patch: degrees, parameter box, homogeneous points `(x w,
/// y w, z w, w)` u-major.
struct Patch<'a> {
    p: usize,
    q: usize,
    u: [f64; 2],
    v: [f64; 2],
    nv: usize,
    pw: &'a [f64],
}

/// The coefficients of the degree-`r` Bernstein polynomial that takes `values` at `nodes`
/// (the nodes in `[0, 1]`); `None` for a singular system.
fn interpolate(nodes: &[f64], values: &[f64]) -> Option<Vec<f64>> {
    let n = nodes.len();
    let r = n.checked_sub(1)?;
    let mut m: Vec<Vec<f64>> = Vec::new();
    for (&s, &y) in nodes.iter().zip(values) {
        let mut row = Vec::new();
        for j in 0..=r {
            row.push(binomial(r, j)? * det::powi(s, j as i32) * det::powi(1.0 - s, (r - j) as i32));
        }
        row.push(y);
        m.push(row);
    }
    for c in 0..n {
        let mut best = c;
        for i in c..n {
            if m.get(i)?.get(c)?.abs() > m.get(best)?.get(c)?.abs() {
                best = i;
            }
        }
        if best != c {
            let (upper, lower) = (m.get(c)?.clone(), m.get(best)?.clone());
            *m.get_mut(c)? = lower;
            *m.get_mut(best)? = upper;
        }
        let pivot = *m.get(c)?.get(c)?;
        if pivot.abs().partial_cmp(&1.0e-14) != Some(std::cmp::Ordering::Greater) {
            return None;
        }
        for i in 0..n {
            if i == c {
                continue;
            }
            let f = *m.get(i)?.get(c)? / pivot;
            if f != 0.0 {
                let pivot_row = m.get(c)?.clone();
                let row = m.get_mut(i)?;
                for (x, y) in row.iter_mut().zip(&pivot_row) {
                    *x -= f * y;
                }
            }
        }
    }
    (0..n)
        .map(|i| {
            let row = m.get(i)?;
            let x = row.get(n)? / row.get(i)?;
            x.is_finite().then_some(x)
        })
        .collect()
}

/// The patch of `net` when it is one rational Bezier patch of positive weights.
fn bezier_patch(net: &Nurbs) -> Option<Patch<'_>> {
    let (p, q) = (net.p, net.q);
    if net.nu != p + 1 || net.nv != q + 1 || net.pw.len() != 4 * net.nu * net.nv {
        return None;
    }
    let clamped = |k: &[f64], deg: usize| -> Option<[f64; 2]> {
        let (&a, &b) = (k.first()?, k.last()?);
        (k.len() == 2 * (deg + 1)
            && a < b
            && k.iter().take(deg + 1).all(|&x| x == a)
            && k.iter().skip(deg + 1).all(|&x| x == b))
        .then_some([a, b])
    };
    let u = clamped(&net.u, p)?;
    let v = clamped(&net.v, q)?;
    net.pw
        .chunks_exact(4)
        .all(|c| c.iter().all(|x| x.is_finite()) && c.get(3).is_some_and(|&w| w > 0.0))
        .then_some(Patch {
            p,
            q,
            u,
            v,
            nv: net.nv,
            pw: &net.pw,
        })
}

/// Whether two homogeneous points are one point to a few ulps of their size (the control points
/// of a collapsed side are one, up to the rounding of how they were made; any parameter of the
/// side is then a witness for it up to that rounding, which the bound counts as it counts all).
fn same_point(a: &[f64], b: &[f64]) -> bool {
    let (wa, wb) = (
        a.get(3).copied().unwrap_or(0.0),
        b.get(3).copied().unwrap_or(0.0),
    );
    wa > 0.0
        && wb > 0.0
        && (0..3).all(|c| {
            let (x, y) = (
                a.get(c).copied().unwrap_or(f64::NAN) / wa,
                b.get(c).copied().unwrap_or(f64::NAN) / wb,
            );
            (x - y).abs() <= 1.0e-12 * (1.0 + x.abs())
        })
}

/// Where a side of the patch is collapsed to a point (a corner patch's pole: every control point
/// of the side is one), the parameter along it is free at the nearest points found on it, and
/// a nearest-point search returns any of them: a witness through such values would swing along
/// the side. Each such node takes the value of the closest node (in order) that is off the
/// side, so the witness is smooth; any parameters in the box are a witness, so this never
/// changes what the bound proves, only how soon it shows it.
fn free_collapsed_parameter(patch: &Patch<'_>, uvs: &mut [Point2]) {
    // (the side's control points, as indices of the u-major net)
    let point = |i: usize, k: usize| -> Option<&[f64]> {
        let at = i.checked_mul(patch.nv)?.checked_add(k)?;
        patch.pw.get(4 * at..4 * at + 4)
    };
    let (nu, nv) = (patch.p + 1, patch.q + 1);
    // (side `v = v_a`, `v = v_b`: the free parameter is u; `u = u_a`, `u = u_b`: it is v)
    let sides: [Side; 4] = [
        (true, patch.v[0], (0..nu).map(|i| (i, 0)).collect()),
        (true, patch.v[1], (0..nu).map(|i| (i, nv - 1)).collect()),
        (false, patch.u[0], (0..nv).map(|k| (0, k)).collect()),
        (false, patch.u[1], (0..nv).map(|k| (nu - 1, k)).collect()),
    ];
    for (along_u, value, points) in &sides {
        let first = points.first().and_then(|&(i, k)| point(i, k));
        let collapsed = first.is_some_and(|f| {
            points
                .iter()
                .all(|&(i, k)| point(i, k).is_some_and(|q| same_point(q, f)))
        });
        if !collapsed {
            continue;
        }
        // (a point a rounding off the side, a lifted curve's, is as free as one on it)
        let near = 1.0e-9
            * if *along_u {
                patch.v[1] - patch.v[0]
            } else {
                patch.u[1] - patch.u[0]
            };
        let on = |w: &Point2| {
            if *along_u {
                (w.y - *value).abs() <= near
            } else {
                (w.x - *value).abs() <= near
            }
        };
        let free: Vec<bool> = uvs.iter().map(on).collect();
        for n in 0..uvs.len() {
            if !free.get(n).copied().unwrap_or(false) {
                continue;
            }
            // the nearest node (by index) off the side
            let donor = (1..uvs.len())
                .flat_map(|d| [n.checked_sub(d), Some(n + d)])
                .flatten()
                .find(|&m| m < uvs.len() && !free.get(m).copied().unwrap_or(true));
            if let Some(m) = donor {
                let from = uvs.get(m).copied();
                if let (Some(from), Some(w)) = (from, uvs.get_mut(n)) {
                    if *along_u {
                        w.x = from.x;
                    } else {
                        w.y = from.y;
                    }
                }
            }
        }
    }
}

/// The curve's NURB as stored: its knots and homogeneous control points `(x w, y w, z w, w)` as
/// the kernel holds them and evaluates them, not divided by the weights and multiplied again
/// (which would move each coordinate by a few ulps that the bound would not count). `None` for a
/// curve without NURB data, of degree 0, with knots that do not number its points plus its order,
/// or with a weight not positive and finite.
fn stored_curve(c: &BSplineCurve) -> Option<NurbsCurve> {
    let nurb = c.nurb.as_ref()?;
    let u = nurb.knots().to_vec();
    let cpts = nurb.cpts();
    let (p, n) = (c.degree().ok()?, cpts.len());
    if p < 1 || u.len() != n + p + 1 {
        return None;
    }
    let mut pw = Vec::new();
    for cp in cpts {
        let w = if cp.w == NOW { 1.0 } else { cp.w };
        let z = if cp.z == NOZ { 0.0 } else { cp.z };
        if !(w > 0.0 && w.is_finite() && cp.x.is_finite() && cp.y.is_finite() && z.is_finite()) {
            return None;
        }
        pw.extend_from_slice(&[cp.x, cp.y, z, w]);
    }
    Some(NurbsCurve { p, n, u, pw })
}

/// A proved bound on the distance from `curve` over `range` to the ball patch `surface`, when
/// it is at most `enough` (and `over`), with the number of pieces bounded; `(None, n)` where
/// the structure is not met or the bound is not reached within the pieces allowed (the caller
/// bisects then).
///
/// Runs on [`Kernel::optional_proof_view`] with a [`ProofWork`] allowance, so polls see real
/// cancellation without spending any of the caller's fuel budget: a decline leaves the bisection
/// the fuel it had.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
pub(super) fn ball_patch_gap_bound(
    k: &Kernel,
    surface: &Surface,
    face_domain: &Extent2d,
    curve: &BSplineCurve,
    [lo, hi]: [f64; 2],
    [enough, over]: [f64; 2],
) -> Result<(Option<f64>, usize)> {
    let none = (None, 0);
    let SurfaceKind::BallPatch(bp) = surface.kind() else {
        return Ok(none);
    };
    if !(lo.is_finite() && hi.is_finite() && lo < hi && enough.is_finite() && enough > 0.0) {
        return Ok(none);
    }
    let Ok(net) = Nurbs::of(bp.net()) else {
        return Ok(none);
    };
    let Some(patch) = bezier_patch(&net) else {
        return Ok(none);
    };
    let Some(cn) = stored_curve(curve) else {
        return Ok(none);
    };
    let d = cn.p;
    let degree = WITNESS_DEGREE * (patch.p + patch.q) + d;
    let inside = matches!(
        (cn.u.get(cn.p), cn.u.get(cn.n)),
        (Some(&d0), Some(&d1)) if d0 <= lo && hi <= d1
    );
    if !inside
        || degree > BALL_PATCH_MAX_DEGREE
        || cn.pw.len() != 4 * cn.n
        || cn.n < cn.p + 1
        || (cn.n - 1).checked_rem(cn.p) != Some(0)
        || !bezier_chain(&cn.u, cn.p, cn.n)
        || !cn
            .pw
            .chunks_exact(4)
            .all(|c| c.iter().all(|x| x.is_finite()) && c.get(3).is_some_and(|&w| w > 0.0))
    {
        return Ok(none);
    }
    // (a face's parameters are a finite box: an end that is not, NaN among them, would fall out
    // of the windows below, `f64::max` and `f64::min` taking the net's end in its place)
    let bounds = [
        face_domain.u_min(),
        face_domain.u_max(),
        face_domain.v_min(),
        face_domain.v_max(),
    ];
    if !bounds.iter().all(|x| x.is_finite()) {
        return Ok(none);
    }
    // (the witness lies in the face's part of the net's box: the gap to a face whose parameters
    // are a part of the net's is not the gap to the whole patch)
    let win_u = [
        patch.u[0].max(face_domain.u_min()),
        patch.u[1].min(face_domain.u_max()),
    ];
    let win_v = [
        patch.v[0].max(face_domain.v_min()),
        patch.v[1].min(face_domain.v_max()),
    ];
    if !(win_u[0] < win_u[1] && win_v[0] < win_v[1]) {
        return Ok(none);
    }
    // Polls see real cancellation on `optional_proof_view` metered by `ProofWork`, without spending
    // the caller's fuel budget (`Curve::proved_together_with_work` pattern).
    k.check_real_cancelled(OP)?;
    let work = ProofWork::new(crate::prism::sheet::READ_WORK);
    let mut pieces = 0_usize;
    let result = (|| -> Result<Option<f64>> {
        let Some(query) = k.optional_proof_view(&work) else {
            return Ok(None);
        };
        let r = WITNESS_DEGREE;
        let nodes: Vec<f64> = (0..=r)
            .map(|i| 0.5 * (1.0 - det::cos(std::f64::consts::PI * (i as f64) / (r as f64))))
            .collect();
        let mut starts: Vec<f64> = Vec::new();
        for &x in &cn.u {
            if starts.last() != Some(&x) {
                starts.push(x);
            }
        }
        // the segments meeting `range`, counted before any is copied: past [`MAX_PIECES`] of them
        // the proof cannot finish (each is one piece at least), and the caller bisects at once
        let meets = |ends: &[f64]| matches!(ends, &[a, b] if a < hi && lo < b);
        let mut roots = 0_usize;
        for ends in starts.windows(2) {
            query.check_cancelled(OP)?;
            roots += usize::from(meets(ends));
        }
        if roots > MAX_PIECES {
            return Ok(None);
        }
        // the segments meeting `range`, as pieces
        let mut stack: Vec<Piece> = Vec::new();
        for (j, ends) in starts.windows(2).enumerate() {
            query.check_cancelled(OP)?;
            if !meets(ends) {
                continue;
            }
            let mut points = Vec::new();
            for i in 0..=cn.p {
                let at = j * cn.p + i;
                let Some(s) = cn.pw.get(4 * at..4 * at + 4) else {
                    return Ok(None);
                };
                let &[x, y, z, w] = s else {
                    return Ok(None);
                };
                points.push([x, y, z, w].map(Ivl::from));
            }
            stack.push(Piece { points, depth: 0 });
        }
        stack.reverse();
        let patch_knots = [vec![patch.u[0], patch.u[1]], vec![patch.v[0], patch.v[1]]];
        let mut worst = 0.0_f64;
        while let Some(piece) = stack.pop() {
            query.check_cancelled(OP)?;
            if pieces >= MAX_PIECES {
                return Ok(None);
            }
            pieces += 1;
            // the witness: the nearest points at the nodes, a polynomial through them
            let mut uvs: Vec<Point2> = Vec::new();
            let mut guess = None;
            let mut found = true;
            for &s in &nodes {
                query.check_cancelled(OP)?;
                let Some(uv) = eval_curve_piece(&piece.points, s)
                    .and_then(|target| drop_on_patch(&patch, win_u, win_v, target, guess))
                else {
                    found = false;
                    break;
                };
                guess = Some(uv);
                uvs.push(uv);
            }
            if found {
                free_collapsed_parameter(&patch, &mut uvs);
            }
            let bound = if found {
                let us: Vec<f64> = uvs.iter().map(|w| w.x).collect();
                let vs: Vec<f64> = uvs.iter().map(|w| w.y).collect();
                match (interpolate(&nodes, &us), interpolate(&nodes, &vs)) {
                    (Some(cu), Some(cv)) => {
                        // (polynomial trim with weights 1, clamped into the face window of the patch)
                        let tw: Vec<[Ivl; 3]> = cu
                            .iter()
                            .zip(&cv)
                            .map(|(&u, &v)| {
                                [
                                    Ivl::from(within(u, win_u)),
                                    Ivl::from(within(v, win_v)),
                                    Ivl::from(1.0),
                                ]
                            })
                            .collect();
                        let reference = piece.points.first().and_then(|first| {
                            let w0 = first[3];
                            let r = [
                                (first[0] / w0).mid(),
                                (first[1] / w0).mid(),
                                (first[2] / w0).mid(),
                            ];
                            r.iter().all(|x| x.is_finite()).then(|| r.map(Ivl::from))
                        });
                        let mut cuts = 0_usize;
                        reference.and_then(|r| {
                            composed_piece_bound(
                                &piece.points,
                                tw,
                                &net,
                                &patch_knots,
                                r,
                                &mut cuts,
                            )
                        })
                    }
                    _ => None,
                }
            } else {
                None
            };
            match bound {
                Some(b) if b <= enough => worst = worst.max(b),
                _ => {
                    let hopeless = bound.is_some_and(|b| piece.depth >= 2 && b > 64.0 * enough);
                    if piece.depth >= MAX_DEPTH || hopeless {
                        return Ok(None);
                    }
                    let (left, right) = split_bezier(&piece.points, 0.5);
                    stack.push(Piece {
                        points: right,
                        depth: piece.depth + 1,
                    });
                    stack.push(Piece {
                        points: left,
                        depth: piece.depth + 1,
                    });
                }
            }
        }
        Ok((worst <= enough && worst <= over && worst.is_finite()).then_some(worst))
    })();
    k.check_real_cancelled(OP)?;
    match result {
        Err(error @ SolidError::Cancelled { .. }) => Err(error),
        _ if work.is_disabled() => Ok((None, pieces)),
        Ok(answer) => Ok((answer, pieces)),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests;
