// Diagnostic correctly rounded nonnegative binary32 division with integer
// operands. Keeping raw f32 bit patterns in the computation avoids hardware
// divide rounding and subnormal input/result flush. This does not undo
// previous float overflow or underflow while producing the input operands.
struct RatioBinary32 { sig: u32, exp: i32 }

fn ratio_normalized(raw: u32) -> RatioBinary32 {
    let exponent = (raw >> 23u) & 255u;
    var significand = raw & 0x7fffffu;
    if exponent != 0u {
        return RatioBinary32(significand | 0x800000u, i32(exponent) - 127);
    }
    var e = -126;
    // The caller has rejected zero, so this requires at most 23 shifts.
    while significand < 0x800000u {
        significand <<= 1u;
        e -= 1;
    }
    return RatioBinary32(significand, e);
}

fn finite_light_strict_ratio(numerator: f32, denominator: f32) -> f32 {
    let a = bitcast<u32>(numerator);
    let b = bitcast<u32>(denominator);
    // Keep unavailable proxy input fail-closed in the exact-ticket table.
    if (a & 0x7fffffffu) >= 0x7f800000u ||
       b == 0u || b >= 0x7f800000u || a > 0x80000000u {
        return bitcast<f32>(0x7fc00000u);
    }
    if (a & 0x7fffffffu) == 0u { return 0.0; }
    let top = ratio_normalized(a);
    let bottom = ratio_normalized(b);
    var n = top.sig;
    let d = bottom.sig;
    var e = top.exp - bottom.exp;
    if n < d { n <<= 1u; e -= 1; }
    if e > 127 { return bitcast<f32>(0x7f800000u); }
    if e < -150 { return 0.0; }
    if e == -150 {
        // Exactly half the smallest subnormal rounds to even zero.
        return bitcast<f32>(select(0u, 1u, n > d));
    }
    let digits = select(u32(e + 149), 23u, e >= -126);
    var q = 1u;
    var r = n - d;
    for (var k = 0u; k < digits; k++) {
        r <<= 1u;
        q <<= 1u;
        if r >= d { r -= d; q |= 1u; }
    }
    if 2u*r > d || (2u*r == d && (q & 1u) != 0u) { q += 1u; }
    if e < -126 {
        // This naturally rounds the largest subnormal into the smallest normal.
        return bitcast<f32>(q);
    }
    if q == 0x1000000u { q >>= 1u; e += 1; }
    if e > 127 { return bitcast<f32>(0x7f800000u); }
    return bitcast<f32>((u32(e + 127) << 23u) | (q & 0x7fffffu));
}
