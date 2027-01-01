//! A planar four-bar linkage: two pivots on the ground, a crank and a rocker about them, and a
//! coupler between the two pins, turned by the crank. Where its pins and a marker on the coupler
//! are ([`FourBar::pose`]) and what happens over a stretch of input, not only at its ends
//! ([`FourBar::check`]).
//!
//! The check samples nothing. The distance between the crank pin and the rocker's pivot alone says
//! whether the loop closes and how large the transmission angle is, and it only turns back where
//! the crank lies along the ground. Each joint's angle only turns back there or where two links lie
//! in one line. Between those inputs every quantity rises or falls all the way, so its extremes are
//! at them, and an input where it passes a bound is found by halving.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use crate::det::DetMath;

/// The transmission angle below which the linkage counts as in a dead point, radians. There it can
/// leave on either side, and a joint solver holds its links only to about a tenth of a degree.
pub const DEAD: f64 = 0.1 * PI / 180.0;

/// The side of the line from the crank pin to the rocker's pivot that the rocker pin is on: the
/// two ways to assemble the same links.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Counterclockwise from the line.
    Left,
    /// Clockwise from it.
    Right,
}

impl Side {
    /// The other one.
    #[must_use]
    pub fn other(self) -> Side {
        match self {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        }
    }

    fn sign(self) -> f64 {
        match self {
            Side::Left => 1.0,
            Side::Right => -1.0,
        }
    }
}

/// One of the four joints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pin {
    /// Ground and crank: the input.
    CrankPivot,
    /// Crank and coupler.
    CrankPin,
    /// Coupler and rocker.
    RockerPin,
    /// Ground and rocker.
    RockerPivot,
}

/// The joints in the order of [`FourBar::joints`].
pub const PINS: [Pin; 4] = [
    Pin::CrankPivot,
    Pin::CrankPin,
    Pin::RockerPin,
    Pin::RockerPivot,
];

/// How a joint's value follows from the angle between its links, and what it may be. Radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JointRange {
    /// 1 where the value rises as the outer link turns counterclockwise, -1 where it falls.
    pub turn: f64,
    /// The value at the angle 0 ([`Pose::angles`]).
    pub offset: f64,
    /// The least value.
    pub min: f64,
    /// The largest value.
    pub max: f64,
}

impl Default for JointRange {
    fn default() -> Self {
        JointRange {
            turn: 1.0,
            offset: 0.0,
            min: f64::NEG_INFINITY,
            max: f64::INFINITY,
        }
    }
}

impl JointRange {
    fn value(&self, angle: f64) -> f64 {
        self.turn * angle + self.offset
    }
}

/// The linkage. Points are in the plane it moves in, seen against the plane's normal.
#[derive(Clone, Debug, PartialEq)]
pub struct FourBar {
    /// Where the crank turns on the ground.
    pub crank_pivot: [f64; 2],
    /// Where the rocker turns on the ground.
    pub rocker_pivot: [f64; 2],
    /// Between the crank's pivot and its pin.
    pub crank: f64,
    /// Between the coupler's pins.
    pub coupler: f64,
    /// Between the rocker's pivot and its pin.
    pub rocker: f64,
    /// The marker from the crank pin: along the coupler towards the rocker pin, and to its left.
    pub marker: [f64; 2],
    /// How high the marker is over the plane, along its normal. It stays there.
    pub marker_height: f64,
    /// The crank's direction at input 0.
    pub crank_at_zero: f64,
    /// 1 where a rising input turns the crank counterclockwise, -1 where it turns it clockwise.
    pub turn: f64,
    /// How the linkage is assembled.
    pub side: Side,
    /// The joints, as [`PINS`] orders them. The first one's value is the input.
    pub joints: [JointRange; 4],
}

/// Where the linkage is at one input.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// The crank pin.
    pub crank_pin: [f64; 2],
    /// The rocker pin.
    pub rocker_pin: [f64; 2],
    /// The marker.
    pub marker: [f64; 2],
    /// Between coupler and rocker, 0 to 90°.
    pub transmission: f64,
    /// How far the loop is from closing: 0 where it closes. Elsewhere the coupler points at the
    /// rocker's pivot or away from it, and the rocker does not reach its pin.
    pub open_by: f64,
    /// The angle at each joint, as [`PINS`] orders them: the crank's direction, the coupler's from
    /// the crank's, the rocker's from the coupler's, the rocker's direction. They follow the input
    /// without a jump of a turn wherever the loop closes.
    pub angles: [f64; 4],
}

/// What is wrong over a stretch of input.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trouble {
    /// The loop does not close.
    Open,
    /// A dead point: the linkage closes, but which way it goes on is not known.
    DeadPoint,
    /// A joint is past its range.
    Limit(Pin),
    /// The transmission angle is below the one asked for.
    Transmission,
}

/// A stretch of input with something wrong, in the order it is passed (`from` may be the larger).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stretch {
    /// What is wrong.
    pub trouble: Trouble,
    /// The input where it begins.
    pub from: f64,
    /// The input where it ends.
    pub to: f64,
}

/// What a check over a stretch of input finds.
#[derive(Clone, Debug, PartialEq)]
pub struct Motion {
    /// What is wrong, in the order it is met.
    pub stretches: Vec<Stretch>,
    /// The least transmission angle where the loop closes, and the input it is at.
    pub least_transmission: Option<(f64, f64)>,
    /// The input up to which the linkage follows the crank on one side: `to` unless the loop opens
    /// or passes a dead point.
    pub follows_to: f64,
}

impl Motion {
    /// Whether nothing is wrong anywhere on the stretch.
    #[must_use]
    pub fn holds(&self) -> bool {
        self.stretches.is_empty()
    }
}

/// The largest number of turns one check covers.
pub const MAX_TURNS: f64 = 10.0;

fn unit(angle: f64) -> [f64; 2] {
    [angle.det_cos(), angle.det_sin()]
}

fn on(p: [f64; 2], along: [f64; 2], d: f64) -> [f64; 2] {
    [p[0] + along[0] * d, p[1] + along[1] * d]
}

/// The distance between two points.
#[must_use]
pub fn distance(p: [f64; 2], q: [f64; 2]) -> f64 {
    (q[0] - p[0]).det_hypot(q[1] - p[1])
}

fn direction(p: [f64; 2], q: [f64; 2]) -> f64 {
    (q[1] - p[1]).det_atan2(q[0] - p[0])
}

/// The angle between the sides `a` and `b` of a triangle, `c` across from it.
fn corner(a: f64, b: f64, c: f64) -> f64 {
    let ab = 2.0 * a * b;
    if ab > 0.0 {
        ((a * a + b * b - c * c) / ab).clamp(-1.0, 1.0).det_acos()
    } else {
        0.0
    }
}

impl FourBar {
    /// Whether every length is one a link can have.
    #[must_use]
    pub fn is_sound(&self) -> bool {
        let numbers = [self.crank_at_zero, self.turn, self.marker_height]
            .into_iter()
            .chain(self.crank_pivot)
            .chain(self.rocker_pivot)
            .chain(self.marker);
        let links = [self.crank, self.coupler, self.rocker];
        numbers.into_iter().chain(links).all(f64::is_finite)
            && links.iter().all(|l| *l > 1e-9)
            && self.joints.iter().all(|j| {
                j.turn.is_finite() && j.offset.is_finite() && !j.min.is_nan() && !j.max.is_nan()
            })
    }

    /// Between the ground pivots.
    #[must_use]
    pub fn ground(&self) -> f64 {
        distance(self.crank_pivot, self.rocker_pivot)
    }

    /// The linkage assembled the other way.
    #[must_use]
    pub fn other_side(&self) -> FourBar {
        FourBar {
            side: self.side.other(),
            ..self.clone()
        }
    }

    /// Where it is at `input`.
    #[must_use]
    pub fn pose(&self, input: f64) -> Pose {
        let crank = self.crank_at_zero + self.turn * input;
        let crank_pin = on(self.crank_pivot, unit(crank), self.crank);
        let far = distance(crank_pin, self.rocker_pivot);
        let across = far.clamp(
            (self.coupler - self.rocker).abs(),
            self.coupler + self.rocker,
        );
        let side = self.side.sign();
        let line = self.line_of_sight(crank);
        let at_crank_pin = corner(self.coupler, across, self.rocker);
        let coupler = line + side * at_crank_pin;
        let rocker = line + PI - side * corner(self.rocker, across, self.coupler);
        let along = unit(coupler);
        let left = [-along[1], along[0]];
        let between = corner(self.coupler, self.rocker, across);
        Pose {
            crank_pin,
            rocker_pin: on(crank_pin, along, self.coupler),
            marker: on(on(crank_pin, along, self.marker[0]), left, self.marker[1]),
            transmission: between.min(PI - between),
            open_by: (far - across).abs(),
            angles: [crank, coupler - crank, rocker - coupler, rocker],
        }
    }

    /// The direction from the crank pin to the rocker's pivot, followed without a jump of a turn
    /// as the crank turns: it stays within 90° of the ground's direction where the crank is the
    /// shorter of the two, else within 90° of the crank's own, reversed.
    fn line_of_sight(&self, crank: f64) -> f64 {
        let (ground, along) = (
            self.ground(),
            direction(self.crank_pivot, self.rocker_pivot),
        );
        let (s, c) = ((crank - along).det_sin(), (crank - along).det_cos());
        if ground >= self.crank {
            along + (-self.crank * s).det_atan2(ground - self.crank * c)
        } else {
            crank + PI + (ground * s).det_atan2(self.crank - ground * c)
        }
    }

    /// Whole turns put on what each joint's value is measured from, to bring the value at `input`
    /// nearest to that in `values`.
    pub(crate) fn keep_values(&mut self, input: f64, values: [f64; 4]) {
        let now = self.values(input);
        for ((joint, now), value) in self.joints.iter_mut().zip(now).zip(values) {
            joint.offset += ((value - now) / TAU).round() * TAU;
        }
    }

    /// The value of each joint at `input`, as [`PINS`] orders them.
    #[must_use]
    pub fn values(&self, input: f64) -> [f64; 4] {
        let [a, b, c, d] = self.pose(input).angles;
        let [p, q, r, s] = &self.joints;
        [p.value(a), q.value(b), r.value(c), s.value(d)]
    }

    /// The inputs from `from` to `to`, both included, between which every distance and angle only
    /// rises or only falls.
    fn turning_points(&self, from: f64, to: f64) -> Vec<f64> {
        let (ground, along) = (
            self.ground(),
            direction(self.crank_pivot, self.rocker_pivot),
        );
        // The crank along the ground: the distance across turns back.
        let mut cranks = vec![along, along + PI];
        // Crank and coupler in one line: the rocker turns back.
        for (reach, reversed) in [
            (self.crank + self.coupler, false),
            (self.coupler - self.crank, true),
        ] {
            if let Some(half) = apex(ground, reach.abs(), self.rocker) {
                let flip = if reversed && reach > 0.0 { PI } else { 0.0 };
                cranks.extend([along + half + flip, along - half + flip]);
            }
        }
        // Rocker along the ground: the angle between crank and coupler turns back.
        for (reach, flip) in [
            (ground + self.rocker, 0.0),
            (
                ground - self.rocker,
                if ground < self.rocker { PI } else { 0.0 },
            ),
        ] {
            if let Some(half) = apex(self.crank, reach.abs(), self.coupler) {
                cranks.extend([along + half + flip, along - half + flip]);
            }
        }
        let (lo, hi) = (from.min(to), from.max(to));
        let mut out = vec![lo, hi];
        for crank in cranks {
            let first = self.turn * (crank - self.crank_at_zero);
            let mut input = lo + (first - lo).rem_euclid(TAU);
            while input < hi {
                out.push(input);
                input += TAU;
            }
        }
        out.sort_by(f64::total_cmp);
        out.dedup();
        if from > to {
            out.reverse();
        }
        out
    }

    /// How far the loop is from its bounds at `input`: positive inside, with the distance across
    /// measured to the nearer of the folded and the stretched length.
    fn slack(&self, input: f64) -> f64 {
        let crank_pin = on(
            self.crank_pivot,
            unit(self.crank_at_zero + self.turn * input),
            self.crank,
        );
        let across = distance(crank_pin, self.rocker_pivot);
        (across - (self.coupler - self.rocker).abs()).min(self.coupler + self.rocker - across)
    }

    /// What the linkage does from input `from` to `to`, all the way between them too: whether the
    /// loop closes and stays on its side, the joints within their ranges and the transmission angle
    /// at least `transmission`. `None` for inputs that are no numbers or more than [`MAX_TURNS`]
    /// apart.
    #[must_use]
    pub fn check(&self, from: f64, to: f64, transmission: f64) -> Option<Motion> {
        if !self.is_sound()
            || !from.is_finite()
            || !to.is_finite()
            || (to - from).abs() > MAX_TURNS * TAU + 1e-9
        {
            return None;
        }
        let stops = self.turning_points(from, to);
        let mut found: Vec<Stretch> = Vec::new();
        let mut least: Option<(f64, f64)> = None;
        let ends: Vec<[f64; 2]> = if stops.len() < 2 {
            vec![[from, to]]
        } else {
            stops
                .windows(2)
                .filter_map(|w| Some([*w.first()?, *w.last()?]))
                .collect()
        };
        for piece in ends {
            for (a, b, inside) in self.closed_part(piece) {
                if !inside {
                    add(&mut found, Trouble::Open, a, b);
                    continue;
                }
                // Within the piece the angle between coupler and rocker only rises or falls, so the
                // transmission angle is least at an end.
                for q in [a, b] {
                    let t = self.pose(q).transmission;
                    if least.is_none_or(|(l, _)| t < l) {
                        least = Some((t, q));
                    }
                }
                let angle = |q: f64| self.pose(q).transmission;
                for (trouble, floor) in [
                    (Trouble::DeadPoint, DEAD),
                    (Trouble::Transmission, transmission.max(DEAD)),
                ] {
                    if trouble == Trouble::Transmission && transmission <= DEAD {
                        continue;
                    }
                    for w in self.square(a, b).windows(2) {
                        if let [a, b] = w
                            && let Some((a, b)) = below(&angle, floor, *a, *b)
                        {
                            add(&mut found, trouble, a, b);
                        }
                    }
                }
                for (pin, joint) in PINS.into_iter().zip(&self.joints) {
                    let value = |q: f64| {
                        let angles = self.pose(q).angles;
                        joint.value(
                            PINS.iter()
                                .zip(angles)
                                .find(|(p, _)| **p == pin)
                                .map_or(0.0, |(_, a)| a),
                        )
                    };
                    // A value at its bound is within it.
                    let (min, max) = (joint.min - 1e-9, joint.max + 1e-9);
                    for (a, b) in [below(&value, min, a, b), below(&|q| -value(q), -max, a, b)]
                        .into_iter()
                        .flatten()
                    {
                        add(&mut found, Trouble::Limit(pin), a, b);
                    }
                }
            }
        }
        let way = if to < from { -1.0 } else { 1.0 };
        // A loop that opens is in a dead point just before: that is one thing, not two.
        let open: Vec<Stretch> = found
            .iter()
            .copied()
            .filter(|s| s.trouble == Trouble::Open)
            .collect();
        let touches = |s: &Stretch, o: &Stretch| {
            (s.from - o.to) * way <= 1e-6 && (o.from - s.to) * way <= 1e-6
        };
        found.retain(|s| s.trouble != Trouble::DeadPoint || !open.iter().any(|o| touches(s, o)));
        found.sort_by(|a, b| (a.from * way).total_cmp(&(b.from * way)));
        let lost = found
            .iter()
            .find(|s| matches!(s.trouble, Trouble::Open | Trouble::DeadPoint));
        Some(Motion {
            least_transmission: least,
            follows_to: lost.map_or(to, |s| s.from),
            stretches: found,
        })
    }

    /// `piece`, over which the distance across only rises or falls, cut where the loop opens or
    /// closes: each part's ends and whether it closes there.
    fn closed_part(&self, [a, b]: [f64; 2]) -> Vec<(f64, f64, bool)> {
        // The slack rises to the middle of its bounds and falls again: cut there first.
        let middle = f64::midpoint(
            (self.coupler - self.rocker).abs(),
            self.coupler + self.rocker,
        );
        let across = |q: f64| {
            let pin = on(
                self.crank_pivot,
                unit(self.crank_at_zero + self.turn * q),
                self.crank,
            );
            distance(pin, self.rocker_pivot) - middle
        };
        let mut cuts = vec![a];
        cuts.extend(crossing(&across, a, b));
        cuts.push(b);
        let mut out: Vec<(f64, f64, bool)> = Vec::new();
        // Lengths that only just meet, as a drawn parallelogram's in line, do.
        let floor = -1e-9 * (self.coupler + self.rocker);
        for w in cuts.windows(2) {
            let [a, b] = w else { continue };
            let slack = |q: f64| self.slack(q) - floor;
            let (sa, sb) = (slack(*a) >= 0.0, slack(*b) >= 0.0);
            let parts = match crossing(&slack, *a, *b) {
                Some(at) if sa != sb => vec![(*a, at, sa), (at, *b, sb)],
                _ => vec![(*a, *b, sa && sb)],
            };
            for (from, to, inside) in parts {
                match out.last_mut() {
                    Some(last) if last.2 == inside => last.1 = to,
                    _ => out.push((from, to, inside)),
                }
            }
        }
        out
    }

    /// `a` and `b`, and between them the input where coupler and rocker are square: there the
    /// transmission angle turns back.
    fn square(&self, a: f64, b: f64) -> Vec<f64> {
        let between = |q: f64| {
            let angle = self.pose(q).angles;
            // The angle between the links, 0 to 180°, whichever side it is on.
            let [_, _, at_rocker_pin, _] = angle;
            (PI - at_rocker_pin.abs().rem_euclid(TAU)).abs() - FRAC_PI_2
        };
        let mut out = vec![a];
        out.extend(crossing(&between, a, b));
        out.push(b);
        out
    }
}

/// The angle at the common end of the sides `a` and `b` of a triangle whose third side is `c`;
/// `None` where the three do not meet, or meet at a point.
fn apex(a: f64, b: f64, c: f64) -> Option<f64> {
    let cos = (a * a + b * b - c * c) / (2.0 * a * b);
    // A little past a line still counts as one: an input too many does no harm.
    (cos.is_finite() && cos.abs() <= 1.0 + 1e-9).then(|| cos.clamp(-1.0, 1.0).det_acos())
}

/// Where `f`, which only rises or only falls from `a` to `b`, is 0. `None` when it has one sign.
fn crossing(f: &dyn Fn(f64) -> f64, a: f64, b: f64) -> Option<f64> {
    let (mut p, mut q) = (a, b);
    let start = f(p) >= 0.0;
    if start == (f(q) >= 0.0) {
        return None;
    }
    for _ in 0..80 {
        let m = f64::midpoint(p, q);
        if m == p || m == q {
            break;
        }
        if (f(m) >= 0.0) == start { p = m } else { q = m }
    }
    Some(f64::midpoint(p, q))
}

/// The part of `a` to `b` where `f`, which only rises or only falls between them, is below `floor`.
fn below(f: &dyn Fn(f64) -> f64, floor: f64, a: f64, b: f64) -> Option<(f64, f64)> {
    if floor == f64::NEG_INFINITY {
        return None;
    }
    let g = |q: f64| f(q) - floor;
    match (g(a) < 0.0, g(b) < 0.0) {
        (false, false) => None,
        (true, true) => Some((a, b)),
        (low, _) => {
            let at = crossing(&g, a, b).unwrap_or(a);
            Some(if low { (a, at) } else { (at, b) })
        }
    }
}

/// Add a stretch, joined to one of the same trouble it goes on from.
fn add(found: &mut Vec<Stretch>, trouble: Trouble, from: f64, to: f64) {
    if let Some(last) = found.iter_mut().rev().find(|s| s.trouble == trouble)
        && (last.to - from).abs() <= 1e-9
    {
        last.to = to;
        return;
    }
    found.push(Stretch { trouble, from, to });
}

#[cfg(test)]
#[path = "four_bar_tests.rs"]
mod tests;
