//! Pen gesture detection on reported screen samples. Predicted samples are not input.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use std::collections::VecDeque;

use cad_geom::vector::{dot, length, sub, unit};
use emath::Pos2;

/// Confirm two sharp backtracks within 300 ms, with at least five screen points
/// on each side of a turn. A short history allows natural broad shakes.
const WIGGLE_SECONDS: f64 = 0.30;
const WIGGLE_COOLDOWN: f64 = 0.45;
const SHARP_SECONDS: f64 = 0.20;
const SHARP_LEG: f64 = 5.0;
const SHARP_COSINE: f64 = -0.98;
const SHARP_STRAIGHTNESS: f64 = 0.70;
const MAX_RECENT_SAMPLES: usize = 256;

/// Motion for one contact, in screen points with timestamps in seconds.
/// The caller supplies reported samples in timestamp order and
/// starts a fresh detector when the contact changes or is cancelled.
#[derive(Clone, Debug, Default)]
pub struct Wiggle {
    latest: Option<(Pos2, f64)>,
    quiet_until: f64,
    recent: VecDeque<(Pos2, f64)>,
    sharp_turn: Option<([f64; 3], f64)>,
}

/// A screen point in the plane z = 0, for cad-geom's vector maths.
fn lifted(p: Pos2) -> [f64; 3] {
    [f64::from(p.x), f64::from(p.y), 0.0]
}

fn gap(a: Pos2, b: Pos2) -> f64 {
    length(sub(lifted(a), lifted(b)))
}

/// The unit direction from `from` to `to`; zero when they coincide.
fn direction(from: Pos2, to: Pos2) -> [f64; 3] {
    unit(sub(lifted(to), lifted(from))).unwrap_or_default()
}

impl Wiggle {
    /// The last accepted sample time, used to ignore a replayed contact press.
    pub fn latest_time(&self) -> Option<f64> {
        self.latest.map(|(_, time)| time)
    }

    /// Whether the last sample still belongs to a shake already counted, as the pen takes a moment
    /// to come to rest.
    pub fn settling(&self) -> bool {
        self.latest.is_some_and(|(_, time)| time < self.quiet_until)
    }

    fn sharp_reversal(&mut self, p: Pos2, time: f64) -> bool {
        self.recent.push_back((p, time));
        while self.recent.len() > MAX_RECENT_SAMPLES || self.recent.get(1).is_some_and(|(_, at)| time - at > SHARP_SECONDS) {
            self.recent.pop_front();
        }
        // Chord length alone can mistake the two sides of a small circle for a
        // corner. Each leg must also cover most of its travelled distance.
        fn leg<'a>(samples: &mut impl Iterator<Item = &'a (Pos2, f64)>, from: Pos2) -> Option<(Pos2, f64)> {
            let mut previous = from;
            let mut travelled = 0.0;
            for &(at, time) in samples {
                travelled += gap(at, previous);
                previous = at;
                let chord = gap(at, from);
                if chord >= SHARP_LEG {
                    return (travelled.is_finite() && chord.is_finite() && chord >= travelled * SHARP_STRAIGHTNESS).then_some((at, time));
                }
            }
            None
        }
        let mut previous = p;
        let mut travelled = 0.0;
        for (index, &(pivot, turn_time)) in self.recent.iter().enumerate().rev() {
            if time - turn_time > SHARP_SECONDS {
                break;
            }
            travelled += gap(pivot, previous);
            previous = pivot;
            let chord = gap(p, pivot);
            if !travelled.is_finite() || !chord.is_finite() || chord < SHARP_LEG || chord < travelled * SHARP_STRAIGHTNESS {
                continue;
            }
            let Some((before, _)) = leg(&mut self.recent.iter().take(index).rev(), pivot) else {
                continue;
            };
            let incoming = direction(before, pivot);
            let outgoing = direction(pivot, p);
            if dot(incoming, outgoing) > SHARP_COSINE {
                continue;
            }
            if let Some((previous, at)) = self.sharp_turn {
                if turn_time > at && turn_time - at <= WIGGLE_SECONDS && dot(previous, outgoing) <= SHARP_COSINE {
                    return true;
                }
                // Samples around the same corner confirm one turn; they cannot count twice.
                if dot(previous, outgoing) >= 0.0 && turn_time - at <= WIGGLE_SECONDS {
                    continue;
                }
            }
            self.sharp_turn = Some((outgoing, turn_time));
            return false;
        }
        false
    }

    /// Count a shake after two quick reversals: small or broad.
    /// Invalid positions, non-finite times and repeated timestamps do not add travel.
    pub fn sample(&mut self, p: Pos2, time: f64) -> bool {
        if !p.is_finite() || !time.is_finite() || self.latest.is_some_and(|(_, last)| time <= last) {
            return false;
        }
        self.latest = Some((p, time));
        if time < self.quiet_until {
            self.recent.clear();
            self.recent.push_back((p, time));
            return false;
        }
        if !self.sharp_reversal(p, time) {
            return false;
        }
        self.quiet_until = time + WIGGLE_COOLDOWN;
        self.recent.clear();
        self.recent.push_back((p, time));
        self.sharp_turn = None;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;
    #[test]
    fn pen_wiggle_synthetic_samples_require_two_local_quick_reversals() {
        for axis in [emath::vec2(1.0, 0.0), emath::vec2(0.0, 1.0), emath::vec2(0.6, 0.8)] {
            let mut detector = Wiggle::default();
            for (i, x) in [0.0, 3.0, 6.0, 5.0, 0.0, 2.0, 6.0].into_iter().enumerate() {
                let p = emath::Pos2::ZERO + axis * x;
                assert_eq!(detector.sample(p, i as f64 * 0.04), i == 6, "axis {axis:?}, sample {i}");
            }
            for (i, x) in [0.0, 6.0, 0.0, 6.0].into_iter().enumerate() {
                assert!(!detector.sample(emath::Pos2::ZERO + axis * x, 0.25 + i as f64 * 0.04), "cooldown");
            }
            let switches = [0.0, 6.0, 0.0, 6.0]
                .into_iter()
                .enumerate()
                .filter(|(i, x)| detector.sample(emath::Pos2::ZERO + axis * *x, 0.8 + *i as f64 * 0.04))
                .count();
            assert_eq!(switches, 1, "another deliberate shake switches once");
            let mut rested = Wiggle::default();
            for (i, (x, time)) in [(0., 0.), (6., 1.0), (0., 1.05), (6., 1.1)].into_iter().enumerate() {
                assert_eq!(rested.sample(emath::Pos2::ZERO + axis * x, time), i == 3, "a pause before the shake does not use its reversal window");
            }
            // Drawing direction, the last forward distance and sampling density do not choose the mode.
            for incoming in [axis, emath::vec2(-axis.y, axis.x)] {
                for distance in [0., 1.5, 4., 8.] {
                    for step in [0.5_f32, 2., 6.] {
                        let mut detector = Wiggle::default();
                        detector.sample(emath::Pos2::ZERO, 0.0);
                        let end = emath::Pos2::ZERO + incoming * distance;
                        detector.sample(end, 0.005);
                        let steps = (6.0 / step) as usize;
                        let (mut sample, mut switches) = (0, 0);
                        for leg in 0..3 {
                            for i in 1..=steps {
                                sample += 1;
                                let x = if leg == 1 { 6.0 - i as f32 * step } else { i as f32 * step };
                                switches += usize::from(detector.sample(end + axis * x, 0.01 + sample as f64 * 0.005));
                            }
                        }
                        assert_eq!(switches, 1, "axis {axis:?}, incoming {incoming:?}, distance {distance}, step {step}");
                    }
                }
            }
        }
    }

    #[test]
    fn diagonal_sideways_travel_does_not_supply_reverse_distance() {
        let mut detector = Wiggle::default();
        for (i, [x, y]) in [[0., 0.], [6., 6.], [8., 4.], [3., 6.], [8., 4.]].into_iter().enumerate() {
            assert!(!detector.sample(emath::pos2(x, y), i as f64 * 0.04));
        }
    }

    fn switches(path: impl Fn(f32) -> Pos2, seconds: f64, hz: usize) -> usize {
        let mut detector = Wiggle::default();
        let count = (seconds * hz as f64).ceil() as usize;
        (0..=count).filter(|i| detector.sample(path(*i as f32 / count as f32), *i as f64 * seconds / count as f64)).count()
    }

    #[test]
    fn broad_sharp_shakes_work_after_a_long_line_at_different_sample_rates() {
        for hz in [60, 120, 240, 500] {
            for angle in [0.0_f32, 0.7, 1.6, 2.8] {
                let axis = emath::vec2(angle.det_cos(), angle.det_sin());
                let side = emath::vec2(-axis.y, axis.x);
                for amplitude in [12.0, 30.0, 70.0, 150.0, 280.0] {
                    for leg_seconds in [0.08, 0.12] {
                        let seconds = 3.0 + 3.0 * leg_seconds;
                        let found = switches(
                            |fraction| {
                                let time = fraction * seconds as f32;
                                if time < 3.0 {
                                    return Pos2::ZERO + side * (time * 90.0);
                                }
                                let phase = (time - 3.0) / leg_seconds as f32;
                                let x = if phase < 1.0 {
                                    phase
                                } else if phase < 2.0 {
                                    2.0 - phase
                                } else {
                                    phase - 2.0
                                };
                                Pos2::ZERO + side * 270.0 + axis * (x * amplitude)
                            },
                            seconds,
                            hz,
                        );
                        assert_eq!(found, 1, "hz {hz}, angle {angle}, amplitude {amplitude}, leg {leg_seconds}");
                    }
                }
            }
        }
    }

    #[test]
    fn ordinary_lines_corrections_loops_and_handwriting_do_not_switch() {
        for hz in [60, 120, 240, 500] {
            for angle in [0.0_f32, 0.7, 1.6] {
                let rotate = |x, y| Pos2::ZERO + emath::vec2(angle.det_cos() * x - angle.det_sin() * y, angle.det_sin() * x + angle.det_cos() * y);
                for scale in [2.51_f32, 3.0, 6.0, 15.0, 40.0, 100.0] {
                    for seconds in [0.3, 1.0, 4.0] {
                        for shape in 0..7 {
                            let found = switches(
                                |t| {
                                    let phase = t * std::f32::consts::TAU;
                                    let (x, y) = match shape {
                                        0 => (scale * t * 3.0, 0.0),
                                        1 => (scale * t * 3.0, (phase * 3.0).det_sin() * 0.75),
                                        2 => (scale * phase.det_cos(), scale * phase.det_sin()),
                                        3 => (scale * phase.det_sin(), scale * (phase * 2.0).det_sin()),
                                        4 => (scale * (3.0 * t + phase.det_sin()), scale * phase.det_cos()),
                                        5 => (scale * (t * t * t), scale * (t * t)),
                                        _ => (scale * (1.0 - (phase * 0.25).det_cos()), scale * (phase * 0.25).det_sin()),
                                    };
                                    rotate(x, y)
                                },
                                seconds,
                                hz,
                            );
                            assert_eq!(found, 0, "hz {hz}, angle {angle}, scale {scale}, seconds {seconds}, shape {shape}");
                        }
                    }
                }
                assert_eq!(
                    switches(
                        |t| {
                            let x = if t < 0.25 {
                                t * 160.0
                            } else if t < 0.75 {
                                60.0 - t * 80.0
                            } else {
                                (t - 0.75) * 160.0
                            };
                            rotate(x, 0.0)
                        },
                        4.0,
                        hz
                    ),
                    0,
                    "slow corrections"
                );
            }
        }
    }

    #[test]
    fn cooldown_keeps_the_tip_position_when_the_next_move_starts_a_shake() {
        for span in [6.0, 20.0, 70.0] {
            for reports_during_pause in [false, true] {
                let mut detector = Wiggle::default();
                for (i, x) in [0.0, span, 0.0, span].into_iter().enumerate() {
                    assert_eq!(detector.sample(emath::pos2(x, 0.0), i as f64 * 0.04), i == 3);
                }
                if reports_during_pause {
                    for time in [0.2, 0.3, 0.4, 0.5] {
                        assert!(!detector.sample(emath::pos2(span, 0.0), time));
                    }
                }
                // The first report after the pause can already be a moving tip.
                for (i, x) in [0.0, span, 0.0].into_iter().enumerate() {
                    assert_eq!(detector.sample(emath::pos2(x, 0.0), 0.8 + i as f64 * 0.04), i == 2);
                }
            }
        }
    }

    #[test]
    fn cancelled_contact_and_hostile_samples_cannot_complete_a_shake() {
        let mut detector = Wiggle::default();
        for p in [emath::pos2(f32::NAN, 0.0), emath::pos2(f32::INFINITY, 0.0)] {
            assert!(!detector.sample(p, 0.0));
        }
        assert!(!detector.sample(Pos2::ZERO, f64::NAN));
        assert!(!detector.sample(Pos2::ZERO, 0.0));
        assert!(!detector.sample(emath::pos2(100.0, 0.0), 0.01));
        assert!(!detector.sample(Pos2::ZERO, 0.02));
        // A caller creates a new detector when contact ownership ends.
        let mut fresh = Wiggle::default();
        assert!(!fresh.sample(Pos2::ZERO, 0.03));
        assert!(!fresh.sample(emath::pos2(100.0, 0.0), 0.04));
        assert!(!fresh.sample(emath::pos2(200.0, 0.0), 0.04));
        assert!(fresh.recent.len() <= MAX_RECENT_SAMPLES);
    }
}
