//! CPU prototype for preparing receiver-dependent finite-light proposals once
//! per packed Studio snapshot. No renderer or default changes.
//! rustc --edition 2024 --test -O finite_light_proposal.rs
#[path = "finite_light_tickets.rs"]
mod finite_light_tickets;
use finite_light_tickets::LightTickets;

const MAX_LIGHTS: usize = 16;
const STRIDE: usize = 64;

#[derive(Clone, Copy, Default)]
struct Source {
    center: [f32; 3],
    numerator: f64,
    area_term: f32,
    minimum: f32,
}

/// Bound to one ordered Studio snapshot. Light/source edits or reordering
/// require a new instance; camera or geometry edits don't mutate the table.
/// Only proxy-affecting fields are retained. The final estimator still needs
/// the original emitter, real visibility and its conditional sampling PDF.
pub struct PreparedSources {
    sources: [Source; MAX_LIGHTS],
    count: usize,
}

impl PreparedSources {
    /// Source count is explicit: all-black lights are not padding.
    /// Input starts with the 16 64-byte Studio light records; the energy LUT
    /// suffix is independent and ignored. Only fields read by the proposal
    /// are checked here; this is not a replacement for full Studio validation.
    pub fn from_studio(studio: &[u8], count: usize) -> Option<Self> {
        if !(1..=MAX_LIGHTS).contains(&count) || studio.len() < STRIDE * MAX_LIGHTS {
            return None;
        }
        let mut sources = [Source::default(); MAX_LIGHTS];
        for (src, light) in sources
            .iter_mut()
            .zip(studio.chunks_exact(STRIDE))
            .take(count)
        {
            let at = |i: usize| f32::from_le_bytes(light[i * 4..i * 4 + 4].try_into().unwrap());
            let center = [at(0), at(1), at(2)];
            let area = at(3);
            let rgb = [at(4), at(5), at(6)];
            if !center.iter().all(|v| v.is_finite() && v.abs() <= 10_000.0)
                || !rgb.iter().all(|v| (0.0..=10_000.0).contains(v))
                || !(area == 0.0 || (0.000001..=1.0e8).contains(&area))
            {
                return None;
            }

            let peak = rgb.into_iter().fold(0., f32::max);
            let (factor, minimum) = if area > 0.0 {
                (area, 1e-12)
            } else {
                let (reference, minimum) = (at(12), at(11));
                if !reference.is_finite() || !(minimum > 0.0 && reference >= minimum) {
                    return None;
                }
                (reference, minimum.max(1e-12))
            };
            let product = peak * factor;
            *src = Source {
                center,
                // Preserve ordinary float32 rounding, recovering only overflow.
                numerator: if product.is_finite() {
                    f64::from(product)
                } else {
                    f64::from(peak) * f64::from(factor)
                },
                area_term: 0.25 * area,
                minimum,
            };
        }
        Some(Self { sources, count })
    }

    /// Recompute only receiver-dependent weights, then use their *actual*
    /// discrete ticket masses. Uniform support handles visibility extremes;
    /// this prototype intentionally excludes the legacy occlusion hint.
    pub fn proposal(&self, receiver: [f32; 3]) -> Option<LightTickets> {
        if !receiver.iter().all(|v| v.is_finite()) {
            return None;
        }
        let mut weights = [0.; MAX_LIGHTS];
        let mut largest: f64 = 0.;
        for (weight, src) in weights.iter_mut().zip(&self.sources).take(self.count) {
            let [dx, dy, dz] = std::array::from_fn(|i| src.center[i] - receiver[i]);
            let d2 = dx * dx + dy * dy + dz * dz + src.area_term;
            *weight = if d2.is_finite() {
                src.numerator / f64::from(d2.max(src.minimum))
            } else {
                let d = |i: usize| f64::from(src.center[i]) - f64::from(receiver[i]);
                let distance =
                    d(0).powi(2) + d(1).powi(2) + d(2).powi(2) + f64::from(src.area_term);
                src.numerator / distance.max(f64::from(src.minimum))
            };
            largest = largest.max(*weight);
        }

        let mut proxies = [0.; MAX_LIGHTS];
        // Scaling before rounding prevents overflow and preserves useful
        // relative weights. Scale an all-subnormal range as well.
        let scale = if largest > f64::from(f32::MAX)
            || (largest > 0.0 && largest < f64::from(f32::MIN_POSITIVE))
        {
            largest
        } else {
            1.0
        };
        for (proxy, weight) in proxies.iter_mut().zip(weights) {
            *proxy = (weight / scale) as f32;
        }
        LightTickets::from_binary_proxies(&proxies[..self.count])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const TICKETS: u32 = 1 << 24;

    fn studio(lights: &[[f32; 16]]) -> [u8; STRIDE * MAX_LIGHTS] {
        let mut out = [0; STRIDE * MAX_LIGHTS];
        for (light, bytes) in lights.iter().zip(out.chunks_exact_mut(STRIDE)) {
            for (f, dst) in light.iter().zip(bytes.chunks_exact_mut(4)) {
                dst.copy_from_slice(&f.to_le_bytes());
            }
        }
        out
    }

    fn emitters() -> [[f32; 16]; 3] {
        [
            // Rectangle, point, and spotlight. Last fields on the spotlight
            // describe its cone, not part of this proposal's weight.
            [
                1., 2., 8., 24., 0.7, 1., 0.2, 1., 2., 0., 0., 0., 0., 3., 0., 0.,
            ],
            [
                -3., 0., 1., 0., 2., 1., 0.4, 0., 0., 0., 1., 0.25, 4., 0., 1., 0.,
            ],
            [
                4., 2., 3., 0., 5., 1., 1., 0., 0., 0., -1., 1., 9., 0.5, 0.9, 1.,
            ],
        ]
    }

    fn masses(cdf: &LightTickets, n: usize) -> Vec<u32> {
        (0..n).map(|i| cdf.mass(i).unwrap()).collect()
    }

    #[test]
    fn actual_layout_matches_per_receiver_unhoisted_proxies() {
        let lights = emitters();
        let prep = PreparedSources::from_studio(&studio(&lights), lights.len()).unwrap();
        for x in -12..=12 {
            for y in -12..=12 {
                for z in -2..=2 {
                    let p = [x as f32 * 0.3, y as f32 * 0.3, z as f32 * 0.5];
                    let raw = lights.map(|e| {
                        let [x, y, z] = std::array::from_fn(|i| e[i] - p[i]);
                        let geo = (x * x + y * y + z * z + 0.25 * e[3]).max(1e-12);
                        let peak = e[4].max(e[5].max(e[6]));
                        if e[3] > 0.0 {
                            peak * e[3] / geo
                        } else {
                            peak * e[12] / geo.max(e[11])
                        }
                    });
                    let measured = prep.proposal(p).unwrap();
                    let reference = LightTickets::from_binary_proxies(&raw).unwrap();
                    let intervals = masses(&measured, lights.len());
                    assert_eq!(intervals, masses(&reference, lights.len()));
                    assert_eq!(intervals.iter().sum::<u32>(), TICKETS);
                }
            }
        }
    }

    #[test]
    fn ordered_snapshot_preserves_black_sources_and_rebuilds_after_light_edits() {
        let mut lights = emitters();
        let p = [-3., 0., 1.];
        let original = PreparedSources::from_studio(&studio(&lights), 3).unwrap();
        let before = masses(&original.proposal(p).unwrap(), 3);
        lights[1][4..7].fill(0.0);
        lights.swap(0, 1);
        let rebuilt = PreparedSources::from_studio(&studio(&lights), 3).unwrap();
        let after = masses(&rebuilt.proposal(p).unwrap(), 3);
        assert!(before[1] > before[0]);
        assert_eq!(after[0], TICKETS / (8 * 3));
        assert_eq!(before, masses(&original.proposal(p).unwrap(), 3));
        assert_ne!(before, after);
    }

    #[test]
    fn finite_extremes_keep_support_and_invalid_inputs_refuse() {
        let mut lights = emitters();
        lights[1][12] = f32::MAX;
        let bytes = studio(&lights);
        assert!(PreparedSources::from_studio(&bytes, 0).is_none());
        assert!(PreparedSources::from_studio(&bytes, 17).is_none());
        assert!(PreparedSources::from_studio(&bytes[..1000], 3).is_none());
        let prep = PreparedSources::from_studio(&bytes, 3).unwrap();
        for coord in [-3.0, f32::MAX] {
            let cdf = prep.proposal([coord, 0.0, 1.0]).unwrap();
            let intervals = masses(&cdf, 3);
            assert_eq!(intervals.iter().sum::<u32>(), TICKETS);
            assert!(intervals.iter().all(|&n| n >= TICKETS / (8 * 3)));
            assert!(intervals[1] > intervals[0]);
            let start = intervals[0];
            assert_eq!(
                cdf.sample(start),
                Some((1, TICKETS as f32 / intervals[1] as f32))
            );
        }
        assert!(prep.proposal([f32::NAN, 0.0, 0.0]).is_none());
        lights[1][11] = 0.0;
        assert!(PreparedSources::from_studio(&studio(&lights), 3).is_none());
    }
}
