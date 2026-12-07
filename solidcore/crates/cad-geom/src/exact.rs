//! Exact sign tests on doubles: integer arithmetic on their significands, no rounding.

/// The significand and the binary exponent of a finite double: `value = significand * 2^exponent`
/// (the sign left out).
#[must_use]
pub fn significand_exponent(value: f64) -> (u64, i32) {
    let bits = value.to_bits();
    let fraction = bits & ((1_u64 << 52) - 1);
    let exponent = ((bits >> 52) & 0x7ff) as i32;
    if exponent == 0 {
        (fraction, -1074)
    } else {
        (fraction | (1_u64 << 52), exponent - 1075)
    }
}

/// The exact sign of `a1 * b1 - a2 * b2`: -1, 0 or 1, with the products compared exactly (they
/// need not fit in a double). `None` for a number that is not finite.
#[must_use]
pub fn diff_products_sign(a1: f64, b1: f64, a2: f64, b2: f64) -> Option<i32> {
    fn product_key(a: f64, b: f64) -> (i32, (i32, u128)) {
        let (sa, ea) = significand_exponent(a);
        let (sb, eb) = significand_exponent(b);
        let product = u128::from(sa) * u128::from(sb);
        if product == 0 {
            return (0, (0, 0));
        }
        let sign = if a.is_sign_negative() == b.is_sign_negative() {
            1
        } else {
            -1
        };
        // Nonzero u128 has 0..=127 leading zeros, so the shift cannot overflow.
        let shift = product.leading_zeros();
        (sign, (ea + eb + 127 - shift as i32, product << shift))
    }

    if ![a1, b1, a2, b2].into_iter().all(f64::is_finite) {
        return None;
    }

    let (s1, p1) = product_key(a1, b1);
    let (s2, p2) = product_key(a2, b2);
    Some(match s1.cmp(&s2) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Greater => 1,
        std::cmp::Ordering::Equal => match p1.cmp(&p2) {
            std::cmp::Ordering::Less => -s1,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => s1,
        },
    })
}
