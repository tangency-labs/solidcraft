//! Whether an edge stays behind every tangent plane of a face, proved from the face's NURBS
//! form and the edge curve's control points in exact arithmetic.
//!
//! Upstream: none (not in SMLib or the fork; tangency-labs/solidcraft#26414).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`edge_behind_tangent_planes`], [`Behind`] | (none) |
//!
//! **What it is for.** A rounded offset by `d` moves a face use's points `a` to
//! `x = a + s |d| n(a)`, `n` the face use's unit normal and `s` the side (+1 outward), and caps
//! an edge with a tube whose every point is at distance `|d|` from a point `b` of the edge.
//! Where `s (b - a) . n(a) <= eta` for every `a` of the face and every `b` of the edge,
//!
//! `|x - b|^2 = |a - b|^2 - 2 |d| s (b - a) . n(a) + d^2 >= |a - b|^2 - 2 |d| eta + d^2`,
//!
//! so a point of the offset face on the tube (`|x - b| = |d|`) has `|a - b|^2 <= 2 |d| eta`:
//! the two meet only where the edge comes within `sqrt(2 |d| eta)` of the face. With that
//! under the body's tolerance, that is where the edge and the face are one point of the body,
//! a vertex they share, and nowhere else: no curve of intersection, however the rest of the
//! body lies. The caller names the `eta` it needs; this module proves it or does not.
//!
//! **The field.** The face's surface is its NURBS form (every analytic surface is one, as in
//! [`crate::query::tangent_edge`]), a Bézier patch `P(u, v)` of degrees `(p, q)` on each knot
//! cell, in homogeneous coordinates `(x w, y w, z w, w)`, and `Q` is a homogeneous control
//! point of the edge's curve, of weight `W_q`. With `H = P_xyz W_q - Q_xyz P_w`, which is
//! `(S - q) P_w W_q` for the points `S` and `q` they stand for, the determinant of the rows
//! `P`, `P_u`, `P_v`, `Q` is `F = H . (H_u x H_v) / W_q^2` (take `Q_xyz / W_q` times the last
//! column from the others, then the last row's one entry left), and `S_u x S_v = N / P_w^3`
//! with `N = P_w (A_u x A_v) - (P_w)_u (A x A_v) - (P_w)_v (A_u x A)`, `A = P_xyz`. As
//! `H . (H x H_v)` and `H . (H_u x H)` vanish, with the surface's unit normal `N / |N|`
//!
//! `(q - S) . n = -sigma F / (W_q |N|)`,
//!
//! `sigma` the face use's sense on the surface. `F` is a polynomial of degrees
//! `(3p - 1, 3q - 1)`. Its Bernstein coefficient `(K, L)` is `p q / (C(3p - 1, K) C(3q - 1, L))`
//! times the sum, over `i + k + m = K` and `j + l + n = L`, of
//! `C(p, i) C(p - 1, k) C(p, m) C(q, j) C(q, l) C(q - 1, n)` times the determinant of the
//! rows `c_ij`, `c_(k+1)l - c_kl`, `c_m(n+1) - c_mn`, `Q` (the product of Bernstein bases,
//! Farouki and Rajan 1988; `c` the patch's control points). A polynomial is at least its
//! least Bernstein coefficient, so where every coefficient of `s sigma F` is at least `-t`
//! and `|N| >= m > 0` on the patch, `s (q - S) . n <= t / (W_q m)` all over it.
//!
//! **Exact.** The control points are doubles, the weights of the sum are integers, and the
//! sum is taken in error-free expansions ([`crate::geom::expansion`]): each coefficient's
//! sign is its true sign, and `t` is the true size of the most negative one, rounded up
//! where it is read. So where the edge leaves the face tangentially at a vertex they share, where `F`
//! vanishes to second order, the coefficients there are zero or of the size of the data's
//! own rounding, not of an error bound's. `|N|` is not as sensitive: its part along the
//! normal at the patch's middle (any direction is sound) is bounded below from its Bernstein
//! coefficients with a running error bound ([`Bounded`]).
//!
//! **The edge.** `s (b - a) . n(a)` is affine in `b`, and with positive weights the edge's
//! curve lies in the convex hull of its control points, so the bound over the control points
//! holds for every `b`. The whole curve's control points are taken, a superset of the edge's
//! own piece of it. They are read as the curve's data gives them, a quotient and a product
//! off the stored ones: within `gamma_4` of each point's size, which the bound adds
//! (`|n| = 1`).
//!
//! **What is not proved.** A form whose Bézier patches are not its own control points (an
//! interior knot of less than full multiplicity: the patches would be computed, not read), a
//! net that only approximates its definition (a blend's), a 2D form, a weight not positive,
//! a UV box that leaves the form's knot range (a face across a closed surface's seam),
//! more than [`MAX_TERMS`] determinants a patch, and any patch with a coefficient negative by
//! more than the bound asked: no patch is cut smaller, which would round.
//!
//! Deviations: not upstream. No recursion. Nothing is sampled to decide and no tolerance of
//! its own is used: the answer is what the arithmetic proves against the bound asked, or
//! [`Behind::NotProved`].

use crate::blend::fillet_section::station::as_b_spline;
use crate::error::Result;
use crate::geom::expansion;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::math::{gamma, NOW, NOZ};
use crate::nurbs::srf_tool::p1::decompose_to_bez;
use crate::offset::construction::bernstein::{
    cross_bounded, mul3_bounded, sub3_bounded, Bernstein2, Binomials, Bounded, Bounded3,
};
use crate::query::tangent_edge::edge_nurbs;
use crate::surface::surface::Surface;
use crate::surface::surface_cache::p3::definition_bound;
use crate::topology::{Brep, EdgeId, FaceuseId};

const OP: &str = "query::tangent_side::edge_behind_tangent_planes";

/// The most determinants summed for one patch and one control point. A work budget, not a
/// tolerance.
pub const MAX_TERMS: usize = 4096;

/// The most patches of one face. A work budget, not a tolerance.
pub const MAX_PATCHES: usize = 64;

/// The answer of [`edge_behind_tangent_planes`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Behind {
    /// For every point `a` of the face's surface on the knot cells its UV box meets and
    /// every point `b` of the edge's curve, `s (b - a) . n(a) <= within`, and `within` is at
    /// most the bound asked: the edge is nowhere more than `within` in front of a tangent
    /// plane of the face.
    Proved {
        /// The proved bound, a length.
        within: f64,
    },
    /// Not proved (module docs).
    NotProved,
}

/// `x` raised past the rounding of the few operations that computed it from non-negative
/// terms, so that a bound computed in floating point is a bound.
fn up(x: f64) -> f64 {
    x * (1.0 + gamma(16)) + f64::MIN_POSITIVE
}

/// A homogeneous point `(x w, y w, z w, w)`.
type Point4 = [f64; 4];

/// An error-free expansion ([`crate::geom::expansion`]).
type Exact = Vec<f64>;

/// A Bézier patch: its degrees, its control points row by row (`c[i (q + 1) + j]`), and a
/// lower bound of `|N|` over it.
struct Patch {
    p: usize,
    q: usize,
    c: Vec<Point4>,
    floor: f64,
}

/// Whether edge `e` stays behind every tangent plane of the face of face use `fu`, to within
/// `want`, seen from the side a rounded offset moves that face use to: `outward`, along its
/// normal, or against it (module docs). The face is taken as its surface over the knot cells
/// its UV box meets, a superset of it, and the edge as its whole curve's control points, a
/// superset too.
///
/// # Errors
///
/// A cancellation; an unported routine; a dangling id. A face or an edge the proof cannot
/// read and a `want` that is not a finite non-negative number are [`Behind::NotProved`].
pub fn edge_behind_tangent_planes(
    k: &Kernel,
    b: &Brep,
    fu: FaceuseId,
    e: EdgeId,
    outward: bool,
    want: f64,
) -> Result<Behind> {
    if !(want.is_finite() && want >= 0.0) {
        return Ok(Behind::NotProved);
    }
    let faceuse = b.faceuse(fu)?;
    let sense = match faceuse.orientation {
        OrientType::Same => 1.0,
        OrientType::Opposite => -1.0,
        OrientType::Unknown => return Ok(Behind::NotProved),
    };
    let Some(f) = faceuse.face else {
        return Ok(Behind::NotProved);
    };
    let face = b.face(f)?;
    let Some(surf) = face.surface.as_ref() else {
        return Ok(Behind::NotProved);
    };
    let Some(curve) = edge_nurbs(b, e)? else {
        return Ok(Behind::NotProved);
    };
    let Some(patches) = patches_of(k, surf, &face.uv_domain)? else {
        return Ok(Behind::NotProved);
    };
    // `s sigma`: the sign `F` must have (module docs)
    let side = if outward { sense } else { -sense };
    let mut within = 0.0_f64;
    let mut i = 0_usize;
    let mut points = 0_usize;
    while let Some(&[x, y, z, w]) = curve.pw.get(i..).and_then(|rest| rest.first_chunk::<4>()) {
        i = i.saturating_add(4);
        points = points.saturating_add(1);
        if !(w.is_finite() && w > 0.0 && x.is_finite() && y.is_finite() && z.is_finite()) {
            return Ok(Behind::NotProved);
        }
        // the control point as read is within `gamma_4` of its size of the stored one
        let rounding = up(gamma(4) * (x.abs() + y.abs() + z.abs()) / w);
        for patch in &patches {
            k.check_cancelled(OP)?;
            let Some(bound) = patch_bound(patch, [x, y, z, w], side) else {
                return Ok(Behind::NotProved);
            };
            let bound = up(bound + rounding);
            if bound.is_nan() || bound > want {
                return Ok(Behind::NotProved);
            }
            within = within.max(bound);
        }
    }
    if points == 0 || i != curve.pw.len() {
        return Ok(Behind::NotProved);
    }
    Ok(Behind::Proved { within })
}

/// The Bézier patches of `surf`'s NURBS form on the knot cells `uv` meets, each with its
/// floor of `|N|`; `None` where the form is not one the proof reads (module docs).
fn patches_of(k: &Kernel, surf: &Surface, uv: &Extent2d) -> Result<Option<Vec<Patch>>> {
    if definition_bound(surf) != 0.0 {
        return Ok(None);
    }
    let form = match as_b_spline(k, surf) {
        Ok(Some(form)) => form,
        Err(err) if err.is_unported_or_cancelled() => return Err(err),
        Ok(None) | Err(_) => return Ok(None),
    };
    let Some(nurb) = form.gw_nurb() else {
        return Ok(None);
    };
    // an interior knot below full multiplicity is where the decomposition computes points
    let computed = |knots: &[f64], degree: usize| {
        let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
            return true;
        };
        let mut at = 0_usize;
        while let Some(&u) = knots.get(at) {
            let mut same = 1_usize;
            while knots.get(at.saturating_add(same)) == Some(&u) {
                same = same.saturating_add(1);
            }
            if u > first && u < last && same < degree {
                return true;
            }
            at = at.saturating_add(same);
        }
        false
    };
    if computed(nurb.u_knots(), nurb.p()) || computed(nurb.v_knots(), nurb.q()) {
        return Ok(None);
    }
    let cells = match decompose_to_bez(nurb) {
        Ok(cells) => cells,
        Err(err) if err.is_unported_or_cancelled() => return Err(err),
        Err(_) => return Ok(None),
    };
    let (lo, hi) = (uv.min(), uv.max());
    let boxed = lo.x < hi.x && lo.y < hi.y;
    if boxed {
        // a box that leaves the form's knot range (a face across a closed surface's seam)
        // names points no cell holds
        let ends = |knots: &[f64]| Some((*knots.first()?, *knots.last()?));
        let (Some((u0, u1)), Some((v0, v1))) = (ends(nurb.u_knots()), ends(nurb.v_knots())) else {
            return Ok(None);
        };
        if !(lo.x >= u0 && hi.x <= u1 && lo.y >= v0 && hi.y <= v1) {
            return Ok(None);
        }
    }
    let bi = Binomials::new();
    let mut out = Vec::new();
    for cell in cells.iter().flatten() {
        let (p, q) = cell.degrees();
        let (uk, vk) = (cell.u_knots(), cell.v_knots());
        let (Some(&u0), Some(&u1), Some(&v0), Some(&v1)) =
            (uk.first(), uk.last(), vk.first(), vk.last())
        else {
            return Ok(None);
        };
        if boxed && (hi.x <= u0 || lo.x >= u1 || hi.y <= v0 || lo.y >= v1) {
            continue;
        }
        let mut c: Vec<Point4> = Vec::new();
        for row in cell.rows() {
            for point in row {
                if point.z == NOZ {
                    return Ok(None);
                }
                let w = if point.w == NOW { 1.0 } else { point.w };
                let all = [point.x, point.y, point.z, w];
                if !(all.iter().all(|v| v.is_finite()) && w > 0.0) {
                    return Ok(None);
                }
                c.push(all);
            }
        }
        let columns = q.saturating_add(1);
        if p == 0 || q == 0 || c.len() != p.saturating_add(1).saturating_mul(columns) {
            return Ok(None);
        }
        let Some(floor) = normal_floor(p, q, &c, &bi) else {
            return Ok(None);
        };
        out.push(Patch { p, q, c, floor });
        if out.len() > MAX_PATCHES {
            return Ok(None);
        }
    }
    Ok((!out.is_empty()).then_some(out))
}

/// A lower bound `m > 0` of `|N|` over the patch (module docs), or `None` where none is had.
fn normal_floor(p: usize, q: usize, c: &[Point4], bi: &Binomials) -> Option<f64> {
    let coordinate = |at: usize| {
        let f = Bernstein2::new(
            p,
            q,
            c.iter()
                .map(|point| point.get(at).copied())
                .collect::<Option<_>>()?,
        )
        .ok()?;
        Some(Bounded::exact(f))
    };
    let a: Bounded3 = [coordinate(0)?, coordinate(1)?, coordinate(2)?];
    let w = coordinate(3)?;
    let [x, y, z] = &a;
    let au = [x.deriv_u(), y.deriv_u(), z.deriv_u()];
    let av = [x.deriv_v(), y.deriv_v(), z.deriv_v()];
    let n = sub3_bounded(
        &sub3_bounded(
            &mul3_bounded(&cross_bounded(&au, &av, bi).ok()?, &w, bi).ok()?,
            &mul3_bounded(&cross_bounded(&a, &av, bi).ok()?, &w.deriv_u(), bi).ok()?,
            bi,
        )
        .ok()?,
        &mul3_bounded(&cross_bounded(&au, &a, bi).ok()?, &w.deriv_v(), bi).ok()?,
        bi,
    )
    .ok()?;
    let [nx, ny, nz] = &n;
    let middle = [
        nx.f.eval(0.5, 0.5),
        ny.f.eval(0.5, 0.5),
        nz.f.eval(0.5, 0.5),
    ];
    let length = (middle[0] * middle[0] + middle[1] * middle[1] + middle[2] * middle[2]).sqrt();
    if !(length.is_finite() && length > 0.0) {
        return None;
    }
    let unit = middle.map(|v| v / length);
    let along = nx
        .scale(unit[0])
        .add(&ny.scale(unit[1]), bi)
        .ok()?
        .add(&nz.scale(unit[2]), bi)
        .ok()?;
    // `N . c <= |N| |c|`, and `|c|` as rounded is at most `1 + gamma_8`
    let floor = (along.f.min_coefficient() - along.err) / (1.0 + gamma(8));
    (along.is_finite() && floor > 0.0).then_some(floor)
}

/// Pascal's triangle to row `n`, exact (`None` past what a `u64` holds).
fn pascal(n: usize) -> Option<Vec<Vec<u64>>> {
    let mut rows: Vec<Vec<u64>> = vec![vec![1]];
    for _ in 0..n {
        let last = rows.last()?;
        let mut next = vec![1_u64];
        for at in 1..last.len() {
            next.push(last.get(at.checked_sub(1)?)?.checked_add(*last.get(at)?)?);
        }
        next.push(1);
        rows.push(next);
    }
    Some(rows)
}

/// An integer as a double, where it is one exactly.
fn exact_f64(x: u64) -> Option<f64> {
    #[allow(clippy::cast_precision_loss)]
    (x < (1_u64 << 53)).then_some(x as f64)
}

/// The column pairs of the first minor, each with the pair left and the sign of the
/// product of the two minors in the determinant's expansion along its first and last rows.
const MINORS: [([usize; 2], [usize; 2], f64); 6] = [
    ([0, 1], [2, 3], 1.0),
    ([0, 2], [1, 3], -1.0),
    ([0, 3], [1, 2], 1.0),
    ([1, 2], [0, 3], 1.0),
    ([1, 3], [0, 2], -1.0),
    ([2, 3], [0, 1], 1.0),
];

/// `c' - c`, each coordinate exact.
fn difference(to: &Point4, from: &Point4) -> [Exact; 4] {
    [0, 1, 2, 3].map(|at| {
        let (t, f) = (
            to.get(at).copied().unwrap_or(f64::NAN),
            from.get(at).copied().unwrap_or(f64::NAN),
        );
        expansion::sub(&[t], &[f])
    })
}

/// The six minors of the rows `b`, `c` on the column pairs left by [`MINORS`], exact.
fn middle_minors(b: &[Exact; 4], c: &[Exact; 4]) -> Option<[Exact; 6]> {
    let mut out: [Exact; 6] = Default::default();
    for (slot, (_, [t, u], _)) in out.iter_mut().zip(MINORS) {
        let negated: Exact = c.get(t)?.iter().map(|v| -v).collect();
        expansion::add_mul_into(slot, b.get(t)?, c.get(u)?)?;
        expansion::add_mul_into(slot, b.get(u)?, &negated)?;
    }
    Some(out)
}

/// The bound of `s (q - a) . n(a)` over one patch for the homogeneous point `point`, where
/// the arithmetic gives one (module docs).
fn patch_bound(patch: &Patch, point: Point4, side: f64) -> Option<f64> {
    let (p, q) = (patch.p, patch.q);
    let columns = q.checked_add(1)?;
    let (pu, pv) = (
        p.checked_mul(3)?.checked_sub(1)?,
        q.checked_mul(3)?.checked_sub(1)?,
    );
    let terms = p
        .checked_add(1)?
        .checked_mul(columns)?
        .checked_mul(p.checked_mul(columns)?)?
        .checked_mul(p.checked_add(1)?.checked_mul(q)?)?;
    if terms > MAX_TERMS {
        return None;
    }
    let rows = pascal(pu.max(pv))?;
    let choose = |n: usize, r: usize| rows.get(n)?.get(r).copied();
    let at = |i: usize, j: usize| patch.c.get(i.checked_mul(columns)?.checked_add(j)?);
    let width = pv.checked_add(1)?;
    let mut sums: Vec<Exact> = vec![Vec::new(); pu.checked_add(1)?.checked_mul(width)?];
    for k in 0..p {
        for l in 0..=q {
            let b = difference(at(k.checked_add(1)?, l)?, at(k, l)?);
            for m in 0..=p {
                for n in 0..q {
                    let c = difference(at(m, n.checked_add(1)?)?, at(m, n)?);
                    let minors = middle_minors(&b, &c)?;
                    let weight_kmln = choose(p.checked_sub(1)?, k)?
                        .checked_mul(choose(p, m)?)?
                        .checked_mul(choose(q, l)?)?
                        .checked_mul(choose(q.checked_sub(1)?, n)?)?;
                    for i in 0..=p {
                        for j in 0..=q {
                            let a = at(i, j)?;
                            let weight = exact_f64(
                                weight_kmln
                                    .checked_mul(choose(p, i)?)?
                                    .checked_mul(choose(q, j)?)?,
                            )?;
                            let slot = sums.get_mut(
                                i.checked_add(k)?
                                    .checked_add(m)?
                                    .checked_mul(width)?
                                    .checked_add(j.checked_add(l)?.checked_add(n)?)?,
                            )?;
                            for (([r, s], _, sign), minor) in MINORS.iter().zip(&minors) {
                                // a_r Q_s - a_s Q_r, times the weight and the sign
                                let first = expansion::sub(
                                    &expansion::product(*a.get(*r)?, *point.get(*s)?)?,
                                    &expansion::product(*a.get(*s)?, *point.get(*r)?)?,
                                );
                                let first = expansion::scale(&first, sign * weight)?;
                                expansion::add_mul_into(slot, &first, minor)?;
                            }
                        }
                    }
                }
            }
        }
    }
    // the most negative coefficient of `s sigma F`, its size rounded up
    let mut deficit = 0.0_f64;
    for (index, sum) in sums.iter().enumerate() {
        if side * f64::from(expansion::sign(sum)) < 0.0 {
            let (big_k, big_l) = (index.checked_div(width)?, index.checked_rem(width)?);
            let over = exact_f64(choose(pu, big_k)?)? * exact_f64(choose(pv, big_l)?)?;
            #[allow(clippy::cast_precision_loss)]
            let scale = (p as f64) * (q as f64) / over;
            // the rounded sum is within `gamma_r` of its components' sizes summed, at most
            // four times its own size (components that do not overlap)
            let read = expansion::to_f64(sum).abs() * (1.0 + 8.0 * gamma(sum.len()));
            let size = up(read * scale);
            if !size.is_finite() {
                return None;
            }
            deficit = deficit.max(size);
        }
    }
    let w = *point.get(3)?;
    let bound = up(deficit / (w * patch.floor));
    bound.is_finite().then_some(bound)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vector2d::Point2;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::CPoint;
    use crate::nurbs::srf_basic::Surface as Nurb;
    use std::f64::consts::FRAC_1_SQRT_2;

    fn surface(net: Vec<Vec<CPoint>>, p: usize, q: usize, u: Vec<f64>, v: Vec<f64>) -> Surface {
        Surface::from(BSplineSurface::from_nurb(
            Nurb::new(net, p, q, u, v).unwrap(),
            true,
        ))
    }

    fn whole(u1: f64, v1: f64) -> Extent2d {
        Extent2d::from_points(Point2::new(0.0, 0.0), Point2::new(u1, v1))
    }

    /// The unit square of the plane `z = 0`, its natural normal `+z`.
    fn square() -> Surface {
        let at = |x: f64, y: f64| CPoint::new(x, y, 0.0, 1.0);
        surface(
            vec![
                vec![at(0.0, 0.0), at(0.0, 1.0)],
                vec![at(1.0, 0.0), at(1.0, 1.0)],
            ],
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
    }

    /// The wall over the quarter of the ellipse `x^2 / 100 + y^2 / 4 = 1` from `(10, 0)` to
    /// `(0, 2)`, `z` from 0 to 10: an exact rational quadratic, its natural normal outward.
    fn quarter_wall() -> Surface {
        let w = FRAC_1_SQRT_2;
        let row = |x: f64, y: f64, w: f64| {
            vec![
                CPoint::new(x * w, y * w, 0.0, w),
                CPoint::new(x * w, y * w, 10.0 * w, w),
            ]
        };
        surface(
            vec![row(10.0, 0.0, 1.0), row(10.0, 2.0, w), row(0.0, 2.0, 1.0)],
            2,
            1,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
    }

    fn bound(surf: &Surface, uv: &Extent2d, point: Point4, side: f64) -> f64 {
        let k = Kernel::default();
        let patches = patches_of(&k, surf, uv).unwrap().unwrap();
        patches
            .iter()
            .map(|patch| patch_bound(patch, point, side).unwrap())
            .fold(0.0, f64::max)
    }

    #[test]
    fn a_point_under_a_plane_is_behind_it_and_one_over_it_is_in_front_by_its_height() {
        let (plane, uv) = (square(), whole(1.0, 1.0));
        // (q - a) . n = -1 all over: behind, exactly
        assert_eq!(bound(&plane, &uv, [0.3, 0.4, -1.0, 1.0], 1.0), up(0.0));
        // (q - a) . n = 1 all over: in front by 1, to the rounding of one quotient
        let over = bound(&plane, &uv, [0.3, 0.4, 1.0, 1.0], 1.0);
        assert!((1.0..=1.0 + 1e-12).contains(&over), "{over}");
        // the same point in other homogeneous coordinates
        let doubled = bound(&plane, &uv, [0.6, 0.8, 2.0, 2.0], 1.0);
        assert!((1.0..=1.0 + 1e-12).contains(&doubled), "{doubled}");
        // seen from the other side the two change places
        assert_eq!(bound(&plane, &uv, [0.3, 0.4, 1.0, 1.0], -1.0), up(0.0));
        let under = bound(&plane, &uv, [0.3, 0.4, -1.0, 1.0], -1.0);
        assert!((1.0..=1.0 + 1e-12).contains(&under), "{under}");
        // a point of the plane is on every tangent plane: zero exactly
        assert_eq!(bound(&plane, &uv, [5.0, -7.0, 0.0, 1.0], 1.0), up(0.0));
    }

    #[test]
    fn the_next_quarter_of_an_ellipse_is_behind_every_tangent_plane_of_this_one() {
        let (wall, uv) = (quarter_wall(), whole(1.0, 1.0));
        let w = FRAC_1_SQRT_2;
        // the control points of the quarter from (0, 2) to (-10, 0), at the top: the first is
        // the wall's own corner, the second lies on the wall's tangent plane there
        // (y = 2), the third inside the ellipse's tangent lines; the data's own rounding
        // (10 w as a double) is all that can be in front
        for point in [
            [0.0, 2.0, 10.0, 1.0],
            [-10.0 * w, 2.0 * w, 10.0 * w, w],
            [-10.0, 0.0, 10.0, 1.0],
        ] {
            let b = bound(&wall, &uv, point, 1.0);
            assert!(b <= 1e-14, "{point:?}: {b}");
        }
        // the quarter before it, from (0, -2) to (10, 0), likewise: its middle control point
        // (10, -2) lies on the tangent plane x = 10
        for point in [[10.0 * w, -2.0 * w, 0.0, w], [0.0, -2.0, 0.0, 1.0]] {
            let b = bound(&wall, &uv, point, 1.0);
            assert!(b <= 1e-14, "{point:?}: {b}");
        }
        // (20, 0) is 10 in front of the tangent plane x = 10: the bound is no less
        let front = bound(&wall, &uv, [20.0, 0.0, 5.0, 1.0], 1.0);
        assert!(front >= 10.0, "{front}");
        // and from inside (an inward offset) the next quarter is in front: (-10, 0) is 20
        // from the tangent plane x = 10
        let inside = bound(&wall, &uv, [-10.0, 0.0, 10.0, 1.0], -1.0);
        assert!(inside >= 20.0, "{inside}");
    }

    #[test]
    fn a_form_whose_patches_would_be_computed_is_not_read() {
        // a C1 knot at 1/2 in a quadratic: the Bezier patches are not the control points
        let at = |x: f64, y: f64| vec![CPoint::new(x, y, 0.0, 1.0), CPoint::new(x, y, 1.0, 1.0)];
        let spline = surface(
            vec![at(0.0, 0.0), at(1.0, 0.0), at(2.0, 1.0), at(3.0, 3.0)],
            2,
            1,
            vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        );
        let k = Kernel::default();
        assert!(patches_of(&k, &spline, &whole(1.0, 1.0)).unwrap().is_none());
        // a box past the form's knots names points no patch holds
        assert!(patches_of(&k, &quarter_wall(), &whole(1.0, 10.0))
            .unwrap()
            .is_none());
        // the quarter wall is read as its one patch
        let patches = patches_of(&k, &quarter_wall(), &whole(1.0, 1.0))
            .unwrap()
            .unwrap();
        assert_eq!(patches.len(), 1);
    }

    #[test]
    fn the_determinant_s_expansion_along_two_rows_is_the_determinant() {
        // rows e1, e2, e3, e4 in turn through every column order: the six minors' signs
        let unit = |at: usize| {
            let mut row = [0.0; 4];
            row[at] = 1.0;
            row
        };
        let det = |rows: [usize; 4]| {
            let [a, b, c, q] = rows.map(unit);
            let zero = [0.0; 4];
            let minors = middle_minors(&difference(&b, &zero), &difference(&c, &zero)).unwrap();
            let mut sum: Exact = Vec::new();
            for (([r, s], _, sign), minor) in MINORS.iter().zip(&minors) {
                let first = expansion::sub(
                    &expansion::product(a[*r], q[*s]).unwrap(),
                    &expansion::product(a[*s], q[*r]).unwrap(),
                );
                let first = expansion::scale(&first, *sign).unwrap();
                expansion::add_mul_into(&mut sum, &first, minor).unwrap();
            }
            expansion::sign(&sum)
        };
        assert_eq!(det([0, 1, 2, 3]), 1);
        assert_eq!(det([1, 0, 2, 3]), -1);
        assert_eq!(det([3, 1, 2, 0]), -1);
        assert_eq!(det([1, 2, 3, 0]), -1);
        assert_eq!(det([2, 3, 0, 1]), 1);
        assert_eq!(det([3, 2, 1, 0]), 1);
        assert_eq!(det([0, 2, 1, 3]), -1);
        assert_eq!(det([0, 0, 2, 3]), 0);
    }
}
