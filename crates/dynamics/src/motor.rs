//! Brushed DC motors and their shared supply against a motion that is already known (#44185): what
//! current and voltage each instant takes, what the motor could give there, the losses, and what
//! the axes draw from one supply together. `motion.motor_check` reads a run with them.
//!
//! The motor is the steady-state one: `V = R·I + Ke·ω`, `T = Kt·I`; its inductance is left out.
//! The motion is never changed: where the motor or the supply can't follow, the instant is
//! reported, and what would really happen needs a new forward run.
//!
//! Units are SI (N·m, N, rad, m, s, A, V, W, J), unlike the solver's. Signs: effort and rate of a
//! joint value belong to the same value at the same instant, so their product is the power put
//! into the mechanism, negative while the mechanism drives the motor.

/// Rounding a limit is allowed to be passed by, as a share of it.
const ROUNDING: f64 = 1e-9;

/// A motor's constants.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motor {
    /// N·m/A.
    pub torque_constant: f64,
    /// V·s/rad.
    pub back_emf_constant: f64,
    /// Winding resistance, ohm.
    pub resistance: f64,
    /// The rotor's inertia that the known effort leaves out, kg·m² (0: none, or already in it).
    pub rotor_inertia: f64,
    /// The largest current at any instant, A.
    pub peak_current: Option<f64>,
    /// The current the winding carries for good, A.
    pub continuous_current: Option<f64>,
}

/// What sits between the motor's shaft and the joint value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gearing {
    /// Motor radians per radian or metre of the joint value; negative when it turns the other way.
    pub ratio: f64,
    /// Share of the power that gets through, either way (0 to 1].
    pub efficiency: f64,
}

/// The converter between the supply and the motor. It works in all four quadrants.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Converter {
    /// The supply's voltage, V.
    pub supply_voltage: f64,
    /// The largest share of it the motor gets (0 to 1].
    pub max_duty: f64,
    /// Share of the power that gets through, either way (0 to 1].
    pub efficiency: f64,
    /// What it takes at all times, W.
    pub standing_loss: f64,
}

impl Converter {
    /// The largest voltage at the motor, V.
    pub fn voltage(&self) -> f64 {
        self.supply_voltage * self.max_duty
    }
}

/// What the joint value asks for at one instant.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Demand {
    /// N·m or N along the value.
    pub effort: f64,
    /// rad/s or m/s.
    pub rate: f64,
    /// rad/s² or m/s².
    pub acceleration: f64,
}

/// A motor at one instant, at its own shaft.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct State {
    /// rad/s.
    pub speed: f64,
    /// The torque the current makes, N·m.
    pub torque: f64,
    /// A.
    pub current: f64,
    /// V, at the motor's terminals.
    pub voltage: f64,
    /// The largest current the voltage and the peak current allow in the direction of `torque`,
    /// with that sign, A. `None` when no current in that direction, not even 0, keeps both: turned
    /// faster than the voltage can hold, a motor carries at least a braking current.
    pub available_current: Option<f64>,
    /// The torque it makes, N·m.
    pub available_torque: Option<f64>,
    /// `torque · speed`, W.
    pub shaft_power: f64,
    /// `R · I²`, W: the winding's heat.
    pub copper_loss: f64,
    /// `V · I`, W; negative while the motor feeds back.
    pub terminal_power: f64,
    /// What the converter takes from the supply, W; negative while it feeds back.
    pub supply_power: f64,
}

impl State {
    /// How far the voltage needed is past the one there is, as a share of it (0 or less: enough).
    pub fn voltage_excess(&self, converter: &Converter) -> f64 {
        self.voltage.abs() / converter.voltage() - 1.0
    }
    /// The same of the current and a limit.
    pub fn current_excess(&self, limit: f64) -> f64 {
        self.current.abs() / limit - 1.0
    }
}

/// A motor behind `gearing`, fed by `converter`, where the joint value asks for `demand`.
///
/// A gearing's loss counts against the motor while it drives and holds (a value at rest is taken
/// as driven) and helps it while the mechanism drives it.
pub fn state(motor: &Motor, gearing: &Gearing, converter: &Converter, demand: &Demand) -> State {
    let speed = gearing.ratio * demand.rate;
    let geared = demand.effort / gearing.ratio;
    let load = if demand.effort * demand.rate < 0.0 { geared * gearing.efficiency } else { geared / gearing.efficiency };
    let torque = load + motor.rotor_inertia * gearing.ratio * demand.acceleration;
    let current = torque / motor.torque_constant;
    let back_emf = motor.back_emf_constant * speed;
    let voltage = motor.resistance * current + back_emf;
    let way = if torque < 0.0 || (torque == 0.0 && speed < 0.0) { -1.0 } else { 1.0 };
    // In that direction the voltage holds from the first of these currents to the second.
    let [least, most] = [-1.0, 1.0].map(|end| (end * converter.voltage() - way * back_emf) / motor.resistance);
    let (least, most) = (least.max(0.0), motor.peak_current.map_or(most, |peak| most.min(peak)));
    let rounding = ROUNDING * converter.voltage() / motor.resistance;
    let available_current = (least - most <= rounding).then_some(way * most.max(least));
    let terminal_power = voltage * current;
    let through = if terminal_power < 0.0 { terminal_power * converter.efficiency } else { terminal_power / converter.efficiency };
    State {
        speed,
        torque,
        current,
        voltage,
        available_current,
        available_torque: available_current.map(|i| motor.torque_constant * i),
        shaft_power: torque * speed,
        copper_loss: motor.resistance * current * current,
        terminal_power,
        supply_power: through + converter.standing_loss,
    }
}

/// What a supply gives at one instant.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SupplyState {
    /// The sum over the axes, W; what one feeds back another uses first.
    pub power: f64,
    /// The supply's current, A: negative while it takes power back, 0 while it can't.
    pub current: f64,
    /// What the axes feed back and the supply doesn't take, W.
    pub rejected: f64,
}

/// A supply of `voltage` that the axes' `powers` add up on. `accepts` says whether it takes power back.
pub fn supply_state(voltage: f64, accepts: bool, powers: impl Iterator<Item = f64>) -> SupplyState {
    let power: f64 = powers.sum();
    let rejected = if accepts { 0.0 } else { (-power).max(0.0) };
    SupplyState { power, current: (power + rejected) / voltage, rejected }
}

/// Whether an excess is a real one and not rounding.
pub fn exceeds(excess: f64) -> bool {
    excess > ROUNDING
}

/// A stretch of a run where something is past its limit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interval {
    /// When it starts and ends, s; between two instants, where the straight line between them
    /// passes the limit.
    pub start: f64,
    pub end: f64,
    /// The first and the last instant in it.
    pub first: usize,
    pub last: usize,
    /// The instant furthest past the limit (the first of equal ones).
    pub worst: usize,
}

/// The stretches of a run where `excess` (one per time) is positive.
pub fn intervals(times: &[f64], excess: &[f64]) -> Vec<Interval> {
    let mut out: Vec<Interval> = Vec::new();
    let mut open: Option<(Interval, f64)> = None;
    let mut before: Option<(f64, f64)> = None;
    let crossing = |(t0, e0): (f64, f64), (t1, e1): (f64, f64)| t0 + (t1 - t0) * (e0 / (e0 - e1)).clamp(0.0, 1.0);
    for (i, (&t, &e)) in times.iter().zip(excess).enumerate() {
        open = match (open.take(), exceeds(e)) {
            (None, false) => None,
            (None, true) => {
                let start = before.map_or(t, |b| crossing(b, (t, e)));
                Some((Interval { start, end: t, first: i, last: i, worst: i }, e))
            }
            (Some((at, most)), true) => {
                let (worst, most) = if e > most { (i, e) } else { (at.worst, most) };
                Some((Interval { end: t, last: i, worst, ..at }, most))
            }
            (Some((at, _)), false) => {
                out.push(Interval { end: before.map_or(t, |b| crossing(b, (t, e))), ..at });
                None
            }
        };
        before = Some((t, e));
    }
    out.extend(open.map(|(at, _)| at));
    out
}

/// The integral of a series over its times, its positive and its negative part apart (the second
/// as a positive number), the series straight between instants.
pub fn integral(times: &[f64], values: impl Iterator<Item = f64>) -> (f64, f64) {
    let (mut plus, mut minus) = (0.0, 0.0);
    let mut before: Option<(f64, f64)> = None;
    for (&t, v) in times.iter().zip(values) {
        if let Some((t0, v0)) = before {
            let dt = t - t0;
            if v0 * v < 0.0 {
                // Two triangles that meet where the line crosses zero.
                let (a, b) = (0.5 * dt * v0 * v0 / (v0 - v), 0.5 * dt * v * v / (v - v0));
                plus += a.max(0.0) + b.max(0.0);
                minus += (-a).max(0.0) + (-b).max(0.0);
            } else {
                let area = 0.5 * dt * (v0 + v);
                plus += area.max(0.0);
                minus += (-area).max(0.0);
            }
        }
        before = Some((t, v));
    }
    (plus, minus)
}

/// The root mean square of a series over `period`, which is at least as long as its times and
/// zero for the rest.
pub fn rms(times: &[f64], values: impl Iterator<Item = f64>, period: f64) -> f64 {
    (integral(times, values.map(|v| v * v)).0 / period).sqrt()
}

/// The time derivative of a series at each instant, from the parabola through it and its
/// neighbours (a line through two instants, 0 for one).
pub fn derivative(times: &[f64], values: &[f64]) -> Vec<f64> {
    let at = |i: usize| Some((*times.get(i)?, *values.get(i)?));
    let slope = |a: (f64, f64), b: (f64, f64)| (b.1 - a.1) / (b.0 - a.0);
    let n = times.len().min(values.len());
    (0..n)
        .map(|i| {
            // The three instants the parabola goes through, and the slopes of its two chords.
            let first = i.saturating_sub(1).min(n.saturating_sub(3));
            match (at(first), at(first + 1), at(first + 2), at(i)) {
                (Some(a), Some(b), Some(c), Some(x)) => {
                    let (ab, bc) = (slope(a, b), slope(b, c));
                    ab + (bc - ab) / (c.0 - a.0) * (2.0 * x.0 - a.0 - b.0)
                }
                (Some(a), Some(b), None, _) => slope(a, b),
                _ => 0.0,
            }
        })
        .collect()
}
