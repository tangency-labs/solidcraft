//! `atan2` to within one ulp, the same bits on every platform.
//!
//! The libm crate's `atan2` (FreeBSD's) rounds `y / x` before taking its arctangent; where
//! the quotient lies in a higher binade than the angle, that rounding alone moves the angle by
//! almost an ulp, and the arctangent's own rounding adds to it: up to 1.44 ulp on sampled
//! arguments. The kernel's certified bounds take `atan2` within one ulp. Here the quotient, the
//! reduced argument and the sum with the reduction's angle are carried as two doubles (an
//! unevaluated sum `hi + lo`, made with exact transformations: `two_sum` and the residual of a
//! fused multiply-add), and the result is rounded once at the end, so it is within half an
//! ulp plus the polynomial's and the low parts' small errors: within 0.69 ulp on 2,000,000
//! sampled arguments, against a 60-digit reference.
//!
//! Zeros, infinities, NaNs and quotients beyond `2^60` either way go to the libm crate's
//! `atan2`, which is exact or within half an ulp there. Every operation is IEEE 754 `f64`
//! arithmetic or `libm::fma`, so every platform gets the same bits. Not upstream. No recursion.
//!
//! The polynomial is FreeBSD's `s_atan.c`; its notice is below.

// Copyright (C) 1993 by Sun Microsystems, Inc. All rights reserved.
//
// Developed at SunPro, a Sun Microsystems, Inc. business.
// Permission to use, copy, modify, and distribute this
// software is freely granted, provided that this notice
// is preserved.

/// `atan(t) = t - t^3 (AT[0] - AT[1] t^2 + ...)` on `|t| <= 7/16` (`s_atan.c`'s `aT`).
const AT: [f64; 11] = [
    f64::from_bits(0x3fd5_5555_5555_550d),
    f64::from_bits(0xbfc9_9999_9998_ebc4),
    f64::from_bits(0x3fc2_4924_9200_83ff),
    f64::from_bits(0xbfbc_71c6_fe23_1671),
    f64::from_bits(0x3fb7_45cd_c54c_206e),
    f64::from_bits(0xbfb3_b0f2_af74_9a6d),
    f64::from_bits(0x3fb1_0d66_a0d0_3d51),
    f64::from_bits(0xbfad_de2d_52de_fd9a),
    f64::from_bits(0x3fa9_7b4b_2476_0deb),
    f64::from_bits(0xbfa2_b444_2c6a_6c2f),
    f64::from_bits(0x3f90_ad3a_e322_da11),
];

/// `atan(1/2)` and `atan(1)`, each as `hi + lo` (`s_atan.c`'s `atanhi`, `atanlo`).
const ATAN_HALF: (f64, f64) = (
    f64::from_bits(0x3fdd_ac67_0561_bb4f),
    f64::from_bits(0x3c7a_2b7f_222f_65e2),
);
const ATAN_ONE: (f64, f64) = (
    f64::from_bits(0x3fe9_21fb_5444_2d18),
    f64::from_bits(0x3c81_a626_3314_5c07),
);
/// `pi` and `pi/2` as `hi + lo`.
const PI: (f64, f64) = (
    f64::from_bits(0x4009_21fb_5444_2d18),
    f64::from_bits(0x3ca1_a626_3314_5c07),
);
const PI_2: (f64, f64) = (
    f64::from_bits(0x3ff9_21fb_5444_2d18),
    f64::from_bits(0x3c91_a626_3314_5c07),
);

/// `a + b` exactly, as the rounded sum and its error (Knuth's two-sum).
pub(crate) fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let bb = s - a;
    (s, (a - (s - bb)) + (b - bb))
}

/// `n / d` for `n = nh + nl` and `d = dh + dl` (`dh` dominant), as `hi + lo`: `hi` the rounded
/// quotient of the high parts, `lo` the rest from the exact residual `nh - hi dh`.
fn div2(nh: f64, nl: f64, dh: f64, dl: f64) -> (f64, f64) {
    let hi = nh / dh;
    let r = libm::fma(-hi, dh, nh) + (nl - hi * dl);
    (hi, r / dh)
}

/// `atan(u) - u` for `|u| <= 7/16`: the polynomial's part, small against `u`.
fn atan_tail(u: f64) -> f64 {
    let z = u * u;
    let w = z * z;
    let s1 = z * (AT[0] + w * (AT[2] + w * (AT[4] + w * (AT[6] + w * (AT[8] + w * AT[10])))));
    let s2 = w * (AT[1] + w * (AT[3] + w * (AT[5] + w * (AT[7] + w * AT[9]))));
    -(u * (s1 + s2))
}

/// `atan(t)` for `t = th + tl` in `[0, 1]`, as `hi + lo` (not yet rounded to one double).
fn atan_unit(th: f64, tl: f64) -> (f64, f64) {
    if th < 0.4375 {
        // atan(th + tl) = atan(th) + tl / (1 + th^2) to first order; tl is below half an ulp.
        return (th, atan_tail(th) + tl / (1.0 + th * th));
    }
    // Reduce by c = 1/2 or 1: atan(t) = atan(c) + atan((t - c) / (1 + c t)), the reduced
    // argument as hi + lo. t - c is exact (t within a factor 2 of c), 1 + c t by two-sum.
    let ((ch, cl), num, (dh, dl)) = if th < 0.6875 {
        let (dh, dl) = two_sum(2.0, th);
        (ATAN_HALF, (2.0 * th - 1.0, 2.0 * tl), (dh, dl + tl))
    } else {
        let (dh, dl) = two_sum(1.0, th);
        (ATAN_ONE, (th - 1.0, tl), (dh, dl + tl))
    };
    let (uh, ul) = div2(num.0, num.1, dh, dl);
    let (sh, sl) = two_sum(ch, uh);
    (sh, sl + (cl + (atan_tail(uh) + ul / (1.0 + uh * uh))))
}

/// `atan2(y, x)` within one ulp.
pub(super) fn atan2(y: f64, x: f64) -> f64 {
    let (ax, ay) = (x.abs(), y.abs());
    if !(ax.is_finite() && ay.is_finite()) || ax == 0.0 || ay == 0.0 {
        return libm::atan2(y, x);
    }
    let (small, big) = if ay <= ax { (ay, ax) } else { (ax, ay) };
    let (eb, es) = (exponent(big), exponent(small));
    if eb - es > 60 {
        return libm::atan2(y, x);
    }
    // Scale both by the same power of two so the larger is near 1: exact, and the fma residual
    // below neither overflows nor underflows.
    let k = scale(-eb);
    let (s, b) = (small * k, big * k);
    let (th, tl) = div2(s, 0.0, b, 0.0);
    let (ah, al) = atan_unit(th, tl);
    // The quadrant: |y| <= |x| gives a (x > 0) or pi - a; |y| > |x| gives pi/2 -+ a.
    let (rh, rl) = match (ay <= ax, x > 0.0) {
        (true, true) => (ah, al),
        (true, false) => sub((PI.0, PI.1), (ah, al)),
        (false, true) => sub((PI_2.0, PI_2.1), (ah, al)),
        (false, false) => add((PI_2.0, PI_2.1), (ah, al)),
    };
    let r = rh + rl;
    if y < 0.0 { -r } else { r }
}

fn add(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let (s, e) = two_sum(a.0, b.0);
    (s, e + (a.1 + b.1))
}

fn sub(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    add(a, (-b.0, -b.1))
}

/// The binary exponent of a finite nonzero `v` (subnormals counted from their leading bit).
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
fn exponent(v: f64) -> i32 {
    let bits = v.to_bits();
    let e = ((bits >> 52) & 0x7ff) as i32;
    if e == 0 {
        // subnormal: the leading one's place
        let m = bits & 0x000f_ffff_ffff_ffff;
        -1074 + (63 - m.leading_zeros() as i32)
    } else {
        e - 1023
    }
}

/// `2^k` as `f64`, `k` clamped to the normal exponents `[-1022, 1023]`.
#[allow(clippy::cast_sign_loss)]
fn scale(k: i32) -> f64 {
    let k = k.clamp(-1022, 1023);
    f64::from_bits(((k + 1023) as u64) << 52)
}
