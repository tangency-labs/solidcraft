// Bounded standalone finite-emitter proposal. Not enabled by the renderer.
const LIGHT_TICKET_COUNT: u32 = 16777216u;
const LIGHT_TICKET_CAPACITY: u32 = 16u;
struct LightTicketTable {
    end: array<u32, 16>,
    count: u32,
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

fn light_ticket_table(weights: array<f32, 16>, count: u32) -> LightTicketTable {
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
        table.end[i] = (i + 1u) * minimum + light_ticket_ratio(prefix[i], variable_mass, total);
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
