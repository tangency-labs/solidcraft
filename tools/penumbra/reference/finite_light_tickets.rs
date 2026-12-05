//! Discrete finite-emitter proposal reference for Penumbra's 24-bit RNG.
//! Compile with: rustc --edition 2024 --test -O finite_light_tickets.rs
//! No scene, GPU or renderer state; not a shader/default change.

const TICKETS: u32 = 1 << 24;
const MAX_EMITTERS: usize = 16;

#[derive(Clone, Debug)]
pub struct LightTickets {
    end: [u32; MAX_EMITTERS],
    n: usize,
}

impl LightTickets {
    /// Build a categorical distribution with about 1/8 uniform support and
    /// the remaining mass proportional to finite, nonnegative light proxies.
    /// Normalize before summing to prevent finite proxies overflowing.
    /// Returns None for malformed inputs, never a partial CDF.
    pub fn from_proxies(proxy: &[f32]) -> Option<Self> {
        if proxy.is_empty()
            || proxy.len() > MAX_EMITTERS
            || proxy.iter().any(|x| !x.is_finite() || *x < 0.0)
        {
            return None;
        }
        let n = proxy.len();
        let k = u32::try_from(n).ok()?;
        let mut end = [0; MAX_EMITTERS];
        let largest = proxy.iter().copied().fold(0., f32::max);
        if largest == 0. {
            for (i, dst) in end.iter_mut().take(n).enumerate() {
                *dst = (i as u32 + 1) * TICKETS / k;
            }
        } else {
            let floor = TICKETS / (8 * k);
            let budget = TICKETS - floor * k;
            let mut prefix = [0.; MAX_EMITTERS];
            let mut total = 0.0;
            for (i, v) in proxy.iter().enumerate() {
                total += *v / largest;
                prefix[i] = total;
            }
            // Keep each interval's baseline integer support even if a weighted
            // increment collapses to zero in float32. Last prefix is exact.
            for (i, dst) in end.iter_mut().take(n).enumerate() {
                let ui = i as u32 + 1;
                let weighted = if ui == k {
                    budget
                } else {
                    ((prefix[i] / total) * budget as f32).round() as u32
                };
                *dst = ui * floor + weighted.min(budget);
            }
        }
        Some(Self { end, n })
    }

    /// Common-exponent, integer CDF variant for exact cross-device replay.
    /// The uniform fraction is reserved first. The exact weighted ticket
    /// prefix is rounded to the closest ticket with ties going upward.
    pub fn from_binary_proxies(proxy: &[f32]) -> Option<Self> {
        if proxy.is_empty() || proxy.len() > MAX_EMITTERS {
            return None;
        }
        let n = proxy.len();
        let k = u32::try_from(n).ok()?;
        let bits: Vec<u32> = proxy.iter().map(|x| x.to_bits()).collect();
        if bits
            .iter()
            .any(|&v| (v & 0x7fff_ffff) > 0x7f7f_ffff || (v >> 31 == 1 && (v & 0x7fff_ffff) != 0))
        {
            return None;
        }
        let max_exp = bits.iter().map(|v| (v >> 23 & 0xff).max(1)).max()?;
        let weights = bits
            .iter()
            .map(|raw| {
                let exponent = raw >> 23 & 0xff;
                let significand = (raw & 0x007f_ffff) | if exponent == 0 { 0 } else { 0x0080_0000 };
                let shift = max_exp - exponent.max(1);
                if shift > 24 {
                    0
                } else if shift == 0 {
                    significand
                } else {
                    (significand + (1 << (shift - 1))) >> shift
                }
            })
            .collect::<Vec<_>>();
        let mut end = [0; MAX_EMITTERS];
        let total: u32 = weights.iter().sum();
        if total == 0 {
            for (i, dst) in end.iter_mut().take(n).enumerate() {
                *dst = (i as u32 + 1) * TICKETS / k;
            }
        } else {
            let floor = TICKETS / (8 * k);
            let budget = TICKETS - floor * k;
            let mut prefix = 0u32;
            for (i, dst) in end.iter_mut().take(n).enumerate() {
                prefix += weights[i];
                let numerator = u64::from(prefix) * u64::from(budget) + u64::from(total / 2);
                *dst = (i as u32 + 1) * floor + (numerator / u64::from(total)) as u32;
            }
        }
        Some(Self { end, n })
    }

    pub fn mass(&self, light: usize) -> Option<u32> {
        (light < self.n).then(|| self.end[light] - if light == 0 { 0 } else { self.end[light - 1] })
    }

    /// The ticket is the exact unbiased integer grid used for the PCG draw;
    /// never clamp a bad ticket into the last light.
    pub fn sample(&self, ticket: u32) -> Option<(usize, f32)> {
        if ticket >= TICKETS {
            return None;
        }
        let light = self.end[..self.n].partition_point(|&e| e <= ticket);
        Some((light, TICKETS as f32 / self.mass(light)? as f32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Exact interval count from today's float-based shader (random is
    // integer/2^24); ceil maps its strict draw<cdf to a ticket count.
    fn legacy(proxy: &[f32]) -> Vec<(u32, f32)> {
        let n = proxy.len();
        let total: f32 = proxy.iter().sum();
        let base = 0.125 / n as f32;
        let scale = 0.875 / total;
        let mut cdf = 0.;
        let mut prev = 0;
        proxy
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let proposed = base + scale * v;
                cdf += proposed;
                let end = if i + 1 == n {
                    TICKETS
                } else {
                    (cdf * TICKETS as f32).ceil() as u32
                };
                let mass = end - prev;
                prev = end;
                (mass, 1. / proposed)
            })
            .collect()
    }

    fn assert_support(table: &LightTickets) {
        let mut offset = 0;
        for i in 0..table.n {
            let m = table.mass(i).unwrap();
            assert!(m >= TICKETS / (8 * table.n as u32));
            for ticket in [offset, offset + m - 1] {
                assert_eq!(table.sample(ticket), Some((i, TICKETS as f32 / m as f32)));
            }
            offset += m;
        }
        assert_eq!(offset, TICKETS);
        assert!(table.sample(TICKETS).is_none());
        assert!(table.mass(table.n).is_none());
    }

    #[test]
    fn exact_partition_and_rounded_reciprocal_match_on_full_ticket_space() {
        let p = [1., 6., 0.002, 0., 2.8, 1100., 0.3, 0.4, 0.5, 0.6, 0.7, 0.8];
        let table = LightTickets::from_proxies(&p).unwrap();
        assert_support(&table);
        let mut counts = [0u32; MAX_EMITTERS];
        for ticket in 0..TICKETS {
            let (i, _) = table.sample(ticket).unwrap();
            counts[i] += 1;
        }
        assert!((0..p.len()).all(|i| table.mass(i) == Some(counts[i])));
    }

    #[test]
    fn finite_proxies_that_overflow_a_raw_sum_keep_probability_and_support() {
        let proxy = [f32::MAX, f32::MAX, 0., 0., f32::MIN_POSITIVE];
        assert!(!proxy.iter().sum::<f32>().is_finite());
        let table = LightTickets::from_proxies(&proxy).unwrap();
        assert_support(&table);
        assert!(table.mass(0).unwrap().abs_diff(table.mass(1).unwrap()) <= 1);
        assert!(table.mass(0).unwrap() > TICKETS / 3);
        assert_eq!(table.mass(2), Some(TICKETS / 40));
        assert_eq!(table.mass(4), Some(TICKETS / 40));
    }

    #[test]
    fn supported_zero_proxies_and_dark_only_use_nonempty_intervals() {
        for n in 1..=MAX_EMITTERS {
            let mut p = vec![0.; n];
            assert_support(&LightTickets::from_proxies(&p).unwrap());
            p[n - 1] = f32::MIN_POSITIVE;
            assert_support(&LightTickets::from_proxies(&p).unwrap());
        }
    }

    #[test]
    fn rejects_invalid_proxy_sets_instead_of_manufacturing_an_estimator() {
        assert!(LightTickets::from_proxies(&[]).is_none());
        assert!(LightTickets::from_proxies(&[1.; MAX_EMITTERS + 1]).is_none());
        for v in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN, -1.] {
            assert!(LightTickets::from_proxies(&[1., v]).is_none());
        }
    }

    #[test]
    fn isolated_dim_light_weight_does_not_inherit_legacy_cdf_roundoff() {
        let p = [1., 6., 0.002, 0., 2.8, 1100., 0.3, 0.4, 0.5, 0.6, 0.7, 0.8];
        let table = LightTickets::from_proxies(&p).unwrap();
        let old = legacy(&p);
        let worst_error = |rows: &[(u32, f32)]| {
            rows.iter()
                .map(|&(mass, inv)| {
                    ((f64::from(mass) / f64::from(TICKETS)) * f64::from(inv) - 1.).abs()
                })
                .fold(0., f64::max)
        };
        let mut current = Vec::new();
        let mut start = 0;
        for i in 0..p.len() {
            let mass = table.mass(i).unwrap();
            current.push((mass, table.sample(start).unwrap().1));
            start += mass;
        }
        let (old_err, current_err) = (worst_error(&old), worst_error(&current));
        println!(
            "single-light expected unit estimator worst error, f32 CDF={old_err:.12}, exact ticket={current_err:.12}"
        );
        assert!(old_err > 1e-6);
        assert!(current_err <= 6.0e-8);
    }

    #[test]
    fn exact_cross_device_binary_mixture_approximates_ideal_without_float_division() {
        let cases = [
            vec![1., 6., 0.002, 0., 2.8, 1100., 0.3, 0.4, 0.5, 0.6, 0.7, 0.8],
            vec![f32::MAX, f32::MAX, 0., f32::MIN_POSITIVE],
            vec![f32::from_bits(3), f32::from_bits(7), 0.],
            vec![
                f32::from_bits(0x700000),
                f32::MIN_POSITIVE,
                f32::from_bits(3),
                0.,
            ],
        ];
        for p in cases {
            let total = p.iter().copied().map(f64::from).sum::<f64>();
            let exact = LightTickets::from_binary_proxies(&p).unwrap();
            assert_support(&exact);
            for (i, &v) in p.iter().enumerate() {
                let desired = 0.125 / p.len() as f64 + (0.875 * f64::from(v) / total);
                let actual = f64::from(exact.mass(i).unwrap()) / f64::from(TICKETS);
                assert!(
                    (actual - desired).abs() <= 5e-7,
                    "{p:?} light {i}: {actual} vs {desired}"
                );
            }
        }
        assert!(LightTickets::from_binary_proxies(&[f32::from_bits(0x807f_ffff), 1.]).is_none());
    }

    #[test]
    fn near_equality_to_ideal_continuous_mixture_preserves_intended_allocation() {
        let mut state: u32 = 7;
        for trial in 0..512 {
            let n = trial % MAX_EMITTERS + 1;
            let p = (0..n)
                .map(|_| {
                    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    (f64::from(state >> 8) * (1. / 16777216.)).powi(5) as f32
                })
                .collect::<Vec<_>>();
            let table = LightTickets::from_proxies(&p).unwrap();
            let total = p.iter().copied().map(f64::from).sum::<f64>();
            if total == 0. {
                continue;
            }
            for (i, &v) in p.iter().enumerate() {
                let expected = 0.125 / n as f64 + (0.875 * f64::from(v) / total);
                let actual = f64::from(table.mass(i).unwrap()) / f64::from(TICKETS);
                assert!((expected - actual).abs() < 5e-7);
            }
        }
    }
}
