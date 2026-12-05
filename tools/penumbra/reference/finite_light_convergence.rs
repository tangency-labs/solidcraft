//! Matched CPU convergence control for exact finite-light source sampling.
//! rustc --edition 2024 --test -O finite_light_convergence.rs
//! Run with --nocapture for a compact metric table. This is a controlled
//! estimator experiment, not evidence about real visibility or frame times.
#[allow(dead_code)]
#[path = "finite_light_tickets.rs"]
mod finite_light_tickets;
use finite_light_tickets::LightTickets;

const TICKETS: u32 = 1 << 24;

#[derive(Clone, Copy)]
struct Emitter {
    // Two equiprobable conditional contributions (e.g. panel halves).
    conditional: [f64; 2],
}

fn next_ticket(state: &mut u32) -> u32 {
    *state = state.wrapping_mul(747796405).wrapping_add(2891336453);
    let word = ((*state >> ((*state >> 28) + 4)) ^ *state).wrapping_mul(277803737);
    ((word >> 22) ^ word) >> 8
}

fn hash_seed(input: u32) -> u32 {
    let a = (input ^ (input >> 16)).wrapping_mul(0x7feb352d);
    let b = (a ^ (a >> 15)).wrapping_mul(0x846ca68b);
    b ^ (b >> 16)
}

fn analytic(source: &LightTickets, emitters: &[Emitter]) -> (f64, f64) {
    // Both moments include the actual sampled reciprocal (binary32), not an
    // ideal infinite-precision inverse or an assumed 1/N discrete selection.
    let mut mean = 0.0;
    let mut second = 0.0;
    let mut first_ticket = 0;
    for (i, light) in emitters.iter().enumerate() {
        let mass = source.mass(i).unwrap();
        let p = f64::from(mass) / f64::from(TICKETS);
        let (chosen, inv) = source.sample(first_ticket).unwrap();
        assert_eq!(chosen, i);
        for conditional in light.conditional {
            let v = f64::from(inv) * conditional;
            mean += p * 0.5 * v;
            second += p * 0.5 * v * v;
        }
        first_ticket += mass;
    }
    assert_eq!(first_ticket, TICKETS);
    (mean, second - mean * mean)
}

#[derive(Clone, Copy, Default)]
struct Summary {
    bias: [f64; 2],
    rmse: [f64; 2],
}

fn matched(source: [&LightTickets; 2], emitters: &[Emitter], truth: f64) -> [Summary; 3] {
    const REPEATS: u32 = 4096;
    let mut moments = [Summary::default(); 3];
    for replicate in 0..REPEATS {
        let mut rng = hash_seed(replicate ^ 0x4c494748);
        let mut estimate = [0.0; 2];
        for i in 1..=256 {
            let pick = next_ticket(&mut rng);
            let half = usize::from(next_ticket(&mut rng) >= TICKETS / 2);
            for (j, branch) in source.iter().enumerate() {
                let (light, inverse) = branch.sample(pick).unwrap();
                estimate[j] += f64::from(inverse) * emitters[light].conditional[half];
            }
            if let Some(k) = [16, 64, 256].iter().position(|&spp| spp == i) {
                for (j, sum) in estimate.into_iter().enumerate() {
                    let delta = sum / i as f64 - truth;
                    moments[k].bias[j] += delta;
                    moments[k].rmse[j] += delta * delta;
                }
            }
        }
    }
    for result in &mut moments {
        for j in 0..2 {
            result.bias[j] /= f64::from(REPEATS);
            result.rmse[j] = (result.rmse[j] / f64::from(REPEATS)).sqrt();
        }
    }
    moments
}

/// Treat the visibility signal as a proposal hint, never a proof. A light
/// is suppressed only in the discretionary power component, and only when
/// every center/corner probe was available and blocked. The ticket builder
/// retains its independent uniform floor. Keep the actual contribution and
/// inverse selection probability tied to the source drawn, not the hint.
fn visibility_hinted(proxy: &[f32], probes: &[[Option<bool>; 5]]) -> Option<LightTickets> {
    visibility_hinted_with_retention(proxy, probes, 0.0)
}

fn visibility_hinted_with_retention(
    proxy: &[f32],
    probes: &[[Option<bool>; 5]],
    blocked_power_retention: f32,
) -> Option<LightTickets> {
    if proxy.len() != probes.len()
        || !(0.0..=1.0).contains(&blocked_power_retention)
        || proxy.iter().any(|w| !w.is_finite() || *w < 0.0)
    {
        return None;
    }
    let hinted = proxy
        .iter()
        .zip(probes)
        .map(|(&w, signal)| {
            if signal.iter().all(|&is_blocked| is_blocked == Some(true)) {
                blocked_power_retention * w
            } else {
                w
            }
        })
        .collect::<Vec<_>>();
    LightTickets::from_binary_proxies(&hinted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visibility_hint_preserves_support_and_reduces_missed_light_penalty() {
        let proxy = [64.0, 4.0, 0.35, 0.01, 1.0];
        let unknown = [None; 5];
        let blocked = [Some(true); 5];
        let partial = [Some(true), Some(true), Some(true), Some(true), None];
        let weighted = LightTickets::from_binary_proxies(&proxy).unwrap();
        let incomplete =
            visibility_hinted(&proxy, &[partial, unknown, unknown, unknown, unknown]).unwrap();
        for i in 0..proxy.len() {
            assert_eq!(incomplete.mass(i), weighted.mass(i));
        }
        let hinted =
            visibility_hinted(&proxy, &[blocked, blocked, unknown, unknown, unknown]).unwrap();
        let floor = TICKETS / (8 * proxy.len() as u32);
        assert_eq!(hinted.mass(0), Some(floor));
        assert_eq!(hinted.mass(1), Some(floor));
        assert!(visibility_hinted(&[1.0, f32::NAN], &[blocked, unknown]).is_none());
        assert!(visibility_hinted(&proxy, &[unknown]).is_none());
        let all_blocked = visibility_hinted(&proxy, &[blocked; 5]).unwrap();
        let exact_uniform = LightTickets::from_binary_proxies(&[0.0; 5]).unwrap();
        for i in 0..proxy.len() {
            assert_eq!(all_blocked.mass(i), exact_uniform.mass(i));
        }

        // Hold the hint fixed across a true block and a false block.
        // Energy must stay invariant, but variance is allowed to expose
        // a bad hint: this should never be enabled without real timings.
        let scenarios = [
            (
                "true_block",
                [[0.0, 0.0], [0.0, 0.0], [0.0, 0.8], [0.01, 0.01], [0.6, 1.1]],
            ),
            (
                "false_block",
                [
                    [12.0, 20.0],
                    [1.0, 1.0],
                    [0.02, 0.1],
                    [0.001, 0.001],
                    [0.15, 0.35],
                ],
            ),
        ];
        for (name, contributions) in scenarios {
            let emitters = contributions.map(|conditional| Emitter { conditional });
            let expected = contributions
                .into_iter()
                .map(|[a, b]| (a + b) * 0.5)
                .sum::<f64>();
            let exact = [analytic(&weighted, &emitters), analytic(&hinted, &emitters)];
            for (mean, _) in exact {
                assert!((mean - expected).abs() <= expected * f64::from(f32::EPSILON));
            }
            let rmse = matched([&weighted, &hinted], &emitters, expected)[2].rmse;
            println!("visibility_{name},256,{:.6},{:.6}", rmse[0], rmse[1]);
            if name == "true_block" {
                assert!(rmse[1] < 0.5 * rmse[0]);
            } else {
                assert!(rmse[1] > 4.0 * rmse[0]);
            }
        }
    }

    #[test]
    fn soft_visibility_penalties_improve_two_case_minimax_regret() {
        let proxy = [64.0, 4.0, 0.35, 0.01, 1.0];
        let unknown = [None; 5];
        let blocked = [Some(true); 5];
        let signals = [blocked, blocked, unknown, unknown, unknown];
        // Freeze the candidate grid prior to evaluation. Bounds are ratios
        // of RMSE, not absolute differences across unlike fixtures.
        let retentions = [1.0, 0.75, 0.5, 0.25, 0.125, 0.0625, 0.0];
        let baseline = LightTickets::from_binary_proxies(&proxy).unwrap();
        assert!(visibility_hinted_with_retention(&proxy, &signals, f32::NAN).is_none());
        assert!(visibility_hinted_with_retention(&proxy, &signals, 1.01).is_none());
        let trials =
            retentions.map(|r| visibility_hinted_with_retention(&proxy, &signals, r).unwrap());
        for i in 0..proxy.len() {
            assert_eq!(trials[0].mass(i), baseline.mass(i));
            for table in &trials {
                assert!(table.mass(i).unwrap() >= TICKETS / (8 * proxy.len() as u32));
            }
        }

        let conditions = [
            [[0.0, 0.0], [0.0, 0.0], [0.0, 0.8], [0.01, 0.01], [0.6, 1.1]],
            [
                [12.0, 20.0],
                [1.0, 1.0],
                [0.02, 0.1],
                [0.001, 0.001],
                [0.15, 0.35],
            ],
        ];
        let mut analytic_rmse = [[0.0_f64; 2]; 7];
        let mut empirical_rmse = [[0.0_f64; 2]; 7];
        for (case, contributions) in conditions.into_iter().enumerate() {
            let emitters = contributions.map(|conditional| Emitter { conditional });
            let expected = contributions
                .into_iter()
                .map(|[a, b]| (a + b) * 0.5)
                .sum::<f64>();
            for (trial, table) in trials.iter().enumerate() {
                let (mean, variance) = analytic(table, &emitters);
                assert!((mean - expected).abs() <= expected * f64::from(f32::EPSILON));
                analytic_rmse[trial][case] = (variance / 256.0).sqrt();
                // Each trial sees the same transport streams and conditional
                // draws as the baseline and every other candidate.
                empirical_rmse[trial][case] =
                    matched([&baseline, table], &emitters, expected)[2].rmse[1];
                assert!(
                    (empirical_rmse[trial][case] / analytic_rmse[trial][case] - 1.0).abs() < 0.075
                );
            }
        }
        let worst_regret = |matrix: [[f64; 2]; 7]| {
            let optimum = std::array::from_fn::<_, 2, _>(|case| {
                matrix
                    .iter()
                    .map(|row| row[case])
                    .fold(f64::INFINITY, f64::min)
            });
            matrix.map(|row| (row[0] / optimum[0]).max(row[1] / optimum[1]))
        };
        let exact_regret = worst_regret(analytic_rmse);
        let sample_regret = worst_regret(empirical_rmse);
        for (trial, r) in retentions.into_iter().enumerate() {
            println!(
                "visibility_soft,{r},{:.6},{:.6},{:.6},{:.6}",
                empirical_rmse[trial][0],
                empirical_rmse[trial][1],
                exact_regret[trial],
                sample_regret[trial]
            );
        }
        let winner = |regrets: [f64; 7]| {
            (0..regrets.len())
                .min_by(|&a, &b| regrets[a].total_cmp(&regrets[b]))
                .unwrap()
        };
        let best = winner(exact_regret);
        assert_eq!(best, winner(sample_regret));
        assert!(best > 0 && best < 6);
        assert!(sample_regret[best] < 0.8 * sample_regret[0].min(sample_regret[6]));
        // A good two-case minimax does not establish a default: no
        // nonzero penalty beat unchanged sampling for the false hint.
        assert!(
            empirical_rmse[1..]
                .iter()
                .all(|row| row[1] > empirical_rmse[0][1])
        );
    }

    #[test]
    fn matched_convergence_rewards_visible_power_and_exposes_occlusion_counterexample() {
        // Deliberately non-power-of-two source count tests nonuniform masses
        // in the discrete uniform reference too.
        let proxies = [64.0, 4.0, 0.35, 0.01, 1.0];
        let uniform = LightTickets::from_binary_proxies(&[0.0; 5]).unwrap();
        let weighted = LightTickets::from_binary_proxies(&proxies).unwrap();
        let fixtures = [
            (
                "aligned",
                [
                    [12.0, 20.0],
                    [1.0, 1.0],
                    [0.02, 0.1],
                    [0.001, 0.001],
                    [0.15, 0.35],
                ],
            ),
            (
                "occluded",
                [[0.0, 0.0], [0.0, 0.0], [0.0, 1.5], [2.0, 2.0], [0.12, 0.31]],
            ),
        ];
        for (name, contributions) in fixtures {
            let emitters = contributions.map(|conditional| Emitter { conditional });
            let truth = contributions
                .into_iter()
                .map(|[a, b]| (a + b) * 0.5)
                .sum::<f64>();
            let exact = [
                analytic(&uniform, &emitters),
                analytic(&weighted, &emitters),
            ];
            for (mean, variance) in exact {
                assert!((mean - truth).abs() <= truth * f64::from(f32::EPSILON));
                assert!(variance > 0.0);
            }
            let empirical = matched([&uniform, &weighted], &emitters, truth);
            for (result, spp) in empirical.into_iter().zip([16, 64, 256]) {
                let predicted = exact.map(|(_, variance)| (variance / f64::from(spp)).sqrt());
                for i in 0..2 {
                    assert!((result.rmse[i] / predicted[i] - 1.0).abs() < 0.075);
                    assert!(result.bias[i].abs() < 0.075 * predicted[i]);
                }
                println!(
                    "{name},{spp},{:.6},{:.6},{:.6},{:.6}",
                    result.rmse[0], result.rmse[1], predicted[0], predicted[1]
                );
                if name == "aligned" {
                    assert!(result.rmse[1] < 0.3 * result.rmse[0]);
                } else {
                    assert!(result.rmse[1] > 1.6 * result.rmse[0]);
                }
            }
        }
    }
}
