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
//! segments, a weight not positive, a degree past [`MAX_COMPOSED_DEGREE`]) or the target is
//! not reached, there is no answer and the caller bisects as before.
//!
//! Deviations: no recursion (an explicit stack, depth-bounded by [`MAX_DEPTH`]).

use crate::blend::fillet_section::certificate::NurbsCurve;
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::station::Nurbs;
use crate::curve::curve::Curve;
use crate::error::ignored;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::Point2;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::math::{NOW, NOZ};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::Result;

/// The operation the cancellation names.
const OP: &str = "query::ball_patch_gap";

/// The degree of the witness `psi` on each piece.
const WITNESS_DEGREE: usize = 5;

/// The deepest halving of a curve segment.
const MAX_DEPTH: u32 = 4;

/// The most pieces bounded in one call, answered or not. A curve with more segments than that
/// in the range is declined before any of them is copied: each is one piece at least.
const MAX_PIECES: usize = 64;

/// The largest degree of `X H_w` (its work grows with the square of it).
const MAX_COMPOSED_DEGREE: usize = 40;

/// A side of the patch: whether the free parameter along it is u, the other parameter's value on
/// it, and its control points' indices.
type Side = (bool, f64, Vec<(usize, usize)>);

/// A polynomial in Bernstein form.
type Poly = Vec<Ivl>;

/// A curve piece's homogeneous Bezier points, its parameter range and depth.
struct Piece {
    points: Vec<[Ivl; 4]>,
    range: [f64; 2],
    depth: u32,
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

/// `n` choose `k`, exact for the sizes used here.
fn binomial(n: usize, k: usize) -> Option<f64> {
    if k > n || n > 50 {
        return None;
    }
    let mut c = 1.0_f64;
    for i in 0..k {
        c = c * ((n - i) as f64) / ((i + 1) as f64);
        c = c.round();
    }
    Some(c)
}

/// The Bernstein form of the product of `a` and `b`.
fn product(a: &[Ivl], b: &[Ivl]) -> Option<Poly> {
    let (m, n) = (a.len().checked_sub(1)?, b.len().checked_sub(1)?);
    let mut out = vec![Ivl::from(0.0); m + n + 1];
    for (i, &x) in a.iter().enumerate() {
        for (j, &y) in b.iter().enumerate() {
            let ratio =
                Ivl::from(binomial(m, i)? * binomial(n, j)?) / Ivl::from(binomial(m + n, i + j)?);
            let slot = out.get_mut(i + j)?;
            *slot = *slot + ratio * x * y;
        }
    }
    Some(out)
}

/// `a` to the power `e` in Bernstein form.
fn power(a: &[Ivl], e: usize) -> Option<Poly> {
    let mut out = vec![Ivl::from(1.0)];
    for _ in 0..e {
        out = product(&out, a)?;
    }
    Some(out)
}

/// The two halves of the Bezier points `pts` (de Casteljau at 1/2).
fn halve(pts: &[[Ivl; 4]]) -> (Vec<[Ivl; 4]>, Vec<[Ivl; 4]>) {
    let half = Ivl::from(0.5);
    let mut row = pts.to_vec();
    let mut left = Vec::new();
    let mut right = Vec::new();
    while let (Some(&first), Some(&last)) = (row.first(), row.last()) {
        left.push(first);
        right.push(last);
        let next: Vec<[Ivl; 4]> = row
            .windows(2)
            .map(|w| match w {
                [a, b] => [
                    (a[0] + b[0]) * half,
                    (a[1] + b[1]) * half,
                    (a[2] + b[2]) * half,
                    (a[3] + b[3]) * half,
                ],
                _ => [Ivl::from(0.0); 4],
            })
            .collect();
        row = next;
    }
    right.reverse();
    (left, right)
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

/// The upper bound of the norm of the vector of intervals.
fn norm_upper(v: [Ivl; 3]) -> Option<f64> {
    let sq = |a: Ivl| {
        let m = Ivl::from(a.mag());
        m * m
    };
    let s = sq(v[0]) + sq(v[1]) + sq(v[2]);
    let hi = s.sqrt().hi;
    (v.iter().all(|a| a.is_finite()) && hi.is_finite()).then_some(hi)
}

/// The proved bound of `max |C(t) - S(psi(t))|` over one piece, `psi` given by the Bernstein
/// coefficients `cu`, `cv` (within the patch's box).
fn piece_bound(patch: &Patch<'_>, piece: &[[Ivl; 4]], cu: &[f64], cv: &[f64]) -> Option<f64> {
    let (p, q) = (patch.p, patch.q);
    let first = piece.first()?;
    let w0 = first[3];
    // (the reference point: any float does, as it moves the curve and the patch alike)
    let reference: [f64; 3] = [
        (first[0] / w0).mid(),
        (first[1] / w0).mid(),
        (first[2] / w0).mid(),
    ];
    let moved = |h: [Ivl; 4]| -> [Ivl; 4] {
        let w = h[3];
        [
            h[0] - Ivl::from(reference[0]) * w,
            h[1] - Ivl::from(reference[1]) * w,
            h[2] - Ivl::from(reference[2]) * w,
            w,
        ]
    };
    // (`A = u - u_a`, `B = u_b - u`, `E = v - v_a`, `F = v_b - v`, as polynomials of the piece)
    let [ua, ub] = patch.u;
    let [va, vb] = patch.v;
    let lin = |c: &[f64], f: &dyn Fn(f64) -> Ivl| -> Poly { c.iter().map(|&x| f(x)).collect() };
    let a = lin(cu, &|x| Ivl::from(x) - Ivl::from(ua));
    let b = lin(cu, &|x| Ivl::from(ub) - Ivl::from(x));
    let e = lin(cv, &|x| Ivl::from(x) - Ivl::from(va));
    let f = lin(cv, &|x| Ivl::from(vb) - Ivl::from(x));
    let pa: Vec<Poly> = (0..=p).map(|i| power(&a, i)).collect::<Option<_>>()?;
    let pb: Vec<Poly> = (0..=p).map(|i| power(&b, i)).collect::<Option<_>>()?;
    let pe: Vec<Poly> = (0..=q).map(|i| power(&e, i)).collect::<Option<_>>()?;
    let pf: Vec<Poly> = (0..=q).map(|i| power(&f, i)).collect::<Option<_>>()?;
    let r = cu.len().checked_sub(1)?;
    let degree = r.checked_mul(p + q)?;
    let mut h = vec![vec![Ivl::from(0.0); degree + 1]; 4];
    for i in 0..=p {
        let bu = product(pa.get(i)?, pb.get(p - i)?)?;
        for k in 0..=q {
            let bv = product(pe.get(k)?, pf.get(q - k)?)?;
            let basis = product(&bu, &bv)?;
            let c = Ivl::from(binomial(p, i)?) * Ivl::from(binomial(q, k)?);
            let at = i.checked_mul(patch.nv)?.checked_add(k)?;
            let s = patch.pw.get(4 * at..4 * at + 4)?;
            let pt = moved([
                Ivl::from(*s.first()?),
                Ivl::from(*s.get(1)?),
                Ivl::from(*s.get(2)?),
                Ivl::from(*s.get(3)?),
            ]);
            for (hd, &coord) in h.iter_mut().zip(pt.iter()) {
                let coord = coord * c;
                for (slot, &x) in hd.iter_mut().zip(basis.iter()) {
                    *slot = *slot + coord * x;
                }
            }
        }
    }
    let x: Vec<Poly> = (0..4)
        .map(|c| {
            piece
                .iter()
                .map(|&pt| moved(pt).get(c).copied().unwrap_or_else(Ivl::whole))
                .collect()
        })
        .collect();
    let (hw, xw) = (h.get(3)?, x.get(3)?);
    let mut g: Vec<Poly> = Vec::new();
    for dim in 0..3 {
        let left = product(x.get(dim)?, hw)?;
        let right = product(h.get(dim)?, xw)?;
        g.push(left.iter().zip(&right).map(|(&l, &r)| l - r).collect());
    }
    let den = product(xw, hw)?;
    let least = den.iter().map(|c| c.lo).fold(f64::INFINITY, f64::min);
    if !(least > 0.0 && least.is_finite()) {
        return None;
    }
    let mut most = 0.0_f64;
    for m in 0..den.len() {
        most = most.max(norm_upper([
            *g.first()?.get(m)?,
            *g.get(1)?.get(m)?,
            *g.get(2)?.get(m)?,
        ])?);
    }
    let bound = (Ivl::from(most) / Ivl::from(least)).hi;
    bound.is_finite().then_some(bound)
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

/// Whether the knots `k` of a curve of degree `p` with `n` points are those of a chain of
/// Bezier segments (clamped, every interior knot of multiplicity `p`).
fn is_bezier_chain(k: &[f64], p: usize, n: usize) -> bool {
    if p == 0 || k.len() != n + p + 1 || n < p + 1 || (n - 1).checked_rem(p) != Some(0) {
        return false;
    }
    let mut runs: Vec<(f64, usize)> = Vec::new();
    for &x in k {
        if !x.is_finite() {
            return false;
        }
        match runs.last_mut() {
            Some((y, m)) if *y == x => *m += 1,
            Some((y, _)) if *y > x => return false,
            _ => runs.push((x, 1)),
        }
    }
    let Some((&(_, first), rest)) = runs.split_first() else {
        return false;
    };
    let Some((&(_, last), interior)) = rest.split_last() else {
        return false;
    };
    first == p + 1 && last == p + 1 && interior.iter().all(|&(_, m)| m == p)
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
/// Its polls see a real cancellation ([`crate::kernel::CancelToken::cancel`]) and spend none of
/// a fuel budget ([`crate::kernel::CancelToken::with_fuel`]): it is a shortcut the caller may
/// decline to bisect, and a decline leaves the bisection the fuel it had.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
pub fn ball_patch_gap_bound(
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
        || degree > MAX_COMPOSED_DEGREE
        || cn.pw.len() != 4 * cn.n
        || !is_bezier_chain(&cn.u, cn.p, cn.n)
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
    // (polls that see a real cancellation only: a copy of the kernel whose token counts nothing)
    let quiet;
    let k = if k.cancel_token().is_some() {
        quiet = k.real_cancel_view();
        &quiet
    } else {
        k
    };
    let surface = surface.clone_for_evaluation()?;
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
    let domain = Extent2d::from_bounds(win_u[0], win_v[0], win_u[1], win_v[1]);
    let evaluated = Curve::from(curve.clone_exact());
    // (the nearest point of the curve's point at `t` from `guess`: only the witness' quality
    // depends on it)
    let drop_at = |t: f64, guess: Option<Point2>| -> Result<Option<Point2>> {
        let Some(point) =
            ignored(evaluated.evaluate(k, t, 0, true, false))?.and_then(|v| v.into_iter().next())
        else {
            return Ok(None);
        };
        let opts = DropPointOptions {
            guess_uv: guess,
            ..DropPointOptions::default()
        };
        let drop = ignored(surface.drop_point::<NoObject>(k, point, &domain, &opts))?;
        Ok(drop.filter(|x| x.success).map(|x| x.result_uv))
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
        k.check_cancelled(OP)?;
        roots += usize::from(meets(ends));
    }
    if roots > MAX_PIECES {
        return Ok(none);
    }
    // the segments meeting `range`, as pieces
    let mut stack: Vec<Piece> = Vec::new();
    for (j, ends) in starts.windows(2).enumerate() {
        k.check_cancelled(OP)?;
        let &[a, b] = ends else {
            return Ok(none);
        };
        if !meets(ends) {
            continue;
        }
        let mut points = Vec::new();
        for i in 0..=cn.p {
            let at = j * cn.p + i;
            let Some(s) = cn.pw.get(4 * at..4 * at + 4) else {
                return Ok(none);
            };
            let &[x, y, z, w] = s else {
                return Ok(none);
            };
            points.push([x, y, z, w].map(Ivl::from));
        }
        stack.push(Piece {
            points,
            range: [a, b],
            depth: 0,
        });
    }
    stack.reverse();
    let mut worst = 0.0_f64;
    let mut pieces = 0_usize;
    while let Some(piece) = stack.pop() {
        k.check_cancelled(OP)?;
        if pieces >= MAX_PIECES {
            return Ok((None, pieces));
        }
        pieces += 1;
        let [ta, tb] = piece.range;
        // the witness: the nearest points at the nodes, a polynomial through them
        let mut uvs: Vec<Point2> = Vec::new();
        let mut guess = None;
        let mut found = true;
        for &s in &nodes {
            let Some(uv) = drop_at(ta + s * (tb - ta), guess)? else {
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
                    // (clamped into the box: the witness is in the patch)
                    let cu: Vec<f64> = cu.iter().map(|&x| x.max(win_u[0]).min(win_u[1])).collect();
                    let cv: Vec<f64> = cv.iter().map(|&x| x.max(win_v[0]).min(win_v[1])).collect();
                    piece_bound(&patch, &piece.points, &cu, &cv)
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
                    return Ok((None, pieces));
                }
                let (left, right) = halve(&piece.points);
                let mid = 0.5 * (ta + tb);
                stack.push(Piece {
                    points: right,
                    range: [mid, tb],
                    depth: piece.depth + 1,
                });
                stack.push(Piece {
                    points: left,
                    range: [ta, mid],
                    depth: piece.depth + 1,
                });
            }
        }
    }
    let answer = (worst <= enough && worst <= over && worst.is_finite()).then_some(worst);
    Ok((answer, pieces))
}

#[cfg(test)]
mod tests;
