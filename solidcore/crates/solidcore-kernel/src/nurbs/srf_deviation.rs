//! A certified bound of how far apart two B-spline surfaces are at the same parameters.
//!
//! Upstream: none (not upstream; solidcore-native).
//!
//! | Rust                   | Upstream |
//! |------------------------|----------|
//! | [`certified_distance`] | none     |
//! | [`certified_distance_in`] | none  |
//! | [`patch_points`]       | none     |
//! | [`certified_rational_distance`] | none |
//! | [`certified_rational_distance_in`] | none |
//! | [`RATIONAL_DEPTH`]     | none     |
//! | [`RATIONAL_SPLITS`]    | none     |
//!
//! The surface form of [`crate::nurbs::crv_deviation::certified_distance`]. Both surfaces are
//! moved into their own frame (minus the first's corner control point), cut into Bézier
//! patches over the union of their breakpoints in u and in v ([`insert_knots`],
//! [`decompose_to_bez`]) and each patch raised to the higher degrees ([`elevate_degree`], on a
//! patch with no interior knot only the Bézier elevation). On a common patch the difference of
//! two patches of one degree is the patch of the differences of their control points, which
//! lies in their convex hull (Farouki and Rajan 1987; Piegl and Tiller, *The NURBS Book*, 2nd
//! ed., §5.6): at no parameter of the patch are the surfaces farther apart than the largest
//! difference.
//!
//! Rounding (docs/definitions-and-certificates.md §4.4), as for curves: each knot insertion
//! forms each new control point as one convex combination (`γ_12 M` per coordinate, `M` the
//! nets' largest coordinate in their frame), a point carrying at most the insertions of both
//! directions, `I` in all: `γ_(12 (I + 1))` of twice `M`; the elevations `γ_(8 (q_u + q_v))`
//! of `M`; the move into the frame `γ_2` of `M`; each difference's length a scaled norm
//! rounded up by `γ_8`; a coordinate error `e` moves a point by at most `2 e`.
//!
//! The patches are made all at once, so their size is known from the knots before any is made
//! ([`patch_points`]): a caller that takes surfaces it did not make bounds it first. Under a
//! kernel ([`certified_distance_in`]) the work polls the kernel's cancel token before each stage
//! of cutting a surface into patches and at each row of patches.
//!
//! [`certified_rational_distance`] bounds a rational surface `S = A / W` (`A` its homogeneous
//! points, `W` its weights, all positive) against a non-rational one `P`, such as its refit. Both
//! are moved into `S`'s frame (minus `c`, `S`'s first Euclidean control point: `A' = A - c W`,
//! `Q = P - c`) and cut into Bézier patches over the union of their breakpoints as above, `S` on
//! its homogeneous points (the weight a fourth coordinate). On a common patch
//! `S - P = (A' - W Q) / W = N / W_e`, `N = A' - W Q` of degrees `(p_S + p_P, q_S + q_P)` and
//! `W_e` the weights raised to them (products and raising on the Bernstein algebra,
//! [`Bounded`]). Where every coefficient of `W_e` is positive, `N / W_e` is a convex combination
//! of the Euclidean points `N_ij / W_ij` (coefficients `B_ij W_ij / Σ B W`; The NURBS Book, 2nd
//! ed., §4.2), so the surfaces are nowhere on the patch farther apart than the longest of them.
//! Writing `P` with `S`'s own weights is what makes this tight: the weights of the two sides are
//! the same polynomial, so no term in their difference appears (as it would for
//! [`crate::nurbs::crv_deviation::certified_rational_distance_by_span`]'s two rational curves,
//! whose weights here would differ by order one). The hull of a patch converges on the surfaces'
//! distance as the patch shrinks (Farouki and Rajan 1987): a patch whose bound is above the
//! caller's `want` is quartered (de Casteljau, [`Bounded::quarter`]), at most
//! [`RATIONAL_DEPTH`] times and [`RATIONAL_SPLITS`] times a call, and the bound is the largest
//! of the pieces' (never more than the whole patch's). Each piece is a bound of its own; the
//! caps keep the work bounded, not the bound sound.
//!
//! Its rounding: each moved homogeneous coordinate `x - c_x w` is one fused multiply-add and
//! each moved coordinate of `P` one subtraction, each rounded once: `γ_1` of the moved net's
//! largest coordinate, its size in its own frame (not where it is), carried unchanged through
//! the cutting's convex combinations, and the least normal number (`f64::MIN_POSITIVE`) for the
//! absolute error of rounding in the subnormal range; the cutting
//! adds its `γ_(12 (I + 1))` of twice each net's size (the moved net's largest coordinate or
//! weight); the products, raising, differences and quarters carry their errors as [`Bounded`]
//! counts them (`product_rounding`, docs/definitions-and-certificates.md §4.4). A point's
//! length is [`norm_up`], each coordinate's error `e_N` moving it by at most `2 e_N`, and a weight
//! is taken at its least, `W_ij - e_W`, which must be positive (or the piece is quartered, and a
//! piece that cannot be is refused): `(|N_ij| + 2 e_N) / (W_ij - e_W)`, the sum, subtraction
//! and quotient rounded up by `γ_4`.
//!
//! Deviations: none (no upstream counterpart). Non-rational 3D surfaces only (but the first of
//! [`certified_rational_distance`], rational with positive weights), of degrees 1 to
//! [`MAX_DEGREE`], their knot vectors clamped on one domain.

use crate::error::query::QueryFailure;
use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::nurbs::crv_deviation::norm_up;
use crate::nurbs::knots::MAX_DEGREE;
use crate::nurbs::math::{gamma, CPoint, NOW, NOZ};
use crate::nurbs::srf_basic::{Direction, Surface};
use crate::nurbs::srf_tool::p1::{decompose_to_bez, insert_knots};
use crate::nurbs::srf_tool::p2::elevate_degree;
use crate::offset::construction::bernstein::{Bernstein2, Binomials, Bounded};

const OP: &str = "nurbs::srf_deviation::certified_distance";
const OP_RATIONAL: &str = "nurbs::srf_deviation::certified_rational_distance";

/// The most times [`certified_rational_distance`] quarters a patch: each piece a sixteenth of
/// the patch's width each way at the deepest.
pub const RATIONAL_DEPTH: usize = 4;

/// The most quarterings one [`certified_rational_distance`] call makes, its patches together:
/// past it, every piece is bounded as it is.
pub const RATIONAL_SPLITS: usize = 4096;

/// A bound `d` with `|a(u, v) - b(u, v)| <= d` at every parameter of the surfaces' common
/// domain, every rounding of computing it included: the largest distance between the control
/// points of their Bézier patches raised to one pair of degrees over common patches (module
/// docs). A surface and itself, with knots inserted or degrees raised, are within rounding.
///
/// # Errors
///
/// `InvalidInput` for a rational or 2D surface, a number not finite, a degree outside
/// `1..=MAX_DEGREE` or knots that do not fit the net, knots not clamped, or two surfaces on
/// different domains; [`QueryFailure::BoundOverflows`] when the bound overflows the floating
/// range; those of the refinement, the extraction and the elevation.
pub fn certified_distance(a: &Surface, b: &Surface) -> Result<f64> {
    distance(a, b, &|| Ok(()))
}

/// [`certified_distance`] under `k`: the same bound, the work polling `k`'s cancel token at each
/// row of patches.
///
/// # Errors
/// As [`certified_distance`]; `Cancelled` when `k` is cancelled.
pub fn certified_distance_in(k: &Kernel, a: &Surface, b: &Surface) -> Result<f64> {
    distance(a, b, &|| k.check_cancelled(OP))
}

/// The control points of the Bézier patches [`certified_distance`] cuts one surface into, for
/// two surfaces whose knot vectors are `u` and `v` (each the pair's, on one domain) at the
/// higher of their degrees `(q_u, q_v)`: the patches over the union of the pair's breakpoints,
/// `(q_u + 1) (q_v + 1)` points each. Both surfaces are cut, so the bound holds twice that, and
/// as many again while raising. `None` past `usize`.
#[must_use]
pub fn patch_points(u: [&[f64]; 2], v: [&[f64]; 2], (qu, qv): (usize, usize)) -> Option<usize> {
    let patches = |[a, b]: [&[f64]; 2]| -> Option<usize> {
        let (&lo, &hi) = (a.first()?, a.last()?);
        let mut inner: Vec<f64> = a
            .iter()
            .chain(b)
            .copied()
            .filter(|&x| x > lo && x < hi)
            .collect();
        cad_geom::sort::f64_total(&mut inner);
        inner.dedup();
        inner.len().checked_add(1)
    };
    patches(u)?
        .checked_mul(qu.checked_add(1)?)?
        .checked_mul(patches(v)?)?
        .checked_mul(qv.checked_add(1)?)
}

/// [`certified_distance`], `poll` run at each row of patches.
fn distance(a: &Surface, b: &Surface, poll: &dyn Fn() -> Result<()>) -> Result<f64> {
    check(a)?;
    check(b)?;
    let ends = |k: &[f64]| (k.first().copied(), k.last().copied());
    if ends(a.u_knots()) != ends(b.u_knots()) || ends(a.v_knots()) != ends(b.v_knots()) {
        return Err(SolidError::invalid_input(
            OP,
            "the surfaces are not on one domain",
        ));
    }
    // In the surfaces' own frame, so the rounding counted follows their size.
    let c0 = a.cpt(0, 0)?;
    let local = |s: &Surface| -> Result<Surface> {
        let net = s
            .rows()
            .map(|row| {
                row.iter()
                    .map(|p| CPoint::new(p.x - c0.x, p.y - c0.y, p.z - c0.z, NOW))
                    .collect()
            })
            .collect();
        Surface::new(
            net,
            s.p(),
            s.q(),
            s.u_knots().to_vec(),
            s.v_knots().to_vec(),
        )
    };
    let (a_local, b_local) = (local(a)?, local(b)?);
    let (a, b) = (&a_local, &b_local);
    let degrees = (a.p().max(b.p()), a.q().max(b.q()));
    let size = largest_coordinate(a).max(largest_coordinate(b));
    let moved = gamma(2) * size;
    let (pa, ea) = patches(a, b, degrees, size, poll)?;
    let (pb, eb) = patches(b, a, degrees, size, poll)?;
    let mismatch = || {
        SolidError::query(
            OP,
            QueryFailure::Defect {
                why: "both surfaces are cut into Bézier patches at the union of their knots and raised to the same degrees, so their patches pair up span by span with nets of one size",
            },
        )
    };
    if pa.len() != pb.len() {
        return Err(mismatch());
    }
    let mut largest = 0.0_f64;
    for (ra, rb) in pa.iter().zip(&pb) {
        poll()?;
        if ra.len() != rb.len() {
            return Err(mismatch());
        }
        for (x, y) in ra.iter().zip(rb) {
            if ends(x.u_knots()) != ends(y.u_knots())
                || ends(x.v_knots()) != ends(y.v_knots())
                || x.degrees() != y.degrees()
            {
                return Err(mismatch());
            }
            for (row_x, row_y) in x.rows().zip(y.rows()) {
                if row_x.len() != row_y.len() {
                    return Err(mismatch());
                }
                for (p, r) in row_x.iter().zip(row_y) {
                    let d = norm_up(p.x - r.x, p.y - r.y, p.z - r.z)
                        .ok_or_else(|| SolidError::query(OP, QueryFailure::BoundOverflows))?;
                    largest = largest.max(d);
                }
            }
        }
    }
    let bound = (largest + 2.0 * (ea + eb + 2.0 * moved)) * (1.0 + gamma(2));
    if !bound.is_finite() {
        return Err(SolidError::query(OP, QueryFailure::BoundOverflows));
    }
    Ok(bound)
}

/// A bound `d` with `|r(u, v) - p(u, v)| <= d` at every parameter of the surfaces' common domain,
/// `r` rational and `p` not, every rounding of computing it included: the longest Euclidean point
/// `N_ij / W_ij` of `(r - p)` written over `r`'s weights on each common Bézier patch (module
/// docs). A patch whose bound is above `want` is quartered, at most [`RATIONAL_DEPTH`] times and
/// [`RATIONAL_SPLITS`] times a call: `want` is the bound a caller needs (its tolerance), and the
/// bound returned is the one reached; `f64::INFINITY` quarters nothing.
///
/// # Errors
///
/// `InvalidInput` for an `r` that is not rational, has a weight that is not positive or not
/// finite, or is 2D, a `p` that is rational or 2D, a number not finite, a degree outside
/// `1..=MAX_DEGREE` or knots that do not fit the net, knots not clamped, two surfaces on
/// different domains, or a `want` negative or not a number; [`QueryFailure::BoundOverflows`]
/// when the bound overflows the floating range or a piece's weights cannot be proved positive
/// past its rounding; those of the refinement and the extraction.
pub fn certified_rational_distance(r: &Surface, p: &Surface, want: f64) -> Result<f64> {
    rational_distance(r, p, want, &|| Ok(()))
}

/// [`certified_rational_distance`] under `k`: the same bound, the work polling `k`'s cancel
/// token before each stage of cutting a surface into patches, at each patch and before each
/// quartering.
///
/// # Errors
/// As [`certified_rational_distance`]; `Cancelled` when `k` is cancelled.
pub fn certified_rational_distance_in(
    k: &Kernel,
    r: &Surface,
    p: &Surface,
    want: f64,
) -> Result<f64> {
    rational_distance(r, p, want, &|| k.check_cancelled(OP_RATIONAL))
}

/// [`certified_rational_distance`], `poll` run before each stage of the cutting, at each patch
/// and before each quartering.
fn rational_distance(
    r: &Surface,
    p: &Surface,
    want: f64,
    poll: &dyn Fn() -> Result<()>,
) -> Result<f64> {
    const OP: &str = OP_RATIONAL;
    if want.is_nan() || want < 0.0 {
        return Err(SolidError::invalid_input(
            OP,
            "a want negative or not a number",
        ));
    }
    check_as(r, OP, true)?;
    check_as(p, OP, false)?;
    let ends = |k: &[f64]| (k.first().copied(), k.last().copied());
    if ends(r.u_knots()) != ends(p.u_knots()) || ends(r.v_knots()) != ends(p.v_knots()) {
        return Err(SolidError::invalid_input(
            OP,
            "the surfaces are not on one domain",
        ));
    }
    let overflow = || SolidError::query(OP, QueryFailure::BoundOverflows);
    // `r`'s first Euclidean point: any point serves, so its own rounding counts nothing
    let c0 = r.cpt(0, 0)?;
    let c = [c0.x / c0.w, c0.y / c0.w, c0.z / c0.w];
    if !c.iter().all(|x| x.is_finite()) {
        return Err(overflow());
    }
    let [cx, cy, cz] = c;
    // `A - c W` with `r`'s weights, each coordinate `x - c_x w` one fused multiply-add: rounded
    // once, so within `γ_1` of itself, the moved size, wherever the surfaces are
    let moved_r: Vec<Vec<CPoint>> = r
        .rows()
        .map(|row| {
            row.iter()
                .map(|q| {
                    CPoint::new(
                        (-cx).mul_add(q.w, q.x),
                        (-cy).mul_add(q.w, q.y),
                        (-cz).mul_add(q.w, q.z),
                        q.w,
                    )
                })
                .collect()
        })
        .collect();
    // `P - c`, each coordinate one subtraction: within `γ_1` of itself
    let moved_p: Vec<Vec<CPoint>> = p
        .rows()
        .map(|row| {
            row.iter()
                .map(|q| CPoint::new(q.x - cx, q.y - cy, q.z - cz, NOW))
                .collect()
        })
        .collect();
    let rm = Surface::new(
        moved_r,
        r.p(),
        r.q(),
        r.u_knots().to_vec(),
        r.v_knots().to_vec(),
    )?;
    let pm = Surface::new(
        moved_p,
        p.p(),
        p.q(),
        p.u_knots().to_vec(),
        p.v_knots().to_vec(),
    )?;
    let reach = largest_coordinate(&rm);
    let span = largest_coordinate(&pm);
    if !(reach.is_finite() && span.is_finite()) {
        return Err(overflow());
    }
    let largest_weight = rm.rows().flatten().fold(0.0_f64, |m, q| m.max(q.w));
    let r_size = reach.max(largest_weight);
    let (r_patches, r_cut) = cut(&rm, [p.u_knots(), p.v_knots()], rm.degrees(), r_size, poll)?;
    let (p_patches, p_cut) = cut(&pm, [r.u_knots(), r.v_knots()], pm.degrees(), span, poll)?;
    // each rounding also errs by up to half the least subnormal absolutely, which the relative
    // terms miss for a net in the subnormal range: far fewer than 2^52 roundings reach a
    // coordinate, so the least normal number covers them all
    let e_a = gamma(1) * reach + r_cut + f64::MIN_POSITIVE;
    let e_w = r_cut + f64::MIN_POSITIVE;
    let e_q = gamma(1) * span + p_cut + f64::MIN_POSITIVE;
    let mismatch = || {
        SolidError::query(
            OP,
            QueryFailure::Defect {
                why: "both surfaces are cut into Bézier patches at the union of their knots, so their patches pair up span by span",
            },
        )
    };
    if r_patches.len() != p_patches.len() {
        return Err(mismatch());
    }
    let bi = Binomials::new();
    let (pu, pv) = p.degrees();
    let ones = Bernstein2::new(pu, pv, vec![1.0; (pu + 1) * (pv + 1)])?;
    let mut splits = RATIONAL_SPLITS;
    let mut largest = 0.0_f64;
    for (ra, pa) in r_patches.iter().zip(&p_patches) {
        if ra.len() != pa.len() {
            return Err(mismatch());
        }
        for (x, y) in ra.iter().zip(pa) {
            poll()?;
            if ends(x.u_knots()) != ends(y.u_knots()) || ends(x.v_knots()) != ends(y.v_knots()) {
                return Err(mismatch());
            }
            let coords = |s: &Surface, at: fn(&CPoint) -> f64| -> Result<Bernstein2> {
                let (du, dv) = s.degrees();
                Bernstein2::new(du, dv, s.rows().flatten().map(at).collect())
            };
            let w = Bounded {
                f: coords(x, |q| q.w)?,
                err: e_w,
            };
            let a_part = |at: fn(&CPoint) -> f64| -> Result<Bounded> {
                Ok(Bounded {
                    f: coords(x, at)?,
                    err: e_a,
                })
            };
            let q_part = |at: fn(&CPoint) -> f64| -> Result<Bounded> {
                Ok(Bounded {
                    f: coords(y, at)?,
                    err: e_q,
                })
            };
            let n = [
                a_part(|q| q.x)?.sub(&q_part(|q| q.x)?.mul(&w, &bi)?, &bi)?,
                a_part(|q| q.y)?.sub(&q_part(|q| q.y)?.mul(&w, &bi)?, &bi)?,
                a_part(|q| q.z)?.sub(&q_part(|q| q.z)?.mul(&w, &bi)?, &bi)?,
            ];
            let we = w.mul(&Bounded::exact(ones.clone()), &bi)?;
            largest = largest.max(piece_bound(&n, &we, want, 0, &mut splits, poll)?);
        }
    }
    if !largest.is_finite() {
        return Err(overflow());
    }
    Ok(largest)
}

/// The bound of one piece of a common patch ([`certified_rational_distance`]): the longest
/// Euclidean point of `n` over `w` (one degree), its rounding counted, or, where that is above
/// `want` (or the weights are not proved positive) and the caps allow, the smaller of it and the
/// largest of its quarters' bounds, each found the same way; `poll` run before each quartering.
/// Where the piece has a bound of its own and a quarter has none (its weights not proved positive
/// past the quartering's rounding, or a bound past the floating range), the piece's own stands: a
/// quartering never loses a bound the piece had. A cancel is passed on.
fn piece_bound(
    n: &[Bounded; 3],
    w: &Bounded,
    want: f64,
    depth: usize,
    splits: &mut usize,
    poll: &dyn Fn() -> Result<()>,
) -> Result<f64> {
    let here = hull_bound(n, w)?;
    let may_split = depth < RATIONAL_DEPTH && *splits > 0;
    match here {
        Some(b) if b <= want || !may_split => return Ok(b),
        None if !may_split => {
            return Err(SolidError::query(OP_RATIONAL, QueryFailure::BoundOverflows));
        }
        _ => {}
    }
    poll()?;
    *splits = splits.saturating_sub(1);
    let mut worst = 0.0_f64;
    for (upper_u, upper_v) in [(false, false), (false, true), (true, false), (true, true)] {
        let [x, y, z] = n;
        let quarter = [
            x.quarter(upper_u, upper_v),
            y.quarter(upper_u, upper_v),
            z.quarter(upper_u, upper_v),
        ];
        let wq = w.quarter(upper_u, upper_v);
        match piece_bound(&quarter, &wq, want, depth + 1, splits, poll) {
            Ok(b) => worst = worst.max(b),
            Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => {
                return Err(e);
            }
            Err(e) => return here.ok_or(e),
        }
    }
    // the whole and its quarters each bound the piece: the smaller holds
    Ok(here.map_or(worst, |b| b.min(worst)))
}

/// The longest Euclidean point `N_ij / W_ij` of a piece, each coordinate of `n` within its error
/// and each weight of `w` taken at its least (module docs); `None` where a weight is not proved
/// positive, so the hull is not the piece's.
fn hull_bound(n: &[Bounded; 3], w: &Bounded) -> Result<Option<f64>> {
    let [x, y, z] = n;
    // an overflowed coefficient (a product past the floating range) would pass as a weight or
    // divide a point to nothing: refused, never read
    if !(x.is_finite() && y.is_finite() && z.is_finite() && w.is_finite()) {
        return Err(SolidError::query(OP_RATIONAL, QueryFailure::BoundOverflows));
    }
    let e_n = x.err.max(y.err).max(z.err);
    let mut largest = 0.0_f64;
    let points =
        x.f.coefficients()
            .iter()
            .zip(y.f.coefficients())
            .zip(z.f.coefficients())
            .zip(w.f.coefficients());
    for (((&px, &py), &pz), &pw) in points {
        let least = pw - w.err;
        if least.is_nan() || least <= 0.0 {
            return Ok(None);
        }
        let length = norm_up(px, py, pz)
            .ok_or_else(|| SolidError::query(OP_RATIONAL, QueryFailure::BoundOverflows))?;
        largest = largest.max((length + 2.0 * e_n) / least);
    }
    let bound = largest * (1.0 + gamma(4));
    if !bound.is_finite() {
        return Err(SolidError::query(OP_RATIONAL, QueryFailure::BoundOverflows));
    }
    Ok(Some(bound))
}

/// Refuses a surface the bound does not take (see [`certified_distance`]'s errors).
fn check(s: &Surface) -> Result<()> {
    check_as(s, OP, false)
}

/// Refuses a surface a bound does not take, by that bound's `op`: a non-rational one (see
/// [`certified_distance`]'s errors), or for `rational` a rational one, every weight positive and
/// finite (the first surface of [`certified_rational_distance`]).
fn check_as(s: &Surface, op: &'static str, rational: bool) -> Result<()> {
    let (p, q) = s.degrees();
    let rows = s.n().saturating_add(1);
    let cols = s.m().saturating_add(1);
    if !((1..=MAX_DEGREE).contains(&p)
        && (1..=MAX_DEGREE).contains(&q)
        && s.u_knots().len() == rows + p + 1
        && s.v_knots().len() == cols + q + 1)
    {
        return Err(SolidError::invalid_input(
            op,
            "a degree of 0 or past the most, or knots that do not fit the net",
        ));
    }
    let points_ok = s.rows().all(|row| {
        row.iter()
            .all(|c| c.x.is_finite() && c.y.is_finite() && c.z.is_finite())
    });
    let knots_ok = s.u_knots().iter().chain(s.v_knots()).all(|k| k.is_finite());
    if !(points_ok && knots_ok) {
        return Err(SolidError::invalid_input(op, "numbers not finite"));
    }
    if rational {
        if s.rows().flatten().any(|c| c.w == NOW) {
            return Err(SolidError::invalid_input(
                op,
                "a surface that is not rational",
            ));
        }
        if !s.rows().flatten().all(|c| c.w.is_finite() && c.w > 0.0) {
            return Err(SolidError::invalid_input(
                op,
                "a weight that is not positive or not finite",
            ));
        }
    } else if s.rows().flatten().any(|c| c.w != NOW) {
        return Err(SolidError::invalid_input(op, "a rational surface"));
    }
    if s.rows().flatten().any(|c| c.z == NOZ) {
        return Err(SolidError::invalid_input(op, "a 2D surface"));
    }
    if !clamped(s.u_knots(), p) || !clamped(s.v_knots(), q) {
        return Err(SolidError::invalid_input(op, "knots not clamped"));
    }
    Ok(())
}

/// Whether the first and last `degree + 1` of `knots` are each one value.
fn clamped(knots: &[f64], degree: usize) -> bool {
    let flat =
        |run: Option<&[f64]>| run.is_some_and(|r| r.windows(2).all(|w| w.first() == w.get(1)));
    let last = knots.len().checked_sub(degree + 1);
    flat(knots.get(..=degree)) && flat(last.and_then(|s| knots.get(s..)))
}

/// The largest absolute coordinate of `s`'s control points.
fn largest_coordinate(s: &Surface) -> f64 {
    s.rows().flatten().fold(0.0_f64, |m, p| {
        m.max(p.x.abs()).max(p.y.abs()).max(p.z.abs())
    })
}

/// The interior knots of `other` that `knots` lacks, once each, in order: one pass over both
/// (each rising), so the work is the two lengths together, not their product.
fn missing(knots: &[f64], other: &[f64]) -> Vec<f64> {
    let (Some(&lo), Some(&hi)) = (knots.first(), knots.last()) else {
        return Vec::new();
    };
    let mut out: Vec<f64> = Vec::new();
    let mut own = knots.iter().peekable();
    for &u in other {
        if !(u > lo && u < hi) || out.last() == Some(&u) {
            continue;
        }
        while own.next_if(|&&k| k < u).is_some() {}
        if own.peek() != Some(&&u) {
            out.push(u);
        }
    }
    out
}

/// The Bézier patches of `s` over the union of its breakpoints and `other`'s, each raised to
/// `degrees`, and the error each of their coordinates may carry (module docs), `size` the
/// largest coordinate of both nets; `poll` run before each stage of the cutting and at each row
/// raised.
fn patches(
    s: &Surface,
    other: &Surface,
    degrees: (usize, usize),
    size: f64,
    poll: &dyn Fn() -> Result<()>,
) -> Result<(Vec<Vec<Surface>>, f64)> {
    cut(s, [other.u_knots(), other.v_knots()], degrees, size, poll)
}

/// [`patches`] over the union of `s`'s breakpoints and those of the knot vectors `other` (u, v):
/// the same patches and error, for a caller holding knots rather than a surface. A rational `s`
/// is cut on its homogeneous points, the weight a fourth coordinate that each convex combination
/// carries as it does the others, so `size` is then the largest coordinate or weight.
fn cut(
    s: &Surface,
    [other_u, other_v]: [&[f64]; 2],
    (qu, qv): (usize, usize),
    size: f64,
    poll: &dyn Fn() -> Result<()>,
) -> Result<(Vec<Vec<Surface>>, f64)> {
    // polled before each stage of the cutting, as at each row raised: a caller's budget on the
    // patch points bounds each stage's work
    poll()?;
    let mut refined = s.clone();
    let in_u = missing(s.u_knots(), other_u);
    if !in_u.is_empty() {
        poll()?;
        refined = insert_knots(&refined, &in_u, Direction::U)?;
    }
    let in_v = missing(s.v_knots(), other_v);
    if !in_v.is_empty() {
        poll()?;
        refined = insert_knots(&refined, &in_v, Direction::V)?;
    }
    let (p, q) = s.degrees();
    poll()?;
    let pieces = decompose_to_bez(&refined)?;
    // knots inserted: those of the patches' joined knot vectors, 2 (p + 1) + (k - 1) p for k
    // patches along a direction, past s's own
    let joined = |count: usize, degree: usize| {
        count
            .saturating_sub(1)
            .saturating_mul(degree)
            .saturating_add(2 * (degree + 1))
    };
    let along_v = pieces.first().map_or(0, Vec::len);
    let inserted = joined(pieces.len(), p)
        .saturating_sub(s.u_knots().len())
        .saturating_add(joined(along_v, q).saturating_sub(s.v_knots().len()));
    let mut err = gamma(inserted.saturating_add(1).saturating_mul(12)) * 2.0 * size;
    let (ru, rv) = (qu.saturating_sub(p), qv.saturating_sub(q));
    if ru == 0 && rv == 0 {
        return Ok((pieces, err));
    }
    err += gamma(qu.saturating_add(qv).saturating_mul(8)) * (size + err);
    let mut raised = Vec::new();
    for row in &pieces {
        poll()?;
        let mut out = Vec::new();
        for patch in row {
            let mut x = patch.clone();
            if ru > 0 {
                x = elevate_degree(&x, ru, Direction::U)?;
            }
            if rv > 0 {
                x = elevate_degree(&x, rv, Direction::V)?;
            }
            out.push(x);
        }
        raised.push(out);
    }
    Ok((raised, err))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;
    use crate::math::Vec3;
    use crate::nurbs::geom::Rectangle;
    use crate::nurbs::knots::{clamped_uniform, Side};

    /// A bicubic on a 5 x 4 net over [0, 1]², a gentle hill.
    fn hill() -> Surface {
        let net = (0..5)
            .map(|i| {
                (0..4)
                    .map(|j| {
                        let (x, y) = (f64::from(i) * 2.0, f64::from(j) * 3.0);
                        let z = f64::from((i * j) % 3) - 0.5 * f64::from(j);
                        CPoint::from_point(Vec3::new(x, y, z))
                    })
                    .collect()
            })
            .collect();
        Surface::new(
            net,
            3,
            3,
            clamped_uniform(5, 3).unwrap(),
            clamped_uniform(4, 3).unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn a_surface_is_no_distance_from_itself_or_its_refinements() {
        let s = hill();
        let d = certified_distance(&s, &s).unwrap();
        assert!(d < 1e-12, "{d}");
        let more = insert_knots(&s, &[0.3, 0.7], Direction::U).unwrap();
        let higher = elevate_degree(&s, 2, Direction::V).unwrap();
        for other in [&more, &higher] {
            let d = certified_distance(&s, other).unwrap();
            assert!(d < 1e-12, "{d}");
            let d = certified_distance(other, &s).unwrap();
            assert!(d < 1e-12, "{d}");
        }
    }

    #[test]
    fn a_moved_control_point_is_bounded_by_its_move_and_holds_every_sampled_gap() {
        let s = hill();
        let mut m = s.clone();
        m.cpt_mut(2, 1).unwrap().z += 1.0;
        let d = certified_distance(&s, &m).unwrap();
        assert!(d <= 1.0 + 1e-12, "{d}");
        for i in 0..=40 {
            for j in 0..=40 {
                let (u, v) = (f64::from(i) / 40.0, f64::from(j) / 40.0);
                let p = s.eval(u, v, Side::Left, Side::Left).unwrap();
                let q = m.eval(u, v, Side::Left, Side::Left).unwrap();
                let gap2 =
                    det::powi(p.x - q.x, 2) + det::powi(p.y - q.y, 2) + det::powi(p.z - q.z, 2);
                assert!(gap2 <= d * d, "at ({u}, {v}): {gap2} past {d}²");
            }
        }
    }

    #[test]
    fn the_bound_follows_the_surfaces_size_not_their_place() {
        let mut far = hill();
        for i in 0..5 {
            for j in 0..4 {
                far.cpt_mut(i, j).unwrap().x += 1e9;
            }
        }
        let d = certified_distance(&far, &far).unwrap();
        assert!(d < 1e-9, "{d}");
    }

    #[test]
    fn surfaces_the_bound_does_not_take_are_refused() {
        let s = hill();
        let mut other = s.clone();
        other
            .reparam_to_interval(
                Rectangle {
                    ul: 0.0,
                    ur: 2.0,
                    vb: 0.0,
                    vt: 1.0,
                },
                Direction::U,
            )
            .unwrap();
        assert!(matches!(
            certified_distance(&s, &other),
            Err(SolidError::InvalidInput { .. })
        ));
        let mut rational = s.clone();
        rational.non_rat_to_rat();
        assert!(matches!(
            certified_distance(&s, &rational),
            Err(SolidError::InvalidInput { .. })
        ));
        let mut nan = s.clone();
        nan.cpt_mut(1, 1).unwrap().y = f64::NAN;
        assert!(matches!(
            certified_distance(&s, &nan),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    /// solidcraft#32569's review: the patches' size is known before any is made, and it is
    /// the size the bound makes.
    #[test]
    fn the_patch_points_are_those_the_bound_cuts_a_surface_into() {
        let s = hill();
        let more = insert_knots(&s, &[0.3, 0.5, 0.5, 0.7], Direction::U).unwrap();
        let higher = elevate_degree(&more, 1, Direction::V).unwrap();
        let degrees = (3, 4);
        let (cut, _) = patches(&s, &higher, degrees, 1.0, &|| Ok(())).unwrap();
        let made: usize = cut
            .iter()
            .flatten()
            .map(|p| p.rows().map(<[CPoint]>::len).sum::<usize>())
            .sum();
        let counted = patch_points(
            [s.u_knots(), higher.u_knots()],
            [s.v_knots(), higher.v_knots()],
            degrees,
        );
        // u: the breakpoints 0.3, 0.5, 0.7 and the hill's 0.5 once, four patches of 4 points;
        // v: one patch of 5
        assert_eq!(counted, Some(4 * 4 * 5));
        assert_eq!(counted, Some(made));
    }

    /// solidcraft#32569's review: under a kernel the bound polls its cancel token.
    #[test]
    fn the_bound_under_a_cancelled_kernel_is_cancelled() {
        let mut k = Kernel::default();
        let token = crate::kernel::CancelToken::new();
        token.cancel();
        k.set_cancel_token(token);
        let s = hill();
        assert!(matches!(
            certified_distance_in(&k, &s, &s),
            Err(SolidError::Cancelled { .. })
        ));
        assert!(certified_distance_in(&Kernel::default(), &s, &s).is_ok());
    }

    /// solidcraft#32946's review: the cutting polls before any refinement, so a cancelled
    /// kernel stops it at the first poll, before a knot is inserted; and the knots a surface
    /// lacks are found in one pass over both vectors, the same knots as a scan of each.
    #[test]
    fn the_cutting_polls_before_it_refines() {
        let s = hill();
        let other = insert_knots(&s, &[0.3, 0.6, 0.6], Direction::U).unwrap();
        let mut k = Kernel::default();
        let token = crate::kernel::CancelToken::new();
        token.cancel();
        k.set_cancel_token(token);
        let calls = core::cell::Cell::new(0_usize);
        let poll = || {
            calls.set(calls.get() + 1);
            k.check_cancelled(OP)
        };
        assert!(matches!(
            patches(&s, &other, (3, 3), 1.0, &poll),
            Err(SolidError::Cancelled { .. })
        ));
        assert_eq!(calls.get(), 1);
        let scan = |knots: &[f64], other: &[f64]| {
            let (lo, hi) = (knots[0], knots[knots.len() - 1]);
            let mut out: Vec<f64> = Vec::new();
            for &u in other {
                if u > lo && u < hi && !knots.contains(&u) && out.last() != Some(&u) {
                    out.push(u);
                }
            }
            out
        };
        let a = [0.0, 0.0, 0.1, 0.3, 0.3, 0.5, 0.9, 1.0, 1.0];
        let b = [0.0, 0.0, 0.2, 0.3, 0.4, 0.4, 0.5, 0.7, 0.9, 0.95, 1.0, 1.0];
        assert_eq!(missing(&a, &b), scan(&a, &b));
        assert_eq!(missing(&b, &a), scan(&b, &a));
        assert_eq!(missing(&a, &b), vec![0.2, 0.4, 0.7, 0.95]);
        assert!(missing(&a, &a).is_empty());
    }

    /// `s` with every control point given weight `w` (its homogeneous point `w P`): the same
    /// surface, rational.
    fn weighted_all(s: &Surface, w: f64) -> Surface {
        let net = s
            .rows()
            .map(|row| {
                row.iter()
                    .map(|c| CPoint::new(c.x * w, c.y * w, c.z * w, w))
                    .collect()
            })
            .collect();
        Surface::new(
            net,
            s.p(),
            s.q(),
            s.u_knots().to_vec(),
            s.v_knots().to_vec(),
        )
        .unwrap()
    }

    /// `s`'s Euclidean control points without their weights: the polynomial surface on the same
    /// points and knots.
    fn unweighted_net(s: &Surface) -> Surface {
        let net = s
            .rows()
            .map(|row| {
                row.iter()
                    .map(|c| CPoint::new(c.x / c.w, c.y / c.w, c.z / c.w, NOW))
                    .collect()
            })
            .collect();
        Surface::new(
            net,
            s.p(),
            s.q(),
            s.u_knots().to_vec(),
            s.v_knots().to_vec(),
        )
        .unwrap()
    }

    /// A quarter of a cylinder of radius `rho` about z: the exact quarter circle in u (degree 2,
    /// points (ρ, 0), (ρ, ρ), (0, ρ) with weights 1, √2/2, 1; The NURBS Book §7.3) carried straight
    /// up 2 in v (degree 1).
    fn quarter_cylinder(rho: f64) -> Surface {
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let arc = [(rho, 0.0, 1.0), (rho, rho, h), (0.0, rho, 1.0)];
        let net = arc
            .iter()
            .map(|&(x, y, w)| {
                (0..2)
                    .map(|j| CPoint::new(x * w, y * w, 2.0 * f64::from(j) * w, w))
                    .collect()
            })
            .collect();
        Surface::new(
            net,
            2,
            1,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap()
    }

    /// The largest distance between `a` and `b` at an `n` by `n` grid of parameters over the unit
    /// square (both on it), each evaluated on its own.
    fn sampled_gap(a: &Surface, b: &Surface, n: u32) -> f64 {
        let mut most = 0.0_f64;
        for i in 0..=n {
            for j in 0..=n {
                let (u, v) = (f64::from(i) / f64::from(n), f64::from(j) / f64::from(n));
                let p = a.eval(u, v, Side::Left, Side::Left).unwrap();
                let q = b.eval(u, v, Side::Left, Side::Left).unwrap();
                most = most.max((p - q).length());
            }
        }
        most
    }

    /// solidcraft#34063: a rational surface whose weights are all one number is its unweighted
    /// net, `Σ N N 2 P / Σ N N 2 = Σ N N P`: the bound is the rounding it counts, nothing more.
    /// The hill's moved homogeneous net is at most 2 · 9 = 18 a coordinate (weights 2), so the
    /// cutting's error (`γ_36 · 2 · 18` = 1.4e-13 a coordinate, `I = 2` insertions) and the move's
    /// (`γ_1` of at most 18) carried through the product with the weights (twice that again)
    /// and its own rounding (`product_rounding` of degrees (6, 6), `γ_80` of about 18 · 2) come to
    /// about 2e-12 over the least weight 2: below 1e-11.
    #[test]
    fn a_rational_surface_of_equal_weights_is_no_distance_from_its_net() {
        let s = hill();
        let r = weighted_all(&s, 2.0);
        for want in [0.0, f64::INFINITY] {
            let d = certified_rational_distance(&r, &s, want).unwrap();
            assert!(d < 1e-11, "{d}");
        }
    }

    /// solidcraft#34063: the quarter cylinder of radius 10 against the polynomial surface on its
    /// own points (a parabola carried up). Halfway round, the circle is at ρ (1/√2, 1/√2) and the
    /// parabola at ρ (3/4, 3/4) (the Bernstein weights 1/4, 1/2, 1/4 on both, the circle's divided
    /// by 1/2 + √2/4), so they are `(3√2/4 − 1) ρ` apart there: the bound is at least that and
    /// every gap sampled on a 200 × 200 grid. Unrefined it is the whole patch's hull; refined until
    /// within `want = 0` (every piece quartered to the deepest) it is no larger, and within a tenth
    /// of the largest sampled gap, the hull closing on the gap as the pieces shrink.
    #[test]
    fn a_quarter_cylinder_is_bounded_from_its_parabola_and_refined_towards_the_gap() {
        let rho = 10.0;
        let r = quarter_cylinder(rho);
        let p = unweighted_net(&r);
        let halfway = (3.0 * std::f64::consts::SQRT_2 / 4.0 - 1.0) * rho;
        let sampled = sampled_gap(&r, &p, 200);
        assert!(sampled >= halfway - 1e-12, "{sampled} {halfway}");
        let whole = certified_rational_distance(&r, &p, f64::INFINITY).unwrap();
        let refined = certified_rational_distance(&r, &p, 0.0).unwrap();
        for d in [whole, refined] {
            assert!(d >= sampled && d >= halfway, "{d} {sampled} {halfway}");
        }
        assert!(refined <= whole, "{refined} {whole}");
        assert!(refined <= 1.1 * sampled, "{refined} {sampled}");
    }

    /// solidcraft#34063: weights far apart (an interior weight of 1e4, which pulls the patch onto
    /// its control point, and one of 1e-6, which pushes it away) still give a finite bound at
    /// least every sampled gap from the unweighted net.
    #[test]
    fn far_apart_weights_are_bounded_soundly() {
        for w in [1e4, 1e-6] {
            let s = hill();
            let mut r = weighted_all(&s, 1.0);
            let c = r.cpt_mut(2, 1).unwrap();
            *c = CPoint::new(c.x * w, c.y * w, c.z * w, w);
            for want in [0.0, 0.01, f64::INFINITY] {
                let d = certified_rational_distance(&r, &s, want).unwrap();
                let sampled = sampled_gap(&r, &s, 60);
                assert!(
                    d.is_finite() && d >= sampled,
                    "w {w}, want {want}: {d} {sampled}"
                );
            }
        }
    }

    /// solidcraft#34063: weights that are not positive or not finite, a first surface that is
    /// not rational, a second that is, other domains and a want that is not a bound are refused.
    #[test]
    fn what_the_rational_bound_does_not_take_is_refused() {
        let s = hill();
        let r = weighted_all(&s, 1.0);
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let mut x = r.clone();
            x.cpt_mut(1, 1).unwrap().w = bad;
            assert!(
                matches!(
                    certified_rational_distance(&x, &s, 0.0),
                    Err(SolidError::InvalidInput { .. })
                ),
                "weight {bad}"
            );
        }
        let refused = |r: &Surface, p: &Surface, want: f64| {
            matches!(
                certified_rational_distance(r, p, want),
                Err(SolidError::InvalidInput { .. })
            )
        };
        assert!(refused(&s, &s, 0.0), "not rational");
        assert!(refused(&r, &r, 0.0), "the second rational");
        assert!(refused(&r, &s, -1.0) && refused(&r, &s, f64::NAN), "a want");
        let mut other = s.clone();
        other
            .reparam_to_interval(
                Rectangle {
                    ul: 0.0,
                    ur: 2.0,
                    vb: 0.0,
                    vt: 1.0,
                },
                Direction::U,
            )
            .unwrap();
        assert!(refused(&r, &other, 0.0), "another domain");
    }

    /// solidcraft#34063's review: a quarter cylinder in the subnormal range (radius 1e-310) is
    /// bounded soundly: at least its gap at the middle, `(3√2/4 − 1) ρ` (as for any radius), the
    /// absolute rounding there counted.
    #[test]
    fn a_subnormal_surface_is_bounded_soundly() {
        let rho = 1e-310;
        let r = quarter_cylinder(rho);
        let p = unweighted_net(&r);
        let middle = (3.0 * std::f64::consts::SQRT_2 / 4.0 - 1.0) * rho;
        for want in [0.0, f64::INFINITY] {
            let d = certified_rational_distance(&r, &p, want).unwrap();
            assert!(d >= middle, "{d} {middle}");
        }
    }

    /// solidcraft#34063's review: the move into the frame is rounded in the frame, so a surface
    /// far from the origin carries no rounding of where it is. The hill moved 1e9 along x (every
    /// coordinate still exact, its points 2 apart) at weight 1 is its own net, bounded by the
    /// rounding of its size alone, as at the origin (below 1e-11, as
    /// `a_rational_surface_of_equal_weights_is_no_distance_from_its_net` derives), where a move
    /// rounded at `γ_2 (|x| + |c|)` would leave 4.4e-7.
    #[test]
    fn a_far_surface_carries_no_rounding_of_its_place() {
        let s = hill();
        let net = s
            .rows()
            .map(|row| {
                row.iter()
                    .map(|c| CPoint::new(c.x + 1e9, c.y, c.z, NOW))
                    .collect()
            })
            .collect();
        let far = Surface::new(
            net,
            s.p(),
            s.q(),
            s.u_knots().to_vec(),
            s.v_knots().to_vec(),
        )
        .unwrap();
        let d = certified_rational_distance(&weighted_all(&far, 1.0), &far, 0.0).unwrap();
        assert!(d < 1e-11, "{d}");
    }

    /// solidcraft#34063's review: a product past the floating range is refused, never read as a
    /// weight. A bilinear patch weighted 1e308 at u = 0 and 9e307 at u = 1, its Euclidean points
    /// those of the polynomial patch `(0.01 u, v, 0)`, is `x = 0.009 u / (1 - 0.1 u)`, apart from
    /// it by `0.01 u - 0.009 u / (1 - 0.1 u)`, at most 2.6334e-4 (at `u = (1 - √0.9) / 0.1`).
    /// Raising the weights adds them past `f64::MAX`: the bound refuses (overflow) or, if it
    /// answers, is at least that gap.
    #[test]
    fn weights_past_the_floating_range_are_refused_not_read() {
        let knots = vec![0.0, 0.0, 1.0, 1.0];
        let rational = |w: [f64; 2]| {
            (0..2)
                .map(|i| {
                    let x = [0.0, 0.01][i];
                    (0..2)
                        .map(|j| {
                            let y = f64::from(u8::try_from(j).unwrap());
                            CPoint::new(x * w[i], y * w[i], 0.0, w[i])
                        })
                        .collect()
                })
                .collect()
        };
        let r = Surface::new(rational([1e308, 9e307]), 1, 1, knots.clone(), knots.clone()).unwrap();
        let p = unweighted_net(&r);
        for want in [0.0, 1e-6, f64::INFINITY] {
            match certified_rational_distance(&r, &p, want) {
                Ok(d) => assert!(d >= 2.6334e-4, "{d}"),
                Err(e) => assert_eq!(
                    e.query_failure(),
                    Some(&QueryFailure::BoundOverflows),
                    "{e:?}"
                ),
            }
        }
    }

    /// solidcraft#34063: the bound is taken in the rational surface's own frame, so a patch far
    /// from the origin is bounded as tightly as one at it.
    #[test]
    fn the_rational_bound_follows_the_size_not_the_place() {
        let r = quarter_cylinder(10.0);
        let p = unweighted_net(&r);
        let near = certified_rational_distance(&r, &p, f64::INFINITY).unwrap();
        let shift = |s: &Surface| {
            let net = s
                .rows()
                .map(|row| {
                    row.iter()
                        .map(|c| {
                            let w = if c.w == NOW { 1.0 } else { c.w };
                            CPoint::new(c.x + 1e6 * w, c.y, c.z, c.w)
                        })
                        .collect()
                })
                .collect();
            Surface::new(
                net,
                s.p(),
                s.q(),
                s.u_knots().to_vec(),
                s.v_knots().to_vec(),
            )
            .unwrap()
        };
        let far = certified_rational_distance(&shift(&r), &shift(&p), f64::INFINITY).unwrap();
        assert!((far - near).abs() <= 1e-6 * near, "{far} {near}");
    }

    /// solidcraft#34063's review: a piece with a bound of its own keeps it when a quarter's
    /// weights cannot be proved positive. A piece whose weights run from 1 to 1e-300 along u
    /// (linear) has a hull bound (each point over a positive weight), but the quarter at the
    /// light end carries a quartering error of about 1e-16, above its least weight: unproved.
    /// The piece's own bound stands, rather than a refusal.
    #[test]
    fn a_quarter_without_a_bound_leaves_its_piece_s() {
        let n = [0, 1, 2].map(|_| Bounded::exact(Bernstein2::new(1, 0, vec![1.0, 1.0]).unwrap()));
        let w = Bounded::exact(Bernstein2::new(1, 0, vec![1.0, 1e-300]).unwrap());
        let own = hull_bound(&n, &w).unwrap().unwrap();
        let mut splits = RATIONAL_SPLITS;
        let got = piece_bound(&n, &w, 0.0, 0, &mut splits, &|| Ok(())).unwrap();
        assert_eq!(got, own);
        assert!(splits < RATIONAL_SPLITS, "it was quartered");
    }

    /// solidcraft#34063: under a cancelled kernel the rational bound is cancelled.
    #[test]
    fn the_rational_bound_under_a_cancelled_kernel_is_cancelled() {
        let mut k = Kernel::default();
        let token = crate::kernel::CancelToken::new();
        token.cancel();
        k.set_cancel_token(token);
        let r = quarter_cylinder(10.0);
        let p = unweighted_net(&r);
        assert!(matches!(
            certified_rational_distance_in(&k, &r, &p, 0.0),
            Err(SolidError::Cancelled { .. })
        ));
        assert!(certified_rational_distance_in(&Kernel::default(), &r, &p, 0.0).is_ok());
    }
}
