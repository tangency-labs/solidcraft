//! CPU mirror of the integer WGSL ratio recurrence. No renderer changes.
//! rustc --edition 2024 --test -O finite_light_strict_ratio.rs
fn normalized(raw: u32) -> (u32, i32) {
    let exponent = (raw >> 23) & 255;
    let mut sig = raw & 0x7f_ffff;
    if exponent != 0 {
        return (sig | 0x80_0000, exponent as i32 - 127);
    }
    let mut e = -126;
    while sig < 0x80_0000 {
        sig <<= 1;
        e -= 1;
    }
    (sig, e)
}

fn strict_ratio(a: u32, b: u32) -> u32 {
    if (a & 0x7fff_ffff) >= 0x7f80_0000 || b == 0 || b >= 0x7f80_0000 || a > 0x8000_0000 {
        return 0x7fc0_0000;
    }
    if (a & 0x7fff_ffff) == 0 {
        return 0;
    }
    let (mut n, top_e) = normalized(a);
    let (d, bottom_e) = normalized(b);
    let mut e = top_e - bottom_e;
    if n < d {
        n <<= 1;
        e -= 1;
    }
    if e > 127 {
        return 0x7f80_0000;
    }
    if e < -150 {
        return 0;
    }
    if e == -150 {
        return u32::from(n > d);
    }
    let digits = if e < -126 { e + 149 } else { 23 };
    let (mut q, mut r) = (1, n - d);
    for _ in 0..digits {
        r <<= 1;
        q <<= 1;
        if r >= d {
            r -= d;
            q |= 1;
        }
    }
    if 2 * r > d || (2 * r == d && q & 1 != 0) {
        q += 1;
    }
    if e < -126 {
        return q;
    }
    if q == 0x100_0000 {
        q >>= 1;
        e += 1;
    }
    if e > 127 {
        return 0x7f80_0000;
    }
    ((e + 127) as u32) << 23 | q & 0x7f_ffff
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hint::black_box;

    fn assert_native(a: u32, b: u32) {
        let expected = (f32::from_bits(black_box(a)) / f32::from_bits(black_box(b))).to_bits();
        assert_eq!(strict_ratio(a, b), expected, "{a:08x}/{b:08x}");
    }

    #[test]
    fn guarded_normalized_products_keep_extreme_source_order_and_scale() {
        fn unit(sig: u32) -> u32 {
            0x3f80_0000 | sig & 0x7f_ffff
        }
        fn represented(peak: f32, factor: f32, denominator: f32) -> (u32, i32) {
            let (peak, pe) = normalized(peak.to_bits());
            let (factor, fe) = normalized(factor.to_bits());
            let (den, de) = normalized(denominator.to_bits());
            let (product, product_e) =
                normalized((f32::from_bits(unit(peak)) * f32::from_bits(unit(factor))).to_bits());
            let (quotient, quotient_e) = normalized(strict_ratio(unit(product), unit(den)));
            (quotient, pe + fe - de + product_e + quotient_e)
        }
        let recover = |(sig, exp): (u32, i32)| f64::from(sig) * 2.0_f64.powi(exp - 23);
        let factor = f32::from_bits(1);
        let den = 1e-12;
        let small = recover(represented(0.125, factor, den));
        let large = recover(represented(0.375, factor, den));
        assert_eq!(0.125 * factor, 0.0);
        assert!(small > 0.0 && large > small);
        let scaled = (small / large) as f32;
        // The intermediate normalized quotient is still binary32; the
        // final guarded rescale may differ from fp64 by one float ULP.
        assert!((scaled.to_bits() as i32 - (1.0_f32 / 3.0).to_bits() as i32).abs() <= 1);
        // Both nearest adjacent f32 ratios map to the same exact fixture
        // ticket interval after the reserved uniform support.
        for value in [scaled, 1.0_f32 / 3.0] {
            let lower = value.to_bits() & 0x7f_ffff | 0x80_0000;
            let aligned = (lower + 2) >> 2;
            let mass = (1 << 20)
                + ((u64::from(aligned) * (7 << 21) + u64::from(aligned + 0x80_0000) / 2)
                    / u64::from(aligned + 0x80_0000)) as u32;
            assert_eq!(mass, 4_718_592);
        }
        let extreme = recover(represented(2.0, f32::MAX, 0.25));
        assert_eq!(extreme, 8.0 * f64::from(f32::MAX));
        assert!(extreme.is_finite() && extreme > f64::from(f32::MAX));
    }

    #[test]
    fn exact_subnormal_ties_and_exceptional_inputs() {
        let two = 2.0_f32.to_bits();
        for (a, out) in [
            (1, 0),
            (2, 1),
            (3, 2),
            (4, 2),
            (5, 2),
            (7, 4),
            (0x00ff_ffff, 0x80_0000),
        ] {
            assert_eq!(strict_ratio(a, two), out);
        }
        for (a, b) in [
            (0, 0),
            (0x3f80_0000, 0),
            (0x7f80_0000, 1),
            (0xbf80_0000, 1),
            (1, 0xff80_0000),
        ] {
            assert!(f32::from_bits(strict_ratio(a, b)).is_nan());
        }
    }

    #[test]
    fn exact_division_across_all_biased_exponents_and_extreme_mantissas() {
        for a_exp in 0..255 {
            for b_exp in 0..255 {
                for (a_frac, b_frac) in [
                    (1, 3),
                    (0x3f_ffff, 0x7f_ffff),
                    (0x7f_ffff, 1),
                    (0x7f_fffe, 0x7f_ffff),
                ] {
                    assert_native((a_exp << 23) | a_frac, (b_exp << 23) | b_frac);
                }
            }
        }
    }
}
