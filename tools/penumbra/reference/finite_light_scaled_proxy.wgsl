// Finite-light diagnostic: retain a binary exponent across the product and
// quotient, instead of asking the device to preserve subnormal floats or
// represent intermediate products outside the binary32 range. Normalized
// mantissas round to binary32 at each arithmetic step (not fp64 products).
fn proxy_nonnegative_bits(value: f32) -> u32 {
    let raw = bitcast<u32>(value);
    return select(raw, 0u, raw == 0x80000000u);
}

fn proxy_unit(sig: u32) -> f32 {
    return bitcast<f32>(0x3f800000u | (sig & 0x7fffffu));
}

fn proxy_product_ratio(peak_raw: u32, factor_raw: u32, denominator: f32) -> RatioBinary32 {
    let denominator_raw = bitcast<u32>(denominator);
    if peak_raw >= 0x7f800000u || factor_raw >= 0x7f800000u ||
       denominator_raw == 0u || denominator_raw >= 0x7f800000u {
        return RatioBinary32(0xffffffffu, 0);
    }
    if peak_raw == 0u || factor_raw == 0u {
        return RatioBinary32(0u, 0);
    }
    let peak = ratio_normalized(peak_raw);
    let factor = ratio_normalized(factor_raw);
    let den = ratio_normalized(denominator_raw);
    // This multiply can only round within [1,4], even for subnormal inputs.
    let product = ratio_normalized(bitcast<u32>(proxy_unit(peak.sig) * proxy_unit(factor.sig)));
    let quotient = ratio_normalized(bitcast<u32>(
        finite_light_strict_ratio(proxy_unit(product.sig), proxy_unit(den.sig))));
    return RatioBinary32(quotient.sig, peak.exp + factor.exp - den.exp + product.exp + quotient.exp);
}

fn proxy_pack(value: RatioBinary32) -> f32 {
    if value.sig == 0u { return 0.0; }
    if value.sig == 0xffffffffu { return bitcast<f32>(0x7fc00000u); }
    if value.exp > 127 { return bitcast<f32>(0x7f800000u); }
    if value.exp >= -126 {
        return bitcast<f32>((u32(value.exp + 127) << 23u) | (value.sig & 0x7fffffu));
    }
    if value.exp < -150 { return 0.0; }
    let shift = u32(-126 - value.exp);
    let q = value.sig >> shift;
    let r = value.sig & ((1u << shift) - 1u);
    let half = 1u << (shift - 1u);
    return bitcast<f32>(q + select(0u, 1u, r > half || (r == half && (q & 1u) != 0u)));
}

fn proxy_same_scale(value: RatioBinary32, maximum: RatioBinary32) -> RatioBinary32 {
    if value.sig == 0u || value.sig == 0xffffffffu {
        return value;
    }
    if maximum.exp >= -126 && maximum.exp <= 127 {
        return value;
    }
    let q = ratio_normalized(bitcast<u32>(
        finite_light_strict_ratio(proxy_unit(value.sig), proxy_unit(maximum.sig))));
    return RatioBinary32(q.sig, q.exp + value.exp - maximum.exp);
}
