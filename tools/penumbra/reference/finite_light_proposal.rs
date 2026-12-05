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

const DRAW_GRID: u32 = 1 << 24;

/// Recover the ticket from the renderer's existing PCG float draw.
/// All 24-bit tickets round-trip exactly; off-grid values are refused,
/// making accidental substitution of a differently quantized RNG visible.
pub fn ticket_from_draw(draw: f32) -> Option<u32> {
    if !(0.0..1.0).contains(&draw) {
        return None;
    }
    let scaled = draw * DRAW_GRID as f32;
    let ticket = scaled as u32;
    (scaled == ticket as f32).then_some(ticket)
}

/// Stable selection receipt: the integer mass describes what was drawn,
/// not a proxy or a separately recomputed probability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceSelection {
    pub source: usize,
    pub tickets: u32,
}

impl SourceSelection {
    /// Combine the exact source probability with conditional solid-angle
    /// densities from the *same* chosen emitter. A zero density from an
    /// unused component is normal; a zero aggregate density is not.
    /// This is for area lights, not delta/point emitters.
    pub fn inverse_area_direction_pdf(
        self,
        uniform_solid_angle_pdf: f32,
        vndf_solid_angle_pdf: f32,
        vndf_mix: f32,
    ) -> Option<f32> {
        if self.tickets == 0
            || self.tickets > DRAW_GRID
            || !(0.0..=1.0).contains(&vndf_mix)
            || [uniform_solid_angle_pdf, vndf_solid_angle_pdf]
                .iter()
                .any(|pdf| !pdf.is_finite() || *pdf < 0.0)
        {
            return None;
        }
        let mix = f64::from(vndf_mix);
        let conditional = (1.0 - mix) * f64::from(uniform_solid_angle_pdf)
            + mix * f64::from(vndf_solid_angle_pdf);
        let joint = conditional * f64::from(self.tickets) / f64::from(DRAW_GRID);
        let inverse = joint.recip() as f32;
        (inverse.is_finite() && inverse > 0.0).then_some(inverse)
    }
}

/// Given the existing draw and an already-prepared proposal, consume no
/// additional RNG dimensions and carry the selected source's actual mass.
pub fn select_from_draw(table: &LightTickets, draw: f32) -> Option<SourceSelection> {
    let (source, _) = table.sample(ticket_from_draw(draw)?)?;
    Some(SourceSelection {
        source,
        tickets: table.mass(source)?,
    })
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
                // Preserve ordinary float32 rounding. At either extreme,
                // retain the product before it overflows or loses relative
                // precision to subnormal/zero rounding.
                numerator: if product.is_normal() || peak == 0.0 {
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
        let proxies = self.proxies(receiver)?;
        LightTickets::from_binary_proxies(&proxies[..self.count])
    }

    /// The exact ordered inputs emitted to the standalone native ticket
    /// builder. Exposing them separately localizes replay mismatches.
    pub fn proxies(&self, receiver: [f32; 3]) -> Option<[f32; MAX_LIGHTS]> {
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
        Some(proxies)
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
    fn underflowed_numerators_preserve_relative_power() {
        let factor = f32::from_bits(1);
        let mut lights = [emitters()[1]; 2];
        for (light, peak) in lights.iter_mut().zip([0.125, 0.375]) {
            light[4..7].fill(peak);
            light[11..13].fill(factor);
            assert_eq!(peak * factor, 0.0);
        }
        let p = [-3.0, 0.0, 1.0];
        let cdf = PreparedSources::from_studio(&studio(&lights), 2)
            .unwrap()
            .proposal(p)
            .unwrap();
        // Both point lights have equal distance. The independently known
        // physical proxy ratio is 1:3. A 1/8 uniform mixture allocates 9:23.
        assert_eq!(masses(&cdf, 2), vec![TICKETS * 9 / 32, TICKETS * 23 / 32]);
    }

    #[test]
    fn exact_ticket_accounting_keeps_estimator_normalized_and_reduces_variance() {
        let lights = emitters();
        let receiver = [-3.0, 0.0, 1.0];
        let table = PreparedSources::from_studio(&studio(&lights), 3)
            .unwrap()
            .proposal(receiver)
            .unwrap();
        // Conditional light contributions include one occluded emitter.
        // This is a fixed quality case, not a guarantee of lower variance
        // when power and actual visibility disagree.
        let contributions = [0.01_f64, 17.0, 0.0];
        let mut total = 0.0;
        let mut weighted_second_moment = 0.0;
        let mut uniform_second_moment = 0.0;
        let mut start = 0;
        for (i, c) in contributions.into_iter().enumerate() {
            let mass = table.mass(i).unwrap();
            let pdf = f64::from(mass) / f64::from(TICKETS);
            let (selected, inverse) = table.sample(start).unwrap();
            assert_eq!(selected, i);
            let value = c * f64::from(inverse);
            total += pdf * value;
            weighted_second_moment += pdf * value * value;
            uniform_second_moment += 3.0 * c * c;
            start += mass;
        }
        assert_eq!(start, TICKETS);
        let exact_sum = contributions.into_iter().sum::<f64>();
        assert!((total - exact_sum).abs() <= exact_sum * f64::from(f32::EPSILON));
        let weighted_variance = weighted_second_moment - total * total;
        let uniform_variance = uniform_second_moment - exact_sum * exact_sum;
        assert!(weighted_variance > 0.0 && weighted_variance < 0.2 * uniform_variance);
    }

    #[test]
    fn existing_rng_draw_round_trips_every_ticket() {
        for ticket in 0..DRAW_GRID {
            let draw = ticket as f32 / DRAW_GRID as f32;
            assert_eq!(ticket_from_draw(draw), Some(ticket));
        }
        for invalid in [f32::NAN, f32::INFINITY, -0.5, 1.0, 0.5 / DRAW_GRID as f32] {
            assert_eq!(ticket_from_draw(invalid), None);
        }
    }

    #[test]
    fn source_probability_and_conditional_area_mixture_compose_once() {
        let cdf = LightTickets::from_binary_proxies(&[1.0; 4]).unwrap();
        let boundary = 0.25;
        let before = boundary - 1.0 / DRAW_GRID as f32;
        assert_eq!(select_from_draw(&cdf, before).unwrap().source, 0);
        let selected = select_from_draw(&cdf, boundary).unwrap();
        assert_eq!(
            selected,
            SourceSelection {
                source: 1,
                tickets: DRAW_GRID / 4
            }
        );
        // p(source)=1/4; conditional=(3/4)*2+(1/4)*10=4.
        assert_eq!(
            selected.inverse_area_direction_pdf(2.0, 10.0, 0.25),
            Some(1.0)
        );
        assert_eq!(
            selected.inverse_area_direction_pdf(2.0, 0.0, 0.0),
            Some(2.0)
        );
        assert_eq!(
            selected.inverse_area_direction_pdf(0.0, 2.0, 1.0),
            Some(2.0)
        );
        assert_eq!(selected.inverse_area_direction_pdf(0.0, 2.0, 0.0), None);
        assert_eq!(
            selected.inverse_area_direction_pdf(f32::NAN, 1.0, 0.5),
            None
        );
        assert_eq!(selected.inverse_area_direction_pdf(1.0, 1.0, 1.01), None);
        assert_eq!(
            selected.inverse_area_direction_pdf(f32::from_bits(1), 0.0, 0.0),
            None
        );

        // A guarded f64 composition also avoids narrowing an extremely
        // small conditional density before checking the final inverse.
        let skewed = LightTickets::from_binary_proxies(&[64.0, 1.0, 0.0]).unwrap();
        let last = select_from_draw(&skewed, 1.0 - 1.0 / DRAW_GRID as f32).unwrap();
        assert_eq!(last.source, 2);
        assert_eq!(last.tickets, DRAW_GRID / (8 * 3));
        let computed = last.inverse_area_direction_pdf(1.0, 3.0, 0.5).unwrap();
        let expected = (f64::from(DRAW_GRID) / (2.0 * f64::from(last.tickets))) as f32;
        assert_eq!(computed, expected);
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
