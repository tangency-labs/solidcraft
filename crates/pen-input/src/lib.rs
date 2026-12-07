//! Pen gesture detection on reported screen samples. Predicted samples are not input.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use emath::{Pos2, Vec2};

/// A deliberate shake stays local and backtracks at least five points on each reversal,
/// twice within 300 ms. The dead band ignores ordinary pen jitter; the corridor rejects loops.
const WIGGLE_SECONDS: f64 = 0.30;
const WIGGLE_LEG: f32 = 5.0;
/// Establish direction before a full leg, so a small incoming move does not skew the shake.
const WIGGLE_DIRECTION: f32 = 2.0;
const WIGGLE_RADIUS: f32 = 12.0;
const WIGGLE_CORRIDOR: f32 = 3.0;
const WIGGLE_COOLDOWN: f64 = 0.45;

/// Motion for one contact, in screen points with timestamps in seconds.
/// The caller supplies reported samples in timestamp order and
/// starts a fresh detector when the contact changes or is cancelled.
#[derive(Clone, Debug, Default)]
pub struct Wiggle {
    origin: Option<(Pos2, f64)>,
    axis: Option<Vec2>,
    extreme: Pos2,
    reversals: u8,
    latest: Option<(Pos2, f64)>,
    quiet_until: f64,
}

impl Wiggle {
    /// The last accepted sample time, used to ignore a replayed contact press.
    pub fn latest_time(&self) -> Option<f64> {
        self.latest.map(|(_, time)| time)
    }

    fn seed(&mut self, p: Pos2, time: f64) {
        self.origin = Some((p, time));
        self.axis = None;
        self.extreme = p;
        self.reversals = 0;
    }

    /// Count one deliberate shake after two local, quick reversals along its direction.
    /// Invalid positions, non-finite times and repeated timestamps do not add travel.
    pub fn sample(&mut self, p: Pos2, time: f64) -> bool {
        if !p.is_finite() || !time.is_finite() || self.latest.is_some_and(|(_, last)| time <= last) {
            return false;
        }
        let previous = self.latest;
        self.latest = Some((p, time));
        if time < self.quiet_until {
            self.seed(p, time);
            return false;
        }
        let Some((origin, since)) = self.origin else {
            self.seed(p, time);
            return false;
        };
        let delta = p - origin;
        if (self.reversals > 0 && time - since > WIGGLE_SECONDS) || delta.length() > WIGGLE_RADIUS {
            self.seed(p, time);
            return false;
        }
        let Some(mut axis) = self.axis else {
            if delta.length() >= WIGGLE_DIRECTION {
                self.axis = Some(delta);
                self.origin = Some((p, time));
                self.extreme = p;
            }
            return false;
        };
        let projected = delta.dot(axis.normalized());
        let corridor = delta.x * axis.y - delta.y * axis.x;
        if corridor * corridor > WIGGLE_CORRIDOR * WIGGLE_CORRIDOR * axis.length_sq() {
            if self.reversals == 0 && projected < 0.0 {
                axis = -delta;
                self.axis = Some(axis);
            } else {
                let step = previous.map(|(at, _)| p - at);
                self.seed(p, time);
                if let Some(step) = step.filter(|step| step.length() > 0.0 && step.length() <= WIGGLE_RADIUS) {
                    self.axis = Some(step);
                }
                return false;
            }
        }
        let direction = axis.normalized();
        let projected = delta.dot(direction);
        let travel = (p - self.extreme).dot(direction);
        if travel >= 0.0 {
            self.extreme = p;
            if self.reversals == 0 && projected > 0.0 {
                self.origin = Some((p, time));
            }
        } else if -travel >= WIGGLE_LEG {
            self.axis = Some(-axis);
            self.extreme = p;
            self.reversals += 1;
            if self.reversals == 1 {
                self.origin = Some((origin, time));
            }
            if self.reversals >= 2 {
                self.quiet_until = time + WIGGLE_COOLDOWN;
                self.seed(p, time);
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
}
