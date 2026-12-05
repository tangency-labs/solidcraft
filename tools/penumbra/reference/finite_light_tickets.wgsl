// Bounded standalone finite-emitter proposal. Not enabled by the renderer.
const LIGHT_TICKET_COUNT: u32 = 16777216u;
const LIGHT_TICKET_CAPACITY: u32 = 16u;
struct LightTicketTable {
    end: array<u32, 16>,
    count: u32,
    corrections: u32,
    fallbacks: u32,
}
struct LightTicketSample {
    light: u32,
    mass: u32,
    inverse_pmf: f32,
}

// Exact rounded prefix*x/total with only u32 arithmetic. prefix<=total
// and total<2^28, so the recurrence's value stays below 3*2^28.
// A native 64-bit implementation can use one multiply/divide instead.
fn light_ticket_ratio(prefix: u32, x: u32, total: u32) -> u32 {
    if prefix == total { return x; }
    var rest = 0u;
    var quotient = 0u;
    for (var b = 24u; b > 0u; b--) {
        rest = 2u * rest + select(0u, prefix, ((x >> (b - 1u)) & 1u) != 0u);
        var carry = 0u;
        if rest >= total { rest -= total; carry += 1u; }
        if rest >= total { rest -= total; carry += 1u; }
        quotient = 2u * quotient + carry;
    }
    return quotient + select(0u, 1u, rest * 2u >= total);
}

// Two words of the exact 24-bit ticket by <2^28 mass product.
// All four partial products fit in u32; only the final low word can wrap.
fn light_ticket_wide_product(a: u32, b: u32) -> vec2<u32> {
    let a0 = a & 65535u;
    let a1 = a >> 16u;
    let b0 = b & 65535u;
    let b1 = b >> 16u;
    let p0 = a0 * b0;
    let mid = a0 * b1 + a1 * b0;
    let lo = p0 + (mid << 16u);
    let hi = a1 * b1 + (mid >> 16u) + select(0u, 1u, lo < p0);
    return vec2(lo, hi);
}

fn light_ticket_wide_add(p: vec2<u32>, val: u32) -> vec2<u32> {
    let lo = p.x + val;
    return vec2(lo, p.y + select(0u, 1u, lo < p.x));
}

fn light_ticket_wide_less(a: vec2<u32>, b: vec2<u32>) -> bool {
    return a.y < b.y || (a.y == b.y && a.x < b.x);
}

// The Float32 estimate is never trusted as the output. A proposed quotient
// is accepted only if two exact products bracket the rounded numerator.
// Driver differences can change the number of corrections, not the result.
fn light_ticket_verified_seed(prefix: u32, x: u32, total: u32, seed: u32) -> vec3<u32> {
    let numerator = light_ticket_wide_add(light_ticket_wide_product(prefix, x), total / 2u);
    var candidate = min(seed, x);
    for (var corrections = 0u; corrections < 3u; corrections++) {
        let lower = light_ticket_wide_product(candidate, total);
        if light_ticket_wide_less(numerator, lower) {
            candidate -= 1u;
        } else if light_ticket_wide_less(numerator, light_ticket_wide_add(lower, total)) {
            return vec3(candidate, corrections, 0u);
        } else {
            candidate += 1u;
        }
    }
    return vec3(light_ticket_ratio(prefix, x, total), 0u, 1u);
}

fn light_ticket_verified_fast(prefix: u32, x: u32, total: u32) -> vec3<u32> {
    if prefix == 0u { return vec3(0u); }
    if prefix == total { return vec3(x, 0u, 0u); }
    let seed = u32((f32(prefix) / f32(total)) * f32(x));
    return light_ticket_verified_seed(prefix, x, total, seed);
}

fn light_ticket_table(weights: array<f32, 16>, count: u32, fast: bool) -> LightTicketTable {
    var table: LightTicketTable;
    if count == 0u || count > LIGHT_TICKET_CAPACITY { return table; }
    var biggest_bits = 0u;
    for (var i = 0u; i < count; i++) {
        let bits = bitcast<u32>(weights[i]);
        let magnitude = bits & 0x7fffffffu;
        // Classify by bits: a device may flush subnormal floats.
        if magnitude > 0x7f7fffffu || (bits != magnitude && magnitude != 0u) { return table; }
        biggest_bits = max(biggest_bits, magnitude);
    }
    table.count = count;
    if biggest_bits == 0u {
        for (var i = 0u; i < count; i++) {
            table.end[i] = ((i + 1u) * LIGHT_TICKET_COUNT) / count;
        }
        return table;
    }

    var prefix: array<u32, 16>;
    var total = 0u;
    let common_exponent = max(1u, biggest_bits >> 23u);
    for (var i = 0u; i < count; i++) {
        let bits = bitcast<u32>(weights[i]) & 0x7fffffffu;
        let exponent = bits >> 23u;
        let mantissa = (bits & 0x007fffffu) | select(0u, 0x00800000u, exponent != 0u);
        let shift = common_exponent - max(1u, exponent);
        var normalized = 0u;
        if shift == 0u {
            normalized = mantissa;
        } else if shift <= 24u {
            normalized = (mantissa + (1u << (shift - 1u))) >> shift;
        }
        total += normalized;
        prefix[i] = total;
    }
    let minimum = LIGHT_TICKET_COUNT / (8u * count);
    let variable_mass = LIGHT_TICKET_COUNT - minimum * count;
    for (var i = 0u; i < count; i++) {
        let lower = (i + 1u) * minimum;
        if fast {
            let ratio = light_ticket_verified_fast(prefix[i], variable_mass, total);
            table.end[i] = lower + ratio.x;
            table.corrections += ratio.y;
            table.fallbacks += ratio.z;
        } else {
            table.end[i] = lower + light_ticket_ratio(prefix[i], variable_mass, total);
        }
    }
    return table;
}

fn sample_light_ticket(table: LightTicketTable, ticket: u32) -> LightTicketSample {
    if ticket >= LIGHT_TICKET_COUNT { return LightTicketSample(0xffffffffu, 0u, 0.0); }
    var previous = 0u;
    for (var i = 0u; i < table.count; i++) {
        let end = table.end[i];
        if ticket < end {
            let mass = end - previous;
            return LightTicketSample(i, mass, f32(LIGHT_TICKET_COUNT) / f32(mass));
        }
        previous = end;
    }
    return LightTicketSample(0xffffffffu, 0u, 0.0);
}
