//! Generate deterministic packed-Studio receiver and sampler replay vectors.
//! rustc --edition 2024 -O finite_light_native_vectors.rs
//! Run with stdout redirected to a .tsv file. Pass --boundaries for the
//! first and last ticket of every CDF interval using production RNG states. 'studio' rows carry exact
//! 1024-byte LE payloads (no GGX LUT); 'query' rows carry ray/receiver inputs
//! and expected 24-bit tickets. Fields are hex, except fixture labels/count.
//! No shader edit or GPU execution is performed by this generator.
#[allow(dead_code)]
#[path = "finite_light_proposal.rs"]
mod proposal;
use proposal::{PreparedSources, select_from_draw};
use std::fmt::Write as _;
use std::io::{self, Write};

const DRAWS: f32 = (1 << 24) as f32;

// Match the production WGSL separate stream for direct illumination.
fn direct_stream(transport_state: u32) -> u32 {
    let v = transport_state ^ 0x4c494748;
    let a = (v ^ (v >> 16)).wrapping_mul(0x7feb352d);
    let b = (a ^ (a >> 15)).wrapping_mul(0x846ca68b);
    b ^ (b >> 16)
}

fn next_ticket(state: &mut u32) -> u32 {
    *state = state.wrapping_mul(747796405).wrapping_add(2891336453);
    let word = ((*state >> ((*state >> 28) + 4)) ^ *state).wrapping_mul(277803737);
    ((word >> 22) ^ word) >> 8
}

// Construct a genuine transport state whose existing first direct-stream
// draw is a requested CDF endpoint. No RNG substitution on the GPU: each
// mapping below reverses one bijection already used by the production PCG.
fn undo_xorshift(word: u32, shift: u32) -> u32 {
    let mut unshifted = word;
    let mut k = shift;
    while k < 32 {
        unshifted ^= word >> k;
        k += shift;
    }
    unshifted
}

const fn invert_odd(word: u32) -> u32 {
    let mut inv = 1u32;
    let mut rounds = 0;
    while rounds < 5 {
        // Newton refinement doubles the correctly inverted low bits.
        inv = inv.wrapping_mul(2u32.wrapping_sub(word.wrapping_mul(inv)));
        rounds += 1;
    }
    inv
}

fn transport_for_ticket(ticket: u32) -> u32 {
    assert!(ticket < (1 << 24));
    let after_xor = ticket << 8; // fix unused low eight bits deterministically
    let word = undo_xorshift(after_xor, 22).wrapping_mul(invert_odd(277803737));
    // The top nibble is unchanged by XOR with a shift of 4 or more.
    let state_after_advance = undo_xorshift(word, (word >> 28) + 4);
    let initial_direct = state_after_advance
        .wrapping_sub(2891336453)
        .wrapping_mul(invert_odd(747796405));
    let b = undo_xorshift(initial_direct, 16).wrapping_mul(invert_odd(0x846ca68b));
    let a = undo_xorshift(b, 15).wrapping_mul(invert_odd(0x7feb352d));
    undo_xorshift(a, 16) ^ 0x4c494748
}

fn scene(rig: usize) -> ([u8; 1024], usize) {
    // Core Studio records: xyz/area, RGB/area-MIS flag, axis/min²,
    // and second axis or punctual reference/cone/spot flag.
    let panel = [
        2., 3., 8., 24., 1., 0.3, 0.2, 1., 2., 0., 0., 0., 0., 3., 0., 0.,
    ];
    let point = [
        -3., 0., 1., 0., 2., 1., 0.4, 0., 0., 0., 1., 0.25, 4., 0., 1., 0.,
    ];
    let spot = [
        4., 2., 3., 0., 5., 1., 1., 0., 0., 0., -1., 1., 9., 0.5, 0.9, 1.,
    ];
    let mut lights = [point; 16];
    let count = match rig {
        0 => {
            lights[..3].copy_from_slice(&[panel, point, spot]);
            3
        }
        1 => {
            for (i, light) in lights.iter_mut().enumerate() {
                *light = [spot, panel, point][i % 3];
                light[0] += 3. * i as f32;
                light[4] = if i % 4 == 0 {
                    0.
                } else {
                    2.0_f32.powi(3 * i as i32 - 40)
                };
                light[5..7].fill(0.);
            }
            16
        }
        // Extrema cases localize differences between native float proxy
        // arithmetic and guarded f64 CPU preparation. Not claimed parity.
        2 => {
            lights[0][4..7].fill(0.125);
            lights[1][4..7].fill(0.375);
            let least = f32::from_bits(1);
            for light in &mut lights[..2] {
                light[11..13].fill(least);
            }
            2
        }
        3 => {
            lights[0][12] = f32::MAX;
            1
        }
        _ => unreachable!(),
    };
    let mut out = [0; 1024];
    for (light, record) in lights[..count].iter().zip(out.chunks_exact_mut(64)) {
        for (f, dst) in light.iter().zip(record.chunks_exact_mut(4)) {
            dst.copy_from_slice(&f.to_le_bytes());
        }
    }
    (out, count)
}

fn vectors(mut out: impl Write, boundaries: bool) -> io::Result<usize> {
    writeln!(out, "# finite-light-native-vectors/v1")?;
    writeln!(out, "# studio: tier,rig,count,packed_bytes_le")?;
    writeln!(
        out,
        "# query: tier,rig,receiver_xyz_bits,transport_state,initial_direct_state,selection_ticket,source,mass,next_u24,next_v24,ordered_proxy_bits"
    )?;
    let mut count_out = 0;
    for rig in 0..4 {
        let tier = if rig < 2 { "ordinary" } else { "stress" };
        let (raw, count) = scene(rig);
        let packed = raw.iter().fold(String::with_capacity(2048), |mut s, b| {
            write!(s, "{b:02x}").unwrap();
            s
        });
        writeln!(out, "studio\t{tier}\t{rig}\t{count}\t{packed}")?;
        let prep = PreparedSources::from_studio(&raw, count).unwrap();
        for x in -2..=2 {
            for y in -2..=2 {
                let p = [x as f32 * 0.75 - 3., y as f32 * 0.25, 1.];
                let table = prep.proposal(p).unwrap();
                let proxies = prep.proxies(p).unwrap();
                let proxy_bits = proxies[..count]
                    .iter()
                    .map(|f| format!("{:08x}", f.to_bits()))
                    .collect::<Vec<_>>()
                    .join(",");
                let mut states = vec![0_u32, 1, 0xdeadbeef, 0xffffffff, (x * 7 + y) as u32];
                if boundaries {
                    let mut begin = 0u32;
                    for i in 0..count {
                        let end = begin + table.mass(i).unwrap();
                        let first = transport_for_ticket(begin);
                        let last = transport_for_ticket(end - 1);
                        debug_assert_eq!(next_ticket(&mut direct_stream(first)), begin);
                        debug_assert_eq!(next_ticket(&mut direct_stream(last)), end - 1);
                        states.extend([first, last]);
                        begin = end;
                    }
                    assert_eq!(begin, 1 << 24);
                }
                for transport in states {
                    let direct = direct_stream(transport);
                    let mut state = direct;
                    let select = next_ticket(&mut state);
                    let chosen = select_from_draw(&table, select as f32 / DRAWS).unwrap();
                    let next_u = next_ticket(&mut state);
                    let next_v = next_ticket(&mut state);
                    writeln!(
                        out,
                        "query\t{tier}\t{rig}\t{:08x},{:08x},{:08x}\t{transport:08x}\t{direct:08x}\t{select:06x}\t{:x}\t{:x}\t{next_u:06x}\t{next_v:06x}\t{proxy_bits}",
                        p[0].to_bits(),
                        p[1].to_bits(),
                        p[2].to_bits(),
                        chosen.source,
                        chosen.tickets
                    )?;
                    count_out += 1;
                }
            }
        }
    }
    Ok(count_out)
}

fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let boundaries = match args.next().as_deref() {
        None => false,
        Some("--boundaries") if args.next().is_none() => true,
        _ => return Err(io::Error::other("expected no arguments or --boundaries")),
    };
    vectors(io::stdout().lock(), boundaries)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_rng_can_target_every_ticket_without_extra_draws() {
        for ticket in 0..1 << 24 {
            let transport = transport_for_ticket(ticket);
            let mut rng = direct_stream(transport);
            assert_eq!(next_ticket(&mut rng), ticket);
        }
    }

    #[test]
    fn boundary_mode_contains_both_endpoints_of_every_interval() {
        let mut output = Vec::new();
        assert_eq!(vectors(&mut output, true).unwrap(), 1600);
        let text = String::from_utf8(output).unwrap();
        let mut rows = text.lines().filter(|l| l.starts_with("query\t"));
        let hex = |s: &str| u32::from_str_radix(s, 16).unwrap();
        for rig in 0..4 {
            let (_, count) = scene(rig);
            for _receiver in 0..25 {
                for _base in 0..5 {
                    rows.next().unwrap();
                }
                let mut start = 0;
                for i in 0..count as u32 {
                    let first = rows.next().unwrap().split('\t').collect::<Vec<_>>();
                    let last = rows.next().unwrap().split('\t').collect::<Vec<_>>();
                    let mass = hex(first[8]);
                    assert_eq!(
                        (hex(first[6]), hex(first[7]), mass),
                        (start, i, hex(last[8]))
                    );
                    assert_eq!((hex(last[6]), hex(last[7])), (start + mass - 1, i));
                    start += mass;
                }
                assert_eq!(start, 1 << 24);
            }
        }
        assert!(rows.next().is_none());
    }

    #[test]
    fn replay_schema_is_deterministic_with_finite_support() {
        let mut a = Vec::new();
        let mut b = Vec::new();
        assert_eq!(vectors(&mut a, false).unwrap(), 500);
        assert_eq!(vectors(&mut b, false).unwrap(), 500);
        assert_eq!(a, b);
        let txt = String::from_utf8(a).unwrap();
        let query = txt
            .lines()
            .filter(|l| l.starts_with("query\t"))
            .collect::<Vec<_>>();
        let mut studios = 0;
        for l in txt.lines().filter(|l| l.starts_with("studio\t")) {
            assert_eq!(l.split('\t').last().unwrap().len(), 2048);
            studios += 1;
        }
        assert_eq!(studios, 4);
        assert_eq!(query.len(), 500);
        let hex = |s: &str| u32::from_str_radix(s, 16).unwrap();
        for l in query {
            let f = l.split('\t').collect::<Vec<_>>();
            assert_eq!(f.len(), 12);
            let rig: usize = f[2].parse().unwrap();
            let n = scene(rig).1;
            let source = hex(f[7]) as usize;
            assert!(source < n);
            assert!(hex(f[8]) >= (1 << 24) / (8 * n as u32));
            assert_eq!(f[11].split(',').count(), n);
            assert_eq!(
                proposal::ticket_from_draw(hex(f[6]) as f32 / DRAWS),
                Some(hex(f[6]))
            );
            let mut rng = direct_stream(hex(f[4]));
            assert_eq!(rng, hex(f[5]));
            assert_eq!(
                [
                    next_ticket(&mut rng),
                    next_ticket(&mut rng),
                    next_ticket(&mut rng)
                ],
                [hex(f[6]), hex(f[9]), hex(f[10])]
            );
        }
    }
}
