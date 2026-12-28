//! Four-parameter intersection and slice existence witness.

use super::{
    add_ivl_inv, add_up, dot, dot_ivl_inv, max_abs_ivl_inv, mul_dn, mul_ivl_inv, mul_up,
    neg_bounds3, norm, scale_ivl_inv, sub, sub_dn, sub_ivl_inv, two_sum_inv, Bounds3, Side, V3,
};
use solidcore::geom::krawczyk::contraction_matrix;

/// True 4×4 Clarke/Brouwer Krawczyk surface-surface intersection existence proof in
/// domain coordinates `(u0, v0, u1, v1)` on the normal slice `T · (P_0 - pm) = 0` for
/// `quadric::classify_open`: proves `∃ (u0*, v0*, u1*, v1*)` strictly inside both open
/// domains (crossing exact zero-jump interior knots via `deriv_bounds_domain`) with
/// `P_0(u0*, v0*) == P_1(u1*, v1*)` EXACTLY in `ℝ^3`, `T · (P_0(u0*, v0*) - pm) == 0`,
/// and `||P_0(u0*, v0*) - pm||_∞ <= branch_tol`. This certifies one actual
/// incidence; it does not certify that the hit belongs to a chosen global
/// SSI component, or that a nominal event partition is complete.
pub fn certify_surface_pair_slice_4d(
    sides: &[Side; 2],
    q0: (f64, f64),
    q1: (f64, f64),
    pm: V3,
    tangent: V3,
    branch_tol: f64,
) -> bool {
    if !(q0.0.is_finite()
        && q0.1.is_finite()
        && q1.0.is_finite()
        && q1.1.is_finite()
        && pm.iter().all(|x| x.is_finite())
        && tangent.iter().all(|x| x.is_finite())
        && norm(tangent) > 0.5
        && branch_tol.is_finite()
        && branch_tol >= 0.0)
    {
        return false;
    }
    let d0 = sides[0].domain;
    let d1 = sides[1].domain;
    let spans = [d0[1] - d0[0], d0[3] - d0[2], d1[1] - d1[0], d1[3] - d1[2]];
    if !spans.iter().all(|&s| s > 0.0 && s.is_finite()) {
        return false;
    }
    let pads = [
        if sides[0].can_wrap_axis(0).is_some() {
            0.05 * spans[0]
        } else {
            0.0
        },
        if sides[0].can_wrap_axis(1).is_some() {
            0.05 * spans[1]
        } else {
            0.0
        },
        if sides[1].can_wrap_axis(0).is_some() {
            0.05 * spans[2]
        } else {
            0.0
        },
        if sides[1].can_wrap_axis(1).is_some() {
            0.05 * spans[3]
        } else {
            0.0
        },
    ];
    let lo_lim = [
        d0[0] - pads[0],
        d0[2] - pads[1],
        d1[0] - pads[2],
        d1[2] - pads[3],
    ];
    let hi_lim = [
        d0[1] + pads[0],
        d0[3] + pads[1],
        d1[1] + pads[2],
        d1[3] + pads[3],
    ];
    let w0 = sides[0].wrap_domain_uv(q0.0, q0.1);
    let w1 = sides[1].wrap_domain_uv(q1.0, q1.1);
    let mut x = [w0.0, w0.1, w1.0, w1.1];
    for _ in 0..10 {
        let (Some((p0_pt, ju0, jv0)), Some((p1_pt, ju1, jv1))) = (
            sides[0].eval_domain(x[0], x[1]),
            sides[1].eval_domain(x[2], x[3]),
        ) else {
            break;
        };
        let diff = sub(p0_pt, p1_pt);
        let sl = dot(tangent, sub(p0_pt, pm));
        let rhs = [diff[0], diff[1], diff[2], sl];
        let cols = [
            [ju0[0], ju0[1], ju0[2], dot(tangent, ju0)],
            [jv0[0], jv0[1], jv0[2], dot(tangent, jv0)],
            [-ju1[0], -ju1[1], -ju1[2], 0.0],
            [-jv1[0], -jv1[1], -jv1[2], 0.0],
        ];
        let Some(c_inv) = invert_4x4(cols) else {
            break;
        };
        let mut next = [0.0_f64; 4];
        let mut valid = true;
        let mut max_rel_step = 0.0_f64;
        for (idx, ((n_slot, &xi), c_row)) in next.iter_mut().zip(&x).zip(&c_inv).enumerate() {
            let delta = c_row
                .iter()
                .zip(&rhs)
                .fold(0.0_f64, |acc, (&a, &b)| acc + a * b);
            let nv = xi - delta;
            let (l_b, h_b) = (
                lo_lim.get(idx).copied().unwrap_or(f64::INFINITY),
                hi_lim.get(idx).copied().unwrap_or(f64::NEG_INFINITY),
            );
            if !(nv.is_finite() && nv >= l_b && nv <= h_b) {
                valid = false;
                break;
            }
            let sp = spans.get(idx).copied().unwrap_or(1.0);
            max_rel_step = max_rel_step.max(delta.abs() / sp);
            *n_slot = nv;
        }
        if !valid {
            break;
        }
        x = next;
        if max_rel_step <= 4.0 * f64::EPSILON {
            break;
        }
    }
    let (Some(p0_ivl), Some(p1_ivl)) = (
        sides[0].eval_ivl_domain(x[0], x[1]),
        sides[1].eval_ivl_domain(x[2], x[3]),
    ) else {
        return false;
    };
    let (Some((_, ju0, jv0)), Some((_, ju1, jv1))) = (
        sides[0].eval_domain(x[0], x[1]),
        sides[1].eval_domain(x[2], x[3]),
    ) else {
        return false;
    };
    let cols = [
        [ju0[0], ju0[1], ju0[2], dot(tangent, ju0)],
        [jv0[0], jv0[1], jv0[2], dot(tangent, jv0)],
        [-ju1[0], -ju1[1], -ju1[2], 0.0],
        [-jv1[0], -jv1[1], -jv1[2], 0.0],
    ];
    let Some(c_inv) = invert_4x4(cols) else {
        return false;
    };
    let mut p0_minus_pm: Bounds3 = [(0.0, 0.0); 3];
    for (slot, (&(lo, hi), &pk)) in p0_minus_pm.iter_mut().zip(p0_ivl.iter().zip(&pm)) {
        let (dl, el) = two_sum_inv(lo, -pk);
        let (dh, eh) = two_sum_inv(hi, -pk);
        *slot = (sub_dn(dl, el.abs()), add_up(dh, eh.abs()));
    }
    let phi0: [(f64, f64); 4] = [
        sub_ivl_inv(p0_ivl[0], p1_ivl[0]),
        sub_ivl_inv(p0_ivl[1], p1_ivl[1]),
        sub_ivl_inv(p0_ivl[2], p1_ivl[2]),
        dot_ivl_inv(tangent, p0_minus_pm),
    ];
    let mut r0 = [0.0_f64; 4];
    for (slot, c_row) in r0.iter_mut().zip(&c_inv) {
        let mut acc = (0.0, 0.0);
        for (&ck, &fk) in c_row.iter().zip(&phi0) {
            acc = add_ivl_inv(acc, scale_ivl_inv(ck, fk));
        }
        *slot = max_abs_ivl_inv(acc);
    }
    if !r0.iter().all(|v| v.is_finite()) {
        return false;
    }
    let floors = [
        mul_up(f64::EPSILON, x[0].abs()).max(1e-18),
        mul_up(f64::EPSILON, x[1].abs()).max(1e-18),
        mul_up(f64::EPSILON, x[2].abs()).max(1e-18),
        mul_up(f64::EPSILON, x[3].abs()).max(1e-18),
    ];
    let r0_rel = r0
        .iter()
        .zip(&spans)
        .fold(0.0_f64, |m, (&r, &s)| m.max(r / s));
    let candidates: [[f64; 4]; 4] = [
        [
            mul_up(1.5, r0[0]).max(floors[0]),
            mul_up(1.5, r0[1]).max(floors[1]),
            mul_up(1.5, r0[2]).max(floors[2]),
            mul_up(1.5, r0[3]).max(floors[3]),
        ],
        [
            mul_up(4.0, r0[0]).max(floors[0]),
            mul_up(4.0, r0[1]).max(floors[1]),
            mul_up(4.0, r0[2]).max(floors[2]),
            mul_up(4.0, r0[3]).max(floors[3]),
        ],
        [
            mul_up(1.5, mul_up(r0_rel, spans[0])).max(floors[0]),
            mul_up(1.5, mul_up(r0_rel, spans[1])).max(floors[1]),
            mul_up(1.5, mul_up(r0_rel, spans[2])).max(floors[2]),
            mul_up(1.5, mul_up(r0_rel, spans[3])).max(floors[3]),
        ],
        [
            mul_up(4.0, mul_up(r0_rel, spans[0])).max(floors[0]),
            mul_up(4.0, mul_up(r0_rel, spans[1])).max(floors[1]),
            mul_up(4.0, mul_up(r0_rel, spans[2])).max(floors[2]),
            mul_up(4.0, mul_up(r0_rel, spans[3])).max(floors[3]),
        ],
    ];
    for rad in candidates {
        if !rad
            .iter()
            .zip(&spans)
            .all(|(&r, &s)| r.is_finite() && r <= 0.25 * s)
        {
            continue;
        }
        let lo = [
            sub_dn(x[0], rad[0]),
            sub_dn(x[1], rad[1]),
            sub_dn(x[2], rad[2]),
            sub_dn(x[3], rad[3]),
        ];
        let hi = [
            add_up(x[0], rad[0]),
            add_up(x[1], rad[1]),
            add_up(x[2], rad[2]),
            add_up(x[3], rad[3]),
        ];
        if !sides[0].domain_box_in_bounds((lo[0], hi[0]), (lo[1], hi[1]), None, [false; 4])
            || !sides[1].domain_box_in_bounds((lo[2], hi[2]), (lo[3], hi[3]), None, [false; 4])
        {
            continue;
        }
        let (Some((ju0_b, jv0_b)), Some((ju1_b, jv1_b))) = (
            sides[0].deriv_bounds_domain(lo[0], hi[0], lo[1], hi[1]),
            sides[1].deriv_bounds_domain(lo[2], hi[2], lo[3], hi[3]),
        ) else {
            continue;
        };
        let nju1 = neg_bounds3(ju1_b);
        let njv1 = neg_bounds3(jv1_b);
        let j_cols: [[(f64, f64); 4]; 4] = [
            [ju0_b[0], ju0_b[1], ju0_b[2], dot_ivl_inv(tangent, ju0_b)],
            [jv0_b[0], jv0_b[1], jv0_b[2], dot_ivl_inv(tangent, jv0_b)],
            [nju1[0], nju1[1], nju1[2], (0.0, 0.0)],
            [njv1[0], njv1[1], njv1[2], (0.0, 0.0)],
        ];
        let (m, _) = contraction_matrix::<_, 4>(
            |i, j| {
                let Some((row, col)) = c_inv.get(i).zip(j_cols.get(j)) else {
                    return (f64::NAN, f64::NAN);
                };
                let mut sum = (0.0, 0.0);
                for (&ck, &jk) in row.iter().zip(col) {
                    sum = add_ivl_inv(sum, scale_ivl_inv(ck, jk));
                }
                if i == j {
                    sub_ivl_inv((1.0, 1.0), sum)
                } else {
                    (-sum.1, -sum.0)
                }
            },
            max_abs_ivl_inv,
            add_up,
        );
        let contracted = m
            .iter()
            .zip(r0.iter().zip(&rad))
            .all(|(row, (&r0_i, &rad_i))| {
                let step_i = row.iter().zip(&rad).fold(0.0, |d, (&entry, &rad_j)| {
                    add_up(d, mul_up(max_abs_ivl_inv(entry), rad_j))
                });
                step_i < mul_dn(0.5, rad_i) && add_up(r0_i, step_i) < rad_i
            });
        if !contracted {
            continue;
        }
        // Branch ownership: verify the entire contracted 3D image `P_0(B_0)` lies
        // within `branch_tol` of `pm` (tying the proved 3D hit to this exact open gap).
        let mut owned = true;
        for ((&ju_k, &jv_k), &off0_k) in ju0_b.iter().zip(&jv0_b).zip(&p0_minus_pm) {
            let disp = add_ivl_inv(
                mul_ivl_inv(ju_k, (-rad[0], rad[0])),
                mul_ivl_inv(jv_k, (-rad[1], rad[1])),
            );
            let off = add_ivl_inv(off0_k, disp);
            if max_abs_ivl_inv(off) > branch_tol {
                owned = false;
                break;
            }
        }
        if owned {
            return true;
        }
    }
    false
}

/// Numerical preconditioner from partial pivoting (columns given in `cols`;
/// returns a row-major matrix). Krawczyk inequalities, not this inverse,
/// establish the certificate.
fn invert_4x4(cols: [[f64; 4]; 4]) -> Option<[[f64; 4]; 4]> {
    let mut a = [[0.0_f64; 8]; 4];
    for (r, row) in a.iter_mut().enumerate() {
        for (c, col) in cols.iter().enumerate() {
            if let (Some(slot), Some(&val)) = (row.get_mut(c), col.get(r)) {
                *slot = val;
            }
        }
        if let Some(slot) = row.get_mut(4 + r) {
            *slot = 1.0;
        }
    }
    for piv in 0..4 {
        let mut best_r = piv;
        let mut best_v = 0.0_f64;
        for (r, row) in a.iter().enumerate().skip(piv) {
            let v = row.get(piv).copied().unwrap_or(0.0).abs();
            if v > best_v {
                best_v = v;
                best_r = r;
            }
        }
        if !(best_v > 0.0 && best_v.is_finite()) {
            return None;
        }
        a.swap(piv, best_r);
        let pivot_val = a.get(piv).and_then(|row| row.get(piv)).copied()?;
        let inv_p = 1.0 / pivot_val;
        if !inv_p.is_finite() {
            return None;
        }
        if let Some(piv_row) = a.get_mut(piv) {
            for val in piv_row.iter_mut() {
                *val *= inv_p;
            }
        }
        let piv_copy = a.get(piv).copied()?;
        for (r, row) in a.iter_mut().enumerate() {
            if r == piv {
                continue;
            }
            let fac = row.get(piv).copied().unwrap_or(0.0);
            if fac == 0.0 {
                continue;
            }
            for (slot, &pv) in row.iter_mut().zip(&piv_copy) {
                *slot -= fac * pv;
            }
        }
    }
    let mut out = [[0.0_f64; 4]; 4];
    for (out_row, a_row) in out.iter_mut().zip(&a) {
        for (slot, &val) in out_row.iter_mut().zip(a_row.iter().skip(4)) {
            if !val.is_finite() {
                return None;
            }
            *slot = val;
        }
    }
    Some(out)
}
